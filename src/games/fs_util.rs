//! Small filesystem, formatting, and Windows-specific helpers shared by the
//! games / mods / playsets / launch workstreams.

use crate::contracts::{AppError, AppResult, ErrorKind};
use std::env;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = FNV_OFFSET;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

pub fn revision_of_bytes(bytes: Option<&[u8]>) -> String {
    match bytes {
        None => "missing".to_string(),
        Some(bytes) => format!("{}:{:016x}", bytes.len(), fnv1a64(bytes)),
    }
}

pub fn file_revision(path: &Path) -> AppResult<String> {
    match fs::read(path) {
        Ok(bytes) => Ok(revision_of_bytes(Some(&bytes))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok("missing".to_string()),
        Err(error) => Err(AppError::path(path, error)),
    }
}

pub fn read_bytes_optional(path: &Path) -> AppResult<(Option<Vec<u8>>, String)> {
    match fs::read(path) {
        Ok(bytes) => {
            let revision = revision_of_bytes(Some(&bytes));
            Ok((Some(bytes), revision))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Ok((None, revision_of_bytes(None)))
        }
        Err(error) => Err(AppError::path(path, error)),
    }
}

pub fn read_text(path: &Path) -> AppResult<String> {
    let bytes = fs::read(path).map_err(|error| AppError::path(path, error))?;
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    String::from_utf8(bytes.to_vec()).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("{}: {error}", path.display()),
        )
    })
}

pub fn clean_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut output = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !output.pop() {
                    output.push("..");
                }
            }
            other => output.push(other.as_os_str()),
        }
    }
    output
}

pub fn resolve_relative(base: &Path, raw: &str) -> PathBuf {
    let expanded = expand_environment_variables(raw).replace('/', "\\");
    let path = PathBuf::from(expanded);
    if path.is_absolute() {
        clean_path(&path)
    } else {
        clean_path(&base.join(path))
    }
}

fn known_folder_documents() -> String {
    if let Ok(value) = env::var("PDX_DOCUMENTS") {
        if !value.trim().is_empty() {
            return value;
        }
    }
    let profile = env::var("USERPROFILE").unwrap_or_default();
    let candidate = Path::new(&profile).join("Documents");
    if candidate.is_dir() {
        return candidate.to_string_lossy().into_owned();
    }
    if let Ok(one_drive) = env::var("OneDrive") {
        let candidate = Path::new(&one_drive).join("Documents");
        if candidate.is_dir() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    candidate.to_string_lossy().into_owned()
}

/// Expand Paradox's path tokens. `%USER_DOCUMENTS%`, `%DOCUMENTS%`, and
/// `${USER_DOCUMENTS}` are all treated as the current user's Documents folder.
pub fn expand_environment_variables(input: &str) -> String {
    let documents = known_folder_documents();
    let user_profile = env::var("USERPROFILE").unwrap_or_default();
    let local_app_data = env::var("LOCALAPPDATA").unwrap_or_default();
    let app_data = env::var("APPDATA").unwrap_or_default();
    let mut output = input.to_string();
    for (token, replacement) in [
        ("%USER_DOCUMENTS%", documents.as_str()),
        ("${USER_DOCUMENTS}", documents.as_str()),
        ("%DOCUMENTS%", documents.as_str()),
        ("%USERPROFILE%", user_profile.as_str()),
        ("${USERPROFILE}", user_profile.as_str()),
        ("%LOCALAPPDATA%", local_app_data.as_str()),
        ("%APPDATA%", app_data.as_str()),
    ] {
        output = replace_case_insensitive(&output, token, replacement);
    }
    output
}

fn replace_case_insensitive(haystack: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return haystack.to_string();
    }
    let haystack_lower = haystack.to_ascii_lowercase();
    let needle_lower = needle.to_ascii_lowercase();
    let mut result = String::with_capacity(haystack.len());
    let mut cursor = 0usize;
    while let Some(offset) = haystack_lower[cursor..].find(&needle_lower) {
        let start = cursor + offset;
        result.push_str(&haystack[cursor..start]);
        result.push_str(replacement);
        cursor = start + needle.len();
    }
    result.push_str(&haystack[cursor..]);
    result
}

pub fn same_path(left: &Path, right: &Path) -> bool {
    norm_key(left) == norm_key(right)
}

pub fn norm_key(path: &Path) -> String {
    let mut text = clean_path(path).to_string_lossy().replace('/', "\\");
    while text.len() > 3 && text.ends_with('\\') {
        text.pop();
    }
    text.to_lowercase()
}

pub fn contains_non_ascii(value: &str) -> bool {
    value.chars().any(|ch| ch as u32 > 0x7F)
}

pub fn now_iso() -> String {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    utc_iso(duration.as_secs() as i64)
}

pub fn utc_iso(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = seconds_of_day / 3600;
    let minute = (seconds_of_day % 3600) / 60;
    let second = seconds_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    (year, month as u32, day as u32)
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

pub fn new_uuid() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let counter = u64::from(ID_COUNTER.fetch_add(1, Ordering::Relaxed));
    let seed = format!("{}:{}:{}", std::process::id(), now, counter);
    let first = fnv1a64(seed.as_bytes());
    let second = fnv1a64(format!("pdxnext:{seed}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&first.to_le_bytes());
    bytes[8..].copy_from_slice(&second.to_le_bytes());
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

pub fn size_of_path(path: &Path) -> u64 {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return 0;
    };
    if metadata.is_file() {
        return metadata.len();
    }
    if !metadata.is_dir() {
        return 0;
    }
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                if let Ok(meta) = entry.metadata() {
                    total = total.saturating_add(meta.len());
                }
            }
        }
    }
    total
}

pub fn read_dir_sorted(path: &Path) -> Vec<fs::DirEntry> {
    let Ok(entries) = fs::read_dir(path) else {
        return Vec::new();
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    entries
}

/// Find an entry whose name matches ASCII case-insensitively.
pub fn find_child_ci(parent: &Path, name: &str) -> Option<PathBuf> {
    let wanted = name.to_ascii_lowercase();
    for entry in read_dir_sorted(parent) {
        if entry.file_name().to_string_lossy().to_ascii_lowercase() == wanted {
            return Some(entry.path());
        }
    }
    None
}

pub fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
fn replace_file_windows(staged: &Path, target: &Path) -> io::Result<()> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Storage::FileSystem::{
        ReplaceFileW, REPLACEFILE_IGNORE_MERGE_ERRORS, REPLACEFILE_WRITE_THROUGH,
    };
    let staged_wide = wide(staged);
    let target_wide = wide(target);
    if !target.exists() {
        return move_over(&staged_wide, &target_wide);
    }
    // `ReplaceFileW` deletes the replaced file after swapping it in. Windows can
    // refuse that deletion with ERROR_UNABLE_TO_REMOVE_REPLACED (1175) when the
    // old file is momentarily locked by an indexer or another handle, which used
    // to surface as a random "替换 playsets.json 失败" during saves.
    let mut code = 0u32;
    for attempt in 0..3u64 {
        let success = unsafe {
            ReplaceFileW(
                target_wide.as_ptr(),
                staged_wide.as_ptr(),
                std::ptr::null(),
                REPLACEFILE_WRITE_THROUGH | REPLACEFILE_IGNORE_MERGE_ERRORS,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        if success != 0 {
            return Ok(());
        }
        code = unsafe { GetLastError() };
        if !is_transient_replace_error(code) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15 * (attempt + 1)));
    }
    // Fall back to a rename-over: it is atomic on NTFS and never has to delete
    // the replaced file, so a transient lock cannot fail the write.
    match move_over(&staged_wide, &target_wide) {
        Ok(()) => Ok(()),
        Err(fallback) => Err(io::Error::new(
            io::ErrorKind::Other,
            format!("Windows atomic replace failed (error {code}): {fallback}"),
        )),
    }
}

#[cfg(windows)]
fn move_over(staged: &[u16], target: &[u16]) -> io::Result<()> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let success = unsafe {
        MoveFileExW(
            staged.as_ptr(),
            target.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if success == 0 {
        let code = unsafe { GetLastError() };
        return Err(io::Error::new(
            io::ErrorKind::Other,
            format!("rename-over failed (error {code})"),
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn is_transient_replace_error(code: u32) -> bool {
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
        ERROR_UNABLE_TO_REMOVE_REPLACED,
    };
    matches!(
        code,
        ERROR_UNABLE_TO_REMOVE_REPLACED
            | ERROR_SHARING_VIOLATION
            | ERROR_LOCK_VIOLATION
            | ERROR_ACCESS_DENIED
    )
}

#[cfg(not(windows))]
fn replace_file_windows(staged: &Path, target: &Path) -> io::Result<()> {
    fs::rename(staged, target)
}

/// Write a file atomically: temp file in the same directory, flush + sync,
/// optional conflict check, optional `.bak` copy, then Windows replace API.
/// Returns the new revision string.
pub fn atomic_write(
    target: &Path,
    bytes: &[u8],
    expected_revision: Option<&str>,
    backup: bool,
) -> AppResult<String> {
    let parent = target.parent().ok_or_else(|| {
        AppError::new(
            ErrorKind::Path,
            format!("{} has no parent", target.display()),
        )
    })?;
    fs::create_dir_all(parent).map_err(|error| AppError::path(parent, error))?;

    let (existing, current_revision) = read_bytes_optional(target)?;
    if let Some(expected) = expected_revision {
        if expected != current_revision {
            return Err(AppError::new(
                ErrorKind::Conflict,
                format!("{} 已被其他程序修改，请重新加载", target.display()),
            ));
        }
    }

    let file_name = target.file_name().and_then(OsStr::to_str).unwrap_or("file");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp = parent.join(format!(".{file_name}.{}-{stamp}.tmp", std::process::id()));
    let write_result = (|| -> io::Result<()> {
        let mut file = File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp);
        return Err(AppError::io(
            format!("写入临时文件 {}", temp.display()),
            error,
        ));
    }

    let (_, recheck) = read_bytes_optional(target)?;
    if let Some(expected) = expected_revision {
        if expected != recheck {
            let _ = fs::remove_file(&temp);
            return Err(AppError::new(
                ErrorKind::Conflict,
                format!("{} 在保存前被其他程序修改", target.display()),
            ));
        }
    }
    if backup {
        if let Some(existing) = existing.as_deref() {
            let backup_path = PathBuf::from(format!("{}.bak", target.display()));
            let _ = fs::write(backup_path, existing);
        }
    }
    if let Err(error) = replace_file_windows(&temp, target) {
        let _ = fs::remove_file(&temp);
        return Err(AppError::io(format!("替换 {}", target.display()), error));
    }
    Ok(revision_of_bytes(Some(bytes)))
}

pub fn copy_dir_recursive(source: &Path, destination: &Path) -> AppResult<()> {
    fs::create_dir_all(destination).map_err(|error| AppError::path(destination, error))?;
    for entry in read_dir_sorted(source) {
        let from = entry.path();
        let to = destination.join(entry.file_name());
        let kind = entry
            .file_type()
            .map_err(|error| AppError::path(&from, error))?;
        if kind.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if kind.is_file() {
            fs::copy(&from, &to).map_err(|error| AppError::path(&to, error))?;
        }
    }
    Ok(())
}

pub fn unique_path(base: &Path) -> PathBuf {
    if !base.exists() {
        return base.to_path_buf();
    }
    let parent = base.parent().unwrap_or_else(|| Path::new("."));
    let name = base.file_name().and_then(OsStr::to_str).unwrap_or("data");
    for index in 2..1000 {
        let candidate = parent.join(format!("{name} ({index})"));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!(
        "{name} ({})",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    ))
}
