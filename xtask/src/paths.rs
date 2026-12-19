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
/// checkout (an OS file lock) plus this process (a mutex for threads).
pub fn build_lock(context: &Context, run: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    static LOCAL: Mutex<()> = Mutex::new(());
    let _local = LOCAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let path = context.lock_file();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("lock dir: {error}"))?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|error| format!("open {}: {error}", path.display()))?;
    let _os_lock = OsFileLock::exclusive(&file)?;
    run()
}

struct OsFileLock<'a> {
    file: &'a std::fs::File,
}

impl<'a> OsFileLock<'a> {
    fn exclusive(file: &'a std::fs::File) -> Result<Self, String> {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::LockFileEx;
            let handle = std::ptr::with_exposed_provenance_mut::<std::ffi::c_void>(file.as_raw_handle() as usize);
            let mut overlapped = unsafe { std::mem::zeroed() };
            let ok = unsafe {
                LockFileEx(
                    handle,
                    windows_sys::Win32::Storage::FileSystem::LOCKFILE_EXCLUSIVE_LOCK,
                    0,
                    1,
                    0,
                    &mut overlapped,
                )
            };
            if ok == 0 {
                return Err("another xtask build holds the lock".to_string());
            }
        }
        #[cfg(not(windows))]
        {
            let _ = file;
        }
        Ok(Self { file })
    }
}

impl Drop for OsFileLock<'_> {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::UnlockFileEx;
            let handle = std::ptr::with_exposed_provenance_mut::<std::ffi::c_void>(self.file.as_raw_handle() as usize);
            let mut overlapped = unsafe { std::mem::zeroed() };
            unsafe { UnlockFileEx(handle, 0, 1, 0, &mut overlapped) };
        }
    }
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


#[allow(dead_code)]
fn _uses_io(mut reader: impl Read, mut writer: impl Write) {
    let _ = std::io::copy(&mut reader, &mut writer);
}