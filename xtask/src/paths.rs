//! Repository locations, shared process helpers and the single build lock.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

/// Repository root: the xtask manifest lives in `<root>/xtask`.
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(1)
        .expect("xtask lives in the repository")
        .to_path_buf()
}

/// Everything one command needs: the root and the shared build settings.
pub struct Context {
    pub root: PathBuf,
    pub jobs: u32,
    pub release: bool,
}

impl Context {
    pub fn new(root: &Path, jobs: u32, release: bool) -> Self {
        Self {
            root: root.to_path_buf(),
            jobs: jobs.max(1),
            release,
        }
    }

    pub fn target_dir(&self) -> PathBuf {
        self.root.join("target")
    }

    /// `<root>/local-artifacts`: git-ignored, never real user data.
    pub fn artifacts_dir(&self) -> PathBuf {
        self.root.join("local-artifacts")
    }

    pub fn preview_dir(&self) -> PathBuf {
        self.artifacts_dir().join("preview")
    }

    pub fn state_file(&self) -> PathBuf {
        self.preview_dir().join("preview-state.json")
    }

    pub fn dev_data_root(&self) -> PathBuf {
        self.artifacts_dir().join("dev-data")
    }

    pub fn lock_file(&self) -> PathBuf {
        self.artifacts_dir().join("xtask").join("build.lock")
    }

    /// Held for a whole `dev`/`watch`/`run` session so two drivers never share
    /// the preview state or restart each other's process.
    pub fn dev_lock_file(&self) -> PathBuf {
        self.artifacts_dir().join("xtask").join("dev.lock")
    }

    /// Built executable for the profile in use.
    pub fn app_exe(&self) -> PathBuf {
        let profile = if self.release { "release" } else { "debug" };
        self.target_dir()
            .join(profile)
            .join("pdxnext-rust.exe")
    }

    pub fn cargo(&self) -> PathBuf {
        std::env::var_os("CARGO")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("cargo"))
    }

}


/// One cargo build at a time across every agent and terminal sharing this
/// checkout (an OS file lock) plus this process (a mutex for threads). The OS
/// lock waits instead of failing, so the mainline and xtask take turns.
pub fn build_lock(context: &Context, run: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    static LOCAL: Mutex<()> = Mutex::new(());
    let _local = LOCAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let _os_lock = OsFileLock::exclusive(&context.lock_file())?;
    run()
}

/// Exclusive driver lock for one `dev`/`watch`/`run` session.
///
/// The lock is an OS byte-range lock on `local-artifacts/xtask/dev.lock`, so a
/// crashed session's lock is released by Windows and a leftover file never
/// blocks the next session. `dev_lock` returning `Ok(None)` means another
/// live process in this checkout is already driving the preview. The marker
/// file is left in place (it is rewritten by the next session); only the OS
/// lock is released when the handle closes.
pub struct DevLock {
    _lock: OsFileLock,
}

pub fn dev_lock(context: &Context) -> Result<Option<DevLock>, String> {
    let path = context.dev_lock_file();
    let Some(lock) = OsFileLock::try_exclusive(&path)? else {
        let holder = std::fs::read_to_string(&path).unwrap_or_default();
        println!(
            "xtask: another dev/watch/run session is active ({}); refusing to race it",
            holder.trim()
        );
        return Ok(None);
    };
    {
        use std::io::Write;
        let mut file = lock.file();
        let _ = file.set_len(0);
        let _ = writeln!(file, "pid {}", std::process::id());
    }
    println!("xtask: dev session lock {}", path.display());
    Ok(Some(DevLock { _lock: lock }))
}

/// An open file holding an exclusive OS lock. The file handle stays alive for
/// as long as the lock is held, and is closed (releasing the lock) on drop.
struct OsFileLock {
    file: std::fs::File,
}

impl OsFileLock {
    fn open(path: &Path) -> Result<std::fs::File, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("lock dir: {error}"))?;
        }
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(|error| format!("open {}: {error}", path.display()))
    }

    /// Blocks until the exclusive lock is held by this process.
    fn exclusive(path: &Path) -> Result<Self, String> {
        let file = Self::open(path)?;
        let file = lock_blocking(file, path)?;
        Ok(Self { file })
    }

    /// Takes the lock if it is free; `Ok(None)` when another live process owns
    /// it. Used for the per-checkout dev session lock.
    fn try_exclusive(path: &Path) -> Result<Option<Self>, String> {
        let file = Self::open(path)?;
        match lock_try(file, path)? {
            Some(file) => Ok(Some(Self { file })),
            None => Ok(None),
        }
    }

    fn file(&self) -> &std::fs::File {
        &self.file
    }
}

impl Drop for OsFileLock {
    fn drop(&mut self) {
        // Closing the handle below also releases the lock, so no explicit
        // unlock is needed (and an unlock without a matching lock range would
        // be wrong). The field is dropped right after this function returns.
    }
}

/// Locked byte range; one byte is enough to make the lock exclusive.
const LOCK_BYTES: u32 = 1;

#[cfg(windows)]
fn lock_blocking(file: std::fs::File, path: &Path) -> Result<std::fs::File, String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{LockFileEx, LOCKFILE_EXCLUSIVE_LOCK};
    let handle =
        std::ptr::with_exposed_provenance_mut::<std::ffi::c_void>(file.as_raw_handle() as usize);
    let mut overlapped = unsafe { std::mem::zeroed() };
    // Without LOCKFILE_FAIL_IMMEDIATELY this call waits until whichever
    // process holds the lock releases it, so mainline and xtask take turns.
    let ok = unsafe { LockFileEx(handle, LOCKFILE_EXCLUSIVE_LOCK, 0, LOCK_BYTES, 0, &mut overlapped) };
    if ok == 0 {
        let error = std::io::Error::last_os_error();
        return Err(format!("lock {}: {error}", path.display()));
    }
    Ok(file)
}

#[cfg(not(windows))]
fn lock_blocking(file: std::fs::File, _path: &Path) -> Result<std::fs::File, String> {
    Ok(file)
}

#[cfg(windows)]
fn lock_try(file: std::fs::File, path: &Path) -> Result<Option<std::fs::File>, String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        LockFileEx, LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY,
    };
    let handle =
        std::ptr::with_exposed_provenance_mut::<std::ffi::c_void>(file.as_raw_handle() as usize);
    let mut overlapped = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        LockFileEx(
            handle,
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            LOCK_BYTES,
            0,
            &mut overlapped,
        )
    };
    if ok != 0 {
        return Ok(Some(file));
    }
    let error = std::io::Error::last_os_error();
    // ERROR_LOCK_VIOLATION (33) or ERROR_SHARING_VIOLATION (32): held elsewhere.
    if matches!(error.raw_os_error(), Some(33) | Some(32)) {
        Ok(None)
    } else {
        Err(format!("lock {}: {error}", path.display()))
    }
}

#[cfg(not(windows))]
fn lock_try(file: std::fs::File, _path: &Path) -> Result<Option<std::fs::File>, String> {
    Ok(Some(file))
}

/// Run a child and return its exit status, inheriting stdio.
pub fn run_status(mut command: Command, label: &str) -> Result<(), String> {
    let status = command
        .status()
        .map_err(|error| format!("{label}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{label} failed: {status}"))
    }
}


/// Spawn a long-running child on its own stdin and return it.
pub fn spawn_detached(mut command: Command, label: &str) -> Result<Child, String> {
    command
        .stdin(Stdio::null())
        .spawn()
        .map_err(|error| format!("{label}: {error}"))
}

/// Copy `source` to `destination` through a temporary file so a reader never
/// sees a half-written executable.
pub fn atomic_copy(source: &Path, destination: &Path) -> Result<(), String> {
    let bytes = std::fs::read(source).map_err(|error| format!("read {}: {error}", source.display()))?;
    atomic_write(destination, &bytes)
}

pub fn atomic_write(destination: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    let temporary = destination.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&temporary, bytes)
        .map_err(|error| format!("write {}: {error}", temporary.display()))?;
    // Retry the rename: the destination may be briefly held by a scanner.
    let mut last = String::new();
    for _ in 0..40 {
        match std::fs::rename(&temporary, destination) {
            Ok(()) => return Ok(()),
            Err(error) => {
                last = error.to_string();
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
    let _ = std::fs::remove_file(&temporary);
    Err(format!(
        "replace {}: {last}",
        destination.display()
    ))
}

/// Read a file to text, or `None` when it does not exist.
pub fn read_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// Short local timestamp `YYYYMMDD-HHMMSS`.
pub fn timestamp() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    // Convert to local time through the OS-free civil algorithm.
    civil_from_unix(seconds as i64, local_offset_seconds())
}

fn local_offset_seconds() -> i64 {
    // The app records timestamps elsewhere; here a fixed offset is not
    // assumed, so use the UTC civil time (stable in logs).
    0
}

fn civil_from_unix(unix: i64, offset: i64) -> String {
    let seconds = unix + offset;
    let days = seconds.div_euclid(86_400);
    let rem = seconds.rem_euclid(86_400);
    let (year, month, day) = date_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Howard Hinnant's `civil_from_days`.
fn date_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Poll a child process without blocking.
pub fn child_exited(child: &mut Child) -> bool {
    matches!(child.try_wait(), Ok(Some(_)))
}
