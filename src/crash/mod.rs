//! Read-only crash and log analysis.
//!
//! The module locates game logs, crash bundles (`exception.txt`, `meta.yml`,
//! `minidump.dmp`, snapshot logs), parses error blocks and
//! `database_conflicts.log`, and conservatively attributes evidence to enabled
//! mods. Clean logs produce no findings. Nothing under the game or user data
//! directory is modified.

use crate::contracts::{AppError, AppResult, CrashFinding, GameInstallation, ModEntry, ModSource};
use crate::games::{self, fs_util::norm_key};
use crate::mods;
use crate::saves::container::format_system_time;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const DEFAULT_LOG_TAIL_BYTES: u64 = 256 * 1024;
pub const MAX_LOG_TAIL_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LISTED_LOGS: usize = 80;
const MAX_ANALYSIS_LOGS: usize = 8;
const MAX_FINDINGS: usize = 40;
const MAX_EXCERPT_CHARS: usize = 420;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogFile {
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub modified: String,
    pub kind: String,
    pub from_crash_bundle: bool,
    pub error_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashBundle {
    pub directory: PathBuf,
    pub name: String,
    pub modified: String,
    pub exception_path: Option<PathBuf>,
    pub meta_path: Option<PathBuf>,
    pub minidump_path: Option<PathBuf>,
    pub log_paths: Vec<PathBuf>,
}

#[derive(Clone, Debug)]
struct ModCandidate {
    entry: ModEntry,
    enabled_known: bool,
}

#[derive(Clone, Debug)]
struct LogBlock {
    file: PathBuf,
    time: String,
    origin: String,
    message: String,
    lines: Vec<String>,
}

#[derive(Clone, Debug)]
struct BlockMatch {
    mod_entry: ModEntry,
    reasons: Vec<MatchReason>,
    path_hit: bool,
    enabled_known: bool,
}

#[derive(Clone, Debug)]
struct DbOverride {
    key: String,
    database: String,
    file_path: String,
    line: Option<u32>,
}

fn modified_string(path: &Path) -> String {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .map(format_system_time)
        .unwrap_or_default()
}

fn walk_logs(directory: &Path, depth: usize, output: &mut Vec<PathBuf>) {
    if depth > 2 || output.len() >= MAX_LISTED_LOGS * 2 {
        return;
    }
    let mut entries: Vec<_> = fs::read_dir(directory)
        .map(|iter| iter.flatten().collect())
        .unwrap_or_default();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        if output.len() >= MAX_LISTED_LOGS * 2 {
            break;
        }
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_file() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.ends_with(".log") || name == "exception.txt" || name == "meta.yml" {
                output.push(path);
            }
        } else if kind.is_dir() {
            walk_logs(&path, depth + 1, output);
        }
    }
}

fn log_file_from_path(path: &Path, name: String, kind: &str, from_crash_bundle: bool) -> LogFile {
    let metadata = fs::metadata(path).ok();
    let size_bytes = metadata.as_ref().map(|meta| meta.len()).unwrap_or(0);
    let modified = metadata
        .and_then(|meta| meta.modified().ok())
        .map(format_system_time)
        .unwrap_or_default();
    LogFile {
        name,
        path: path.to_path_buf(),
        size_bytes,
        modified,
        kind: kind.to_string(),
        from_crash_bundle,
        error_count: 0,
    }
}

fn crashes_root(game: &GameInstallation) -> PathBuf {
    game.user_data_dir.join("crashes")
}

fn discover_crash_bundles(game: &GameInstallation) -> Vec<CrashBundle> {
    let root = crashes_root(game);
    let mut directories = Vec::new();
    for entry in fs::read_dir(&root).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            directories.push(path);
        }
    }
    directories.sort_by(|left, right| {
        modified_string(right)
            .cmp(&modified_string(left))
            .then_with(|| right.file_name().cmp(&left.file_name()))
    });
    let mut bundles = Vec::new();
    for directory in directories.into_iter().take(10) {
        let mut log_paths = Vec::new();
        walk_logs(&directory.join("logs"), 0, &mut log_paths);
        // Some games keep the crash logs next to exception.txt instead of in
        // a logs/ subfolder, so the bundle root's own log files are added too.
        for entry in fs::read_dir(&directory).into_iter().flatten().flatten() {
            let path = entry.path();
            let is_log = entry.file_type().is_ok_and(|kind| kind.is_file())
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.to_ascii_lowercase().ends_with(".log"));
            if is_log {
                log_paths.push(path);
            }
        }
        log_paths.sort();
        let exception_path = find_child_file(&directory, &["exception.txt"]);
        let meta_path = find_child_file(&directory, &["meta.yml", "meta.yaml"]);
        let minidump_path = find_child_file(&directory, &["minidump.dmp", "crash.dmp"]);
        // A directory with nothing in it is not a crash record.
        if log_paths.is_empty()
            && exception_path.is_none()
            && meta_path.is_none()
            && minidump_path.is_none()
        {
            continue;
        }
        let name = directory
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("crash")
            .to_string();
        bundles.push(CrashBundle {
            modified: modified_string(&directory),
            directory: directory.clone(),
            name,
            exception_path,
            meta_path,
            minidump_path,
            log_paths,
        });
    }
    bundles
}

fn find_child_file(directory: &Path, names: &[&str]) -> Option<PathBuf> {
    for wanted in names {
        let wanted_lower = wanted.to_ascii_lowercase();
        for entry in fs::read_dir(directory).ok()?.flatten() {
            if entry.file_name().to_string_lossy().to_ascii_lowercase() == wanted_lower
                && entry.path().is_file()
            {
                return Some(entry.path());
            }
        }
    }
    None
}

fn collect_live_log_paths(game: &GameInstallation) -> Vec<(PathBuf, String)> {
    let mut paths: Vec<(PathBuf, String)> = Vec::new();
    add_directory_logs(&mut paths, &game.user_data_dir.join("logs"), "log");
    if game.id.eq_ignore_ascii_case("cities_skylines_2") {
        add_directory_logs(&mut paths, &game.user_data_dir.join("Logs"), "log");
        for filename in ["Player.log", "Player-prev.log"] {
            let candidate = game.user_data_dir.join(filename);
            if candidate.is_file() {
                paths.push((candidate, "log".to_string()));
            }
        }
        // The install root also contains a user-data sibling in some layouts;
        // only explicit log folders are scanned there.
    }
    add_directory_logs(&mut paths, &game.install_root.join("logs"), "install_log");
    add_directory_logs(
        &mut paths,
        &game.install_root.join("crash_reporter"),
        "crash_reporter",
    );
    paths
}

fn add_directory_logs(paths: &mut Vec<(PathBuf, String)>, directory: &Path, label: &str) {
    let mut found = Vec::new();
    walk_logs(directory, 0, &mut found);
    for path in found {
        paths.push((path, label.to_string()));
    }
}

fn collect_log_files(game: &GameInstallation, include_bundles: bool) -> Vec<LogFile> {
    let mut output = Vec::new();
    let mut seen = HashSet::new();
    for (path, kind) in collect_live_log_paths(game) {
        if !seen.insert(norm_key(&path)) {
            continue;
        }
        let name = path
            .strip_prefix(&game.user_data_dir)
            .ok()
            .map(|relative| relative.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("log")
                    .to_string()
            });
        output.push(log_file_from_path(&path, name, &kind, false));
    }
    if include_bundles {
        for bundle in discover_crash_bundles(game).into_iter().take(3) {
            if let Some(path) = &bundle.exception_path {
                if seen.insert(norm_key(path)) {
                    output.push(log_file_from_path(
                        path,
                        format!("{}/exception.txt", bundle.name),
                        "exception",
                        true,
                    ));
                }
            }
            if let Some(path) = &bundle.meta_path {
                if seen.insert(norm_key(path)) {
                    output.push(log_file_from_path(
                        path,
                        format!("{}/meta.yml", bundle.name),
                        "crash_meta",
                        true,
                    ));
                }
            }
            if let Some(path) = &bundle.minidump_path {
                if seen.insert(norm_key(path)) {
                    output.push(log_file_from_path(
                        path,
                        format!(
                            "{}/{}",
                            bundle.name,
                            path.file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("minidump.dmp")
                        ),
                        "minidump",
                        true,
                    ));
                }
            }
            for path in &bundle.log_paths {
                if seen.insert(norm_key(path)) {
                    let filename = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("log");
                    output.push(log_file_from_path(
                        path,
                        format!("{}/logs/{filename}", bundle.name),
                        "log",
                        true,
                    ));
                }
            }
        }
    }
    output.sort_by(|left, right| {
        right
            .modified
            .cmp(&left.modified)
            .then_with(|| left.name.cmp(&right.name))
    });
    output.truncate(MAX_LISTED_LOGS);
    for log in &mut output {
        log.error_count = if log.kind == "minidump" {
            0
        } else {
            read_file_tail(&log.path, DEFAULT_LOG_TAIL_BYTES)
                .map(|text| count_error_lines(&text))
                .unwrap_or(0)
        };
    }
    output
}

/// List live logs, crash-reporter files and recent crash-bundle artifacts.
pub fn list_logs(game: &GameInstallation) -> AppResult<Vec<LogFile>> {
    Ok(collect_log_files(game, true))
}

pub fn list_crash_bundles(game: &GameInstallation) -> Vec<CrashBundle> {
    discover_crash_bundles(game)
}

fn read_file_tail(path: &Path, max_bytes: u64) -> AppResult<String> {
    let max_bytes = max_bytes.min(MAX_LOG_TAIL_BYTES) as usize;
    if max_bytes == 0 {
        return Ok(String::new());
    }
    let mut file = File::open(path).map_err(|error| AppError::path(path, error))?;
    let length = file
        .metadata()
        .map_err(|error| AppError::path(path, error))?
        .len();
    let start = length.saturating_sub(max_bytes as u64);
    if start > 0 {
        file.seek(SeekFrom::Start(start))
            .map_err(|error| AppError::path(path, error))?;
    }
    let mut bytes = Vec::new();
    file.take(max_bytes as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| AppError::path(path, error))?;
    if start > 0 {
        while bytes
            .first()
            .map(|byte| byte & 0xC0 == 0x80)
            .unwrap_or(false)
        {
            bytes.remove(0);
        }
    }
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if start > 0 {
        if let Some(newline) = text.find('\n') {
            text = text[newline + 1..].to_string();
        } else {
            text.clear();
        }
    }
    Ok(text.trim_end_matches('\u{fffd}').to_string())
}

/// Read at most `max_bytes` from the end of a log, dropping a partial leading
/// line. The returned string is UTF-8-lossy and bounded by `MAX_LOG_TAIL_BYTES`.
pub fn tail_log(path: &Path, max_bytes: u64) -> AppResult<String> {
    read_file_tail(path, max_bytes)
}

fn count_error_lines(text: &str) -> usize {
    text.lines()
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            (lower.contains("error") || lower.contains("exception") || lower.contains("fatal"))
                && !is_benign_error_line(&lower)
        })
        .count()
}

fn is_benign_error_line(lower: &str) -> bool {
    lower.contains("0 errors")
        || lower.contains("errors: 0")
        || lower.contains("error count: 0")
        || lower.contains("no errors")
        || lower.contains("errorcount=0")
}

fn parse_paradox_header(line: &str) -> Option<(String, String, String)> {
    // [HH:mm:ss][origin]: message
    if !line.starts_with('[') {
        return None;
    }
    let close_time = line.find("][")?;
    let time = line.get(1..close_time)?;
    if time.len() != 8
        || time.as_bytes().get(2) != Some(&b':')
        || time.as_bytes().get(5) != Some(&b':')
    {
        return None;
    }
    let after = &line[close_time + 2..];
    let origin_end = after.find("]:")?;
    let origin = after[..origin_end].trim().to_string();
    let message = after[origin_end + 2..].trim_start().to_string();
    Some((time.to_string(), origin, message))
}

fn parse_unity_header(line: &str) -> Option<(String, String, String)> {
    // [2026-12-18 09:08:07,123] [ERROR] message
    if !line.starts_with('[') {
        return None;
    }
    let close_time = line.find(']')?;
    let time = line[1..close_time].trim();
    if time.len() < 19 || !time.contains('-') || !time.contains(':') {
        return None;
    }
    let rest = line[close_time + 1..].trim_start();
    let rest = rest.strip_prefix('[')?;
    let level_end = rest.find(']')?;
    let level = rest[..level_end].trim();
    let message = rest[level_end + 1..].trim_start().to_string();
    Some((time.to_string(), format!("Unity/{level}"), message))
}

fn parse_log_blocks(path: &Path, text: &str) -> Vec<LogBlock> {
    let mut blocks: Vec<LogBlock> = Vec::new();
    let mut current: Option<LogBlock> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if let Some((time, origin, message)) =
            parse_paradox_header(line).or_else(|| parse_unity_header(line))
        {
            if let Some(block) = current.take() {
                blocks.push(block);
            }
            current = Some(LogBlock {
                file: path.to_path_buf(),
                time,
                origin,
                message: message.clone(),
                lines: vec![line.to_string()],
            });
        } else if let Some(block) = current.as_mut() {
            block.lines.push(line.to_string());
        } else if !line.trim().is_empty() {
            current = Some(LogBlock {
                file: path.to_path_buf(),
                time: String::new(),
                origin: String::new(),
                message: line.to_string(),
                lines: vec![line.to_string()],
            });
        }
    }
    if let Some(block) = current {
        blocks.push(block);
    }
    blocks
}

fn is_error_block(block: &LogBlock) -> bool {
    let origin = block.origin.to_ascii_lowercase();
    if origin.contains("error")
        || origin.contains("fatal")
        || origin.contains("exception")
        || origin.contains("unity/error")
        || origin.contains("unity/fatal")
        || origin.contains("unity/exception")
    {
        return true;
    }
    let text = block.lines.join("\n").to_ascii_lowercase();
    if text.lines().any(is_benign_error_line) {
        let filtered: String = text
            .lines()
            .filter(|line| !is_benign_error_line(line))
            .collect::<Vec<_>>()
            .join("\n");
        return looks_like_error_text(&filtered);
    }
    looks_like_error_text(&text)
}

fn looks_like_error_text(lower: &str) -> bool {
    const PHRASES: &[&str] = &[
        "script system error",
        "postvalidate of effect",
        "unhandled exception",
        "exception_access_violation",
        "assertion failed",
        "assert failed",
        "fatal error",
        "failed to load",
        "failed to initialize",
        "failed to open",
        "could not find",
        "could not open",
        "unable to load",
        "crash detected",
        "segmentation fault",
        "stack trace:",
        "panic:",
    ];
    if PHRASES.iter().any(|phrase| lower.contains(phrase)) {
        return true;
    }
    if lower.contains("error")
        && !lower.contains("no error")
        && !lower.contains("0 error")
        && !lower.contains("error_count: 0")
        && !lower.contains("errorcount: 0")
    {
        return true;
    }
    false
}

fn truncate_chars(value: &str, limit: usize) -> String {
    let mut output = String::new();
    for (index, ch) in value.chars().enumerate() {
        if index >= limit {
            output.push('…');
            break;
        }
        if ch == '\n' || ch == '\r' || ch == '\t' {
            output.push(' ');
        } else {
            output.push(ch);
        }
    }
    output
}

fn extract_source_paths(text: &str) -> Vec<String> {
    scan_source_locations(text)
        .into_iter()
        .map(|(path, _)| path)
        .collect()
}

/// Script locations with their line number, ready to show and to copy.
fn extract_source_locations(text: &str) -> Vec<String> {
    scan_source_locations(text)
        .into_iter()
        .map(|(path, line)| match line {
            Some(line) => format!("{path}:{line}"),
            None => path,
        })
        .collect()
}

/// The bare path of a `path:line` location.
fn location_path(location: &str) -> &str {
    match location.rsplit_once(':') {
        Some((path, line))
            if !line.is_empty() && line.chars().all(|value| value.is_ascii_digit()) =>
        {
            path
        }
        _ => location,
    }
}

fn scan_source_locations(text: &str) -> Vec<(String, Option<u32>)> {
    const ROOTS: &[&str] = &[
        "common/",
        "events/",
        "gui/",
        "localization/",
        "localisation/",
        "gfx/",
        "map_data/",
        "music/",
        "sound/",
        "dlc/",
        "game/",
    ];
    let mut found = Vec::new();
    let normalized = text.replace('\\', "/");
    let lower = normalized.to_ascii_lowercase();
    for root in ROOTS {
        let mut offset = 0usize;
        while let Some(found_at) = lower[offset..].find(root) {
            let start = offset + found_at;
            offset = start + root.len();
            let preceding = if start == 0 {
                None
            } else {
                lower[..start].chars().next_back()
            };
            if let Some(ch) = preceding {
                if !matches!(
                    ch,
                    ' ' | '\t' | '\n' | '\r' | '"' | '\'' | '(' | '[' | '\\' | '/'
                ) {
                    continue;
                }
            }
            let rest = &normalized[start..];
            let mut end = rest.len();
            let mut line = None;
            let mut chars = rest.char_indices().peekable();
            while let Some((index, ch)) = chars.next() {
                if ch.is_whitespace()
                    || matches!(
                        ch,
                        '"' | '\'' | '<' | '>' | '|' | '*' | '?' | ',' | ')' | ']' | ';'
                    )
                {
                    end = index;
                    break;
                }
                if ch == '(' || ch == '[' {
                    end = index;
                    break;
                }
                if ch == ':' {
                    if let Some((_, next)) = chars.peek() {
                        if next.is_ascii_digit() {
                            end = index;
                            let digits: String = rest[index + 1..]
                                .chars()
                                .take_while(|value| value.is_ascii_digit())
                                .collect();
                            line = digits.parse().ok();
                            break;
                        }
                    }
                }
            }
            let candidate =
                rest[..end].trim_matches(|ch: char| matches!(ch, '.' | ':' | ',' | ';'));
            if candidate.len() > root.len() {
                let normalized_candidate = candidate.trim_start_matches("./").to_string();
                if !found.iter().any(|(existing, _): &(String, Option<u32>)| {
                    existing.eq_ignore_ascii_case(&normalized_candidate)
                }) {
                    found.push((normalized_candidate, line));
                }
            }
        }
    }
    found
}

fn parse_mod_descriptor_fallback(path: &Path, game: &GameInstallation) -> Option<ModEntry> {
    let text = fs::read_to_string(path).ok()?;
    let mut name = String::new();
    let mut archive_path = None;
    let mut mod_path = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"').trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "name" => name = value.to_string(),
            "archive" => {
                archive_path =
                    Some(games::fs_util::expand_environment_variables(value)).map(PathBuf::from)
            }
            "path" => {
                mod_path =
                    Some(games::fs_util::expand_environment_variables(value)).map(PathBuf::from)
            }
            _ => {}
        }
    }
    let file_name = path.file_name()?.to_string_lossy().into_owned();
    let id = format!("mod/{file_name}");
    if name.is_empty() {
        name = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or(&file_name)
            .to_string();
    }
    Some(ModEntry {
        id: id.clone(),
        game_id: game.id.clone(),
        name,
        version: String::new(),
        supported_version: String::new(),
        path: mod_path,
        archive_path,
        thumbnail_path: None,
        size_bytes: 0,
        workshop_id: None,
        source: ModSource::Local,
        description: String::new(),
        tags: Vec::new(),
        enabled: false,
        in_playset: false,
        unregistered: false,
        warning: None,
    })
}

fn fallback_scan_mods(game: &GameInstallation) -> Vec<ModEntry> {
    let mut rows = Vec::new();
    for entry in fs::read_dir(&game.mod_path).into_iter().flatten().flatten() {
        let path = entry.path();
        if path
            .extension()
            .and_then(|value| value.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("mod"))
            .unwrap_or(false)
        {
            if let Some(row) = parse_mod_descriptor_fallback(&path, game) {
                rows.push(row);
            }
        }
    }
    rows
}

fn enabled_ids_from_load_file(game: &GameInstallation) -> Option<HashSet<String>> {
    let path = games::loadfile::load_file_path(game);
    if !path.is_file() {
        return None;
    }
    let content = games::loadfile::read_load_file(&path).ok()?;
    let mut ids = HashSet::new();
    for id in content
        .enabled_mods
        .iter()
        .chain(content.enabled_ugc.iter())
    {
        ids.insert(id.to_ascii_lowercase());
        if let Some(stripped) = id.strip_prefix("mod/") {
            ids.insert(stripped.to_ascii_lowercase());
        } else {
            ids.insert(format!("mod/{}", id.to_ascii_lowercase()));
        }
    }
    Some(ids)
}

fn mod_id_variants(entry: &ModEntry) -> Vec<String> {
    let mut variants = vec![entry.id.to_ascii_lowercase()];
    if let Some(file) = entry.id.strip_prefix("mod/") {
        variants.push(file.to_ascii_lowercase());
    } else {
        variants.push(format!("mod/{}.mod", entry.id.to_ascii_lowercase()));
    }
    variants
}

fn eligible_mods(game: &GameInstallation) -> Vec<ModCandidate> {
    let load_exists = games::loadfile::load_file_path(game).is_file();
    match mods::scan_mods(game, &[]) {
        Ok(rows) => {
            if load_exists {
                let enabled_ids = enabled_ids_from_load_file(game);
                rows.into_iter()
                    .filter(|row| {
                        if row.enabled {
                            return true;
                        }
                        enabled_ids
                            .as_ref()
                            .map(|ids| {
                                mod_id_variants(row)
                                    .iter()
                                    .any(|variant| ids.contains(variant))
                            })
                            .unwrap_or(false)
                    })
                    .map(|entry| ModCandidate {
                        entry,
                        enabled_known: true,
                    })
                    .collect()
            } else {
                rows.into_iter()
                    .map(|entry| ModCandidate {
                        entry,
                        enabled_known: false,
                    })
                    .collect()
            }
        }
        Err(_) => {
            let enabled_ids = enabled_ids_from_load_file(game);
            fallback_scan_mods(game)
                .into_iter()
                .filter(|row| {
                    if !load_exists {
                        return true;
                    }
                    enabled_ids
                        .as_ref()
                        .map(|ids| {
                            mod_id_variants(row)
                                .iter()
                                .any(|variant| ids.contains(variant))
                        })
                        .unwrap_or(false)
                })
                .map(|entry| ModCandidate {
                    entry,
                    enabled_known: load_exists,
                })
                .collect()
        }
    }
}

fn archive_entry_names(path: &Path, cache: &mut HashMap<String, Vec<String>>) -> Vec<String> {
    let key = norm_key(path);
    if let Some(existing) = cache.get(&key) {
        return existing.clone();
    }
    let names = crate::saves::zip::list_zip_entry_names(path, 0)
        .unwrap_or_default()
        .into_iter()
        .map(|name| name.replace('\\', "/").to_ascii_lowercase())
        .collect::<Vec<_>>();
    cache.insert(key, names.clone());
    names
}

fn matching_mods(
    block_text: &str,
    source_paths: &[String],
    candidates: &[ModCandidate],
    archive_cache: &mut HashMap<String, Vec<String>>,
) -> Vec<BlockMatch> {
    if candidates.is_empty() {
        return Vec::new();
    }
    let normalized_text = block_text.replace('\\', "/").to_ascii_lowercase();
    let mut matches = Vec::new();
    for candidate in candidates {
        let entry = &candidate.entry;
        let mut reasons = Vec::new();
        let mut path_hit = false;
        if let Some(mod_path) = &entry.path {
            for relative in source_paths {
                let relative_path = Path::new(relative);
                let direct_relative = relative_path.strip_prefix("game").unwrap_or(relative_path);
                if mod_path.join(relative).is_file() || mod_path.join(direct_relative).is_file() {
                    reasons.push(MatchReason::File(relative.clone()));
                    path_hit = true;
                }
            }
            let full_path = mod_path
                .to_string_lossy()
                .replace('\\', "/")
                .trim_end_matches('/')
                .to_ascii_lowercase();
            if full_path.len() >= 8 && normalized_text.contains(&full_path) {
                reasons.push(MatchReason::ModPath);
                path_hit = true;
            }
        }
        if let Some(archive) = &entry.archive_path {
            let entry_names = archive_entry_names(archive, archive_cache);
            for relative in source_paths {
                let normalized_relative = relative.trim_start_matches("game/").to_ascii_lowercase();
                let suffix = format!("/{normalized_relative}");
                if entry_names
                    .iter()
                    .any(|name| name == &normalized_relative || name.ends_with(&suffix))
                {
                    reasons.push(MatchReason::ArchiveEntry(relative.clone()));
                    path_hit = true;
                }
            }
            let archive_text = archive
                .to_string_lossy()
                .replace('\\', "/")
                .to_ascii_lowercase();
            if archive_text.len() >= 8 && normalized_text.contains(&archive_text) {
                reasons.push(MatchReason::ArchivePath);
                path_hit = true;
            }
        }
        let id_text = entry.id.to_ascii_lowercase();
        if id_text.len() >= 6 && normalized_text.contains(&id_text) {
            reasons.push(MatchReason::ModId);
        }
        if let Some(file_name) = entry
            .path
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
        {
            let folder = file_name.to_ascii_lowercase();
            if folder.chars().count() >= 5 && normalized_text.contains(&format!("/{folder}/")) {
                reasons.push(MatchReason::FolderName);
                path_hit = true;
            }
        }
        let name = entry.name.trim().to_ascii_lowercase();
        if name.chars().count() >= 4 && normalized_text.contains(&name) {
            reasons.push(MatchReason::ModName);
        }
        if !reasons.is_empty() {
            matches.push(BlockMatch {
                mod_entry: entry.clone(),
                reasons,
                path_hit,
                enabled_known: candidate.enabled_known,
            });
        }
    }
    matches.sort_by(|left, right| {
        right
            .path_hit
            .cmp(&left.path_hit)
            .then_with(|| left.mod_entry.name.cmp(&right.mod_entry.name))
    });
    matches
}

fn confidence_label(path_hit: bool, multiple: bool, enabled_known: bool) -> &'static str {
    if path_hit && !multiple && enabled_known {
        "high"
    } else if path_hit || multiple {
        "medium"
    } else {
        "low"
    }
}

fn finding_id(kind: &str, mod_id: Option<&str>, basis: &str) -> String {
    let hash = crate::games::fs_util::fnv1a64(
        format!("{kind}|{}|{basis}", mod_id.unwrap_or("-")).as_bytes(),
    );
    format!("crash-{hash:016x}")
}

fn parse_db_override(line: &str) -> Option<DbOverride> {
    let marker = "Overriding entry '";
    let start = line.find(marker)? + marker.len();
    let key_end = line[start..].find('\'')?;
    let key = line[start..start + key_end].trim().to_string();
    let database_marker = "for database '";
    let db_start = line.find(database_marker)? + database_marker.len();
    let db_end = line[db_start..].find('\'')?;
    let database = line[db_start..db_start + db_end].trim().to_string();
    let file_marker = "'file: ";
    let file_start = line.find(file_marker)? + file_marker.len();
    let (file_path, line_number) = match line[file_start..].rfind(" line ") {
        Some(relative) => {
            let path = line[file_start..file_start + relative].trim().to_string();
            let number_text = line[file_start + relative + 6..]
                .split('\'')
                .next()
                .unwrap_or("")
                .trim();
            let number = number_text.parse::<u32>().ok();
            (path.trim_end_matches('\'').to_string(), number)
        }
        None => (
            line[file_start..]
                .split('\'')
                .next()
                .unwrap_or("")
                .trim()
                .to_string(),
            None,
        ),
    };
    if key.is_empty() || file_path.is_empty() {
        return None;
    }
    Some(DbOverride {
        key,
        database: database.to_ascii_lowercase(),
        file_path,
        line: line_number,
    })
}

fn db_findings(
    log_path: &Path,
    text: &str,
    candidates: &[ModCandidate],
    archive_cache: &mut HashMap<String, Vec<String>>,
    findings: &mut Vec<RecordEvidence>,
) {
    let mut seen = HashSet::new();
    let mut emitted = 0usize;
    for line in text.lines() {
        let Some(record) = parse_db_override(line) else {
            continue;
        };
        let dedup_key = format!(
            "{}\u{1f}{}",
            record.key.to_ascii_lowercase(),
            record.database
        );
        if !seen.insert(dedup_key) {
            continue;
        }
        if findings.len() >= MAX_FINDINGS || emitted >= 12 {
            break;
        }
        let matches = matching_mods(
            line,
            std::slice::from_ref(&record.file_path),
            candidates,
            archive_cache,
        );
        let excerpt = truncate_chars(line.trim(), MAX_EXCERPT_CHARS);
        let mut sources = vec![record.file_path.clone()];
        if let Some(line) = record.line {
            if let Some(source) = sources.first_mut() {
                source.push(':');
                source.push_str(&line.to_string());
            }
        }
        findings.push(evidence(
            EvidenceKind::DatabaseOverride,
            &format!(
                "{}:{}:{}",
                record.database,
                record.key,
                record.line.unwrap_or_default()
            ),
            log_path,
            excerpt,
            sources,
            matches,
        ));
        emitted += 1;
    }
}

fn parse_crash_meta(text: &str) -> HashMap<String, String> {
    let mut values = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some(colon) = trimmed.find(':') else {
            continue;
        };
        let key = trimmed[..colon].trim();
        let value = trimmed[colon + 1..].trim().trim_matches('"').trim();
        if !key.is_empty() && !value.is_empty() {
            values.insert(key.to_string(), value.to_string());
        }
    }
    values
}

fn exception_text_summary(text: &str) -> (Option<String>, String) {
    let mut header = None;
    let mut app = None;
    let mut version = None;
    let mut excerpt = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if header.is_none()
            && (trimmed.contains("Unhandled Exception")
                || trimmed.to_ascii_lowercase().contains("exception"))
        {
            header = Some(trimmed.to_string());
        }
        if let Some(value) = trimmed.strip_prefix("Application:") {
            app = Some(value.trim().to_string());
        } else if let Some(value) = trimmed.strip_prefix("Version:") {
            version = Some(value.trim().to_string());
        }
        if excerpt.len() < 6 && !trimmed.starts_with("Stack Trace:") {
            excerpt.push(trimmed.to_string());
        }
    }
    let mut parts = Vec::new();
    if let Some(app) = app {
        parts.push(format!("程序 {app}"));
    }
    if let Some(version) = version {
        parts.push(format!("版本 {version}"));
    }
    let prefix = if parts.is_empty() {
        String::new()
    } else {
        format!("{}；", parts.join("，"))
    };
    (
        header,
        format!(
            "{prefix}{}",
            truncate_chars(&excerpt.join(" | "), MAX_EXCERPT_CHARS)
        ),
    )
}

fn bundle_inputs(bundle: &CrashBundle) -> Vec<(PathBuf, String)> {
    let mut paths = Vec::new();
    if let Some(path) = &bundle.exception_path {
        paths.push((path.clone(), "exception".to_string()));
    }
    if let Some(path) = &bundle.meta_path {
        paths.push((path.clone(), "crash_meta".to_string()));
    }
    paths.extend(
        bundle
            .log_paths
            .iter()
            .cloned()
            .map(|path| (path, "log".into())),
    );
    paths
}

fn live_analysis_inputs(game: &GameInstallation) -> Vec<(PathBuf, String)> {
    let mut live = collect_live_log_paths(game);
    let priority = |path: &Path| -> usize {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match name.as_str() {
            "error.log" => 0,
            "database_conflicts.log" => 1,
            "game.log" => 2,
            "debug.log" => 3,
            "system.log" => 4,
            "player.log" => 5,
            "sceneflow.log" => 6,
            "ui.log" => 7,
            _ => 20,
        }
    };
    sort_analysis_inputs(&mut live, priority);
    live
}

fn sort_analysis_inputs(inputs: &mut [(PathBuf, String)], priority: impl Fn(&Path) -> usize) {
    inputs.sort_by_cached_key(|(path, _)| {
        (
            priority(path),
            std::cmp::Reverse(modified_string(path)),
            path.clone(),
        )
    });
}

fn gather_analysis_inputs(game: &GameInstallation) -> Vec<(PathBuf, String)> {
    if let Some(bundle) = discover_crash_bundles(game).first() {
        let mut inputs = bundle_inputs(bundle);
        if bundle.log_paths.is_empty() {
            inputs.extend(
                live_analysis_inputs(game)
                    .into_iter()
                    .take(MAX_ANALYSIS_LOGS),
            );
        }
        return inputs;
    }
    live_analysis_inputs(game)
        .into_iter()
        .take(MAX_ANALYSIS_LOGS)
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum EvidenceKind {
    Exception,
    DatabaseOverride,
    ScriptError,
    LogError,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CandidateMatch {
    pub entry: ModEntry,
    pub reasons: Vec<MatchReason>,
    pub confidence: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum MatchReason {
    File(String),
    ArchiveEntry(String),
    ModPath,
    ArchivePath,
    ModId,
    FolderName,
    ModName,
}

impl MatchReason {
    fn description(&self) -> String {
        match self {
            Self::File(path) => format!("脚本文件命中 {path}"),
            Self::ArchiveEntry(path) => format!("压缩包条目命中 {path}"),
            Self::ModPath => "日志引用了 Mod 实际路径".into(),
            Self::ArchivePath => "日志引用了 Mod 压缩包路径".into(),
            Self::ModId => "日志引用了 Mod 标识".into(),
            Self::FolderName => "日志引用了 Mod 文件夹".into(),
            Self::ModName => "日志出现 Mod 名称".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecordEvidence {
    pub id: String,
    pub kind: EvidenceKind,
    pub path: PathBuf,
    pub excerpt: String,
    /// Script locations that point at the problem, `path:line` when known.
    pub sources: Vec<String>,
    pub candidates: Vec<CandidateMatch>,
}

impl EvidenceKind {
    fn title(self) -> &'static str {
        match self {
            Self::Exception => "检测到未处理的游戏崩溃",
            Self::DatabaseOverride => "Mod 数据库定义覆盖",
            Self::ScriptError => "疑似 Mod 脚本错误",
            Self::LogError => "日志中检测到错误",
        }
    }

    fn severity(self) -> &'static str {
        if self == Self::Exception {
            "critical"
        } else {
            "warning"
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CrashRecord {
    pub directory: Option<PathBuf>,
    pub name: String,
    pub modified: String,
    pub logs: Vec<LogFile>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RecordAnalysis {
    pub evidence: Vec<RecordEvidence>,
    pub unreadable: Vec<(PathBuf, String)>,
    pub skipped_logs: usize,
    pub truncated_logs: usize,
}

/// Document key of the last record index for one game.
pub fn records_cache_key(game_id: &str) -> String {
    format!("crash/{game_id}/records")
}

/// Document key of one record's cached analysis.
///
/// The key is stable per record, so the cache keeps at most one entry per
/// record. Invalidation happens through the fingerprint stored beside the
/// analysis, not through the key.
pub fn analysis_cache_key(game_id: &str, record: &CrashRecord) -> String {
    let identity = record
        .directory
        .as_ref()
        .map(|directory| directory.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| "live".to_string());
    format!(
        "crash/{game_id}/analysis/{:016x}",
        crate::games::fs_util::fnv1a64(identity.as_bytes())
    )
}

/// Fingerprint of everything one analysis depends on: the record's files
/// (path, size, modified) and the mod catalog snapshot (id, enabled,
/// directory, archive). A changed fingerprint means the cached analysis is
/// stale.
pub fn analysis_fingerprint(record: &CrashRecord, mods: &[ModEntry]) -> u64 {
    let mut source = String::new();
    if let Some(directory) = &record.directory {
        source.push_str(&directory.to_string_lossy());
    }
    source.push('\n');
    for log in &record.logs {
        source.push_str(&format!(
            "{}\t{}\t{}\n",
            log.path.display(),
            log.size_bytes,
            log.modified
        ));
    }
    for entry in mods {
        source.push_str(&format!(
            "{}\t{}\t{:?}\t{:?}\n",
            entry.id, entry.enabled, entry.path, entry.archive_path
        ));
    }
    crate::games::fs_util::fnv1a64(source.as_bytes())
}

/// A cached analysis together with the fingerprint it was computed from.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CachedAnalysis {
    pub fingerprint: u64,
    pub analysis: RecordAnalysis,
}

fn record_logs(
    inputs: Vec<(PathBuf, String)>,
    root: &Path,
    from_crash_bundle: bool,
) -> Vec<LogFile> {
    let mut seen = HashSet::new();
    inputs
        .into_iter()
        .filter(|(path, _)| seen.insert(norm_key(path)))
        .take(MAX_LISTED_LOGS)
        .map(|(path, kind)| {
            let name = path
                .strip_prefix(root)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .or_else(|| path.file_name().map(|p| p.to_string_lossy().into_owned()))
                .unwrap_or_default();
            log_file_from_path(&path, name, &kind, from_crash_bundle)
        })
        .collect()
}

/// Catalog records without opening or scanning log contents.
pub fn list_records(game: &GameInstallation) -> AppResult<Vec<CrashRecord>> {
    let mut records = discover_crash_bundles(game)
        .into_iter()
        .map(|bundle| {
            let mut inputs = bundle_inputs(&bundle);
            sort_analysis_inputs(&mut inputs, |path| {
                match path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "exception.txt" | "meta.yml" | "meta.yaml" => 0,
                    "error.log" | "database_conflicts.log" => 1,
                    _ => 2,
                }
            });
            if let Some(path) = bundle.minidump_path {
                inputs.push((path, "minidump".into()));
            }
            CrashRecord {
                logs: record_logs(inputs, &bundle.directory, true),
                directory: Some(bundle.directory),
                name: bundle.name,
                modified: bundle.modified,
            }
        })
        .collect::<Vec<_>>();
    let logs = record_logs(live_analysis_inputs(game), &game.user_data_dir, false);
    if !logs.is_empty() {
        records.push(CrashRecord {
            directory: None,
            name: String::new(),
            modified: logs
                .iter()
                .map(|log| &log.modified)
                .max()
                .cloned()
                .unwrap_or_default(),
            logs,
        });
    }
    Ok(records)
}

pub fn analyze_record(game: &GameInstallation, record: &CrashRecord) -> RecordAnalysis {
    let selected = record
        .logs
        .iter()
        .filter(|log| log.kind != "minidump")
        .take(MAX_ANALYSIS_LOGS)
        .map(|log| (log.path.clone(), log.kind.clone()))
        .collect::<Vec<_>>();
    let skipped = record
        .logs
        .iter()
        .filter(|log| log.kind != "minidump")
        .count()
        .saturating_sub(selected.len());
    let mut result = analyze_inputs(game, &selected);
    result.skipped_logs = skipped;
    result
}

fn evidence(
    kind: EvidenceKind,
    basis: &str,
    path: &Path,
    excerpt: String,
    sources: Vec<String>,
    matches: Vec<BlockMatch>,
) -> RecordEvidence {
    let multiple = matches.len() > 1;
    RecordEvidence {
        id: finding_id(kind.title(), None, &format!("{}:{basis}", path.display())),
        kind,
        path: path.to_path_buf(),
        excerpt,
        sources,
        candidates: matches
            .into_iter()
            .map(|matched| CandidateMatch {
                confidence: confidence_label(matched.path_hit, multiple, matched.enabled_known)
                    .to_string(),
                entry: matched.mod_entry,
                reasons: matched.reasons,
            })
            .collect(),
    }
}

fn analyze_inputs(game: &GameInstallation, inputs: &[(PathBuf, String)]) -> RecordAnalysis {
    let mut result = RecordAnalysis::default();
    if inputs.is_empty() {
        return result;
    }
    let candidates = eligible_mods(game);
    let mut archive_cache = HashMap::new();
    let mut findings: Vec<RecordEvidence> = Vec::new();
    let mut meta_text = String::new();
    let mut error_blocks: Vec<LogBlock> = Vec::new();
    let mut db_conflict_inputs: Vec<(PathBuf, String)> = Vec::new();
    let mut exception_input: Option<(PathBuf, String)> = None;

    for (path, kind) in inputs {
        if kind == "minidump" {
            continue;
        }
        let text = match read_file_tail(path, MAX_LOG_TAIL_BYTES) {
            Ok(text) => text,
            Err(error) => {
                result.unreadable.push((path.clone(), error.to_string()));
                continue;
            }
        };
        if fs::metadata(path).is_ok_and(|metadata| metadata.len() > MAX_LOG_TAIL_BYTES) {
            result.truncated_logs += 1;
        }
        if kind == "crash_meta" {
            meta_text.push_str(&text);
            meta_text.push('\n');
            continue;
        }
        if kind == "exception" {
            exception_input = Some((path.clone(), text));
            continue;
        }
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if filename == "database_conflicts.log" {
            db_conflict_inputs.push((path.clone(), text));
            continue;
        }
        for block in parse_log_blocks(path, &text) {
            if is_error_block(&block) {
                error_blocks.push(block);
            }
        }
    }

    // Deduplicate errors repeated across logs, retaining the highest-priority
    // (first) source file and count of occurrences.
    let mut seen_errors: HashMap<String, (usize, LogBlock)> = HashMap::new();
    let mut order = Vec::new();
    for block in error_blocks {
        let signature = format!(
            "{}|{}|{}",
            block.time,
            block.origin,
            block
                .lines
                .first()
                .cloned()
                .unwrap_or_else(|| block.message.clone())
        );
        if let Some((count, existing)) = seen_errors.get_mut(&signature) {
            if norm_key(&block.file) != norm_key(&existing.file) {
                *count += 1;
            }
        } else {
            order.push(signature.clone());
            seen_errors.insert(signature, (1, block));
        }
    }

    let meta = parse_crash_meta(&meta_text);
    for (path, text) in &db_conflict_inputs {
        db_findings(path, text, &candidates, &mut archive_cache, &mut findings);
    }

    if let Some((path, text)) = exception_input {
        let (header, summary) = exception_text_summary(&text);
        if header.is_some() || !summary.trim().is_empty() {
            let mut match_text = text.clone();
            match_text.push('\n');
            match_text.push_str(&meta_text);
            let locations = extract_source_locations(&match_text);
            let source_paths = locations
                .iter()
                .map(|location| location_path(location).to_string())
                .collect::<Vec<_>>();
            let matches =
                matching_mods(&match_text, &source_paths, &candidates, &mut archive_cache);
            let meta_summary = meta
                .get("AppName")
                .or_else(|| meta.get("AppVersion"))
                .map(|value| format!("（{value}）"))
                .unwrap_or_default();
            let base = format!(
                "崩溃包 {}：{}{meta_summary}；摘要: {summary}",
                path.parent()
                    .and_then(|parent| parent.file_name())
                    .and_then(|name| name.to_str())
                    .unwrap_or("crash"),
                header.unwrap_or_else(|| "未解析出异常码".to_string())
            );
            findings.push(evidence(
                EvidenceKind::Exception,
                &truncate_chars(&text, 120),
                &path,
                base,
                locations,
                matches,
            ));
        }
    }

    for signature in order {
        if findings.len() >= MAX_FINDINGS {
            break;
        }
        let Some((occurrences, block)) = seen_errors.get(&signature) else {
            continue;
        };
        let block_text = block.lines.join("\n");
        let excerpt = truncate_chars(
            block.lines.first().unwrap_or(&block.message),
            MAX_EXCERPT_CHARS,
        );
        let locations = extract_source_locations(&block_text);
        let source_paths = locations
            .iter()
            .map(|location| location_path(location).to_string())
            .collect::<Vec<_>>();
        let matches = matching_mods(&block_text, &source_paths, &candidates, &mut archive_cache);
        let count_note = if *occurrences > 1 {
            format!("；跨日志重复 {occurrences} 次")
        } else {
            String::new()
        };
        let base = format!("证据: {excerpt}{count_note}");
        let kind = if source_paths.is_empty() {
            EvidenceKind::LogError
        } else {
            EvidenceKind::ScriptError
        };
        findings.push(evidence(
            kind,
            &signature,
            &block.file,
            base,
            locations,
            matches,
        ));
    }

    findings.sort_by_key(|finding| finding.kind != EvidenceKind::Exception);
    findings.truncate(MAX_FINDINGS);
    result.evidence = findings;
    result
}

/// Analyze the default record, retaining the flat contract used by diagnostics and MCP.
pub fn analyze_crash(game: &GameInstallation, _data_root: &Path) -> AppResult<Vec<CrashFinding>> {
    let analysis = analyze_inputs(game, &gather_analysis_inputs(game));
    let mut findings = Vec::new();
    for item in analysis.evidence {
        let location = if item.sources.is_empty() {
            String::new()
        } else {
            format!("；来源: {}", item.sources.join(", "))
        };
        if item.candidates.is_empty() {
            findings.push(CrashFinding {
                id: item.id,
                title: item.kind.title().into(),
                detail: format!("{}{location}；未定位到已启用 Mod", item.excerpt),
                severity: item.kind.severity().into(),
                mod_id: None,
                mod_name: None,
                evidence_path: Some(item.path),
                confidence: "low".into(),
            });
            continue;
        }
        let summary = item
            .candidates
            .iter()
            .map(|candidate| candidate.entry.name.as_str())
            .collect::<Vec<_>>()
            .join(" / ");
        for candidate in item.candidates {
            let reasons = candidate
                .reasons
                .iter()
                .map(MatchReason::description)
                .collect::<Vec<_>>()
                .join("、");
            findings.push(CrashFinding {
                id: finding_id(
                    item.kind.title(),
                    Some(candidate.entry.id.as_str()),
                    &item.id,
                ),
                title: item.kind.title().into(),
                detail: format!(
                    "候选 Mod: {}；命中原因: {reasons}；全部候选: {summary}；{}{location}",
                    candidate.entry.name, item.excerpt
                ),
                severity: item.kind.severity().into(),
                mod_id: Some(candidate.entry.id),
                mod_name: Some(candidate.entry.name),
                evidence_path: Some(item.path.clone()),
                confidence: candidate.confidence.into(),
            });
        }
    }
    findings.sort_by_key(|finding| {
        (
            finding.severity != "critical",
            match finding.confidence.as_str() {
                "high" => 0,
                "medium" => 1,
                _ => 2,
            },
        )
    });
    findings.truncate(MAX_FINDINGS);
    Ok(findings)
}

/// Convenience wrapper that resolves an installed game by id.
pub fn analyze_crash_by_id(game_id: &str, data_root: &Path) -> AppResult<Vec<CrashFinding>> {
    let Some(game) = games::probe_game(game_id)? else {
        return Ok(Vec::new());
    };
    analyze_crash(&game, data_root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_paradox_and_unity_headers() {
        let paradox =
            parse_paradox_header("[12:34:56][error.cpp:42]: Script system error").unwrap();
        assert_eq!(paradox.0, "12:34:56");
        assert_eq!(paradox.1, "error.cpp:42");
        assert_eq!(paradox.2, "Script system error");
        let unity =
            parse_unity_header("[2026-12-18 12:34:56,789] [ERROR] NullReferenceException").unwrap();
        assert_eq!(unity.1, "Unity/ERROR");
        assert_eq!(unity.2, "NullReferenceException");
    }

    #[test]
    fn extracts_script_paths_and_db_overrides() {
        let paths = extract_source_paths(
            "Script location: common/scripted_effects/foo.txt:123, events\\bar.txt:4",
        );
        assert!(paths.contains(&"common/scripted_effects/foo.txt".to_string()));
        assert!(paths.contains(&"events/bar.txt".to_string()));
        let locations = extract_source_locations(
            "Script location: common/scripted_effects/foo.txt:123, events\\bar.txt:4",
        );
        assert!(locations.contains(&"common/scripted_effects/foo.txt:123".to_string()));
        assert!(locations.contains(&"events/bar.txt:4".to_string()));
        let record = parse_db_override(
            "Overriding entry 'foo' for database 'common/landed_titles' in 'file: common/x.txt line 12'",
        )
        .unwrap();
        assert_eq!(record.key, "foo");
        assert_eq!(record.database, "common/landed_titles");
        assert_eq!(record.file_path, "common/x.txt");
        assert_eq!(record.line, Some(12));
    }

    #[test]
    fn clean_log_text_is_not_an_error() {
        assert!(!looks_like_error_text(
            "initialized graphics backend successfully\n0 errors"
        ));
        assert!(looks_like_error_text("script system error: bad effect"));
    }
}
