//! Descriptor family rules, creation templates, and preservation-aware edits.

use super::zip::crc32;
use crate::contracts::{AppError, AppResult, ErrorKind, GameInstallation};
use crate::steam;
use serde_json::{Map, Value};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModDescriptorFamily {
    Legacy,
    Metadata,
    Unsupported,
}

impl ModDescriptorFamily {
    pub fn can_create(self) -> bool {
        self != Self::Unsupported
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Legacy => "传统 .mod + descriptor.mod",
            Self::Metadata => "V3/EU5 .metadata/metadata.json",
            Self::Unsupported => "当前游戏不支持本地 Mod 描述符",
        }
    }
}

pub fn family_for_game(game: &GameInstallation) -> ModDescriptorFamily {
    let id = steam::canonical_game_id(if game.id.trim().is_empty() {
        &game.raw_game_id
    } else {
        &game.id
    });
    match id.as_str() {
        "ck3" | "stellaris" | "eu4" | "hoi4" | "imperator_rome" => ModDescriptorFamily::Legacy,
        "victoria3" | "eu5" => ModDescriptorFamily::Metadata,
        _ => ModDescriptorFamily::Unsupported,
    }
}

pub fn validate_folder_name(folder_name: &str) -> AppResult<()> {
    let bytes = folder_name.as_bytes();
    let valid_pattern = !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'.' | b'_' | b'-'))
        && !folder_name.ends_with('.')
        && !folder_name.contains("..");
    let reserved = is_windows_reserved(folder_name);
    if !valid_pattern || reserved {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!(
                "无效 Mod 目录名 '{folder_name}'：须为 1-64 位 ASCII 字母/数字开头，仅含字母、数字、点、下划线、连字符"
            ),
        ));
    }
    Ok(())
}

pub fn validate_safe_component(name: &str) -> AppResult<()> {
    if name.trim().is_empty()
        || name.len() > 128
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || name.contains('\0')
        || name.ends_with('.')
        || name.ends_with(' ')
        || name.chars().any(char::is_control)
        || is_windows_reserved(name)
    {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!("无效 Mod 目录组件 '{name}'"),
        ));
    }
    Ok(())
}

/// Resolve a new draft directory, rejecting overwrite and case-only
/// collisions (Windows is case insensitive even when the test disk is not).
pub fn new_folder_target(parent: &Path, folder_name: &str) -> AppResult<PathBuf> {
    validate_folder_name(folder_name)?;
    let target = parent.join(folder_name);
    let conflict = || {
        AppError::new(
            ErrorKind::Conflict,
            format!("Mod 目录已存在: {}", target.display()),
        )
    };
    if target.exists() {
        return Err(conflict());
    }
    if let Ok(entries) = fs::read_dir(parent) {
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(folder_name)
            {
                return Err(conflict());
            }
        }
    }
    Ok(target)
}

/// Windows device names are reserved with or without an extension.
pub fn is_windows_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// ASCII folder slug derived from a display name.
///
/// The display name keeps its Unicode. The folder only gets ASCII letters,
/// digits and single underscores. A name with no ASCII letters (Chinese, for
/// example) falls back to `mod_` plus a short stable hash, since no pinyin
/// table is bundled. Mixed names keep a readable ASCII prefix and append a
/// stable hash whenever non-ASCII characters were dropped, so `Mod 中文`
/// and `中文 名称` can never collapse onto the same on-disk directory.
pub fn folder_slug(name: &str) -> String {
    let trimmed = name.trim();
    let mut slug = String::new();
    let mut had_non_ascii = false;
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() {
            if slug.len() < 40 {
                slug.push(ch.to_ascii_lowercase());
            }
        } else {
            if !ch.is_ascii() {
                had_non_ascii = true;
            }
            if !slug.ends_with('_') && slug.len() < 40 {
                slug.push('_');
            }
        }
    }
    let slug = slug.trim_matches('_');
    if slug.is_empty() && !had_non_ascii {
        return hashed_folder_slug("mod", trimmed);
    }
    if !had_non_ascii {
        let slug = slug.to_string();
        if slug.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            return format!("mod_{slug}");
        }
        return slug;
    }
    let prefix = if slug.is_empty() {
        "mod".to_string()
    } else if slug.as_bytes()[0].is_ascii_digit() {
        format!("mod_{slug}")
    } else {
        slug.to_string()
    };
    hashed_folder_slug(&prefix, trimmed)
}

fn hashed_folder_slug(prefix: &str, raw: &str) -> String {
    use sha2::{Digest as _, Sha256};
    let digest = Sha256::digest(raw.as_bytes());
    let hex = format!("{digest:x}");
    let hash = &hex[..8];
    let keep = 64usize
        .saturating_sub(hash.len() + 1)
        .min(prefix.len());
    let mut base = prefix[..keep]
        .trim_end_matches(|ch| ch == '_' || ch == '-')
        .to_string();
    if base.is_empty() {
        base = "mod".to_string();
    }
    let candidate = if is_windows_reserved(&format!("{base}_{hash}")) {
        format!("mod_{hash}")
    } else {
        format!("{base}_{hash}")
    };
    if validate_folder_name(&candidate).is_ok() {
        candidate
    } else {
        format!("mod_{hash}")
    }
}

pub fn absolute_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

pub fn clean_tags(tags: &[String]) -> Vec<String> {
    let mut cleaned = Vec::new();
    for tag in tags {
        let trimmed = tag.trim();
        if !trimmed.is_empty()
            && !cleaned
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(trimmed))
        {
            cleaned.push(trimmed.to_string());
            if cleaned.len() == 16 {
                break;
            }
        }
    }
    cleaned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_slugs_stay_ascii_and_fall_back_to_a_stable_hash() {
        assert_eq!(folder_slug("My Mod: 2"), "my_mod_2");
        assert_eq!(folder_slug("123"), "mod_123");
        let chinese = folder_slug("中文名称");
        assert!(chinese.starts_with("mod_"));
        assert_eq!(chinese, folder_slug("中文名称"));
        assert!(chinese.is_ascii());
        assert!(validate_folder_name(&chinese).is_ok());
        let left = folder_slug("中文 甲");
        let right = folder_slug("中文 乙");
        assert!(left.is_ascii() && right.is_ascii());
        assert_ne!(left, right);
        assert_ne!(folder_slug("Mod 中文"), folder_slug("Mod"));
        assert_ne!(folder_slug("中文 123"), folder_slug("123"));
        for mixed in ["中文 Test", "Mod 中文", "中文123", "测试-Mod-2", "测试 mod", "中文 CAFÉ"] {
            let slug = folder_slug(mixed);
            assert!(slug.is_ascii(), "{mixed} -> {slug}");
            assert!(validate_folder_name(&slug).is_ok(), "{mixed} -> {slug}");
            assert_eq!(slug, folder_slug(mixed));
        }
    }

    #[test]
    fn safe_components_reject_traversal_reserved_names_and_trailing_dots() {
        assert!(validate_safe_component("中文目录").is_ok());
        for invalid in ["", ".", "..", "a/b", "a\\b", "CON", "com1.txt", "name.", "name "] {
            assert!(
                validate_safe_component(invalid).is_err(),
                "must reject {invalid:?}"
            );
        }
    }

    #[test]
    fn new_folders_reject_overwrite_and_case_only_collisions() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("pdxnext-folder-{stamp}"));
        fs::create_dir_all(root.join("MyMod")).unwrap();
        assert!(new_folder_target(&root, "mymod").is_err());
        assert!(new_folder_target(&root, "CON").is_err());
        assert_eq!(
            new_folder_target(&root, "Other").unwrap(),
            root.join("Other")
        );
        let _ = fs::remove_dir_all(root);
    }
}

fn quote_legacy(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\r', " ")
        .replace('\n', " ");
    format!("\"{escaped}\"")
}

fn tags_legacy(tags: &[String]) -> String {
    if tags.is_empty() {
        "{}".to_string()
    } else {
        format!(
            "{{{}}}",
            tags.iter()
                .map(|tag| quote_legacy(tag))
                .collect::<Vec<_>>()
                .join(" ")
        )
    }
}

pub fn legacy_common_descriptor(
    name: &str,
    version: &str,
    supported_version: &str,
    tags: &[String],
) -> String {
    format!(
        "version={}\ntags={}\nname={}\npicture=\"{}\"\nsupported_version={}\n",
        quote_legacy(version),
        tags_legacy(tags),
        quote_legacy(name),
        "thumbnail.png",
        quote_legacy(supported_version)
    )
}

pub fn legacy_outer_descriptor(
    name: &str,
    version: &str,
    supported_version: &str,
    tags: &[String],
    target: &Path,
) -> String {
    let path = absolute_path(target).to_string_lossy().replace('\\', "/");
    format!(
        "{}path={}\n",
        legacy_common_descriptor(name, version, supported_version, tags),
        quote_legacy(&path)
    )
}

pub fn metadata_payload(
    name: &str,
    version: &str,
    supported_version: &str,
    tags: &[String],
    description: &str,
) -> Value {
    serde_json::json!({
        "name": name,
        "id": "",
        "version": version,
        "supported_game_version": supported_version,
        "short_description": description,
        "picture": "thumbnail.png",
        "tags": tags,
        "relationships": [],
        "game_custom_data": {
            "multiplayer_synchronized": true
        }
    })
}

pub fn pretty_json(value: &Value) -> AppResult<String> {
    let mut text = serde_json::to_string_pretty(value).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("serialize descriptor JSON: {error}"),
        )
    })?;
    text.push('\n');
    Ok(text)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedLegacyDescriptor {
    pub name: Option<String>,
    pub version: Option<String>,
    pub supported_version: Option<String>,
    pub picture: Option<String>,
    pub tags: Vec<String>,
    pub remote_file_id: Option<String>,
    pub path: Option<String>,
}

pub fn parse_legacy_descriptor(text: &str) -> ParsedLegacyDescriptor {
    let tokens = tokenize_legacy(text);
    let mut parsed = ParsedLegacyDescriptor::default();
    let mut position = 0usize;
    while position < tokens.len() {
        let Tok::Text(key) = &tokens[position] else {
            position += 1;
            continue;
        };
        let key_lower = key.to_ascii_lowercase();
        position += 1;
        if matches!(tokens.get(position), Some(Tok::Eq)) {
            position += 1;
        }
        match tokens.get(position) {
            Some(Tok::Open) => {
                position += 1;
                let start = position;
                let mut depth = 1usize;
                while position < tokens.len() && depth > 0 {
                    match &tokens[position] {
                        Tok::Open => depth += 1,
                        Tok::Close => depth -= 1,
                        _ => {}
                    }
                    position += 1;
                }
                let end = position.saturating_sub(1);
                if key_lower == "tags" {
                    for token in &tokens[start.min(end)..end.min(tokens.len())] {
                        if let Tok::Text(tag) = token {
                            if !tag.trim().is_empty() && !parsed.tags.contains(tag) {
                                parsed.tags.push(tag.clone());
                            }
                        }
                    }
                }
            }
            Some(Tok::Text(value)) => {
                position += 1;
                let cleaned = value.trim();
                if cleaned.is_empty() {
                    continue;
                }
                match key_lower.as_str() {
                    "name" => parsed.name = Some(cleaned.to_string()),
                    "version" => parsed.version = Some(cleaned.to_string()),
                    "supported_version" => parsed.supported_version = Some(cleaned.to_string()),
                    "picture" => parsed.picture = Some(cleaned.to_string()),
                    "remote_file_id" => parsed.remote_file_id = Some(cleaned.to_string()),
                    "path" => parsed.path = Some(cleaned.to_string()),
                    _ => {}
                }
            }
            _ => position += 1,
        }
    }
    parsed
}

pub fn edit_legacy_descriptor(
    text: &str,
    name: &str,
    version: &str,
    supported_version: &str,
    tags: &[String],
) -> String {
    let updates: [(&str, String); 4] = [
        ("name", quote_legacy(name)),
        ("version", quote_legacy(version)),
        ("supported_version", quote_legacy(supported_version)),
        ("tags", tags_legacy(tags)),
    ];
    let ranges = top_level_value_ranges(text);
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut found = std::collections::HashSet::new();
    for (key, replacement) in &updates {
        if let Some((start, end)) = ranges
            .iter()
            .find(|(candidate, _, _)| candidate.eq_ignore_ascii_case(key))
            .map(|(_, start, end)| (*start, *end))
        {
            edits.push((start, end, replacement.clone()));
            found.insert(key.to_ascii_lowercase());
        }
    }
    edits.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    let mut updated = text.to_string();
    for (start, end, replacement) in edits {
        if start <= end && end <= updated.len() {
            updated.replace_range(start..end, &replacement);
        }
    }
    let missing: Vec<(&str, String)> = updates
        .iter()
        .filter(|(key, _)| !found.contains(&key.to_ascii_lowercase()))
        .map(|(key, replacement)| (*key, replacement.clone()))
        .collect();
    if missing.is_empty() {
        return updated;
    }
    let eol = if updated.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut missing_text = missing
        .iter()
        .map(|(key, replacement)| format!("{key}={replacement}{eol}"))
        .collect::<String>();
    if let Some((_, _, name_end)) = top_level_value_ranges(&updated)
        .into_iter()
        .find(|(key, _, _)| key.eq_ignore_ascii_case("name"))
    {
        let insert_at = updated[name_end..]
            .find('\n')
            .map(|offset| name_end + offset + 1)
            .unwrap_or(updated.len());
        if insert_at > 0 && !updated[..insert_at].ends_with('\n') {
            missing_text.insert_str(0, eol);
        }
        updated.insert_str(insert_at, &missing_text);
    } else {
        updated = format!("{missing_text}{updated}");
    }
    updated
}

pub fn edit_metadata_json(
    text: &str,
    name: &str,
    version: &str,
    supported_version: &str,
    tags: &[String],
    description: &str,
) -> AppResult<String> {
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut value: Value = serde_json::from_str(stripped).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("metadata.json 损坏，未写入: {error}"),
        )
    })?;
    let Some(object) = value.as_object_mut() else {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "metadata.json 顶层必须是 JSON 对象，未写入",
        ));
    };
    set_string(object, "name", name);
    set_string(object, "version", version);
    set_string(object, "supported_game_version", supported_version);
    set_string(object, "short_description", description);
    object.insert(
        "tags".to_string(),
        Value::Array(tags.iter().cloned().map(Value::String).collect()),
    );
    pretty_json(&value)
}

pub fn edit_legacy_descriptor_picture(text: &str, picture: &str) -> String {
    let replacement = quote_legacy(picture);
    let ranges = top_level_value_ranges(text);
    if let Some((start, end)) = ranges
        .iter()
        .find(|(key, _, _)| key.eq_ignore_ascii_case("picture"))
        .map(|(_, start, end)| (*start, *end))
    {
        let mut updated = text.to_string();
        if start <= end && end <= updated.len() {
            updated.replace_range(start..end, &replacement);
        }
        return updated;
    }
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let line = format!("picture={replacement}{eol}");
    if let Some((_, _, name_end)) = ranges
        .into_iter()
        .find(|(key, _, _)| key.eq_ignore_ascii_case("name"))
    {
        let insert_at = text[name_end..]
            .find('\n')
            .map(|offset| name_end + offset + 1)
            .unwrap_or(text.len());
        let mut updated = text.to_string();
        let prefix = if insert_at > 0 && !updated[..insert_at].ends_with('\n') {
            eol
        } else {
            ""
        };
        updated.insert_str(insert_at, &format!("{prefix}{line}"));
        return updated;
    }
    format!("{line}{text}")
}

pub fn edit_metadata_json_picture(text: &str, picture: &str) -> AppResult<String> {
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut value: Value = serde_json::from_str(stripped).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("metadata.json 损坏，未写入: {error}"),
        )
    })?;
    let Some(object) = value.as_object_mut() else {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "metadata.json 顶层必须是 JSON 对象，未写入",
        ));
    };
    set_string(object, "picture", picture);
    pretty_json(&value)
}

fn set_string(object: &mut Map<String, Value>, key: &str, value: &str) {
    object.insert(key.to_string(), Value::String(value.to_string()));
}

pub fn placeholder_png(width: u32, height: u32) -> Vec<u8> {
    let width = width.clamp(8, 512);
    let height = height.clamp(8, 512);
    let mut raw = Vec::with_capacity(((width * 3 + 1) * height) as usize);
    for y in 0..height {
        raw.push(0);
        for x in 0..width {
            let fx = x as f32 / width as f32;
            let fy = y as f32 / height as f32;
            let r = (18.0 + 32.0 * fx) as u8;
            let g = (38.0 + 58.0 * fy) as u8;
            let b = (62.0 + 72.0 * (1.0 - fx * 0.5)) as u8;
            raw.extend_from_slice(&[r, g, b]);
        }
    }
    let mut zlib = vec![0x78, 0x01];
    let mut offset = 0usize;
    while offset < raw.len() {
        let chunk_len = (raw.len() - offset).min(65_535);
        let final_block = offset + chunk_len == raw.len();
        zlib.push(if final_block { 0x01 } else { 0x00 });
        let len = chunk_len as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(&raw[offset..offset + chunk_len]);
        offset += chunk_len;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    png_chunk(&mut png, b"IHDR", &ihdr);
    png_chunk(&mut png, b"IDAT", &zlib);
    png_chunk(&mut png, b"IEND", &[]);
    png
}

fn png_chunk(output: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    output.extend_from_slice(&(data.len() as u32).to_be_bytes());
    output.extend_from_slice(kind);
    output.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    output.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for byte in data {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn top_level_value_ranges(text: &str) -> Vec<(String, usize, usize)> {
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    let bom_len = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let mut index = bom_len;
    let mut depth = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'#' {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if byte == b'/' && index + 1 < bytes.len() && bytes[index + 1] == b'/' {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if byte == b'"' {
            index = skip_quoted(bytes, index);
            continue;
        }
        if byte == b'{' {
            depth += 1;
            index += 1;
            continue;
        }
        if byte == b'}' {
            depth = depth.saturating_sub(1);
            index += 1;
            continue;
        }
        let key_start = index;
        if depth == 0
            && (byte.is_ascii_alphanumeric() || byte == b'_')
            && (index == bom_len
                || bytes[index - 1].is_ascii_whitespace()
                || matches!(bytes[index - 1], b'{' | b'}'))
        {
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
            let key_end = index;
            let mut cursor = index;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < bytes.len() && bytes[cursor] == b'=' {
                cursor += 1;
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                let value_start = cursor;
                let value_end = if cursor >= bytes.len() {
                    cursor
                } else if bytes[cursor] == b'"' {
                    skip_quoted(bytes, cursor)
                } else if bytes[cursor] == b'{' {
                    let mut block_depth = 1usize;
                    cursor += 1;
                    while cursor < bytes.len() && block_depth > 0 {
                        match bytes[cursor] {
                            b'"' => cursor = skip_quoted(bytes, cursor),
                            b'#' => {
                                while cursor < bytes.len() && bytes[cursor] != b'\n' {
                                    cursor += 1;
                                }
                            }
                            b'{' => {
                                block_depth += 1;
                                cursor += 1;
                            }
                            b'}' => {
                                block_depth -= 1;
                                cursor += 1;
                            }
                            _ => cursor += 1,
                        }
                    }
                    cursor
                } else {
                    while cursor < bytes.len()
                        && !bytes[cursor].is_ascii_whitespace()
                        && !matches!(bytes[cursor], b'#' | b'}')
                    {
                        cursor += 1;
                    }
                    cursor
                };
                ranges.push((text[key_start..key_end].to_string(), value_start, value_end));
                index = value_end.max(key_end);
                continue;
            }
            index = key_end;
            continue;
        }
        index += 1;
        let _ = key_start;
    }
    ranges
}

fn skip_quoted(bytes: &[u8], start: usize) -> usize {
    let mut cursor = start + 1;
    while cursor < bytes.len() {
        if bytes[cursor] == b'\\' {
            cursor = (cursor + 2).min(bytes.len());
        } else if bytes[cursor] == b'"' {
            return cursor + 1;
        } else {
            cursor += 1;
        }
    }
    bytes.len()
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Text(String),
    Eq,
    Open,
    Close,
}

fn tokenize_legacy(text: &str) -> Vec<Tok> {
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let chars: Vec<char> = stripped.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() {
            index += 1;
            continue;
        }
        if ch == '#' || (ch == '/' && index + 1 < chars.len() && chars[index + 1] == '/') {
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        match ch {
            '{' => {
                tokens.push(Tok::Open);
                index += 1;
            }
            '}' => {
                tokens.push(Tok::Close);
                index += 1;
            }
            '=' => {
                tokens.push(Tok::Eq);
                index += 1;
            }
            '"' => {
                index += 1;
                let mut value = String::new();
                while index < chars.len() {
                    let current = chars[index];
                    if current == '\\' && index + 1 < chars.len() {
                        value.push(chars[index + 1]);
                        index += 2;
                        continue;
                    }
                    if current == '"' {
                        index += 1;
                        break;
                    }
                    value.push(current);
                    index += 1;
                }
                tokens.push(Tok::Text(value));
            }
            _ => {
                let start = index;
                while index < chars.len()
                    && !chars[index].is_whitespace()
                    && !matches!(chars[index], '{' | '}' | '=' | '"' | '#')
                {
                    index += 1;
                }
                if index == start {
                    index += 1;
                } else {
                    tokens.push(Tok::Text(chars[start..index].iter().collect()));
                }
            }
        }
    }
    tokens
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| AppError::path(parent, error))?;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("descriptor");
    let staged = path.with_file_name(format!(".{name}.{}-{stamp}.tmp", std::process::id()));
    let mut file = File::create(&staged).map_err(|error| AppError::path(&staged, error))?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        let _ = fs::remove_file(&staged);
        return Err(AppError::path(&staged, error));
    }
    drop(file);
    if let Err(error) = replace_file(&staged, path) {
        let _ = fs::remove_file(&staged);
        return Err(AppError::path(path, error));
    }
    Ok(())
}

#[cfg(windows)]
fn replace_file(staged: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, ReplaceFileW, MOVEFILE_REPLACE_EXISTING, REPLACEFILE_IGNORE_MERGE_ERRORS,
        REPLACEFILE_WRITE_THROUGH,
    };
    let wide =
        |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain(Some(0)).collect() };
    let staged_wide = wide(staged);
    let target_wide = wide(target);
    let success = if target.exists() {
        unsafe {
            ReplaceFileW(
                target_wide.as_ptr(),
                staged_wide.as_ptr(),
                std::ptr::null(),
                REPLACEFILE_WRITE_THROUGH | REPLACEFILE_IGNORE_MERGE_ERRORS,
                std::ptr::null(),
                std::ptr::null(),
            )
        }
    } else {
        unsafe {
            MoveFileExW(
                staged_wide.as_ptr(),
                target_wide.as_ptr(),
                MOVEFILE_REPLACE_EXISTING,
            )
        }
    };
    if success == 0 {
        let code = unsafe { GetLastError() };
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            format!("atomic replace failed: Windows error {code}"),
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn replace_file(staged: &Path, target: &Path) -> std::io::Result<()> {
    fs::rename(staged, target)
}
