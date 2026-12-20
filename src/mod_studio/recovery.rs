//! Independent Mod Studio recovery service.
//!
//! This module owns the filesystem half of project backup and restore. The
//! SQLite indexes stay in `StudioRepo`; the creation form stays in the studio
//! UI. Nothing here starts Steamworks: the caller supplies the ids that the
//! short-lived host already read from the signed-in account.

use super::descriptor::{atomic_write, validate_safe_component};
use super::{snapshot_draft, ModDraft};
use crate::contracts::{AppError, AppResult, ErrorKind, GameInstallation, WorkshopItem};
use crate::games::fs_util::norm_key;
use crate::store::repo::STUDIO_PREFERENCES_KEY;
use crate::store::secret::to_hex;
use crate::store::{
    now_ms, FileFingerprint, RestoreTask, Store, StudioPreferences, StudioProject, StudioSnapshot,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

const DOWNLOAD_INDEX: &str = "studio/recovery/downloads";
const DOWNLOAD_INDEX_FILE: &str = "own-items.json";
const DEFAULT_SNAPSHOT_FOLDER: &str = "mod-studio-snapshots";
const SNAPSHOT_MANIFEST: &str = "snapshot.json";
const COPY_BUFFER: usize = 64 * 1024;
const MAX_ITEMS: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingReason {
    Directory,
    Manifest,
    Contents,
    Hash,
    Intact,
}

impl MissingReason {
    /// Stable Chinese message for the reason a snapshot cannot be restored.
    pub fn label(self) -> &'static str {
        match self {
            Self::Directory => "快照目录丢失",
            Self::Manifest => "快照清单丢失",
            Self::Contents => "快照内容缺失",
            Self::Hash => "快照内容校验失败",
            Self::Intact => "快照完整",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingSnapshot {
    pub snapshot_id: i64,
    pub project_id: String,
    pub path: PathBuf,
    pub reason: MissingReason,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectHealth {
    Ready,
    Changed,
    Missing,
    NoSnapshot,
    Conflict,
    PermissionDenied,
}

impl ProjectHealth {
    /// Stable Chinese label for the project list and toast messages.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "可恢复",
            Self::Changed => "本地已改动",
            Self::Missing => "本地丢失",
            Self::NoSnapshot => "尚无快照",
            Self::Conflict => "账号或工坊 ID 冲突",
            Self::PermissionDenied => "无恢复权限",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRecovery {
    pub project_id: String,
    pub game_id: String,
    pub name: String,
    pub target: PathBuf,
    pub workshop_id: Option<String>,
    pub snapshot_id: Option<i64>,
    pub snapshot_path: Option<PathBuf>,
    pub snapshot_fingerprint: Option<String>,
    pub health: ProjectHealth,
    pub detail: String,
    pub can_restore: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadCandidate {
    pub id: String,
    pub title: String,
    pub visibility: Option<i32>,
    pub owner_steam_id: Option<u64>,
    pub source: String,
    pub cached: bool,
}

impl From<&WorkshopItem> for DownloadCandidate {
    fn from(item: &WorkshopItem) -> Self {
        Self {
            id: item.id.clone(),
            title: item.title.clone(),
            visibility: None,
            owner_steam_id: None,
            source: item.source.clone(),
            cached: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredDownloadV1 {
    schema_version: u32,
    updated_at: i64,
    items: Vec<DownloadCandidate>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct SnapshotFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    game_id: String,
    #[serde(default)]
    folder_name: String,
    #[serde(default)]
    workshop_id: Option<String>,
    #[serde(default)]
    created_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct FileRecord {
    relative: String,
    size: u64,
    hash: String,
}

fn hash_bytes(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}

fn hash_file(path: &Path) -> AppResult<String> {
    let mut file = fs::File::open(path).map_err(|error| AppError::path(path, error))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; COPY_BUFFER];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| AppError::io(format!("读取 {}", path.display()), error))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(to_hex(&hasher.finalize()))
}

fn parse_snapshot_manifest(path: &Path) -> AppResult<SnapshotFile> {
    let bytes = fs::read(path).map_err(|error| AppError::path(path, error))?;
    let mut manifest: SnapshotFile = serde_json::from_slice(&bytes).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("快照清单解析失败 {}: {error}", path.display()),
        )
    })?;
    if manifest.version != 1 {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!("不支持的快照清单版本 {}", manifest.version),
        ));
    }
    validate_safe_component(&manifest.folder_name)?;
    manifest.game_id = manifest.game_id.trim().to_string();
    if manifest.game_id.is_empty() {
        return Err(AppError::new(ErrorKind::InvalidData, "快照清单缺少游戏 ID"));
    }
    Ok(manifest)
}

fn absolute(path: &Path) -> AppResult<PathBuf> {
    std::path::absolute(path).map_err(|error| AppError::path(path, error))
}

fn is_under(root: &Path, path: &Path) -> bool {
    let root = norm_key(root);
    let path = norm_key(path);
    path == root || path.starts_with(&format!("{root}\\"))
}

fn safe_relative(relative: &str) -> AppResult<PathBuf> {
    if relative.is_empty() {
        return Err(AppError::new(ErrorKind::InvalidData, "快照条目路径为空"));
    }
    let normalized = relative.replace('\\', "/");
    let path = Path::new(&normalized);
    if path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!("拒绝越界快照路径: {relative}"),
        ));
    }
    Ok(path.to_path_buf())
}

fn snapshot_root(store: &Store) -> AppResult<PathBuf> {
    let documents = store.repos().documents;
    let preferences: StudioPreferences = documents
        .get(STUDIO_PREFERENCES_KEY)?
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    let root = preferences
        .backup_dir
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| store.data_root().join(DEFAULT_SNAPSHOT_FOLDER));
    absolute(&root)
}

fn snapshot_fingerprint(files: &[FileRecord]) -> String {
    let mut hasher = Sha256::new();
    for file in files {
        hasher.update(file.relative.as_bytes());
        hasher.update(b"\0");
        hasher.update(file.size.to_le_bytes());
        hasher.update(file.hash.as_bytes());
        hasher.update(b"\n");
    }
    to_hex(&hasher.finalize())
}

/// Stable identity of one snapshot row, used for its side index file name.
fn snapshot_key(snapshot: &StudioSnapshot) -> String {
    format!(
        "{}-{}",
        snapshot.id,
        hash_bytes(snapshot.path.as_bytes())
            .chars()
            .take(12)
            .collect::<String>()
    )
}

fn scan_snapshot(files_root: &Path) -> AppResult<Vec<FileRecord>> {
    let mut files = Vec::new();
    let mut stack = vec![files_root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let entries =
            fs::read_dir(&directory).map_err(|error| AppError::path(&directory, error))?;
        for entry in entries {
            let entry = entry.map_err(|error| AppError::io("读取快照目录", error))?;
            let path = entry.path();
            if entry
                .file_type()
                .map_err(|error| AppError::path(&path, error))?
                .is_symlink()
            {
                return Err(AppError::new(
                    ErrorKind::InvalidData,
                    format!("快照包含符号链接: {}", path.display()),
                ));
            }
            if path.is_dir() {
                stack.push(path);
            } else if path.is_file() {
                let relative = path
                    .strip_prefix(files_root)
                    .map_err(|error| AppError::io("快照相对路径", error))?
                    .to_string_lossy()
                    .replace('\\', "/");
                if relative == SNAPSHOT_MANIFEST {
                    // The manifest describes the snapshot itself and is not
                    // part of the user's draft tree.
                    continue;
                }
                let size = fs::metadata(&path)
                    .map_err(|error| AppError::path(&path, error))?
                    .len();
                files.push(FileRecord {
                    relative,
                    size,
                    hash: hash_file(&path)?,
                });
            }
        }
    }
    files.sort_by(|left, right| left.relative.cmp(&right.relative));
    Ok(files)
}

fn scan_project(project_root: &Path) -> AppResult<Vec<FileRecord>> {
    scan_snapshot(project_root)
}

fn write_json_atomic(path: &Path, value: &impl Serialize) -> AppResult<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| {
        AppError::new(ErrorKind::InvalidData, format!("序列化 JSON 失败: {error}"))
    })?;
    let mut bytes = bytes;
    bytes.push(b'\n');
    atomic_write(path, &bytes)?;
    Ok(())
}

fn copy_file(source: &Path, destination: &Path) -> AppResult<()> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|error| AppError::path(parent, error))?;
    }
    let mut input = fs::File::open(source).map_err(|error| AppError::path(source, error))?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|error| AppError::path(destination, error))?;
    let result = (|| -> io::Result<()> {
        let mut buffer = vec![0u8; COPY_BUFFER];
        loop {
            let read = input.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            output.write_all(&buffer[..read])?;
        }
        output.flush()?;
        output.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(destination);
    }
    result.map_err(|error| AppError::io(format!("复制 {}", source.display()), error))
}

fn latest_snapshot(store: &Store, project_id: &str) -> AppResult<Option<StudioSnapshot>> {
    Ok(store
        .repos()
        .studio
        .snapshots(project_id, 1)?
        .into_iter()
        .next())
}

fn snapshot_index_path(store: &Store, snapshot: &StudioSnapshot) -> AppResult<PathBuf> {
    Ok(store
        .data_root()
        .join("studio-recovery")
        .join("index")
        .join(format!("{}.json", snapshot_key(snapshot))))
}

fn read_snapshot_index(store: &Store, snapshot: &StudioSnapshot) -> Option<Vec<FileRecord>> {
    let bytes = fs::read(snapshot_index_path(store, snapshot).ok()?).ok()?;
    serde_json::from_slice::<Vec<FileRecord>>(&bytes).ok()
}

pub fn project_health(
    store: &Store,
    project: &StudioProject,
    snapshot: Option<&StudioSnapshot>,
    account_id: &str,
) -> ProjectRecovery {
    let target = PathBuf::from(&project.project_path);
    let mut health = ProjectHealth::NoSnapshot;
    let mut detail = "尚无快照".to_string();
    let mut snapshot_path = None;
    let mut snapshot_digest = None;
    if let Some(snapshot) = snapshot {
        snapshot_path = Some(PathBuf::from(&snapshot.path));
        snapshot_digest = Some(snapshot.fingerprint.clone());
        health = ProjectHealth::Ready;
        detail = "本地快照可恢复".to_string();
    }
    let expected = account_id.trim();
    if !expected.is_empty() && project.account_id != expected {
        health = ProjectHealth::PermissionDenied;
        detail = format!(
            "项目属于账号 {}，当前账号 {} 不能恢复",
            project.account_id, expected
        );
    }
    if health == ProjectHealth::PermissionDenied {
        return ProjectRecovery {
            project_id: project.project_id.clone(),
            game_id: project.game_id.clone(),
            name: project.name.clone(),
            target,
            workshop_id: project.workshop_id.clone(),
            snapshot_id: snapshot.map(|row| row.id),
            snapshot_path,
            snapshot_fingerprint: snapshot_digest,
            health,
            detail,
            can_restore: false,
        };
    }
    if snapshot.is_some() && !target.is_dir() {
        health = ProjectHealth::Missing;
        detail = format!("本地目录丢失: {}", target.display());
    } else if let (Some(snapshot), Some(files)) = (
        snapshot,
        snapshot.and_then(|row| read_snapshot_index(store, row)),
    ) {
        let recorded = snapshot_fingerprint(&files);
        let live = scan_project(&target).unwrap_or_default();
        if recorded != snapshot.fingerprint {
            health = ProjectHealth::Conflict;
            detail = "快照索引指纹与数据库不一致".to_string();
        } else if snapshot_fingerprint(&live) != recorded {
            health = ProjectHealth::Changed;
            detail = "本地文件已改动，恢复不会覆盖现有目录".to_string();
        }
    }
    ProjectRecovery {
        project_id: project.project_id.clone(),
        game_id: project.game_id.clone(),
        name: project.name.clone(),
        target,
        workshop_id: project.workshop_id.clone(),
        snapshot_id: snapshot.map(|row| row.id),
        snapshot_path,
        snapshot_fingerprint: snapshot_digest,
        can_restore: matches!(health, ProjectHealth::Ready | ProjectHealth::Missing),
        health,
        detail,
    }
}

fn assert_ownership(store: &Store, project_id: &str, account_id: &str) -> AppResult<StudioProject> {
    let project = store
        .repos()
        .studio
        .project(project_id)?
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "项目不存在"))?;
    let account = account_id.trim();
    if account.is_empty() || project.account_id != account {
        return Err(AppError::new(
            ErrorKind::Permission,
            format!(
                "账号 {} 无权恢复项目 {}（归属 {}）",
                account, project_id, project.account_id
            ),
        ));
    }
    Ok(project)
}

fn find_snapshot(store: &Store, project_id: &str, snapshot_id: i64) -> AppResult<StudioSnapshot> {
    let snapshot = store
        .repos()
        .studio
        .snapshot_by_id(snapshot_id)?
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "快照不存在"))?;
    if snapshot.project_id != project_id {
        return Err(AppError::new(ErrorKind::Conflict, "快照不属于该项目"));
    }
    Ok(snapshot)
}

/// Create a disk snapshot of one draft, registered in both the database and
/// the managed snapshot directory. The draft itself is never modified.
pub fn create_snapshot(
    draft: &ModDraft,
    store: &Store,
    account_id: &str,
) -> AppResult<StudioSnapshot> {
    let root = snapshot_root(store)?;
    let project_path = absolute(&draft.path)?;
    let mut draft_for_snapshot = draft.clone();
    draft_for_snapshot.path = project_path.clone();
    let workshop_alnum = draft_for_snapshot
        .workshop_id
        .as_deref()
        .map(|id| id.chars().all(|ch| ch.is_ascii_alphanumeric()))
        .unwrap_or(true);
    if !workshop_alnum {
        draft_for_snapshot.workshop_id = None;
    }
    let path = snapshot_draft(&draft_for_snapshot, &root)?;
    let files = scan_snapshot(&path)?;
    let fingerprint = snapshot_fingerprint(&files);
    let studio = store.repos().studio;
    let project = match studio.bind_project(&draft.game_id, account_id, &project_path, &draft.name)
    {
        Ok(project) => project,
        Err(error) => match studio.project_by_path(&draft.game_id, &project_path)? {
            Some(existing) if existing.account_id == account_id.trim() => {
                if existing.name != draft.name {
                    studio.bind_project(&draft.game_id, account_id, &project_path, &draft.name)?
                } else {
                    existing
                }
            }
            _ => return Err(error),
        },
    };
    let fingerprints: Vec<FileFingerprint> = files
        .iter()
        .map(|file| FileFingerprint {
            relative_path: file.relative.clone(),
            size: file.size,
            mtime: 0,
            fingerprint: file.hash.clone(),
        })
        .collect();
    studio.record_files(&project.project_id, &fingerprints)?;
    let id = store.repos().studio.register_snapshot(
        &project.project_id,
        &path,
        &fingerprint,
        Some(files.len() as i64),
        true,
    )?;
    let snapshot = find_snapshot(store, &project.project_id, id)?;
    write_json_atomic(&snapshot_index_path(store, &snapshot)?, &files)?;
    Ok(snapshot)
}

/// Verify a registered snapshot against the files on disk.
pub fn verify_snapshot(store: &Store, snapshot_id: i64) -> AppResult<MissingSnapshot> {
    let snapshot = store
        .repos()
        .studio
        .snapshot_by_id(snapshot_id)?
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "快照不存在"))?;
    let path = PathBuf::from(&snapshot.path);
    if !path.is_dir() {
        return Ok(MissingSnapshot {
            snapshot_id,
            project_id: snapshot.project_id,
            path: path.clone(),
            reason: MissingReason::Directory,
            detail: format!("快照目录不存在: {}", path.display()),
        });
    }
    let manifest_path = path.join(SNAPSHOT_MANIFEST);
    if !manifest_path.is_file() {
        return Ok(MissingSnapshot {
            snapshot_id,
            project_id: snapshot.project_id,
            path: path.clone(),
            reason: MissingReason::Manifest,
            detail: format!("快照清单缺失: {}", manifest_path.display()),
        });
    }
    if let Err(error) = parse_snapshot_manifest(&manifest_path) {
        return Ok(MissingSnapshot {
            snapshot_id,
            project_id: snapshot.project_id,
            path: path.clone(),
            reason: MissingReason::Manifest,
            detail: error.message,
        });
    }
    let Some(files) = read_snapshot_index(store, &snapshot) else {
        return Ok(MissingSnapshot {
            snapshot_id,
            project_id: snapshot.project_id,
            path: path.clone(),
            reason: MissingReason::Manifest,
            detail: "快照索引丢失或无法解析".to_string(),
        });
    };
    for file in &files {
        let relative = safe_relative(&file.relative)?;
        let target = path.join(&relative);
        if !target.is_file() {
            return Ok(MissingSnapshot {
                snapshot_id,
                project_id: snapshot.project_id,
                path,
                reason: MissingReason::Contents,
                detail: format!("{}: 文件不存在", file.relative),
            });
        }
        let size = fs::metadata(&target)
            .map_err(|error| AppError::path(&target, error))?
            .len();
        if size != file.size || hash_file(&target)? != file.hash {
            return Ok(MissingSnapshot {
                snapshot_id,
                project_id: snapshot.project_id,
                path,
                reason: MissingReason::Contents,
                detail: format!("{}: 内容校验失败", file.relative),
            });
        }
    }
    if snapshot_fingerprint(&files) != snapshot.fingerprint {
        return Ok(MissingSnapshot {
            snapshot_id,
            project_id: snapshot.project_id,
            path,
            reason: MissingReason::Hash,
            detail: "快照索引指纹与数据库记录不一致".to_string(),
        });
    }
    Ok(MissingSnapshot {
        snapshot_id,
        project_id: snapshot.project_id,
        path,
        reason: MissingReason::Intact,
        detail: "快照完整".to_string(),
    })
}

/// Detect every registered snapshot whose bytes are no longer usable.
pub fn detect_missing(store: &Store) -> AppResult<Vec<MissingSnapshot>> {
    let mut missing = Vec::new();
    let mut offset = 0i64;
    loop {
        let page = store.repos().studio.all_snapshots_page(offset, 1000)?;
        let exhausted = page.len() < 1000;
        for snapshot in page {
            let checked = verify_snapshot(store, snapshot.id)?;
            if checked.reason != MissingReason::Intact {
                missing.push(checked);
            }
        }
        if exhausted {
            break;
        }
        offset += 1000;
    }
    Ok(missing)
}

/// Restore a snapshot into a new directory beside the original. An existing
/// directory is preserved byte-for-byte; the task is only marked done after a
/// full hash recheck.
pub fn restore_snapshot(
    store: &Store,
    project_id: &str,
    snapshot_id: i64,
    account_id: &str,
    game: Option<&GameInstallation>,
    idempotency_key: &str,
) -> AppResult<RestoreTask> {
    let project = assert_ownership(store, project_id, account_id)?;
    if let Some(game) = game {
        if crate::steam::canonical_game_id(&game.id)
            != crate::steam::canonical_game_id(&project.game_id)
        {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "恢复目标游戏与项目绑定不一致",
            ));
        }
    }
    let snapshot = find_snapshot(store, project_id, snapshot_id)?;
    let task = store.repos().studio.enqueue_restore(
        project_id,
        snapshot_id,
        Path::new(&project.project_path),
        idempotency_key,
    )?;
    if task.state == "done" {
        return Ok(task);
    }
    if !store.repos().studio.claim_restore(task.id)? {
        return Ok(task);
    }
    let files = record_restore_result(store, project_id, &snapshot, account_id);
    let result = files.and_then(|files| restore_files(store, &project, &snapshot, files));
    match &result {
        Ok(()) => {
            store.repos().studio.finish_restore(task.id, true, None)?;
        }
        Err(error) => {
            store
                .repos()
                .studio
                .finish_restore(task.id, false, Some(error.message.as_str()))?;
        }
    }
    result?;
    store
        .repos()
        .studio
        .restore_task(task.id)?
        .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "恢复任务完成后无法读回"))
}

fn restore_files(
    store: &Store,
    project: &StudioProject,
    snapshot: &StudioSnapshot,
    files: Vec<FileRecord>,
) -> AppResult<()> {
    let source = PathBuf::from(&snapshot.path);
    if snapshot_fingerprint(&files) != snapshot.fingerprint {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "快照索引校验失败，拒绝恢复",
        ));
    }
    if !source.is_dir() || !source.join(SNAPSHOT_MANIFEST).is_file() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("快照不完整: {}", source.display()),
        ));
    }
    let original = PathBuf::from(&project.project_path);
    if original.exists() {
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!("目标目录仍存在，拒绝覆盖: {}", original.display()),
        ));
    }
    restore_into(&source, &original, &files)?;
    let fingerprints: Vec<FileFingerprint> = files
        .iter()
        .map(|file| FileFingerprint {
            relative_path: file.relative.clone(),
            size: file.size,
            mtime: 0,
            fingerprint: file.hash.clone(),
        })
        .collect();
    store
        .repos()
        .studio
        .record_files(&project.project_id, &fingerprints)
}

fn record_restore_result(
    store: &Store,
    project_id: &str,
    snapshot: &StudioSnapshot,
    account_id: &str,
) -> AppResult<Vec<FileRecord>> {
    assert_ownership(store, project_id, account_id)?;
    let verified = verify_snapshot(store, snapshot.id)?;
    if verified.reason != MissingReason::Intact {
        let kind = if matches!(
            verified.reason,
            MissingReason::Directory | MissingReason::Manifest | MissingReason::Contents
        ) {
            ErrorKind::NotFound
        } else {
            ErrorKind::InvalidData
        };
        return Err(AppError::new(kind, verified.detail));
    }
    let files = read_snapshot_index(store, snapshot)
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "快照索引丢失，无法恢复"))?;
    if snapshot_fingerprint(&files) != snapshot.fingerprint {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "快照索引校验失败，拒绝恢复",
        ));
    }
    Ok(files)
}

fn restore_into(source: &Path, target: &Path, files: &[FileRecord]) -> AppResult<()> {
    if target.exists() {
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!("恢复目标已存在，拒绝覆盖: {}", target.display()),
        ));
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|error| AppError::path(parent, error))?;
    }
    match fs::create_dir(target) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Err(AppError::new(
                ErrorKind::Conflict,
                format!("恢复目标已存在，拒绝覆盖: {}", target.display()),
            ));
        }
        Err(error) => return Err(AppError::path(target, error)),
    }
    let mut staged = Vec::new();
    let result = (|| -> AppResult<()> {
        for file in files {
            let relative = safe_relative(&file.relative)?;
            let source_file = source.join(&relative);
            let target_file = target.join(&relative);
            if !is_under(target, &target_file) {
                return Err(AppError::new(
                    ErrorKind::InvalidData,
                    format!("拒绝写出目标目录: {}", file.relative),
                ));
            }
            let size = fs::metadata(&source_file)
                .map_err(|error| AppError::path(&source_file, error))?
                .len();
            if size != file.size || hash_file(&source_file)? != file.hash {
                return Err(AppError::new(
                    ErrorKind::InvalidData,
                    format!("快照内容校验失败: {}", file.relative),
                ));
            }
            let copied = match copy_file(&source_file, &target_file) {
                Ok(()) => Ok(()),
                Err(error) if error.kind == ErrorKind::Path && target_file.exists() => {
                    Err(AppError::new(
                        ErrorKind::Conflict,
                        format!("恢复目标已存在: {}", target_file.display()),
                    ))
                }
                Err(error) => Err(error),
            };
            if let Err(error) = copied {
                return Err(error);
            }
            staged.push(target_file);
        }
        for file in staged.iter().rev() {
            let size = fs::metadata(file)
                .map_err(|error| AppError::path(file, error))?
                .len();
            let relative = file
                .strip_prefix(target)
                .map_err(|error| AppError::io("恢复相对路径", error))?
                .to_string_lossy()
                .replace('\\', "/");
            let expected = files
                .iter()
                .find(|record| record.relative == relative)
                .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "恢复条目丢失"))?;
            if size != expected.size || hash_file(file)? != expected.hash {
                return Err(AppError::new(
                    ErrorKind::InvalidData,
                    format!("恢复副本校验失败: {relative}"),
                ));
            }
        }
        Ok(())
    })();
    if result.is_err() {
        for file in staged.iter().rev() {
            let _ = fs::remove_file(file);
        }
        // Remove only directories this restore created, deepest first. A
        // concurrently created file or empty directory is left untouched.
        for file in staged.iter() {
            let mut cursor = file.parent();
            while let Some(directory) = cursor {
                if directory == target {
                    break;
                }
                if fs::remove_dir(directory).is_err() {
                    break;
                }
                cursor = directory.parent();
            }
        }
        let _ = fs::remove_dir(target);
    }
    result
}

fn cached_own_items(store: &Store) -> Vec<DownloadCandidate> {
    let documents = store.repos().documents;
    let read = |json: &str| -> Option<Vec<DownloadCandidate>> {
        let value: serde_json::Value = serde_json::from_str(json).ok()?;
        let version = value.get("schemaVersion")?.as_u64()?;
        if version != 1 {
            return None;
        }
        let stored: StoredDownloadV1 = serde_json::from_value(value).ok()?;
        let mut items = stored.items;
        items.retain(|item| item.id != "0" && !item.id.trim().is_empty());
        for item in &mut items {
            item.cached = true;
        }
        Some(items)
    };
    if let Some(json) = documents.get(DOWNLOAD_INDEX).ok().flatten() {
        if let Some(items) = read(&json) {
            return items;
        }
        // Unknown schema versions are discarded rather than guessed.
        return Vec::new();
    }
    let mirror = store
        .data_root()
        .join("studio-recovery")
        .join(DOWNLOAD_INDEX_FILE);
    fs::read_to_string(&mirror)
        .ok()
        .and_then(|json| read(&json))
        .unwrap_or_default()
}

/// Merge the cached author view with a fresh host read. Offline always falls
/// back to the last confirmed cache and never reports invented items.
pub fn refresh_own_items(
    store: &Store,
    fresh: Option<Vec<DownloadCandidate>>,
) -> AppResult<Vec<DownloadCandidate>> {
    let mut items = cached_own_items(store);
    if let Some(fresh) = fresh {
        let incoming: Vec<DownloadCandidate> = fresh
            .into_iter()
            .filter(|item| {
                !item.id.trim().is_empty()
                    && item.id != "0"
                    && item.id.chars().all(|ch| ch.is_ascii_digit())
            })
            .collect();
        if incoming.is_empty() && !items.is_empty() {
            // A transient empty host read must not erase a confirmed cache.
            return Ok(items);
        }
        let mut by_id: BTreeMap<String, DownloadCandidate> = items
            .into_iter()
            .map(|item| (item.id.clone(), item))
            .collect();
        for mut item in incoming {
            item.cached = false;
            by_id.insert(item.id.clone(), item);
        }
        items = by_id.into_values().collect();
        items.truncate(MAX_ITEMS);
        let stored = StoredDownloadV1 {
            schema_version: 1,
            updated_at: now_ms(),
            items: items.clone(),
        };
        let documents = store.repos().documents;
        documents.put(
            DOWNLOAD_INDEX,
            &serde_json::to_string(&stored).map_err(|error| {
                AppError::new(
                    ErrorKind::InvalidData,
                    format!("序列化工坊缓存失败: {error}"),
                )
            })?,
        )?;
        let mirror = store
            .data_root()
            .join("studio-recovery")
            .join(DOWNLOAD_INDEX_FILE);
        write_json_atomic(&mirror, &stored)?;
    }
    Ok(items)
}

/// Persist the offline author view so a later cold start can read it without
/// Steam. Unknown schema versions are discarded rather than guessed.
pub fn cache_own_items(store: &Store, items: &[DownloadCandidate]) -> AppResult<()> {
    let mut normalized: Vec<DownloadCandidate> = Vec::new();
    for item in items {
        let mut normalized_item = item.to_owned();
        normalized_item.id = normalized_item.id.trim().to_string();
        if normalized_item.id.is_empty()
            || normalized_item.id == "0"
            || !normalized_item.id.chars().all(|ch| ch.is_ascii_digit())
        {
            continue;
        }
        if !normalized
            .iter()
            .any(|existing| existing.id == normalized_item.id)
        {
            normalized_item.cached = false;
            normalized.push(normalized_item);
        }
    }
    normalized.sort_by(|left, right| left.id.cmp(&right.id));
    normalized.truncate(MAX_ITEMS);
    let stored = StoredDownloadV1 {
        schema_version: 1,
        updated_at: now_ms(),
        items: normalized,
    };
    let mirror = store
        .data_root()
        .join("studio-recovery")
        .join(DOWNLOAD_INDEX_FILE);
    write_json_atomic(&mirror, &stored)?;
    store.repos().documents.put(
        DOWNLOAD_INDEX,
        &serde_json::to_string(&stored).map_err(|error| {
            AppError::new(
                ErrorKind::InvalidData,
                format!("序列化工坊缓存失败: {error}"),
            )
        })?,
    )
}

/// Read the last confirmed author view. An empty result is a real empty state.
pub fn cached_download_items(store: &Store) -> AppResult<Vec<DownloadCandidate>> {
    Ok(cached_own_items(store))
}

/// Snapshot rows and their on-disk health for a project list. Offline disks
/// are reported per project, never silently dropped.
pub fn project_recoveries(
    store: &Store,
    game_id: &str,
    account_id: &str,
) -> AppResult<Vec<ProjectRecovery>> {
    let projects = store.repos().studio.projects(game_id)?;
    let mut recoveries = Vec::new();
    for project in &projects {
        let snapshot = latest_snapshot(store, &project.project_id)?;
        recoveries.push(project_health(
            store,
            project,
            snapshot.as_ref(),
            account_id,
        ));
    }
    Ok(recoveries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::ModDraft;

    fn temp_root(label: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "pdxnext-recovery-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn draft(path: &Path) -> ModDraft {
        ModDraft {
            game_id: "ck3".to_string(),
            folder_name: "draft".to_string(),
            name: "Draft".to_string(),
            version: "1".to_string(),
            supported_version: "1".to_string(),
            tags: Vec::new(),
            description: String::new(),
            path: path.to_path_buf(),
            picture: None,
            workshop_id: None,
            visibility: "private".to_string(),
            languages: Vec::new(),
            attachments: Vec::new(),
            youtube_url: String::new(),
            published: false,
        }
    }

    #[test]
    fn offline_disk_backup_is_restorable_without_overwriting() {
        let root = temp_root("offline");
        let store = Store::open(root.join("data")).unwrap();
        let project_dir = root.join("mods").join("draft");
        fs::create_dir_all(project_dir.join("common")).unwrap();
        fs::write(project_dir.join("descriptor.mod"), b"name=\"Draft\"").unwrap();
        fs::write(
            project_dir.join("common").join("file.txt"),
            "中文内容".as_bytes(),
        )
        .unwrap();
        let draft = draft(&project_dir);
        let snapshot = create_snapshot(&draft, &store, "steam:1").unwrap();
        assert_eq!(
            fs::read_to_string(project_dir.join("common/file.txt")).unwrap(),
            "中文内容"
        );

        fs::remove_dir_all(&project_dir).unwrap();
        let missing = detect_missing(&store).unwrap();
        assert!(missing.is_empty());

        let task = restore_snapshot(
            &store,
            &snapshot.project_id,
            snapshot.id,
            "steam:1",
            None,
            "offline-restore",
        )
        .unwrap();
        assert_eq!(task.state, "done");
        assert_eq!(
            fs::read_to_string(project_dir.join("common/file.txt")).unwrap(),
            "中文内容"
        );
        let project = store
            .repos()
            .studio
            .project(&snapshot.project_id)
            .unwrap()
            .unwrap();
        let latest = latest_snapshot(&store, &snapshot.project_id)
            .unwrap()
            .unwrap();
        assert_eq!(
            project_health(&store, &project, Some(&latest), "steam:1").health,
            ProjectHealth::Ready
        );

        fs::write(project_dir.join("common/file.txt"), b"edited").unwrap();
        assert_eq!(
            project_health(&store, &project, Some(&latest), "steam:1").health,
            ProjectHealth::Changed
        );
        let again = restore_snapshot(
            &store,
            &snapshot.project_id,
            snapshot.id,
            "steam:1",
            None,
            "conflict-restore",
        );
        assert_eq!(again.unwrap_err().kind, ErrorKind::Conflict);
        assert_eq!(
            fs::read_to_string(project_dir.join("common/file.txt")).unwrap(),
            "edited"
        );
        fs::remove_dir_all(&project_dir).unwrap();
        let blocked = restore_snapshot(
            &store,
            &snapshot.project_id,
            snapshot.id,
            "steam:1",
            None,
            "offline-restore",
        )
        .unwrap();
        assert_eq!(blocked.state, "done");
        assert!(!project_dir.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_snapshot_is_detected_without_restoring() {
        let root = temp_root("missing");
        let store = Store::open(root.join("data")).unwrap();
        let project_dir = root.join("mods").join("draft");
        fs::create_dir_all(&project_dir).unwrap();
        fs::write(project_dir.join("descriptor.mod"), b"name=\"Draft\"").unwrap();
        let snapshot = create_snapshot(&draft(&project_dir), &store, "steam:1").unwrap();
        fs::remove_dir_all(PathBuf::from(&snapshot.path)).unwrap();
        let missing = detect_missing(&store).unwrap();
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].reason, MissingReason::Directory);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_snapshot_content_is_detected() {
        let root = temp_root("content");
        let store = Store::open(root.join("data")).unwrap();
        let project_dir = root.join("mods").join("draft");
        fs::create_dir_all(&project_dir).unwrap();
        fs::write(project_dir.join("descriptor.mod"), b"name=\"Draft\"").unwrap();
        let snapshot = create_snapshot(&draft(&project_dir), &store, "steam:1").unwrap();
        let snapshot_path = PathBuf::from(&snapshot.path);
        fs::remove_file(snapshot_path.join("descriptor.mod")).unwrap();
        let missing = detect_missing(&store).unwrap();
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].reason, MissingReason::Contents);
        assert!(missing[0].detail.contains("descriptor.mod"));
        let error = restore_snapshot(
            &store,
            &snapshot.project_id,
            snapshot.id,
            "steam:1",
            None,
            "content-missing",
        )
        .unwrap_err();
        assert_eq!(error.kind, ErrorKind::NotFound);
        assert_eq!(
            fs::read_to_string(project_dir.join("descriptor.mod")).unwrap(),
            "name=\"Draft\""
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_project_snapshot_is_restorable() {
        let root = temp_root("empty");
        let store = Store::open(root.join("data")).unwrap();
        let project_dir = root.join("mods").join("draft");
        fs::create_dir_all(&project_dir).unwrap();
        let snapshot = create_snapshot(&draft(&project_dir), &store, "steam:1").unwrap();
        fs::remove_dir_all(&project_dir).unwrap();
        let task = restore_snapshot(
            &store,
            &snapshot.project_id,
            snapshot.id,
            "steam:1",
            None,
            "empty-restore",
        )
        .unwrap();
        assert_eq!(task.state, "done");
        assert!(project_dir.is_dir());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cross_account_restore_is_refused() {
        let root = temp_root("ownership");
        let store = Store::open(root.join("data")).unwrap();
        let project_dir = root.join("mods").join("draft");
        fs::create_dir_all(&project_dir).unwrap();
        fs::write(project_dir.join("descriptor.mod"), b"name=\"Draft\"").unwrap();
        let snapshot = create_snapshot(&draft(&project_dir), &store, "steam:1").unwrap();
        let error = restore_snapshot(
            &store,
            &snapshot.project_id,
            snapshot.id,
            "steam:2",
            None,
            "bad-account",
        )
        .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Permission);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn offline_cache_keeps_author_items_and_rejects_unknown_schema() {
        let root = temp_root("cache");
        let store = Store::open(root.join("data")).unwrap();
        let items = vec![
            DownloadCandidate {
                id: "123".to_string(),
                title: "我的作品".to_string(),
                visibility: Some(2),
                owner_steam_id: Some(76561198000000001),
                source: "steam".to_string(),
                cached: false,
            },
            DownloadCandidate {
                id: "0".to_string(),
                title: String::new(),
                visibility: None,
                owner_steam_id: None,
                source: "steam".to_string(),
                cached: false,
            },
        ];
        let mut expected = items.clone();
        expected.retain(|item| item.id != "0");
        for item in &mut expected {
            item.cached = true;
        }
        cache_own_items(&store, &items).unwrap();
        assert_eq!(cached_download_items(&store).unwrap(), expected);
        store
            .repos()
            .documents
            .put(DOWNLOAD_INDEX, r#"{"schemaVersion":99,"items":[]}"#)
            .unwrap();
        assert!(cached_download_items(&store).unwrap().is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn offline_cache_survives_temporary_host_failure() {
        let root = temp_root("cache-offline");
        let store = Store::open(root.join("data")).unwrap();
        let items = vec![DownloadCandidate {
            id: "456".to_string(),
            title: "Published".to_string(),
            visibility: Some(0),
            owner_steam_id: Some(1),
            source: "steam".to_string(),
            cached: false,
        }];
        cache_own_items(&store, &items).unwrap();
        let offline = refresh_own_items(&store, None).unwrap();
        assert_eq!(offline.len(), 1);
        assert!(offline[0].cached);
        let empty_fresh = refresh_own_items(&store, Some(Vec::new())).unwrap();
        assert_eq!(empty_fresh.len(), 1);
        let partial = refresh_own_items(
            &store,
            Some(vec![DownloadCandidate {
                id: "789".to_string(),
                title: "New".to_string(),
                ..DownloadCandidate::default()
            }]),
        )
        .unwrap();
        assert_eq!(partial.len(), 2);
        assert!(partial.iter().any(|item| item.id == "456"));
        assert!(partial.iter().any(|item| item.id == "789"));
        let _ = fs::remove_dir_all(&root);
    }
}
