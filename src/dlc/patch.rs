//! Local CreamAPI-style DLC authorization patch: inspection, apply and restore.
//!
//! Only the Steam API proxy DLL and its generated `cream_api.ini` are written.
//! DLC content files are never created or modified. The original DLL is taken
//! from the target installation itself and kept next to it as `*_o.dll`.

use crate::contracts::{AppError, AppResult, ErrorKind, GameInstallation};
use crate::games::fs_util::{atomic_write, revision_of_bytes};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const PATCH_INI_NAME: &str = "cream_api.ini";
pub const PATCH_INI_MARKER: &str = "; PdxNext";
const MAX_PATCH_DEPTH: usize = 3;

/// Patch assets are intentionally not published in the repository: the API
/// proxy DLLs are unreviewed binary artifacts and stay local-only. At runtime
/// the feature resolves them from the data root, so a clean checkout builds
/// and DLC patching reports Unsupported until the assets are supplied.
const PATCH_ASSETS_ENV: &str = "PDXNEXT_PATCH_ASSETS";

fn patch_assets_dir() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(PATCH_ASSETS_ENV) {
        let path = PathBuf::from(path);
        if path.is_dir() {
            return Some(path);
        }
    }
    let root = crate::paths::data_root();
    let local = root.join("patch_assets");
    local.is_dir().then_some(local)
}

fn patch_asset(name: &str) -> Option<PathBuf> {
    patch_assets_dir().map(|dir| dir.join(name))
}

fn load_asset_bytes(name: &str) -> AppResult<Vec<u8>> {
    let path = patch_asset(name).ok_or_else(|| {
        AppError::unsupported(format!(
            "DLC patch asset directory is missing; set {PATCH_ASSETS_ENV} or place the assets under the data root"
        ))
    })?;
    fs::read(&path).map_err(|error| AppError::path(&path, error))
}

fn load_asset_text(name: &str) -> AppResult<String> {
    let bytes = load_asset_bytes(name)?;
    String::from_utf8(bytes).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("DLC patch asset {name} is not UTF-8: {error}"),
        )
    })
}

pub fn patch_assets_available() -> bool {
    patch_assets_dir().is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DlcPatchState {
    /// No usable Steam API target or Steam app id was found.
    Unsupported,
    /// No `steam_api*.dll` exists in the candidate directories.
    NotDetected,
    /// The current DLL is an unmodified, known Steam build.
    Vanilla,
    /// The current DLL is an original Steam build whose version is not in the
    /// known-version table. Applying requires an explicit second confirmation.
    UnverifiedVersion,
    /// This launcher's loader, backup and marked ini are all present.
    Patched,
    /// A patch-like state exists but it was not cleanly created by this build.
    PatchedOther,
    /// A backup exists while the current DLL looks like an updated original
    /// written by Steam (or equals the backup).
    SteamOverwrote,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DlcPatchStatus {
    /// Backwards-compatible summary fields used by the existing DLC page and
    /// read-only data probe.
    pub supported: bool,
    pub loader_present: bool,
    pub backup_present: bool,
    pub configured: bool,
    pub patched_files: Vec<PathBuf>,
    pub backups: Vec<PathBuf>,
    pub note: String,

    /// Detailed state and the exact primary file selected for apply/restore.
    pub state: DlcPatchState,
    pub app_id: Option<u32>,
    pub primary_api: Option<PathBuf>,
    pub primary_backup: Option<PathBuf>,
    pub can_apply: bool,
    pub can_revert: bool,
    pub version_known: Option<bool>,
    pub matched_version: Option<String>,
    pub matched_build_id: Option<String>,
    pub backup_suspect: bool,
    pub backup_archive: Option<PathBuf>,
}

impl DlcPatchStatus {
    fn empty(note: impl Into<String>) -> Self {
        Self {
            supported: false,
            loader_present: false,
            backup_present: false,
            configured: false,
            patched_files: Vec::new(),
            backups: Vec::new(),
            note: note.into(),
            state: DlcPatchState::Unsupported,
            app_id: None,
            primary_api: None,
            primary_backup: None,
            can_apply: false,
            can_revert: false,
            version_known: None,
            matched_version: None,
            matched_build_id: None,
            backup_suspect: false,
            backup_archive: None,
        }
    }

    pub fn state_label(&self, zh: bool) -> &'static str {
        match self.state {
            DlcPatchState::Unsupported => {
                if zh {
                    "不可用"
                } else {
                    "Unavailable"
                }
            }
            DlcPatchState::NotDetected => {
                if zh {
                    "未检测到 API"
                } else {
                    "Steam API not detected"
                }
            }
            DlcPatchState::Vanilla => {
                if zh {
                    "原始文件"
                } else {
                    "Original files"
                }
            }
            DlcPatchState::UnverifiedVersion => {
                if zh {
                    "原版 · 版本未验证"
                } else {
                    "Original · version unverified"
                }
            }
            DlcPatchState::Patched => {
                if zh {
                    "已应用"
                } else {
                    "Applied"
                }
            }
            DlcPatchState::PatchedOther => {
                if zh {
                    "其他补丁状态"
                } else {
                    "Other patch state"
                }
            }
            DlcPatchState::SteamOverwrote => {
                if zh {
                    "可能已被 Steam 更新覆盖"
                } else {
                    "Possibly overwritten by Steam"
                }
            }
        }
    }
}

#[derive(Clone)]
struct PatchTarget {
    directory: PathBuf,
    file_name: &'static str,
    api: PathBuf,
    is_x64: bool,
}

impl PatchTarget {
    fn backup(&self) -> PathBuf {
        backup_path(&self.api)
    }

    fn loader_name(&self) -> &'static str {
        if self.is_x64 {
            "steam_api64.dll"
        } else {
            "steam_api.dll"
        }
    }

    fn loader(&self) -> AppResult<Vec<u8>> {
        load_asset_bytes(self.loader_name())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct KnownVersion {
    game_id: String,
    version: String,
    build_id: String,
    file_name: String,
    sha256: String,
    size: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KnownRegistry {
    entries: Vec<KnownEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KnownEntry {
    game_id: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    build_id: String,
    file_name: String,
    sha256: String,
    size: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DlcCatalog {
    #[serde(default)]
    sources: Vec<DlcSource>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DlcSource {
    #[serde(default)]
    game_id: String,
    #[serde(default)]
    comment: String,
    #[serde(default)]
    steam_app_id: u32,
    #[serde(default)]
    dlc: Vec<DlcCatalogEntry>,
}

#[derive(Deserialize)]
struct DlcCatalogEntry {
    id: u32,
    #[serde(default)]
    name: String,
}

struct BackupRecord {
    backup: PathBuf,
    prior_backup: Option<Vec<u8>>,
    archive: Option<PathBuf>,
}

struct IniRecord {
    path: PathBuf,
    prior: Option<Vec<u8>>,
}

#[derive(Clone)]
struct RestoreRecord {
    api: PathBuf,
    backup: PathBuf,
    backup_bytes: Vec<u8>,
    current_after: Vec<u8>,
    restore_api: bool,
}

struct RestoreIniRecord {
    path: PathBuf,
    previous: Vec<u8>,
}

fn catalog() -> AppResult<Vec<String>> {
    let text = load_asset_text("dlc-catalog.json")?;
    let catalog: DlcCatalog = serde_json::from_str(&text).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("内置 DLC 清单无法解析: {error}"),
        )
    })?;
    if catalog.sources.is_empty() {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "内置 DLC 清单没有游戏分节",
        ));
    }
    let mut lines = Vec::new();
    let mut seen = HashSet::new();
    for source in catalog.sources {
        if source.game_id.trim().is_empty() {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "DLC 清单条目缺少 gameId",
            ));
        }
        if source.steam_app_id == 0 {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("{}: Steam App ID 必须为正整数", source.game_id),
            ));
        }
        if source.dlc.is_empty() {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("{}: DLC 清单为空", source.game_id),
            ));
        }
        let comment = if source.comment.trim().is_empty() {
            source.game_id.clone()
        } else {
            source.comment.trim().to_string()
        };
        lines.push(format!("; {comment}"));
        for entry in source.dlc {
            if entry.id == 0 || entry.name.trim().is_empty() {
                return Err(AppError::new(
                    ErrorKind::InvalidData,
                    format!("{}: DLC {} 缺少有效 ID 或名称", source.game_id, entry.id),
                ));
            }
            if !seen.insert(entry.id) {
                return Err(AppError::new(
                    ErrorKind::InvalidData,
                    format!("DLC App ID {} 在清单中重复", entry.id),
                ));
            }
            lines.push(format!("{} = {}", entry.id, entry.name.trim()));
        }
    }
    Ok(lines)
}

fn known_versions() -> AppResult<Vec<KnownVersion>> {
    let text = load_asset_text("known-versions.json")?;
    let registry: KnownRegistry = serde_json::from_str(&text).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("内置原版版本登记表无法解析: {error}"),
        )
    })?;
    let mut entries = Vec::with_capacity(registry.entries.len());
    for entry in registry.entries {
        if entry.game_id.trim().is_empty()
            || entry.file_name.trim().is_empty()
            || entry.size == 0
            || entry.sha256.len() != 64
            || !entry.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "内置原版版本登记表包含无效条目",
            ));
        }
        entries.push(KnownVersion {
            game_id: entry.game_id,
            version: entry.version,
            build_id: entry.build_id,
            file_name: entry.file_name,
            sha256: entry.sha256.to_ascii_lowercase(),
            size: entry.size,
        });
    }
    Ok(entries)
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn canonical_game_id(game_id: &str) -> String {
    crate::steam::canonical_game_id(game_id)
}

fn match_known<'a>(
    registry: &'a [KnownVersion],
    game_id: &str,
    file_name: &str,
    bytes: &[u8],
) -> Option<&'a KnownVersion> {
    let digest = sha256_hex(bytes);
    let canonical = canonical_game_id(game_id);
    registry.iter().find(|entry| {
        entry.file_name.eq_ignore_ascii_case(file_name)
            && entry.size == bytes.len()
            && entry.sha256 == digest
            && canonical_game_id(&entry.game_id) == canonical
    })
}

fn is_any_known_original(registry: &[KnownVersion], file_name: &str, bytes: &[u8]) -> bool {
    let digest = sha256_hex(bytes);
    registry.iter().any(|entry| {
        entry.file_name.eq_ignore_ascii_case(file_name)
            && entry.size == bytes.len()
            && entry.sha256 == digest
    })
}

fn candidate_directories(game: &GameInstallation) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut add = |dir: PathBuf| {
        if !dir.as_os_str().is_empty()
            && !dirs.iter().any(|existing: &PathBuf| {
                existing
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&dir.to_string_lossy())
            })
        {
            dirs.push(dir);
        }
    };
    if game.id.eq_ignore_ascii_case("cities_skylines_2") {
        add(game
            .install_root
            .join("Cities2_Data")
            .join("Plugins")
            .join("x86_64"));
    }
    if let Some(parent) = game.exe_path.parent() {
        add(parent.to_path_buf());
    }
    add(game.install_root.clone());
    add(game.install_root.join("binaries"));
    dirs
}

fn resolve_targets(game: &GameInstallation) -> Vec<PatchTarget> {
    for directory in candidate_directories(game) {
        let mut targets = Vec::new();
        for (file_name, is_x64) in [("steam_api64.dll", true), ("steam_api.dll", false)] {
            let api = directory.join(file_name);
            if api.is_file() {
                targets.push(PatchTarget {
                    directory: directory.clone(),
                    file_name,
                    api,
                    is_x64,
                });
            }
        }
        if !targets.is_empty() {
            return targets;
        }
    }
    Vec::new()
}

fn collect_patch_files(root: &Path) -> (Vec<PathBuf>, Vec<PathBuf>, Vec<PathBuf>) {
    let mut api_files = Vec::new();
    let mut backups = Vec::new();
    let mut ini_files = Vec::new();
    collect_patch_files_inner(root, 0, &mut api_files, &mut backups, &mut ini_files);
    api_files.sort();
    backups.sort();
    ini_files.sort();
    (api_files, backups, ini_files)
}

fn collect_patch_files_inner(
    root: &Path,
    depth: usize,
    api_files: &mut Vec<PathBuf>,
    backups: &mut Vec<PathBuf>,
    ini_files: &mut Vec<PathBuf>,
) {
    if depth > MAX_PATCH_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            collect_patch_files_inner(&path, depth + 1, api_files, backups, ini_files);
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name == "steam_api64.dll" || name == "steam_api.dll" {
            api_files.push(path);
        } else if name == "steam_api64_o.dll" || name == "steam_api_o.dll" {
            backups.push(path);
        } else if name == PATCH_INI_NAME {
            ini_files.push(path);
        }
    }
}

fn backup_path(api: &Path) -> PathBuf {
    let stem = api
        .file_stem()
        .and_then(OsStr::to_str)
        .unwrap_or("steam_api64");
    let extension = api.extension().and_then(OsStr::to_str).unwrap_or("dll");
    api.with_file_name(format!("{stem}_o.{extension}"))
}

fn archive_path(api: &Path) -> PathBuf {
    let stem = api
        .file_stem()
        .and_then(OsStr::to_str)
        .unwrap_or("steam_api64");
    let directory = api.parent().unwrap_or_else(|| Path::new("."));
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let base = format!("{stem}_o.bak-{stamp}");
    let mut candidate = directory.join(&base);
    let mut serial = 1u32;
    while candidate.exists() {
        candidate = directory.join(format!("{base}-{serial}"));
        serial += 1;
    }
    candidate
}

fn read_optional(path: &Path) -> AppResult<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(AppError::path(path, error)),
    }
}

fn contains_marker(path: &Path) -> bool {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(_) => return false,
    };
    let text = String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes));
    text.contains(PATCH_INI_MARKER)
}

fn build_ini(template: &str, app_id: u32, dlc_lines: &[String]) -> AppResult<String> {
    let normalized = template.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut output = String::with_capacity(template.len() + dlc_lines.len() * 32);
    output.push_str(PATCH_INI_MARKER);
    output.push_str("\r\n");
    let mut section = String::new();
    let mut app_replaced = false;
    let mut dlc_written = false;
    let mut index = 0usize;
    while index < lines.len() {
        let current = lines[index];
        if !app_replaced && section.eq_ignore_ascii_case("steam") && is_appid_line(current) {
            output.push_str("appid = ");
            output.push_str(&app_id.to_string());
            output.push_str("\r\n");
            app_replaced = true;
            index += 1;
            continue;
        }
        output.push_str(current);
        output.push_str("\r\n");
        if let Some(name) = section_name(current) {
            section = name.to_string();
            if !dlc_written && section.eq_ignore_ascii_case("dlc") {
                for line in dlc_lines {
                    output.push_str(line);
                    output.push_str("\r\n");
                }
                dlc_written = true;
                index += 1;
                while index < lines.len() && section_name(lines[index]).is_none() {
                    index += 1;
                }
                continue;
            }
        }
        index += 1;
    }
    if !app_replaced {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "cream_api.ini 模板里没有 appid 行",
        ));
    }
    if !dlc_written {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "cream_api.ini 模板里没有 [dlc] 段",
        ));
    }
    Ok(output)
}

fn section_name(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('[') && trimmed.ends_with(']') {
        Some(trimmed[1..trimmed.len() - 1].trim())
    } else {
        None
    }
}

fn is_appid_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with('#') {
        return false;
    }
    let Some(equals) = trimmed.find('=') else {
        return false;
    };
    equals > 0 && trimmed[..equals].trim().eq_ignore_ascii_case("appid")
}

fn is_game_running(game: &GameInstallation) -> bool {
    !game.exe_path.as_os_str().is_empty()
        && crate::diagnostics::runtime::find_process_by_executable(&game.exe_path).is_some()
}

fn inspect_with(
    game: &GameInstallation,
    is_running: &dyn Fn(&GameInstallation) -> bool,
) -> DlcPatchStatus {
    let app_id = crate::steam::app_id_for_game(game);
    if !patch_assets_available() {
        let mut status = DlcPatchStatus::empty(format!(
            "DLC patch assets are not installed; set {PATCH_ASSETS_ENV} or place them under the data root."
        ));
        status.state = DlcPatchState::Unsupported;
        return status;
    }
    let targets = resolve_targets(game);
    let (files, all_backups, ini_files) = collect_patch_files(&game.install_root);
    let any_loader_present = files.iter().any(|api| {
        let Some(backup) = read_optional(&backup_path(api)).ok().flatten() else {
            return false;
        };
        let Some(current) = read_optional(api).ok().flatten() else {
            return false;
        };
        current != backup
    });
    let configured = ini_files.iter().any(|path| contains_marker(path));
    let loader_present = any_loader_present || configured;
    let backup_present = !all_backups.is_empty();

    if targets.is_empty() {
        let mut status = DlcPatchStatus::empty("未找到 steam_api64.dll / steam_api.dll。");
        status.backup_present = backup_present;
        status.backups = all_backups;
        status.state = DlcPatchState::NotDetected;
        return status;
    }
    if app_id.is_none() {
        let mut status = DlcPatchStatus::empty("缺少 Steam App ID，无法安全生成补丁配置。");
        status.loader_present = loader_present;
        status.backup_present = backup_present;
        status.configured = configured;
        status.backups = all_backups;
        status.patched_files = files
            .into_iter()
            .chain(ini_files.into_iter().filter(|path| contains_marker(path)))
            .collect();
        return status;
    }

    let registry = match known_versions() {
        Ok(registry) => registry,
        Err(error) => {
            let mut status = DlcPatchStatus::empty(error.message);
            status.backup_present = backup_present;
            status.backups = all_backups;
            status.state = DlcPatchState::NotDetected;
            return status;
        }
    };
    let primary = &targets[0];
    let current = match fs::read(&primary.api) {
        Ok(bytes) => bytes,
        Err(error) => {
            let mut status = DlcPatchStatus::empty(format!("读取 Steam API 失败: {error}"));
            status.app_id = app_id;
            status.primary_api = Some(primary.api.clone());
            status.backup_present = backup_present;
            status.backups = all_backups;
            status.state = DlcPatchState::NotDetected;
            return status;
        }
    };
    let backup = read_optional(&primary.backup()).unwrap_or(None);
    let is_loader = primary
        .loader()
        .map(|loader| current == loader)
        .unwrap_or(false);
    let is_backup = backup.as_deref() == Some(current.as_slice());
    let primary_ini = primary.directory.join(PATCH_INI_NAME);
    let ini_marked = contains_marker(&primary_ini);
    let original = if is_loader {
        backup.as_deref()
    } else {
        Some(current.as_slice())
    };
    let known =
        original.and_then(|bytes| match_known(&registry, &game.id, primary.file_name, bytes));
    let (state, can_apply, can_revert) = if is_loader {
        if backup.is_some() && ini_marked {
            (DlcPatchState::Patched, true, true)
        } else {
            (DlcPatchState::PatchedOther, false, backup.is_some())
        }
    } else if let Some(backup_bytes) = backup.as_deref() {
        let updated_original = is_backup
            || known.is_some()
            || (backup_bytes.len() == current.len()
                && is_any_known_original(&registry, primary.file_name, &current));
        if updated_original {
            // A new official DLL is currently in place. Applying again keeps
            // the newer original as the backup and archives the stale one.
            (DlcPatchState::SteamOverwrote, true, true)
        } else {
            (DlcPatchState::PatchedOther, false, false)
        }
    } else if known.is_some() {
        (DlcPatchState::Vanilla, true, false)
    } else {
        (DlcPatchState::UnverifiedVersion, true, false)
    };
    let mut patched_files = Vec::new();
    if loader_present || configured {
        for api in &files {
            let is_our_loader = targets
                .iter()
                .find(|target| target.api == *api)
                .and_then(|target| target.loader().ok())
                .is_some_and(|loader| fs::read(api).is_ok_and(|bytes| bytes == loader));
            if is_our_loader {
                patched_files.push(api.clone());
            }
        }
        for ini in &ini_files {
            if contains_marker(ini) {
                patched_files.push(ini.clone());
            }
        }
    }
    patched_files.sort();
    patched_files.dedup();

    let mut status = DlcPatchStatus {
        supported: true,
        loader_present,
        backup_present,
        configured,
        patched_files,
        backups: all_backups,
        note: String::new(),
        state,
        app_id,
        primary_api: Some(primary.api.clone()),
        primary_backup: backup.as_ref().map(|_| primary.backup()),
        can_apply: can_apply && !is_running(game),
        can_revert: can_revert && !is_running(game),
        version_known: known.map(|_| true).or_else(|| original.map(|_| false)),
        matched_version: known.map(|entry| entry.version.clone()),
        matched_build_id: known.map(|entry| entry.build_id.clone()),
        backup_suspect: backup
            .as_deref()
            .is_some_and(|bytes| !is_any_known_original(&registry, primary.file_name, bytes)),
        backup_archive: None,
    };
    status.note = match state {
        DlcPatchState::Vanilla => "已检查本地 API 文件；当前为已识别的 Steam 原版。".to_string(),
        DlcPatchState::UnverifiedVersion => {
            "当前 Steam API 不在已知原版登记表中；应用前需要再次确认。".to_string()
        }
        DlcPatchState::Patched => "已检测到由 PdxNext 应用的本地授权补丁。".to_string(),
        DlcPatchState::PatchedOther => {
            "检测到其他工具的补丁、缺少备份或配置标记；不会自动覆盖。".to_string()
        }
        DlcPatchState::SteamOverwrote => {
            "Steam 可能已更新 API 文件；备份仍保留，可重新应用并保留新版原版。".to_string()
        }
        _ => status.note,
    };
    status
}

/// Read-only inspection of local patch files, backups and ownership markers.
pub fn patch_status(game: &GameInstallation) -> DlcPatchStatus {
    inspect_with(game, &is_game_running)
}

fn apply_with(
    game: &GameInstallation,
    allow_unverified: bool,
    is_running: &dyn Fn(&GameInstallation) -> bool,
) -> AppResult<DlcPatchStatus> {
    let before = inspect_with(game, is_running);
    if !before.supported {
        return Err(AppError::unsupported(before.note));
    }
    if is_running(game) {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "游戏正在运行，请先关闭游戏再应用补丁。",
        ));
    }
    if before.state == DlcPatchState::UnverifiedVersion && !allow_unverified {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "当前 Steam API 版本未验证；请确认后再应用。",
        ));
    }
    if !before.can_apply {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "当前补丁状态不是可安全应用的状态；请先处理已有补丁或备份。",
        ));
    }
    let app_id = before
        .app_id
        .ok_or_else(|| AppError::unsupported("缺少 Steam App ID"))?;
    let dlc_lines = catalog()?;
    let ini_template = load_asset_text("cream_api.ini")?;
    let ini_text = build_ini(&ini_template, app_id, &dlc_lines)?;
    let targets = resolve_targets(game);
    if targets.is_empty() {
        return Err(AppError::new(ErrorKind::NotFound, "未找到 Steam API 文件"));
    }
    let registry = known_versions()?;
    let mut directories = targets
        .iter()
        .map(|target| target.directory.clone())
        .collect::<Vec<_>>();
    directories.sort();
    directories.dedup();
    for directory in &directories {
        let path = directory.join(PATCH_INI_NAME);
        if let Some(existing) = read_optional(&path)? {
            if !String::from_utf8_lossy(&existing).contains(PATCH_INI_MARKER) {
                return Err(AppError::new(
                    ErrorKind::Conflict,
                    format!(
                        "{} 已存在且不是 PdxNext 生成的配置；为避免覆盖用户文件，已停止应用。",
                        path.display()
                    ),
                ));
            }
        }
    }

    let mut ini_records: Vec<IniRecord> = Vec::new();
    let mut backup_records: Vec<BackupRecord> = Vec::new();
    let mut applied = Vec::new();
    let result = (|| -> AppResult<()> {
        for target in &targets {
            let current =
                fs::read(&target.api).map_err(|error| AppError::path(&target.api, error))?;
            let loader = target.loader()?;
            if current != loader {
                let backup = target.backup();
                let existing = read_optional(&backup)?;
                let mut archive = None;
                if let Some(existing_bytes) = existing.as_deref() {
                    if existing_bytes != current.as_slice() {
                        let archive_path = archive_path(&target.api);
                        if is_any_known_original(&registry, target.file_name, &current) {
                            // The current file is a newer recognized official
                            // DLL. Preserve the old backup and make the newer
                            // official file the restore target.
                            atomic_write(&archive_path, existing_bytes, None, false)?;
                            atomic_write(
                                &backup,
                                &current,
                                Some(&revision_of_bytes(Some(existing_bytes))),
                                false,
                            )?;
                        } else {
                            // Keep the existing backup untouched; archive the
                            // file we are about to replace so a failed restore
                            // still has both versions available.
                            atomic_write(&archive_path, &current, None, false)?;
                        }
                        archive = Some(archive_path);
                    }
                } else {
                    atomic_write(&backup, &current, Some("missing"), false)?;
                }
                backup_records.push(BackupRecord {
                    backup: backup.clone(),
                    prior_backup: existing,
                    archive,
                });
            }
            atomic_write(
                &target.api,
                &loader,
                Some(&revision_of_bytes(Some(&current))),
                false,
            )?;
            applied.push((target.api.clone(), current));
        }
        for directory in &directories {
            let path = directory.join(PATCH_INI_NAME);
            let prior = read_optional(&path)?;
            atomic_write(
                &path,
                ini_text.as_bytes(),
                Some(&revision_of_bytes(prior.as_deref())),
                false,
            )?;
            ini_records.push(IniRecord { path, prior });
        }
        Ok(())
    })();

    if let Err(error) = result {
        for record in applied.iter().rev() {
            let _ = atomic_write(
                &record.0,
                &record.1,
                Some(&revision_of_bytes(fs::read(&record.0).ok().as_deref())),
                false,
            );
        }
        for record in ini_records.iter().rev() {
            match &record.prior {
                Some(prior) => {
                    let _ = atomic_write(
                        &record.path,
                        prior,
                        Some(&revision_of_bytes(fs::read(&record.path).ok().as_deref())),
                        false,
                    );
                }
                None => {
                    let _ = fs::remove_file(&record.path);
                }
            }
        }
        for record in backup_records.iter().rev() {
            if let Some(prior) = &record.prior_backup {
                let _ = atomic_write(&record.backup, prior, None, false);
            } else {
                let _ = fs::remove_file(&record.backup);
            }
            if let Some(archive) = &record.archive {
                let _ = fs::remove_file(archive);
            }
        }
        return Err(error);
    }

    let mut after = inspect_with(game, is_running);
    after.backup_suspect = before.backup_suspect;
    after.backup_archive = backup_records
        .iter()
        .find_map(|record| record.archive.clone());
    Ok(after)
}

/// Apply the local authorization layer. Unknown original DLL versions are
/// rejected here; the UI asks for confirmation and calls
/// [`apply_patch_confirmed`] explicitly.
pub fn apply_patch(game: &GameInstallation) -> AppResult<DlcPatchStatus> {
    apply_with(game, false, &is_game_running)
}

/// Apply after the user explicitly accepted the unverified-version warning.
pub fn apply_patch_confirmed(game: &GameInstallation) -> AppResult<DlcPatchStatus> {
    apply_with(game, true, &is_game_running)
}

fn restore_with(
    game: &GameInstallation,
    is_running: &dyn Fn(&GameInstallation) -> bool,
) -> AppResult<DlcPatchStatus> {
    let before = inspect_with(game, is_running);
    if !before.supported {
        return Err(AppError::unsupported(before.note));
    }
    if is_running(game) {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "游戏正在运行，请先关闭游戏再恢复补丁。",
        ));
    }
    let targets = resolve_targets(game);
    let mut directories = targets
        .iter()
        .map(|target| target.directory.clone())
        .collect::<Vec<_>>();
    directories.sort();
    directories.dedup();
    let mut records: Vec<RestoreRecord> = Vec::new();
    for target in &targets {
        let backup = target.backup();
        let Some(backup_bytes) = read_optional(&backup)? else {
            continue;
        };
        let current = fs::read(&target.api).map_err(|error| AppError::path(&target.api, error))?;
        let is_our_loader = target
            .loader()
            .map(|loader| current == loader)
            .unwrap_or(false);
        if is_our_loader {
            if current == backup_bytes
                || is_any_known_original(&known_versions()?, target.file_name, &current)
            {
                // Current is already an official original (possibly a newer
                // one installed by Steam). Remove only the stale backup.
                records.push(RestoreRecord {
                    api: target.api.clone(),
                    backup: backup.clone(),
                    backup_bytes,
                    current_after: current,
                    restore_api: false,
                });
                continue;
            }
            return Err(AppError::new(
                ErrorKind::Conflict,
                format!(
                    "{} 当前不是 PdxNext 的 loader，也不等于备份；已停止恢复并保留备份。",
                    target.api.display()
                ),
            ));
        }
        records.push(RestoreRecord {
            api: target.api.clone(),
            backup: backup.clone(),
            backup_bytes,
            current_after: current,
            restore_api: true,
        });
    }
    if records.is_empty() {
        return Err(AppError::new(ErrorKind::NotFound, "没有可恢复的补丁备份"));
    }
    let mut ini_records: Vec<RestoreIniRecord> = Vec::new();
    let mut restored: Vec<RestoreRecord> = Vec::new();
    let result = (|| -> AppResult<()> {
        for record in &records {
            if !record.restore_api {
                continue;
            }
            atomic_write(
                &record.api,
                &record.backup_bytes,
                Some(&revision_of_bytes(Some(&record.current_after))),
                false,
            )?;
            restored.push(record.clone());
        }
        for directory in &directories {
            let path = directory.join(PATCH_INI_NAME);
            if let Some(bytes) = read_optional(&path)? {
                if String::from_utf8_lossy(&bytes).contains(PATCH_INI_MARKER) {
                    ini_records.push(RestoreIniRecord {
                        path: path.clone(),
                        previous: bytes,
                    });
                    fs::remove_file(&path).map_err(|error| AppError::path(&path, error))?;
                }
            }
        }
        for record in &records {
            if record.backup.exists() {
                fs::remove_file(&record.backup)
                    .map_err(|error| AppError::path(&record.backup, error))?;
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        for record in restored.iter().rev() {
            let _ = atomic_write(
                &record.api,
                &record.current_after,
                Some(&revision_of_bytes(fs::read(&record.api).ok().as_deref())),
                false,
            );
        }
        for record in ini_records.iter().rev() {
            let _ = atomic_write(&record.path, &record.previous, None, false);
        }
        for record in &records {
            if !record.backup.exists() {
                let _ = fs::write(&record.backup, &record.backup_bytes);
            }
        }
        return Err(error);
    }
    Ok(inspect_with(game, is_running))
}

/// Restore the original DLL and remove only PdxNext-generated ini files.
pub fn restore_patch(game: &GameInstallation) -> AppResult<DlcPatchStatus> {
    restore_with(game, &is_game_running)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::{Capabilities, SupportLevel};

    fn game(install: &Path, app_id: Option<u32>) -> GameInstallation {
        GameInstallation {
            id: "victoria3".to_string(),
            raw_game_id: "victoria3".to_string(),
            display_name: "Victoria 3".to_string(),
            version: "1.0".to_string(),
            raw_version: "1.0".to_string(),
            install_root: install.to_path_buf(),
            launcher_settings_path: install.join("launcher-settings.json"),
            user_data_dir: install.join("user"),
            exe_path: install.join("binaries").join("victoria3.exe"),
            exe_args: Vec::new(),
            format_version: "content_load_v1_1".to_string(),
            support: SupportLevel::Full,
            capabilities: Capabilities::for_game("victoria3", SupportLevel::Full),
            app_id,
            theme_file: None,
            dlc_path: install.join("game").join("dlc"),
            mod_path: install.join("mod"),
            discovery_source: "test".to_string(),
            missing: false,
        }
    }

    fn temp_root(name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pdxnext-patch-{name}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn catalog_and_template_produce_an_ini_for_the_selected_app() {
        let Some(_dir) = patch_assets_dir() else {
            eprintln!("skip: DLC patch assets are not installed");
            return;
        };
        let lines = catalog().expect("local catalog");
        assert!(lines.len() > 400);
        let template = load_asset_text("cream_api.ini").expect("local template");
        let ini = build_ini(&template, 529340, &lines).expect("ini");
        assert!(ini.starts_with("; PdxNext\r\n"));
        assert!(ini.contains("appid = 529340"));
        assert!(ini.contains("4314660 = Victoria 3: State and Revolution - Immersion Pack"));
        assert!(!ini.contains("appid = 529340\n"));
    }

    #[test]
    fn unverified_original_needs_explicit_confirmation_and_apply_restores_bytes() {
        if patch_assets_dir().is_none() {
            eprintln!("skip: DLC patch assets are not installed");
            return;
        }
        let root = temp_root("apply");
        let binaries = root.join("binaries");
        fs::create_dir_all(&binaries).unwrap();
        let api = binaries.join("steam_api64.dll");
        let original = b"test-original-steam-api";
        fs::write(&api, original).unwrap();
        let game = game(&root, Some(529340));
        let status = patch_status(&game);
        assert_eq!(status.state, DlcPatchState::UnverifiedVersion);
        assert!(status.supported);
        assert!(!contains_marker(&binaries.join(PATCH_INI_NAME)));
        assert_eq!(apply_patch(&game).unwrap_err().kind, ErrorKind::Conflict);
        assert_eq!(fs::read(&api).unwrap(), original);

        let applied = apply_patch_confirmed(&game).expect("apply confirmed");
        assert_eq!(applied.state, DlcPatchState::Patched);
        assert!(applied.loader_present);
        assert!(applied.backup_present);
        assert!(applied.configured);
        let expected_len = {
            let target = PatchTarget {
                directory: binaries.clone(),
                file_name: "steam_api64.dll",
                api: api.clone(),
                is_x64: true,
            };
            target.loader().expect("local loader asset").len()
        };
        assert_eq!(fs::read(&api).unwrap().len(), expected_len);
        assert_eq!(
            fs::read(binaries.join("steam_api64_o.dll")).unwrap(),
            original
        );
        assert!(fs::read_to_string(binaries.join(PATCH_INI_NAME))
            .unwrap()
            .contains("appid = 529340"));

        let restored = restore_patch(&game).expect("restore");
        assert_eq!(restored.state, DlcPatchState::UnverifiedVersion);
        assert_eq!(fs::read(&api).unwrap(), original);
        assert!(!binaries.join("steam_api64_o.dll").exists());
        assert!(!binaries.join(PATCH_INI_NAME).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unknown_third_party_files_are_not_overwritten() {
        if patch_assets_dir().is_none() {
            eprintln!("skip: DLC patch assets are not installed");
            return;
        }
        let root = temp_root("third-party");
        let binaries = root.join("binaries");
        fs::create_dir_all(&binaries).unwrap();
        let api = binaries.join("steam_api64.dll");
        let backup = binaries.join("steam_api64_o.dll");
        let ini = binaries.join(PATCH_INI_NAME);
        fs::write(&api, b"other-loader").unwrap();
        fs::write(&backup, b"some-old-backup").unwrap();
        fs::write(&ini, b"; user config\n[steam]\nappid = 1\n").unwrap();
        let game = game(&root, Some(529340));
        let status = patch_status(&game);
        assert_eq!(status.state, DlcPatchState::PatchedOther);
        assert!(!status.can_apply);
        assert_eq!(
            apply_patch_confirmed(&game).unwrap_err().kind,
            ErrorKind::Conflict
        );
        assert_eq!(fs::read(&api).unwrap(), b"other-loader");
        assert_eq!(
            fs::read(&ini).unwrap(),
            b"; user config\n[steam]\nappid = 1\n"
        );
        let _ = fs::remove_dir_all(root);
    }

    /// Real-size DLL check against an explicitly supplied game directory.
    /// The source installation is only read; every write lands in a temp copy.
    #[test]
    #[ignore = "reads a real game install only when PDXNEXT_PATCH_REAL_GAME is set"]
    fn real_game_dll_round_trips_in_an_isolated_copy() {
        let Some(source) = std::env::var_os("PDXNEXT_PATCH_REAL_GAME").map(PathBuf::from) else {
            return;
        };
        if patch_assets_dir().is_none() {
            return;
        }
        let source_api = source.join("steam_api64.dll");
        let original = fs::read(&source_api).expect("read real Steam API");
        assert!(original.len() > 200_000, "expected a real Steam API DLL");
        assert!(
            !source.join("steam_api64_o.dll").exists(),
            "use a clean original installation for this smoke"
        );
        let root = temp_root("real-copy");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("steam_api64.dll"), &original).unwrap();
        let mut game = game(&root, Some(394_360));
        game.id = "hoi4".to_string();
        game.exe_path = root.join("hoi4.exe");

        let before = patch_status(&game);
        assert_eq!(
            before.state,
            if before.version_known == Some(true) {
                DlcPatchState::Vanilla
            } else {
                DlcPatchState::UnverifiedVersion
            }
        );
        let applied = apply_patch_confirmed(&game).expect("apply real DLL in temp copy");
        assert_eq!(applied.state, DlcPatchState::Patched);
        assert_eq!(fs::read(root.join("steam_api64_o.dll")).unwrap(), original);
        let expected_len = {
            let target = PatchTarget {
                directory: root.clone(),
                file_name: "steam_api64.dll",
                api: root.join("steam_api64.dll"),
                is_x64: true,
            };
            target.loader().expect("local loader asset").len()
        };
        assert_eq!(fs::read(root.join("steam_api64.dll")).unwrap().len(), expected_len);
        assert!(fs::read_to_string(root.join(PATCH_INI_NAME))
            .unwrap()
            .contains("appid = 394360"));
        let restored = restore_patch(&game).expect("restore real DLL in temp copy");
        assert_eq!(restored.state, before.state);
        assert_eq!(fs::read(root.join("steam_api64.dll")).unwrap(), original);
        assert!(!root.join("steam_api64_o.dll").exists());
        assert!(!root.join(PATCH_INI_NAME).exists());
        assert_eq!(fs::read(&source_api).unwrap(), original);
        let _ = fs::remove_dir_all(root);
    }
}
