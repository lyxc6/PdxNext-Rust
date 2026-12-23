//! Paradox load-file read/write and validation.
//!
//! Supports formatVersion 0 (`dlc_load.json`), 1 (`content_load.json`),
//! 1.1 (`content_load.json` with dir/archive grouping), and the dedicated
//! game-owned files for EU5 (`playsets.json`) and CS2 (`playset_config.json`).

use super::fs_util::{atomic_write, file_revision as fs_revision, norm_key, read_bytes_optional};
use super::GameInstallation;
use crate::contracts::{AppError, AppResult, ErrorKind, LoadFilePreview, ModEntry, PlaySet};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoadFileKind {
    DlcLoadV0,
    ContentLoadV1,
    ContentLoadV1_1,
    PlaysetsJsonV1,
    PlaysetConfigV1,
}

impl LoadFileKind {
    pub fn format_label(self) -> &'static str {
        match self {
            Self::DlcLoadV0 => "dlc_load_v0",
            Self::ContentLoadV1 => "content_load_v1",
            Self::ContentLoadV1_1 => "content_load_v1_1",
            Self::PlaysetsJsonV1 => "playsets_json_v1",
            Self::PlaysetConfigV1 => "playset_config_v1",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LoadFileContent {
    pub path: PathBuf,
    pub kind: LoadFileKind,
    pub exists: bool,
    pub enabled_mods: Vec<String>,
    pub disabled_dlcs: Vec<String>,
    pub enabled_ugc: Vec<String>,
    pub raw: Value,
    pub content: String,
    pub revision: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LoadFileWriteReport {
    pub preview: LoadFilePreview,
    pub warnings: Vec<String>,
    pub skipped_mods: Vec<String>,
}

pub fn parse_format_version(game: &GameInstallation) -> f64 {
    game.format_version.trim().parse::<f64>().unwrap_or(0.0)
}

pub fn format_for_game(game: &GameInstallation) -> LoadFileKind {
    if game.id.eq_ignore_ascii_case("cities_skylines_2") {
        return LoadFileKind::PlaysetConfigV1;
    }
    if game.id.eq_ignore_ascii_case("eu5") || game.format_version.trim() == "2" {
        return LoadFileKind::PlaysetsJsonV1;
    }
    let version = parse_format_version(game);
    if version >= 1.05 {
        LoadFileKind::ContentLoadV1_1
    } else if version >= 0.5 {
        LoadFileKind::ContentLoadV1
    } else {
        LoadFileKind::DlcLoadV0
    }
}

pub fn load_file_path(game: &GameInstallation) -> PathBuf {
    match format_for_game(game) {
        LoadFileKind::DlcLoadV0 => game.user_data_dir.join("dlc_load.json"),
        LoadFileKind::ContentLoadV1 | LoadFileKind::ContentLoadV1_1 => {
            game.user_data_dir.join("content_load.json")
        }
        LoadFileKind::PlaysetsJsonV1 => game.user_data_dir.join("playsets.json"),
        LoadFileKind::PlaysetConfigV1 => {
            if game.mod_path.as_os_str().is_empty() {
                game.user_data_dir
                    .join(".cache")
                    .join("Mods")
                    .join("playset_config.json")
            } else {
                game.mod_path.join("playset_config.json")
            }
        }
    }
}

pub fn file_revision(path: &Path) -> AppResult<String> {
    fs_revision(path)
}

fn kind_from_path(path: &Path) -> LoadFileKind {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name == "dlc_load.json" {
        LoadFileKind::DlcLoadV0
    } else if name == "playset_config.json" {
        LoadFileKind::PlaysetConfigV1
    } else if name == "playsets.json" {
        LoadFileKind::PlaysetsJsonV1
    } else {
        LoadFileKind::ContentLoadV1_1
    }
}

fn invalid(path: &Path, message: impl Into<String>) -> AppError {
    AppError::new(
        ErrorKind::InvalidData,
        format!("{}: {}", path.display(), message.into()),
    )
}

fn required_string_array(
    object: &Map<String, Value>,
    key: &str,
    path: &Path,
) -> AppResult<Vec<String>> {
    let Some(value) = object.get(key) else {
        return Ok(Vec::new());
    };
    let Some(array) = value.as_array() else {
        return Err(invalid(path, format!("{key} 必须是数组")));
    };
    let mut result = Vec::with_capacity(array.len());
    for item in array {
        let Some(text) = item.as_str() else {
            return Err(invalid(path, format!("{key} 只能包含字符串")));
        };
        result.push(text.to_string());
    }
    Ok(result)
}

fn object_path_array(
    object: &Map<String, Value>,
    key: &str,
    field: &str,
    path: &Path,
) -> AppResult<Vec<String>> {
    let Some(value) = object.get(key) else {
        return Ok(Vec::new());
    };
    let Some(array) = value.as_array() else {
        return Err(invalid(path, format!("{key} 必须是数组")));
    };
    let mut result = Vec::with_capacity(array.len());
    for item in array {
        let Some(entry) = item.as_object() else {
            return Err(invalid(path, format!("{key} 的元素必须是对象")));
        };
        let Some(text) = entry.get(field).and_then(Value::as_str) else {
            return Err(invalid(path, format!("{key} 的元素缺少字符串字段 {field}")));
        };
        if !text.is_empty() {
            result.push(text.to_string());
        }
    }
    Ok(result)
}

fn parse_document(
    path: &Path,
    bytes: Option<&[u8]>,
    kind: LoadFileKind,
) -> AppResult<LoadFileContent> {
    let Some(bytes) = bytes else {
        return Ok(LoadFileContent {
            path: path.to_path_buf(),
            kind,
            exists: false,
            enabled_mods: Vec::new(),
            disabled_dlcs: Vec::new(),
            enabled_ugc: Vec::new(),
            raw: Value::Object(Map::new()),
            content: String::new(),
            revision: None,
        });
    };
    let without_bom = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let content = String::from_utf8(without_bom.to_vec())
        .map_err(|error| invalid(path, format!("不是有效 UTF-8: {error}")))?;
    if content.trim().is_empty() {
        return Ok(LoadFileContent {
            path: path.to_path_buf(),
            kind,
            exists: true,
            enabled_mods: Vec::new(),
            disabled_dlcs: Vec::new(),
            enabled_ugc: Vec::new(),
            raw: Value::Object(Map::new()),
            content,
            revision: Some(super::fs_util::revision_of_bytes(Some(bytes))),
        });
    }
    let raw: Value = serde_json::from_str(&content)
        .map_err(|error| invalid(path, format!("JSON 解析失败: {error}")))?;
    let object = raw
        .as_object()
        .ok_or_else(|| invalid(path, "顶层必须是 JSON 对象"))?;
    let (enabled_mods, disabled_dlcs, enabled_ugc) = match kind {
        LoadFileKind::DlcLoadV0 => (
            required_string_array(object, "enabled_mods", path)?,
            required_string_array(object, "disabled_dlcs", path)?,
            Vec::new(),
        ),
        LoadFileKind::ContentLoadV1 | LoadFileKind::ContentLoadV1_1 => (
            object_path_array(object, "enabledMods", "path", path)?,
            object_path_array(object, "disabledDLC", "paradoxAppId", path)?,
            object_path_array(object, "enabledUGC", "path", path)?,
        ),
        LoadFileKind::PlaysetsJsonV1 | LoadFileKind::PlaysetConfigV1 => {
            // Game-owned files keep their full structure in `raw`/`content`.
            (Vec::new(), Vec::new(), Vec::new())
        }
    };
    Ok(LoadFileContent {
        path: path.to_path_buf(),
        kind,
        exists: true,
        enabled_mods,
        disabled_dlcs,
        enabled_ugc,
        raw,
        content,
        revision: Some(super::fs_util::revision_of_bytes(Some(bytes))),
    })
}

pub fn read_load_file(path: &Path) -> AppResult<LoadFileContent> {
    let kind = kind_from_path(path);
    let (bytes, _) = read_bytes_optional(path)?;
    parse_document(path, bytes.as_deref(), kind)
}

pub fn load_file_preview(game: &GameInstallation) -> AppResult<LoadFilePreview> {
    let path = load_file_path(game);
    let kind = format_for_game(game);
    let document = parse_document(&path, read_bytes_optional(&path)?.0.as_deref(), kind)?;
    Ok(preview_from_document(&document))
}

pub fn read_file_preview(path: &Path) -> AppResult<LoadFilePreview> {
    let document = read_load_file(path)?;
    Ok(preview_from_document(&document))
}

/// Read the state file a game actually consumes. Cities: Skylines 1 uses the
/// native CGSF plugin flags, not `content_load.json` or `dlc_load.json`.
pub fn state_path_for(game: &GameInstallation) -> PathBuf {
    if crate::mods::cities1::is_cities1(game) {
        crate::mods::cities1::state_path(game)
    } else {
        load_file_path(game)
    }
}

pub fn state_preview(game: &GameInstallation) -> AppResult<Option<LoadFilePreview>> {
    if crate::mods::cities1::is_cities1(game) {
        return crate::mods::cities1::read_state_preview(game).map(Some);
    }
    if !game.capabilities.playsets {
        return Ok(None);
    }
    load_file_preview(game).map(Some)
}

pub fn validate_load_file(path: &Path) -> AppResult<LoadFilePreview> {
    read_file_preview(path)
}

fn preview_from_document(document: &LoadFileContent) -> LoadFilePreview {
    LoadFilePreview {
        path: document.path.clone(),
        format: document.kind.format_label().to_string(),
        content: document.content.clone(),
        revision: document.revision.clone(),
    }
}

/// Whether the file currently on disk leaves the active playset unreadable
/// (missing or invalid). A safe activation can recreate such a file, while
/// a healthy file must never be silently replaced.
pub fn needs_safe_recovery(path: &Path) -> AppResult<bool> {
    match read_load_file(path) {
        Ok(document) => Ok(!document.exists),
        Err(_) => Ok(true),
    }
}

pub fn read_disabled_dlcs(game: &GameInstallation) -> AppResult<Vec<String>> {
    let path = load_file_path(game);
    match format_for_game(game) {
        LoadFileKind::DlcLoadV0 | LoadFileKind::ContentLoadV1 | LoadFileKind::ContentLoadV1_1 => {
            Ok(read_load_file(&path)?.disabled_dlcs)
        }
        LoadFileKind::PlaysetsJsonV1 | LoadFileKind::PlaysetConfigV1 => {
            let document = read_load_file(&path)?;
            let mut ids = Vec::new();
            if let Some(playsets) = document.raw.get("playsets").and_then(Value::as_array) {
                for playset in playsets {
                    let active = playset
                        .get("isActive")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                        || playset
                            .get("id")
                            .and_then(Value::as_str)
                            .map(|id| {
                                document
                                    .raw
                                    .get("activePlaysetId")
                                    .and_then(Value::as_str)
                                    .map(|active_id| active_id.eq_ignore_ascii_case(id))
                                    .unwrap_or(false)
                            })
                            .unwrap_or(false);
                    if !active {
                        continue;
                    }
                    if let Some(dlcs) = playset
                        .get("DLC")
                        .or_else(|| playset.get("dlcs"))
                        .and_then(Value::as_array)
                    {
                        for dlc in dlcs {
                            let id = dlc
                                .get("paradoxAppId")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let enabled = dlc
                                .get("isEnabled")
                                .and_then(Value::as_bool)
                                .unwrap_or(true);
                            if !enabled && !id.is_empty() {
                                ids.push(id.to_string());
                            }
                        }
                    }
                }
            }
            Ok(ids)
        }
    }
}

fn ensure_object<'a>(raw: &'a mut Value, path: &Path) -> AppResult<&'a mut Map<String, Value>> {
    if !raw.is_object() {
        *raw = Value::Object(Map::new());
    }
    raw.as_object_mut()
        .ok_or_else(|| invalid(path, "顶层必须是 JSON 对象"))
}

/// Update or insert a key while keeping the existing key position when present.
fn set_known_key(object: &mut Map<String, Value>, key: &str, value: Value) {
    if let Some(existing) = object.get_mut(key) {
        *existing = value;
    } else {
        object.insert(key.to_string(), value);
    }
}

fn write_value(
    path: &Path,
    raw: &Value,
    existing_revision: Option<&str>,
    kind: LoadFileKind,
) -> AppResult<LoadFilePreview> {
    let bytes = serde_json::to_vec(raw)
        .map_err(|error| AppError::io(format!("序列化 {}", path.display()), error))?;
    let revision = atomic_write(path, &bytes, existing_revision, true)?;
    let content = String::from_utf8(bytes)
        .map_err(|error| AppError::new(ErrorKind::InvalidData, error.to_string()))?;
    Ok(LoadFilePreview {
        path: path.to_path_buf(),
        format: kind.format_label().to_string(),
        content,
        revision: Some(revision),
    })
}

fn registry_id_for(entry: &ModEntry) -> Option<&str> {
    if entry.unregistered {
        return None;
    }
    let id = entry.id.trim();
    if id.len() > 4
        && id.to_ascii_lowercase().starts_with("mod/")
        && id.to_ascii_lowercase().ends_with(".mod")
    {
        Some(id)
    } else {
        None
    }
}

fn non_ascii_warning(game: &GameInstallation, entry: &ModEntry, path: &Path) -> Option<String> {
    if !game.id.eq_ignore_ascii_case("victoria3") {
        return None;
    }
    let text = path.to_string_lossy();
    if super::fs_util::contains_non_ascii(&text) {
        Some(format!(
            "{} 路径包含非 ASCII 字符，Victoria 3 会忽略该 mod",
            entry.name
        ))
    } else {
        None
    }
}

/// Build and write the game load file for `playset`.
pub fn apply_playset(
    game: &GameInstallation,
    playset: &PlaySet,
    mods: &[ModEntry],
) -> AppResult<LoadFilePreview> {
    Ok(apply_playset_with_report(game, playset, mods)?.preview)
}

fn validate_playset_game(game: &GameInstallation, playset: &PlaySet) -> AppResult<()> {
    if !game.id.eq_ignore_ascii_case(&playset.game_id) {
        return Err(AppError::new(ErrorKind::InvalidData, "播放集不属于当前游戏"));
    }
    Ok(())
}

pub fn apply_playset_with_report(
    game: &GameInstallation,
    playset: &PlaySet,
    mods: &[ModEntry],
) -> AppResult<LoadFileWriteReport> {
    validate_playset_game(game, playset)?;
    if crate::mods::cities1::is_cities1(game) {
        return crate::mods::cities1::apply_playset_report(
            game,
            playset,
            mods,
            &crate::platform::paths::data_root(),
        );
    }
    if !game.capabilities.playsets {
        return Err(AppError::new(
            ErrorKind::Unsupported,
            "该游戏仅支持启动，不支持写入播放集加载文件",
        ));
    }
    let kind = format_for_game(game);
    match kind {
        LoadFileKind::DlcLoadV0 | LoadFileKind::ContentLoadV1 | LoadFileKind::ContentLoadV1_1 => {
            apply_standard_load_file(game, playset, mods, kind)
        }
        LoadFileKind::PlaysetsJsonV1 => apply_eu5_playsets(game, playset, mods),
        LoadFileKind::PlaysetConfigV1 => apply_cs2_playset_config(game, playset, mods),
    }
}

fn apply_standard_load_file(
    game: &GameInstallation,
    playset: &PlaySet,
    mods: &[ModEntry],
    kind: LoadFileKind,
) -> AppResult<LoadFileWriteReport> {
    let path = load_file_path(game);
    let existing = read_load_file(&path)?;
    let (raw, warnings, skipped) = standard_contents(game, playset, mods, &existing, kind)?;
    let changed = !existing.exists || existing.raw != raw;
    let preview = if changed {
        write_value(&path, &raw, existing.revision.as_deref(), kind)?
    } else {
        preview_from_document(&existing)
    };
    Ok(LoadFileWriteReport {
        preview,
        warnings,
        skipped_mods: skipped,
    })
}

/// Compute the exact ordered file before touching the user's configuration.
pub(crate) fn standard_contents(
    game: &GameInstallation,
    playset: &PlaySet,
    mods: &[ModEntry],
    existing: &LoadFileContent,
    kind: LoadFileKind,
) -> AppResult<(Value, Vec<String>, Vec<String>)> {
    let path = &existing.path;
    let mut raw = if existing.exists {
        existing.raw.clone()
    } else {
        Value::Object(Map::new())
    };
    let object = ensure_object(&mut raw, path)?;

    let by_id: std::collections::HashMap<&str, &ModEntry> = mods
        .iter()
        .map(|entry| (entry.id.as_str(), entry))
        .collect();
    let mut ordered: Vec<&super::super::contracts::PlaySetMod> = playset.mods.iter().collect();
    ordered.sort_by_key(|mod_entry| mod_entry.position);

    let mut registry_ids = Vec::new();
    // One ordered list: a playset may mix directory and archive Mods, and the
    // game applies enabledMods in this exact order. Grouping directories before
    // archives would silently reorder the load.
    let mut ordered_paths = Vec::new();
    let mut warnings = Vec::new();
    let mut skipped = Vec::new();

    for play_mod in ordered {
        if !play_mod.enabled {
            continue;
        }
        let Some(entry) = by_id.get(play_mod.mod_id.as_str()) else {
            skipped.push(play_mod.mod_id.clone());
            warnings.push(format!(
                "播放集中的 mod 未在当前库找到: {}",
                play_mod.mod_id
            ));
            continue;
        };
        match kind {
            LoadFileKind::DlcLoadV0 => {
                // v0 的加载文件只写 gameRegistryId，不写路径：路径缺失只标注，
                // 不能把用户已经启用的 mod 悄悄从加载文件里去掉（旧 WinUI 的
                // `ModLoadRules` 在这里会 skip，结果是「显示启用但游戏没加载」）。
                let has_dir = entry.path.as_ref().is_some_and(|path| path.exists());
                let has_archive = entry
                    .archive_path
                    .as_ref()
                    .is_some_and(|path| path.exists());
                if !has_dir && !has_archive {
                    warnings.push(format!("{} 的 mod 路径不存在", entry.name));
                }
                let Some(registry_id) = registry_id_for(entry) else {
                    skipped.push(entry.id.clone());
                    warnings.push(format!("{} 没有可用于 dlc_load.json 的注册 ID", entry.name));
                    continue;
                };
                registry_ids.push(registry_id.to_string());
            }
            LoadFileKind::ContentLoadV1 | LoadFileKind::ContentLoadV1_1 => {
                let has_archive = entry
                    .archive_path
                    .as_ref()
                    .is_some_and(|path| path.exists());
                let has_dir = entry.path.as_ref().is_some_and(|path| path.exists());
                if kind == LoadFileKind::ContentLoadV1 && !has_archive {
                    skipped.push(entry.id.clone());
                    warnings.push(format!("{} 没有可写入的压缩包路径", entry.name));
                    continue;
                }
                if !has_archive && !has_dir {
                    skipped.push(entry.id.clone());
                    warnings.push(format!("{} 的 mod 路径不存在", entry.name));
                    continue;
                }
                let effective = if has_archive {
                    entry.archive_path.as_ref().unwrap()
                } else {
                    entry.path.as_ref().unwrap()
                };
                if let Some(warning) = non_ascii_warning(game, entry, effective) {
                    warnings.push(warning);
                }
                ordered_paths.push(effective.to_string_lossy().into_owned());
            }
            _ => {}
        }
    }

    for play_mod in &playset.mods {
        if play_mod.enabled && !by_id.contains_key(play_mod.mod_id.as_str()) {
            let message = format!("播放集中的 mod 未在当前库找到: {}", play_mod.mod_id);
            if !warnings.contains(&message) {
                warnings.push(message);
            }
        }
    }

    let disabled = playset.disabled_dlcs.clone();
    match kind {
        LoadFileKind::DlcLoadV0 => {
            set_known_key(
                object,
                "disabled_dlcs",
                Value::Array(
                    disabled
                        .iter()
                        .map(|id| Value::String(id.clone()))
                        .collect(),
                ),
            );
            set_known_key(
                object,
                "enabled_mods",
                Value::Array(
                    registry_ids
                        .iter()
                        .map(|id| Value::String(id.clone()))
                        .collect(),
                ),
            );
        }
        LoadFileKind::ContentLoadV1 | LoadFileKind::ContentLoadV1_1 => {
            let existing_ugc = existing
                .raw
                .get("enabledUGC")
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new()));
            set_known_key(object, "enabledUGC", existing_ugc);
            set_known_key(
                object,
                "disabledDLC",
                Value::Array(
                    disabled
                        .iter()
                        .map(|id| json!({ "paradoxAppId": id }))
                        .collect(),
                ),
            );
            let enabled_entries: Vec<Value> = ordered_paths
                .iter()
                .map(|path| json!({ "path": path }))
                .collect();
            set_known_key(object, "enabledMods", Value::Array(enabled_entries));
        }
        _ => {}
    }

    Ok((raw, warnings, skipped))
}

fn normalize_eu5_path(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('\\', "/");
    if !text.ends_with('/') {
        text.push('/');
    }
    text
}

fn apply_eu5_playsets(
    game: &GameInstallation,
    playset: &PlaySet,
    mods: &[ModEntry],
) -> AppResult<LoadFileWriteReport> {
    let path = load_file_path(game);
    let existing = read_load_file(&path)?;
    let mut raw = if existing.exists {
        existing.raw.clone()
    } else {
        json!({ "file_version": "1.0.0", "playsets": [] })
    };
    let object = ensure_object(&mut raw, &path)?;
    if !object.contains_key("file_version") {
        object.insert("file_version".to_string(), json!("1.0.0"));
    }
    let playsets = object
        .entry("playsets".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    if !playsets.is_array() {
        return Err(invalid(&path, "playsets 必须是数组"));
    }
    let array = playsets.as_array_mut().unwrap();
    let mut warnings = Vec::new();
    let mut skipped = Vec::new();
    let by_id: std::collections::HashMap<&str, &ModEntry> = mods
        .iter()
        .map(|entry| (entry.id.as_str(), entry))
        .collect();
    let mut ordered: Vec<&super::super::contracts::PlaySetMod> = playset.mods.iter().collect();
    ordered.sort_by_key(|entry| entry.position);
    let mut ordered_mods = Vec::new();
    for play_mod in ordered {
        let Some(entry) = by_id.get(play_mod.mod_id.as_str()) else {
            skipped.push(play_mod.mod_id.clone());
            warnings.push(format!(
                "播放集中的 mod 未在当前库找到: {}",
                play_mod.mod_id
            ));
            continue;
        };
        let effective = entry
            .path
            .clone()
            .or_else(|| entry.archive_path.clone())
            .unwrap_or_default();
        if effective.as_os_str().is_empty() {
            skipped.push(entry.id.clone());
            warnings.push(format!("{} 没有可写入的路径", entry.name));
            continue;
        }
        ordered_mods
            .push(json!({ "path": normalize_eu5_path(&effective), "isEnabled": play_mod.enabled }));
    }
    if !skipped.is_empty() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("EU5 播放集有 {} 项无法定位，已保留原配置", skipped.len()),
        ));
    }
    // Same-name playsets are distinct nodes: match our id first and only
    // adopt a legacy node (one without an id) by name. This keeps an official
    // node that happens to share the name from being overwritten.
    let matches_id = |node: &Value| {
        node.get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| id == playset.id.as_str())
    };
    let legacy_name = |node: &Value| {
        node.get("id").and_then(Value::as_str).is_none()
            && node
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|name| name == playset.name)
    };
    let mut node = array
        .iter()
        .find(|node| matches_id(node))
        .cloned()
        .or_else(|| array.iter().find(|node| legacy_name(node)).cloned())
        .unwrap_or_else(|| {
            json!({
                "id": playset.id,
                "name": playset.name,
                "isActive": false,
                "isAutomaticallySorted": false,
                "orderedListMods": [],
                "DLC": []
            })
        });
    let node_obj = node
        .as_object_mut()
        .ok_or_else(|| invalid(&path, "播放集节点格式错误"))?;
    node_obj.insert("id".to_string(), json!(playset.id));
    node_obj.insert("name".to_string(), json!(playset.name));
    node_obj.insert("isActive".to_string(), json!(playset.active));
    node_obj
        .entry("isAutomaticallySorted".to_string())
        .or_insert(json!(false));
    node_obj.insert("orderedListMods".to_string(), Value::Array(ordered_mods));
    let disabled: std::collections::HashSet<String> = playset
        .disabled_dlcs
        .iter()
        .map(|id| id.to_ascii_lowercase())
        .collect();
    let dlc_array = node_obj
        .entry("DLC".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Some(dlc_array) = dlc_array.as_array_mut() {
        for item in dlc_array.iter_mut() {
            if let Some(entry) = item.as_object_mut() {
                if let Some(id) = entry.get("paradoxAppId").and_then(Value::as_str) {
                    entry.insert(
                        "isEnabled".to_string(),
                        json!(!disabled.contains(&id.to_ascii_lowercase())),
                    );
                }
            }
        }
        for id in &playset.disabled_dlcs {
            let present = dlc_array.iter().any(|item| {
                item.get("paradoxAppId")
                    .and_then(Value::as_str)
                    .map(|existing| existing.eq_ignore_ascii_case(id))
                    .unwrap_or(false)
            });
            if !present {
                dlc_array.push(json!({ "paradoxAppId": id, "isEnabled": false }));
            }
        }
    } else {
        return Err(invalid(&path, "DLC 必须是数组"));
    }
    if playset.active {
        for other in array.iter_mut() {
            if let Some(active) = other.get_mut("isActive") {
                *active = json!(false);
            }
        }
    }
    let replaced_index = array
        .iter()
        .position(|existing| matches_id(existing))
        .or_else(|| array.iter().position(|existing| legacy_name(existing)));
    if let Some(index) = replaced_index {
        array[index] = node;
    } else {
        array.push(node);
    }
    let changed = !existing.exists || existing.raw != raw;
    let preview = if changed {
        write_value(
            &path,
            &raw,
            existing.revision.as_deref(),
            LoadFileKind::PlaysetsJsonV1,
        )?
    } else {
        preview_from_document(&existing)
    };
    Ok(LoadFileWriteReport {
        preview,
        warnings,
        skipped_mods: skipped,
    })
}

fn apply_cs2_playset_config(
    game: &GameInstallation,
    playset: &PlaySet,
    mods: &[ModEntry],
) -> AppResult<LoadFileWriteReport> {
    let path = load_file_path(game);
    let existing = read_load_file(&path)?;
    let mut raw = if existing.exists {
        existing.raw.clone()
    } else {
        json!({ "configVersion": 1, "playsets": [] })
    };
    let object = ensure_object(&mut raw, &path)?;
    if !object.contains_key("configVersion") {
        object.insert("configVersion".to_string(), json!(1));
    }
    let playsets = object
        .entry("playsets".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    if !playsets.is_array() {
        return Err(invalid(&path, "playsets 必须是数组"));
    }
    let array = playsets.as_array_mut().unwrap();
    let by_id: std::collections::HashMap<&str, &ModEntry> = mods
        .iter()
        .map(|entry| (entry.id.as_str(), entry))
        .collect();
    let mut ordered: Vec<&super::super::contracts::PlaySetMod> = playset.mods.iter().collect();
    ordered.sort_by_key(|entry| entry.position);
    let mut warnings = Vec::new();
    let mut skipped = Vec::new();
    let mut cs2_mods = Vec::new();
    for play_mod in ordered {
        // Native subscriptions remain in the playset even while not downloaded.
        if let Some(id) = play_mod.mod_id.strip_prefix("pdx:").filter(|id| {
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
        }) {
            cs2_mods.push(json!({
                "source": "pdx_mods", "sourceId": id, "isEnabled": play_mod.enabled
            }));
            continue;
        }
        let Some(entry) = by_id.get(play_mod.mod_id.as_str()) else {
            skipped.push(play_mod.mod_id.clone());
            warnings.push(format!(
                "播放集中的 mod 未在当前库找到: {}",
                play_mod.mod_id
            ));
            continue;
        };
        let source_id = entry.workshop_id.clone().or_else(|| {
            let id = entry.id.trim();
            for prefix in ["pdx:", "pdx_mods:", "pdx/", "pdx_mods/"] {
                if id.to_ascii_lowercase().starts_with(prefix) {
                    let rest = &id[prefix.len()..];
                    if !rest.is_empty() {
                        return Some(rest.to_string());
                    }
                }
            }
            None
        });
        let Some(source_id) = source_id else {
            skipped.push(entry.id.clone());
            warnings.push(format!("{} 无法还原 CS2 sourceId", entry.name));
            continue;
        };
        cs2_mods.push(json!({
            "source": "pdx_mods",
            "sourceId": source_id,
            "isEnabled": play_mod.enabled
        }));
    }
    let now = super::fs_util::now_iso();
    let desired_id = looks_like_uuid(&playset.id).then(|| playset.id.clone());
    let matches_id = |node: &Value| {
        desired_id
            .as_deref()
            .is_some_and(|id| node.get("id").and_then(Value::as_str) == Some(id))
    };
    let legacy_name = |node: &Value| {
        node.get("id").and_then(Value::as_str).is_none()
            && node
                .get("presentation")
                .and_then(|presentation| presentation.get("name"))
                .and_then(Value::as_str)
                .is_some_and(|name| name == playset.name)
    };
    let mut node = array
        .iter()
        .find(|node| matches_id(node))
        .cloned()
        .or_else(|| array.iter().find(|node| legacy_name(node)).cloned())
        .unwrap_or_else(|| {
            json!({
                "id": desired_id.clone().unwrap_or_else(super::fs_util::new_uuid),
                "isOffdisk": false,
                "isImmutable": false,
                "isAutoSorted": false,
                "createdAt": now,
                "modifiedAt": now,
                "modifiedWith": "PdxNext",
                "presentation": { "name": playset.name },
                "mods": []
            })
        });
    let node_obj = node
        .as_object_mut()
        .ok_or_else(|| invalid(&path, "播放集节点格式错误"))?;
    if !node_obj.contains_key("id") {
        let id = desired_id.clone().unwrap_or_else(super::fs_util::new_uuid);
        node_obj.insert("id".to_string(), json!(id));
    }
    if !node_obj.contains_key("presentation") || !node_obj["presentation"].is_object() {
        node_obj.insert("presentation".to_string(), json!({ "name": playset.name }));
    } else {
        node_obj["presentation"]["name"] = json!(playset.name);
    }
    node_obj.insert("modifiedAt".to_string(), json!(now));
    node_obj.insert("modifiedWith".to_string(), json!("PdxNext"));
    node_obj.insert("mods".to_string(), Value::Array(cs2_mods));
    let node_id = node_obj
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let replaced_index = array
        .iter()
        .position(|existing| matches_id(existing))
        .or_else(|| array.iter().position(|existing| legacy_name(existing)));
    if let Some(index) = replaced_index {
        array[index] = node;
    } else {
        array.push(node);
    }
    if playset.active {
        object.insert("activePlaysetId".to_string(), json!(node_id));
    }
    let changed = !existing.exists || existing.raw != raw;
    let preview = if changed {
        write_value(
            &path,
            &raw,
            existing.revision.as_deref(),
            LoadFileKind::PlaysetConfigV1,
        )?
    } else {
        preview_from_document(&existing)
    };
    Ok(LoadFileWriteReport {
        preview,
        warnings,
        skipped_mods: skipped,
    })
}

pub(crate) fn looks_like_uuid(value: &str) -> bool {
    let parts: Vec<&str> = value.split('-').collect();
    parts.len() == 5
        && [8, 4, 4, 4, 12]
            .iter()
            .zip(parts.iter())
            .all(|(len, part)| part.len() == *len && part.chars().all(|ch| ch.is_ascii_hexdigit()))
}

fn mutate_standard_json(
    path: &Path,
    kind: LoadFileKind,
    mutate: impl FnOnce(&mut Map<String, Value>) -> AppResult<bool>,
) -> AppResult<LoadFilePreview> {
    let existing = read_load_file(path)?;
    let mut raw = if existing.exists {
        existing.raw.clone()
    } else {
        Value::Object(Map::new())
    };
    let object = ensure_object(&mut raw, path)?;
    let changed = mutate(object)?;
    if !changed {
        return Ok(LoadFilePreview {
            path: path.to_path_buf(),
            format: kind.format_label().to_string(),
            content: existing.content,
            revision: existing.revision,
        });
    }
    write_value(path, &raw, existing.revision.as_deref(), kind)
}

pub fn toggle_dlc(
    game: &GameInstallation,
    relative_id: &str,
    disabled: bool,
) -> AppResult<LoadFilePreview> {
    let kind = format_for_game(game);
    let path = load_file_path(game);
    let id = relative_id.trim();
    if id.is_empty() {
        return Err(AppError::new(ErrorKind::InvalidData, "DLC id 不能为空"));
    }
    match kind {
        LoadFileKind::DlcLoadV0 => mutate_standard_json(&path, kind, |object| {
            let mut values = object
                .get("disabled_dlcs")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            values.retain(|value| {
                value
                    .as_str()
                    .map(|text| !text.eq_ignore_ascii_case(id))
                    .unwrap_or(true)
            });
            if disabled {
                values.push(Value::String(id.to_string()));
            }
            let new_value = Value::Array(values);
            let changed = object.get("disabled_dlcs") != Some(&new_value);
            set_known_key(object, "disabled_dlcs", new_value);
            if !object.contains_key("enabled_mods") {
                object.insert("enabled_mods".to_string(), Value::Array(Vec::new()));
            }
            Ok(changed)
        }),
        LoadFileKind::ContentLoadV1 | LoadFileKind::ContentLoadV1_1 => {
            mutate_standard_json(&path, kind, |object| {
                let mut values = object
                    .get("disabledDLC")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                values.retain(|value| {
                    value
                        .get("paradoxAppId")
                        .and_then(Value::as_str)
                        .map(|text| !text.eq_ignore_ascii_case(id))
                        .unwrap_or(true)
                });
                if disabled {
                    values.push(json!({ "paradoxAppId": id }));
                }
                let new_value = Value::Array(values);
                let changed = object.get("disabledDLC") != Some(&new_value);
                set_known_key(object, "disabledDLC", new_value);
                if !object.contains_key("enabledMods") {
                    object.insert("enabledMods".to_string(), Value::Array(Vec::new()));
                }
                if !object.contains_key("enabledUGC") {
                    object.insert("enabledUGC".to_string(), Value::Array(Vec::new()));
                }
                Ok(changed)
            })
        }
        LoadFileKind::PlaysetsJsonV1 | LoadFileKind::PlaysetConfigV1 => Err(AppError::unsupported(
            "该游戏的 DLC 状态随激活播放集保存，请先激活播放集",
        )),
    }
}

/// Generic write of a complete load-file document (used by tests and maintenance UI).
pub fn write_load_content(
    path: &Path,
    kind: LoadFileKind,
    raw: Value,
    expected_revision: Option<&str>,
) -> AppResult<LoadFilePreview> {
    if !raw.is_object() {
        return Err(invalid(path, "顶层必须是 JSON 对象"));
    }
    write_value(path, &raw, expected_revision, kind)
}

pub fn paths_equivalent(left: &str, right: &str) -> bool {
    norm_key(Path::new(left)) == norm_key(Path::new(right))
}

/// Validate a path string is safe to place in a load file.
pub fn validate_mod_path(path: &Path) -> AppResult<()> {
    if path.as_os_str().is_empty() {
        return Err(AppError::new(ErrorKind::InvalidData, "mod 路径为空"));
    }
    if path
        .to_string_lossy()
        .chars()
        .any(|ch| ch == '\0' || ch == '\n' || ch == '\r')
    {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "mod 路径包含非法字符",
        ));
    }
    Ok(())
}

/// Materialize the playset and immediately re-read the file revision. A
/// missing or externally replaced file is reported as a conflict so callers
/// never launch on unverified configuration.
pub fn apply_playset_verified(
    game: &GameInstallation,
    playset: &PlaySet,
    mods: &[ModEntry],
) -> AppResult<LoadFileWriteReport> {
    if crate::mods::cities1::is_cities1(game) {
        validate_playset_game(game, playset)?;
        return crate::mods::cities1::apply_playset_verified(
            game,
            playset,
            mods,
            &crate::platform::paths::data_root(),
        );
    }
    let report = apply_playset_with_report(game, playset, mods)?;
    let on_disk = fs_revision(&report.preview.path)?;
    let expected = report.preview.revision.as_deref();
    if expected.is_none() || expected != Some(on_disk.as_str()) {
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!(
                "加载文件回读与写入内容不一致: {} (expected {:?}, got {on_disk})",
                report.preview.path.display(),
                expected
            ),
        ));
    }
    Ok(report)
}
