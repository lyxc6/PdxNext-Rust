//! Read-only inventory probe against the real local game installations.
//!
//! This test is ignored by default so the normal suite never performs a broad
//! filesystem scan. Run it through `scripts/real-data-probe.ps1` or:
//!
//! ```text
//! PDXNEXT_PROBE_OUT=evidence/qa/real-data-probe.json \
//! cargo test --locked --offline --test real_data_probe -- --ignored --nocapture
//! ```
//!
//! No game, user, or application data files are written. The only outputs are
//! the requested JSON evidence file and a temporary directory for app state.

use pdxnext_rust::achievements::{self, AchievementAvailability};
use pdxnext_rust::contracts::{GameInstallation, ModSource};
use pdxnext_rust::crash;
use pdxnext_rust::diagnostics;
use pdxnext_rust::dlc;
use pdxnext_rust::games;
use pdxnext_rust::mods;
use pdxnext_rust::saves;
use pdxnext_rust::steam;
use pdxnext_rust::workshop;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn error_json(error: &pdxnext_rust::contracts::AppError) -> Value {
    json!({
        "ok": false,
        "errorKind": format!("{:?}", error.kind),
        "error": error.message,
    })
}

fn now_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}

fn case_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase()
}

fn normalized_norm_key(path: &Path) -> String {
    case_key(&games::fs_util::clean_path(path))
}

fn is_dir_entry(entry: &fs::DirEntry) -> bool {
    entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false)
}

fn is_file_entry(entry: &fs::DirEntry) -> bool {
    entry
        .file_type()
        .map(|kind| kind.is_file())
        .unwrap_or(false)
}

fn extension_lower(path: &Path) -> String {
    path.extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn file_name_lower(path: &Path) -> String {
    path.file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn parse_numeric_field(text: &str, key: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let key_lower = key.to_ascii_lowercase();
    let mut search_from = 0usize;
    while let Some(relative) = lower[search_from..].find(&key_lower) {
        let mut cursor = search_from + relative + key_lower.len();
        let bytes = text.as_bytes();
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor < bytes.len() && bytes[cursor] == b'=' {
            cursor += 1;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < bytes.len() && matches!(bytes[cursor], b'"' | b'\'') {
                cursor += 1;
            }
            let start = cursor;
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                cursor += 1;
            }
            if cursor > start {
                return Some(text[start..cursor].to_string());
            }
        }
        search_from = cursor.max(search_from + relative + 1);
        if search_from >= lower.len() {
            break;
        }
    }
    None
}

fn parse_ugc_id_from_name(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_string_lossy();
    let rest = stem.strip_prefix("ugc_")?;
    let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    (!digits.is_empty()).then_some(digits)
}

fn metadata_json_numeric_id(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    match value.get("id")? {
        Value::String(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Number(number) => number.as_u64().map(|id| id.to_string()),
        _ => None,
    }
}

fn descriptor_workshop_id(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    parse_numeric_field(&text, "remote_file_id").or_else(|| parse_ugc_id_from_name(path))
}

fn direct_libraries() -> Vec<PathBuf> {
    let mut libraries = games::steam_libraries();
    if let Ok(more) = steam::discover_libraries() {
        libraries.extend(more);
    }
    let mut seen = HashSet::new();
    libraries.retain(|path| seen.insert(normalized_norm_key(path)));
    libraries.sort_by_key(|path| case_key(path));
    libraries
}

fn direct_workshop_counts(
    game: &GameInstallation,
    libraries: &[PathBuf],
) -> (u64, u64, Vec<String>) {
    let Some(app_id) = steam::app_id_for_game(game) else {
        return (0, 0, Vec::new());
    };
    let mut ids = HashSet::new();
    let mut raw_dirs = 0u64;
    let mut content_dirs = Vec::new();
    for library in libraries {
        let content = library
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join(app_id.to_string());
        let Ok(entries) = fs::read_dir(&content) else {
            continue;
        };
        for entry in entries.flatten() {
            if !is_dir_entry(&entry) {
                continue;
            }
            raw_dirs += 1;
            let path = entry.path();
            content_dirs.push(path_string(&path));
            if let Some(id) = path.file_name().and_then(|name| name.to_str()) {
                if !id.is_empty() {
                    ids.insert(id.to_string());
                }
            }
        }
    }
    // Mirror the module's two additional local locations:
    // numeric metadata dirs and `.mod` descriptors resolving to content.
    if let Ok(entries) = fs::read_dir(&game.mod_path) {
        for entry in entries.flatten() {
            let path = entry.path();
            if is_dir_entry(&entry) {
                let Some(id) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if id.chars().all(|ch| ch.is_ascii_digit())
                    && path.join(".metadata").join("metadata.json").is_file()
                {
                    ids.insert(id.to_string());
                }
                continue;
            }
            if !is_file_entry(&entry) || extension_lower(&path) != "mod" {
                continue;
            }
            let Some(id) = descriptor_workshop_id(&path) else {
                continue;
            };
            if !id.chars().all(|ch| ch.is_ascii_digit()) {
                continue;
            }
            let resolved = libraries.iter().any(|library| {
                library
                    .join("steamapps")
                    .join("workshop")
                    .join("content")
                    .join(app_id.to_string())
                    .join(&id)
                    .is_dir()
            }) || game.mod_path.join(&id).is_dir();
            if resolved {
                ids.insert(id);
            }
        }
    }
    let mut sorted = ids.into_iter().collect::<Vec<_>>();
    sorted.sort();
    content_dirs.sort();
    (raw_dirs, sorted.len() as u64, content_dirs)
}

fn direct_mods(
    game: &GameInstallation,
    libraries: &[PathBuf],
) -> (u64, u64, u64, u64, Vec<String>) {
    let mut descriptor_files = 0u64;
    let mut descriptor_dirs = 0u64;
    let mut local_descriptor_files = 0u64;
    let mut candidate_ids = HashSet::new();
    if let Ok(entries) = fs::read_dir(&game.mod_path) {
        let mut children: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        children.sort();
        for path in children {
            if path.is_file() && extension_lower(&path) == "mod" {
                descriptor_files += 1;
                let name = path
                    .file_name()
                    .and_then(|value| value.to_str())
                    .unwrap_or("descriptor.mod")
                    .to_string();
                if let Some(id) = descriptor_workshop_id(&path) {
                    candidate_ids.insert(format!("mod/ugc_{id}.mod"));
                } else {
                    local_descriptor_files += 1;
                    candidate_ids.insert(format!("mod/{name}"));
                }
                continue;
            }
            if !path.is_dir() {
                continue;
            }
            let metadata = path.join(".metadata").join("metadata.json");
            let descriptor = path.join("descriptor.mod");
            if metadata.is_file() || descriptor.is_file() {
                descriptor_dirs += 1;
                let folder = path
                    .file_name()
                    .and_then(|value| value.to_str())
                    .unwrap_or("")
                    .to_string();
                let metadata_id = metadata_json_numeric_id(&metadata).or_else(|| {
                    if folder.chars().all(|ch| ch.is_ascii_digit()) {
                        Some(folder.clone())
                    } else {
                        None
                    }
                });
                let descriptor_id = descriptor_workshop_id(&descriptor);
                if let Some(id) = metadata_id.or(descriptor_id) {
                    candidate_ids.insert(format!("mod/ugc_{id}.mod"));
                } else if metadata.is_file() {
                    candidate_ids.insert(format!("local:{}:{folder}", game.id));
                } else {
                    candidate_ids.insert(format!("mod/{folder}.mod"));
                }
            }
        }
    }
    if game.id.eq_ignore_ascii_case("cities_skylines_2") {
        let root = game.mod_path.join("pdx_mods");
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                if !is_dir_entry(&entry) {
                    continue;
                }
                let folder = entry.file_name().to_string_lossy().into_owned();
                let source_id = folder.split('_').next().unwrap_or(&folder).to_string();
                if source_id.chars().all(|ch| ch.is_ascii_digit()) && !source_id.is_empty() {
                    candidate_ids.insert(format!("pdx:{source_id}"));
                } else {
                    candidate_ids.insert(format!("local:cs2:{folder}"));
                }
            }
        }
    }
    if let Some(app_id) = steam::app_id_for_game(game) {
        for library in libraries {
            let content = library
                .join("steamapps")
                .join("workshop")
                .join("content")
                .join(app_id.to_string());
            if let Ok(entries) = fs::read_dir(content) {
                for entry in entries.flatten() {
                    if is_dir_entry(&entry) {
                        if let Some(id) = entry.file_name().to_str() {
                            candidate_ids.insert(format!("mod/ugc_{id}.mod"));
                        }
                    }
                }
            }
        }
    }
    // Registered descriptors can point to workshop content outside the default
    // content directory; count them as candidates as well.
    if let Ok(entries) = fs::read_dir(&game.mod_path) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() || extension_lower(&path) != "mod" {
                continue;
            }
            let text = fs::read_to_string(&path).unwrap_or_default();
            if let Some(id) = descriptor_workshop_id(&path) {
                candidate_ids.insert(format!("mod/ugc_{id}.mod"));
            } else if text.to_ascii_lowercase().contains("workshop") {
                let name = path
                    .file_name()
                    .and_then(|value| value.to_str())
                    .unwrap_or("descriptor.mod")
                    .to_string();
                candidate_ids.insert(format!("mod/{name}"));
            }
        }
    }
    let mut ids = candidate_ids.into_iter().collect::<Vec<_>>();
    ids.sort();
    (
        descriptor_files,
        descriptor_dirs,
        local_descriptor_files,
        ids.len() as u64,
        ids,
    )
}

fn walk_extension_files(
    root: &Path,
    depth: usize,
    max_depth: usize,
    extensions: &[&str],
    output: &mut Vec<PathBuf>,
) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_file() {
            let extension = extension_lower(&path);
            if extensions.iter().any(|wanted| *wanted == extension) {
                output.push(path);
            }
        } else if kind.is_dir() && depth < max_depth {
            walk_extension_files(&path, depth + 1, max_depth, extensions, output);
        }
    }
}

fn direct_dlc_counts(game: &GameInstallation) -> (u64, u64, u64, u64) {
    if game.dlc_path.as_os_str().is_empty() || !game.dlc_path.is_dir() {
        return (0, 0, 0, 0);
    }
    let mut text_files = Vec::new();
    let mut json_files = Vec::new();
    walk_extension_files(&game.dlc_path, 0, 8, &["dlc"], &mut text_files);
    walk_extension_files(&game.dlc_path, 0, 8, &["json"], &mut json_files);
    json_files.retain(|path| file_name_lower(path).ends_with(".dlc.json"));
    text_files.sort();
    text_files.dedup();
    json_files.sort();
    json_files.dedup();
    let expected = if json_files.is_empty() {
        text_files.len()
    } else {
        json_files.len()
    };
    (
        text_files.len() as u64,
        json_files.len() as u64,
        expected as u64,
        (text_files.len() + json_files.len()) as u64,
    )
}

fn direct_save_dirs(game: &GameInstallation) -> Vec<PathBuf> {
    let id = game.id.to_ascii_lowercase();
    let relative = match id.as_str() {
        "ck3" | "victoria3" | "eu5" | "stellaris" => Some("save games"),
        "cities_skylines_2" => Some("Saves"),
        _ => None,
    };
    let Some(relative) = relative else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    let ends_with = |path: &Path, name: &str| {
        path.file_name()
            .and_then(|value| value.to_str())
            .map(|value| value.eq_ignore_ascii_case(name))
            .unwrap_or(false)
    };
    if ends_with(&game.user_data_dir, "save games") || ends_with(&game.user_data_dir, "Saves") {
        candidates.push(game.user_data_dir.clone());
    } else if !game.user_data_dir.as_os_str().is_empty() {
        candidates.push(game.user_data_dir.join(relative));
    }
    if let Some(profile) = env::var_os("USERPROFILE").map(PathBuf::from) {
        let documents = env::var_os("PDX_DOCUMENTS")
            .map(PathBuf::from)
            .unwrap_or_else(|| profile.join("Documents"));
        let fallback = match id.as_str() {
            "ck3" => Some(
                documents
                    .join("Paradox Interactive")
                    .join("Crusader Kings III")
                    .join("save games"),
            ),
            "victoria3" => Some(
                documents
                    .join("Paradox Interactive")
                    .join("Victoria 3")
                    .join("save games"),
            ),
            "eu5" => Some(
                documents
                    .join("Paradox Interactive")
                    .join("Europa Universalis V")
                    .join("save games"),
            ),
            "stellaris" => Some(
                documents
                    .join("Paradox Interactive")
                    .join("Stellaris")
                    .join("save games"),
            ),
            "cities_skylines_2" => Some(
                profile
                    .join("AppData")
                    .join("LocalLow")
                    .join("Colossal Order")
                    .join("Cities Skylines II")
                    .join("Saves"),
            ),
            _ => None,
        };
        if let Some(fallback) = fallback {
            candidates.push(fallback);
        }
    }
    let mut seen = HashSet::new();
    candidates
        .into_iter()
        .filter(|path| path.is_dir() && seen.insert(normalized_norm_key(path)))
        .collect()
}

fn direct_save_files(game: &GameInstallation) -> Vec<PathBuf> {
    let id = game.id.to_ascii_lowercase();
    let (extensions, max_depth): (&[&str], usize) = match id.as_str() {
        "ck3" => (&["ck3"], 0),
        "victoria3" => (&["v3"], 0),
        "eu5" => (&["eu5"], 0),
        "stellaris" => (&["sav"], 2),
        "cities_skylines_2" => (&["cok"], 2),
        _ => return Vec::new(),
    };
    let mut files = Vec::new();
    for directory in direct_save_dirs(game) {
        walk_extension_files(&directory, 0, max_depth, extensions, &mut files);
    }
    files.sort_by_key(|path| case_key(path));
    files.dedup_by(|left, right| normalized_norm_key(left) == normalized_norm_key(right));
    files
}

fn collect_txt_recursive(directory: &Path, depth: usize, output: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_file() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.ends_with(".txt") && !name.starts_with('_') {
                output.push(path);
            }
        } else if kind.is_dir() {
            collect_txt_recursive(&path, depth + 1, output);
        }
    }
}

fn direct_achievement_files(game: &GameInstallation) -> Vec<PathBuf> {
    let root = &game.install_root;
    let mut files = Vec::new();
    let mut direct_files = Vec::new();
    let mut directories = Vec::new();
    match game.id.to_ascii_lowercase().as_str() {
        "ck3" | "victoria3" => {
            directories.push(root.join("game").join("common").join("achievements"));
        }
        "eu5" => {
            directories.push(
                root.join("game")
                    .join("main_menu")
                    .join("common")
                    .join("achievements"),
            );
            directories.push(root.join("game").join("common").join("achievements"));
        }
        _ => {
            direct_files.push(root.join("common").join("achievements.txt"));
            directories.push(root.join("common").join("achievements"));
            direct_files.push(root.join("game").join("common").join("achievements.txt"));
        }
    }
    for file in direct_files {
        if file.is_file() {
            files.push(file);
        }
    }
    for directory in directories {
        collect_txt_recursive(&directory, 0, &mut files);
    }
    files.sort_by_key(|path| case_key(path));
    files.dedup_by(|left, right| normalized_norm_key(left) == normalized_norm_key(right));
    files
}

fn strip_script_comments(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut in_quote = false;
    let mut escaped = false;
    let mut in_comment = false;
    for ch in text.chars() {
        if in_comment {
            if ch == '\n' {
                in_comment = false;
                output.push(ch);
            }
            continue;
        }
        if in_quote {
            output.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quote = false;
            }
            continue;
        }
        match ch {
            '#' => in_comment = true,
            '"' => {
                in_quote = true;
                output.push(ch);
            }
            _ => output.push(ch),
        }
    }
    output
}

fn count_top_level_blocks(text: &str) -> u64 {
    let stripped = strip_script_comments(text);
    let mut depth = 0u32;
    let mut in_quote = false;
    let mut escaped = false;
    let mut count = 0u64;
    for ch in stripped.chars() {
        if in_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quote = false;
            }
            continue;
        }
        match ch {
            '"' => in_quote = true,
            '{' => {
                if depth == 0 {
                    count += 1;
                }
                depth += 1;
            }
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    count
}

fn direct_achievements(game: &GameInstallation) -> (u64, u64) {
    let files = direct_achievement_files(game);
    let mut blocks = 0u64;
    for path in &files {
        if let Ok(bytes) = fs::read(path) {
            let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
            let text = String::from_utf8_lossy(bytes);
            blocks = blocks.saturating_add(count_top_level_blocks(&text));
        }
    }
    (files.len() as u64, blocks)
}

fn crash_bundle_directories(game: &GameInstallation) -> Vec<PathBuf> {
    let root = game.user_data_dir.join("crashes");
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter(is_dir_entry)
        .map(|entry| entry.path())
        .collect();
    dirs.sort_by_key(|path| case_key(path));
    dirs
}

fn collect_log_files_direct(directory: &Path, depth: usize, output: &mut Vec<PathBuf>) {
    if depth > 2 {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_file() {
            let name = file_name_lower(&path);
            if name.ends_with(".log") || name == "exception.txt" || name == "meta.yml" {
                output.push(path);
            }
        } else if kind.is_dir() {
            collect_log_files_direct(&path, depth + 1, output);
        }
    }
}

fn direct_crash_counts(game: &GameInstallation) -> Value {
    let bundles = crash_bundle_directories(game);
    let mut artifact_files = 0u64;
    for bundle in &bundles {
        let entries = fs::read_dir(bundle)
            .map(|iter| iter.flatten().count())
            .unwrap_or(0);
        artifact_files = artifact_files.saturating_add(entries as u64);
    }
    let mut logs = Vec::new();
    collect_log_files_direct(&game.user_data_dir.join("logs"), 0, &mut logs);
    if game.id.eq_ignore_ascii_case("cities_skylines_2") {
        collect_log_files_direct(&game.user_data_dir.join("Logs"), 0, &mut logs);
        for name in ["Player.log", "Player-prev.log"] {
            let path = game.user_data_dir.join(name);
            if path.is_file() {
                logs.push(path);
            }
        }
    }
    collect_log_files_direct(&game.install_root.join("logs"), 0, &mut logs);
    collect_log_files_direct(&game.install_root.join("crash_reporter"), 0, &mut logs);
    let crash_root = game.user_data_dir.join("crashes");
    for bundle in &bundles {
        collect_log_files_direct(&bundle.join("logs"), 0, &mut logs);
        for name in [
            "exception.txt",
            "meta.yml",
            "meta.yaml",
            "minidump.dmp",
            "crash.dmp",
        ] {
            let path = bundle.join(name);
            if path.is_file() {
                logs.push(path);
            }
        }
        let _ = &crash_root;
    }
    logs.sort_by_key(|path| case_key(path));
    logs.dedup_by(|left, right| normalized_norm_key(left) == normalized_norm_key(right));
    json!({
        "bundleDirs": bundles.len() as u64,
        "artifactFiles": artifact_files,
        "logArtifacts": logs.len() as u64,
        "logFilesSample": logs.iter().take(8).map(|path| path_string(path)).collect::<Vec<_>>(),
    })
}

fn app_mods_json(game: &GameInstallation) -> (Value, u64) {
    let start = Instant::now();
    let result = mods::scan_mods(game, &[]);
    let elapsed = start.elapsed().as_millis() as u64;
    let value = match result {
        Ok(rows) => {
            let mut by_source: BTreeMap<String, u64> = BTreeMap::new();
            let mut enabled = 0u64;
            let mut with_warning = 0u64;
            let mut unregistered = 0u64;
            for row in &rows {
                let source = match row.source {
                    ModSource::Local => "local",
                    ModSource::Workshop => "workshop",
                    ModSource::Registered => "registered",
                    ModSource::BuiltIn => "built_in",
                };
                *by_source.entry(source.to_string()).or_insert(0) += 1;
                if row.enabled {
                    enabled += 1;
                }
                if row.warning.is_some() {
                    with_warning += 1;
                }
                if row.unregistered {
                    unregistered += 1;
                }
            }
            let mut sources = Map::new();
            for (key, count) in by_source {
                sources.insert(key, json!(count));
            }
            json!({
                "ok": true,
                "total": rows.len() as u64,
                "bySource": Value::Object(sources),
                "enabled": enabled,
                "withWarning": with_warning,
                "unregistered": unregistered,
                "elapsedMs": elapsed,
            })
        }
        Err(error) => {
            let mut value = error_json(&error);
            value["elapsedMs"] = json!(elapsed);
            value
        }
    };
    (value, elapsed)
}

fn app_workshop_json(game: &GameInstallation, libraries: &[PathBuf]) -> (Value, u64) {
    let start = Instant::now();
    let result = workshop::scan_workshop(game, libraries);
    let elapsed = start.elapsed().as_millis() as u64;
    let value = match result {
        Ok(items) => json!({
            "ok": true,
            "total": items.len() as u64,
            "installed": items.iter().filter(|item| item.installed).count() as u64,
            "withPreview": items.iter().filter(|item| item.preview_path.is_some()).count() as u64,
            "withDependencies": items.iter().filter(|item| !item.dependency_ids.is_empty()).count() as u64,
            "updateAvailable": items.iter().filter(|item| item.update_available).count() as u64,
            "sampleIds": items.iter().take(12).map(|item| item.id.clone()).collect::<Vec<_>>(),
            "elapsedMs": elapsed,
        }),
        Err(error) => {
            let mut value = error_json(&error);
            value["elapsedMs"] = json!(elapsed);
            value
        }
    };
    (value, elapsed)
}

fn app_dlc_json(game: &GameInstallation) -> (Value, u64) {
    let start = Instant::now();
    let result = dlc::scan_dlc(game);
    let elapsed = start.elapsed().as_millis() as u64;
    let value = match result {
        Ok(entries) => {
            let mut states: BTreeMap<String, u64> = BTreeMap::new();
            for entry in &entries {
                *states.entry(entry.content_state.clone()).or_insert(0) += 1;
            }
            let patch = dlc::patch_status(game);
            json!({
                "ok": true,
                "total": entries.len() as u64,
                "enabled": entries.iter().filter(|entry| entry.enabled).count() as u64,
                "disabled": entries.iter().filter(|entry| !entry.enabled).count() as u64,
                "manageable": entries.iter().filter(|entry| entry.manageable).count() as u64,
                "ownedKnown": entries.iter().filter(|entry| entry.owned == Some(true)).count() as u64,
                "ownedUnknown": entries.iter().filter(|entry| entry.owned.is_none()).count() as u64,
                "contentStates": states,
                "patch": {
                    "supported": patch.supported,
                    "loaderPresent": patch.loader_present,
                    "backupPresent": patch.backup_present,
                    "configured": patch.configured,
                    "patchedFileCount": patch.patched_files.len(),
                    "backupCount": patch.backups.len(),
                    "note": patch.note,
                },
                "elapsedMs": elapsed,
            })
        }
        Err(error) => {
            let mut value = error_json(&error);
            value["elapsedMs"] = json!(elapsed);
            value
        }
    };
    (value, elapsed)
}

fn app_saves_json(game: &GameInstallation, data_root: &Path) -> (Value, u64) {
    let start = Instant::now();
    let result = saves::scan_saves(game, data_root);
    let elapsed = start.elapsed().as_millis() as u64;
    let value = match result {
        Ok(entries) => json!({
            "ok": true,
            "total": entries.len() as u64,
            "withInGameDate": entries.iter().filter(|entry| !entry.in_game_date.is_empty()).count() as u64,
            "withPlayer": entries.iter().filter(|entry| !entry.player.is_empty()).count() as u64,
            "sampleFiles": entries.iter().take(8).map(|entry| entry.file_name.clone()).collect::<Vec<_>>(),
            "elapsedMs": elapsed,
        }),
        Err(error) => {
            let mut value = error_json(&error);
            value["elapsedMs"] = json!(elapsed);
            value
        }
    };
    (value, elapsed)
}

fn app_achievements_json(game: &GameInstallation, data_root: &Path) -> (Value, u64) {
    let start = Instant::now();
    let result = achievements::load_achievements_state(game, data_root);
    let elapsed = start.elapsed().as_millis() as u64;
    let value = match result {
        Ok(load) => {
            let availability = match load.availability {
                AchievementAvailability::Available => "available",
                AchievementAvailability::Cached => "cached",
                AchievementAvailability::LocalDefinitionsOnly => "local_definitions_only",
                AchievementAvailability::SteamUnavailable => "steam_unavailable",
                AchievementAvailability::NotSupported => "not_supported",
                AchievementAvailability::Empty => "empty",
            };
            json!({
                "ok": true,
                "total": load.entries.len() as u64,
                "unlocked": load.entries.iter().filter(|entry| entry.unlocked).count() as u64,
                "hidden": load.entries.iter().filter(|entry| entry.hidden).count() as u64,
                "availability": availability,
                "language": load.language,
                "requestedLanguage": load.requested_language,
                "warning": load.warning,
                "elapsedMs": elapsed,
            })
        }
        Err(error) => {
            let mut value = error_json(&error);
            value["elapsedMs"] = json!(elapsed);
            value
        }
    };
    (value, elapsed)
}

fn app_crash_json(game: &GameInstallation, data_root: &Path) -> (Value, u64) {
    let start = Instant::now();
    let logs = crash::list_logs(game);
    let bundles = crash::list_crash_bundles(game);
    let findings = crash::analyze_crash(game, data_root);
    let elapsed = start.elapsed().as_millis() as u64;
    match (logs, findings) {
        (Ok(logs), Ok(findings)) => {
            let mut by_severity: BTreeMap<String, u64> = BTreeMap::new();
            let mut by_confidence: BTreeMap<String, u64> = BTreeMap::new();
            for finding in &findings {
                *by_severity.entry(finding.severity.clone()).or_insert(0) += 1;
                *by_confidence.entry(finding.confidence.clone()).or_insert(0) += 1;
            }
            (
                json!({
                    "ok": true,
                    "logs": logs.len() as u64,
                    "bundles": bundles.len() as u64,
                    "findings": findings.len() as u64,
                    "bySeverity": by_severity,
                    "byConfidence": by_confidence,
                    "findingTitles": findings.iter().take(10).map(|finding| finding.title.clone()).collect::<Vec<_>>(),
                    "elapsedMs": elapsed,
                }),
                elapsed,
            )
        }
        (Err(error), _) | (_, Err(error)) => {
            let mut value = error_json(&error);
            value["elapsedMs"] = json!(elapsed);
            (value, elapsed)
        }
    }
}

fn direct_counts_json(game: &GameInstallation, libraries: &[PathBuf]) -> (Value, Value) {
    let (descriptor_files, descriptor_dirs, local_descriptor_files, mod_candidates, mod_ids) =
        direct_mods(game, libraries);
    let (workshop_raw_dirs, workshop_expected, content_dirs) =
        direct_workshop_counts(game, libraries);
    let (dlc_text, dlc_json, dlc_expected, dlc_total) = direct_dlc_counts(game);
    let save_files = direct_save_files(game);
    let save_dirs = direct_save_dirs(game);
    let (achievement_files, achievement_blocks) = direct_achievements(game);
    let crash_value = direct_crash_counts(game);
    (
        json!({
            "mods": {
                "descriptorFiles": descriptor_files,
                "descriptorDirs": descriptor_dirs,
                "localDescriptorFiles": local_descriptor_files,
                "candidateUniqueIds": mod_candidates,
                "candidateIdsSample": mod_ids.iter().take(12).collect::<Vec<_>>(),
            },
            "workshop": {
                "contentDirs": workshop_raw_dirs,
                "numericContentDirs": workshop_raw_dirs,
                "expectedUniqueItems": workshop_expected,
                "contentPathsSample": content_dirs.iter().take(8).collect::<Vec<_>>(),
            },
            "dlc": {
                "dlcFiles": dlc_text,
                "dlcJsonFiles": dlc_json,
                "expectedRawCount": dlc_expected,
                "allDescriptorFiles": dlc_total,
            },
            "saves": {
                "matchingFiles": save_files.len() as u64,
                "directories": save_dirs.iter().map(|path| path_string(path)).collect::<Vec<_>>(),
                "sampleFiles": save_files.iter().take(8).map(|path| file_name_lower(path)).collect::<Vec<_>>(),
            },
            "achievements": {
                "scriptFiles": achievement_files,
                "definitionBlocks": achievement_blocks,
            },
            "crash": crash_value,
        }),
        json!({
            "modIds": mod_ids,
            "contentPaths": content_dirs,
        }),
    )
}

fn probe_game(game: &GameInstallation, libraries: &[PathBuf], data_root: &Path) -> (Value, Value) {
    let base = json!({
        "id": game.id,
        "rawGameId": game.raw_game_id,
        "displayName": game.display_name,
        "version": game.version,
        "rawVersion": game.raw_version,
        "formatVersion": game.format_version,
        "support": game.support,
        "capabilities": game.capabilities,
        "appId": game.app_id,
        "installRoot": path_string(&game.install_root),
        "launcherSettingsPath": path_string(&game.launcher_settings_path),
        "userDataDir": path_string(&game.user_data_dir),
        "modPath": path_string(&game.mod_path),
        "dlcPath": path_string(&game.dlc_path),
        "exePath": path_string(&game.exe_path),
        "missing": game.missing,
        "discoverySource": game.discovery_source,
    });
    let (mods_value, mods_ms) = app_mods_json(game);
    let (workshop_value, workshop_ms) = app_workshop_json(game, libraries);
    let (dlc_value, dlc_ms) = app_dlc_json(game);
    let (saves_value, saves_ms) = app_saves_json(game, data_root);
    let (achievements_value, achievements_ms) = app_achievements_json(game, data_root);
    let (crash_value, crash_ms) = app_crash_json(game, data_root);
    let (direct_value, direct_detail) = direct_counts_json(game, libraries);
    let mut output = base.as_object().cloned().unwrap_or_default();
    output.insert(
        "app".to_string(),
        json!({
            "mods": mods_value,
            "workshop": workshop_value,
            "dlc": dlc_value,
            "saves": saves_value,
            "achievements": achievements_value,
            "crash": crash_value,
        }),
    );
    output.insert("direct".to_string(), direct_value);
    output.insert(
        "elapsedMs".to_string(),
        json!({
            "mods": mods_ms,
            "workshop": workshop_ms,
            "dlc": dlc_ms,
            "saves": saves_ms,
            "achievements": achievements_ms,
            "crash": crash_ms,
        }),
    );
    (Value::Object(output), direct_detail)
}

#[test]
#[ignore = "read-only probe that scans real installed games; run via scripts/real-data-probe.ps1"]
fn capture_real_data_inventory_probe() {
    let output_path = env::var_os("PDXNEXT_PROBE_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("evidence")
                .join("qa")
                .join("real-data-probe.json")
        });
    let data_root = env::var_os("PDXNEXT_PROBE_DATA_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            env::temp_dir().join(format!(
                "pdxnext-real-data-probe-{}-{}",
                std::process::id(),
                now_unix_seconds()
            ))
        });
    fs::create_dir_all(&data_root).expect("create probe data root");
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent).expect("create evidence parent");
    }

    let libraries = direct_libraries();
    let discovery = games::discover_games();
    let mut games_json = Vec::new();
    let mut direct_details = Map::new();
    let mut capture_error: Option<Value> = None;
    match discovery {
        Ok(discovered) => {
            for game in &discovered {
                let (value, detail) = probe_game(game, &libraries, &data_root);
                direct_details.insert(game.id.clone(), detail);
                games_json.push(value);
            }
        }
        Err(error) => {
            capture_error = Some(error_json(&error));
        }
    }

    let steam_libraries = games::steam_libraries();
    let steam_discovered = steam::discover_libraries().unwrap_or_default();
    let document = json!({
        "schemaVersion": 1,
        "mode": "rust-real-data-read-only",
        "readOnly": true,
        "capturedUnixSeconds": now_unix_seconds(),
        "dataRoot": path_string(&data_root),
        "system": diagnostics::system_info(),
        "steam": {
            "running": steam::is_steam_running(),
            "gameLibraries": steam_libraries.iter().map(|path| path_string(path)).collect::<Vec<_>>(),
            "discoverLibraries": steam_discovered.iter().map(|path| path_string(path)).collect::<Vec<_>>(),
        },
        "gameCount": games_json.len() as u64,
        "discoveryError": capture_error,
        "games": games_json,
        "directDetail": Value::Object(direct_details),
    });
    let bytes = serde_json::to_vec_pretty(&document).expect("serialize real data probe");
    fs::write(&output_path, bytes).expect("write real data probe JSON");
    println!(
        "REAL_DATA_PROBE_WRITTEN={} gameCount={}",
        output_path.display(),
        document["gameCount"]
    );
    let _ = fs::remove_dir_all(&data_root);
}
