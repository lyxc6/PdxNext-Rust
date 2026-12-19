use super::*;
use super::definitions::push_unique_dir;
use super::definitions::collect_script_files;
use super::definitions::strip_line_comment;
use super::definitions::parse_top_level_blocks;
use super::definitions::assignment_value;
use super::definitions::definition_is_hidden;
use super::types::Definition;


pub(super) fn discover_definitions(game: &GameInstallation) -> Vec<Definition> {
    let mut definitions = Vec::new();
    let mut seen = HashSet::new();
    for path in collect_script_files(game) {
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if metadata.len() > MAX_SCRIPT_FILE_BYTES {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let text =
            String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes));
        for (block_name, body) in parse_top_level_blocks(&text) {
            let key = block_name.to_ascii_lowercase();
            if !seen.insert(key) {
                continue;
            }
            let id = assignment_value(&body, "id").and_then(|value| value.parse::<u32>().ok());
            definitions.push(Definition {
                api_name: block_name.clone(),
                block_name,
                id,
                hidden: definition_is_hidden(&body),
                name_key: None,
                description_key: None,
                script: body,
            });
            if definitions.len() >= MAX_DEFINITIONS {
                return definitions;
            }
        }
    }
    definitions
}

pub(super) fn normalize_language(raw: &str) -> String {
    let value = raw
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .to_ascii_lowercase()
        .replace('-', "_");
    let value = value.strip_prefix("l_").unwrap_or(&value);
    match value {
        "zh" | "zh_cn" | "zh_hans" | "hans" | "chinese" => "simp_chinese".to_string(),
        "zh_tw" | "zh_hk" | "zh_hant" | "hant" => "trad_chinese".to_string(),
        "en" | "en_us" | "en_gb" => ENGLISH_LANGUAGE.to_string(),
        "pt_br" => "braz_por".to_string(),
        "" => String::new(),
        other => other.to_string(),
    }
}

fn extract_language_from_text(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    for (index, raw_line) in lines.iter().enumerate() {
        let line = strip_line_comment(raw_line)
            .trim()
            .trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        let separator = match (line.find('='), line.find(':')) {
            (Some(eq), Some(colon)) => Some(eq.min(colon)),
            (Some(eq), None) => Some(eq),
            (None, Some(colon)) => Some(colon),
            (None, None) => None,
        };
        let Some(separator) = separator else {
            continue;
        };
        let key = line[..separator]
            .trim()
            .trim_matches('"')
            .trim_matches('\'');
        if !key.eq_ignore_ascii_case("language") {
            continue;
        }
        let mut remainder = line[separator + 1..].trim();
        let mut block_next_line = index + 1;
        if remainder.is_empty() {
            if lines
                .get(index + 1)
                .map(|next| next.trim_start().starts_with('{'))
                .unwrap_or(false)
            {
                remainder = lines[index + 1].trim();
                block_next_line = index + 2;
            }
        }
        if remainder.starts_with('{') {
            let mut depth =
                remainder.matches('{').count() as i32 - remainder.matches('}').count() as i32;
            if let Some(value) =
                language_value_from_fragment(remainder.trim_start_matches('{').trim())
            {
                return Some(value);
            }
            for next in lines.iter().skip(block_next_line) {
                let cleaned = strip_line_comment(next).trim();
                if let Some(value) = language_value_from_fragment(cleaned) {
                    return Some(value);
                }
                depth += cleaned.matches('{').count() as i32 - cleaned.matches('}').count() as i32;
                if depth <= 0 {
                    break;
                }
            }
            continue;
        }
        let value = normalize_language(remainder.trim_end_matches(',').trim());
        if !value.is_empty() {
            return Some(value);
        }
        // Some settings put the language on the following line without braces.
        if remainder.is_empty() {
            if let Some(next) = lines.get(index + 1) {
                let normalized = normalize_language(
                    strip_line_comment(next).trim().trim_end_matches(',').trim(),
                );
                if !normalized.is_empty() {
                    return Some(normalized);
                }
            }
        }
    }
    None
}

fn language_value_from_fragment(fragment: &str) -> Option<String> {
    let trimmed = fragment.trim().trim_end_matches(',').trim();
    if trimmed.is_empty() || trimmed.starts_with('}') {
        return None;
    }
    let value = if let Some(equals) = trimmed.find('=') {
        let key = trimmed[..equals]
            .trim()
            .trim_matches('"')
            .trim_matches('\'');
        if !key.eq_ignore_ascii_case("value") && !key.eq_ignore_ascii_case("language") {
            return None;
        }
        trimmed[equals + 1..].trim()
    } else if let Some(colon) = trimmed.find(':') {
        let key = trimmed[..colon].trim().trim_matches('"').trim_matches('\'');
        if !key.eq_ignore_ascii_case("value") && !key.eq_ignore_ascii_case("language") {
            return None;
        }
        trimmed[colon + 1..].trim()
    } else if trimmed.starts_with('"') || trimmed.starts_with('\'') {
        trimmed
    } else {
        return None;
    };
    let normalized = normalize_language(value.trim().trim_end_matches([',', '}', ' ']).trim());
    (!normalized.is_empty()).then_some(normalized)
}

fn extract_language_from_json(value: &Value) -> Option<String> {
    let object = value.as_object()?;
    for (key, item) in object {
        if key.eq_ignore_ascii_case("language") {
            if let Some(text) = item.as_str() {
                let normalized = normalize_language(text);
                if !normalized.is_empty() {
                    return Some(normalized);
                }
            }
            if let Some(text) = item
                .get("value")
                .and_then(Value::as_str)
                .or_else(|| item.get("language").and_then(Value::as_str))
            {
                let normalized = normalize_language(text);
                if !normalized.is_empty() {
                    return Some(normalized);
                }
            }
        }
        if let Some(found) = extract_language_from_json(item) {
            return Some(found);
        }
    }
    None
}

/// Resolve the language used by the game's settings, normalizing `l_` and
/// Hann/Traditional variants to Paradox localization folder names.
pub fn detect_language(game: &GameInstallation) -> String {
    let mut candidates = Vec::new();
    for name in [
        "pdx_settings.json",
        "pdx_settings.txt",
        "launcher-settings.json",
    ] {
        candidates.push(game.user_data_dir.join(name));
    }
    candidates.push(
        game.install_root
            .join("launcher")
            .join("launcher-settings.json"),
    );
    for path in candidates {
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if metadata.len() > 2 * 1024 * 1024 {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let text =
            String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes));
        if path
            .extension()
            .and_then(|value| value.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("json"))
            .unwrap_or(false)
        {
            if let Ok(value) = serde_json::from_str::<Value>(&text) {
                if let Some(language) = extract_language_from_json(&value) {
                    return language;
                }
            }
        }
        if let Some(language) = extract_language_from_text(&text) {
            return language;
        }
    }
    ENGLISH_LANGUAGE.to_string()
}

pub(super) fn localization_bases(game: &GameInstallation) -> Vec<PathBuf> {
    let root = &game.install_root;
    let mut bases = Vec::new();
    match game.id.to_ascii_lowercase().as_str() {
        "ck3" | "victoria3" => {
            push_unique_dir(&mut bases, root.join("game").join("localization"));
            push_unique_dir(&mut bases, root.join("localization"));
        }
        "eu5" => {
            push_unique_dir(
                &mut bases,
                root.join("game").join("main_menu").join("localization"),
            );
            push_unique_dir(&mut bases, root.join("game").join("localization"));
        }
        "stellaris" | "hoi4" => {
            push_unique_dir(&mut bases, root.join("localisation"));
            push_unique_dir(&mut bases, root.join("localization"));
        }
        _ => {
            push_unique_dir(&mut bases, root.join("localisation"));
            push_unique_dir(&mut bases, root.join("localization"));
            push_unique_dir(&mut bases, root.join("game").join("localization"));
        }
    }
    bases
}
