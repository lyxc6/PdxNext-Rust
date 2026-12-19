//! Filesystem change signals and incremental scan bookkeeping.
//!
//! The registry in this environment has no `notify` (its macOS dependency is
//! absent offline), so the watcher uses Windows' native
//! `ReadDirectoryChangesW`. Events are only hints: the scanner always compares
//! `(size, mtime)` against [`crate::store::repo::ScanRepo`], so a missed event
//! converges on the next scan and an event storm only causes one rescan.

use super::repo::{ScanRepo, ScanState};
use super::Store;
use crate::contracts::AppResult;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

/// One batch of paths that changed under a watched root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanSignal {
    pub root: PathBuf,
    pub paths: Vec<PathBuf>,
}

/// A file as seen by a scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSnapshot {
    pub path: PathBuf,
    pub size: u64,
    pub mtime: i64,
    pub hash: Option<String>,
}

impl FileSnapshot {
    /// Snapshot one path; `hash` is filled lazily by [`hash_file`].
    pub fn read(path: &Path) -> std::io::Result<Self> {
        let metadata = fs::metadata(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            size: metadata.len(),
            mtime: metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_millis() as i64)
                .unwrap_or(0),
            hash: None,
        })
    }
}

/// SHA-256 of a file's contents, streamed (used only when size/mtime changed).
pub fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// Compare on-disk files with the persisted scan state and return only the
/// new or changed entries. Paths that disappeared are returned separately by
/// [`prune_missing`].
pub fn changed_files(
    store: &Store,
    kind: &str,
    files: &[FileSnapshot],
) -> AppResult<Vec<FileSnapshot>> {
    let repo = ScanRepo::new(store.clone());
    let known = repo.list(kind)?;
    let known: std::collections::HashMap<&str, &ScanState> = known
        .iter()
        .map(|state| (state.path.as_str(), state))
        .collect();
    let mut changed = Vec::new();
    for file in files {
        let path = file.path.to_string_lossy();
        match known.get(path.as_ref()) {
            Some(state) if state.size == file.size && state.mtime == file.mtime => {}
            _ => changed.push(file.clone()),
        }
    }
    Ok(changed)
}

/// Persist the given snapshots as the new scan state.
pub fn record_files(store: &Store, kind: &str, files: &[FileSnapshot]) -> AppResult<()> {
    let now = ScanRepo::now();
    let states: Vec<ScanState> = files
        .iter()
        .map(|file| ScanState {
            path: file.path.to_string_lossy().into_owned(),
            kind: kind.to_string(),
            size: file.size,
            mtime: file.mtime,
            hash: file.hash.clone(),
            scanned_at: now,
        })
        .collect();
    ScanRepo::new(store.clone()).put_many(&states)
}

/// Forget scan state for paths that no longer exist.
pub fn prune_missing(store: &Store, existing: &[PathBuf]) -> AppResult<usize> {
    let existing: HashSet<String> = existing
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    ScanRepo::new(store.clone()).prune_missing(&existing)
}

/// Directory watcher backed by `ReadDirectoryChangesW`.
pub struct DirectoryWatcher {
    stop: Arc<AtomicBool>,
    handles: Vec<usize>,
    receiver: Receiver<ScanSignal>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl DirectoryWatcher {
    /// Watch every directory in `roots` recursively.
    pub fn watch(roots: &[PathBuf]) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        let mut handles = Vec::new();
        let mut threads = Vec::new();
        for root in roots {
            let handle = imp::open_directory(root)?;
            let raw = handle as usize;
            handles.push(raw);
            let root = root.clone();
            let stop = Arc::clone(&stop);
            let sender = sender.clone();
            threads.push(std::thread::Builder::new().name("pdxnext-dir-watch".into()).spawn(
                move || imp::watch_loop(raw, root, sender, stop),
            )?);
        }
        Ok(Self {
            stop,
            handles,
            receiver,
            threads,
        })
    }

    /// Wait for one signal.
    pub fn recv(&self) -> Option<ScanSignal> {
        self.receiver.recv().ok()
    }

    /// Wait for one signal at most `timeout`.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<ScanSignal> {
        self.receiver.recv_timeout(timeout).ok()
    }

    /// Wait for the first signal, then merge everything that arrives within
    /// `quiet` so a burst of file writes becomes one rescan.
    pub fn recv_batch(&self, quiet: Duration) -> Option<ScanSignal> {
        let mut batch = self.receiver.recv().ok()?;
        loop {
            match self.receiver.recv_timeout(quiet) {
                Ok(mut next) => {
                    if next.root == batch.root {
                        batch.paths.append(&mut next.paths);
                    }
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        batch.paths.sort();
        batch.paths.dedup();
        Some(batch)
    }
}

impl Drop for DirectoryWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for handle in &self.handles {
            imp::cancel(*handle);
        }
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::ScanSignal;
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::Sender;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY,
        FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
        FILE_NOTIFY_CHANGE_SIZE, FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::CancelIoEx;

    pub(super) fn open_directory(path: &std::path::Path) -> std::io::Result<HANDLE> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        Ok(handle)
    }

    pub(super) fn cancel(handle: usize) {
        unsafe {
            CancelIoEx(handle as HANDLE, std::ptr::null());
        }
    }

    pub(super) fn watch_loop(
        handle: usize,
        root: PathBuf,
        sender: Sender<ScanSignal>,
        stop: std::sync::Arc<AtomicBool>,
    ) {
        let handle = handle as HANDLE;
        let mut buffer = vec![0u8; 16 * 1024];
        loop {
            let mut returned = 0u32;
            let ok = unsafe {
                ReadDirectoryChangesW(
                    handle,
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as u32,
                    1,
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_DIR_NAME
                        | FILE_NOTIFY_CHANGE_LAST_WRITE
                        | FILE_NOTIFY_CHANGE_SIZE,
                    &mut returned,
                    std::ptr::null_mut(),
                    None,
                )
            };
            if ok == 0 {
                break;
            }
            if stop.load(Ordering::SeqCst) {
                break;
            }
            let paths = parse_entries(&buffer, returned);
            if !paths.is_empty() {
                let _ = sender.send(ScanSignal {
                    root: root.clone(),
                    paths,
                });
            }
        }
        unsafe {
            CloseHandle(handle);
        }
    }

    fn parse_entries(buffer: &[u8], returned: u32) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        let mut offset = 0usize;
        let end = (returned as usize).min(buffer.len());
        loop {
            if offset + std::mem::size_of::<FILE_NOTIFY_INFORMATION>() > end {
                break;
            }
            let info = unsafe { &*(buffer.as_ptr().add(offset) as *const FILE_NOTIFY_INFORMATION) };
            let name_len = info.FileNameLength as usize / 2;
            let name_ptr = info.FileName.as_ptr();
            let name = unsafe { std::slice::from_raw_parts(name_ptr, name_len) };
            paths.push(PathBuf::from(OsString::from_wide(name)));
            if info.NextEntryOffset == 0 {
                break;
            }
            offset += info.NextEntryOffset as usize;
        }
        paths
    }
}

#[cfg(not(windows))]
mod imp {
    use super::ScanSignal;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use std::sync::mpsc::Sender;

    pub(super) fn open_directory(_path: &std::path::Path) -> std::io::Result<usize> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "目录监听仅在 Windows 上实现",
        ))
    }

    pub(super) fn cancel(_handle: usize) {}

    pub(super) fn watch_loop(
        _handle: usize,
        _root: PathBuf,
        _sender: Sender<ScanSignal>,
        _stop: Arc<AtomicBool>,
    ) {
    }
}
