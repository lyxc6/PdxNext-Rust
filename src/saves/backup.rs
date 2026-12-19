//! Backup, restore, trash and explicit cleanup for local save files.
//!
//! Backups are plain files paired with a `.bak.json` sidecar containing the
//! original path, size, SHA-256 and lightweight save metadata. Restores always
//! create a new timestamped copy; originals are never overwritten.

use super::container::{format_system_time, read_save_summary};
use super::save_id_for_path;
use crate::contracts::{AppError, AppResult, ErrorKind, GameInstallation, SaveEntry};
use crate::games::fs_util::{fnv1a64, norm_key, now_iso, read_dir_sorted};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_BACKUP_QUOTA_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const MAX_BACKUPS_PER_GAME: usize = 200;
pub const DEFAULT_CLEANUP_KEEP: usize = 10;
pub const SIDECAR_SCHEMA_VERSION: u32 = 1;
const BACKUP_ROOT_FOLDER: &str = "save-backups";
const TRASH_FOLDER: &str = "trash";
const COPY_BUFFER_BYTES: usize = 64 * 1024;
const MAX_COLLISION_ATTEMPTS: usize = 1000;

// The file stays in place; its open handle owns the lock and releases it on exit.
fn lock_backup_store(data_root: &Path) -> AppResult<File> {
    let root = backup_root(data_root);
    fs::create_dir_all(&root).map_err(|error| AppError::path(&root, error))?;
    let path = root.join(".operations.lock");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    #[cfg(windows)]
    let file = {
        let started = std::time::Instant::now();
        loop {
            match options.open(&path) {
                Ok(file) => break file,
                Err(error)
                    if matches!(error.raw_os_error(), Some(5 | 32))
                        && started.elapsed() < std::time::Duration::from_secs(5) =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(error) => return Err(AppError::path(&path, error)),
            }
        }
    };
    #[cfg(not(windows))]
    let file = options.open(&path).map_err(|error| AppError::path(&path, error))?;
    Ok(file)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupQuota {
    pub limit_bytes: u64,
    pub used_bytes: u64,
    pub exceeded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupUsage {
    pub total_bytes: u64,
    pub backup_count: usize,
    pub trash_count: usize,
    pub quota: BackupQuota,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRecord {
    pub id: String,
    pub game_id: String,
    pub backup_path: PathBuf,
    pub sidecar_path: PathBuf,
    pub original_path: PathBuf,
    pub original_file_name: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub game_version: Option<String>,
    pub game_date: Option<String>,
    pub save_name: Option<String>,
    pub created_utc: String,
    pub in_trash: bool,
    pub parse_error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Sidecar {
    schema_version: u32,
    #[serde(default, alias = "original_path")]
    original_path: String,
    #[serde(default, alias = "original_file_name")]
    original_file_name: String,
    #[serde(default, alias = "size_bytes")]
    size_bytes: u64,
    #[serde(default)]
    sha256: String,
    #[serde(default, alias = "game_id")]
    game_id: String,
    #[serde(default, alias = "game_version")]
    game_version: Option<String>,
    #[serde(default, alias = "game_date")]
    game_date: Option<String>,
    #[serde(default, alias = "save_name")]
    save_name: Option<String>,
    #[serde(default, alias = "created_utc")]
    created_utc: String,
}

pub fn backup_quota_bytes() -> u64 {
    DEFAULT_BACKUP_QUOTA_BYTES
}

pub fn backup_root(data_root: &Path) -> PathBuf {
    data_root.join(BACKUP_ROOT_FOLDER)
}

fn safe_component(raw: &str, fallback: &str, max_chars: usize) -> String {
    let mut output = String::new();
    for ch in raw.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            output.push('_');
        } else {
            output.push(ch);
        }
    }
    let mut trimmed = output
        .trim_end_matches(['.', ' '])
        .chars()
        .take(max_chars)
        .collect::<String>();
    if trimmed.trim().is_empty() {
        trimmed = fallback.to_string();
    }
    let stem = trimmed
        .split('.')
        .next()
        .unwrap_or(&trimmed)
        .to_ascii_uppercase();
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem.as_str()) {
        trimmed.insert(0, '_');
    }
    trimmed
}

fn split_name_extension(file_name: &str) -> (String, String) {
    let path = Path::new(file_name);
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| format!(".{}", value.trim_start_matches('.')))
        .unwrap_or_default();
    let stem = if extension.is_empty() {
        file_name.to_string()
    } else {
        let suffix_len = extension.chars().count();
        let count = file_name.chars().count().saturating_sub(suffix_len);
        file_name.chars().take(count).collect()
    };
    (stem, extension)
}

fn safe_file_name(file_name: &str, max_chars: usize) -> String {
    let (stem, extension) = split_name_extension(file_name);
    let extension = if extension.chars().count() > 16 {
        String::new()
    } else {
        extension
    };
    let budget = max_chars.saturating_sub(extension.chars().count());
    let clean_stem = safe_component(&stem, "save", budget.max(8));
    format!("{clean_stem}{extension}")
}

fn with_suffix(file_name: &str, suffix: &str, max_chars: usize) -> String {
    let (stem, extension) = split_name_extension(file_name);
    let extension = if extension.chars().count() > 16 {
        String::new()
    } else {
        extension
    };
    let budget = max_chars.saturating_sub(extension.chars().count() + suffix.chars().count());
    let clean_stem = safe_component(&stem, "save", budget.max(1));
    format!("{clean_stem}{suffix}{extension}")
}

pub fn backup_dir_for_game(data_root: &Path, game_id: &str) -> PathBuf {
    backup_root(data_root).join(safe_component(game_id, "game", 64).to_ascii_lowercase())
}

pub fn trash_dir_for_game(data_root: &Path, game_id: &str) -> PathBuf {
    backup_root(data_root)
        .join(TRASH_FOLDER)
        .join(safe_component(game_id, "game", 64).to_ascii_lowercase())
}

fn sidecar_path_for(backup_path: &Path) -> PathBuf {
    let mut value: OsString = backup_path.as_os_str().to_os_string();
    value.push(".json");
    PathBuf::from(value)
}

pub fn backup_id_for_path(path: &Path) -> String {
    format!("backup-{:016x}", fnv1a64(norm_key(path).as_bytes()))
}

fn compact_stamp(iso: &str, with_seconds: bool) -> String {
    let mut digits = String::new();
    for ch in iso.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
        }
        if digits.len() >= if with_seconds { 14 } else { 12 } {
            break;
        }
    }
    if digits.len() >= 14 {
        format!(
            "{}-{}",
            &digits[0..8],
            &digits[8..if with_seconds { 14 } else { 12 }]
        )
    } else if digits.len() >= 12 {
        format!("{}-{}", &digits[0..8], &digits[8..12])
    } else {
        "19700101-000000"
            .chars()
            .take(if with_seconds { 15 } else { 13 })
            .collect()
    }
}

fn now_iso_precise() -> String {
    let now = SystemTime::now();
    let base = format_system_time(now);
    let nanos = now
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    base.strip_suffix('Z')
        .map(|prefix| format!("{prefix}.{nanos:09}Z"))
        .unwrap_or(base)
}

fn unique_stamped_path(directory: &Path, stamp: &str, file_name: &str, extension: &str) -> PathBuf {
    let safe = safe_file_name(file_name, 120);
    for index in 1..=MAX_COLLISION_ATTEMPTS {
        let suffix = if index == 1 {
            String::new()
        } else {
            format!("-{index}")
        };
        let candidate = directory.join(format!("{stamp}__{safe}{suffix}{extension}"));
        if !candidate.exists() && !sidecar_path_for(&candidate).exists() {
            return candidate;
        }
    }
    directory.join(format!(
        "{stamp}__{safe}-{}{extension}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ))
}

fn sha256_file(path: &Path) -> AppResult<String> {
    let mut file = File::open(path).map_err(|error| AppError::path(path, error))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; COPY_BUFFER_BYTES];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| AppError::io(format!("读取 {}", path.display()), error))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn copy_and_hash(source: &Path, destination: &Path) -> AppResult<(u64, String)> {
    let mut input = File::open(source).map_err(|error| AppError::path(source, error))?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|error| AppError::path(destination, error))?;
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut buffer = [0u8; COPY_BUFFER_BYTES];
    let result: io::Result<()> = (|| {
        loop {
            let read = input.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            output.write_all(&buffer[..read])?;
            hasher.update(&buffer[..read]);
            total = total.saturating_add(read as u64);
        }
        output.flush()?;
        output.sync_all()
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(destination);
        return Err(AppError::io(format!("复制 {source:?}"), error));
    }
    Ok((
        total,
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    ))
}

fn write_json_file(path: &Path, bytes: &[u8]) -> AppResult<()> {
    let parent = path.parent().ok_or_else(|| {
        AppError::new(
            ErrorKind::Path,
            format!("路径没有父目录: {}", path.display()),
        )
    })?;
    let temp = parent.join(format!(
        ".{}.{}-{}.tmp",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("sidecar"),
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let write_result = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp);
        return Err(AppError::io(format!("写入 {}", path.display()), error));
    }
    if let Err(error) = move_file_no_replace(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(AppError::io(format!("提交 {}", path.display()), error));
    }
    Ok(())
}

#[cfg(windows)]
fn move_file_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    fn wide(path: &Path) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }
    let source_wide = wide(source);
    let destination_wide = wide(destination);
    let success = unsafe { MoveFileExW(source_wide.as_ptr(), destination_wide.as_ptr(), 0) };
    if success == 0 {
        let code = unsafe { GetLastError() };
        let kind = if matches!(code, 80 | 183) {
            io::ErrorKind::AlreadyExists
        } else {
            io::ErrorKind::Other
        };
        return Err(io::Error::new(
            kind,
            format!("MoveFileExW failed (error {code})"),
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn move_file_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    if destination.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination exists",
        ));
    }
    fs::rename(source, destination)
}

fn write_sidecar(path: &Path, sidecar: &Sidecar) -> AppResult<()> {
    let mut bytes = serde_json::to_vec_pretty(sidecar).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("序列化备份侧写失败: {error}"),
        )
    })?;
    bytes.push(b'\n');
    write_json_file(path, &bytes)
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn sidecar_to_record(
    backup_path: &Path,
    sidecar_path: &Path,
    root: &Path,
    sidecar: Sidecar,
) -> BackupRecord {
    let metadata = fs::metadata(backup_path).ok();
    let actual_size = metadata.as_ref().map(|meta| meta.len());
    let size_bytes = actual_size.unwrap_or(sidecar.size_bytes);
    let mtime = metadata
        .as_ref()
        .and_then(|meta| meta.modified().ok())
        .map(format_system_time)
        .unwrap_or_default();
    let relative = backup_path.strip_prefix(root).unwrap_or(backup_path);
    let in_trash = relative
        .components()
        .next()
        .and_then(|component| component.as_os_str().to_str())
        .map(|value| value.eq_ignore_ascii_case(TRASH_FOLDER))
        .unwrap_or(false);
    let mut game_id = sidecar.game_id.trim().to_string();
    if game_id.is_empty() {
        game_id = backup_path
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or("unknown")
            .to_string();
    }
    let sha256 = sidecar.sha256.trim().to_string();
    let original_text = sidecar.original_path.trim();
    let original_path = if original_text.is_empty() {
        PathBuf::new()
    } else {
        PathBuf::from(original_text)
    };
    let original_file_name = if sidecar.original_file_name.trim().is_empty() {
        original_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("save")
            .to_string()
    } else {
        sidecar.original_file_name.trim().to_string()
    };
    let mut parse_error = None;
    if sidecar.schema_version != SIDECAR_SCHEMA_VERSION {
        parse_error = Some(format!("不支持的备份侧写版本 {}", sidecar.schema_version));
    } else if sha256.is_empty() {
        parse_error = Some("备份侧写缺少 sha256".to_string());
    } else if !is_sha256_hex(&sha256) {
        parse_error = Some("备份侧写的 sha256 不是 64 位十六进制值".to_string());
    } else if original_text.is_empty() {
        parse_error = Some("备份侧写缺少原始路径".to_string());
    } else if !original_path.is_absolute() {
        parse_error = Some("备份侧写中的原始路径不是绝对路径".to_string());
    } else if actual_size.is_some_and(|actual| actual != sidecar.size_bytes) {
        parse_error = Some(format!(
            "备份正文大小与侧写不一致（侧写 {} 字节，实际 {} 字节）",
            sidecar.size_bytes,
            actual_size.unwrap_or_default()
        ));
    };
    BackupRecord {
        id: backup_id_for_path(backup_path),
        game_id,
        backup_path: backup_path.to_path_buf(),
        sidecar_path: sidecar_path.to_path_buf(),
        original_path,
        original_file_name,
        size_bytes,
        sha256,
        game_version: sidecar
            .game_version
            .filter(|value| !value.trim().is_empty()),
        game_date: sidecar.game_date.filter(|value| !value.trim().is_empty()),
        save_name: sidecar.save_name.filter(|value| !value.trim().is_empty()),
        created_utc: if sidecar.created_utc.trim().is_empty() {
            mtime
        } else {
            sidecar.created_utc
        },
        in_trash,
        parse_error,
    }
}

fn orphan_record(backup_path: &Path, root: &Path, reason: &str) -> BackupRecord {
    let metadata = fs::metadata(backup_path).ok();
    let mtime = metadata
        .as_ref()
        .and_then(|meta| meta.modified().ok())
        .map(format_system_time)
        .unwrap_or_default();
    let relative = backup_path.strip_prefix(root).unwrap_or(backup_path);
    let in_trash = relative
        .components()
        .next()
        .and_then(|component| component.as_os_str().to_str())
        .map(|value| value.eq_ignore_ascii_case(TRASH_FOLDER))
        .unwrap_or(false);
    let game_id = backup_path
        .parent()
        .and_then(|parent| parent.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("unknown")
        .to_string();
    BackupRecord {
        id: backup_id_for_path(backup_path),
        game_id,
        backup_path: backup_path.to_path_buf(),
        sidecar_path: sidecar_path_for(backup_path),
        original_path: PathBuf::new(),
        original_file_name: backup_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("backup.bak")
            .to_string(),
        size_bytes: metadata.as_ref().map(|meta| meta.len()).unwrap_or(0),
        sha256: String::new(),
        game_version: None,
        game_date: None,
        save_name: None,
        created_utc: mtime,
        in_trash,
        parse_error: Some(reason.to_string()),
    }
}

fn walk_files(directory: &Path, depth: usize, output: &mut Vec<PathBuf>) {
    if depth > 12 {
        return;
    }
    for entry in read_dir_sorted(directory) {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_file() {
            output.push(path);
        } else if kind.is_dir() {
            walk_files(&path, depth + 1, output);
        }
    }
}

struct BackupScan {
    records: Vec<BackupRecord>,
    orphan_sidecars: Vec<PathBuf>,
    temp_files: Vec<PathBuf>,
}

fn scan_contents(data_root: &Path) -> BackupScan {
    let root = backup_root(data_root);
    let mut files = Vec::new();
    walk_files(&root, 0, &mut files);
    let mut by_key: HashMap<String, PathBuf> = HashMap::new();
    for path in &files {
        by_key.insert(norm_key(path), path.clone());
    }
    let mut records = Vec::new();
    let mut orphan_sidecars = Vec::new();
    let mut temp_files = Vec::new();
    for path in &files {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name.ends_with(".tmp") {
            temp_files.push(path.clone());
            continue;
        }
        if name.ends_with(".bak.json") {
            let text = path.to_string_lossy();
            let body_path = PathBuf::from(text.strip_suffix(".json").unwrap_or(&text));
            let body_key = norm_key(&body_path);
            if !by_key.contains_key(&body_key) {
                orphan_sidecars.push(path.clone());
            }
            continue;
        }
        if !name.ends_with(".bak") {
            continue;
        }
        let sidecar_path = sidecar_path_for(path);
        let sidecar = fs::read(&sidecar_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Sidecar>(&bytes).ok());
        match sidecar {
            Some(sidecar) => records.push(sidecar_to_record(path, &sidecar_path, &root, sidecar)),
            None => records.push(orphan_record(
                path,
                &root,
                "备份缺少可解析的 .bak.json 侧写",
            )),
        }
    }
    records.sort_by(|left, right| {
        right.created_utc.cmp(&left.created_utc).then_with(|| {
            right
                .backup_path
                .to_string_lossy()
                .to_lowercase()
                .cmp(&left.backup_path.to_string_lossy().to_lowercase())
        })
    });
    BackupScan {
        records,
        orphan_sidecars,
        temp_files,
    }
}

pub fn scan_backup_records(data_root: &Path) -> AppResult<Vec<BackupRecord>> {
    Ok(scan_contents(data_root).records)
}

pub fn list_backup_records(data_root: &Path) -> AppResult<Vec<BackupRecord>> {
    scan_backup_records(data_root)
}

fn record_to_entry(record: &BackupRecord) -> SaveEntry {
    SaveEntry {
        id: record.id.clone(),
        game_id: record.game_id.clone(),
        path: record.backup_path.clone(),
        file_name: record.original_file_name.clone(),
        size_bytes: record.size_bytes,
        modified: record.created_utc.clone(),
        in_game_date: record.game_date.clone().unwrap_or_default(),
        version: record.game_version.clone().unwrap_or_default(),
        player: String::new(),
        country: String::new(),
        is_backup: true,
        backup_path: Some(record.backup_path.clone()),
    }
}

pub fn list_backups(data_root: &Path) -> AppResult<Vec<SaveEntry>> {
    Ok(scan_contents(data_root)
        .records
        .iter()
        .map(record_to_entry)
        .collect())
}

pub fn list_trash(data_root: &Path) -> AppResult<Vec<SaveEntry>> {
    Ok(scan_contents(data_root)
        .records
        .iter()
        .filter(|record| record.in_trash)
        .map(record_to_entry)
        .collect())
}

pub fn backup_usage(data_root: &Path) -> AppResult<BackupUsage> {
    let root = backup_root(data_root);
    let mut files = Vec::new();
    walk_files(&root, 0, &mut files);
    let mut total_bytes = 0u64;
    let mut backup_bytes = 0u64;
    let mut backup_count = 0usize;
    let mut trash_count = 0usize;
    for path in files {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !name.ends_with(".bak") {
            continue;
        }
        let size = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        total_bytes = total_bytes.saturating_add(size);
        let relative = path.strip_prefix(&root).unwrap_or(&path);
        let in_trash = relative
            .components()
            .next()
            .and_then(|component| component.as_os_str().to_str())
            .map(|value| value.eq_ignore_ascii_case(TRASH_FOLDER))
            .unwrap_or(false);
        if in_trash {
            trash_count += 1;
        } else {
            backup_count += 1;
            backup_bytes = backup_bytes.saturating_add(size);
        }
    }
    let limit = DEFAULT_BACKUP_QUOTA_BYTES;
    Ok(BackupUsage {
        total_bytes,
        backup_count,
        trash_count,
        quota: BackupQuota {
            limit_bytes: limit,
            // Trash stays on disk but does not block new backups, matching
            // the policy of the previous launcher.
            used_bytes: backup_bytes,
            exceeded: backup_bytes > limit,
        },
    })
}

/// Count the files that an explicit cleanup would remove right now. The page
/// uses this instead of the backup count so a store containing only orphaned
/// sidecars or stale temporary files can still be cleaned.
pub fn cleanup_candidate_count(data_root: &Path, keep: usize) -> AppResult<usize> {
    let root = backup_root(data_root);
    if !root.is_dir() {
        return Ok(0);
    }
    let scan = scan_contents(data_root);
    let mut candidates = scan.temp_files.len() + scan.orphan_sidecars.len();
    let mut valid_per_game: HashMap<String, usize> = HashMap::new();
    for record in &scan.records {
        if record.parse_error.is_some() || !record.backup_path.is_file() {
            if record.backup_path.exists() {
                candidates += 1;
            }
            if record.sidecar_path.exists() {
                candidates += 1;
            }
        } else if record.in_trash {
            // Cleanup removes every Trash item, so both files are candidates.
            candidates += 1;
            if record.sidecar_path.exists() {
                candidates += 1;
            }
        } else {
            *valid_per_game
                .entry(record.game_id.to_ascii_lowercase())
                .or_default() += 1;
        }
    }
    for remaining in valid_per_game.values() {
        candidates = candidates.saturating_add(remaining.saturating_sub(keep).saturating_mul(2));
    }
    Ok(candidates)
}

fn sidecar_for_record(
    original_path: &Path,
    original_file_name: &str,
    size_bytes: u64,
    sha256: String,
    game_id: &str,
    version: Option<String>,
    date: Option<String>,
    save_name: Option<String>,
    created_utc: String,
) -> Sidecar {
    Sidecar {
        schema_version: SIDECAR_SCHEMA_VERSION,
        original_path: original_path.to_string_lossy().into_owned(),
        original_file_name: original_file_name.to_string(),
        size_bytes,
        sha256,
        game_id: game_id.to_string(),
        game_version: version.filter(|value| !value.trim().is_empty()),
        game_date: date.filter(|value| !value.trim().is_empty()),
        save_name: save_name.filter(|value| !value.trim().is_empty()),
        created_utc,
    }
}

fn copy_to_backup(
    source: &Path,
    directory: &Path,
    original_file_name: &str,
    game_id: &str,
    version: Option<String>,
    date: Option<String>,
    save_name: Option<String>,
) -> AppResult<BackupRecord> {
    fs::create_dir_all(directory).map_err(|error| AppError::path(directory, error))?;
    let source_metadata = fs::metadata(source).map_err(|error| AppError::path(source, error))?;
    if !source_metadata.is_file() {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!("不是普通文件: {}", source.display()),
        ));
    }
    let created_utc = now_iso_precise();
    let stamp = compact_stamp(&created_utc, true);
    let backup_path = unique_stamped_path(directory, &stamp, original_file_name, ".bak");
    let temp_path = directory.join(format!(
        ".{}.{}-{}.tmp",
        backup_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("backup"),
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let (size_bytes, sha256) = match copy_and_hash(source, &temp_path) {
        Ok(value) => value,
        Err(error) => {
            let _ = fs::remove_file(&temp_path);
            return Err(error);
        }
    };
    let source_unchanged = fs::metadata(source).is_ok_and(|current| {
        current.len() == size_bytes
            && current.len() == source_metadata.len()
            && current.modified().ok() == source_metadata.modified().ok()
    });
    if !source_unchanged {
        let _ = fs::remove_file(&temp_path);
        return Err(AppError::new(ErrorKind::Conflict, "存档在复制期间发生变化，请重试"));
    }
    if let Err(error) = move_file_no_replace(&temp_path, &backup_path) {
        let _ = fs::remove_file(&temp_path);
        return Err(AppError::io(
            format!("提交备份 {}", backup_path.display()),
            error,
        ));
    }
    let sidecar_path = sidecar_path_for(&backup_path);
    let sidecar = sidecar_for_record(
        source,
        original_file_name,
        size_bytes,
        sha256,
        game_id,
        version,
        date,
        save_name,
        created_utc,
    );
    if let Err(error) = write_sidecar(&sidecar_path, &sidecar) {
        let _ = fs::remove_file(&backup_path);
        let _ = fs::remove_file(&sidecar_path);
        return Err(error);
    }
    let parent = directory.parent().unwrap_or(directory);
    let root = if parent
        .file_name()
        .and_then(|name| name.to_str())
        .map(|name| name.eq_ignore_ascii_case(TRASH_FOLDER))
        .unwrap_or(false)
    {
        parent.parent().unwrap_or(parent)
    } else {
        parent
    };
    Ok(sidecar_to_record(
        &backup_path,
        &sidecar_path,
        root,
        sidecar,
    ))
}

pub(super) fn create_backup_from_entry(
    _game: &GameInstallation,
    entry: &SaveEntry,
    data_root: &Path,
) -> AppResult<SaveEntry> {
    let _lock = lock_backup_store(data_root)?;
    if !entry.path.is_file() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("源存档不存在: {}", entry.path.display()),
        ));
    }
    let summary = read_save_summary(&entry.path, None)?;
    let usage = backup_usage(data_root)?;
    let count = scan_contents(data_root)
        .records
        .iter()
        .filter(|record| {
            !record.in_trash
                && record.parse_error.is_none()
                && record.game_id.eq_ignore_ascii_case(&entry.game_id)
        })
        .count();
    if usage.quota.used_bytes.saturating_add(summary.size_bytes) > usage.quota.limit_bytes
        || count >= MAX_BACKUPS_PER_GAME
    {
        return Err(AppError::new(ErrorKind::Conflict,
            "已达备份配额（总计 2 GiB，每个游戏 200 份），请清理后重试"));
    }
    let directory = backup_dir_for_game(data_root, &entry.game_id);
    let record = copy_to_backup(
        &entry.path,
        &directory,
        &summary.file_name,
        &entry.game_id,
        Some(summary.version),
        Some(summary.in_game_date),
        Some(summary.save_name),
    )?;
    Ok(record_to_entry(&record))
}

fn remove_file_if_exists(path: &Path) -> AppResult<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AppError::path(path, error)),
    }
}

pub(super) fn trash_save_entry(
    _game: &GameInstallation,
    entry: &SaveEntry,
    data_root: &Path,
) -> AppResult<SaveEntry> {
    let _lock = lock_backup_store(data_root)?;
    if !entry.path.is_file() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("源存档不存在: {}", entry.path.display()),
        ));
    }
    let summary = read_save_summary(&entry.path, None)?;
    let directory = trash_dir_for_game(data_root, &entry.game_id);
    let record = copy_to_backup(
        &entry.path,
        &directory,
        &summary.file_name,
        &entry.game_id,
        Some(summary.version),
        Some(summary.in_game_date),
        Some(summary.save_name),
    )?;
    if let Err(error) = fs::remove_file(&entry.path) {
        let _ = fs::remove_file(&record.backup_path);
        let _ = fs::remove_file(&record.sidecar_path);
        return Err(AppError::io(
            format!("移入回收站后删除 {}", entry.path.display()),
            error,
        ));
    }
    Ok(record_to_entry(&record))
}

fn restore_candidate_name(original_file_name: &str, stamp: &str, index: usize) -> String {
    let safe = safe_file_name(original_file_name, 160);
    let (stem, extension) = split_name_extension(&safe);
    let suffix = if index == 1 {
        format!(" (恢复 {stamp})")
    } else {
        format!(" (恢复 {stamp}-{index})")
    };
    let budget = 200usize.saturating_sub(extension.chars().count() + suffix.chars().count());
    let stem = safe_component(&stem, "save", budget.max(1));
    format!("{stem}{suffix}{extension}")
}

pub fn restore_backup(backup_id: &str, data_root: &Path) -> AppResult<SaveEntry> {
    let _lock = lock_backup_store(data_root)?;
    let records = scan_contents(data_root).records;
    let record = records
        .iter()
        .find(|record| record.id == backup_id)
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, format!("未找到备份: {backup_id}")))?;
    if let Some(reason) = &record.parse_error {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!("备份 {} 无法恢复: {reason}", record.backup_path.display()),
        ));
    }
    if !record.backup_path.is_file() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("备份文件不存在: {}", record.backup_path.display()),
        ));
    }
    if record.original_path.as_os_str().is_empty() || !record.original_path.is_absolute() {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "备份侧写中的原始路径无效",
        ));
    }
    let target_directory = record
        .original_path
        .parent()
        .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "备份原始路径没有父目录"))?;
    let actual_hash = sha256_file(&record.backup_path)?;
    if !actual_hash.eq_ignore_ascii_case(record.sha256.trim()) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!(
                "备份文件校验失败: {}（期望 {}，实际 {}）",
                record.backup_path.display(),
                record.sha256,
                actual_hash
            ),
        ));
    }
    fs::create_dir_all(target_directory)
        .map_err(|error| AppError::path(target_directory, error))?;
    let original_name = if record.original_file_name.trim().is_empty() {
        record
            .original_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("save")
    } else {
        record.original_file_name.trim()
    };
    let stamp = compact_stamp(&now_iso(), false);
    let temp_path = target_directory.join(format!(
        ".pdxnext-restore-{}-{}.tmp",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let (copied_bytes, copied_hash) = match copy_and_hash(&record.backup_path, &temp_path) {
        Ok(value) => value,
        Err(error) => {
            let _ = fs::remove_file(&temp_path);
            return Err(error);
        }
    };
    if copied_bytes != record.size_bytes || !copied_hash.eq_ignore_ascii_case(record.sha256.trim())
    {
        let _ = fs::remove_file(&temp_path);
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "恢复副本的尺寸或校验值与备份侧写不一致",
        ));
    }
    let mut restored_path = None;
    for index in 1..=MAX_COLLISION_ATTEMPTS {
        let candidate = target_directory.join(restore_candidate_name(original_name, &stamp, index));
        if candidate.exists() {
            continue;
        }
        match move_file_no_replace(&temp_path, &candidate) {
            Ok(()) => {
                restored_path = Some(candidate);
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists || candidate.exists() => {
                continue;
            }
            Err(error) => {
                let _ = fs::remove_file(&temp_path);
                return Err(AppError::io(
                    format!("写入恢复副本 {}", candidate.display()),
                    error,
                ));
            }
        }
    }
    let Some(restored_path) = restored_path else {
        let _ = fs::remove_file(&temp_path);
        return Err(AppError::new(
            ErrorKind::Conflict,
            "恢复目标文件名冲突次数过多",
        ));
    };
    let summary = read_save_summary(&restored_path, None)?;
    Ok(SaveEntry {
        id: save_id_for_path(&restored_path),
        game_id: record.game_id.clone(),
        path: restored_path,
        file_name: summary.file_name,
        size_bytes: summary.size_bytes,
        modified: summary.modified,
        in_game_date: summary.in_game_date,
        version: summary.version,
        player: summary.player,
        country: summary.country,
        is_backup: false,
        backup_path: Some(record.backup_path.clone()),
    })
}

fn is_under(root: &Path, path: &Path) -> bool {
    norm_key(path).starts_with(&format!("{}\\", norm_key(root))) || norm_key(path) == norm_key(root)
}

/// Explicitly remove old backups (newest `keep` retained per game), every
/// Trash item, orphaned sidecars and stale `.tmp` files. Returns every deleted
/// path.
pub fn cleanup_backups(data_root: &Path, keep: usize) -> AppResult<Vec<String>> {
    let root = backup_root(data_root);
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let _lock = lock_backup_store(data_root)?;
    let scan = scan_contents(data_root);
    let mut deleted = Vec::new();
    let mut delete_file = |path: &Path| -> AppResult<()> {
        if !is_under(&root, path) {
            return Err(AppError::new(
                ErrorKind::Path,
                format!("拒绝清理备份目录之外的路径: {}", path.display()),
            ));
        }
        if path.exists() {
            remove_file_if_exists(path)?;
            deleted.push(path.to_string_lossy().into_owned());
        }
        Ok(())
    };

    for path in scan.temp_files.iter().chain(scan.orphan_sidecars.iter()) {
        delete_file(path)?;
    }

    let mut valid: Vec<&BackupRecord> = Vec::new();
    for record in &scan.records {
        if record.parse_error.is_some() || !record.backup_path.is_file() {
            delete_file(&record.backup_path)?;
            if record.sidecar_path.exists() {
                delete_file(&record.sidecar_path)?;
            }
        } else if record.in_trash {
            delete_file(&record.backup_path)?;
            if record.sidecar_path.exists() {
                delete_file(&record.sidecar_path)?;
            }
        } else {
            valid.push(record);
        }
    }
    let mut grouped: BTreeMap<String, Vec<&BackupRecord>> = BTreeMap::new();
    for record in valid {
        grouped
            .entry(record.game_id.to_ascii_lowercase())
            .or_default()
            .push(record);
    }
    for mut records in grouped.into_values() {
        records.sort_by(|left, right| {
            right.created_utc.cmp(&left.created_utc).then_with(|| {
                right
                    .backup_path
                    .to_string_lossy()
                    .to_lowercase()
                    .cmp(&left.backup_path.to_string_lossy().to_lowercase())
            })
        });
        for record in records.into_iter().skip(keep) {
            delete_file(&record.backup_path)?;
            if record.sidecar_path.exists() {
                delete_file(&record.sidecar_path)?;
            }
        }
    }
    deleted.sort();
    deleted.dedup();
    Ok(deleted)
}

/// Permanently remove one selected backup or recovery item.
pub fn delete_backup(backup_id: &str, data_root: &Path) -> AppResult<()> {
    let _lock = lock_backup_store(data_root)?;
    let record = scan_contents(data_root).records.into_iter()
        .find(|record| record.id == backup_id)
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "未找到备份"))?;
    remove_file_if_exists(&record.backup_path)?;
    remove_file_if_exists(&record.sidecar_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_names_keep_unicode_and_remove_traversal() {
        assert_eq!(safe_file_name("测试存档.ck3", 120), "测试存档.ck3");
        assert_eq!(safe_file_name("../bad:name.ck3", 120), ".._bad_name.ck3");
        assert!(!safe_file_name("CON.ck3", 120).eq_ignore_ascii_case("CON.ck3"));
    }

    #[test]
    fn compact_stamp_parses_iso() {
        assert_eq!(
            compact_stamp("2026-12-18T09:08:07Z", true),
            "20261218-090807"
        );
        assert_eq!(
            compact_stamp("2026-12-18T09:08:07Z", false),
            "20261218-0908"
        );
    }
}
