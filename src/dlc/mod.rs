//! Local DLC discovery, load-state toggling and read-only patch inspection.

pub mod ownership;
pub(crate) mod catalog;
pub(crate) mod localization;

use crate::contracts::{AppError, AppResult, DlcEntry, ErrorKind, GameInstallation};
use crate::games::loadfile::{format_for_game, read_disabled_dlcs, toggle_dlc, LoadFileKind};
use crate::steam;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const THUMBNAIL_CANDIDATES: &[&str] = &[
    "thumbnail.png",
    "thumbnail.jpg",
    "thumbnail.jpeg",
    "thumbnail.webp",
    "thumbnail.bmp",
    "thumbnail.dds",
];
const PATCH_INI_MARKER: &str = "; PdxNext";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DlcPatchStatus {
    pub supported: bool,
    pub loader_present: bool,
    pub backup_present: bool,
    pub configured: bool,
    pub patched_files: Vec<PathBuf>,
    pub backups: Vec<PathBuf>,
    pub note: String,
}

/// Scan all installed DLC descriptors for a game and combine them with the
/// current disabled-DLC list from the game's load file.
///
/// Format 0 scans Clausewitz `.dlc` files. Format 1/1.1 prefers `.dlc.json`
/// and falls back to `.dlc` only when no JSON descriptor parsed. Bad individual
/// descriptors are skipped; a malformed load file is returned as an error so the
/// UI never presents invented enable state.
pub fn scan_dlc(game: &GameInstallation) -> AppResult<Vec<DlcEntry>> {
    let kind = format_for_game(game);
    if kind == LoadFileKind::PlaysetConfigV1 {
        // CS2 has no DLC descriptors on disk; ownership is Steam-side only.
        return Ok(Vec::new());
    }
    if game.dlc_path.as_os_str().is_empty() || !game.dlc_path.is_dir() {
        return Ok(Vec::new());
    }
    let disabled = read_disabled_dlcs(game)?;
    let manifest =
        steam::find_game_appmanifest(game, &steam::discover_libraries().unwrap_or_default())
            .and_then(|path| steam::parse_appmanifest(&path).ok());
    let installed_dlc_ids: Vec<u32> = manifest
        .as_ref()
        .map(|manifest| manifest.installed_dlc_app_ids())
        .unwrap_or_default();
    let mut entries = Vec::new();
    let use_json = matches!(
        kind,
        LoadFileKind::ContentLoadV1 | LoadFileKind::ContentLoadV1_1 | LoadFileKind::PlaysetsJsonV1
    );
    if use_json {
        let json_files = collect_files(&game.dlc_path, |name| {
            name.to_ascii_lowercase().ends_with(".dlc.json")
        });
        for path in json_files {
            if let Some(entry) = parse_dlc_json(&path, &game.dlc_path, kind) {
                entries.push(entry);
            }
        }
        if entries.is_empty() {
            let text_files = collect_files(&game.dlc_path, |name| {
                name.to_ascii_lowercase().ends_with(".dlc")
            });
            for path in text_files {
                if let Some(entry) = parse_dlc_text(&path, &game.dlc_path) {
                    entries.push(entry);
                }
            }
        }
    } else {
        let text_files = collect_files(&game.dlc_path, |name| {
            name.to_ascii_lowercase().ends_with(".dlc")
        });
        for path in text_files {
            if let Some(entry) = parse_dlc_text(&path, &game.dlc_path) {
                entries.push(entry);
            }
        }
    }
    if matches!(kind, LoadFileKind::ContentLoadV1 | LoadFileKind::ContentLoadV1_1) {
        // Victoria 3 1.15+ publishes new DLCs only as metadata blocks under
        // `dlc_metadata/*.txt`; descriptors may not exist on disk yet.
        collect_metadata_entries(&game.dlc_path, &mut entries);
    }
    for entry in &mut entries {
        let steam_number = entry
            .steam_id
            .as_deref()
            .and_then(|id| id.trim().parse::<u32>().ok());
        entry.owned = steam_number.and_then(|id| installed_dlc_ids.contains(&id).then_some(true));
        entry.content_state = if entry
            .steam_id
            .as_deref()
            .and_then(|id| id.trim().parse::<u32>().ok())
            .is_some_and(|id| installed_dlc_ids.contains(&id))
        {
            "steam_installed".to_string()
        } else if entry.relative_path.starts_with("dlc_metadata/") {
            "missing".to_string()
        } else {
            "files_present".to_string()
        };
        entry.enabled = !is_disabled(&disabled, entry);
        entry.manageable = match kind {
            LoadFileKind::DlcLoadV0 => true,
            LoadFileKind::ContentLoadV1 | LoadFileKind::ContentLoadV1_1 => {
                !entry.pops_id.trim().is_empty()
            }
            LoadFileKind::PlaysetsJsonV1 | LoadFileKind::PlaysetConfigV1 => false,
        };
    }
    entries.sort_by(|left, right| {
        left.relative_path
            .cmp(&right.relative_path)
            .then_with(|| left.id.cmp(&right.id))
    });
    dedupe_entries(&mut entries);
    Ok(entries)
}

/// Toggle one DLC through the game load-file writer and return the refreshed
/// list. IDs may be the entry `id`, `pops_id`, `steam_id`, or relative path.
pub fn set_dlc_enabled(
    game: &GameInstallation,
    dlc_id: &str,
    enabled: bool,
) -> AppResult<Vec<DlcEntry>> {
    let entries = scan_dlc(game)?;
    let wanted = dlc_id.trim();
    let entry = entries
        .iter()
        .find(|entry| {
            entry.id.eq_ignore_ascii_case(wanted)
                || entry.pops_id.eq_ignore_ascii_case(wanted)
                || entry
                    .steam_id
                    .as_deref()
                    .is_some_and(|id| id.eq_ignore_ascii_case(wanted))
                || entry.relative_path.eq_ignore_ascii_case(wanted)
        })
        .ok_or_else(|| {
            AppError::new(
                ErrorKind::NotFound,
                format!("DLC '{dlc_id}' was not found for {}", game.id),
            )
        })?;
    let kind = format_for_game(game);
    let load_id = match kind {
        LoadFileKind::DlcLoadV0 => {
            if entry.pops_id.trim().is_empty() {
                entry.relative_path.clone()
            } else {
                entry.pops_id.clone()
            }
        }
        LoadFileKind::ContentLoadV1 | LoadFileKind::ContentLoadV1_1 => {
            if entry.pops_id.trim().is_empty() {
                return Err(AppError::unsupported(format!(
                    "DLC '{}' has no pops_id and cannot be represented in {}",
                    entry.name,
                    kind.format_label()
                )));
            }
            entry.pops_id.clone()
        }
        LoadFileKind::PlaysetsJsonV1 | LoadFileKind::PlaysetConfigV1 => {
            return Err(AppError::unsupported(
                "该游戏的 DLC 状态随激活播放集保存，请先在播放集页切换",
            ));
        }
    };
    let _ = toggle_dlc(game, &load_id, !enabled)?;
    scan_dlc(game)
}

/// Read-only inspection of local CreamAPI-style patch files and backups.
pub fn patch_status(game: &GameInstallation) -> DlcPatchStatus {
    let mut api_files = Vec::new();
    let mut backups = Vec::new();
    let mut ini_files = Vec::new();
    collect_patch_files(
        &game.install_root,
        0,
        &mut api_files,
        &mut backups,
        &mut ini_files,
    );
    api_files.sort();
    backups.sort();
    ini_files.sort();
    let mut loader_present = false;
    let mut backup_present = !backups.is_empty();
    for api in &api_files {
        let backup = backup_path(api);
        if backup.is_file() {
            backup_present = true;
            let current = fs::read(api).ok();
            let original = fs::read(&backup).ok();
            if let (Some(current), Some(original)) = (current, original) {
                if current != original {
                    loader_present = true;
                }
            }
        }
    }
    let configured = ini_files.iter().any(|path| {
        fs::read_to_string(path)
            .map(|text| text.contains(PATCH_INI_MARKER))
            .unwrap_or(false)
    });
    let supported = !api_files.is_empty();
    let mut patched_files = Vec::new();
    if loader_present || configured {
        patched_files.extend(api_files.iter().cloned());
        patched_files.extend(ini_files.iter().cloned());
    }
    patched_files.sort();
    patched_files.dedup();
    let note = if !supported {
        "未找到 steam_api64.dll / steam_api.dll，无法检查补丁状态。".to_string()
    } else if loader_present || configured {
        "检测到可能的本地 DLC 补丁文件；本版本仅只读展示，不执行打补丁或恢复。".to_string()
    } else if backup_present {
        "检测到 _o 备份但当前 API 文件与备份相同，可能已被 Steam 更新覆盖。".to_string()
    } else {
        "已检查本地 API 文件；未检测到补丁标记或备份。".to_string()
    };
    DlcPatchStatus {
        supported,
        loader_present,
        backup_present,
        configured,
        patched_files,
        backups,
        note,
    }
}

/// Local patch installation is intentionally not wired in this build.
pub fn apply_patch(_game: &GameInstallation) -> AppResult<()> {
    Err(AppError::unsupported(
        "本地 DLC 补丁写入尚未实现 (NOT_IMPLEMENTED)；当前仅提供只读状态检查。",
    ))
}

/// Local patch restoration is intentionally not wired in this build.
pub fn restore_patch(_game: &GameInstallation) -> AppResult<()> {
    Err(AppError::unsupported(
        "本地 DLC 补丁恢复尚未实现 (NOT_IMPLEMENTED)；请使用原始备份人工恢复。",
    ))
}

/// Victoria 3 1.15+ stores new DLCs as Clausewitz blocks:
/// `dlc019 = { name = "State and Revolution" steam_id = "4314660" }`.
/// Only the `name` + `steam_id` schema is accepted; other metadata files
/// (localisation keys, nested lists) are ignored as a whole.
fn collect_metadata_entries(dlc_root: &Path, entries: &mut Vec<DlcEntry>) {
    let candidates = [
        dlc_root.join("dlc_metadata"),
        dlc_root
            .parent()
            .map(|parent| parent.join("dlc_metadata"))
            .unwrap_or_default(),
    ];
    let Some(directory) = candidates.iter().find(|dir| dir.is_dir()) else {
        return;
    };
    let mut files: Vec<PathBuf> = fs::read_dir(directory)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.is_file()
                        && path
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    let mut seen_steam: Vec<String> = entries
        .iter()
        .filter_map(|entry| entry.steam_id.clone())
        .map(|id| id.to_ascii_lowercase())
        .collect();
    let mut seen_pops: Vec<String> = entries
        .iter()
        .map(|entry| entry.pops_id.to_ascii_lowercase())
        .filter(|id| !id.is_empty())
        .collect();
    for file in files {
        let Ok(raw) = fs::read_to_string(&file) else {
            continue;
        };
        let text = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        let blocks = parse_metadata_blocks(text);
        if !blocks.iter().any(|(_, fields)| fields.contains_key("name")) {
            continue;
        }
        for (key, fields) in blocks {
            let name = fields
                .get("name")
                .map(|value| value.trim().to_string())
                .unwrap_or_default();
            let steam_id = fields
                .get("steam_id")
                .map(|value| value.trim().to_string())
                .unwrap_or_default();
            if key.is_empty() || name.is_empty() || steam_id.is_empty() {
                continue;
            }
            let steam_key = steam_id.to_ascii_lowercase();
            let pops_key = key.to_ascii_lowercase();
            if seen_steam.contains(&steam_key) || seen_pops.contains(&pops_key) {
                continue;
            }
            seen_steam.push(steam_key);
            seen_pops.push(pops_key);
            entries.push(DlcEntry {
                id: key.clone(),
                name,
                description: String::new(),
                path: file.clone(),
                relative_path: format!("dlc_metadata/{key}"),
                thumbnail_path: None,
                steam_id: Some(steam_id),
                pops_id: key,
                owned: None,
                content_state: String::new(),
                enabled: true,
                manageable: true,
                third_party: false,
            });
        }
    }
}

/// Parse the top-level `key = { ... }` blocks of a Clausewitz metadata file.
fn parse_metadata_blocks(text: &str) -> Vec<(String, BTreeMap<String, String>)> {
    let chars: Vec<char> = text.chars().collect();
    let mut blocks = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        while index < chars.len() {
            if chars[index].is_whitespace() {
                index += 1;
            } else if chars[index] == '#' {
                while index < chars.len() && chars[index] != '\n' {
                    index += 1;
                }
            } else {
                break;
            }
        }
        let key_start = index;
        while index < chars.len()
            && !chars[index].is_whitespace()
            && !matches!(chars[index], '=' | '{' | '}' | '#')
        {
            index += 1;
        }
        if index == key_start {
            index += 1;
            continue;
        }
        let key: String = chars[key_start..index].iter().collect();
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() || chars[index] != '=' {
            // Not `key = { ... }`: leave the character in place for the next
            // iteration, which consumes it as a key or skips it when no key
            // starts there. Advancing here would swallow the next block's key.
            continue;
        }
        index += 1;
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        if chars[index] != '{' {
            while index < chars.len() && !chars[index].is_whitespace() && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        let body_start = index + 1;
        let mut depth = 1usize;
        let mut quoted = false;
        index += 1;
        while index < chars.len() && depth > 0 {
            match chars[index] {
                '\\' if quoted => {
                    // An escaped quote does not end the string.
                    index += 2;
                    continue;
                }
                '"' => quoted = !quoted,
                '{' if !quoted => depth += 1,
                '}' if !quoted => depth -= 1,
                '#' if !quoted => {
                    while index < chars.len() && chars[index] != '\n' {
                        index += 1;
                    }
                    continue;
                }
                _ => {}
            }
            index += 1;
        }
        if depth != 0 {
            break;
        }
        let body: String = chars[body_start..index - 1].iter().collect();
        blocks.push((key, parse_clausewitz_fields(&body)));
    }
    blocks
}

fn parse_dlc_text(path: &Path, dlc_root: &Path) -> Option<DlcEntry> {
    let text = fs::read_to_string(path).ok()?;
    let fields = parse_clausewitz_fields(&text);
    let name = fields.get("name")?.trim().to_string();
    if name.is_empty() {
        return None;
    }
    let pops_id = fields.get("pops_id").cloned().unwrap_or_default();
    let relative_path = relative_posix(dlc_root, path);
    let id = if pops_id.is_empty() {
        relative_path.clone()
    } else {
        pops_id.clone()
    };
    let steam_id = fields
        .get("steam_id")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let third_party = fields.get("third_party_content").is_some_and(|value| {
        value.eq_ignore_ascii_case("yes") || value.eq_ignore_ascii_case("true")
    });
    let explicit_thumbnail = fields.get("thumbnail").map(String::as_str);
    let thumbnail_path = resolve_thumbnail(dlc_root, path, explicit_thumbnail);
    let content_path = fields
        .get("archive")
        .or_else(|| fields.get("path"))
        .map(|value| Path::new(value.trim()));
    if thumbnail_path.is_none() {
        let _ = content_path;
    }
    Some(DlcEntry {
        id,
        name,
        description: String::new(),
        path: path.to_path_buf(),
        relative_path,
        thumbnail_path,
        steam_id,
        pops_id,
        owned: None,
        content_state: String::new(),
        enabled: true,
        manageable: true,
        third_party,
    })
}

fn parse_dlc_json(path: &Path, dlc_root: &Path, kind: LoadFileKind) -> Option<DlcEntry> {
    let bytes = fs::read(path).ok()?;
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    let root: Value = serde_json::from_slice(stripped).ok()?;
    let object = root.as_object()?;
    let relative_path = relative_posix(dlc_root, path);
    let nested_string = |section: &str, language: &str| -> Option<String> {
        object
            .get(section)
            .and_then(Value::as_object)
            .and_then(|nested| nested.get(language))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    if let Some(pops_id) = nested_string("id", "paradox") {
        let name = nested_string("displayName", "en")?;
        let description = nested_string("description", "en").unwrap_or_default();
        let steam_id = object
            .get("id")
            .and_then(Value::as_object)
            .and_then(|id| id.get("steam"))
            .and_then(value_to_string)
            .filter(|value| !value.is_empty());
        let third_party = object
            .get("thirdPartyContent")
            .or_else(|| object.get("third_party_content"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let explicit = object
            .get("thumbnailPath")
            .or_else(|| object.get("thumbnail"))
            .and_then(Value::as_str);
        let thumbnail_path = resolve_thumbnail(dlc_root, path, explicit);
        return Some(DlcEntry {
            id: pops_id.clone(),
            name,
            description,
            path: path.to_path_buf(),
            relative_path,
            thumbnail_path,
            steam_id,
            pops_id,
            owned: None,
            content_state: String::new(),
            enabled: true,
            manageable: true,
            third_party,
        });
    }
    // EU5 flat DLC JSON: name / pops_id / steam_id, optional hidden.
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_string();
    if object.get("hidden").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let pops_id = object
        .get("pops_id")
        .and_then(value_to_string)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| name.clone());
    let steam_id = object
        .get("steam_id")
        .and_then(value_to_string)
        .filter(|value| !value.is_empty());
    let description = object
        .get("description")
        .and_then(|value| match value {
            Value::String(text) => Some(text.trim().to_string()),
            Value::Object(map) => map
                .get("en")
                .and_then(Value::as_str)
                .map(str::trim)
                .map(str::to_string),
            _ => None,
        })
        .unwrap_or_default();
    let display_name = if kind == LoadFileKind::PlaysetsJsonV1 || object.get("name").is_some() {
        humanize_flat_name(&name)
    } else {
        name
    };
    let third_party = object
        .get("thirdPartyContent")
        .or_else(|| object.get("third_party_content"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let explicit = object
        .get("thumbnailPath")
        .or_else(|| object.get("thumbnail"))
        .and_then(Value::as_str);
    let thumbnail_path = resolve_thumbnail(dlc_root, path, explicit);
    Some(DlcEntry {
        id: pops_id.clone(),
        name: display_name,
        description,
        path: path.to_path_buf(),
        relative_path,
        thumbnail_path,
        steam_id,
        pops_id,
        owned: None,
        content_state: String::new(),
        enabled: true,
        manageable: true,
        third_party,
    })
}

fn value_to_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.trim().to_string()),
        Value::Number(number) => number.as_u64().map(|id| id.to_string()),
        _ => None,
    }
}

fn humanize_flat_name(name: &str) -> String {
    let mut words: Vec<String> = name
        .split(|ch: char| ch == '_' || ch == '-' || ch.is_whitespace())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    if words.first().is_some_and(|word| {
        word.len() > 1
            && words[0]
                .chars()
                .next()
                .is_some_and(|ch| ch.eq_ignore_ascii_case(&'d'))
            && words[0][1..].chars().all(|ch| ch.is_ascii_digit())
    }) {
        words.remove(0);
    }
    words
        .into_iter()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn resolve_thumbnail(
    dlc_root: &Path,
    descriptor: &Path,
    explicit: Option<&str>,
) -> Option<PathBuf> {
    let descriptor_dir = descriptor.parent().unwrap_or(dlc_root);
    if let Some(explicit) = explicit.map(str::trim).filter(|value| !value.is_empty()) {
        let raw = Path::new(explicit);
        for candidate in [
            descriptor_dir.join(raw),
            dlc_root.join(raw),
            descriptor_dir.join(
                raw.file_name()
                    .unwrap_or_else(|| std::ffi::OsStr::new(explicit)),
            ),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    for base in [descriptor_dir, dlc_root] {
        for candidate in THUMBNAIL_CANDIDATES {
            let path = base.join(candidate);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

pub(crate) fn collect_files(root: &Path, predicate: impl Fn(&str) -> bool + Copy) -> Vec<PathBuf> {
    let mut result = Vec::new();
    collect_files_inner(root, 0, predicate, &mut result);
    result.sort();
    result
}

fn collect_files_inner(
    root: &Path,
    depth: usize,
    predicate: impl Fn(&str) -> bool + Copy,
    result: &mut Vec<PathBuf>,
) {
    if depth > 8 {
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
            collect_files_inner(&path, depth + 1, predicate, result);
        } else if file_type.is_file()
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(predicate)
        {
            result.push(path);
        }
    }
}

pub(crate) fn parse_clausewitz_fields(text: &str) -> BTreeMap<String, String> {
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let chars: Vec<char> = stripped.chars().collect();
    let mut fields = BTreeMap::new();
    let mut index = 0usize;
    while index < chars.len() {
        while index < chars.len() && (chars[index].is_whitespace() || chars[index] == '#') {
            if chars[index] == '#' {
                while index < chars.len() && chars[index] != '\n' {
                    index += 1;
                }
            } else {
                index += 1;
            }
        }
        if index >= chars.len() {
            break;
        }
        let key_start = index;
        while index < chars.len()
            && !chars[index].is_whitespace()
            && !matches!(chars[index], '=' | '{' | '}' | '#')
        {
            index += 1;
        }
        if index == key_start {
            index += 1;
            continue;
        }
        let key: String = chars[key_start..index].iter().collect();
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index < chars.len() && chars[index] == '=' {
            index += 1;
        }
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        if chars[index] == '{' {
            let mut depth = 1usize;
            let mut quoted = false;
            index += 1;
            while index < chars.len() && depth > 0 {
                match chars[index] {
                    '\\' if quoted => {
                        index += 2;
                        continue;
                    }
                    '"' => quoted = !quoted,
                    '{' if !quoted => depth += 1,
                    '}' if !quoted => depth -= 1,
                    '#' if !quoted => {
                        while index < chars.len() && chars[index] != '\n' {
                            index += 1;
                        }
                        continue;
                    }
                    _ => {}
                }
                index += 1;
            }
            continue;
        }
        let value = if chars[index] == '"' {
            index += 1;
            let mut value = String::new();
            while index < chars.len() {
                let ch = chars[index];
                if ch == '\\' && index + 1 < chars.len() {
                    value.push(chars[index + 1]);
                    index += 2;
                    continue;
                }
                if ch == '"' {
                    index += 1;
                    break;
                }
                value.push(ch);
                index += 1;
            }
            value
        } else {
            let start = index;
            while index < chars.len()
                && !chars[index].is_whitespace()
                && !matches!(chars[index], '}' | '#')
            {
                index += 1;
            }
            chars[start..index].iter().collect()
        };
        fields.entry(key.to_ascii_lowercase()).or_insert(value);
    }
    fields
}

fn relative_posix(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn is_disabled(disabled: &[String], entry: &DlcEntry) -> bool {
    let relative_no_ext = entry
        .relative_path
        .strip_suffix(".dlc.json")
        .or_else(|| entry.relative_path.strip_suffix(".dlc"))
        .unwrap_or(&entry.relative_path);
    let candidates = [
        entry.id.as_str(),
        entry.pops_id.as_str(),
        entry.relative_path.as_str(),
        relative_no_ext,
        entry.steam_id.as_deref().unwrap_or(""),
    ];
    disabled.iter().any(|disabled_id| {
        let disabled_id = disabled_id.trim();
        !disabled_id.is_empty()
            && candidates.iter().any(|candidate| {
                !candidate.is_empty() && candidate.eq_ignore_ascii_case(disabled_id)
            })
    })
}

fn dedupe_entries(entries: &mut Vec<DlcEntry>) {
    let mut seen = std::collections::HashSet::new();
    entries.retain(|entry| {
        let key = if entry.id.is_empty() {
            entry.relative_path.to_ascii_lowercase()
        } else {
            entry.id.to_ascii_lowercase()
        };
        seen.insert(key)
    });
}

fn backup_path(api_path: &Path) -> PathBuf {
    let stem = api_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("steam_api64");
    let extension = api_path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("dll");
    api_path.with_file_name(format!("{stem}_o.{extension}"))
}

fn collect_patch_files(
    root: &Path,
    depth: usize,
    api_files: &mut Vec<PathBuf>,
    backups: &mut Vec<PathBuf>,
    ini_files: &mut Vec<PathBuf>,
) {
    if depth > 3 {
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
            collect_patch_files(&path, depth + 1, api_files, backups, ini_files);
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
        } else if name == "cream_api.ini" {
            ini_files.push(path);
        }
    }
}

// Keep error construction localized for future patch-write work.
#[allow(dead_code)]
fn _invalid(message: &str) -> AppError {
    AppError::new(ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_blocks_keep_quoted_braces_nested_blocks_and_comments_out() {
        let text = r#"
            # leading comment
            dlc001 = {
                name = "Quoted { brace } and # hash"
                steam_id = "100"
                nested = { priority = 1 }
            }
            stray token
            dlc002 = { name = "Second" steam_id = "200" }
            dlc004 = { name = "A \" B" steam_id = "400" }
            dlc003 = { name = "Unclosed"
        "#;
        let blocks = parse_metadata_blocks(text);
        let keys: Vec<&str> = blocks.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, vec!["dlc001", "dlc002", "dlc004"], "a stray token must not swallow the next block");
        assert_eq!(blocks[0].1.get("name").map(String::as_str), Some("Quoted { brace } and # hash"));
        assert_eq!(blocks[0].1.get("steam_id").map(String::as_str), Some("100"));
        assert_eq!(blocks[1].1.get("steam_id").map(String::as_str), Some("200"));
        assert_eq!(blocks[2].1.get("name").map(String::as_str), Some("A \" B"));
    }

    #[test]
    fn clausewitz_fields_handle_escapes_comments_nesting_and_duplicates() {
        let text = r#"
            name = "A \"quoted\" name"
            steam_id = "12345" # trailing comment
            nested = { name = "inner" priority = 2 }
            type = minor
            release_order = 12
            name = "second wins nothing"
        "#;
        let fields = parse_clausewitz_fields(text);
        assert_eq!(fields.get("name").map(String::as_str), Some("A \"quoted\" name"));
        assert_eq!(fields.get("steam_id").map(String::as_str), Some("12345"));
        assert_eq!(fields.get("type").map(String::as_str), Some("minor"));
        assert_eq!(fields.get("release_order").map(String::as_str), Some("12"));
        assert!(!fields.contains_key("priority"), "nested fields are not hoisted");
    }
}
