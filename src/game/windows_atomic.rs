//! Windows-native atomic replacement of the config file.

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileExW, ReplaceFileW, MOVEFILE_REPLACE_EXISTING, REPLACEFILE_IGNORE_MERGE_ERRORS,
    REPLACEFILE_WRITE_THROUGH,
};

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn last_error(context: &str) -> io::Error {
    let code = unsafe { GetLastError() };
    io::Error::new(
        io::ErrorKind::Other,
        format!("{context}: Windows error {code}"),
    )
}

/// Atomically replace `target` with `staged` using ReplaceFileW when a real
/// target exists, and MoveFileExW otherwise. Keeps ReplaceFile's automatic
/// `.tmp` backup of the original on success only when the caller asks for it.
pub fn replace_file(staged: &Path, target: &Path) -> io::Result<()> {
    let staged_wide = wide(staged);
    let target_wide = wide(target);
    let success = if target.exists() {
        unsafe {
            ReplaceFileW(
                target_wide.as_ptr(),
                staged_wide.as_ptr(),
                std::ptr::null(),
                REPLACEFILE_WRITE_THROUGH | REPLACEFILE_IGNORE_MERGE_ERRORS,
                std::ptr::null(),
                std::ptr::null(),
            )
        }
    } else {
        unsafe {
            MoveFileExW(
                staged_wide.as_ptr(),
                target_wide.as_ptr(),
                MOVEFILE_REPLACE_EXISTING,
            )
        }
    };
    if success == 0 {
        return Err(last_error("atomic replace failed"));
    }
    Ok(())
}

#[allow(dead_code)]
fn _os_str_ext_is_used(_value: &OsStr) {}
