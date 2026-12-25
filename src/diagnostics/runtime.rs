use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::contracts::{AppError, AppResult, ErrorKind};
use crate::settings::AppSettings;

use super::{log_secrets, redact_text, SystemDiagnostics};

pub const CLEARABLE_CACHES: [&str; 3] = ["cache", "thumbnails", "workshop-cache"];

pub(super) fn is_local_directory(info: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        info.is_dir() && info.file_attributes() & REPARSE_POINT == 0
    }
    #[cfg(not(windows))]
    info.is_dir()
}

pub fn clear_cache(data_root: &Path, name: &str) -> AppResult<()> {
    if !CLEARABLE_CACHES.contains(&name) {
        return Err(AppError::new(ErrorKind::InvalidData, "Unknown cache"));
    }
    let path = data_root.join(name);
    match fs::symlink_metadata(&path) {
        Ok(info) if is_local_directory(&info) => {
            fs::remove_dir_all(&path).map_err(|error| AppError::path(&path, error))
        }
        Ok(_) => Err(AppError::new(ErrorKind::InvalidData, "Cache path is redirected")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AppError::path(&path, error)),
    }
}

pub const PROBE_HOST: &str = "steamcommunity.com";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkProbe {
    Http { status: u16, elapsed_ms: u64 },
    Failed(Option<i32>),
}

/// Explicit, time-bounded HTTPS request using the configured proxy.
pub fn probe_network(settings: &AppSettings) -> NetworkProbe {
    let mut command = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let proxy = settings.effective_proxy();
    command
        .args(["--disable", "--silent", "--head", "--proto", "=https", "--connect-timeout", "3",
            "--max-time", "5", "--output", if cfg!(windows) { "NUL" } else { "/dev/null" },
            // `time_total` measures the transfer itself. Timing the child
            // process would add process startup and shell overhead.
            "--write-out", "%{http_code} %{time_total}"])
        .arg(format!("https://{PROBE_HOST}/"))
        .env_remove("https_proxy")
        .env_remove("ALL_PROXY")
        .env_remove("all_proxy")
        .env_remove("NO_PROXY")
        .env_remove("no_proxy")
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    if let Some(proxy) = proxy {
        command.env("HTTPS_PROXY", proxy);
    } else {
        command.env_remove("HTTPS_PROXY");
    }
    let output = command.output();
    match output {
        Ok(output) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            let mut parts = text.split_whitespace();
            let status = parts
                .next()
                .and_then(|value| value.parse::<u16>().ok())
                .filter(|code| *code > 0);
            let seconds = parts.next().and_then(|value| value.parse::<f64>().ok());
            match (status, seconds) {
                (Some(status), Some(seconds)) => NetworkProbe::Http {
                    status,
                    elapsed_ms: (seconds * 1000.0).round() as u64,
                },
                _ => NetworkProbe::Failed(None),
            }
        }
        Ok(output) => NetworkProbe::Failed(output.status.code()),
        Err(_) => NetworkProbe::Failed(None),
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessSample {
    pub working_set: Option<u64>,
    pub private_working_set: Option<u64>,
    pub private_bytes: Option<u64>,
    pub handles: Option<u32>,
    pub threads: Option<u32>,
    /// Bytes this process has read from disk since it started.
    pub read_bytes: Option<u64>,
    /// Bytes this process has written to disk since it started.
    pub written_bytes: Option<u64>,
    cpu_ticks: Option<u64>,
    time: Option<Instant>,
}

impl ProcessSample {
    /// Whether the process was found and sampled at all.
    pub fn is_available(self) -> bool {
        self.time.is_some()
    }

    /// CPU usage as a percentage of total logical processor capacity.
    pub fn cpu_percent(self, previous: Self) -> Option<f64> {
        let elapsed = self.time?.checked_duration_since(previous.time?)?;
        let cpu = self.cpu_ticks?.checked_sub(previous.cpu_ticks?)? as f64 / 10_000_000.0;
        let cpus = std::thread::available_parallelism().ok()?.get() as f64;
        (!elapsed.is_zero()).then(|| (100.0 * cpu / elapsed.as_secs_f64() / cpus).min(100.0))
    }

    /// Disk read and write throughput in bytes per second since `previous`.
    pub fn disk_rates(self, previous: Self) -> Option<(f64, f64)> {
        let seconds = self
            .time?
            .checked_duration_since(previous.time?)?
            .as_secs_f64();
        if seconds <= 0.0 {
            return None;
        }
        let read = self.read_bytes?.saturating_sub(previous.read_bytes?) as f64 / seconds;
        let written = self.written_bytes?.saturating_sub(previous.written_bytes?) as f64 / seconds;
        Some((read, written))
    }
}

/// A process the performance monitor can follow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProcessTarget {
    /// The launcher itself.
    Launcher,
    /// The running game, located by its executable path.
    Game(PathBuf),
}

/// What identifies one process incarnation. The creation time guards against
/// a recycled PID being mixed into an existing series.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessIdentity {
    pid: u32,
    created: u64,
}

/// Bounded sampler for one target. It resolves the game process once and keeps
/// the identity until the process exits, so switching targets or restarting a
/// game never mixes counters.
pub struct ProcessMonitor {
    target: ProcessTarget,
    identity: Option<ProcessIdentity>,
    generation: u64,
    previous: Option<ProcessSample>,
    latest: ProcessSample,
}

impl ProcessMonitor {
    pub fn new(target: ProcessTarget) -> Self {
        Self {
            target,
            identity: None,
            generation: 0,
            previous: None,
            latest: ProcessSample::default(),
        }
    }

    pub fn target(&self) -> &ProcessTarget {
        &self.target
    }

    /// Bumped when the followed process appears, exits or is replaced, so a
    /// page can drop a series that belongs to the previous incarnation.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The followed process, used to scope per-process counters such as GPU
    /// engine time to the same incarnation. The launcher target is always the
    /// current process; a game target has no PID until it is located.
    pub fn process_id(&self) -> Option<u32> {
        match self.target {
            ProcessTarget::Launcher => Some(std::process::id()),
            ProcessTarget::Game(_) => self.identity.map(|identity| identity.pid),
        }
    }

    /// Takes one sample. Missing process data stays `None` so the page can
    /// show "unavailable" instead of a fabricated zero.
    pub fn sample(&mut self) -> ProcessSample {
        let sample = match &self.target {
            ProcessTarget::Launcher => sample_process(),
            ProcessTarget::Game(exe) => {
                let alive = self.identity.map_or(false, process_alive);
                if !alive {
                    let next = find_process_by_executable(exe);
                    if next != self.identity {
                        self.generation = self.generation.wrapping_add(1);
                    }
                    self.identity = next;
                    // A new process resets the counters; keeping the old
                    // sample would show a negative or inflated rate.
                    self.previous = None;
                }
                self.identity
                    .and_then(sample_identity)
                    .unwrap_or_default()
            }
        };
        if sample.time.is_some() {
            self.previous = Some(std::mem::replace(&mut self.latest, sample));
        } else {
            self.latest = sample;
        }
        self.latest
    }

    pub fn cpu_percent(&self) -> Option<f64> {
        self.latest.cpu_percent(self.previous?)
    }

    pub fn disk_rates(&self) -> Option<(f64, f64)> {
        self.latest.disk_rates(self.previous?)
    }
}

#[cfg(windows)]
pub fn sample_process() -> ProcessSample {
    use windows_sys::Win32::Foundation::HANDLE;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> HANDLE;
    }

    // The pseudo-handle is process-local and needs no CloseHandle call.
    unsafe { sample_handle(GetCurrentProcess(), None).unwrap_or_default() }
}

#[cfg(not(windows))]
pub fn sample_process() -> ProcessSample {
    ProcessSample::default()
}

#[cfg(windows)]
fn sample_identity(identity: ProcessIdentity) -> Option<ProcessSample> {
    use windows_sys::Win32::Foundation::CloseHandle;

    unsafe {
        let process = open_process(identity.pid)?;
        let sample = sample_handle(process, Some(identity.created));
        CloseHandle(process);
        sample
    }
}

#[cfg(not(windows))]
fn sample_identity(_identity: ProcessIdentity) -> Option<ProcessSample> {
    None
}

#[cfg(windows)]
fn process_alive(identity: ProcessIdentity) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;

    unsafe {
        let Some(process) = open_process(identity.pid) else {
            return false;
        };
        let alive = process_created(process)
            .map_or(false, |created| identity_matches(Some(identity.created), created))
            && running(process);
        CloseHandle(process);
        alive
    }
}

#[cfg(not(windows))]
fn process_alive(_identity: ProcessIdentity) -> bool {
    false
}

/// Whether the creation time read back from a handle still belongs to the
/// process that was resolved earlier. A recycled PID fails this check.
fn identity_matches(expected: Option<u64>, actual: u64) -> bool {
    expected.map_or(true, |expected| expected == actual)
}

/// Locates a running process by its executable path.
///
/// The executable name from the process snapshot is only a prefilter; the full
/// image path is read back and compared before a process is accepted.
#[cfg(windows)]
pub fn find_process_by_executable(exe: &Path) -> Option<ProcessIdentity> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};

    #[repr(C)]
    struct ProcessEntry32W {
        size: u32,
        usage: u32,
        process_id: u32,
        heap_id: usize,
        module_id: u32,
        threads: u32,
        parent_process_id: u32,
        priority_base: i32,
        flags: u32,
        exe_file: [u16; 260],
    }

    impl Default for ProcessEntry32W {
        fn default() -> Self {
            Self {
                size: 0,
                usage: 0,
                process_id: 0,
                heap_id: 0,
                module_id: 0,
                threads: 0,
                parent_process_id: 0,
                priority_base: 0,
                flags: 0,
                // `[u16; 260]` has no derived Default on this toolchain.
                exe_file: [0; 260],
            }
        }
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> windows_sys::Win32::Foundation::HANDLE;
        fn Process32FirstW(snapshot: windows_sys::Win32::Foundation::HANDLE, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: windows_sys::Win32::Foundation::HANDLE, entry: *mut ProcessEntry32W) -> i32;
    }

    const TH32CS_SNAPPROCESS: u32 = 2;
    let file_name = exe.file_name()?.to_string_lossy().into_owned();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry = ProcessEntry32W {
            size: std::mem::size_of::<ProcessEntry32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            let name = entry
                .exe_file
                .split(|unit| *unit == 0)
                .next()
                .map(String::from_utf16_lossy)
                .unwrap_or_default();
            if name.eq_ignore_ascii_case(&file_name)
                && image_path_matches(entry.process_id, exe)
            {
                if let Some(created) = identity_created(entry.process_id) {
                    found = Some(ProcessIdentity {
                        pid: entry.process_id,
                        created,
                    });
                    break;
                }
            }
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        found
    }
}

#[cfg(not(windows))]
pub fn find_process_by_executable(_exe: &Path) -> Option<ProcessIdentity> {
    None
}

#[cfg(windows)]
fn identity_created(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::CloseHandle;

    unsafe {
        let process = open_process(pid)?;
        let created = process_created(process);
        CloseHandle(process);
        created
    }
}

/// Reads the full image path of `pid` and compares it with `expected`.
#[cfg(windows)]
fn image_path_matches(pid: u32, expected: &Path) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;

    #[link(name = "kernel32")]
    extern "system" {
        fn QueryFullProcessImageNameW(process: windows_sys::Win32::Foundation::HANDLE, flags: u32,
            name: *mut u16, size: *mut u32) -> i32;
    }

    unsafe {
        let Some(process) = open_process(pid) else {
            return false;
        };
        let mut buffer = [0u16; 32_768];
        let mut size = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut size) != 0;
        CloseHandle(process);
        if !ok {
            return false;
        }
        same_executable(
            &String::from_utf16_lossy(&buffer[..size as usize]),
            &expected.to_string_lossy(),
        )
    }
}

/// Compares executable paths across the forms Windows returns (slash style,
/// verbatim prefix, letter case).
fn same_executable(actual: &str, expected: &str) -> bool {
    fn normalize(value: &str) -> String {
        let value = value.trim_matches('"').replace('/', "\\");
        let value = value.strip_prefix("\\\\?\\").unwrap_or(value.as_str());
        value.to_lowercase()
    }
    normalize(actual) == normalize(expected)
}

/// Opens a process with the strongest access the caller can get, falling back
/// to query-limited access for protected processes.
#[cfg(windows)]
unsafe fn open_process(pid: u32) -> Option<windows_sys::Win32::Foundation::HANDLE> {
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, process_id: u32) -> windows_sys::Win32::Foundation::HANDLE;
    }

    const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const PROCESS_VM_READ: u32 = 0x0010;
    let full = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
    if !full.is_null() {
        return Some(full);
    }
    let limited = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    (!limited.is_null()).then_some(limited)
}

/// Samples one open process handle.
///
/// `expected_created` is the identity read when the process was resolved; a
/// mismatch means the PID was reused and the sample is discarded.
#[cfg(windows)]
unsafe fn sample_handle(
    process: windows_sys::Win32::Foundation::HANDLE,
    expected_created: Option<u64>,
) -> Option<ProcessSample> {
    use windows_sys::Win32::Foundation::FILETIME;

    #[repr(C)]
    #[derive(Default)]
    struct MemoryCounters {
        size: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        peak_paged_pool: usize,
        paged_pool: usize,
        peak_non_paged_pool: usize,
        non_paged_pool: usize,
        pagefile: usize,
        peak_pagefile: usize,
        private_bytes: usize,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ExtendedMemoryCounters {
        base: MemoryCounters,
        private_working_set: usize,
        shared_commit: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operations: u64,
        write_operations: u64,
        other_operations: u64,
        read_bytes: u64,
        written_bytes: u64,
        other_bytes: u64,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetProcessId(process: windows_sys::Win32::Foundation::HANDLE) -> u32;
        fn GetProcessHandleCount(process: windows_sys::Win32::Foundation::HANDLE, count: *mut u32) -> i32;
        fn GetProcessTimes(process: windows_sys::Win32::Foundation::HANDLE, created: *mut FILETIME,
            exited: *mut FILETIME, kernel: *mut FILETIME, user: *mut FILETIME) -> i32;
        fn GetProcessIoCounters(process: windows_sys::Win32::Foundation::HANDLE, counters: *mut IoCounters) -> i32;
        fn GetExitCodeProcess(process: windows_sys::Win32::Foundation::HANDLE, code: *mut u32) -> i32;
        fn K32GetProcessMemoryInfo(process: windows_sys::Win32::Foundation::HANDLE,
            counters: *mut std::ffi::c_void, size: u32) -> i32;
    }

    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    if GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) == 0 {
        return None;
    }
    if !identity_matches(expected_created, filetime_ticks(created)) {
        return None;
    }
    let mut exit_code = 0u32;
    if GetExitCodeProcess(process, &mut exit_code) == 0 || exit_code != STILL_ACTIVE {
        return None;
    }

    let mut memory = ExtendedMemoryCounters::default();
    let extended_size = std::mem::size_of::<ExtendedMemoryCounters>() as u32;
    memory.base.size = extended_size;
    let has_extended_memory = K32GetProcessMemoryInfo(
        process, std::ptr::from_mut(&mut memory).cast(), extended_size,
    ) != 0;
    let has_memory = has_extended_memory || {
        let base_size = std::mem::size_of::<MemoryCounters>() as u32;
        memory.base.size = base_size;
        K32GetProcessMemoryInfo(process, std::ptr::from_mut(&mut memory.base).cast(), base_size) != 0
    };
    let mut handles = 0;
    let has_handles = GetProcessHandleCount(process, &mut handles) != 0;
    let mut io = IoCounters::default();
    let has_io = GetProcessIoCounters(process, &mut io) != 0;
    Some(ProcessSample {
        working_set: has_memory.then_some(memory.base.working_set as u64),
        private_working_set: has_extended_memory.then_some(memory.private_working_set as u64),
        private_bytes: has_memory.then_some(memory.base.private_bytes as u64),
        handles: has_handles.then_some(handles),
        threads: {
            let pid = GetProcessId(process);
            if pid == 0 { None } else { thread_count(pid) }
        },
        read_bytes: has_io.then_some(io.read_bytes),
        written_bytes: has_io.then_some(io.written_bytes),
        cpu_ticks: Some(filetime_ticks(kernel) + filetime_ticks(user)),
        time: Some(Instant::now()),
    })
}

#[cfg(windows)]
const STILL_ACTIVE: u32 = 0x103;

#[cfg(windows)]
fn filetime_ticks(time: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

#[cfg(windows)]
fn process_created(process: windows_sys::Win32::Foundation::HANDLE) -> Option<u64> {
    use windows_sys::Win32::Foundation::FILETIME;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetProcessTimes(process: windows_sys::Win32::Foundation::HANDLE, created: *mut FILETIME,
            exited: *mut FILETIME, kernel: *mut FILETIME, user: *mut FILETIME) -> i32;
    }

    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    unsafe {
        (GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) != 0)
            .then(|| filetime_ticks(created))
    }
}

#[cfg(windows)]
fn running(process: windows_sys::Win32::Foundation::HANDLE) -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetExitCodeProcess(process: windows_sys::Win32::Foundation::HANDLE, code: *mut u32) -> i32;
    }

    let mut code = 0u32;
    unsafe { GetExitCodeProcess(process, &mut code) != 0 && code == STILL_ACTIVE }
}

/// Counts the live threads of a process.
#[cfg(windows)]
fn thread_count(pid: u32) -> Option<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};

    #[repr(C)]
    #[derive(Default)]
    struct ThreadEntry32 {
        size: u32,
        usage: u32,
        thread_id: u32,
        owner_process_id: u32,
        priority_base: i32,
        priority_delta: i32,
        flags: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> windows_sys::Win32::Foundation::HANDLE;
        // No W/A suffix: THREADENTRY32 carries no string field.
        fn Thread32First(snapshot: windows_sys::Win32::Foundation::HANDLE, entry: *mut ThreadEntry32) -> i32;
        fn Thread32Next(snapshot: windows_sys::Win32::Foundation::HANDLE, entry: *mut ThreadEntry32) -> i32;
    }

    const TH32CS_SNAPTHREAD: u32 = 4;
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry = ThreadEntry32 {
            size: std::mem::size_of::<ThreadEntry32>() as u32,
            ..Default::default()
        };
        let mut count = 0u32;
        let mut more = Thread32First(snapshot, &mut entry) != 0;
        while more {
            if entry.owner_process_id == pid {
                count += 1;
            }
            more = Thread32Next(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        Some(count)
    }
}

#[cfg(not(windows))]
fn thread_count(_pid: u32) -> Option<u32> {
    None
}

pub(super) fn shareable_report(
    mut report: SystemDiagnostics,
    settings: &AppSettings,
) -> SystemDiagnostics {
    let mut secrets = log_secrets(settings);
    let mut private_paths = vec![report.data_root.clone()];
    private_paths.extend([std::env::var_os("USERPROFILE"), std::env::var_os("HOME")]
        .into_iter().flatten().map(std::path::PathBuf::from));
    for path in private_paths {
        let path = path.to_string_lossy().into_owned();
        secrets.push(path.replace('\\', "/"));
        secrets.push(path);
    }
    report.proxy_summary = settings.proxy_mode.clone();
    report.data_root = "<app-data>".into();
    for cache in &mut report.caches {
        cache.path = Path::new("<app-data>").join(&cache.name);
    }
    for log in &mut report.logs {
        let name = log.path.file_name().unwrap_or_default().to_string_lossy();
        log.path = redact_text(&name, &secrets).into();
        log.preview = redact_text(&log.preview, &secrets);
        log.summary = super::summarize_log(&log.preview);
    }
    for warning in &mut report.warnings {
        warning.detail = redact_text(&warning.detail, &secrets);
    }
    if let Ok(mut settings) = serde_json::from_str::<serde_json::Value>(&report.settings_redacted_json) {
        if let Some(object) = settings.as_object_mut() {
            for key in ["background_image", "preferred_exe_paths", "game_executables", "launch_extra_args", "proxy_url",
                "translation_api_base", "update_manifest_url", "mcp_key_label"] {
                object.remove(key);
            }
            for value in object.values_mut() {
                if let Some(text) = value.as_str() {
                    *value = redact_text(text, &secrets).into();
                }
            }
        }
        report.settings_redacted_json = serde_json::to_string_pretty(&settings).unwrap_or_default();
    }
    report
}

/// A measured phase that any module can instrument through `PhaseTimer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimingPhase {
    Startup,
    Frame,
    MainThreadStall,
    PageSwitch,
    ModScan,
    ImageLoad,
    Sqlite,
}

impl TimingPhase {
    pub const ALL: [TimingPhase; 7] = [
        TimingPhase::Startup,
        TimingPhase::Frame,
        TimingPhase::MainThreadStall,
        TimingPhase::PageSwitch,
        TimingPhase::ModScan,
        TimingPhase::ImageLoad,
        TimingPhase::Sqlite,
    ];

    fn index(self) -> usize {
        match self {
            TimingPhase::Startup => 0,
            TimingPhase::Frame => 1,
            TimingPhase::MainThreadStall => 2,
            TimingPhase::PageSwitch => 3,
            TimingPhase::ModScan => 4,
            TimingPhase::ImageLoad => 5,
            TimingPhase::Sqlite => 6,
        }
    }
}

/// Aggregated timings for one phase.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TimingStat {
    pub last_ms: f64,
    pub peak_ms: f64,
    pub total_ms: f64,
    pub samples: u64,
}

impl TimingStat {
    pub fn average_ms(self) -> Option<f64> {
        (self.samples > 0).then(|| self.total_ms / self.samples as f64)
    }
}

fn timing_slots() -> &'static std::sync::Mutex<[TimingStat; 7]> {
    static SLOTS: std::sync::OnceLock<std::sync::Mutex<[TimingStat; 7]>> =
        std::sync::OnceLock::new();
    SLOTS.get_or_init(|| std::sync::Mutex::new([TimingStat::default(); 7]))
}

/// Records one measured duration. Kept lock-free at the call site apart from a
/// short mutex section, so it is safe on the UI thread.
pub fn record_phase(phase: TimingPhase, elapsed: Duration) {
    let ms = elapsed.as_secs_f64() * 1000.0;
    let mut slots = timing_slots()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let stat = &mut slots[phase.index()];
    stat.last_ms = ms;
    stat.peak_ms = stat.peak_ms.max(ms);
    stat.total_ms += ms;
    stat.samples += 1;
}

/// A snapshot of every phase, indexed like `TimingPhase::ALL`.
pub fn timing_stats() -> [TimingStat; 7] {
    *timing_slots()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn timing_stat(phase: TimingPhase) -> TimingStat {
    timing_stats()[phase.index()]
}

/// RAII timer: the duration is recorded when the guard drops, including on
/// early returns. Instrument a scope with `let _timer = PhaseTimer::start(..)`.
#[must_use = "the phase is recorded when the timer is dropped"]
pub struct PhaseTimer {
    phase: TimingPhase,
    start: Instant,
}

impl PhaseTimer {
    pub fn start(phase: TimingPhase) -> Self {
        Self {
            phase,
            start: Instant::now(),
        }
    }
}

impl Drop for PhaseTimer {
    fn drop(&mut self) {
        record_phase(self.phase, self.start.elapsed());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_rates_convert_counters_to_bytes_per_second() {
        let start = Instant::now();
        let previous = ProcessSample {
            read_bytes: Some(1_000),
            written_bytes: Some(2_000),
            time: Some(start),
            ..Default::default()
        };
        let current = ProcessSample {
            read_bytes: Some(5_000),
            written_bytes: Some(6_000),
            time: Some(start + Duration::from_secs(2)),
            ..Default::default()
        };
        assert_eq!(current.disk_rates(previous), Some((2_000.0, 2_000.0)));
    }

    #[test]
    fn disk_rates_need_two_samples() {
        let current = ProcessSample {
            read_bytes: Some(5_000),
            written_bytes: Some(6_000),
            time: Some(Instant::now()),
            ..Default::default()
        };
        assert_eq!(current.disk_rates(ProcessSample::default()), None);
    }

    #[test]
    fn cpu_percent_needs_two_samples_with_cpu_time() {
        let start = Instant::now();
        let previous = ProcessSample {
            cpu_ticks: Some(0),
            time: Some(start),
            ..Default::default()
        };
        let current = ProcessSample {
            cpu_ticks: Some(10_000_000),
            time: Some(start + Duration::from_secs(1)),
            ..Default::default()
        };
        let percent = current.cpu_percent(previous).expect("one second of CPU");
        assert!(percent > 0.0 && percent <= 100.0);
    }

    #[test]
    fn a_recycled_pid_does_not_match_the_original_creation_time() {
        assert!(identity_matches(Some(42), 42));
        assert!(!identity_matches(Some(42), 43));
        assert!(identity_matches(None, 43));
    }

    #[test]
    fn a_sample_without_a_process_is_unavailable() {
        assert!(!ProcessSample::default().is_available());
        let sampled = ProcessSample {
            time: Some(Instant::now()),
            ..Default::default()
        };
        assert!(sampled.is_available());
    }

    #[test]
    fn a_fresh_monitor_starts_at_generation_zero() {
        let monitor = ProcessMonitor::new(ProcessTarget::Launcher);
        assert_eq!(monitor.generation(), 0);
    }

    #[test]
    fn executable_paths_compare_across_windows_forms() {
        assert!(same_executable(
            r"C:\Games\HOI4\hoi4.exe",
            "c:/games/hoi4/HOI4.EXE"
        ));
        assert!(same_executable(
            r"\\?\C:\Games\hoi4.exe",
            r"C:\Games\hoi4.exe"
        ));
        assert!(!same_executable(
            r"C:\Games\hoi4.exe",
            r"C:\Games\other.exe"
        ));
    }
}
