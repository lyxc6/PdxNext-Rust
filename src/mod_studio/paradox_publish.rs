//! Paradox Mods publishing contract for the Mod Studio page.
//!
//! The desktop SDK owns packaging, upload and the backend confirmation. This
//! module validates the local draft before any account-bound work and owns the
//! request and result types shared with the one-shot SDK host.

use super::{absolute_path, clean_tags, preview_publish};
use crate::contracts::{AppError, AppResult, ErrorKind, ModDraft};
use crate::paradox_mods::catalog_game_id;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const MAX_SCREENSHOTS: usize = 8;
pub const MAX_DEPENDENCIES: usize = 32;
pub const MAX_CHANGELOG_BYTES: usize = 20_000;
const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp"];

/// The page's persisted publishing fields that are not part of `ModDraft`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParadoxPublishSettings {
    pub mod_id: Option<String>,
    pub changelog: String,
    pub dependencies: Vec<ParadoxDependency>,
    #[serde(default)]
    pub screenshot_files: Vec<String>,
}

impl ParadoxPublishSettings {
    pub fn load(target: &Path) -> AppResult<Self> {
        let path = settings_path(target);
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                AppError::new(
                    ErrorKind::InvalidData,
                    format!("无法读取 Paradox 发布设置 {}: {error}", path.display()),
                )
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(AppError::path(&path, error)),
        }
    }

    pub fn save(&self, target: &Path) -> AppResult<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|error| {
            AppError::new(ErrorKind::InvalidData, format!("serialize Paradox publish settings: {error}"))
        })?;
        super::descriptor::atomic_write(&settings_path(target), &bytes)
    }

    pub fn mod_id_number(&self) -> AppResult<Option<i32>> {
        let Some(value) = self.mod_id.as_deref().map(str::trim).filter(|value| !value.is_empty()) else {
            return Ok(None);
        };
        let id = value.parse::<i32>().map_err(|_| {
            AppError::new(ErrorKind::InvalidData, "Paradox Mod ID 必须是正整数")
        })?;
        if id <= 0 {
            return Err(AppError::new(ErrorKind::InvalidData, "Paradox Mod ID 必须是正整数"));
        }
        Ok(Some(id))
    }
}

pub fn settings_path(target: &Path) -> PathBuf {
    target.join(".pdxnext-paradox-publish.json")
}

/// A dependency shown on Paradox Mods. `ModDependency` in SDK 2.5.0 requires
/// a non-empty identifier, display name and type for both Mods and DLCs.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParadoxDependency {
    #[serde(default)]
    pub kind: ParadoxDependencyKind,
    pub id: Option<i32>,
    pub display_name: String,
    #[serde(default)]
    pub version: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParadoxDependencyKind {
    #[default]
    Mod,
    Dlc,
}

impl ParadoxDependency {
    pub fn mod_id(value: impl Into<String>) -> AppResult<Self> {
        let id = value
            .into()
            .trim()
            .parse::<i32>()
            .map_err(|_| AppError::new(ErrorKind::InvalidData, "依赖 Mod ID 必须是正整数"))?;
        if id <= 0 {
            return Err(AppError::new(ErrorKind::InvalidData, "依赖 Mod ID 必须是正整数"));
        }
        Ok(Self {
            kind: ParadoxDependencyKind::Mod,
            id: Some(id),
            display_name: format!("Mod #{id}"),
            version: String::new(),
        })
    }

    /// DLC entries accept either a numeric DLC ID or a stable display key.
    /// Keep the entered value as the SDK identifier so an installed SDK
    /// dependency can refer to that same DLC entry.
    pub fn dlc(value: impl Into<String>) -> AppResult<Self> {
        let value = value.into().trim().to_string();
        if value.is_empty() || value.len() > 160 {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "DLC 依赖必须填写 1–160 个 UTF-8 字节的 ID 或名称",
            ));
        }
        let id = value.parse::<i32>().ok().filter(|id| *id > 0);
        Ok(Self {
            kind: ParadoxDependencyKind::Dlc,
            id,
            display_name: value.clone(),
            version: String::new(),
        })
    }

    pub fn sdk_id(&self) -> Option<String> {
        self.id
            .map(|id| id.to_string())
            .or_else(|| (self.kind == ParadoxDependencyKind::Dlc).then(|| self.display_name.trim().to_string()))
            .filter(|id| !id.is_empty())
    }

    pub fn label(&self) -> String {
        match (self.kind, self.id) {
            (ParadoxDependencyKind::Mod, Some(id)) => {
                format!("{} · Mod #{}", self.display_name, id)
            }
            (ParadoxDependencyKind::Dlc, Some(id)) => {
                format!("{} · DLC #{}", self.display_name, id)
            }
            (_, None) => self.display_name.clone(),
        }
    }
}

/// Request sent through the existing Paradox SDK RPC host. The host registers
/// the local draft as a WIP and calls the appropriate publish method.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParadoxPublishRequest {
    pub action: String,
    pub account_id: String,
    pub session_token: String,
    #[serde(default)]
    pub receipts: Vec<ParadoxReceipt>,
    pub upload_root: String,
    pub publish: ParadoxPublishPayload,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParadoxReceipt {
    pub title: String,
    pub kind: String,
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParadoxPublishPayload {
    pub wip_guid: String,
    pub content_path: String,
    pub title: String,
    pub description: String,
    pub recommended_game_version: String,
    pub user_mod_version: String,
    pub mod_id: Option<i32>,
    pub tags: Vec<String>,
    pub thumbnail_file: String,
    pub screenshot_files: Vec<String>,
    pub dependencies: Vec<ParadoxDependency>,
    pub changelog: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParadoxPublishOutcome {
    pub mod_id: String,
    pub user_mod_version: String,
    pub mod_version: Option<String>,
    pub created: bool,
    pub state: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParadoxPublishPreflight {
    pub title: String,
    pub description: String,
    pub game: String,
    pub mod_id: Option<i32>,
    pub update: bool,
    pub thumbnail: Option<PathBuf>,
    pub screenshots: Vec<String>,
    pub dependencies: Vec<ParadoxDependency>,
    pub changelog: String,
    pub asset_count: usize,
    pub warnings: Vec<String>,
    pub can_publish: bool,
    pub payload_json: String,
}

/// Reuse the draft's existing fields, cover, screenshots and metadata, then
/// validate only the gaps that Paradox publishing introduces.
pub fn preflight(
    draft: &ModDraft,
    settings: &ParadoxPublishSettings,
) -> AppResult<ParadoxPublishPreflight> {
    let game = catalog_game_id(&draft.game_id)
        .ok_or_else(|| AppError::unsupported("此游戏尚未确认 Paradox Mods 发布目录"))?
        .to_string();
    let target = absolute_path(&draft.path).canonicalize().map_err(|error| {
        AppError::path(&draft.path, error)
    })?;
    if !target.is_dir() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("Mod 内容目录不存在: {}", target.display()),
        ));
    }
    let steam_preview = preview_publish(draft)?;
    let title = draft.name.trim().to_string();
    let description = draft.description.trim().to_string();
    let mut warnings = Vec::new();
    let mut blocking = false;

    if title.is_empty() || title.len() > 160 {
        warnings.push("标题必须为 1–160 个 UTF-8 字节".to_string());
        blocking = true;
    }
    if description.len() > 20_000 {
        warnings.push("描述超过 Paradox Mods 的 20000 字节上限".to_string());
        blocking = true;
    }
    if description.is_empty() {
        warnings.push("描述为空；Paradox Mods 条目通常需要填写描述".to_string());
        blocking = true;
    }
    if draft.version.trim().is_empty() || draft.version.len() > 64 {
        warnings.push("Mod 版本必须为 1–64 个字符".to_string());
        blocking = true;
    }
    if settings.changelog.len() > MAX_CHANGELOG_BYTES {
        warnings.push(format!("更新日志超过 {MAX_CHANGELOG_BYTES} 字节上限"));
        blocking = true;
    }
    let mod_id = settings.mod_id_number()?;
    if mod_id.is_some() && settings.changelog.trim().is_empty() {
        warnings.push("更新已有条目时必须填写本次更新日志".to_string());
        blocking = true;
    }
    if mod_id.is_some() && draft.supported_version.trim().is_empty() {
        warnings.push("更新已有条目时必须填写受支持的游戏版本".to_string());
        blocking = true;
    }
    let tags = clean_tags(&draft.tags);
    if mod_id.is_some() && tags.is_empty() {
        warnings.push("更新已有条目时至少需要一个标签".to_string());
        blocking = true;
    }

    let thumbnail = resolve_cover(&target, draft)?;
    if thumbnail.is_none() && mod_id.is_none() {
        warnings.push("尚未设置可用的 Paradox 封面 thumbnail.png 或原草稿封面".to_string());
        blocking = true;
    }
    let screenshots = resolve_screenshots(
        &target,
        settings,
        &draft.attachments,
        &mut warnings,
        &mut blocking,
    );
    validate_dependencies(&settings.dependencies, &mut warnings, &mut blocking);

    let dependencies = deduplicate_dependencies(&settings.dependencies);
    let thumbnail_file = thumbnail
        .as_deref()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("thumbnail.png")
        .to_string();
    let payload = ParadoxPublishPayload {
        wip_guid: String::new(),
        content_path: target.to_string_lossy().to_string(),
        title: title.clone(),
        description: description.clone(),
        recommended_game_version: draft.supported_version.trim().to_string(),
        user_mod_version: draft.version.trim().to_string(),
        mod_id,
        tags,
        thumbnail_file,
        screenshot_files: screenshots.clone(),
        dependencies: dependencies.clone(),
        changelog: settings.changelog.trim().to_string(),
    };
    let payload_json = serde_json::to_string_pretty(&payload).map_err(|error| {
        AppError::new(ErrorKind::InvalidData, format!("serialize Paradox publish payload: {error}"))
    })?;
    Ok(ParadoxPublishPreflight {
        title,
        description,
        game,
        mod_id,
        update: mod_id.is_some(),
        thumbnail,
        screenshots,
        dependencies,
        changelog: settings.changelog.clone(),
        asset_count: steam_preview.asset_count,
        warnings,
        can_publish: !blocking,
        payload_json,
    })
}

fn resolve_cover(target: &Path, draft: &ModDraft) -> AppResult<Option<PathBuf>> {
    if let Some(path) = draft.picture.as_deref().and_then(|value| resolve_picture(target, value)) {
        if is_usable_image(&path) {
            return Ok(Some(path));
        }
    }
    for candidate in [target.join("thumbnail.png"), target.join(".metadata").join("thumbnail.png")] {
        if is_usable_image(&candidate) {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

fn resolve_picture(target: &Path, picture: &str) -> Option<PathBuf> {
    let picture = picture.trim();
    if picture.is_empty() {
        return None;
    }
    let raw = Path::new(picture);
    let mut candidates = if raw.is_absolute() {
        vec![raw.to_path_buf()]
    } else {
        vec![target.join(raw), target.join(".metadata").join(raw)]
    };
    candidates.retain(|path| path.is_file());
    let canonical_target = target.canonicalize().ok()?;
    candidates.into_iter().find_map(|path| {
        let canonical = path.canonicalize().ok()?;
        canonical.starts_with(&canonical_target).then_some(canonical)
    })
}

fn resolve_screenshots(
    target: &Path,
    settings: &ParadoxPublishSettings,
    attachments: &[PathBuf],
    warnings: &mut Vec<String>,
    blocking: &mut bool,
) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    let candidates: Vec<(String, PathBuf)> = if settings.screenshot_files.is_empty() {
        default_screenshot_candidates(target, attachments)
    } else {
        settings
            .screenshot_files
            .iter()
            .map(|raw| {
                let name = Path::new(raw.trim())
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
                    .to_string();
                let path = screenshot_path(target, &name).unwrap_or_else(|| target.join(&name));
                (name, path)
            })
            .collect()
    };
    for (name, path) in candidates {
        if name.is_empty() || name == "." || name == ".." || !seen.insert(name.to_ascii_lowercase()) {
            continue;
        }
        if !is_usable_image(&path) {
            warnings.push(format!("截图不存在、不可读取或格式不受支持: {name}"));
            *blocking = true;
            continue;
        }
        if names.len() == MAX_SCREENSHOTS {
            warnings.push(format!("截图超过 {MAX_SCREENSHOTS} 张，只上传前 {MAX_SCREENSHOTS} 张"));
            break;
        }
        names.push(name);
    }
    names
}

fn screenshot_path(target: &Path, name: &str) -> Option<PathBuf> {
    [".metadata", "", "_attachments"]
        .into_iter()
        .map(|directory| {
            if directory.is_empty() {
                target.join(name)
            } else {
                target.join(directory).join(name)
            }
        })
        .find(|path| path.is_file())
}

fn default_screenshot_candidates(target: &Path, attachments: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    for directory in [target.join(".metadata"), target.to_path_buf()] {
        let Ok(entries) = fs::read_dir(&directory) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.eq_ignore_ascii_case("thumbnail.png")) {
                continue;
            }
            if is_usable_image(&path) {
                if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                    found.push((name.to_string(), path));
                }
            }
        }
    }
    for path in attachments {
        let Some(relative) = super::stored_attachment(target, path) else {
            continue;
        };
        let resolved = target.join(relative);
        let name = resolved.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        if !name.is_empty() && is_usable_image(&resolved) {
            found.push((name.to_string(), resolved));
        }
    }
    found.sort_by(|left, right| {
        left.0
            .to_ascii_lowercase()
            .cmp(&right.0.to_ascii_lowercase())
            .then_with(|| left.1.cmp(&right.1))
    });
    found
}

fn validate_dependencies(
    dependencies: &[ParadoxDependency],
    warnings: &mut Vec<String>,
    blocking: &mut bool,
) {
    if dependencies.len() > MAX_DEPENDENCIES {
        warnings.push(format!("依赖超过 {MAX_DEPENDENCIES} 项，只上传前 {MAX_DEPENDENCIES} 项"));
    }
    let mut seen = HashSet::new();
    for dependency in dependencies.iter().take(MAX_DEPENDENCIES) {
        if dependency.display_name.trim().is_empty() || dependency.display_name.len() > 160 {
            warnings.push("依赖缺少 1–160 个 UTF-8 字节的名称".to_string());
            *blocking = true;
        }
        if dependency.id.is_some_and(|id| id <= 0) || dependency.sdk_id().is_none() {
            warnings.push("依赖标识无效：Mod 依赖须为正整数 Mod ID，DLC 依赖须填写名称或正整数 ID".to_string());
            *blocking = true;
        }
        if !seen.insert((dependency.kind, dependency.id, dependency.display_name.trim().to_ascii_lowercase())) {
            continue;
        }
    }
}

fn deduplicate_dependencies(dependencies: &[ParadoxDependency]) -> Vec<ParadoxDependency> {
    let mut seen = HashSet::new();
    dependencies
        .iter()
        .filter(|dependency| {
            seen.insert((dependency.kind, dependency.id, dependency.display_name.trim().to_ascii_lowercase()))
        })
        .take(MAX_DEPENDENCIES)
        .cloned()
        .collect()
}

pub fn is_usable_image(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()).is_some_and(is_image_name)
        && fs::metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0 && metadata.len() <= MAX_IMAGE_BYTES)
}

fn is_image_name(name: &str) -> bool {
    Path::new(name).extension().and_then(|ext| ext.to_str()).is_some_and(|ext| {
        IMAGE_EXTENSIONS.iter().any(|allowed| allowed.eq_ignore_ascii_case(ext))
    })
}

pub fn build_transport_request(
    preflight: &ParadoxPublishPreflight,
    account_id: &str,
    session_token: &str,
    receipts: Vec<ParadoxReceipt>,
) -> AppResult<ParadoxPublishRequest> {
    if !preflight.can_publish {
        return Err(AppError::new(ErrorKind::InvalidData, "Paradox 发布前检查未通过"));
    }
    let mut payload: ParadoxPublishPayload = serde_json::from_str(&preflight.payload_json).map_err(|error| {
        AppError::new(ErrorKind::InvalidData, format!("invalid Paradox publish payload: {error}"))
    })?;
    payload.wip_guid = wip_guid(Path::new(&payload.content_path));
    let root = std::env::temp_dir().join("pdxnext-paradox-request-root");
    Ok(transport_request(payload, &root.to_string_lossy(), account_id, session_token, receipts))
}

fn transport_request(
    publish: ParadoxPublishPayload,
    upload_root: &str,
    account_id: &str,
    session_token: &str,
    receipts: Vec<ParadoxReceipt>,
) -> ParadoxPublishRequest {
    ParadoxPublishRequest {
        action: "publish".to_string(),
        account_id: account_id.to_string(),
        session_token: session_token.to_string(),
        receipts,
        upload_root: upload_root.to_string(),
        publish,
    }
}

pub fn prepare_transport_request(
    preflight: &ParadoxPublishPreflight,
    upload_root: &Path,
    account_id: &str,
    session_token: &str,
    receipts: Vec<ParadoxReceipt>,
) -> AppResult<ParadoxPublishRequest> {
    let mut payload: ParadoxPublishPayload = serde_json::from_str(&preflight.payload_json).map_err(|error| {
        AppError::new(ErrorKind::InvalidData, format!("invalid Paradox publish payload: {error}"))
    })?;
    payload.wip_guid = wip_guid(Path::new(&payload.content_path));
    if !upload_root.is_absolute() {
        return Err(AppError::new(ErrorKind::InvalidData, "Paradox 发布目录目标无效"));
    }
    if preflight.update != preflight.mod_id.is_some() {
        return Err(AppError::new(ErrorKind::InvalidData, "Paradox 发布目标状态不一致"));
    }
    Ok(transport_request(
        payload,
        &upload_root.to_string_lossy(),
        account_id,
        session_token,
        receipts,
    ))
}

pub fn persisted_receipts(
    data_root: &Path,
    account_id: &str,
    game_id: &str,
) -> AppResult<Vec<ParadoxReceipt>> {
    use sha2::{Digest, Sha256};
    let game = catalog_game_id(game_id)
        .ok_or_else(|| AppError::unsupported("此游戏尚未确认 Paradox Mods 发布目录"))?;
    let account = format!("{:x}", Sha256::digest(account_id.as_bytes()));
    let path = data_root
        .join("paradox-legal")
        .join(account)
        .join(format!("{game}.json"));
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
            AppError::new(ErrorKind::InvalidData, format!("无法读取法律文件确认记录: {error}"))
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(AppError::path(&path, error)),
    }
}

pub fn wip_guid(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let canonical = path.canonicalize().unwrap_or_else(|_| absolute_path(path)).to_string_lossy().replace('\\', "/");
    let digest = Sha256::digest(canonical.as_bytes());
    format!("pdxnext-{}", &format!("{digest:x}")[..32])
}

pub fn publish_root(data_root: &Path, account_id: &str, game_id: &str) -> AppResult<PathBuf> {
    use sha2::{Digest, Sha256};
    let game = catalog_game_id(game_id)
        .ok_or_else(|| AppError::unsupported("此游戏尚未确认 Paradox Mods 发布目录"))?;
    if !data_root.is_absolute() || account_id.trim().is_empty() {
        return Err(AppError::new(ErrorKind::InvalidData, "Paradox 发布目录目标无效"));
    }
    let account = format!("{:x}", Sha256::digest(account_id.as_bytes()));
    Ok(data_root
        .join("paradox-sdk-staging")
        .join(account)
        .join(game)
        .join("publish"))
}


pub type ProgressObserver<'a> = dyn FnMut(ParadoxPublishProgress) + 'a;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParadoxPublishProgress {
    pub stage: String,
    pub fraction: u8,
    pub processed_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

/// Run the same isolated `--rpc` host used by account and playset calls. The
/// page calls this while holding the account lease, so sign-out/refresh cannot
/// replace the credentials during an upload.
pub fn run_host(
    request: &ParadoxPublishRequest,
    game: &str,
    sdk_root: &Path,
    observer: &mut ProgressObserver<'_>,
) -> AppResult<ParadoxPublishOutcome> {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Command, Stdio};
    use std::time::Duration;

    validate_publish_request(request)?;
    let host = configured_host()?;
    let game = catalog_game_id(game)
        .ok_or_else(|| AppError::unsupported("此游戏尚未确认 Paradox Mods 发布目录"))?;
    if !sdk_root.is_absolute() || catalog_game_id(game).is_none() {
        return Err(AppError::new(ErrorKind::InvalidData, "Paradox 发布目录目标无效"));
    }
    fs::create_dir_all(sdk_root).map_err(|error| AppError::path(sdk_root, error))?;
    let mut body = serde_json::to_vec(request).map_err(|error| {
        AppError::new(ErrorKind::InvalidData, format!("serialize Paradox publish request: {error}"))
    })?;
    let mut command = Command::new(host);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .arg("--rpc")
        .arg(game)
        .arg(sdk_root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| AppError::io("无法启动 Paradox SDK 宿主", error))?;
    let mut input = child.stdin.take().ok_or_else(|| AppError::new(ErrorKind::Io, "SDK 宿主缺少输入管道"))?;
    let output = child.stdout.take().ok_or_else(|| AppError::new(ErrorKind::Io, "SDK 宿主缺少输出管道"))?;
    let stderr = child.stderr.take().ok_or_else(|| AppError::new(ErrorKind::Io, "SDK 宿主缺少进度管道"))?;
    let writer = std::thread::spawn(move || {
        let result = input.write_all(&body);
        body.fill(0);
        drop(input);
        result
    });
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = output.take(2 * 1024 * 1024 + 1).read_to_end(&mut bytes).map(|_| bytes);
        result
    });
    for line in BufReader::new(stderr).lines().map_while(Result::ok) {
        if let Some(progress) = parse_progress(&line) {
            observer(progress);
        }
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(3600);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(30)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AppError::new(ErrorKind::Network, "PDX 发布请求超时，结果未确认；重试前请核对创作者页面"));
            }
            Err(error) => return Err(AppError::io("等待 Paradox SDK 宿主", error)),
        }
    };
    if !status.success() || !matches!(writer.join(), Ok(Ok(()))) {
        return Err(AppError::new(ErrorKind::Io, "Paradox SDK 宿主退出，发布结果未确认"));
    }
    let bytes = reader.join().map_err(|_| AppError::new(ErrorKind::Io, "读取 Paradox SDK 发布结果失败"))?
        .map_err(|error| AppError::io("读取 Paradox SDK 发布结果", error))?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(AppError::new(ErrorKind::InvalidData, "Paradox SDK 发布结果过大"));
    }
    let envelope: HostReply = serde_json::from_slice(&bytes).map_err(|error| {
        AppError::new(ErrorKind::InvalidData, format!("Paradox SDK 发布结果格式无效: {error}"))
    })?;
    if !envelope.ok {
        return Err(host_error(envelope.error.as_deref().unwrap_or("sdk_failure")));
    }
    let outcome = envelope.data.ok_or_else(|| AppError::new(ErrorKind::InvalidData, "SDK 缺少发布结果"))?;
    Ok(outcome)
}

fn validate_publish_request(request: &ParadoxPublishRequest) -> AppResult<()> {
    let publish = &request.publish;
    let valid_wip = (8..=80).contains(&publish.wip_guid.len())
        && publish
            .wip_guid
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_');
    let mut dependency_keys = HashSet::new();
    let dependency_valid = publish.dependencies.len() <= MAX_DEPENDENCIES
        && publish.dependencies.iter().all(|dependency| {
            dependency.id.is_none_or(|id| id > 0)
                && dependency.sdk_id().is_some()
                && !dependency.display_name.trim().is_empty()
                && dependency.display_name.len() <= 160
                && dependency.version.chars().count() <= 64
                && dependency_keys.insert((
                    dependency.kind,
                    dependency.id,
                    dependency.display_name.trim().to_ascii_lowercase(),
                ))
        });
    let valid = request.action == "publish"
        && !request.account_id.trim().is_empty()
        && !request.session_token.trim().is_empty()
        && request.session_token.chars().count() <= 16_384
        && Path::new(&request.upload_root).is_absolute()
        && Path::new(&publish.content_path).is_absolute()
        && valid_wip
        && !publish.title.trim().is_empty()
        && publish.title.len() <= 160
        && !publish.description.trim().is_empty()
        && publish.description.len() <= 20_000
        && !publish.user_mod_version.trim().is_empty()
        && publish.user_mod_version.len() <= 64
        && !publish.recommended_game_version.trim().is_empty()
        && publish.recommended_game_version.len() <= 64
        && publish.mod_id.is_none_or(|id| id > 0)
        && publish.tags.len() <= 32
        && publish.tags.iter().all(|tag| !tag.trim().is_empty() && tag.len() <= 64)
        && is_leaf(&publish.thumbnail_file)
        && publish.screenshot_files.len() <= MAX_SCREENSHOTS
        && publish.screenshot_files.iter().all(|name| is_leaf(name))
        && dependency_valid
        && publish.changelog.len() <= MAX_CHANGELOG_BYTES;
    let update_metadata = publish.mod_id.is_none()
        || (!publish.tags.is_empty() && !publish.changelog.trim().is_empty());
    if valid && update_metadata {
        Ok(())
    } else {
        Err(AppError::new(ErrorKind::InvalidData, "Paradox 发布请求无效"))
    }
}

fn is_leaf(name: &str) -> bool {
    !name.trim().is_empty()
        && !name.contains(['/', '\\'])
        && name != "."
        && name != ".."
        && name.chars().all(|ch| ch >= ' ' && ch != '\u{7f}')
}

fn configured_host() -> AppResult<PathBuf> {
    let executable = std::env::current_exe().map_err(|error| AppError::io("定位 PdxNext", error))?;
    let bundled = executable.with_file_name("runtime").join("paradox/ParadoxModsHost.exe");
    if bundled.is_file() {
        return Ok(bundled);
    }
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("PDXNEXT_PARADOX_SDK_HOST").map(PathBuf::from) {
        if path.is_absolute() && path.is_file() {
            return Ok(path);
        }
    }
    Err(AppError::new(ErrorKind::NotFound, format!("缺少 Paradox SDK 宿主：{}", bundled.display())))
}

#[derive(Deserialize)]
struct HostReply {
    ok: bool,
    data: Option<ParadoxPublishOutcome>,
    error: Option<String>,
}

fn host_error(code: &str) -> AppError {
    let kind = match code {
        "invalid_request" | "duplicate" => ErrorKind::InvalidData,
        "account_unverified" | "forbidden" => ErrorKind::Permission,
        "legal_documents_pending" | "document_changed" => ErrorKind::Conflict,
        "not_found" => ErrorKind::NotFound,
        "timeout" | "network_interrupted" | "disk_full" | "sdk_rejected" => ErrorKind::Network,
        _ => ErrorKind::Io,
    };
    AppError::new(
        kind,
        match code {
            "account_unverified" => "Paradox 账号未通过 SDK 校验".to_string(),
            "legal_documents_pending" | "document_changed" => {
                crate::paradox_mods::sdk::LEGAL_PENDING.to_string()
            }
            "timeout" | "network_interrupted" => {
                "PDX 发布请求超时，结果未确认；重试前请核对创作者页面".to_string()
            }
            "disk_full" => " Paradox SDK 存储空间不足".trim().to_string(),
            "duplicate" => "已有同一发布请求正在处理".to_string(),
            "invalid_request" => "Paradox 发布请求无效".to_string(),
            "sdk_rejected" | "forbidden" => "Paradox SDK 拒绝了发布请求".to_string(),
            _ => format!("Paradox 发布失败：{code}"),
        },
    )
}

fn parse_progress(line: &str) -> Option<ParadoxPublishProgress> {
    let mut parts = line.strip_prefix("pdxnext-publish ")?.split_whitespace();
    let stage = parts.next()?.to_string();
    let fraction = parts.next()?.parse::<u8>().ok()?.min(100);
    let processed = parts.next().and_then(|value| value.parse().ok());
    let total = parts.next().and_then(|value| value.parse().ok());
    Some(ParadoxPublishProgress {
        stage,
        fraction,
        processed_bytes: processed,
        total_bytes: total,
    })
}
