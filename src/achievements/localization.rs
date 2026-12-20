use super::*;
use super::definitions::assignment_value;
use super::definitions::parse_top_level_blocks;
use super::definitions::strip_line_comment;
use super::language::normalize_language;
use super::language::localization_bases;
use super::localization_refs::augment_localization_keys;
use super::localization_refs::augment_referenced_localization;
use super::localization_refs::resolve_localization_references;
use super::localization_refs::resolve_localization_concepts;

/// Key prefixes used to keep `trigger_localization` aliases in the localized
/// map. Values are the target localization keys written by the game; the
/// condition renderer resolves them and finalization expands nested
/// references and concepts inside the target text.
pub(super) const TRIGGER_HINT_PREFIX: &str = "trigger::";
pub(super) const TRIGGER_NOT_PREFIX: &str = "trigger_not::";

/// The subset of a `trigger_localization` entry that can describe a
/// condition. `first`/`third` are player-voice sentences and are not used for
/// condition leaves.
#[derive(Clone, Debug, Default)]
pub(super) struct TriggerHint {
    pub(super) global: Option<String>,
    pub(super) global_not: Option<String>,
}

fn clean_trigger_target(raw: String) -> Option<String> {
    let value = raw.trim().trim_matches('"').trim_matches('\'').trim();
    (!value.is_empty()).then(|| value.to_ascii_lowercase())
}

fn collect_trigger_files(directory: &Path, depth: usize, output: &mut Vec<PathBuf>) {
    if depth > 3 || output.len() >= 2000 {
        return;
    }
    for entry in read_dir_sorted(directory) {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_file() {
            if entry
                .path()
                .extension()
                .and_then(|value| value.to_str())
                .map(|extension| extension.eq_ignore_ascii_case("txt"))
                .unwrap_or(false)
            {
                output.push(entry.path());
            }
        } else if kind.is_dir() {
            collect_trigger_files(&entry.path(), depth + 1, output);
        }
    }
}

/// Read `trigger_localization` files for the installed game. First entry for
/// a key wins, matching the deterministic sorted file walk.
fn load_trigger_hints(game: &GameInstallation) -> HashMap<String, TriggerHint> {
    let root = &game.install_root;
    let mut directories = Vec::new();
    for relative in [
        ["game", "common", "trigger_localization"].as_slice(),
        ["common", "trigger_localization"].as_slice(),
        ["game", "main_menu", "common", "trigger_localization"].as_slice(),
    ] {
        let mut path = root.to_path_buf();
        for component in relative.iter().copied() {
            path.push(component);
        }
        if path.is_dir() && !directories.iter().any(|existing| existing == &path) {
            directories.push(path);
        }
    }
    let mut hints = HashMap::new();
    for directory in directories {
        let mut files = Vec::new();
        collect_trigger_files(&directory, 0, &mut files);
        files.sort();
        for path in files {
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
            for (key, body) in parse_top_level_blocks(&text) {
                let global = assignment_value(&body, "global").and_then(clean_trigger_target);
                let global_not =
                    assignment_value(&body, "global_not").and_then(clean_trigger_target);
                if global.is_none() && global_not.is_none() {
                    continue;
                }
                hints
                    .entry(key.to_ascii_lowercase())
                    .or_insert(TriggerHint { global, global_not });
            }
        }
    }
    hints
}

fn trigger_target_keys(hints: &HashMap<String, TriggerHint>) -> HashSet<String> {
    let mut keys = HashSet::new();
    for hint in hints.values() {
        if let Some(target) = &hint.global {
            keys.insert(target.clone());
        }
        if let Some(target) = &hint.global_not {
            keys.insert(target.clone());
        }
    }
    keys
}

fn insert_trigger_hints(merged: &mut HashMap<String, String>, hints: &HashMap<String, TriggerHint>) {
    for (key, hint) in hints {
        if let Some(target) = &hint.global {
            merged.insert(format!("{TRIGGER_HINT_PREFIX}{key}"), target.clone());
        }
        if let Some(target) = &hint.global_not {
            merged.insert(format!("{TRIGGER_NOT_PREFIX}{key}"), target.clone());
        }
    }
}


pub(super) fn find_language_directory(base: &Path, language: &str) -> Option<PathBuf> {
    let wanted = language.to_ascii_lowercase();
    for entry in read_dir_sorted(base) {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() {
            continue;
        }
        if entry.file_name().to_string_lossy().to_ascii_lowercase() == wanted {
            return Some(entry.path());
        }
    }
    None
}

pub(super) fn collect_yml_files(directory: &Path, depth: usize, limit: usize, output: &mut Vec<PathBuf>) {
    if depth > 6 || output.len() >= limit {
        return;
    }
    for entry in read_dir_sorted(directory) {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_file() {
            if path
                .extension()
                .and_then(|value| value.to_str())
                .map(|ext| ext.eq_ignore_ascii_case("yml") || ext.eq_ignore_ascii_case("yaml"))
                .unwrap_or(false)
            {
                output.push(path);
            }
        } else if kind.is_dir() {
        collect_yml_files(&path, depth + 1, limit, output);
        }
    }
}

fn clean_paradox_text(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        match ch {
            '§' => {
                index += 1;
                if index < chars.len() {
                    index += 1;
                }
            }
            '£' => {
                index += 1;
                while index < chars.len()
                    && !chars[index].is_whitespace()
                    && !matches!(chars[index], '!' | '£' | '§')
                {
                    index += 1;
                }
                if index < chars.len() && chars[index] == '!' {
                    index += 1;
                }
            }
            '#' => {
                if index + 1 < chars.len() && chars[index + 1] == '!' {
                    index += 2;
                } else if index + 1 < chars.len()
                    && (chars[index + 1].is_ascii_alphabetic() || chars[index + 1] == '_')
                {
                    index += 1;
                    while index < chars.len()
                        && (chars[index].is_ascii_alphanumeric()
                            || matches!(chars[index], '_' | '-'))
                    {
                        index += 1;
                    }
                } else {
                    output.push(ch);
                    index += 1;
                }
            }
            '[' => {
                let mut end = index + 1;
                while end < chars.len() && chars[end] != ']' {
                    end += 1;
                }
                if end < chars.len() {
                    let content: String = chars[index + 1..end].iter().collect();
                    let label = content
                        .split('|')
                        .next()
                        .unwrap_or(&content)
                        .rsplit('.')
                        .next()
                        .unwrap_or(&content)
                        .replace('_', " ");
                    output.push_str(label.trim());
                    index = end + 1;
                } else {
                    output.push(ch);
                    index += 1;
                }
            }
            other => {
                output.push(other);
                index += 1;
            }
        }
    }
    output.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn unescape_quoted_value(raw: &str) -> String {
    let mut output = String::new();
    let mut escaped = false;
    for ch in raw.chars() {
        if escaped {
            output.push(match ch {
                'n' => ' ',
                'r' => ' ',
                't' => ' ',
                '"' => '"',
                '\\' => '\\',
                other => other,
            });
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else {
            output.push(ch);
        }
    }
    output
}

pub(super) fn parse_localization_line(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim().trim_start_matches('\u{feff}');
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("l_") {
        return None;
    }
    let colon = trimmed.find(':')?;
    let key = trimmed[..colon].trim().trim_matches('"');
    if key.is_empty()
        || !key
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
    {
        return None;
    }
    let mut remainder = trimmed[colon + 1..].trim_start();
    if remainder.starts_with('#') {
        return None;
    }
    // Optional version number between ':' and the quoted value.
    if remainder
        .chars()
        .next()
        .map(|ch| ch.is_ascii_digit())
        .unwrap_or(false)
    {
        let digits = remainder
            .chars()
            .take_while(|ch| ch.is_ascii_digit())
            .count();
        let rest = remainder[digits..].trim_start();
        if rest.is_empty() || rest.starts_with('#') {
            return None;
        }
        remainder = rest;
    }
    let value = if let Some(rest) = remainder.strip_prefix('"') {
        let mut escaped = false;
        let mut end = rest.len();
        for (index, ch) in rest.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                end = index;
                break;
            }
        }
        unescape_quoted_value(&rest[..end])
    } else {
        strip_line_comment(remainder).trim().to_string()
    };
    // Markup, references and concepts are resolved once the whole language
    // map is merged, so a key can reference text from another file.
    Some((key.to_string(), value))
}

fn parse_localization_file(path: &Path, output: &mut HashMap<String, String>) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if metadata.len() > MAX_LOCALIZATION_FILE_BYTES {
        return false;
    }
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    let text = String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes));
    let before = output.len();
    for line in text.lines() {
        if output.len() >= MAX_LOCALIZATION_KEYS {
            break;
        }
        if let Some((key, value)) = parse_localization_line(line) {
            output.entry(key.to_ascii_lowercase()).or_insert(value);
        }
    }
    output.len() > before
}

fn has_achievement_keys(map: &HashMap<String, String>) -> bool {
    map.keys().any(|key| {
        key.starts_with("achievement_")
            || key.starts_with("new_achievement_")
            || key.contains("_achievement")
    })
}

fn load_language_localization(game: &GameInstallation, language: &str) -> HashMap<String, String> {
    let mut output = HashMap::new();
    for base in localization_bases(game) {
        let Some(directory) = find_language_directory(&base, language) else {
            continue;
        };
        let mut files = Vec::new();
        collect_yml_files(&directory, 0, 600, &mut files);
        let mut preferred: Vec<PathBuf> = files
            .iter()
            .filter(|path| {
                path.file_name()
                    .map(|name| {
                        name.to_string_lossy()
                            .to_ascii_lowercase()
                            .contains("achievement")
                    })
                    .unwrap_or(false)
            })
            .cloned()
            .collect();
        if preferred.is_empty() {
            preferred = files;
        }
        for path in preferred {
            parse_localization_file(&path, &mut output);
            if output.len() >= MAX_LOCALIZATION_KEYS {
                break;
            }
        }
        if has_achievement_keys(&output) {
            break;
        }
    }
    output
}

pub(super) fn load_localization_with_fallback(
    game: &GameInstallation,
    requested_language: &str,
) -> (HashMap<String, String>, String, bool) {
    let requested = normalize_language(requested_language);
    let requested = if requested.is_empty() {
        ENGLISH_LANGUAGE.to_string()
    } else {
        requested
    };
    // The product is Chinese-first: official Simplified Chinese text wins,
    // then the game's own requested language, then English. The merge is per
    // key, so a partial Chinese file still falls back for the missing keys.
    let trigger_hints = load_trigger_hints(game);
    let trigger_targets = trigger_target_keys(&trigger_hints);
    let mut english_map = load_language_localization(game, ENGLISH_LANGUAGE);
    augment_referenced_localization(game, ENGLISH_LANGUAGE, &mut english_map);
    augment_localization_keys(game, ENGLISH_LANGUAGE, &mut english_map, &trigger_targets);
    let mut requested_map = if requested == ENGLISH_LANGUAGE {
        english_map.clone()
    } else {
        load_language_localization(game, &requested)
    };
    if requested != ENGLISH_LANGUAGE {
        augment_referenced_localization(game, &requested, &mut requested_map);
        augment_localization_keys(game, &requested, &mut requested_map, &trigger_targets);
    }
    let (mut chinese_map, chinese_language) = {
        let map = load_language_localization(game, "simp_chinese");
        if has_achievement_keys(&map) {
            (map, "simp_chinese")
        } else {
            (load_language_localization(game, "schinese"), "schinese")
        }
    };
    augment_referenced_localization(game, chinese_language, &mut chinese_map);
    augment_localization_keys(game, chinese_language, &mut chinese_map, &trigger_targets);
    let chinese_has = has_achievement_keys(&chinese_map);
    let requested_has = has_achievement_keys(&requested_map);
    let english_has = has_achievement_keys(&english_map);
    let mut merged = english_map;
    merged.extend(requested_map);
    merged.extend(chinese_map);
    insert_trigger_hints(&mut merged, &trigger_hints);
    let used = if chinese_has {
        "simp_chinese".to_string()
    } else if requested_has {
        requested.clone()
    } else if english_has {
        ENGLISH_LANGUAGE.to_string()
    } else {
        requested.clone()
    };
    // Only a real absence of both the requested language and Chinese is a
    // fallback worth warning about. Preferring Chinese is by design.
    let fell_back = used != requested && !chinese_has && requested != ENGLISH_LANGUAGE;
    finalize_localization(&mut merged);
    (merged, used, fell_back)
}

/// Resolve everything that needs the complete merged map: `$KEY$`
/// references, `[concept|E]` links and the remaining Paradox markup.
pub(super) fn finalize_localization(map: &mut HashMap<String, String>) {
    resolve_localization_references(map);
    resolve_localization_concepts(map);
    for value in map.values_mut() {
        *value = clean_paradox_text(value);
    }
}
