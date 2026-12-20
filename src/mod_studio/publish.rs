//! Real Steam Workshop publishing through the shared short-lived Steamworks host.
//!
//! The launcher process never calls `SteamAPI_Init` itself: any process that
//! does is registered by the Steam client as that app's game process. Every
//! native call therefore runs in a one-shot child that loads exactly one
//! `steam_api64.dll`, performs the upload, reports the result as one line of
//! JSON and exits.
//!
//! The request travels to the child as a JSON file so it can carry paths,
//! tags, previews and localizations without command line limits.

use std::ffi::{c_char, c_void, CString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::contracts::{AppError, AppResult, ErrorKind, ModDraft};
use crate::steam;
use crate::steam::host::{self, HostErrorCode, SteamSession, RESULT_PREFIX};

use super::{
    absolute_path, clean_tags, resolve_attachment, resolve_picture, visibility_number,
    youtube_video_id,
};

/// Verb that selects a Workshop upload inside the Steam host child.
pub const PUBLISH_VERB: &str = "workshop_publish";

const RESULT_OK: i32 = 1;
const PUBLISH_TIMEOUT: Duration = Duration::from_secs(90);
/// Steam rejects a single preview image of 1 MB or more.
pub const MAX_PREVIEW_BYTES: u64 = 1024 * 1024;
/// Steam accepts at most eight additional previews (images and videos).
pub const MAX_ADDITIONAL_PREVIEWS: usize = 8;
/// Longest update note the upload accepts.
pub const MAX_CHANGE_NOTE_BYTES: usize = 8_000;
/// Content descriptor ids Steam defines (`EUGCContentDescriptorID`).
pub const CONTENT_DESCRIPTOR_IDS: [u32; 5] = [1, 2, 3, 4, 5];
/// The upload child may run several Steam calls in a row, so it gets its own
/// deadline: the shared host helper stops a child after twenty seconds,
/// which is enough for a read but far too short for an upload.
const HOST_DEADLINE: Duration = Duration::from_secs(600);
const POLL_INTERVAL: Duration = Duration::from_millis(120);
const PREVIEW_TYPE_IMAGE: i32 = 0;
/// `k_EWorkshopFileTypeCommunity`, the ordinary Workshop item type. The old
/// launcher passes 0 as well; 1 would create a microtransaction item.
const ITEM_TYPE_COMMUNITY: u32 = 0;

/// Callback identifier Steam reports the item creation under.
const CREATE_RESULT_CALLBACK: i32 = 3403;

/// Callback identifier Steam reports the finished upload under.
const SUBMIT_RESULT_CALLBACK: i32 = 3404;

/// `RemoteStorageGetPublishedFileDetailsResult_t::k_iCallback`.
const DETAIL_RESULT_CALLBACK: i32 = 1318;

/// One localized title and description submitted after the main upload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishLocalization {
    pub language: String,
    pub title: String,
    pub description: String,
}

/// Everything the Steam host child needs to perform an upload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishRequest {
    pub app_id: u32,
    pub published_file_id: Option<u64>,
    pub title: String,
    pub description: String,
    pub content_path: String,
    pub preview_path: Option<String>,
    pub preview_paths: Vec<String>,
    pub preview_video_ids: Vec<String>,
    pub tags: Vec<String>,
    pub visibility: u32,
    pub change_note: String,
    #[serde(default)]
    pub content_descriptors: Vec<u32>,
    pub localizations: Vec<PublishLocalization>,
    /// When true this request only reads and verifies ownership; nothing is
    /// created, updated, or submitted to Steam.
    #[serde(default)]
    pub verify_only: bool,
}

/// Whether a Steam Workshop id may be used for an update.
///
/// A local sidecar id is only a claim. Updating is allowed only after the
/// authenticated Steam detail read confirmed that the item belongs to the
/// signed-in account and was created for this game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkshopOwnership {
    /// No id is bound: the upload creates a new item.
    Unbound,
    /// Steam confirmed the signed-in account owns the item for this app.
    Owned,
    /// Steam confirmed a different owner.
    OtherAccount,
    /// Steam answered, but the item was created for another app.
    OtherApp,
    /// The detail read failed or was never run.
    Unverified,
}

impl WorkshopOwnership {
    pub fn allows_update(self) -> bool {
        matches!(self, Self::Unbound | Self::Owned)
    }
}

/// What the authenticated read of one of the account's Workshop items said.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnedWorkshopItem {
    pub published_file_id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Steam side visibility: 0 public, 1 friends, 2 private, 3 unlisted.
    pub visibility: i32,
    pub owner_steam_id: u64,
    pub creator_app_id: u32,
    #[serde(default)]
    pub time_updated: u32,
}

/// Decide ownership from the signed-in account and the item detail.
///
/// `item` is `None` when Steam could not answer, so an unknown item is never
/// treated as editable.
pub fn workshop_ownership(
    account_steam_id: u64,
    app_id: u32,
    item: Option<&OwnedWorkshopItem>,
) -> WorkshopOwnership {
    let Some(item) = item else {
        return WorkshopOwnership::Unverified;
    };
    if item.creator_app_id != 0 && item.creator_app_id != app_id {
        return WorkshopOwnership::OtherApp;
    }
    if account_steam_id == 0 || item.owner_steam_id != account_steam_id {
        return WorkshopOwnership::OtherAccount;
    }
    WorkshopOwnership::Owned
}

/// What Steam confirmed after the upload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishOutcome {
    pub published_file_id: u64,
    pub created: bool,
    pub localizations_applied: usize,
    pub warnings: Vec<String>,
}

/// Build the upload request from a local draft.
///
/// Every path is resolved to an absolute file system path and validated here,
/// so the child process only ever receives paths that exist.
pub fn build_request(draft: &ModDraft) -> AppResult<PublishRequest> {
    let app_id = steam::known_app_id(&draft.game_id).ok_or_else(|| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("未知游戏 {} 的 Steam appId", draft.game_id),
        )
    })?;
    let target = absolute_path(&draft.path);
    if !target.is_dir() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("Mod 内容目录不存在: {}", target.display()),
        ));
    }
    let title = draft.name.trim().to_string();
    if title.is_empty() {
        return Err(AppError::new(ErrorKind::InvalidData, "标题不能为空"));
    }
    if title.len() > 128 {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!(
                "标题为 {} 个 UTF-8 字节，超过 Steam 上限 128（一个汉字按 3 字节计）",
                title.len()
            ),
        ));
    }
    let description = draft.description.trim().to_string();
    if description.len() > 8_000 {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!(
                "描述为 {} 个 UTF-8 字节，超过 Steam 上限 8000",
                description.len()
            ),
        ));
    }
    let visibility = visibility_number(&draft.visibility).ok_or_else(|| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("无效可见性 '{}'", draft.visibility),
        )
    })?;
    let preview_path = draft
        .picture
        .as_deref()
        .and_then(|picture| resolve_picture(&target, picture))
        .ok_or_else(|| {
            AppError::new(ErrorKind::InvalidData, "缺少可用的主封面 previewPath")
        })?;
    let mut preview_paths = Vec::new();
    for attachment in &draft.attachments {
        let Some(path) = resolve_attachment(&target, attachment) else {
            continue;
        };
        if !is_preview_image(&path) {
            continue;
        }
        if preview_paths.len() >= MAX_ADDITIONAL_PREVIEWS {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("附加预览最多 {MAX_ADDITIONAL_PREVIEWS} 个"),
            ));
        }
        let size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        if size == 0 || size >= MAX_PREVIEW_BYTES {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!(
                    "预览图 {} 必须是 1 MB 以下的非空图片",
                    path.display()
                ),
            ));
        }
        preview_paths.push(path.to_string_lossy().to_string());
    }
    let preview_video_ids = youtube_video_id(&draft.youtube_url).into_iter().collect();
    let mut localizations = Vec::new();
    for language in &draft.languages {
        let code = language.language.trim();
        let title = language.title.trim();
        if code.is_empty() || title.is_empty() || code.eq_ignore_ascii_case("english") {
            continue;
        }
        localizations.push(PublishLocalization {
            language: code.to_string(),
            title: title.to_string(),
            description: language.description.trim().to_string(),
        });
    }
    let published_file_id = match draft.workshop_id.as_deref().map(str::trim) {
        Some(value) if !value.is_empty() => Some(value.parse::<u64>().map_err(|_| {
            AppError::new(
                ErrorKind::InvalidData,
                format!("无效 Workshop id '{value}'"),
            )
        })?),
        _ => None,
    };
    let change_note = format!("PdxNext 发布 {}", draft.version.trim());
    if change_note.len() > MAX_CHANGE_NOTE_BYTES {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!("更新说明超过 Steam 上限 {MAX_CHANGE_NOTE_BYTES} 字节"),
        ));
    }
    Ok(PublishRequest {
        app_id,
        published_file_id,
        title,
        description,
        content_path: target.to_string_lossy().to_string(),
        preview_path: Some(preview_path.to_string_lossy().to_string()),
        preview_paths,
        preview_video_ids,
        tags: clean_tags(&draft.tags),
        visibility,
        change_note,
        content_descriptors: Vec::new(),
        localizations,
        verify_only: false,
    })
}

/// Whether an attachment can be uploaded as an extra Steam preview.
///
/// `AddItemPreviewFile` only accepts images. Attachments of other kinds stay
/// part of the local item payload, and including them here would make Steam
/// reject the whole upload.
fn is_preview_image(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "gif"
            )
        })
}

/// Upload a draft to Steam and return what Steam confirmed.
///
/// The upload runs in the one-shot Steam host child, so this call blocks until
/// Steam answers. Nothing is written when Steam is unavailable: the child
/// reports the failure and no account state changes.
pub fn publish_draft_to_steam(draft: &ModDraft) -> AppResult<PublishOutcome> {
    let preview = super::preview_publish(draft)?;
    if !preview.can_publish {
        let detail = preview
            .warnings
            .iter()
            .filter(|warning| !warning.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("；");
        return Err(AppError::new(
            ErrorKind::InvalidData,
            if detail.is_empty() {
                "发布载荷校验未通过".to_string()
            } else {
                detail
            },
        ));
    }
    let request = build_request(draft)?;
    let libraries = steam::discover_libraries()?;
    let install_root = steam::find_appmanifest(&libraries, request.app_id)
        .map(|path| steam::parse_appmanifest(&path))
        .transpose()?
        .map(|manifest| manifest.install_path)
        .unwrap_or_default();
    let steam_root = steam::find_steam_root();
    let library = host::locate_steam_api(&install_root, steam_root.as_deref()).ok_or_else(|| {
        AppError::new(
            ErrorKind::NotFound,
            format!(
                "Could not find steam_api64.dll for Steam app {}",
                request.app_id
            ),
        )
    })?;

    let request_path = write_request_file(&request)?;
    let output = run_publish_host(request.app_id, &library, &request_path);
    let _ = std::fs::remove_file(&request_path);
    let output = output.map_err(|error| {
        if error.kind() == std::io::ErrorKind::TimedOut {
            AppError::new(
                ErrorKind::Io,
                "The Steam upload timed out. Check the item in Steam before retrying.",
            )
        } else {
            AppError::io("Run the Steam upload host", error)
        }
    })?;
    let payload = output
        .result_json()
        .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "Missing Steam upload host result"))?;
    parse_host_report(payload)
}

/// Start the upload host child and wait for its result line.
///
/// The child is this executable with `--steam-host`, exactly like the other
/// Steam host verbs, but with a deadline of its own because an upload needs
/// much longer than a status read.
fn run_publish_host(
    app_id: u32,
    library: &Path,
    request_path: &Path,
) -> std::io::Result<host::HostProcessOutput> {
    let executable = std::env::current_exe()?;
    let mut command = Command::new(executable);
    command
        .arg("--steam-host")
        .arg(PUBLISH_VERB)
        .arg(app_id.to_string())
        .arg(library)
        .arg(request_path);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let deadline = Instant::now() + HOST_DEADLINE;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "The Steam upload did not answer in time",
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => return Err(error),
        }
    }
    let output = child.wait_with_output()?;
    Ok(host::HostProcessOutput {
        exit_code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

fn parse_host_report(payload: serde_json::Value) -> AppResult<PublishOutcome> {
    let invalid = || {
        AppError::new(ErrorKind::InvalidData, "Invalid Steam upload host response")
    };
    let report: HostReport = serde_json::from_value(payload).map_err(|_| invalid())?;
    match (report.ok, report.published_file_id, report.code, report.error) {
        (true, Some(file_id), None, None) => Ok(PublishOutcome {
            published_file_id: file_id,
            created: report.created.unwrap_or(false),
            localizations_applied: report.localizations_applied.unwrap_or(0),
            warnings: report.warnings.unwrap_or_default(),
        }),
        (false, None, Some(code), Some(message)) => Err(AppError::new(
            match code {
                HostErrorCode::NoAccount => ErrorKind::Permission,
                HostErrorCode::MissingLibrary => ErrorKind::NotFound,
                HostErrorCode::Unsupported => ErrorKind::Unsupported,
                HostErrorCode::BadRequest | HostErrorCode::InvalidData => ErrorKind::InvalidData,
                HostErrorCode::SteamNotRunning
                | HostErrorCode::InitFailed
                | HostErrorCode::Timeout => ErrorKind::Io,
                HostErrorCode::AccountDataUnavailable => ErrorKind::Network,
            },
            message,
        )),
        _ => Err(invalid()),
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct HostReport {
    ok: bool,
    published_file_id: Option<u64>,
    created: Option<bool>,
    localizations_applied: Option<usize>,
    warnings: Option<Vec<String>>,
    code: Option<HostErrorCode>,
    error: Option<String>,
    #[serde(default)]
    ownership: Option<String>,
    #[serde(default)]
    owner_steam_id: Option<u64>,
    #[serde(default)]
    creator_app_id: Option<u32>,
    #[serde(default)]
    title: Option<String>,
}

fn write_request_file(request: &PublishRequest) -> AppResult<PathBuf> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "pdxnext-workshop-publish-{}-{stamp}.json",
        std::process::id()
    ));
    let bytes = serde_json::to_vec_pretty(request).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("serialize publish request: {error}"),
        )
    })?;
    std::fs::write(&path, bytes).map_err(|error| AppError::path(&path, error))?;
    Ok(path)
}

/// Execute the upload inside the one-shot Steam host child.
pub fn run_publish_host_verb(library_path: &Path, request_path: &Path) -> String {
    let request = read_request(request_path);
    let report = match request {
        Ok(request) if request.verify_only => {
            let result = SteamSession::load(library_path, request.app_id)
                .and_then(|session| verify_request(&session, &request));
            match result {
                Ok(check) => HostReport {
                    ok: true,
                    published_file_id: check.file_id,
                    created: None,
                    localizations_applied: None,
                    warnings: Some(Vec::new()),
                    code: None,
                    error: None,
                    ownership: Some(check.ownership.clone()),
                    owner_steam_id: check.owner_steam_id,
                    creator_app_id: check.creator_app_id,
                    title: check.title,
                },
                Err((code, message)) => HostReport {
                    ok: false,
                    published_file_id: None,
                    created: None,
                    localizations_applied: None,
                    warnings: None,
                    code: Some(code),
                    error: Some(message),
                    ownership: None,
                    owner_steam_id: None,
                    creator_app_id: None,
                    title: None,
                },
            }
        }
        Ok(request) => {
            let result = SteamSession::load(library_path, request.app_id)
                .and_then(|session| upload(&session, &request));
            match result {
                Ok(outcome) => HostReport {
                    ok: true,
                    published_file_id: Some(outcome.published_file_id),
                    created: Some(outcome.created),
                    localizations_applied: Some(outcome.localizations_applied),
                    warnings: Some(outcome.warnings),
                    code: None,
                    error: None,
                    ownership: None,
                    owner_steam_id: None,
                    creator_app_id: None,
                    title: None,
                },
                Err((code, message)) => HostReport {
                    ok: false,
                    published_file_id: None,
                    created: None,
                    localizations_applied: None,
                    warnings: None,
                    code: Some(code),
                    error: Some(message),
                    ownership: None,
                    owner_steam_id: None,
                    creator_app_id: None,
                    title: None,
                },
            }
        }
        Err((code, message)) => HostReport {
            ok: false,
            published_file_id: None,
            created: None,
            localizations_applied: None,
            warnings: None,
            code: Some(code),
            error: Some(message),
            ownership: None,
            owner_steam_id: None,
            creator_app_id: None,
            title: None,
        },
    };
    format!(
        "{RESULT_PREFIX}{}",
        serde_json::to_string(&report).expect("Workshop upload report is serializable")
    )
}

fn read_request(path: &Path) -> Result<PublishRequest, (HostErrorCode, String)> {
    let bytes = std::fs::read(path).map_err(|error| {
        (
            HostErrorCode::BadRequest,
            format!("read publish request {}: {error}", path.display()),
        )
    })?;
    serde_json::from_slice(&bytes).map_err(|error| {
        (
            HostErrorCode::InvalidData,
            format!("invalid publish request: {error}"),
        )
    })
}

type HostFailure = (HostErrorCode, String);
type HostResult<T> = Result<T, HostFailure>;

struct OwnershipCheck {
    file_id: Option<u64>,
    ownership: String,
    owner_steam_id: Option<u64>,
    creator_app_id: Option<u32>,
    title: Option<String>,
}

/// Read-only ownership verification for binding a local draft to an existing
/// Steam Workshop item. This never starts an item update.
fn verify_request(session: &SteamSession, request: &PublishRequest) -> HostResult<OwnershipCheck> {
    let Some(file_id) = request.published_file_id.filter(|id| *id > 0) else {
        return Err((
            HostErrorCode::InvalidData,
            "verify request requires a positive Workshop item id".into(),
        ));
    };
    let account = current_steam_id(session)?;
    let item = read_own_item(session, file_id)?;
    let ownership = workshop_ownership(account, request.app_id, item.as_ref());
    let label = match ownership {
        WorkshopOwnership::Owned => "owned",
        WorkshopOwnership::OtherAccount => "otherAccount",
        WorkshopOwnership::OtherApp => "otherApp",
        WorkshopOwnership::Unverified => "unverified",
        WorkshopOwnership::Unbound => "unbound",
    };
    Ok(OwnershipCheck {
        file_id: item.as_ref().map(|item| item.published_file_id).or(Some(file_id)),
        ownership: label.to_string(),
        owner_steam_id: item.as_ref().map(|item| item.owner_steam_id),
        creator_app_id: item.as_ref().map(|item| item.creator_app_id),
        title: item.as_ref().map(|item| item.title.clone()),
    })
}

/// Whether a bound Workshop item belongs to the signed-in account and game.
/// This runs only the read-only detail host; it never uploads or changes the
/// draft sidecar.
pub fn check_workshop_ownership(
    game_id: &str,
    workshop_id: &str,
) -> AppResult<(WorkshopOwnership, Option<OwnedWorkshopItem>)> {
    let workshop_id = workshop_id.trim();
    if workshop_id.is_empty()
        || !workshop_id.chars().all(|ch| ch.is_ascii_digit())
        || workshop_id.parse::<u64>().ok().filter(|id| *id > 0).is_none()
    {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!("无效 Workshop id '{workshop_id}'，必须是正整数"),
        ));
    }
    let app_id = steam::known_app_id(game_id).ok_or_else(|| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("未知游戏 {game_id} 的 Steam appId"),
        )
    })?;
    let file_id = workshop_id.parse::<u64>().unwrap_or(0);
    let request = PublishRequest {
        app_id,
        published_file_id: Some(file_id),
        title: String::new(),
        description: String::new(),
        content_path: String::new(),
        preview_path: None,
        preview_paths: Vec::new(),
        preview_video_ids: Vec::new(),
        tags: Vec::new(),
        visibility: 0,
        change_note: String::new(),
        content_descriptors: Vec::new(),
        localizations: Vec::new(),
        verify_only: true,
    };
    let libraries = steam::discover_libraries()?;
    let install_root = steam::find_appmanifest(&libraries, app_id)
        .map(|path| steam::parse_appmanifest(&path))
        .transpose()?
        .map(|manifest| manifest.install_path)
        .unwrap_or_default();
    let steam_root = steam::find_steam_root();
    let library = host::locate_steam_api(&install_root, steam_root.as_deref()).ok_or_else(|| {
        AppError::new(
            ErrorKind::NotFound,
            format!("Could not find steam_api64.dll for Steam app {app_id}"),
        )
    })?;
    let request_path = write_request_file(&request)?;
    let output = run_publish_host(app_id, &library, &request_path);
    let _ = std::fs::remove_file(&request_path);
    let output = output.map_err(|error| {
        if error.kind() == std::io::ErrorKind::TimedOut {
            AppError::new(
                ErrorKind::Io,
                "The Steam ownership check timed out.",
            )
        } else {
            AppError::io("Run the Steam ownership host", error)
        }
    })?;
    let payload = output.result_json().ok_or_else(|| {
        AppError::new(ErrorKind::InvalidData, "Missing Steam ownership host result")
    })?;
    let report: HostReport = serde_json::from_value(payload)
        .map_err(|_| AppError::new(ErrorKind::InvalidData, "Invalid Steam ownership host response"))?;
    if !report.ok {
        return Err(AppError::new(
            match report.code {
                Some(HostErrorCode::NoAccount) => ErrorKind::Permission,
                Some(HostErrorCode::MissingLibrary) => ErrorKind::NotFound,
                Some(HostErrorCode::Unsupported) => ErrorKind::Unsupported,
                Some(HostErrorCode::BadRequest) | Some(HostErrorCode::InvalidData) => {
                    ErrorKind::InvalidData
                }
                _ => ErrorKind::Io,
            },
            report.error.unwrap_or_else(|| "Steam ownership check failed".to_string()),
        ));
    }
    let ownership = match report.ownership.as_deref() {
        Some("owned") => WorkshopOwnership::Owned,
        Some("otherAccount") => WorkshopOwnership::OtherAccount,
        Some("otherApp") => WorkshopOwnership::OtherApp,
        _ => WorkshopOwnership::Unverified,
    };
    let item = match (
        report.owner_steam_id,
        report.creator_app_id,
        report.published_file_id,
    ) {
        (Some(owner_steam_id), Some(creator_app_id), Some(published_file_id)) => {
            Some(OwnedWorkshopItem {
                published_file_id,
                title: report.title.unwrap_or_default(),
                tags: Vec::new(),
                visibility: 0,
                owner_steam_id,
                creator_app_id,
                time_updated: 0,
            })
        }
        _ => None,
    };
    Ok((ownership, item))
}

fn upload(session: &SteamSession, request: &PublishRequest) -> HostResult<PublishOutcome> {
    let ugc = interface(session, "SteamUGC", &[22, 21, 20, 19, 18, 17, 16, 15, 14, 13, 12])?;
    let utils = interface(session, "SteamUtils", &[10, 9, 8, 7])?;

    let (file_id, created) = match request.published_file_id {
        Some(file_id) => {
            // A bound id is only a local claim. The same authenticated read the
            // bind flow uses must confirm the signed-in account owns it before
            // anything is overwritten.
            let account = current_steam_id(session)?;
            let item = read_own_item(session, file_id)?;
            match workshop_ownership(account, request.app_id, item.as_ref()) {
                WorkshopOwnership::Owned => {}
                WorkshopOwnership::OtherAccount => {
                    return Err((
                        HostErrorCode::NoAccount,
                        format!(
                            "Workshop item {file_id} belongs to another Steam account; refusing to update it"
                        ),
                    ))
                }
                WorkshopOwnership::OtherApp => {
                    return Err((
                        HostErrorCode::InvalidData,
                        format!(
                            "Workshop item {file_id} was not created for Steam app {}",
                            request.app_id
                        ),
                    ))
                }
                WorkshopOwnership::Unbound | WorkshopOwnership::Unverified => {
                    return Err((
                        HostErrorCode::AccountDataUnavailable,
                        format!(
                            "Steam could not verify the owner of Workshop item {file_id}; refusing to update it"
                        ),
                    ))
                }
            }
            (file_id, false)
        }
        None => {
            let call = unsafe {
                let create = export(session, "SteamAPI_ISteamUGC_CreateItem")?;
                let function: unsafe extern "C" fn(*mut c_void, u32, u32) -> u64 =
                    std::mem::transmute(create);
                function(ugc, request.app_id, ITEM_TYPE_COMMUNITY)
            };
            if call == 0 {
                return Err((
                    HostErrorCode::AccountDataUnavailable,
                    "Steam did not start the Workshop item creation".into(),
                ));
            }
            let result = wait_for_result(session, utils, call, CREATE_RESULT_CALLBACK)?;
            if result.eresult != RESULT_OK || result.file_id == 0 {
                return Err((
                    HostErrorCode::AccountDataUnavailable,
                    format!(
                        "Steam rejected the Workshop item creation (EResult {})",
                        result.eresult
                    ),
                ));
            }
            if result.needs_legal_agreement {
                return Err((
                    HostErrorCode::AccountDataUnavailable,
                    "Accept the Steam Workshop legal agreement before publishing".into(),
                ));
            }
            (result.file_id, true)
        }
    };

    let handle = unsafe {
        let start = export(session, "SteamAPI_ISteamUGC_StartItemUpdate")?;
        let function: unsafe extern "C" fn(*mut c_void, u32, u64) -> u64 =
            std::mem::transmute(start);
        function(ugc, request.app_id, file_id)
    };
    if handle == 0 {
        return Err((
            HostErrorCode::AccountDataUnavailable,
            "Steam did not open an update session for the Workshop item".into(),
        ));
    }

    set_text(
        session,
        ugc,
        handle,
        "SteamAPI_ISteamUGC_SetItemTitle",
        &request.title,
    )?;
    set_text(
        session,
        ugc,
        handle,
        "SteamAPI_ISteamUGC_SetItemDescription",
        &request.description,
    )?;
    set_text(
        session,
        ugc,
        handle,
        "SteamAPI_ISteamUGC_SetItemContent",
        &request.content_path,
    )?;
    if let Some(preview) = request.preview_path.as_deref() {
        set_text(
            session,
            ugc,
            handle,
            "SteamAPI_ISteamUGC_SetItemPreview",
            preview,
        )?;
    }
    set_visibility(session, ugc, handle, request.visibility)?;
    set_tags(session, ugc, handle, &request.tags)?;
    set_extra_previews(session, ugc, handle, request)?;
    set_content_descriptors(session, ugc, handle, &request.content_descriptors)?;

    let submit_call = unsafe {
        let submit = export(session, "SteamAPI_ISteamUGC_SubmitItemUpdate")?;
        let function: unsafe extern "C" fn(*mut c_void, u64, *const c_char) -> u64 =
            std::mem::transmute(submit);
        let note = CString::new(request.change_note.as_str()).map_err(|_| {
            (
                HostErrorCode::InvalidData,
                "invalid change note".to_string(),
            )
        })?;
        function(ugc, handle, note.as_ptr())
    };
    if submit_call == 0 {
        return Err((
            HostErrorCode::AccountDataUnavailable,
            "Steam did not start the Workshop upload".into(),
        ));
    }
    let submitted = wait_for_result(session, utils, submit_call, SUBMIT_RESULT_CALLBACK)?;
    if submitted.eresult != RESULT_OK {
        return Err((
            HostErrorCode::AccountDataUnavailable,
            format!(
                "Steam rejected the Workshop upload (EResult {})",
                submitted.eresult
            ),
        ));
    }
    if submitted.needs_legal_agreement {
        return Err((
            HostErrorCode::AccountDataUnavailable,
            "Accept the Steam Workshop legal agreement before publishing".into(),
        ));
    }
    let confirmed_id = if submitted.file_id == 0 {
        file_id
    } else {
        submitted.file_id
    };

    let mut warnings = Vec::new();
    let mut localizations_applied = 0usize;
    for localization in &request.localizations {
        match submit_localization(
            session,
            ugc,
            utils,
            request.app_id,
            confirmed_id,
            localization,
        ) {
            Ok(()) => localizations_applied += 1,
            Err((_, message)) => warnings.push(message),
        }
    }
    Ok(PublishOutcome {
        published_file_id: confirmed_id,
        created,
        localizations_applied,
        warnings,
    })
}

fn submit_localization(
    session: &SteamSession,
    ugc: *mut c_void,
    utils: *mut c_void,
    app_id: u32,
    file_id: u64,
    localization: &PublishLocalization,
) -> HostResult<()> {
    let handle = unsafe {
        let start = export(session, "SteamAPI_ISteamUGC_StartItemUpdate")?;
        let function: unsafe extern "C" fn(*mut c_void, u32, u64) -> u64 =
            std::mem::transmute(start);
        function(ugc, app_id, file_id)
    };
    if handle == 0 {
        return Err((
            HostErrorCode::AccountDataUnavailable,
            format!(
                "{}: Steam did not open a localized update session",
                localization.language
            ),
        ));
    }
    set_text(
        session,
        ugc,
        handle,
        "SteamAPI_ISteamUGC_SetItemUpdateLanguage",
        &localization.language,
    )?;
    set_text(
        session,
        ugc,
        handle,
        "SteamAPI_ISteamUGC_SetItemTitle",
        &localization.title,
    )?;
    set_text(
        session,
        ugc,
        handle,
        "SteamAPI_ISteamUGC_SetItemDescription",
        &localization.description,
    )?;
    let call = unsafe {
        let submit = export(session, "SteamAPI_ISteamUGC_SubmitItemUpdate")?;
        let function: unsafe extern "C" fn(*mut c_void, u64, *const c_char) -> u64 =
            std::mem::transmute(submit);
        let note = CString::new("PdxNext localized title").unwrap();
        function(ugc, handle, note.as_ptr())
    };
    if call == 0 {
        return Err((
            HostErrorCode::AccountDataUnavailable,
            format!(
                "{}: Steam did not start the localized upload",
                localization.language
            ),
        ));
    }
    let result = wait_for_result(session, utils, call, SUBMIT_RESULT_CALLBACK)?;
    if result.eresult != RESULT_OK {
        return Err((
            HostErrorCode::AccountDataUnavailable,
            format!(
                "{}: Steam rejected the localized upload (EResult {})",
                localization.language, result.eresult
            ),
        ));
    }
    if result.needs_legal_agreement {
        return Err((
            HostErrorCode::AccountDataUnavailable,
            format!(
                "{}: the Steam Workshop legal agreement is not accepted",
                localization.language
            ),
        ));
    }
    Ok(())
}

fn set_content_descriptors(
    session: &SteamSession,
    ugc: *mut c_void,
    handle: u64,
    descriptors: &[u32],
) -> HostResult<()> {
    if descriptors.is_empty() {
        return Ok(());
    }
    for descriptor in descriptors {
        if !CONTENT_DESCRIPTOR_IDS.contains(descriptor) {
            return Err((
                HostErrorCode::InvalidData,
                format!("invalid content descriptor {descriptor}"),
            ));
        }
        let ok = unsafe {
            let address = export(session, "SteamAPI_ISteamUGC_AddContentDescriptor")?;
            let function: unsafe extern "C" fn(*mut c_void, u64, u32) -> bool =
                std::mem::transmute(address);
            function(ugc, handle, *descriptor)
        };
        if !ok {
            return Err((
                HostErrorCode::AccountDataUnavailable,
                format!("Steam refused content descriptor {descriptor}"),
            ));
        }
    }
    Ok(())
}

fn set_text(
    session: &SteamSession,
    ugc: *mut c_void,
    handle: u64,
    symbol: &str,
    value: &str,
) -> HostResult<()> {
    let text = CString::new(value).map_err(|_| {
        (
            HostErrorCode::InvalidData,
            format!("invalid text for {symbol}"),
        )
    })?;
    let ok = unsafe {
        let address = export(session, symbol)?;
        let function: unsafe extern "C" fn(*mut c_void, u64, *const c_char) -> bool =
            std::mem::transmute(address);
        function(ugc, handle, text.as_ptr())
    };
    if ok {
        Ok(())
    } else {
        Err((
            HostErrorCode::AccountDataUnavailable,
            format!("Steam refused {symbol}"),
        ))
    }
}

fn set_visibility(
    session: &SteamSession,
    ugc: *mut c_void,
    handle: u64,
    visibility: u32,
) -> HostResult<()> {
    let ok = unsafe {
        let address = export(session, "SteamAPI_ISteamUGC_SetItemVisibility")?;
        let function: unsafe extern "C" fn(*mut c_void, u64, i32) -> bool =
            std::mem::transmute(address);
        function(ugc, handle, visibility as i32)
    };
    if ok {
        Ok(())
    } else {
        Err((
            HostErrorCode::AccountDataUnavailable,
            "Steam refused the Workshop visibility".into(),
        ))
    }
}

fn set_tags(
    session: &SteamSession,
    ugc: *mut c_void,
    handle: u64,
    tags: &[String],
) -> HostResult<()> {
    if tags.is_empty() {
        return Ok(());
    }
    let mut strings = Vec::with_capacity(tags.len());
    for tag in tags {
        strings.push(CString::new(tag.as_str()).map_err(|_| {
            (
                HostErrorCode::InvalidData,
                "invalid Workshop tag".to_string(),
            )
        })?);
    }
    let pointers: Vec<*const c_char> = strings.iter().map(|value| value.as_ptr()).collect();
    let ok = unsafe {
        let address = export(session, "SteamAPI_ISteamUGC_SetItemTags")?;
        let function: unsafe extern "C" fn(*mut c_void, u64, *const SteamParamStringArray) -> bool =
            std::mem::transmute(address);
        let array = SteamParamStringArray {
            strings: pointers.as_ptr(),
            count: pointers.len() as i32,
        };
        function(ugc, handle, &array)
    };
    if ok {
        Ok(())
    } else {
        Err((
            HostErrorCode::AccountDataUnavailable,
            "Steam refused the Workshop tags".into(),
        ))
    }
}

fn set_extra_previews(
    session: &SteamSession,
    ugc: *mut c_void,
    handle: u64,
    request: &PublishRequest,
) -> HostResult<()> {
    for preview in &request.preview_paths {
        let path = CString::new(preview.as_str()).map_err(|_| {
            (
                HostErrorCode::InvalidData,
                "invalid preview path".to_string(),
            )
        })?;
        let ok = unsafe {
            let address = export(session, "SteamAPI_ISteamUGC_AddItemPreviewFile")?;
            let function: unsafe extern "C" fn(*mut c_void, u64, *const c_char, i32) -> bool =
                std::mem::transmute(address);
            function(ugc, handle, path.as_ptr(), PREVIEW_TYPE_IMAGE)
        };
        if !ok {
            return Err((
                HostErrorCode::AccountDataUnavailable,
                format!("Steam refused the preview file {}", preview),
            ));
        }
    }
    for video in &request.preview_video_ids {
        let id = CString::new(video.as_str()).map_err(|_| {
            (
                HostErrorCode::InvalidData,
                "invalid preview video id".to_string(),
            )
        })?;
        let ok = unsafe {
            let address = export(session, "SteamAPI_ISteamUGC_AddItemPreviewVideo")?;
            let function: unsafe extern "C" fn(*mut c_void, u64, *const c_char) -> bool =
                std::mem::transmute(address);
            function(ugc, handle, id.as_ptr())
        };
        if !ok {
            return Err((
                HostErrorCode::AccountDataUnavailable,
                format!("Steam refused the preview video {video}"),
            ));
        }
    }
    Ok(())
}

/// Steamworks passes tag arrays as a pointer to a `{ const char**, int32 }` pair.
#[repr(C)]
struct SteamParamStringArray {
    strings: *const *const c_char,
    count: i32,
}

/// The result of one asynchronous Steam call.
struct CallResult {
    eresult: i32,
    file_id: u64,
    needs_legal_agreement: bool,
}

/// Wait for an asynchronous Steam call and read its result.
///
/// `callback_id` is the result type Steam reports for this call: the item
/// creation and the upload use different ones. The payload layouts match the
/// old launcher's definitions, which follow the Steamworks headers. Both
/// start with the result code and carry the published file id at offset 8,
/// while the legal agreement flag sits at offset 16 for creation and at
/// offset 4 for updates.
fn wait_for_result(
    session: &SteamSession,
    utils: *mut c_void,
    call: u64,
    callback_id: i32,
) -> HostResult<CallResult> {
    let is_complete = unsafe {
        let address = export(session, "SteamAPI_ISteamUtils_IsAPICallCompleted")?;
        let function: unsafe extern "C" fn(*mut c_void, u64, *mut bool) -> bool =
            std::mem::transmute(address);
        function
    };
    let get_result = unsafe {
        let address = export(session, "SteamAPI_ISteamUtils_GetAPICallResult")?;
        let function: unsafe extern "C" fn(
            *mut c_void,
            u64,
            *mut c_void,
            i32,
            i32,
            *mut bool,
        ) -> bool = std::mem::transmute(address);
        function
    };
    let run_callbacks = unsafe {
        let address = export(session, "SteamAPI_RunCallbacks")?;
        let function: unsafe extern "C" fn() = std::mem::transmute(address);
        function
    };

    let deadline = Instant::now() + PUBLISH_TIMEOUT;
    loop {
        unsafe { run_callbacks() };
        let mut failed = false;
        if unsafe { is_complete(utils, call, &mut failed) } {
            if failed {
                return Err((
                    HostErrorCode::AccountDataUnavailable,
                    "Steam lost the Workshop upload result".into(),
                ));
            }
            let mut buffer = [0_u8; 24];
            let mut io_failed = false;
            let received = unsafe {
                get_result(
                    utils,
                    call,
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as i32,
                    callback_id,
                    &mut io_failed,
                )
            };
            if !received || io_failed {
                return Err((
                    HostErrorCode::InvalidData,
                    "Steam did not return a matching Workshop upload result".into(),
                ));
            }
            return Ok(parse_call_result(callback_id, &buffer));
        }
        wait_for_next_poll(deadline)?;
    }
}

/// Decode a Steamworks call result buffer.
///
/// `CreateItemResult_t` is `{ int32 result; uint64 publishedFileId;
/// bool needsLegalAgreement; }` and `SubmitItemUpdateResult_t` is
/// `{ int32 result; bool needsLegalAgreement; uint64 publishedFileId; }`.
fn parse_call_result(callback_id: i32, buffer: &[u8]) -> CallResult {
    let eresult = i32::from_le_bytes(
        buffer
            .get(0..4)
            .and_then(|bytes| bytes.try_into().ok())
            .unwrap_or_default(),
    );
    let file_id = u64::from_le_bytes(
        buffer
            .get(8..16)
            .and_then(|bytes| bytes.try_into().ok())
            .unwrap_or_default(),
    );
    let legal_offset = if callback_id == CREATE_RESULT_CALLBACK {
        16
    } else {
        4
    };
    CallResult {
        eresult,
        file_id,
        needs_legal_agreement: buffer.get(legal_offset) == Some(&1),
    }
}

fn wait_for_next_poll(deadline: Instant) -> HostResult<()> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err((
            HostErrorCode::Timeout,
            "Steam did not confirm the Workshop upload in time".into(),
        ));
    }
    std::thread::sleep(POLL_INTERVAL.min(remaining));
    Ok(())
}

fn export_fn<T: Copy>(session: &SteamSession, symbol: &str) -> HostResult<T> {
    let address = export(session, symbol)?;
    Ok(unsafe { std::mem::transmute_copy(&address) })
}

fn export(session: &SteamSession, symbol: &str) -> HostResult<*mut c_void> {
    session.export(symbol).ok_or_else(|| {
        (
            HostErrorCode::Unsupported,
            format!("Steamworks export {symbol} is unavailable"),
        )
    })
}

fn interface(session: &SteamSession, name: &str, versions: &[u8]) -> HostResult<*mut c_void> {
    // Versioned accessors come first: proxy loaders can leave their forward
    // slot at zero, and `SteamSession::export` refuses to call those shells.
    for version in versions {
        if let Some(address) = session.export(&format!("SteamAPI_{name}_v{version:03}")) {
            let accessor: unsafe extern "C" fn() -> *mut c_void =
                unsafe { std::mem::transmute(address) };
            let handle = unsafe { accessor() };
            if !handle.is_null() {
                return Ok(handle);
            }
        }
    }
    // The internal lookup negotiates with the running Steam client. Both the
    // short name and the canonical version string are tried because loaders
    // usually only know the canonical one.
    if let Some(address) = session.export("SteamInternal_FindOrCreateUserInterface") {
        let find: unsafe extern "system" fn(i32, *const u8) -> *mut c_void =
            unsafe { std::mem::transmute(address) };
        let user = session.steam_user();
        for version in versions {
            for candidate in [
                format!("{name}{version:03}"),
                format!(
                    "STEAM{}_INTERFACE_VERSION{version:03}",
                    name.to_ascii_uppercase()
                ),
            ] {
                let mut text = candidate;
                text.push('\0');
                let handle = unsafe { find(user, text.as_ptr()) };
                if !handle.is_null() {
                    return Ok(handle);
                }
            }
        }
    }
    Err((
        HostErrorCode::Unsupported,
        format!("Steamworks interface {name} is unavailable"),
    ))
}

/// The signed-in account's SteamID64, read from the live session.
fn current_steam_id(session: &SteamSession) -> HostResult<u64> {
    let user = interface(session, "SteamUser", &[23, 22, 21, 20, 19])?;
    let get_steam_id = export_fn::<unsafe extern "C" fn(*mut c_void) -> u64>(
        session,
        "SteamAPI_ISteamUser_GetSteamID",
    )?;
    let account = unsafe { get_steam_id(user) };
    if account == 0 || account as u32 == 0 {
        return Err((
            HostErrorCode::NoAccount,
            "Sign in to Steam to verify Workshop ownership".into(),
        ));
    }
    Ok(account)
}

/// `RemoteStorageGetPublishedFileDetailsResult_t` (callback 1318).
///
/// The field order follows `isteamremotestorage.h`; fixed-size UTF-8 buffers
/// are byte arrays read up to the first NUL, and the three `bool`s are one
/// byte each. Only the fields the ownership decision needs are decoded.
#[repr(C)]
struct OwnFileDetailResult {
    result: i32,
    published_file_id: u64,
    creator_app_id: u32,
    consumer_app_id: u32,
    title: [u8; 129],
    description: [u8; 8000],
    file_handle: u64,
    preview_file_handle: u64,
    owner_steam_id: u64,
    time_created: u32,
    time_updated: u32,
    visibility: i32,
    banned: bool,
    tags: [u8; 1025],
    tags_truncated: bool,
    file_name: [u8; 260],
    file_size: i32,
    preview_file_size: i32,
    url: [u8; 256],
    file_type: i32,
    accepted_for_use: bool,
}

impl Default for OwnFileDetailResult {
    fn default() -> Self {
        // The response buffer is filled by Steam; zero-init is the only
        // sound default for the large NUL-terminated C character arrays.
        unsafe { std::mem::zeroed() }
    }
}

fn read_fixed_utf8(buffer: &[u8]) -> String {
    let end = buffer.iter().position(|byte| *byte == 0).unwrap_or(buffer.len());
    String::from_utf8_lossy(&buffer[..end]).trim().to_string()
}

/// Read one Workshop item's detail through the authenticated session.
fn read_own_item(
    session: &SteamSession,
    file_id: u64,
) -> HostResult<Option<OwnedWorkshopItem>> {
    let remote_storage = interface(session, "SteamRemoteStorage", &[16, 15, 14, 13])?;
    let get_details = export_fn::<unsafe extern "C" fn(*mut c_void, u64, u32) -> u64>(
        session,
        "SteamAPI_ISteamRemoteStorage_GetPublishedFileDetails",
    )?;
    let call = unsafe { get_details(remote_storage, file_id, 0) };
    if call == 0 {
        return Ok(None);
    }
    let utils = interface(session, "SteamUtils", &[10, 9, 8, 7])?;
    let is_complete = export_fn::<
        unsafe extern "C" fn(*mut c_void, u64, *mut bool) -> bool,
    >(session, "SteamAPI_ISteamUtils_IsAPICallCompleted")?;
    let get_result = export_fn::<
        unsafe extern "C" fn(*mut c_void, u64, *mut c_void, i32, i32, *mut bool) -> bool,
    >(session, "SteamAPI_ISteamUtils_GetAPICallResult")?;
    let run_callbacks = export_fn::<unsafe extern "C" fn()>(session, "SteamAPI_RunCallbacks")?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        unsafe { run_callbacks() };
        let mut failed = false;
        if unsafe { is_complete(utils, call, &mut failed) } {
            if failed {
                return Ok(None);
            }
            let mut detail = OwnFileDetailResult::default();
            let mut io_failed = false;
            let received = unsafe {
                get_result(
                    utils,
                    call,
                    (&mut detail as *mut OwnFileDetailResult).cast(),
                    std::mem::size_of::<OwnFileDetailResult>() as i32,
                    DETAIL_RESULT_CALLBACK,
                    &mut io_failed,
                )
            };
            if !received || io_failed || detail.result != RESULT_OK {
                return Ok(None);
            }
            return Ok(Some(OwnedWorkshopItem {
                published_file_id: if detail.published_file_id == 0 {
                    file_id
                } else {
                    detail.published_file_id
                },
                title: read_fixed_utf8(&detail.title),
                tags: read_fixed_utf8(&detail.tags)
                    .split(',')
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty())
                    .map(str::to_string)
                    .collect(),
                visibility: detail.visibility,
                owner_steam_id: detail.owner_steam_id,
                creator_app_id: detail.creator_app_id,
                time_updated: detail.time_updated,
            }));
        }
        wait_for_next_poll(deadline)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::ModLocalization;

    fn draft(root: &Path) -> ModDraft {
        ModDraft {
            game_id: "ck3".to_string(),
            folder_name: "publish_probe".to_string(),
            name: "发布探针".to_string(),
            version: "1.0.0".to_string(),
            supported_version: "1.15.*".to_string(),
            tags: vec!["Gameplay".to_string()],
            description: "描述".to_string(),
            path: root.join("publish_probe"),
            picture: Some("cover.png".to_string()),
            workshop_id: None,
            visibility: "unlisted".to_string(),
            languages: vec![ModLocalization {
                language: "schinese".to_string(),
                title: "发布探针".to_string(),
                description: "描述".to_string(),
            }],
            attachments: Vec::new(),
            youtube_url: String::new(),
            published: false,
        }
    }

    fn temp_root(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "pdxnext-publish-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(root.join("publish_probe")).expect("content dir");
        std::fs::write(root.join("publish_probe").join("cover.png"), b"png").expect("cover");
        root
    }

    #[test]
    fn request_carries_resolved_paths_tags_visibility_and_localizations() {
        let root = temp_root("request");
        let request = build_request(&draft(&root)).expect("request");
        assert_eq!(request.app_id, 1158310);
        assert_eq!(request.title, "发布探针");
        assert_eq!(request.visibility, 3);
        assert_eq!(request.tags, vec!["Gameplay".to_string()]);
        assert_eq!(request.localizations.len(), 1);
        assert_eq!(request.localizations[0].language, "schinese");
        assert!(request
            .preview_path
            .as_deref()
            .unwrap()
            .ends_with("cover.png"));
        assert!(Path::new(&request.content_path).is_dir());
        assert!(request.published_file_id.is_none());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn request_keeps_a_bound_workshop_id_and_skips_english_localizations() {
        let root = temp_root("bound");
        let mut draft = draft(&root);
        draft.workshop_id = Some("123456789".to_string());
        draft.languages.push(ModLocalization {
            language: "english".to_string(),
            title: "Probe".to_string(),
            description: String::new(),
        });
        let request = build_request(&draft).expect("request");
        assert_eq!(request.published_file_id, Some(123456789));
        assert_eq!(request.localizations.len(), 1);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn request_rejects_a_draft_without_a_usable_cover() {
        let root = temp_root("nocover");
        let mut draft = draft(&root);
        draft.picture = Some("missing.png".to_string());
        let error = build_request(&draft).expect_err("missing cover");
        assert_eq!(error.kind, ErrorKind::InvalidData);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn request_rejects_an_unknown_game_before_any_host_work() {
        let root = temp_root("unknown");
        let mut draft = draft(&root);
        draft.game_id = "not_a_game".to_string();
        let error = build_request(&draft).expect_err("unknown game");
        assert_eq!(error.kind, ErrorKind::InvalidData);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn extra_previews_only_include_image_attachments() {
        let root = temp_root("previews");
        let content = root.join("publish_probe");
        std::fs::write(content.join("extra.png"), b"png").expect("extra preview");
        std::fs::write(content.join("notes.txt"), b"notes").expect("attachment");
        let mut draft = draft(&root);
        draft.attachments = vec![PathBuf::from("notes.txt"), PathBuf::from("extra.png")];

        let request = build_request(&draft).expect("request");
        assert_eq!(request.preview_paths.len(), 1);
        assert!(request.preview_paths[0].ends_with("extra.png"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn host_report_maps_failures_and_successes() {
        let success = serde_json::json!({
            "ok": true,
            "publishedFileId": 123456789,
            "created": true,
            "localizationsApplied": 1,
            "warnings": []
        });
        let outcome = parse_host_report(success).expect("outcome");
        assert_eq!(outcome.published_file_id, 123456789);
        assert!(outcome.created);
        assert_eq!(outcome.localizations_applied, 1);

        let failure = serde_json::json!({
            "ok": false,
            "code": "noAccount",
            "error": "Sign in to Steam"
        });
        let error = parse_host_report(failure).expect_err("failure");
        assert_eq!(error.kind, ErrorKind::Permission);
        assert!(error.message.contains("Sign in"));
    }

    #[test]
    fn every_host_failure_code_maps_to_an_actionable_error() {
        for (code, expected) in [
            ("steamNotRunning", ErrorKind::Io),
            ("noAccount", ErrorKind::Permission),
            ("accountDataUnavailable", ErrorKind::Network),
            ("missingLibrary", ErrorKind::NotFound),
            ("initFailed", ErrorKind::Io),
            ("unsupported", ErrorKind::Unsupported),
            ("timeout", ErrorKind::Io),
            ("invalidData", ErrorKind::InvalidData),
            ("badRequest", ErrorKind::InvalidData),
        ] {
            let payload = serde_json::json!({
                "ok": false,
                "code": code,
                "error": "detail"
            });
            let error = parse_host_report(payload).expect_err(code);
            assert_eq!(error.kind, expected, "code {code}");
        }
    }

    #[test]
    fn child_reports_a_bad_request_before_touching_steam() {
        let line = run_publish_host_verb(Path::new("unused.dll"), Path::new("missing-request.json"));
        let payload = line.strip_prefix(RESULT_PREFIX).expect("prefix");
        let report: HostReport = serde_json::from_str(payload).expect("report");
        assert!(!report.ok);
        assert_eq!(report.code, Some(HostErrorCode::BadRequest));
        assert!(report.published_file_id.is_none());
    }

    #[test]
    fn request_file_round_trips_through_the_child_format() {
        let root = temp_root("roundtrip");
        let request = build_request(&draft(&root)).expect("request");
        let path = write_request_file(&request).expect("request file");
        let loaded = read_request(&path).expect("read back");
        assert_eq!(loaded, request);
        std::fs::remove_file(&path).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn call_results_are_decoded_with_their_own_layouts() {
        // CreateItemResult_t: result=1, publishedFileId=42, legal=false.
        let mut created = [0_u8; 24];
        created[0..4].copy_from_slice(&1_i32.to_le_bytes());
        created[8..16].copy_from_slice(&42_u64.to_le_bytes());
        created[16] = 0;
        let parsed = parse_call_result(CREATE_RESULT_CALLBACK, &created);
        assert_eq!(parsed.eresult, 1);
        assert_eq!(parsed.file_id, 42);
        assert!(!parsed.needs_legal_agreement);

        // SubmitItemUpdateResult_t: result=1, legal=true at offset 4,
        // publishedFileId=42 at offset 8.
        let mut submitted = [0_u8; 24];
        submitted[0..4].copy_from_slice(&1_i32.to_le_bytes());
        submitted[4] = 1;
        submitted[8..16].copy_from_slice(&42_u64.to_le_bytes());
        let parsed = parse_call_result(SUBMIT_RESULT_CALLBACK, &submitted);
        assert_eq!(parsed.eresult, 1);
        assert_eq!(parsed.file_id, 42);
        assert!(parsed.needs_legal_agreement);

        // A rejected creation carries Steam's EResult and no file id.
        let mut rejected = [0_u8; 24];
        rejected[0..4].copy_from_slice(&8_i32.to_le_bytes());
        let parsed = parse_call_result(CREATE_RESULT_CALLBACK, &rejected);
        assert_eq!(parsed.eresult, 8);
        assert_eq!(parsed.file_id, 0);
    }

    #[test]
    fn ownership_requires_the_signed_in_owner_and_the_same_app() {
        let item = OwnedWorkshopItem {
            published_file_id: 42,
            title: "发布探针".to_string(),
            tags: vec!["Gameplay".to_string()],
            visibility: 2,
            owner_steam_id: 76561198370719182,
            creator_app_id: 1158310,
            time_updated: 1_700_000_000,
        };
        assert_eq!(
            workshop_ownership(76561198370719182, 1158310, Some(&item)),
            WorkshopOwnership::Owned
        );
        assert!(workshop_ownership(76561198370719182, 1158310, Some(&item)).allows_update());
        assert_eq!(
            workshop_ownership(76561198000000001, 1158310, Some(&item)),
            WorkshopOwnership::OtherAccount
        );
        assert_eq!(
            workshop_ownership(76561198370719182, 529340, Some(&item)),
            WorkshopOwnership::OtherApp
        );
        assert_eq!(
            workshop_ownership(0, 1158310, Some(&item)),
            WorkshopOwnership::OtherAccount
        );
        assert_eq!(
            workshop_ownership(76561198370719182, 1158310, None),
            WorkshopOwnership::Unverified
        );
        assert!(!WorkshopOwnership::OtherAccount.allows_update());
        assert!(!WorkshopOwnership::Unverified.allows_update());
        assert!(WorkshopOwnership::Unbound.allows_update());
    }

    #[test]
    fn fixed_utf8_buffers_stop_at_the_first_nul() {
        let mut buffer = [0u8; 129];
        let text = "维多利亚 3".as_bytes();
        buffer[..text.len()].copy_from_slice(text);
        buffer[text.len()] = 0;
        buffer[text.len() + 1] = b'X';
        assert_eq!(read_fixed_utf8(&buffer), "维多利亚 3");
        assert_eq!(read_fixed_utf8(&[0u8; 8]), "");
    }
}
