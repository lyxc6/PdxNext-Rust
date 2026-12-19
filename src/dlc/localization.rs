//! Official game localization for DLC names.
//!
//! Descriptors carry a `localizable_name` key and the game ships the matching
//! text under `localization/<language>`. The launcher keeps the descriptor
//! name as the original and adds the localized title only when it differs.

use super::{collect_files, parse_clausewitz_fields};
use crate::contracts::GameInstallation;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_REFERENCE_DEPTH: usize = 4;

/// Localized DLC titles keyed by `pops_id` and `steam:<appid>`.
pub(crate) fn official_names(
    game: &GameInstallation,
    language: &str,
) -> HashMap<String, String> {
    let table = localization_table(game, language);
    if table.is_empty() {
        return HashMap::new();
    }
    let mut names = HashMap::new();
    for path in collect_files(&game.dlc_path, |name| {
        name.to_ascii_lowercase().ends_with(".dlc")
    }) {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        for (key, name) in descriptor_names(&text, &table) {
            names.insert(key, name);
        }
    }
    names
}

fn localization_table(game: &GameInstallation, language: &str) -> HashMap<String, String> {
    let mut table = HashMap::new();
    for directory in [
        game.install_root.join("game").join("localization").join(language),
        game.install_root.join("localization").join(language),
    ] {
        if !directory.is_dir() {
            continue;
        }
        let files = yml_files(&directory, 0);
        // DLC titles normally live in a `dlc*` localization file. Only walk
        // every file when that pass found no DLC key at all.
        for path in files.iter().filter(|path| is_dlc_file(path)) {
            load_localization_file(path.as_path(), &mut table);
        }
        if !table.keys().any(|key| key.to_ascii_uppercase().starts_with("DLC")) {
            for path in &files {
                load_localization_file(path.as_path(), &mut table);
            }
        }
    }
    table
}

fn is_dlc_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().contains("dlc"))
}

fn yml_files(root: &Path, depth: usize) -> Vec<PathBuf> {
    if depth > 6 {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(yml_files(&path, depth + 1));
        } else if path.extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case("yml") || extension.eq_ignore_ascii_case("yaml")
        }) {
            files.push(path);
        }
    }
    files.sort();
    files
}

fn load_localization_file(path: &Path, table: &mut HashMap<String, String>) {
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    let text = String::from_utf8_lossy(bytes);
    for line in text.lines() {
        if let Some((key, value)) = parse_localization_line(line) {
            table.insert(key, value);
        }
    }
}

fn parse_localization_line(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let (key, rest) = line.split_once(':')?;
    let key = key.trim().trim_matches('"');
    if key.is_empty() {
        return None;
    }
    let mut rest = rest.trim();
    // Some Paradox files write `KEY:0 "text"` where 0 is a version.
    if let Some((version, tail)) = rest.split_once(char::is_whitespace) {
        if !version.is_empty()
            && version.bytes().all(|byte| byte.is_ascii_digit())
            && tail.trim_start().starts_with('"')
        {
            rest = tail.trim_start();
        }
    }
    let value = match rest.strip_prefix('"') {
        Some(quoted) => parse_quoted(quoted),
        None => rest.split('#').next().unwrap_or("").trim().to_string(),
    };
    (!value.is_empty()).then(|| (key.to_string(), value))
}

fn parse_quoted(text: &str) -> String {
    let mut value = String::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => break,
            '\\' => {
                if let Some(next) = chars.next() {
                    value.push(next);
                }
            }
            _ => value.push(ch),
        }
    }
    value
}

fn descriptor_names(
    text: &str,
    table: &HashMap<String, String>,
) -> Vec<(String, String)> {
    let fields = parse_clausewitz_fields(text);
    let Some(key) = fields.get("localizable_name") else {
        return Vec::new();
    };
    let Some(name) = resolve(key.trim(), table, 0) else {
        return Vec::new();
    };
    let original = fields.get("name").map(|name| name.trim()).unwrap_or("");
    if name.trim().is_empty() || name.trim() == original {
        return Vec::new();
    }
    let mut pairs = Vec::new();
    if let Some(pops_id) = fields.get("pops_id").filter(|id| !id.trim().is_empty()) {
        pairs.push((pops_id.trim().to_string(), name.clone()));
    }
    if let Some(steam_id) = fields.get("steam_id").filter(|id| !id.trim().is_empty()) {
        pairs.push((format!("steam:{}", steam_id.trim()), name));
    }
    pairs
}

fn resolve(key: &str, table: &HashMap<String, String>, depth: usize) -> Option<String> {
    if depth > MAX_REFERENCE_DEPTH {
        return None;
    }
    let value = table.get(key)?;
    let mut output = String::new();
    let mut rest = value.as_str();
    while let Some(start) = rest.find('$') {
        output.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('$') else {
            output.push_str(&rest[start..]);
            return Some(output);
        };
        let inner = &after[..end];
        match resolve(inner, table, depth + 1) {
            Some(expanded) => output.push_str(&expanded),
            None => {
                output.push('$');
                output.push_str(inner);
                output.push('$');
            }
        }
        rest = &after[end + 1..];
    }
    output.push_str(rest);
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn descriptor_ids_map_to_the_official_name() {
        let text = r#"
            name = "The Royal Court"
            localizable_name = "DLC004_EP1"
            pops_id = "ck3_dlc004_ep1"
            steam_id = "1303182"
        "#;
        let names = descriptor_names(&text, &table(&[("DLC004_EP1", "皇家宫廷")]));
        assert_eq!(names.len(), 2);
        assert_eq!(names[0], ("ck3_dlc004_ep1".to_string(), "皇家宫廷".to_string()));
        assert_eq!(names[1], ("steam:1303182".to_string(), "皇家宫廷".to_string()));
    }

    #[test]
    fn the_original_name_is_the_fallback() {
        let text = r#"
            name = "The Royal Court"
            localizable_name = "DLC004_EP1"
            pops_id = "ck3_dlc004_ep1"
        "#;
        assert!(descriptor_names(&text, &table(&[("DLC004_EP1", "The Royal Court")])).is_empty());
        assert!(descriptor_names(&text, &table(&[])).is_empty());
    }

    #[test]
    fn references_resolve_without_looping_forever() {
        let table = table(&[
            ("A", "$B$"),
            ("B", "宫廷"),
            ("C", "$C$"),
        ]);
        assert_eq!(resolve("A", &table, 0).as_deref(), Some("宫廷"));
        assert_eq!(resolve("C", &table, 0).as_deref(), Some("$C$"));
        assert_eq!(resolve("missing", &table, 0), None);
    }

    #[test]
    fn localization_lines_keep_quoted_values_and_skip_comments() {
        assert_eq!(
            parse_localization_line(r#" DLC004_EP1: "The \"Royal\" Court" # comment"#),
            Some(("DLC004_EP1".to_string(), "The \"Royal\" Court".to_string()))
        );
        assert_eq!(parse_localization_line("# comment"), None);
        assert_eq!(parse_localization_line("empty: \"\""), None);
    }
}
