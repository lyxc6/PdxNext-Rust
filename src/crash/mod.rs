//! Read-only, local crash and log analysis.
//!
//! The module locates game logs and crash bundles (`exception.txt`, `meta.yml`,
//! `minidump.dmp`, snapshot logs), classifies evidence with deterministic
//! rules, attributes evidence to enabled mods, and separates current-run crash
//! evidence from historical records and ordinary hints. It never modifies the
//! game or user data directory, never starts a game, and performs no network,
//! AI, MCP or translation calls.

use crate::contracts::{AppError, AppResult, CrashFinding, GameInstallation, ModEntry, ModSource};
use crate::games::{self, fs_util::norm_key};
use crate::mods;
use crate::saves::container::format_system_time;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub mod diff;
pub mod index;
pub mod model;
pub mod report;
pub(crate) mod rules;
pub mod snapshot;
pub mod troubleshoot;

pub use model::{
    AnalysisSupplement, AnalysisVerdict, CachedAnalysis, CandidateMatch, CrashContext,
    CrashBundle, CrashRecord, Definition, EvidenceKind, EvidenceRef, EvidenceStrength,
    FindingSeverity, IndexedFile, IndexedGame, IndexedMod, LogFile, LogRole, MatchReason,
    ModIssue, ModIssueKind, ProcessScope, RecordAnalysis, RecordEvidence, RecordKind,
    RecordNotice, RuleCode, ScanScope, SupplementSource,
};
pub use report::{export_redacted_report, redact_for_report, render_redacted_report};

pub const DEFAULT_LOG_TAIL_BYTES: u64 = 256 * 1024;
pub const MAX_LOG_TAIL_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LISTED_LOGS: usize = 80;
const MAX_ANALYSIS_LOGS: usize = 8;
const MAX_FINDINGS: usize = 40;
const MAX_EXCERPT_CHARS: usize = 420;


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
    let role = log_role_from_kind(kind, from_crash_bundle);
    LogFile {
        name,
        path: path.to_path_buf(),
        size_bytes,
        modified,
        kind: kind.to_string(),
        from_crash_bundle,
        error_count: 0,
        role,
        process_scope: process_scope_for(path, from_crash_bundle, role),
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

/// Convert a troubleshooting session into neutral advisories. Session results
/// are correlations/experiments, never direct evidence of a crash.
pub fn supplements_from_troubleshoot(
    game: &GameInstallation,
    session: &troubleshoot::TroubleshootSession,
    record: &CrashRecord,
) -> Vec<AnalysisSupplement> {
    let mut output = Vec::new();
    let mut files = Vec::new();
    if let Some(path) = &session.load_file_path {
        files.push(EvidenceRef {
            path: path.clone(),
            line: 0,
        });
    }
    if files.is_empty() {
        if let Some(first) = record.logs.first() {
            files.push(EvidenceRef {
                path: first.path.clone(),
                line: 0,
            });
        }
    }
    for finding in &session.findings {
        let summary = redact_for_report(
            &format!(
                "排障会话候选：{}（置信度 {}；依据：{}）；这是隔离试验的相关性结论，不是崩溃因果证明。",
                finding.names.join("、"),
                finding.confidence,
                finding.basis.join("；")
            ),
            game,
        );
        output.push(canonicalize_supplement(AnalysisSupplement {
            source: SupplementSource::Troubleshooting,
            code: "troubleshoot_candidate".to_string(),
            title: "隔离排障候选".to_string(),
            summary: summary.clone(),
            recommendation: "在独立的排障播放集中继续分组复验，并核对运行差异；不要把候选直接当作已确认原因。".to_string(),
            strength: EvidenceStrength::Indirect,
            severity: if session.status == troubleshoot::SessionStatus::Completed {
                FindingSeverity::Warning
            } else {
                FindingSeverity::Info
            },
            is_crash: false,
            files: files.clone(),
            mod_ids: finding.mod_ids.clone(),
            mod_names: finding.names.clone(),
            dedupe_key: format!(
                "troubleshoot:{}:{}:{}",
                session.id,
                finding.mod_ids.join(","),
                finding.confidence
            ),
            evidence: finding.basis.clone(),
        }));
    }
    for warning in &session.warnings {
        let summary = redact_for_report(warning, game);
        output.push(canonicalize_supplement(AnalysisSupplement {
            source: SupplementSource::Troubleshooting,
            code: "troubleshoot_warning".to_string(),
            title: "排障会话提示".to_string(),
            summary: summary.clone(),
            recommendation: "该提示来自排障会话，不等同于崩溃结论；请先补齐缺失信息再继续验证。".to_string(),
            strength: EvidenceStrength::Unknown,
            severity: FindingSeverity::Info,
            is_crash: false,
            files: files.clone(),
            mod_ids: Vec::new(),
            mod_names: Vec::new(),
            dedupe_key: format!("troubleshoot-warning:{}:{}", session.id, summary),
            evidence: vec![summary],
        }));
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
    if crate::mods::cities1::is_cities1(game) {
        return mods::scan_mods(game, &[])
            .unwrap_or_default()
            .into_iter()
            .map(|entry| ModCandidate {
                enabled_known: entry.warning.as_deref().is_none_or(|w| !w.contains("写操作已禁用") && !w.contains("无法读取实际启用状态")),
                entry,
            })
            .collect();
    }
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

/// Document key of the last record index for one game.
pub fn records_cache_key(game_id: &str) -> String {
    format!("crash/{game_id}/records")
}

/// Document key of one record's cached analysis.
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

/// Fingerprint of everything one analysis depends on. The version prefix
/// intentionally invalidates caches written by older rule engines.
pub fn analysis_fingerprint(record: &CrashRecord, mods: &[ModEntry]) -> u64 {
    let mut source = String::from("crash-rules-v2\n");
    if let Some(directory) = &record.directory {
        source.push_str(&directory.to_string_lossy());
    }
    source.push('\n');
    source.push_str(&format!("{:?}|{}\n", record.kind, record.has_crash_artifact));
    for log in &record.logs {
        source.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\n",
            log.path.display(),
            log.size_bytes,
            log.modified,
            log.kind,
            log.from_crash_bundle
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
            let mut log = log_file_from_path(&path, name, &kind, from_crash_bundle);
            log.role = log_role_from_kind(&kind, from_crash_bundle);
            log.process_scope = if kind == "previous_log" {
                ProcessScope::PreviousProcess
            } else {
                process_scope_for(&path, from_crash_bundle, log.role)
            };
            log
        })
        .collect()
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

fn live_inputs_with_previous(game: &GameInstallation) -> Vec<(PathBuf, String)> {
    let mut inputs = Vec::new();
    for (path, kind) in live_analysis_inputs(game) {
        let previous = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                let lower = name.to_ascii_lowercase();
                lower.contains("prev") || lower.contains("previous")
            });
        let kind = if previous {
            "previous_log".to_string()
        } else if kind == "log"
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case("database_conflicts.log"))
        {
            "db_conflicts".to_string()
        } else {
            kind
        };
        inputs.push((path, kind));
    }
    // Current-process logs are analyzed first; previous logs remain available
    // but are routed to historical evidence.
    inputs.sort_by_key(|(path, kind)| {
        (kind == "previous_log", modified_string(path), path.clone())
    });
    inputs
}

/// Catalog records without opening or scanning log contents.
pub fn list_records(game: &GameInstallation) -> AppResult<Vec<CrashRecord>> {
    let mut records = discover_crash_bundles(game)
        .into_iter()
        .map(|bundle| {
            let inputs = bundle_inputs(&bundle);
            let has_crash_artifact =
                bundle.exception_path.is_some() || bundle.minidump_path.is_some();
            let mut logs = record_logs(inputs, &bundle.directory, true);
            if let Some(path) = bundle.minidump_path {
                let mut log = log_file_from_path(
                    &path,
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("minidump.dmp")
                        .to_string(),
                    "minidump",
                    true,
                );
                log.role = LogRole::Minidump;
                log.process_scope = ProcessScope::Unknown;
                logs.push(log);
            }
            CrashRecord {
                logs,
                directory: Some(bundle.directory),
                name: bundle.name,
                modified: bundle.modified,
                kind: RecordKind::CrashBundle,
                has_crash_artifact,
            }
        })
        .collect::<Vec<_>>();
    let live_inputs = live_inputs_with_previous(game);
    let logs = record_logs(live_inputs, &game.user_data_dir, false);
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
            kind: RecordKind::CurrentLogs,
            has_crash_artifact: false,
        });
    }
    Ok(records)
}

/// Backward-compatible single-record entry point. It analyzes only the files
/// listed in `record` and never touches another record's directory.
pub fn analyze_record(game: &GameInstallation, record: &CrashRecord) -> RecordAnalysis {
    analyze_record_with_supplements(game, record, &[])
}

/// Analyze one record plus optional deterministic supplements from the Mod
/// index, run-diff and troubleshooting modules.
pub fn analyze_record_with_supplements(
    game: &GameInstallation,
    record: &CrashRecord,
    supplements: &[AnalysisSupplement],
) -> RecordAnalysis {
    let text_logs: Vec<&LogFile> = record
        .logs
        .iter()
        .filter(|log| log.kind != "minidump" && log.role != LogRole::Minidump)
        .collect();
    let selected: Vec<(PathBuf, String, ProcessScope)> = text_logs
        .iter()
        .take(MAX_ANALYSIS_LOGS)
        .map(|log| {
            let scope = if log.process_scope == ProcessScope::PreviousProcess
                || log.kind == "previous_log"
            {
                ProcessScope::PreviousProcess
            } else if log.process_scope != ProcessScope::Unknown {
                log.process_scope
            } else if record.kind == RecordKind::CrashBundle {
                ProcessScope::CrashSnapshot
            } else {
                process_scope_for(&log.path, false, log.role)
            };
            (log.path.clone(), log.kind.clone(), scope)
        })
        .collect();
    let skipped = text_logs.len().saturating_sub(selected.len());
    let artifact = record.has_crash_artifact
        || record
            .logs
            .iter()
            .any(|log| log.role == LogRole::CrashException || log.role == LogRole::Minidump);
    analyze_inputs(
        game,
        Some(record),
        &selected,
        skipped,
        artifact,
        supplements,
    )
}

fn analyze_inputs(
    game: &GameInstallation,
    record: Option<&CrashRecord>,
    inputs: &[(PathBuf, String, ProcessScope)],
    skipped: usize,
    has_crash_artifact: bool,
    supplements: &[AnalysisSupplement],
) -> RecordAnalysis {
    let mut result = RecordAnalysis::default();
    let record_kind = record.map(|value| value.kind).unwrap_or(RecordKind::CurrentLogs);
    result.record_kind = record_kind;
    result.has_crash_artifact = has_crash_artifact;
    result.scope.max_bytes_per_file = MAX_LOG_TAIL_BYTES;
    result.scope.max_files = MAX_ANALYSIS_LOGS;
    result.scope.max_findings = MAX_FINDINGS;
    result.scope.files_in_scope = inputs.len() + skipped;
    result.scope.files_skipped = skipped;
    result.skipped_logs = skipped;
    result.scope.files_discovered = record
        .map(|value| value.logs.len().max(inputs.len() + skipped))
        .unwrap_or(inputs.len() + skipped);

    if inputs.is_empty() && supplements.is_empty() && !has_crash_artifact {
        result.scope.tail_relative_line_numbers = false;
        result.verdict = AnalysisVerdict::NoEvidence;
        result.summary = "未发现崩溃包或可分析的日志文件，无法给出结论。".to_string();
        result.recommendations.push(
            "确认游戏已产生当前日志或崩溃包，再重新分析；不要仅凭空记录判断游戏正常或崩溃。"
                .to_string(),
        );
        result.insufficient_evidence = true;
        return result;
    }

    let candidates = eligible_mods(game);
    let mut archive_cache = HashMap::new();
    let mut meta_text = String::new();
    let mut crash_context = CrashContext::default();
    crash_context.directory = record.and_then(|value| value.directory.clone());
    let mut meta: HashMap<String, String> = HashMap::new();
    let mut occurrences: BTreeMap<String, (rules::ParsedBlock, rules::RuleMatch, HashMap<String, usize>, Vec<EvidenceRef>)> = BTreeMap::new();
    let mut db_override_map: BTreeMap<String, (DbOverride, HashMap<String, usize>, Vec<EvidenceRef>)> = BTreeMap::new();
    let mut previous_blocks: Vec<(rules::ParsedBlock, rules::RuleMatch)> = Vec::new();

    for (path, kind, scope) in inputs {
        result.scope.files_scanned += 1;
        let text = match read_file_tail(path, MAX_LOG_TAIL_BYTES) {
            Ok(text) => text,
            Err(error) => {
                result.unreadable.push((path.clone(), error.to_string()));
                continue;
            }
        };
        let length = fs::metadata(path).map(|metadata| metadata.len()).unwrap_or(0);
        let truncated = length > MAX_LOG_TAIL_BYTES;
        result.scope.bytes_read = result
            .scope
            .bytes_read
            .saturating_add(length.min(MAX_LOG_TAIL_BYTES));
        if truncated {
            result.truncated_logs += 1;
        }
        if kind == "crash_meta" {
            meta_text.push_str(&text);
            meta_text.push('\n');
            meta = parse_crash_meta(&meta_text);
            continue;
        }
        if kind == "exception" {
            if has_crash_artifact || !text.trim().is_empty() {
                result.has_crash_artifact = true;
                if let Some((rule, info, block)) = parse_exception_for_rules(path, &text, 0) {
                    if let Some(code) = &info.code {
                        crash_context.code = Some(code.clone());
                    }
                    crash_context.name = info.name.clone().or(crash_context.name);
                    crash_context.address = info.address.clone();
                    crash_context.timestamp = info.timestamp.clone();
                    crash_context.app_name = info.app_name.clone();
                    crash_context.app_version = info.version.clone();
                    let file_key = norm_key(path);
                    let entry = occurrences.entry(dedupe_signature_for_exception(&info, &rule)).or_insert_with(|| {
                        (block.clone(), rule.clone(), HashMap::new(), Vec::new())
                    });
                    *entry.2.entry(file_key).or_insert(0) += 1;
                    // Keep every exception line: stack entries carry the
                    // script paths and line numbers used for attribution.
                    for line in &block.lines {
                        if !entry.3.iter().any(|r| same_ref(r, path, line.number)) {
                            entry.3.push(EvidenceRef {
                                path: path.clone(),
                                line: line.number,
                            });
                        }
                    }
                }
            }
            continue;
        }
        if kind == "db_conflicts" || is_database_conflicts_path(path) {
            for (line_number, line) in text.lines().enumerate() {
                let Some(record_override) = parse_db_override(line) else {
                    continue;
                };
                let key = format!(
                    "{}\u{1f}{}",
                    record_override.key.to_ascii_lowercase(),
                    record_override.database
                );
                let entry = db_override_map.entry(key).or_insert_with(|| {
                    (record_override.clone(), HashMap::new(), Vec::new())
                });
                *entry.1.entry(norm_key(path)).or_insert(0) += 1;
                let evidence_line = record_override.line.map(|value| value as usize).unwrap_or(line_number + 1);
                if !entry.2.iter().any(|r| same_ref(r, path, evidence_line)) {
                    entry.2.push(EvidenceRef {
                        path: path.clone(),
                        line: evidence_line,
                    });
                }
            }
            continue;
        }
        let historical_file = *scope == ProcessScope::PreviousProcess
            || path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    let lower = name.to_ascii_lowercase();
                    lower.contains("prev") || lower.contains("previous")
                });
        let parsed = rules::parse_log_blocks(path, &text, 0);
        for block in parsed {
            let Some(rule) = rules::classify_block(&block) else {
                continue;
            };
            if historical_file {
                previous_blocks.push((block, rule));
                continue;
            }
            let signature = rules::dedupe_signature(&block, rule.code);
            let file_key = norm_key(path);
            let entry = occurrences.entry(signature).or_insert_with(|| {
                (block.clone(), rule.clone(), HashMap::new(), Vec::new())
            });
            *entry.2.entry(file_key).or_insert(0) += 1;
            if !entry.3.iter().any(|r| same_ref(r, path, block.line)) {
                entry.3.push(EvidenceRef {
                    path: path.clone(),
                    line: block.line,
                });
            }
            // Keep the earliest (first) source as the primary block.
            if block.line < entry.0.line && path == &entry.0.file {
                entry.0 = block;
            }
        }
    }

    if crash_context.app_name.is_none() {
        crash_context.app_name = meta.get("AppName").cloned();
    }
    if crash_context.app_version.is_none() {
        crash_context.app_version = meta.get("AppVersion").cloned();
    }
    if crash_context.code.is_none() {
        crash_context.code = meta.get("ExceptionCode").cloned();
    }
    if crash_context.code.is_some()
        || crash_context.name.is_some()
        || crash_context.app_name.is_some()
        || crash_context.app_version.is_some()
        || crash_context.timestamp.is_some()
    {
        result.crash = Some(crash_context);
    }

    let mut current_evidence = Vec::new();
    let mut historic_evidence = Vec::new();
    let mut advisories: Vec<RecordNotice> = Vec::new();

    // Database override hints. They are Info/Hint evidence (kept for the
    // existing UI and legacy flat contract) and are also listed as advisories.
    for (_key, (override_record, per_file, files)) in db_override_map {
        let basis = format!(
            "{}:{}:{}",
            override_record.database,
            override_record.key,
            override_record.line.unwrap_or_default()
        );
        let excerpt = format!(
            "Overriding entry '{}' for database '{}' in 'file: {} line {}'",
            override_record.key,
            override_record.database,
            override_record.file_path,
            override_record.line.unwrap_or_default()
        );
        let mut source_locations = vec![override_record.file_path.clone()];
        if let Some(line) = override_record.line {
            if let Some(source) = source_locations.first_mut() {
                source.push(':');
                source.push_str(&line.to_string());
            }
        }
        let matches = matching_mods(
            &excerpt,
            std::slice::from_ref(&override_record.file_path),
            &candidates,
            &mut archive_cache,
        );
        let primary = files.first().cloned().unwrap_or_else(|| EvidenceRef {
            path: PathBuf::new(),
            line: override_record.line.unwrap_or(0) as usize,
        });
        let template = rules::templates(RuleCode::DatabaseOverrideNotice, &truncate_chars(&excerpt, MAX_EXCERPT_CHARS));
        let rule = rules::RuleMatch {
            code: RuleCode::DatabaseOverrideNotice,
            kind: EvidenceKind::DatabaseOverride,
            is_crash: false,
            strength: EvidenceStrength::Hint,
            severity: FindingSeverity::Info,
            summary: template.0,
            recommendation: template.1,
        };
        let mut item = evidence_from_rule(
            &primary.path,
            primary.line,
            &rule,
            truncate_chars(&excerpt, MAX_EXCERPT_CHARS),
            source_locations,
            matches,
            &basis,
        );
        item.files = files;
        item.occurrences = per_file.values().copied().max().unwrap_or(1);
        item.summary = format!(
            "检测到数据库定义覆盖提示（普通覆盖不是崩溃）：{} 覆盖 {} 的定义 {}。",
            override_record.file_path, override_record.database, override_record.key
        );
        let mod_names = item.candidates.iter().map(|c| c.entry.name.clone()).collect();
        advisories.push(RecordNotice {
            code: RuleCode::DatabaseOverrideNotice,
            path: primary.path.clone(),
            line: primary.line,
            summary: item.summary.clone(),
            recommendation: item.recommendation.clone(),
            severity: FindingSeverity::Info,
            strength: EvidenceStrength::Hint,
            mod_names,
        });
        current_evidence.push(item);
    }

    for (block, rule, per_file, files) in occurrences.values() {
        let block_text = block.text();
        let excerpt = truncate_chars(
            block.lines.first().map(|l| l.text.as_str()).unwrap_or(&block.message),
            MAX_EXCERPT_CHARS,
        );
        let source_locations = extract_source_locations(&block_text);
        let source_paths = source_location_paths(&source_locations);
        let matches = matching_mods(&block_text, &source_paths, &candidates, &mut archive_cache);
        let mut item = evidence_from_rule(
            &block.file,
            block.line,
            rule,
            excerpt,
            source_locations,
            matches,
            &format!("{}:{}", rule.code.as_str(), block.line),
        );
        item.files = files.clone();
        item.occurrences = per_file.values().copied().max().unwrap_or(1);
        if rule.code == RuleCode::ModVersionNotice {
            let mod_names = item.candidates.iter().map(|c| c.entry.name.clone()).collect();
            advisories.push(RecordNotice {
                code: rule.code,
                path: item.path.clone(),
                line: item.line,
                summary: item.summary.clone(),
                recommendation: item.recommendation.clone(),
                severity: FindingSeverity::Info,
                strength: EvidenceStrength::Hint,
                mod_names,
            });
            continue;
        }
        current_evidence.push(item);
    }

    // Historical evidence is classified the same way but never contributes to
    // the current record's verdict, direct-crash flag or recommendation set.
    let mut historical_aggregate: BTreeMap<String, (rules::ParsedBlock, rules::RuleMatch, usize)> =
        BTreeMap::new();
    for (block, rule) in previous_blocks {
        let signature = rules::dedupe_signature(&block, rule.code);
        let entry = historical_aggregate
            .entry(signature)
            .or_insert_with(|| (block.clone(), rule.clone(), 0));
        entry.2 += 1;
    }
    result.scope.files_historical = historical_aggregate.len();
    for (block, rule, count) in historical_aggregate.values() {
        let block_text = block.text();
        let excerpt = truncate_chars(
            block.lines.first().map(|l| l.text.as_str()).unwrap_or(&block.message),
            MAX_EXCERPT_CHARS,
        );
        let source_locations = extract_source_locations(&block_text);
        let source_paths = source_location_paths(&source_locations);
        let matches = matching_mods(&block_text, &source_paths, &candidates, &mut archive_cache);
        let mut item = evidence_from_rule(
            &block.file,
            block.line,
            rule,
            excerpt,
            source_locations,
            matches,
            &format!("historical:{}:{}", rule.code.as_str(), block.line),
        );
        item.occurrences = *count;
        item.summary = format!("历史进程记录（不参与当前崩溃判定）：{}", item.summary);
        historic_evidence.push(item);
    }

    apply_corroboration(&mut current_evidence);
    apply_corroboration(&mut historic_evidence);

    // Sort stable: crash evidence first, then by strength/severity, preserving
    // deterministic insertion order for equal items.
    current_evidence.sort_by(|left, right| {
        (
            !left.is_crash,
            std::cmp::Reverse(left.strength.rank()),
            std::cmp::Reverse(left.severity.rank()),
            left.path.to_string_lossy().to_ascii_lowercase(),
            left.line,
            left.id.as_str(),
        )
            .cmp(&(
                !right.is_crash,
                std::cmp::Reverse(right.strength.rank()),
                std::cmp::Reverse(right.severity.rank()),
                right.path.to_string_lossy().to_ascii_lowercase(),
                right.line,
                right.id.as_str(),
            ))
    });
    if current_evidence.len() > MAX_FINDINGS {
        current_evidence.truncate(MAX_FINDINGS);
        result.scope.findings_truncated = true;
    }
    result.evidence = current_evidence;
    result.historical_evidence = historic_evidence;
    advisories.sort_by(|left, right| {
        (left.path.to_string_lossy().to_ascii_lowercase(), left.line, left.summary.as_str())
            .cmp(&(right.path.to_string_lossy().to_ascii_lowercase(), right.line, right.summary.as_str()))
    });
    advisories.dedup_by(|left, right| {
        left.code == right.code && left.path == right.path && left.line == right.line
    });
    result.advisories = advisories;
    // `truncated_logs` is accumulated while reading each tail; project it
    // into the scope instead of overwriting the count with the (previously
    // never incremented) scope field.
    result.scope.files_truncated = result.truncated_logs;
    result.scope.files_unreadable = result.unreadable.len();
    result.scope.files_historical = result.scope.files_historical.max(result.historical_evidence.len());

    result.has_direct_crash = result.evidence.iter().any(|item| item.is_crash);
    merge_supplements(&mut result, supplements);

    let has_anomaly = result.evidence.iter().any(|item| {
        !item.is_crash
            && matches!(
                item.strength,
                EvidenceStrength::Indirect | EvidenceStrength::Corroborated
            )
    });
    let has_hint = !result.advisories.is_empty()
        || result.evidence.iter().any(|item| item.strength == EvidenceStrength::Hint);
    result.scope.tail_relative_line_numbers = result.truncated_logs > 0;
    result.verdict = if result.has_direct_crash {
        AnalysisVerdict::CrashDetected
    } else if result.has_crash_artifact {
        AnalysisVerdict::CrashArtifactWithoutDirectEvidence
    } else if has_anomaly {
        AnalysisVerdict::AnomaliesWithoutCrash
    } else if has_hint {
        AnalysisVerdict::HintsOnly
    } else {
        AnalysisVerdict::NoEvidence
    };

    result.insufficient_evidence = match result.verdict {
        AnalysisVerdict::CrashDetected => false,
        AnalysisVerdict::CrashArtifactWithoutDirectEvidence
        | AnalysisVerdict::NoEvidence
        | AnalysisVerdict::HintsOnly => true,
        AnalysisVerdict::AnomaliesWithoutCrash => {
            result.truncated_logs > 0 || !result.unreadable.is_empty()
        }
    };

    let mut recommendations: Vec<String> = Vec::new();
    for item in &result.evidence {
        if !recommendations.contains(&item.recommendation) {
            recommendations.push(item.recommendation.clone());
        }
    }
    for item in &result.supplements {
        if !recommendations.contains(&item.recommendation) {
            recommendations.push(item.recommendation.clone());
        }
    }

    result.summary = match result.verdict {
        AnalysisVerdict::CrashDetected => {
            let top = result
                .evidence
                .iter()
                .find(|item| item.is_crash)
                .map(|item| item.summary.as_str())
                .unwrap_or("存在直接崩溃证据。");
            format!("检测到真实崩溃：{top}")
        }
        AnalysisVerdict::CrashArtifactWithoutDirectEvidence => format!(
            "存在崩溃产物（{}），但文本中未发现足够的直接崩溃证据；请结合截断、读取失败与大日志限制谨慎判断。{}",
            if result.crash.is_some() { "异常文件已读取但未解析出可确认的崩溃头" } else { "可能仅有 minidump 或缺失关键异常文本" },
            if result.truncated_logs > 0 || !result.unreadable.is_empty() {
                "部分文件被截断或读取失败，结论可能不完整。"
            } else {
                ""
            }
        ),
        AnalysisVerdict::AnomaliesWithoutCrash => format!(
            "发现 {} 条日志异常（间接变化/多源印证），但没有直接崩溃证据或真实崩溃产物；这不等同于真实崩溃。{}",
            result.evidence.len(),
            if result.truncated_logs > 0 || !result.unreadable.is_empty() {
                "部分文件被截断或读取失败，需谨慎解读。"
            } else {
                ""
            }
        ),
        AnalysisVerdict::HintsOnly => format!(
            "仅有 {} 条提示（普通数据库覆盖、旧版本声明或其他低优先级提示），未发现真实崩溃证据，不判定为崩溃。",
            result.advisories.len().max(
                result
                    .evidence
                    .iter()
                    .filter(|item| item.strength == EvidenceStrength::Hint)
                    .count()
            )
        ),
        AnalysisVerdict::NoEvidence => {
            "扫描完成，未发现崩溃、异常或提示证据。".to_string()
        }
    };
    if result.verdict == AnalysisVerdict::HintsOnly {
        recommendations.insert(
            0,
            "普通数据库覆盖或旧版本声明本身不代表崩溃；若游戏出现异常退出，应补充异常堆栈、崩溃包或运行差异再做判断。".to_string(),
        );
    }
    if result.truncated_logs > 0 {
        recommendations.push(format!(
            "{} 个超大文件仅分析了尾部 {} 字节；如需确认更早内容，请先保留原文件并在隔离环境分段检查。",
            result.truncated_logs, MAX_LOG_TAIL_BYTES
        ));
    }
    if !result.unreadable.is_empty() {
        recommendations.push(format!(
            "{} 个文件读取失败；请确认文件未被锁占用、权限可读且仍存在后重试。",
            result.unreadable.len()
        ));
    }
    if skipped > 0 {
        recommendations.push(format!(
            "本次只分析前 {} 个文本文件，已跳过 {} 个；完整排查时请按修改时间优先检查未扫描文件。",
            MAX_ANALYSIS_LOGS, skipped
        ));
    }
    if result.has_direct_crash {
        recommendations.push(
            "保留原始崩溃包与日志，先用最小 Mod 集复现，再逐个启用最近变更的 Mod 验证；不要覆盖或删除游戏原文件。"
                .to_string(),
        );
    }
    result.recommendations = recommendations;
    result
}

fn same_ref(left: &EvidenceRef, path: &Path, line: usize) -> bool {
    left.line == line && norm_key(&left.path) == norm_key(path)
}

fn dedupe_signature_for_exception(info: &rules::ExceptionInfo, rule: &rules::RuleMatch) -> String {
    format!(
        "{}|exception|{}|{}",
        rule.code.as_str(),
        info.code.as_deref().unwrap_or(""),
        info.name.as_deref().unwrap_or("")
    )
}

/// Analyze the default record, retaining the flat contract used by diagnostics
/// and MCP. Only direct/indirect evidence is flattened; version notices stay in
/// structured analysis. Ordinary database overrides remain visible as Info
/// hints for backward compatibility with existing callers.
pub fn analyze_crash(game: &GameInstallation, _data_root: &Path) -> AppResult<Vec<CrashFinding>> {
    let (inputs, artifact) = gathering_inputs(game);
    let scoped_inputs: Vec<(PathBuf, String, ProcessScope)> = inputs
        .into_iter()
        .map(|(path, kind)| {
            let scope = process_scope_for(
                &path,
                kind == "exception" || kind == "crash_meta" || kind == "log" && artifact,
                log_role_from_kind(&kind, artifact),
            );
            (path, kind, scope)
        })
        .collect();
    let analysis = analyze_inputs(game, None, &scoped_inputs, 0, artifact, &[]);
    let mut findings = Vec::new();
    for item in analysis.evidence {
        if item.strength == EvidenceStrength::Hint && item.candidates.is_empty() {
            continue;
        }
        let title = match item.kind {
            EvidenceKind::Exception => item.kind.title().to_string(),
            EvidenceKind::DatabaseOverride => item.kind.title().to_string(),
            EvidenceKind::ScriptError => item.kind.title().to_string(),
            EvidenceKind::LogError => item.kind.title().to_string(),
        };
        let severity = item.severity.as_str().to_string();
        let location = if item.sources.is_empty() {
            String::new()
        } else {
            format!("；来源: {}", item.sources.join(", "))
        };
        if item.candidates.is_empty() {
            findings.push(CrashFinding {
                id: item.id,
                title,
                detail: format!("{}{location}；未定位到已启用 Mod：{}", item.summary, item.excerpt),
                severity,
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
                    &title,
                    Some(candidate.entry.id.as_str()),
                    &format!("{}:{}", item.id, candidate.entry.id),
                ),
                title: title.clone(),
                detail: format!(
                    "{}；候选 Mod: {}；命中原因: {reasons}；全部候选: {summary}；{}{location}",
                    item.summary, candidate.entry.name, item.excerpt
                ),
                severity: severity.clone(),
                mod_id: Some(candidate.entry.id),
                mod_name: Some(candidate.entry.name),
                evidence_path: Some(item.path.clone()),
                confidence: candidate.confidence.into(),
            });
        }
    }
    findings.sort_by_key(|finding| {
        (
            match finding.severity.as_str() {
                "critical" => 0,
                "warning" => 1,
                _ => 2,
            },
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


pub(crate) fn evidence_kind_title(kind: EvidenceKind) -> &'static str {
    kind.title()
}

fn log_role_from_kind(kind: &str, from_bundle: bool) -> LogRole {
    match kind {
        "exception" => LogRole::CrashException,
        "crash_meta" => LogRole::CrashMeta,
        "minidump" => LogRole::Minidump,
        "install_log" => LogRole::InstallLog,
        "crash_reporter" => LogRole::CrashReporter,
        "log" if from_bundle => LogRole::CrashLog,
        _ => LogRole::Log,
    }
}

fn process_scope_for(path: &Path, from_bundle: bool, role: LogRole) -> ProcessScope {
    if role == LogRole::Minidump {
        return ProcessScope::Unknown;
    }
    if from_bundle {
        return ProcessScope::CrashSnapshot;
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(role, LogRole::InstallLog | LogRole::CrashReporter) {
        ProcessScope::Auxiliary
    } else if file_name.contains("prev") || file_name.contains("previous") {
        ProcessScope::PreviousProcess
    } else if file_name == "player.log" || file_name.ends_with(".log") {
        ProcessScope::CurrentProcess
    } else {
        ProcessScope::Unknown
    }
}

fn is_database_conflicts_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("database_conflicts.log"))
}

fn scan_candidate_files(directory: &Path, output: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(directory)
        .map(|iter| iter.flatten().collect())
        .unwrap_or_default();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        if output.len() >= MAX_LISTED_LOGS {
            break;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_file() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.ends_with(".log") || name == "exception.txt" || name == "meta.yml" || name == "meta.yaml" {
                output.push(entry.path());
            }
        } else if kind.is_dir() {
            scan_candidate_files(&entry.path(), output);
        }
    }
}

fn bundle_inputs(bundle: &CrashBundle) -> Vec<(PathBuf, String)> {
    let mut paths = Vec::new();
    if let Some(path) = &bundle.exception_path {
        paths.push((path.clone(), "exception".to_string()));
    }
    if let Some(path) = &bundle.meta_path {
        paths.push((path.clone(), "crash_meta".to_string()));
    }
    for path in &bundle.log_paths {
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let kind = if filename == "database_conflicts.log" {
            "db_conflicts"
        } else {
            "log"
        };
        paths.push((path.clone(), kind.to_string()));
    }
    paths.sort_by_cached_key(|(path, _)| {
        (
            match path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str()
            {
                "exception.txt" | "meta.yml" | "meta.yaml" => 0,
                "error.log" => 1,
                "database_conflicts.log" => 2,
                _ => 3,
            },
            path.clone(),
        )
    });
    paths
}

fn gathering_inputs(game: &GameInstallation) -> (Vec<(PathBuf, String)>, bool) {
    if let Some(bundle) = discover_crash_bundles(game).first() {
        let mut inputs = bundle_inputs(bundle);
        // A bundle's logs are its own snapshot. Live logs are added only when
        // the bundle has no snapshot log at all, and are treated as auxiliary
        // fallback after the bundle evidence so they cannot masquerade as the
        // crash-time snapshot.
        if bundle.log_paths.is_empty() {
            inputs.extend(
                live_analysis_inputs(game)
                    .into_iter()
                    .take(MAX_ANALYSIS_LOGS),
            );
        }
        let artifact = bundle.exception_path.is_some() || bundle.minidump_path.is_some();
        return (inputs, artifact);
    }
    (
        live_analysis_inputs(game)
            .into_iter()
            .take(MAX_ANALYSIS_LOGS)
            .collect(),
        false,
    )
}

fn parse_exception_for_rules(
    path: &Path,
    text: &str,
    line_base: usize,
) -> Option<(rules::RuleMatch, rules::ExceptionInfo, rules::ParsedBlock)> {
    rules::classify_exception_text(path, text, line_base)
}

fn evidence_from_rule(
    path: &Path,
    block_line: usize,
    rule: &rules::RuleMatch,
    excerpt: String,
    sources: Vec<String>,
    matches: Vec<BlockMatch>,
    dedupe_basis: &str,
) -> RecordEvidence {
    let multiple = matches.len() > 1;
    RecordEvidence {
        id: finding_id(rule.code.as_str(), None, &format!("{}:{dedupe_basis}", path.display())),
        kind: rule.kind,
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
        code: rule.code,
        strength: rule.strength,
        severity: rule.severity,
        is_crash: rule.is_crash,
        summary: rule.summary.clone(),
        recommendation: rule.recommendation.clone(),
        line: block_line,
        files: vec![EvidenceRef {
            path: path.to_path_buf(),
            line: block_line,
        }],
        occurrences: 1,
        corroborated_by: Vec::new(),
    }
}

#[derive(Clone, Debug)]
struct Occurrence {
    block: rules::ParsedBlock,
    rule: rules::RuleMatch,
    files: Vec<EvidenceRef>,
    occurrences: usize,
}

fn source_location_paths(locations: &[String]) -> Vec<String> {
    locations
        .iter()
        .map(|location| location_path(location).to_string())
        .collect()
}

fn diagnostic_item_from_notice(notice: &RecordNotice) -> AnalysisSupplement {
    let title = match notice.code {
        RuleCode::DatabaseOverrideNotice => "数据库定义覆盖提示".to_string(),
        RuleCode::ModVersionNotice => "Mod 版本声明提示".to_string(),
        _ => "日志提示".to_string(),
    };
    let dedupe_key = format!(
        "notice:{}:{}:{}:{}",
        notice.code.as_str(),
        notice.path.display(),
        notice.line,
        notice.summary
    );
    AnalysisSupplement {
        source: SupplementSource::ModIndex,
        code: notice.code.as_str().to_string(),
        title,
        summary: notice.summary.clone(),
        recommendation: notice.recommendation.clone(),
        strength: notice.strength,
        severity: notice.severity,
        is_crash: false,
        files: vec![EvidenceRef {
            path: notice.path.clone(),
            line: notice.line,
        }],
        mod_ids: Vec::new(),
        mod_names: notice.mod_names.clone(),
        dedupe_key,
        evidence: vec![notice.summary.clone()],
    }
}

fn canonicalize_supplement(mut item: AnalysisSupplement) -> AnalysisSupplement {
    // Hints from other modules may never promote themselves to a crash.
    let hint_source = matches!(
        item.source,
        SupplementSource::ModIndex
    ) || item.code.eq_ignore_ascii_case("database_override_notice")
        || item.code.eq_ignore_ascii_case("mod_version_notice");
    if hint_source {
        item.is_crash = false;
        item.strength = EvidenceStrength::Hint;
        item.severity = FindingSeverity::Info;
    } else if !item.is_crash && item.severity == FindingSeverity::Critical {
        item.severity = FindingSeverity::Warning;
    }
    if !item.is_crash && item.strength == EvidenceStrength::Direct {
        item.strength = EvidenceStrength::Indirect;
    }
    if item.dedupe_key.trim().is_empty() {
        item.dedupe_key = format!("{}:{}:{}", item.source.label_zh(), item.code, item.summary);
    }
    item
}

/// Build the Mod index best-effort and convert it into neutral supplements.
/// A scan failure yields an empty index and no supplements; log analysis is
/// never blocked by the index.
pub fn index_supplements(game: &GameInstallation) -> Vec<AnalysisSupplement> {
    supplements_from_index(&index::build_index_best_effort(game, None))
}

/// Convert an index line result into neutral analysis supplements. Index
/// notices are hints and never trigger a crash verdict on their own.
pub fn supplements_from_index(index: &IndexedGame) -> Vec<AnalysisSupplement> {
    let mut output = Vec::new();
    for issue in index.diagnostics.iter().chain(index.mods.iter().flat_map(|m| m.diagnostics.iter())) {
        let severity = match issue.kind {
            ModIssueKind::OverrideNotice | ModIssueKind::VersionMismatch => FindingSeverity::Info,
            _ => issue.severity,
        };
        let strength = match issue.kind {
            ModIssueKind::OverrideNotice | ModIssueKind::VersionMismatch => EvidenceStrength::Hint,
            _ if severity == FindingSeverity::Critical || severity == FindingSeverity::Warning => {
                EvidenceStrength::Indirect
            }
            _ => EvidenceStrength::Unknown,
        };
        let code = match issue.kind {
            ModIssueKind::OverrideNotice => "database_override_notice",
            ModIssueKind::VersionMismatch => "mod_version_notice",
            ModIssueKind::DuplicateDefinition => "duplicate_definition",
            ModIssueKind::ReplacePathConflict => "replace_path_conflict",
            ModIssueKind::MissingDependency => "missing_dependency",
            ModIssueKind::UnknownReference => "unknown_reference",
            ModIssueKind::SyntaxError => "syntax_error",
            ModIssueKind::PathEscape => "path_escape",
        };
        let mut files = Vec::new();
        if let Some(path) = &issue.path {
            let path_is_safe = !Path::new(path).is_absolute()
                && !path.contains(":\\")
                && !path.contains(":/");
            if path_is_safe {
                files.push(EvidenceRef {
                    path: PathBuf::from(path),
                    line: issue.line.unwrap_or(0),
                });
            }
        }
        output.push(canonicalize_supplement(AnalysisSupplement {
            source: SupplementSource::ModIndex,
            code: code.to_string(),
            title: match issue.kind {
                ModIssueKind::OverrideNotice => "数据库定义覆盖提示".to_string(),
                ModIssueKind::VersionMismatch => "Mod 版本声明提示".to_string(),
                _ => "Mod 索引提示".to_string(),
            },
            summary: issue.summary.clone(),
            recommendation: match issue.kind {
                ModIssueKind::OverrideNotice => "普通数据库覆盖通常是正常加载行为，不表示崩溃；仅在它与异常时间、同一脚本位置或重复定义相互印证时处理。".to_string(),
                ModIssueKind::VersionMismatch => "旧版本声明只是兼容性提示，不直接判定崩溃；请核对更新说明后隔离验证。".to_string(),
                _ => "这是 Mod 索引的静态提示，不直接证明崩溃；请结合运行日志和隔离测试判断。".to_string(),
            },
            strength,
            severity,
            is_crash: false,
            files,
            mod_ids: issue.mod_ids.clone(),
            mod_names: Vec::new(),
            dedupe_key: format!(
                "index:{}:{}:{}:{}",
                code,
                issue.path.as_deref().unwrap_or(""),
                issue.line.unwrap_or(0),
                issue.summary
            ),
            evidence: issue.evidence.clone(),
        }));
    }
    output
}

fn merge_supplements(analysis: &mut RecordAnalysis, supplements: &[AnalysisSupplement]) {
    let mut seen = HashMap::new();
    for existing in &analysis.supplements {
        seen.insert(existing.dedupe_key.clone(), existing.is_crash);
    }
    for item in supplements {
        let item = canonicalize_supplement(item.clone());
        if let Some(existing_is_crash) = seen.get(&item.dedupe_key) {
            if *existing_is_crash || !item.is_crash {
                continue;
            }
        }
        seen.insert(item.dedupe_key.clone(), item.is_crash);
        if item.is_crash && item.strength == EvidenceStrength::Direct {
            analysis.has_direct_crash = true;
        }
        analysis.supplements.push(item);
    }
    analysis.supplements.sort_by(|left, right| {
        (
            !left.is_crash,
            std::cmp::Reverse(left.strength.rank()),
            std::cmp::Reverse(left.severity.rank()),
            left.source.label_zh(),
            left.dedupe_key.as_str(),
        )
            .cmp(&(
                !right.is_crash,
                std::cmp::Reverse(right.strength.rank()),
                std::cmp::Reverse(right.severity.rank()),
                right.source.label_zh(),
                right.dedupe_key.as_str(),
            ))
    });
    for item in &analysis.supplements {
        if item.is_crash
            && item.strength == EvidenceStrength::Direct
            && analysis.historical_evidence.is_empty()
        {
            analysis.has_direct_crash = true;
        }
    }
}

fn apply_corroboration(evidence: &mut [RecordEvidence]) {
    // Independent sources that point at the same script location or the same
    // normalized rule/location are multiple-source corroboration. The direct
    // item stays `Direct`; the supporting indirect items become `Corroborated`
    // only when a stronger independent source exists.
    let mut by_location: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, item) in evidence.iter().enumerate() {
        for location in &item.sources {
            let key = format!(
                "{}:{}",
                item.kind_title_key(),
                location_path(location).replace('\\', "/").to_ascii_lowercase()
            );
            let _ = key;
            let location_key = location_path(location).replace('\\', "/").to_ascii_lowercase();
            by_location.entry(location_key).or_default().push(index);
        }
    }
    for indices in by_location.values() {
        let unique: Vec<usize> = {
            let mut set = indices.clone();
            set.sort_unstable();
            set.dedup();
            set
        };
        if unique.len() < 2 {
            continue;
        }
        let has_crash = unique.iter().any(|index| evidence[*index].is_crash);
        let direct_ids: Vec<String> = unique
            .iter()
            .filter(|index| evidence[**index].is_crash)
            .map(|index| evidence[*index].id.clone())
            .collect();
        if has_crash {
            for index in &unique {
                let item = &mut evidence[*index];
                for id in &direct_ids {
                    if id != &item.id && !item.corroborated_by.contains(id) {
                        item.corroborated_by.push(id.clone());
                    }
                }
                if item.corroborated_by.is_empty() {
                    item.corroborated_by = direct_ids
                        .iter()
                        .filter(|id| **id != item.id)
                        .cloned()
                        .collect();
                }
                if !item.is_crash && !item.corroborated_by.is_empty() {
                    item.strength = EvidenceStrength::Corroborated;
                }
            }
        } else if unique.len() >= 2 {
            for index in &unique {
                let others: Vec<String> = unique
                    .iter()
                    .filter(|other| *other != index)
                    .map(|other| evidence[*other].id.clone())
                    .collect();
                let item = &mut evidence[*index];
                if !others.is_empty() {
                    item.corroborated_by = others;
                    if item.strength == EvidenceStrength::Indirect {
                        item.strength = EvidenceStrength::Corroborated;
                    }
                }
            }
        }
    }
}

trait EvidenceKey {
    fn kind_title_key(&self) -> &'static str;
}
impl EvidenceKey for RecordEvidence {
    fn kind_title_key(&self) -> &'static str {
        self.kind.title()
    }
}

pub fn supplements_from_run_diff(
    game: &GameInstallation,
    diff: &diff::SnapshotDiff,
    record: &CrashRecord,
    analysis: &RecordAnalysis,
) -> Vec<AnalysisSupplement> {
    let mut output = Vec::new();
    let base = diff.baseline_id.clone();
    let summary = diff.summary_lines().join("；");
    let evidence = diff
        .summary_lines()
        .into_iter()
        .take(12)
        .map(|line| redact_for_report(&line, game))
        .collect::<Vec<_>>();
    let mut files = Vec::new();
    if let Some(directory) = &record.directory {
        files.push(EvidenceRef {
            path: directory.clone(),
            line: 0,
        });
    } else if let Some(first) = record.logs.first() {
        files.push(EvidenceRef {
            path: first.path.clone(),
            line: 0,
        });
    }
    let candidate_ids = diff.candidate_mod_ids();
    let summary = redact_for_report(&summary, game);
    let recommendation = "运行差异仅表示与上次有证据的成功运行相比的变化，不直接证明崩溃原因；请优先核对最近新增、更新、启用或顺序变化的 Mod，并在隔离播放集复验。".to_string();
    let _ = analysis;
    let severity_for = |changed: bool| {
        if changed {
            FindingSeverity::Warning
        } else {
            FindingSeverity::Info
        }
    };
    let strength_for = |changed: bool, unverified: bool| {
        if unverified && !changed {
            EvidenceStrength::Unknown
        } else if changed {
            EvidenceStrength::Indirect
        } else {
            EvidenceStrength::Hint
        }
    };
    let mut push = |changed: bool,
                    unverified: bool,
                    code: &str,
                    title: &str,
                    detail: String| {
        let key = format!("runtime-diff:{base}:{code}:{detail}");
        output.push(canonicalize_supplement(AnalysisSupplement {
            source: SupplementSource::RuntimeDiff,
            code: code.to_string(),
            title: title.to_string(),
            summary: detail.clone(),
            recommendation: recommendation.clone(),
            strength: strength_for(changed, unverified),
            severity: severity_for(changed),
            is_crash: false,
            files: files.clone(),
            mod_ids: candidate_ids.clone(),
            mod_names: Vec::new(),
            dedupe_key: key,
            evidence: evidence.clone(),
        }));
    };
    push(
        diff.has_observed_change(),
        diff.has_unverified(),
        "runtime_diff_summary",
        "与成功运行的差异",
        if summary.trim().is_empty() {
            "未观察到运行快照差异。".to_string()
        } else {
            summary
        },
    );
    if diff.game_version.changed {
        push(
            true,
            false,
            "runtime_game_version_changed",
            "游戏版本变化",
            format!(
                "游戏版本从 {} 变为 {}（原始 {} → {}），版本变化只作为排查线索。",
                diff.game_version.baseline_version,
                diff.game_version.current_version,
                diff.game_version.baseline_raw_version,
                diff.game_version.current_raw_version
            ),
        );
    }
    if !diff.added.is_empty() || !diff.removed.is_empty() || !diff.updated.is_empty() {
        push(
            true,
            false,
            "runtime_mod_set_changed",
            "Mod 集合变化",
            format!(
                "与基准相比：新增 {} 个、移除 {} 个、变更 {} 个 Mod；这些是变化线索，不是崩溃因果证明。",
                diff.added.len(),
                diff.removed.len(),
                diff.updated.len()
            ),
        );
    }
    if diff.reordered {
        push(
            true,
            false,
            "runtime_order_changed",
            "加载顺序变化",
            format!(
                "{} 个启用 Mod 的相对加载顺序发生变化；顺序变化仅作为排查线索。",
                diff.order_changes.len()
            ),
        );
    }
    if !diff.unverified.is_empty() {
        push(
            false,
            true,
            "runtime_unverified_mods",
            "Mod 内容未能核验",
            format!(
                "{} 个 Mod 的内容指纹无法比较，不能判定为未变化；请重新采集运行快照。",
                diff.unverified.len()
            ),
        );
    }
    for note in &diff.notes {
        push(
            false,
            true,
            "runtime_diff_note",
            "运行差异限制",
            redact_for_report(note, game),
        );
    }
    output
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
