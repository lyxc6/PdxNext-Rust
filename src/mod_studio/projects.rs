//! Mod Studio project state and pre-publish snapshots.
//!
//! A project is identified by account, app id and published file id. The
//! sidecar's id is only local evidence: ownership and edit permission come
//! from Steam, and a same-name match is never treated as the same item.

use super::ModDraft;
use crate::contracts::{AppError, AppResult, ErrorKind};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Coarse state shown in the project list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectState {
    /// Local draft and the remote item agree on the published file id.
    Published,
    /// The item exists on Steam but no local draft is bound to it.
    RemoteOnly,
    /// A local draft exists and is not published yet.
    LocalDraft,
    /// One side is missing, or the local id points at no remote item.
    Missing,
    /// Local and remote ids disagree, or only a title fingerprint matches.
    Conflict,
    /// Steam reports that this account cannot edit the item.
    PermissionDenied,
}

impl ProjectState {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Published => "已发布",
            Self::RemoteOnly => "仅远端",
            Self::LocalDraft => "本地草稿",
            Self::Missing => "缺失",
            Self::Conflict => "冲突",
            Self::PermissionDenied => "无权限",
        }
    }

    /// Whether a restore action makes sense without overwriting local work.
    pub fn restore_kind(self) -> &'static str {
        match self {
            Self::Published => "verify",
            Self::RemoteOnly => "download",
            Self::LocalDraft => "none",
            Self::Missing => "download_or_import",
            Self::Conflict => "confirm",
            Self::PermissionDenied => "none",
        }
    }
}

/// Decide the project state from local and remote evidence.
///
/// `can_edit` is `None` when Steam could not be asked. `local_exists` says
/// whether the draft directory is still on disk. A matching title alone is
/// not evidence and must be passed as `remote_id = None`.
pub fn project_state(
    local_exists: bool,
    local_id: Option<&str>,
    remote_id: Option<&str>,
    can_edit: Option<bool>,
) -> ProjectState {
    if can_edit == Some(false) {
        return ProjectState::PermissionDenied;
    }
    match (local_exists, local_id, remote_id) {
        (_, _, None) if !local_exists => ProjectState::Missing,
        (true, Some(local), Some(remote)) if local == remote => ProjectState::Published,
        (true, Some(_), Some(_)) => ProjectState::Conflict,
        (true, None, Some(_)) => ProjectState::Conflict,
        (true, Some(_), None) => ProjectState::Missing,
        (true, None, None) => ProjectState::LocalDraft,
        (false, _, Some(_)) => ProjectState::RemoteOnly,
        (false, _, None) => ProjectState::Missing,
    }
}

#[derive(Serialize)]
struct SnapshotManifest<'a> {
    version: u32,
    game_id: &'a str,
    folder_name: &'a str,
    workshop_id: Option<&'a str>,
    created_at: u64,
}

/// Copy a draft into a timestamped snapshot before publishing.
///
/// The destination is outside the draft (normally the app data root).
/// Symlinks are rejected and every entry is created from its own file name,
/// so a crafted draft cannot write outside the snapshot.
pub fn snapshot_draft(draft: &ModDraft, destination_root: &Path) -> AppResult<PathBuf> {
    super::descriptor::validate_safe_component(&draft.folder_name)?;
    let source = std::path::absolute(&draft.path).map_err(|error| AppError::path(&draft.path, error))?;
    if !source.is_dir() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("Mod 目录不存在: {}", source.display()),
        ));
    }
    let root = std::path::absolute(destination_root)
        .map_err(|error| AppError::path(destination_root, error))?;
    if root.starts_with(&source) {
        return Err(AppError::new(
            ErrorKind::Path,
            "快照目录不能位于 Mod 目录内",
        ));
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    let remote_label = draft
        .workshop_id
        .as_deref()
        .filter(|id| !id.is_empty() && id.chars().all(|ch| ch.is_ascii_alphanumeric()))
        .unwrap_or("local");
    let target = root.join(format!(
        "{}-{}-{stamp}",
        draft.folder_name, remote_label
    ));
    if target.exists() {
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!("快照已存在: {}", target.display()),
        ));
    }
    copy_tree(&source, &target)?;
    let manifest = SnapshotManifest {
        version: 1,
        game_id: &draft.game_id,
        folder_name: &draft.folder_name,
        workshop_id: draft.workshop_id.as_deref(),
        created_at: stamp,
    };
    let manifest = serde_json::to_vec_pretty(&manifest).map_err(|error| {
        AppError::new(ErrorKind::InvalidData, format!("序列化快照清单失败: {error}"))
    })?;
    fs::write(target.join("snapshot.json"), manifest)
        .map_err(|error| AppError::path(&target, error))?;
    Ok(target)
}

fn copy_tree(source: &Path, target: &Path) -> AppResult<()> {
    fs::create_dir_all(target).map_err(|error| AppError::path(target, error))?;
    let entries = fs::read_dir(source).map_err(|error| AppError::path(source, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| AppError::io("读取 Mod 快照源目录", error))?;
        let path = entry.path();
        let destination = target.join(entry.file_name());
        let metadata =
            fs::symlink_metadata(&path).map_err(|error| AppError::path(&path, error))?;
        if metadata.file_type().is_symlink() {
            return Err(AppError::new(
                ErrorKind::Path,
                format!("快照拒绝符号链接: {}", path.display()),
            ));
        }
        if metadata.is_dir() {
            copy_tree(&path, &destination)?;
        } else if metadata.is_file() {
            fs::copy(&path, &destination)
                .map_err(|error| AppError::path(&destination, error))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_and_remote_ids_decide_the_state() {
        assert_eq!(
            project_state(true, Some("10"), Some("10"), Some(true)),
            ProjectState::Published
        );
        assert_eq!(
            project_state(true, Some("10"), Some("11"), Some(true)),
            ProjectState::Conflict
        );
        assert_eq!(
            project_state(true, None, Some("11"), Some(true)),
            ProjectState::Conflict
        );
        assert_eq!(
            project_state(false, None, Some("11"), Some(true)),
            ProjectState::RemoteOnly
        );
        assert_eq!(
            project_state(true, Some("10"), None, Some(true)),
            ProjectState::Missing
        );
        assert_eq!(
            project_state(true, None, None, None),
            ProjectState::LocalDraft
        );
        assert_eq!(
            project_state(true, Some("10"), Some("10"), Some(false)),
            ProjectState::PermissionDenied
        );
    }

    #[test]
    fn snapshots_copy_the_draft_and_refuse_a_nested_destination() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("pdxnext-snapshot-{stamp}"));
        let draft_path = root.join("draft");
        fs::create_dir_all(draft_path.join("sub")).unwrap();
        fs::write(draft_path.join("descriptor.mod"), b"name=\"x\"").unwrap();
        fs::write(draft_path.join("sub").join("file.txt"), b"body").unwrap();
        let draft = ModDraft {
            game_id: "ck3".to_string(),
            folder_name: "draft".to_string(),
            name: "Draft".to_string(),
            version: "1".to_string(),
            supported_version: "1".to_string(),
            tags: Vec::new(),
            description: String::new(),
            path: draft_path.clone(),
            picture: None,
            workshop_id: Some("42".to_string()),
            visibility: "public".to_string(),
            languages: Vec::new(),
            attachments: Vec::new(),
            youtube_url: String::new(),
            published: true,
        };
        let snapshot = snapshot_draft(&draft, &root.join("backups")).expect("snapshot");
        assert!(snapshot.join("descriptor.mod").is_file());
        assert!(snapshot.join("sub").join("file.txt").is_file());
        assert!(snapshot.join("snapshot.json").is_file());
        let nested = snapshot_draft(&draft, &draft_path.join("inside"));
        assert_eq!(nested.unwrap_err().kind, ErrorKind::Path);
        let _ = fs::remove_dir_all(root);
    }
}
