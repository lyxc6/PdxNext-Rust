//! Lightweight save metadata readers.
//!
//! Parsing is intentionally bounded and best-effort: at most a small header,
//! a CK3 `meta_data` block, or one ZIP metadata entry is read. Any corruption
//! falls back to filename/time metadata instead of failing the scan.

use super::zip;
use crate::contracts::{AppError, AppResult, ErrorKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_HEADER_BYTES: usize = 4096;
pub const MAX_TEXT_META_BYTES: usize = 256 * 1024;
pub const MAX_ZIP_META_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveContainerKind {
    TextMeta,
    BinaryToken,
    ZipMeta,
    Colossal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveSummary {
    pub path: std::path::PathBuf,
    pub file_name: String,
    pub size_bytes: u64,
    pub modified: String,
    pub container: SaveContainerKind,
    pub parse_state: String,
    pub degrade_reason: Option<String>,
    pub save_name: String,
    pub in_game_date: String,
    pub version: String,
    pub player: String,
    pub country: String,
    pub ironman: bool,
}

/// One mod reference embedded in a save's metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveModEntry {
    /// Raw reference exactly as the save wrote it: a descriptor path, a
    /// workshop id or a display name.
    pub reference: String,
    /// Human name when the metadata carries one separately.
    pub name: Option<String>,
    /// Version when the metadata carries one.
    pub version: Option<String>,
}

/// Mod list read from a save.
///
/// `Unknown` means the save does not expose a mod list (or it could not be
/// read). It is deliberately different from `Known` with an empty list, which
/// means the save contains an explicit, empty mods block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SaveModList {
    Unknown { reason: String },
    Known {
        source: String,
        mods: Vec<SaveModEntry>,
    },
}

impl SaveModList {
    pub fn is_known(&self) -> bool {
        matches!(self, Self::Known { .. })
    }

    pub fn mods(&self) -> Option<&[SaveModEntry]> {
        match self {
            Self::Known { mods, .. } => Some(mods),
            Self::Unknown { .. } => None,
        }
    }
}

impl SaveSummary {
    fn fallback(
        path: &Path,
        container: SaveContainerKind,
        size_bytes: u64,
        modified: String,
        reason: impl Into<String>,
    ) -> Self {
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("save")
            .to_string();
        let stem = path
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("save")
            .to_string();
        let (base_name, file_date) = split_filename_date(&stem);
        let save_name = base_name.to_string();
        Self {
            path: path.to_path_buf(),
            file_name,
            size_bytes,
            modified,
            container,
            parse_state: "degraded".to_string(),
            degrade_reason: Some(reason.into()),
            save_name,
            in_game_date: file_date.unwrap_or_default(),
            version: String::new(),
            player: String::new(),
            country: String::new(),
            ironman: false,
        }
    }

    pub fn is_degraded(&self) -> bool {
        self.parse_state != "ok"
    }
}

pub(crate) fn format_system_time(time: SystemTime) -> String {
    let duration = match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => duration,
        Err(_) => return String::new(),
    };
    let seconds = duration.as_secs() as i64;
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let z = days + 719_468;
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
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        seconds_of_day / 3600,
        (seconds_of_day % 3600) / 60,
        seconds_of_day % 60
    )
}

pub fn container_for_path(path: &Path) -> SaveContainerKind {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "ck3" => SaveContainerKind::TextMeta,
        "v3" | "eu5" => SaveContainerKind::BinaryToken,
        "cok" | "crp" => SaveContainerKind::Colossal,
        _ => SaveContainerKind::ZipMeta,
    }
}

pub fn read_save_summary(
    path: &Path,
    container_hint: Option<SaveContainerKind>,
) -> AppResult<SaveSummary> {
    let metadata = std::fs::metadata(path).map_err(|error| AppError::path(path, error))?;
    let size_bytes = metadata.len();
    let modified = metadata
        .modified()
        .ok()
        .map(format_system_time)
        .unwrap_or_default();
    let container = container_hint.unwrap_or_else(|| container_for_path(path));
    Ok(parse_save_summary(path, container, size_bytes, modified))
}

/// File-system metadata only. This leaves the save contents unopened.
pub(super) fn inspect_save_file(path: &Path) -> AppResult<SaveSummary> {
    let metadata = std::fs::metadata(path).map_err(|error| AppError::path(path, error))?;
    Ok(SaveSummary::fallback(
        path,
        container_for_path(path),
        metadata.len(),
        metadata.modified().ok().map(format_system_time).unwrap_or_default(),
        "Save metadata has not been read",
    ))
}

/// Read the mod list embedded in a save without touching its gamestate.
///
/// A missing path is an error. A file whose metadata cannot be read or does
/// not expose a mod list returns [`SaveModList::Unknown`] so the UI can say
/// "unknown" instead of claiming an empty list.
pub fn read_save_mods(
    path: &Path,
    container_hint: Option<SaveContainerKind>,
) -> AppResult<SaveModList> {
    std::fs::metadata(path).map_err(|error| AppError::path(path, error))?;
    let container = container_hint.unwrap_or_else(|| container_for_path(path));
    let result = match container {
        SaveContainerKind::TextMeta => text_container_mods(path),
        SaveContainerKind::BinaryToken => binary_container_mods(path),
        SaveContainerKind::ZipMeta => zip_container_mods(path),
        SaveContainerKind::Colossal => colossal_container_mods(path),
    };
    Ok(result.unwrap_or_else(|reason| SaveModList::Unknown { reason }))
}

fn text_container_mods(path: &Path) -> Result<SaveModList, String> {
    let prefix = read_prefix(path, MAX_HEADER_BYTES + MAX_TEXT_META_BYTES)?;
    let body_start = sav0_body_start(&prefix)?;
    let body = &prefix[body_start..];
    let text = String::from_utf8_lossy(strip_bom(body)).into_owned();
    let trimmed = text
        .trim_start_matches([' ', '\t', '\r', '\n', '\u{feff}']);
    let looks_text = text.contains("meta_data")
        || trimmed.starts_with("version")
        || trimmed.starts_with("meta_date");
    // Real CK3 saves are SAV0 followed by a Jomini token stream even though
    // the extension maps to the text-meta reader.
    if body.contains(&0) || !looks_text {
        let (found, values) = read_key_block_strings(body, "mods");
        return Ok(if found {
            known_mods("meta.mods", values)
        } else {
            SaveModList::Unknown {
                reason: "存档元数据没有 mods 字段".to_string(),
            }
        });
    }
    let meta = meta_section(&text).unwrap_or(text.as_str());
    match find_text_block_values(meta, "mods") {
        Some(values) => Ok(known_mods("meta_data.mods", values)),
        None => {
            let (found, values) = read_key_block_strings(body, "mods");
            if found {
                Ok(known_mods("meta.mods", values))
            } else {
                Ok(SaveModList::Unknown {
                    reason: "存档元数据没有 mods 字段".to_string(),
                })
            }
        }
    }
}

fn binary_container_mods(path: &Path) -> Result<SaveModList, String> {
    let prefix = read_prefix(path, MAX_HEADER_BYTES + MAX_TEXT_META_BYTES)?;
    let body_start = sav0_body_start(&prefix)?;
    let meta_bytes = if prefix.get(body_start..body_start + 4) == Some(b"PK\x03\x04") {
        match zip::read_zip_entry(
            path,
            body_start as u64,
            |name| is_meta_entry(name),
            MAX_ZIP_META_BYTES,
        ) {
            Ok(Some(bytes)) => bytes,
            _ => prefix[body_start..].to_vec(),
        }
    } else {
        prefix[body_start..].to_vec()
    };
    let (found, values) = read_key_block_strings(&meta_bytes, "mods");
    if found {
        return Ok(known_mods("meta.mods", values));
    }
    // Named Victoria 3 / EU5 saves can carry a plain-text meta entry even
    // though the container is a token stream.
    let text = String::from_utf8_lossy(strip_bom(&meta_bytes)).into_owned();
    if let Some(values) = find_text_block_values(&text, "mods") {
        return Ok(known_mods("meta.mods", values));
    }
    Ok(SaveModList::Unknown {
        reason: "存档元数据没有 mods 字段".to_string(),
    })
}

fn zip_container_mods(path: &Path) -> Result<SaveModList, String> {
    let bytes = zip::read_zip_entry(path, 0, is_meta_entry, MAX_ZIP_META_BYTES)
        .map_err(|error| error.to_string())?;
    let Some(bytes) = bytes else {
        return Ok(SaveModList::Unknown {
            reason: "ZIP 中没有 meta/metadata 条目".to_string(),
        });
    };
    let text = String::from_utf8_lossy(strip_bom(&bytes)).into_owned();
    if let Some(values) = find_text_block_values(&text, "mods") {
        return Ok(known_mods("meta.mods", values));
    }
    let (found, values) = read_key_block_strings(&bytes, "mods");
    if found {
        Ok(known_mods("meta.mods", values))
    } else {
        Ok(SaveModList::Unknown {
            reason: "存档元数据没有 mods 字段".to_string(),
        })
    }
}

fn colossal_container_mods(path: &Path) -> Result<SaveModList, String> {
    let bytes = zip::read_zip_entry(path, 0, is_colossal_meta_entry, MAX_ZIP_META_BYTES)
        .map_err(|error| error.to_string())?;
    let Some(bytes) = bytes else {
        return Ok(SaveModList::Unknown {
            reason: "存档中没有 SaveGameMetadata 条目".to_string(),
        });
    };
    let root: Value = serde_json::from_slice(strip_bom(&bytes))
        .map_err(|error| format!("SaveGameMetadata JSON 无效: {error}"))?;
    match json_mod_entries(&root) {
        Some(mods) => Ok(SaveModList::Known {
            source: "SaveGameMetadata.mods".to_string(),
            mods,
        }),
        None => Ok(SaveModList::Unknown {
            reason: "SaveGameMetadata 没有可识别的 Mod 列表".to_string(),
        }),
    }
}

fn known_mods(source: &str, values: Vec<String>) -> SaveModList {
    SaveModList::Known {
        source: source.to_string(),
        mods: values
            .into_iter()
            .filter_map(|reference| {
                let reference = reference.trim();
                if reference.is_empty() {
                    return None;
                }
                Some(SaveModEntry {
                    reference: reference.to_string(),
                    name: None,
                    version: None,
                })
            })
            .collect(),
    }
}

fn json_mod_entries(root: &Value) -> Option<Vec<SaveModEntry>> {
    for key in ["modsEnabled", "enabledMods", "activeMods", "mods"] {
        let Some(value) = root.get(key) else {
            continue;
        };
        if let Some(entries) = json_mod_value(value) {
            return Some(entries);
        }
    }
    None
}

fn json_mod_value(value: &Value) -> Option<Vec<SaveModEntry>> {
    match value {
        Value::Array(items) => {
            let mut entries = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::String(text) if !text.trim().is_empty() => {
                        entries.push(simple_mod_entry(text));
                    }
                    Value::Number(number) => {
                        entries.push(simple_mod_entry(&number.to_string()));
                    }
                    Value::Object(object) => {
                        let Some(reference) = json_first_string(
                            object,
                            &["id", "modId", "mod_id", "workshopId", "steamId", "name", "title"],
                        ) else {
                            return None;
                        };
                        entries.push(SaveModEntry {
                            reference,
                            name: json_first_string(object, &["name", "title", "displayName"]),
                            version: json_first_string(object, &["version", "modVersion"]),
                        });
                    }
                    _ => return None,
                }
            }
            Some(entries)
        }
        Value::Object(object) => {
            let mut entries = Vec::with_capacity(object.len());
            for (key, item) in object {
                match item {
                    Value::String(name) => entries.push(SaveModEntry {
                        reference: key.clone(),
                        name: Some(name.clone()),
                        version: None,
                    }),
                    Value::Object(inner) => {
                        let reference = json_first_string(
                            inner,
                            &["id", "modId", "mod_id", "workshopId", "steamId"],
                        )
                        .unwrap_or_else(|| key.clone());
                        entries.push(SaveModEntry {
                            reference,
                            name: json_first_string(inner, &["name", "title", "displayName"]),
                            version: json_first_string(inner, &["version", "modVersion"]),
                        });
                    }
                    _ => return None,
                }
            }
            Some(entries)
        }
        Value::String(text) if !text.trim().is_empty() => Some(vec![simple_mod_entry(text)]),
        _ => None,
    }
}

fn simple_mod_entry(reference: &str) -> SaveModEntry {
    SaveModEntry {
        reference: reference.trim().to_string(),
        name: None,
        version: None,
    }
}

fn json_first_string(object: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(text) = object.get(*key).and_then(Value::as_str) {
            let text = text.trim();
            if !text.is_empty() {
                return Some(text.to_string());
            }
        }
    }
    None
}

fn parse_save_summary(
    path: &Path,
    container: SaveContainerKind,
    size_bytes: u64,
    modified: String,
) -> SaveSummary {
    let parsed = match container {
        SaveContainerKind::TextMeta => parse_text_container(path),
        SaveContainerKind::BinaryToken => parse_binary_container(path),
        SaveContainerKind::ZipMeta => parse_zip_meta(path),
        SaveContainerKind::Colossal => parse_colossal(path),
    };
    match parsed {
        Ok(mut summary) => {
            summary.path = path.to_path_buf();
            summary.file_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("save")
                .to_string();
            summary.size_bytes = size_bytes;
            summary.modified = modified;
            summary.container = container;
            summary
        }
        Err(reason) => SaveSummary::fallback(path, container, size_bytes, modified, reason),
    }
}

fn parsed_summary(
    container: SaveContainerKind,
    save_name: Option<String>,
    date: Option<String>,
    version: Option<String>,
    player: Option<String>,
    country: Option<String>,
    ironman: bool,
) -> Result<SaveSummary, String> {
    let has_metadata = version.is_some()
        || date.is_some()
        || save_name.is_some()
        || player.is_some()
        || country.is_some();
    if !has_metadata {
        return Err("元数据中没有可展示字段".to_string());
    }
    Ok(SaveSummary {
        path: std::path::PathBuf::new(),
        file_name: String::new(),
        size_bytes: 0,
        modified: String::new(),
        container,
        parse_state: "ok".to_string(),
        degrade_reason: None,
        save_name: save_name.unwrap_or_default(),
        in_game_date: date.unwrap_or_default(),
        version: version.unwrap_or_default(),
        player: player.unwrap_or_default(),
        country: country.unwrap_or_default(),
        ironman,
    })
}

pub(super) fn read_prefix(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|error| format!("读取存档失败: {error}"))?;
    let mut bytes = Vec::new();
    file.take(limit as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("读取存档头失败: {error}"))?;
    Ok(bytes)
}

pub(super) fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)
}

pub(super) fn sav0_body_start(prefix: &[u8]) -> Result<usize, String> {
    if !prefix.starts_with(b"SAV0") {
        return Err("缺少 SAV0 头".to_string());
    }
    let newline = prefix
        .iter()
        .position(|byte| *byte == b'\n')
        .ok_or_else(|| "SAV0 头缺少换行".to_string())?;
    Ok(newline + 1)
}

fn parse_text_container(path: &Path) -> Result<SaveSummary, String> {
    let prefix = read_prefix(path, MAX_HEADER_BYTES)?;
    let body_start = sav0_body_start(&prefix)?;
    if body_start >= prefix.len() {
        return Err("SAV0 头后没有元数据".to_string());
    }
    let body_preview = String::from_utf8_lossy(&prefix[body_start..]);
    let has_nul = prefix[body_start..].contains(&0);
    let looks_text = body_preview.contains("meta_data")
        || body_preview
            .trim_start_matches([' ', '\t', '\r', '\n', '\u{feff}'])
            .starts_with("version")
        || body_preview
            .trim_start_matches([' ', '\t', '\r', '\n', '\u{feff}'])
            .starts_with("meta_date");
    if has_nul || !looks_text {
        return parse_binary_payload(path, &prefix, body_start, SaveContainerKind::TextMeta);
    }
    let bytes = read_prefix(path, MAX_HEADER_BYTES + MAX_TEXT_META_BYTES)?;
    let text =
        String::from_utf8_lossy(strip_bom(&bytes[body_start.min(bytes.len())..])).into_owned();
    let values = collect_meta_data_assignments(&text);
    if values.is_empty() {
        return parse_binary_payload(path, &bytes, body_start, SaveContainerKind::TextMeta);
    }
    let stem = path
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("save");
    let version = first_value(&values, &["version"]);
    let date = first_value(&values, &["meta_date", "date"]);
    let player = first_value(&values, &["meta_player_name", "player_name", "player"]);
    let meta_name = first_value(
        &values,
        &[
            "meta_title_name",
            "meta_save_name",
            "save_name",
            "name",
            "title",
        ],
    );
    let country = first_value(
        &values,
        &[
            "meta_country",
            "meta_player_country",
            "player_country",
            "country",
        ],
    );
    let ironman = first_value(&values, &["ironman"])
        .map(|value| is_truthy(&value))
        .unwrap_or(false);
    let (fallback_name, fallback_date) = split_filename_date(stem);
    parsed_summary(
        SaveContainerKind::TextMeta,
        Some(meta_name.unwrap_or_else(|| fallback_name.to_string())),
        date.or(fallback_date),
        version,
        player,
        country,
        ironman,
    )
}

fn parse_binary_container(path: &Path) -> Result<SaveSummary, String> {
    let prefix = read_prefix(path, MAX_HEADER_BYTES)?;
    let body_start = sav0_body_start(&prefix)?;
    parse_binary_payload(path, &prefix, body_start, SaveContainerKind::BinaryToken)
}

fn parse_binary_payload(
    path: &Path,
    prefix: &[u8],
    body_start: usize,
    container: SaveContainerKind,
) -> Result<SaveSummary, String> {
    let stem = path
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("save");

    // Victoria 3 named saves are SAV0 + ZIP, while autosaves may be raw
    // Jomini token streams. Both carry metadata in the same token format.
    let meta_bytes = if prefix.get(body_start..body_start + 4) == Some(b"PK\x03\x04") {
        match zip::read_zip_entry(
            path,
            body_start as u64,
            |name| is_meta_entry(name),
            MAX_ZIP_META_BYTES,
        ) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => prefix[body_start..].to_vec(),
            Err(_) => prefix[body_start..].to_vec(),
        }
    } else {
        prefix[body_start..].to_vec()
    };
    let strings = read_top_level_strings(&meta_bytes, 0, MAX_ZIP_META_BYTES);
    let values = if strings.is_empty() {
        collect_top_level_assignments(&String::from_utf8_lossy(strip_bom(&meta_bytes)))
    } else {
        HashMap::new()
    };
    let version = strings
        .iter()
        .find(|value| is_version_like(value))
        .cloned()
        .or_else(|| first_value(&values, &["version"]));

    let mut date = None;
    let mut name = None;
    let mut date_raw = None;
    for value in &strings {
        if let Some((parsed_date, parsed_name)) = parse_date_with_name(value) {
            date = Some(parsed_date);
            name = parsed_name;
            date_raw = Some(value.clone());
            break;
        }
    }
    if date.is_none() {
        if let Some(value) = strings.iter().find(|value| looks_like_game_date(value)) {
            date = Some(parse_simple_date(value).unwrap_or_else(|| value.trim().to_string()));
            date_raw = Some(value.clone());
        }
    }
    let mut player_raw = None;
    let mut player = None;
    for value in &strings {
        if looks_like_game_date(value) {
            continue;
        }
        if let Some(marker) = value.find(" #") {
            if marker > 0 {
                player_raw = Some(value.clone());
                player = Some(value[..marker].trim().to_string());
                break;
            }
        }
    }
    let mut country = None;
    let is_ck3 = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("ck3"))
        .unwrap_or(false);
    if is_ck3 {
        let mut displayed = Vec::new();
        for value in &strings {
            if Some(value) == version.as_ref()
                || Some(value) == date_raw.as_ref()
                || looks_like_game_date(value)
                || value.contains(['=', '{', '}', '\n', '\r'])
                || value.trim().is_empty()
            {
                continue;
            }
            if value.chars().any(|ch| ch as u32 > 127) {
                displayed.push(value.clone());
            }
        }
        if !displayed.is_empty() {
            player = Some(displayed[0].clone());
        }
        if displayed.len() >= 2 {
            name = Some(displayed[1].clone());
        }
    } else {
        for value in &strings {
            if looks_like_game_date(value)
                || value == version.as_deref().unwrap_or("")
                || Some(value) == date_raw.as_ref()
                || Some(value) == player_raw.as_ref()
            {
                continue;
            }
            if !value.is_empty()
                && value.chars().count() <= 64
                && !value.contains(['=', '{', '}', '\n', '\r'])
                && value.chars().any(|ch| ch as u32 > 127)
            {
                country = Some(value.clone());
                break;
            }
        }
    }

    let (fallback_name, fallback_date) = split_filename_date(stem);
    if date.is_none() {
        date = fallback_date;
    }
    let save_name = name
        .or_else(|| player.clone())
        .unwrap_or_else(|| fallback_name.to_string());
    parsed_summary(
        container,
        Some(save_name),
        date.or_else(|| first_value(&values, &["date", "game_date"])),
        version,
        player.or_else(|| first_value(&values, &["player", "player_name"])),
        country.or_else(|| first_value(&values, &["country", "player_country"])),
        first_value(&values, &["ironman"])
            .map(|value| is_truthy(&value))
            .unwrap_or(false),
    )
}

fn parse_zip_meta(path: &Path) -> Result<SaveSummary, String> {
    let bytes = zip::read_zip_entry(path, 0, is_meta_entry, MAX_ZIP_META_BYTES)?
        .ok_or_else(|| "ZIP 中没有 meta/metadata 条目".to_string())?;
    let text = String::from_utf8_lossy(strip_bom(&bytes)).into_owned();
    let values = collect_top_level_assignments(&text);
    let stem = path
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("save");
    let version = first_value(&values, &["version"]);
    let date = first_value(&values, &["date", "game_date"]);
    let meta_name = first_value(&values, &["name", "save_name", "title"]);
    let player = first_value(&values, &["player_name", "player"]);
    let country = first_value(&values, &["country", "player_country"]);
    let ironman = first_value(&values, &["ironman"])
        .map(|value| is_truthy(&value))
        .unwrap_or(false);
    let (fallback_name, fallback_date) = split_filename_date(stem);
    parsed_summary(
        SaveContainerKind::ZipMeta,
        Some(meta_name.unwrap_or_else(|| fallback_name.to_string())),
        date.or(fallback_date),
        version,
        player,
        country,
        ironman,
    )
}

fn parse_colossal(path: &Path) -> Result<SaveSummary, String> {
    let bytes = zip::read_zip_entry(path, 0, is_colossal_meta_entry, MAX_ZIP_META_BYTES)?
        .ok_or_else(|| "CS2 存档中没有 SaveGameMetadata 条目".to_string())?;
    let bytes = strip_bom(&bytes);
    let root: Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("SaveGameMetadata JSON 无效: {error}"))?;
    if !root.is_object() {
        return Err("SaveGameMetadata 不是 JSON 对象".to_string());
    }
    let save_name = json_string(
        &root,
        &["cityName", "saveName", "name", "city_name", "save_name"],
    );
    let version = json_scalar_string(&root, &["version", "gameVersion", "game_version"]);
    let player = json_string(&root, &["playerName", "player_name"]);
    let country = json_string(&root, &["country", "player_country"]).or_else(|| save_name.clone());
    let ironman = json_bool(&root, "ironman");
    let date =
        json_string(&root, &["date", "gameDate", "game_date"]).or_else(|| simulation_date(&root));
    parsed_summary(
        SaveContainerKind::Colossal,
        save_name,
        date,
        version,
        player,
        country,
        ironman,
    )
}

fn json_string(root: &Value, names: &[&str]) -> Option<String> {
    for name in names {
        let Some(value) = root.get(*name) else {
            continue;
        };
        match value {
            Value::String(text) if !text.trim().is_empty() => return Some(text.trim().to_string()),
            Value::Number(number) => return Some(number.to_string()),
            _ => {}
        }
    }
    None
}

fn json_scalar_string(root: &Value, names: &[&str]) -> Option<String> {
    json_string(root, names)
}

fn json_bool(root: &Value, name: &str) -> bool {
    match root.get(name) {
        Some(Value::Bool(value)) => *value,
        Some(Value::String(value)) => is_truthy(value),
        Some(Value::Number(value)) => value.as_i64().map(|number| number != 0).unwrap_or(false),
        _ => false,
    }
}

fn simulation_date(root: &Value) -> Option<String> {
    let date = root.get("simulationDate")?.as_object()?;
    let year = date.get("year")?.as_i64()?;
    let month = date.get("month")?.as_i64()?;
    match date.get("day").and_then(Value::as_i64) {
        Some(day) => Some(format!("{year:04}.{month:02}.{day:02}")),
        None => Some(format!("{year:04}.{month:02}")),
    }
}

fn is_meta_entry(name: &str) -> bool {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase();
    base == "meta" || base == "metadata"
}

fn is_colossal_meta_entry(name: &str) -> bool {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase();
    base.ends_with(".savegamemetadata") || base == "metadata" || base == "meta"
}

fn first_value(values: &HashMap<String, String>, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(value) = values
            .iter()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
            .map(|(_, value)| value)
        {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn is_truthy(value: &str) -> bool {
    matches!(
        value.trim().trim_matches('"').to_ascii_lowercase().as_str(),
        "yes" | "true" | "1" | "on"
    )
}

fn strip_comment(line: &str) -> String {
    let mut output = String::with_capacity(line.len());
    let mut in_quote = false;
    let mut escaped = false;
    for ch in line.chars() {
        if escaped {
            output.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quote => {
                output.push(ch);
                escaped = true;
            }
            '"' => {
                in_quote = !in_quote;
                output.push(ch);
            }
            '#' if !in_quote => break,
            _ => output.push(ch),
        }
    }
    output
}

fn brace_delta(line: &str) -> i32 {
    let mut delta = 0i32;
    let mut in_quote = false;
    let mut escaped = false;
    for ch in line.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quote => escaped = true,
            '"' => in_quote = !in_quote,
            '{' if !in_quote => delta += 1,
            '}' if !in_quote => delta -= 1,
            _ => {}
        }
    }
    delta
}

fn parse_assignment(line: &str) -> Option<(String, String)> {
    let text = line.trim();
    if text.is_empty() || text.starts_with('{') || text.starts_with('}') || text.starts_with('#') {
        return None;
    }
    let equals = text.find('=')?;
    let key = text[..equals].trim();
    if key.is_empty()
        || !key
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
    {
        return None;
    }
    let raw_value = text[equals + 1..].trim();
    let value = parse_scalar(raw_value);
    Some((key.to_string(), value))
}

fn parse_scalar(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix('"') {
        let mut output = String::new();
        let mut escaped = false;
        for ch in rest.chars() {
            if escaped {
                output.push(match ch {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    '"' => '"',
                    '\\' => '\\',
                    other => other,
                });
                escaped = false;
                continue;
            }
            match ch {
                '\\' => escaped = true,
                '"' => break,
                other => output.push(other),
            }
        }
        return output.trim().to_string();
    }
    raw.split('#').next().unwrap_or(raw).trim().to_string()
}

pub(super) fn collect_meta_data_assignments(text: &str) -> HashMap<String, String> {
    let mut values = HashMap::new();
    let mut depth = 0i32;
    let mut in_meta = false;
    let mut target_depth = 0i32;
    for raw_line in text.lines() {
        let cleaned = strip_comment(raw_line);
        let trimmed = cleaned.trim();
        if !in_meta {
            if line_starts_with_key(trimmed, "meta_data") && cleaned.contains('{') {
                in_meta = true;
                target_depth = depth + 1;
            } else {
                depth += brace_delta(&cleaned);
                continue;
            }
        }
        if depth == target_depth {
            if let Some((key, value)) = parse_assignment(trimmed) {
                values.entry(key).or_insert(value);
            }
        }
        depth += brace_delta(&cleaned);
        if in_meta && depth < target_depth {
            break;
        }
    }
    values
}

fn collect_top_level_assignments(text: &str) -> HashMap<String, String> {
    let mut values = HashMap::new();
    let mut depth = 0i32;
    for raw_line in text.lines() {
        let cleaned = strip_comment(raw_line);
        if depth == 0 {
            if let Some((key, value)) = parse_assignment(&cleaned) {
                values.entry(key).or_insert(value);
            }
        }
        depth += brace_delta(&cleaned);
    }
    values
}

/// The `meta_data` or `meta` block of a text save, braces included.
pub(super) fn meta_section(text: &str) -> Option<&str> {
    for key in ["meta_data", "meta"] {
        if let Some((open, close)) = find_text_block_range(text, key) {
            return text.get(open..=close);
        }
    }
    None
}

pub(super) fn find_text_block_values(text: &str, key: &str) -> Option<Vec<String>> {
    let (open, close) = find_text_block_range(text, key)?;
    Some(collect_block_strings(text, open, close))
}

fn find_text_block_range(text: &str, key: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => {
                let (_, next) = read_quoted(text, index);
                index = next.max(index + 1);
            }
            b'#' => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            _ => {
                if key_at(bytes, index, key) {
                    let mut cursor = index + key.len();
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    if bytes.get(cursor) == Some(&b'=') {
                        cursor += 1;
                        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                            cursor += 1;
                        }
                    }
                    if bytes.get(cursor) == Some(&b'{') {
                        if let Some(close) = text_block_end(text, cursor) {
                            return Some((cursor, close));
                        }
                    }
                }
                index += 1;
            }
        }
    }
    None
}

fn text_block_end(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = open;
    let mut depth = 0i32;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => {
                let (_, next) = read_quoted(text, index);
                index = next.max(index + 1);
            }
            b'#' => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
    None
}

fn collect_block_strings(text: &str, open: usize, close: usize) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut values = Vec::new();
    let mut index = open;
    let mut depth = 0i32;
    while index < close && index < bytes.len() {
        match bytes[index] {
            b'"' => {
                let (value, next) = read_quoted(text, index);
                if depth == 1 {
                    values.push(value);
                }
                index = next.max(index + 1);
            }
            b'#' => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth -= 1;
                index += 1;
            }
            _ => index += 1,
        }
    }
    values
}

fn key_at(bytes: &[u8], index: usize, key: &str) -> bool {
    if !bytes[index..].starts_with(key.as_bytes()) {
        return false;
    }
    let before = index.checked_sub(1).and_then(|i| bytes.get(i)).copied();
    let after = bytes.get(index + key.len()).copied();
    let boundary = |value: Option<u8>| {
        value
            .map(|byte| !(byte.is_ascii_alphanumeric() || byte == b'_'))
            .unwrap_or(true)
    };
    boundary(before) && boundary(after)
}

/// Read one quoted string and return it with the index just past its closing
/// quote. An unterminated string consumes the rest of the text.
fn read_quoted(text: &str, quote: usize) -> (String, usize) {
    let mut output = String::new();
    let mut escaped = false;
    for (offset, ch) in text[quote + 1..].char_indices() {
        let index = quote + 1 + offset;
        if escaped {
            output.push(match ch {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                '"' => '"',
                '\\' => '\\',
                other => other,
            });
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' => return (output, index + 1),
            other => output.push(other),
        }
    }
    (output, text.len())
}

fn line_starts_with_key(line: &str, key: &str) -> bool {
    let Some(rest) = line.strip_prefix(key) else {
        return false;
    };
    rest.trim_start().starts_with('=')
}

fn read_top_level_strings(data: &[u8], start: usize, max_bytes: usize) -> Vec<String> {
    let end = data.len().min(start.saturating_add(max_bytes));
    let data = &data[..end];
    let mut strings = Vec::new();
    let mut position = start;
    let mut depth = 0i32;
    while position + 2 <= data.len() {
        let token = u16::from_le_bytes([data[position], data[position + 1]]);
        position += 2;
        match token {
            0x0003 => {
                depth += 1;
                continue;
            }
            0x0004 => {
                depth -= 1;
                if depth <= 0 {
                    break;
                }
                continue;
            }
            0x0001 | 0x0d42 => continue,
            0x000f | 0x0017 | 0x0d5e => {
                if position + 2 > data.len() {
                    break;
                }
                let length = u16::from_le_bytes([data[position], data[position + 1]]) as usize;
                position += 2;
                if position + length > data.len() {
                    break;
                }
                if depth == 1 && length > 0 {
                    let raw = String::from_utf8_lossy(&data[position..position + length]);
                    strings.push(raw.into_owned());
                }
                position += length;
                continue;
            }
            _ => {
                let payload = match token {
                    0x000c | 0x000d | 0x0014 => 4,
                    0x000e => 1,
                    0x0167 | 0x029c | 0x0317 => 8,
                    0x0d3e | 0x0d44 | 0x0d5b => 2,
                    0x0d3f | 0x0d46 | 0x0d5d => 4,
                    0x0d40 | 0x0d43 | 0x0d5a => 1,
                    0x0d41 | 0x0d45 | 0x0d5c => 3,
                    0x0d47..=0x0d55 => {
                        let offset = token - 0x0d47;
                        if offset <= 7 {
                            offset as usize
                        } else {
                            (offset - 7) as usize
                        }
                    }
                    _ => 0,
                };
                if payload > 0 {
                    if position + payload > data.len() {
                        break;
                    }
                    position += payload;
                }
            }
        }
    }
    strings
}

/// Collect the strings inside the first `key = { ... }` table of a Jomini
/// token stream. Returns whether the key was present, so an empty block can be
/// told apart from a missing one.
pub(super) fn read_key_block_strings(data: &[u8], key: &str) -> (bool, Vec<String>) {
    let mut position = 0;
    let mut depth = 0i32;
    let mut pending: Option<String> = None;
    let mut found = false;
    let mut collecting = false;
    let mut values = Vec::new();
    while position + 2 <= data.len() {
        let token = u16::from_le_bytes([data[position], data[position + 1]]);
        position += 2;
        match token {
            0x0003 => {
                depth += 1;
                if depth == 2 && pending.as_deref() == Some("gamestate") {
                    break;
                }
                if pending.as_deref() == Some(key) {
                    found = true;
                    collecting = true;
                }
                pending = None;
                continue;
            }
            0x0004 => {
                depth -= 1;
                pending = None;
                if collecting && depth <= 1 {
                    collecting = false;
                    break;
                }
                continue;
            }
            0x0001 | 0x0d42 => continue,
            0x000f | 0x0017 | 0x0d5e => {
                if position + 2 > data.len() {
                    break;
                }
                let length =
                    u16::from_le_bytes([data[position], data[position + 1]]) as usize;
                position += 2;
                if position + length > data.len() {
                    break;
                }
                let raw =
                    String::from_utf8_lossy(&data[position..position + length]).into_owned();
                position += length;
                if depth == 1 {
                    pending = Some(raw);
                } else if collecting && depth == 2 {
                    values.push(raw);
                }
                continue;
            }
            _ => {
                let payload = match token {
                    0x000c | 0x000d | 0x0014 => 4,
                    0x000e => 1,
                    0x0167 | 0x029c | 0x0317 => 8,
                    0x0d3e | 0x0d44 | 0x0d5b => 2,
                    0x0d3f | 0x0d46 | 0x0d5d => 4,
                    0x0d40 | 0x0d43 | 0x0d5a => 1,
                    0x0d41 | 0x0d45 | 0x0d5c => 3,
                    0x0d47..=0x0d55 => {
                        let offset = token - 0x0d47;
                        if offset <= 7 {
                            offset as usize
                        } else {
                            (offset - 7) as usize
                        }
                    }
                    _ => 0,
                };
                if payload > 0 {
                    if position + payload > data.len() {
                        break;
                    }
                    position += payload;
                }
            }
        }
    }
    (found, values)
}

/// Read the scalar string value of the first top-level `key=...` assignment in
/// a Jomini token stream.
pub(super) fn read_key_scalar_string(data: &[u8], key: &str) -> Option<String> {
    let mut position = 0;
    let mut depth = 0i32;
    let mut waiting_for_value = false;
    let mut pending_key: Option<String> = None;
    while position + 2 <= data.len() {
        let token = u16::from_le_bytes([data[position], data[position + 1]]);
        position += 2;
        match token {
            0x0003 => {
                depth += 1;
                if depth == 2 && pending_key.as_deref() == Some("gamestate") {
                    break;
                }
                waiting_for_value = false;
                pending_key = None;
                continue;
            }
            0x0004 => {
                depth -= 1;
                waiting_for_value = false;
                pending_key = None;
                continue;
            }
            0x0001 | 0x0d42 => continue,
            0x000f | 0x0017 | 0x0d5e => {
                if position + 2 > data.len() {
                    break;
                }
                let length =
                    u16::from_le_bytes([data[position], data[position + 1]]) as usize;
                position += 2;
                if position + length > data.len() {
                    break;
                }
                let raw =
                    String::from_utf8_lossy(&data[position..position + length]).into_owned();
                position += length;
                if depth == 1 {
                    if waiting_for_value {
                        return Some(raw);
                    }
                    pending_key = Some(raw.clone());
                    if raw.eq_ignore_ascii_case(key) {
                        waiting_for_value = true;
                    }
                }
                continue;
            }
            _ => {
                let payload = match token {
                    0x000c | 0x000d | 0x0014 => 4,
                    0x000e => 1,
                    0x0167 | 0x029c | 0x0317 => 8,
                    0x0d3e | 0x0d44 | 0x0d5b => 2,
                    0x0d3f | 0x0d46 | 0x0d5d => 4,
                    0x0d40 | 0x0d43 | 0x0d5a => 1,
                    0x0d41 | 0x0d45 | 0x0d5c => 3,
                    0x0d47..=0x0d55 => {
                        let offset = token - 0x0d47;
                        if offset <= 7 {
                            offset as usize
                        } else {
                            (offset - 7) as usize
                        }
                    }
                    _ => 0,
                };
                if payload > 0 {
                    if position + payload > data.len() {
                        break;
                    }
                    position += payload;
                }
                if depth == 1 {
                    waiting_for_value = false;
                    pending_key = None;
                }
            }
        }
    }
    None
}

fn is_version_like(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.len() < 3 || trimmed.len() > 40 || !trimmed.contains('.') {
        return false;
    }
    let mut dots = 0;
    let mut digits = 0;
    for ch in trimmed.chars() {
        if ch.is_ascii_digit() {
            digits += 1;
        } else if ch == '.' {
            dots += 1;
        } else if ch.is_ascii_alphabetic() || matches!(ch, '-' | '_') {
            if digits == 0 {
                return false;
            }
        } else {
            return false;
        }
    }
    dots >= 1 && digits >= 2
}

fn parse_date_prefix(value: &str) -> Option<(String, &str)> {
    let trimmed = value.trim();
    let mut parts = trimmed.split('.');
    let year = parts.next()?;
    let month = parts.next()?;
    let after_month = parts.next()?;
    if year.len() != 4 || !year.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let (day_raw, remainder) = {
        let digit_count = after_month
            .chars()
            .take_while(|ch| ch.is_ascii_digit())
            .count();
        if digit_count == 0 {
            return None;
        }
        (
            after_month[..digit_count].to_string(),
            &after_month[digit_count..],
        )
    };
    let month_num: u32 = month.parse().ok()?;
    let day_num: u32 = day_raw.parse().ok()?;
    if !(1..=12).contains(&month_num) || !(1..=31).contains(&day_num) {
        return None;
    }
    Some((format!("{year}.{month_num:02}.{day_num:02}"), remainder))
}

fn parse_date_with_name(value: &str) -> Option<(String, Option<String>)> {
    let trimmed = value.trim();
    let (date, remainder) = parse_date_prefix(trimmed)?;
    let rest = remainder.trim();
    let name = rest
        .strip_prefix('#')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    if rest.is_empty() || name.is_some() {
        Some((date, name))
    } else {
        None
    }
}

fn looks_like_game_date(value: &str) -> bool {
    parse_date_prefix(value).is_some()
}

fn parse_simple_date(value: &str) -> Option<String> {
    parse_date_prefix(value).map(|(date, _)| date)
}

fn split_filename_date(stem: &str) -> (&str, Option<String>) {
    let bytes = stem.as_bytes();
    if bytes.len() >= 10 {
        for start in (0..=bytes.len() - 10).rev() {
            if !stem.is_char_boundary(start) || !stem.is_char_boundary(start + 10) {
                continue;
            }
            let candidate = &stem[start..start + 10];
            let separator = match candidate.as_bytes().get(4) {
                Some(b'_' | b'.' | b'-') => true,
                _ => false,
            };
            let separator2 = match candidate.as_bytes().get(7) {
                Some(b'_' | b'.' | b'-') => true,
                _ => false,
            };
            if !separator || !separator2 {
                continue;
            }
            let year = &candidate[0..4];
            let month = &candidate[5..7];
            let day = &candidate[8..10];
            if [year, month, day]
                .iter()
                .all(|part| part.chars().all(|ch| ch.is_ascii_digit()))
            {
                let Some(month_num) = month.parse::<u32>().ok() else {
                    continue;
                };
                let Some(day_num) = day.parse::<u32>().ok() else {
                    continue;
                };
                if !(1..=12).contains(&month_num) || !(1..=31).contains(&day_num) {
                    continue;
                }
                let base = stem[..start].trim_end_matches(['_', '-', '.', ' ']);
                return (
                    if base.is_empty() { stem } else { base },
                    Some(format!("{year}.{month_num:02}.{day_num:02}")),
                );
            }
        }
    }
    (stem, None)
}

/// Read a small header for format sniffing when the caller has no extension hint.
pub fn sniff_container(path: &Path) -> AppResult<SaveContainerKind> {
    let mut file = File::open(path).map_err(|error| AppError::path(path, error))?;
    let mut prefix = [0u8; 64];
    let read = file
        .read(&mut prefix)
        .map_err(|error| AppError::path(path, error))?;
    let preview = &prefix[..read];
    if preview.starts_with(b"SAV0") {
        let body = &preview[sav0_body_start(preview).unwrap_or(read)..];
        if body.starts_with(b"PK\x03\x04") {
            return Ok(SaveContainerKind::BinaryToken);
        }
        return Ok(
            if path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.eq_ignore_ascii_case("ck3"))
                .unwrap_or(false)
            {
                SaveContainerKind::TextMeta
            } else {
                SaveContainerKind::BinaryToken
            },
        );
    }
    if preview.starts_with(b"PK\x03\x04") {
        return Ok(
            if path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.eq_ignore_ascii_case("cok"))
                .unwrap_or(false)
            {
                SaveContainerKind::Colossal
            } else {
                SaveContainerKind::ZipMeta
            },
        );
    }
    Err(AppError::new(
        ErrorKind::InvalidData,
        format!("无法识别存档格式: {}", path.display()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ck3_meta_block_and_ignores_nested_values() {
        let text = r#"
meta_data={
    save_game_version=19
    version="1.21.0.3"
    meta_date=867.1.1
    meta_player_name="酋长君士坦斯"
    meta_title_name="德斯蒙德伯国"
    meta_country="德斯蒙德"
    nested={
        version="wrong"
        country="wrong"
    }
    ironman=yes
}
gamestate={
    version="also_wrong"
}
"#;
        let values = collect_meta_data_assignments(text);
        assert_eq!(first_value(&values, &["version"]).unwrap(), "1.21.0.3");
        assert_eq!(first_value(&values, &["meta_date"]).unwrap(), "867.1.1");
        assert_eq!(
            first_value(&values, &["meta_player_name"]).unwrap(),
            "酋长君士坦斯"
        );
        assert_eq!(first_value(&values, &["meta_country"]).unwrap(), "德斯蒙德");
    }

    #[test]
    fn date_helpers_handle_common_save_names() {
        assert_eq!(
            split_filename_date("浡泥_1855_09_30"),
            ("浡泥", Some("1855.09.30".to_string()))
        );
        assert_eq!(
            split_filename_date("autosave_2217.07.01"),
            ("autosave", Some("2217.07.01".to_string()))
        );
        let (date, name) = parse_date_with_name("1855.09.30 #My Realm").unwrap();
        assert_eq!(date, "1855.09.30");
        assert_eq!(name.as_deref(), Some("My Realm"));
    }
}
