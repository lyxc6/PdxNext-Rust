//! Deterministic local Mod file and script index for crash analysis.
//!
//! The index is derived, read-only data. Directories and archives are scanned
//! without following links; relative paths, sizes, mtimes and content
//! fingerprints are recorded; definitions are parsed conservatively; and
//! cross-Mod diagnostics are computed only from the actually enabled load-file
//! configuration. Ordinary overrides are hints (`Info`) and never crash
//! evidence. Nothing here uses the network, a model, MCP, translation or an
//! upload.

use crate::contracts::{AppResult, GameInstallation, ModEntry, ModSource};
use crate::crash::model::{
    Definition, FindingSeverity, IndexedFile, IndexedGame, IndexedMod, ModIssue, ModIssueKind,
};
use crate::games::loadfile::{self, LoadFileKind};
use crate::games::{self, fs_util};
use crate::mods::{self, descriptor};
use crate::saves::zip;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Upper bound of files recorded for one Mod.
pub const MAX_FILES_PER_MOD: usize = 20_000;
/// Directory traversal stops beyond this depth and marks the Mod truncated.
pub const MAX_SCAN_DEPTH: usize = 24;
/// Script files larger than this are fingerprinted but not parsed.
pub const MAX_SCRIPT_PARSE_BYTES: u64 = 4 * 1024 * 1024;
/// Upper bound of script entries decompressed from one archive.
pub const MAX_ARCHIVE_SCRIPT_READS: usize = 256;
/// Upper bound of Unity JSON files parsed for syntax.
pub const MAX_UNITY_JSON_BYTES: u64 = 1024 * 1024;
/// Upper bound of diagnostics kept in the game-level list.
pub const MAX_GAME_DIAGNOSTICS: usize = 4_096;

const FINGERPRINT_PREFIX: &str = "v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameFlavor {
    ParadoxScript,
    UnityConfig,
    Generic,
}

#[derive(Clone, Copy, Debug)]
pub struct GameProfile {
    pub flavor: GameFlavor,
    pub script_roots: &'static [&'static str],
    pub script_exts: &'static [&'static str],
}

const PARADOX_ROOTS: &[&str] = &["common/", "events/", "history/", "gui/"];
const PARADOX_EXTS: &[&str] = &["txt", "gui"];
const UNITY_ROOTS: &[&str] = &["data/", "common/", "properties/", "config/"];
const UNITY_EXTS: &[&str] = &["json"];

/// Script vocabulary for a game id. Unknown games stay index-only so a
/// different script dialect is never mis-parsed as Paradox script.
pub fn profile_for_game(game_id: &str) -> GameProfile {
    let id = games::canonical_game_id(game_id).to_ascii_lowercase();
    match id.as_str() {
        "ck3" | "victoria3" | "stellaris" | "eu4" | "eu5" | "hoi4" | "imperator_rome"
        | "ck2" | "eu3" | "hoi3" | "victoria2" | "millenia" | "surviving_mars"
        | "surviving_aftermath" | "star_trek_infinite" => GameProfile {
            flavor: GameFlavor::ParadoxScript,
            script_roots: PARADOX_ROOTS,
            script_exts: PARADOX_EXTS,
        },
        "cities_skylines_2" | "cities_skylines" | "cities_v2" | "prison_architect_pc_console" => {
            GameProfile {
                flavor: GameFlavor::UnityConfig,
                script_roots: UNITY_ROOTS,
                script_exts: UNITY_EXTS,
            }
        }
        _ => GameProfile {
            flavor: GameFlavor::Generic,
            script_roots: &[],
            script_exts: &[],
        },
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn hash_strings(parts: &[String]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

fn mtime_millis(metadata: &fs::Metadata) -> Option<i64> {
    metadata
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_millis() as i64)
}

fn normalize_relative_text(raw: &str) -> Option<String> {
    let cleaned = raw.replace('\\', "/");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." || segment.chars().any(|ch| ch.is_control()) {
            return None;
        }
        parts.push(segment);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn unsafe_declared_path(raw: &str) -> bool {
    let cleaned = raw.replace('\\', "/");
    let trimmed = cleaned.trim();
    trimmed.starts_with('/')
        || trimmed.contains(':')
        || trimmed.split('/').any(|segment| segment == "..")
}

fn garbage_relative(relative: &str) -> bool {
    let lower = relative.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    name == "desktop.ini"
        || name == "thumbs.db"
        || name == ".ds_store"
        || lower.starts_with(".metadata/")
        || lower.starts_with(".git/")
        || lower.ends_with(".tmp")
        || lower.starts_with(".pdxnext-tmp-")
}

fn garbage_directory(relative: &str) -> bool {
    let lower = relative.to_ascii_lowercase();
    lower == ".git" || lower == ".metadata" || lower.starts_with(".git/")
}

fn extension_of(relative: &str) -> String {
    relative
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

fn under_roots(lower: &str, roots: &[&str]) -> bool {
    roots.iter().any(|root| lower.starts_with(root))
}

fn is_script_path(profile: GameProfile, relative: &str) -> bool {
    if profile.flavor == GameFlavor::Generic {
        return false;
    }
    let lower = relative.to_ascii_lowercase();
    under_roots(&lower, profile.script_roots)
        && profile
            .script_exts
            .iter()
            .any(|ext| ext.eq_ignore_ascii_case(&extension_of(&lower)))
}

fn is_unity_json(profile: GameProfile, relative: &str) -> bool {
    profile.flavor == GameFlavor::UnityConfig
        && is_script_path(profile, relative)
        && extension_of(relative) == "json"
}
fn definition_database(relative: &str) -> Option<String> {
    let lower = relative.to_ascii_lowercase();
    let mut parts = lower.split('/');
    let top = parts.next()?;
    if top == "events" {
        return Some("events".to_string());
    }
    let second = parts.next()?;
    if second.is_empty() {
        None
    } else {
        Some(format!("{top}/{second}"))
    }
}

fn definition_kind(profile: GameProfile, relative: &str) -> String {
    let lower = relative.to_ascii_lowercase();
    if profile.flavor == GameFlavor::UnityConfig {
        return "json".to_string();
    }
    if lower.starts_with("events/") {
        "event".to_string()
    } else if lower.starts_with("common/scripted_effects/") {
        "scripted_effect".to_string()
    } else if lower.starts_with("common/scripted_triggers/") {
        "scripted_trigger".to_string()
    } else if lower.starts_with("common/on_actions/") {
        "on_action".to_string()
    } else if lower.starts_with("common/decisions/") || lower.starts_with("decisions/") {
        "decision".to_string()
    } else if lower.starts_with("common/scripted_modifiers/") {
        "scripted_modifier".to_string()
    } else if lower.starts_with("history/") {
        "history".to_string()
    } else if lower.starts_with("gui/") {
        "gui".to_string()
    } else {
        "definition".to_string()
    }
}

fn syntax_issue(mod_id: &str, relative: &str, line: usize, message: &str) -> ModIssue {
    ModIssue {
        kind: ModIssueKind::SyntaxError,
        severity: FindingSeverity::Warning,
        mod_ids: vec![mod_id.to_string()],
        path: Some(relative.to_string()),
        line: Some(line),
        summary: message.to_string(),
        evidence: vec![format!("{relative}:{line}")],
    }
}

#[derive(Clone, Debug)]
struct EventRef {
    mod_id: String,
    path: String,
    line: usize,
    event_id: String,
}

#[derive(Clone, Debug, Default)]
struct ScriptScan {
    definitions: Vec<Definition>,
    issues: Vec<ModIssue>,
    namespaces: Vec<String>,
    event_refs: Vec<EventRef>,
}

fn read_quoted_or_word(text: &str, start: usize) -> (String, usize) {
    let bytes = text.as_bytes();
    let mut index = start;
    if index >= bytes.len() {
        return (String::new(), index);
    }
    if bytes[index] == b'"' {
        index += 1;
        let begin = index;
        let mut value = String::new();
        while index < bytes.len() {
            let byte = bytes[index];
            if byte == b'\\' {
                index = (index + 2).min(bytes.len());
                continue;
            }
            if byte == b'"' {
                value = text[begin..index].to_string();
                index += 1;
                break;
            }
            index += 1;
        }
        return (value, index);
    }
    let begin = index;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() || matches!(byte, b'{' | b'}' | b'=' | b'#' | b'"') {
            break;
        }
        index += 1;
    }
    (text[begin..index].to_string(), index)
}

fn scan_event_list(text: &str, open_index: usize) -> (Vec<String>, usize, usize, bool) {
    let bytes = text.as_bytes();
    let mut index = open_index + 1;
    let mut depth = 1i32;
    let mut ids = Vec::new();
    let mut newlines = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'\n' {
            newlines += 1;
            index += 1;
            continue;
        }
        if byte == b'#' {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if byte == b'"' {
            index += 1;
            while index < bytes.len() {
                let current = bytes[index];
                if current == b'\\' {
                    index = (index + 2).min(bytes.len());
                    continue;
                }
                if current == b'"' {
                    index += 1;
                    break;
                }
                if current == b'\n' {
                    newlines += 1;
                }
                index += 1;
            }
            continue;
        }
        match byte {
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return (ids, index + 1, newlines, true);
                }
                index += 1;
            }
            _ if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.') => {
                let begin = index;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric()
                        || matches!(bytes[index], b'_' | b'.'))
                {
                    index += 1;
                }
                let token = &text[begin..index];
                if depth == 1 && token.contains('.') {
                    ids.push(token.to_ascii_lowercase());
                }
            }
            _ => index += 1,
        }
    }
    (ids, index, newlines, false)
}
/// Conservative, bounded Paradox script scan.
///
/// Definitions are top-level `key = { ... }` blocks. `namespace = x` and
/// `events = { a.b }` inside `common/on_actions` are recorded separately so a
/// missing event in a namespace declared by the enabled mods can be reported
/// without guessing about engine built-ins or vanilla content.
/// Consume one quoted string starting at `start` (the opening quote),
/// advancing `line` across newlines. Returns the next byte index and whether
/// a closing quote was found. The unterminated case stops at end of text so
/// the caller can report it instead of swallowing the rest.
fn scan_quoted(bytes: &[u8], start: usize, line: &mut usize) -> (usize, bool) {
    let mut index = start + 1;
    let mut closed = false;
    while index < bytes.len() {
        let current = bytes[index];
        if current == b'\\' {
            if index + 1 < bytes.len() && bytes[index + 1] == b'\n' {
                *line += 1;
            }
            index = (index + 2).min(bytes.len());
            continue;
        }
        if current == b'"' {
            index += 1;
            closed = true;
            break;
        }
        if current == b'\n' {
            *line += 1;
        }
        index += 1;
    }
    (index, closed)
}

fn scan_script_text(
    relative: &str,
    text: &str,
    profile: GameProfile,
    mod_id: &str,
) -> ScriptScan {
    let mut result = ScriptScan::default();
    let database = definition_database(relative).unwrap_or_default();
    let kind = definition_kind(profile, relative);
    let on_actions = database == "common/on_actions";
    let bytes = text.as_bytes();
    let mut index = 0usize;
    let mut line = 1usize;
    let mut depth = 0i32;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'\n' {
            line += 1;
            index += 1;
            continue;
        }
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if byte == b'#' {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if byte == b'"' {
            let quote_line = line;
            let (next, closed) = scan_quoted(bytes, index, &mut line);
            index = next;
            if !closed {
                result.issues.push(syntax_issue(
                    mod_id,
                    relative,
                    quote_line,
                    "字符串缺少结束引号",
                ));
            }
            continue;
        }
        if byte == b'{' {
            depth += 1;
            index += 1;
            continue;
        }
        if byte == b'}' {
            depth -= 1;
            if depth < 0 {
                result.issues.push(syntax_issue(
                    mod_id,
                    relative,
                    line,
                    "脚本出现多余的右花括号",
                ));
                break;
            }
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() {
            let current = bytes[index];
            if current.is_ascii_alphanumeric() || matches!(current, b'_' | b'.' | b'-') {
                index += 1;
            } else {
                break;
            }
        }
        if index == start {
            index += 1;
            continue;
        }
        let key = text[start..index].to_string();
        let key_line = line;
        let mut probe = index;
        while probe < bytes.len() && bytes[probe].is_ascii_whitespace() {
            probe += 1;
        }
        if probe >= bytes.len() || bytes[probe] != b'=' {
            continue;
        }
        probe += 1;
        while probe < bytes.len() && bytes[probe].is_ascii_whitespace() {
            probe += 1;
        }
        if probe >= bytes.len() {
            break;
        }
        index = probe;
        if bytes[probe] == b'{' {
            if depth == 0 {
                result.definitions.push(Definition {
                    database: database.clone(),
                    key: key.to_ascii_lowercase(),
                    kind: kind.clone(),
                    line: key_line,
                });
            }
            if on_actions && key.eq_ignore_ascii_case("events") && depth == 1 {
                let (ids, next, _closed_newlines, closed) = scan_event_list(text, probe);
                if !closed {
                    result.issues.push(syntax_issue(
                        mod_id,
                        relative,
                        key_line,
                        "events 列表缺少结束花括号",
                    ));
                }
                for event_id in ids {
                    result.event_refs.push(EventRef {
                        mod_id: mod_id.to_string(),
                        path: relative.to_string(),
                        line: key_line,
                        event_id,
                    });
                }
                index = next;
            }
            continue;
        }
        if key.eq_ignore_ascii_case("namespace") && depth == 0 {
            let (value, next) = read_quoted_or_word(text, probe);
            if !value.is_empty() {
                result.namespaces.push(value.to_ascii_lowercase());
            }
            index = next;
            continue;
        }
        index = probe;
        // A quoted value is consumed as one token so an unterminated string
        // is reported here instead of silently swallowing the rest of the
        // file as a bare word.
        if bytes[probe] == b'"' {
            let quote_line = line;
            let (next, closed) = scan_quoted(bytes, probe, &mut line);
            if !closed {
                result.issues.push(syntax_issue(
                    mod_id,
                    relative,
                    quote_line,
                    "字符串缺少结束引号",
                ));
            }
            index = next;
            continue;
        }
        while index < bytes.len() && !bytes[index].is_ascii_whitespace() && bytes[index] != b'}' {
            index += 1;
        }
    }
    if depth > 0 {
        result.issues.push(syntax_issue(
            mod_id,
            relative,
            line,
            "脚本块缺少结束花括号",
        ));
    }
    result.namespaces.sort();
    result.namespaces.dedup();
    result
}

#[derive(Clone, Debug, Default)]
struct ScanOutput {
    files: Vec<IndexedFile>,
    issues: Vec<ModIssue>,
    namespaces: Vec<String>,
    event_refs: Vec<EventRef>,
    truncated: bool,
}

fn parse_script_and_collect(
    relative: &str,
    text: &str,
    profile: GameProfile,
    mod_id: &str,
    output: &mut ScanOutput,
) -> Vec<Definition> {
    let scan = scan_script_text(relative, text, profile, mod_id);
    output.issues.extend(scan.issues);
    output.namespaces.extend(scan.namespaces);
    output.event_refs.extend(scan.event_refs);
    scan.definitions
}
fn scan_directory(
    root: &Path,
    profile: GameProfile,
    mod_id: &str,
    previous: Option<&HashMap<String, IndexedFile>>,
) -> ScanOutput {
    // Reuses unchanged non-script files from previous by relative path + size +
    // mtime; script files are always re-read so definitions stay current.
    let mut output = ScanOutput::default();
    let mut stack: Vec<(PathBuf, String, usize)> = vec![(root.to_path_buf(), String::new(), 0)];
    while let Some((directory, prefix, depth)) = stack.pop() {
        if depth > MAX_SCAN_DEPTH {
            output.truncated = true;
            continue;
        }
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        let mut ordered: Vec<_> = entries.flatten().collect();
        ordered.sort_by_key(|entry| entry.file_name());
        let mut child_directories: Vec<(PathBuf, String, usize)> = Vec::new();
        for entry in ordered {
            if output.files.len() >= MAX_FILES_PER_MOD {
                output.truncated = true;
                break;
            }
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => continue,
            };
            if file_type.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let raw_relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let Some(relative) = normalize_relative_text(&raw_relative) else {
                output.issues.push(ModIssue {
                    kind: ModIssueKind::PathEscape,
                    severity: FindingSeverity::Warning,
                    mod_ids: vec![mod_id.to_string()],
                    path: Some(raw_relative),
                    line: None,
                    summary: "Mod 目录中出现无法安全规范化的相对路径".to_string(),
                    evidence: vec![name],
                });
                continue;
            };
            if file_type.is_dir() {
                if garbage_directory(&relative) {
                    continue;
                }
                child_directories.push((path, relative, depth + 1));
                continue;
            }
            if !file_type.is_file() || garbage_relative(&relative) {
                continue;
            }
            let metadata = match fs::metadata(&path) {
                Ok(metadata) => metadata,
                Err(_) => continue,
            };
            let size = metadata.len();
            let mtime = mtime_millis(&metadata);
            let script = is_script_path(profile, &relative);
            let unity_json = is_unity_json(profile, &relative);
            if !script && !unity_json {
                if let (Some(mtime_value), Some(previous_map)) = (mtime, previous) {
                    if let Some(previous_file) = previous_map.get(&relative.to_ascii_lowercase()) {
                        if !previous_file.archive
                            && previous_file.size == size
                            && previous_file.mtime == Some(mtime_value)
                            && previous_file.fingerprint.starts_with(FINGERPRINT_PREFIX)
                        {
                            output.files.push(previous_file.clone());
                            continue;
                        }
                    }
                }
            }
            let mut file = match File::open(&path) {
                Ok(file) => file,
                Err(_) => continue,
            };
            let collection_limit = if script {
                MAX_SCRIPT_PARSE_BYTES
            } else if unity_json {
                MAX_UNITY_JSON_BYTES
            } else {
                0
            };
            let mut collected: Vec<u8> = Vec::new();
            let mut hasher = Sha256::new();
            let mut buffer = [0u8; 65_536];
            let mut read_failed = false;
            loop {
                let read = match file.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(read) => read,
                    Err(_) => {
                        read_failed = true;
                        break;
                    }
                };
                hasher.update(&buffer[..read]);
                if (collected.len() as u64) < collection_limit {
                    let room = (collection_limit - collected.len() as u64) as usize;
                    let take = room.min(read);
                    collected.extend_from_slice(&buffer[..take]);
                }
            }
            if read_failed {
                continue;
            }
            let mut definitions = Vec::new();
            if script && size <= MAX_SCRIPT_PARSE_BYTES {
                let text = String::from_utf8_lossy(&collected);
                definitions =
                    parse_script_and_collect(&relative, &text, profile, mod_id, &mut output);
            }
            if unity_json && size <= MAX_UNITY_JSON_BYTES {
                if let Err(error) = serde_json::from_slice::<serde_json::Value>(&collected) {
                    output
                        .issues
                        .push(syntax_issue(mod_id, &relative, 0, "JSON 配置文件语法无效"));
                    let _ = error;
                }
            }
            let fingerprint = format!(
                "{}:{}:{}:{}",
                FINGERPRINT_PREFIX,
                size,
                mtime.unwrap_or(0),
                format!("{:x}", hasher.finalize())
            );
            output.files.push(IndexedFile {
                relative_path: relative,
                size,
                mtime,
                fingerprint,
                archive: false,
                definitions,
            });
        }
        for child in child_directories.into_iter().rev() {
            stack.push(child);
        }
    }
    output
        .files
        .sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    output
}

fn archive_script_entry(profile: GameProfile, relative: &str) -> bool {
    is_script_path(profile, relative) && !garbage_relative(relative)
}

fn scan_archive(archive: &Path, profile: GameProfile, mod_id: &str) -> ScanOutput {
    // Entries are listed once and at most MAX_ARCHIVE_SCRIPT_READS script entries
    // are decompressed under the per-entry byte limit.
    let mut output = ScanOutput::default();
    let metadata = match fs::metadata(archive) {
        Ok(metadata) => metadata,
        Err(_) => return output,
    };
    let archive_size = metadata.len();
    let archive_mtime = mtime_millis(&metadata).unwrap_or(0);
    let names = match zip::list_zip_entry_names(archive, 0) {
        Ok(names) => names,
        Err(_) => return output,
    };
    let mut unique: BTreeSet<String> = BTreeSet::new();
    for raw in names {
        if raw.ends_with('/') || raw.ends_with('\\') {
            continue;
        }
        let Some(relative) = normalize_relative_text(&raw) else {
            let clipped: String = raw.chars().take(200).collect();
            output.issues.push(ModIssue {
                kind: ModIssueKind::PathEscape,
                severity: FindingSeverity::Warning,
                mod_ids: vec![mod_id.to_string()],
                path: Some(clipped.clone()),
                line: None,
                summary: "压缩包中出现无法安全规范化的相对路径".to_string(),
                evidence: vec![clipped],
            });
            continue;
        };
        if garbage_relative(&relative) {
            continue;
        }
        if !unique.insert(relative.clone()) {
            continue;
        }
        if output.files.len() >= MAX_FILES_PER_MOD {
            output.truncated = true;
            break;
        }
        output.files.push(IndexedFile {
            relative_path: relative,
            size: 0,
            mtime: None,
            fingerprint: format!(
                "{}:archive:{}:{}:{}",
                FINGERPRINT_PREFIX,
                archive_size,
                archive_mtime,
                sha256_hex(raw.as_bytes())
            ),
            archive: true,
            definitions: Vec::new(),
        });
    }
    let mut script_entries: Vec<String> = output
        .files
        .iter()
        .filter(|file| archive_script_entry(profile, &file.relative_path))
        .map(|file| file.relative_path.clone())
        .collect();
    script_entries.sort();
    if script_entries.len() > MAX_ARCHIVE_SCRIPT_READS {
        output.truncated = true;
        script_entries.truncate(MAX_ARCHIVE_SCRIPT_READS);
    }
    let mut definitions_by_path: HashMap<String, Vec<Definition>> = HashMap::new();
    for relative in script_entries {
        let wanted = relative.clone();
        let read = zip::read_zip_entry(
            archive,
            0,
            |candidate| normalize_relative_text(candidate).as_deref() == Some(wanted.as_str()),
            MAX_SCRIPT_PARSE_BYTES as usize,
        );
        let Ok(Some(bytes)) = read else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let definitions =
            parse_script_and_collect(&relative, &text, profile, mod_id, &mut output);
        definitions_by_path.insert(relative.to_ascii_lowercase(), definitions);
    }
    for file in &mut output.files {
        if let Some(definitions) =
            definitions_by_path.remove(&file.relative_path.to_ascii_lowercase())
        {
            file.definitions = definitions;
        }
    }
    output
        .files
        .sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    output
}

fn parse_metadata_descriptor(text: &str) -> Option<descriptor::DescriptorData> {
    let root: serde_json::Value = serde_json::from_str(text).ok()?;
    let object = root.as_object()?;
    let mut data = descriptor::DescriptorData::default();
    let get_str = |field: &str| {
        object
            .get(field)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    data.name = get_str("name");
    data.version = get_str("version");
    data.supported_version = get_str("supported_game_version");
    data.remote_file_id = get_str("id");
    if let Some(relationships) = object.get("relationships").and_then(|value| value.as_array()) {
        for relationship in relationships {
            let kind = relationship
                .get("rel_type")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if kind.eq_ignore_ascii_case("dependency") {
                if let Some(id) = relationship.get("id").and_then(|value| value.as_str()) {
                    data.dependencies.push(id.to_string());
                }
            }
        }
    }
    if let Some(replace_paths) = object.get("replace_paths").and_then(|value| value.as_array()) {
        for item in replace_paths {
            if let Some(text) = item.as_str() {
                data.replace_paths.push(text.to_string());
            }
        }
    }
    Some(data)
}

fn descriptor_from_archive(archive: &Path) -> Option<descriptor::DescriptorData> {
    let read = zip::read_zip_entry(
        archive,
        0,
        |candidate| candidate.eq_ignore_ascii_case("descriptor.mod"),
        1024 * 1024,
    );
    let Ok(Some(bytes)) = read else {
        return None;
    };
    descriptor::parse(&String::from_utf8_lossy(&bytes)).ok()
}

fn descriptor_data_for(
    game: &GameInstallation,
    entry: &ModEntry,
) -> Option<descriptor::DescriptorData> {
    let mut data = None;
    if let Some(path) = mods::descriptor_path_for(game, entry) {
        if let Ok(text) = fs_util::read_text(&path) {
            if let Ok(parsed) = descriptor::parse(&text) {
                data = Some(parsed);
            }
        }
    }
    if data.is_none() {
        if let Some(directory) = entry.path.as_deref() {
            let metadata_path = directory.join(".metadata").join("metadata.json");
            if metadata_path.is_file() {
                if let Ok(text) = fs_util::read_text(&metadata_path) {
                    data = parse_metadata_descriptor(&text);
                }
            }
            if data.is_none() {
                let descriptor_path = directory.join("descriptor.mod");
                if descriptor_path.is_file() {
                    if let Ok(text) = fs_util::read_text(&descriptor_path) {
                        if let Ok(parsed) = descriptor::parse(&text) {
                            data = Some(parsed);
                        }
                    }
                }
            }
        }
    }
    if let Some(archive) = entry.archive_path.as_deref().filter(|path| path.is_file()) {
        if let Some(archive_data) = descriptor_from_archive(archive) {
            match data.as_mut() {
                Some(existing) => merge_descriptor(existing, archive_data),
                None => data = Some(archive_data),
            }
        }
    }
    data
}

fn merge_descriptor(
    target: &mut descriptor::DescriptorData,
    source: descriptor::DescriptorData,
) {
    if target.dependencies.is_empty() {
        target.dependencies = source.dependencies;
    }
    if target.replace_paths.is_empty() {
        target.replace_paths = source.replace_paths;
    }
    if target.supported_version.is_none() {
        target.supported_version = source.supported_version;
    }
    if target.name.is_none() {
        target.name = source.name;
    }
    if target.version.is_none() {
        target.version = source.version;
    }
}
fn source_key(source: ModSource) -> &'static str {
    match source {
        ModSource::Local => "local",
        ModSource::Workshop => "workshop",
        ModSource::Registered => "registered",
        ModSource::BuiltIn => "built_in",
    }
}

fn mod_id_variants(entry: &ModEntry) -> Vec<String> {
    let mut variants = Vec::new();
    let mut push = |raw: &str| {
        let lower = raw.trim().replace('\\', "/").to_ascii_lowercase();
        if lower.is_empty() {
            return;
        }
        variants.push(lower.clone());
        if let Some(name) = Path::new(&lower).file_name().and_then(|name| name.to_str()) {
            variants.push(format!("leaf:{name}"));
        }
    };
    push(&entry.id);
    if let Some(stripped) = entry.id.strip_prefix("mod/") {
        push(stripped);
    }
    if let Some(workshop_id) = &entry.workshop_id {
        push(workshop_id);
        push(&format!("mod/ugc_{workshop_id}.mod"));
    }
    for path in [entry.path.as_deref(), entry.archive_path.as_deref()]
        .into_iter()
        .flatten()
    {
        variants.push(fs_util::norm_key(path));
        if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
            let lower = name.to_ascii_lowercase();
            variants.push(format!("leaf:{lower}"));
            variants.push(lower);
        }
    }
    let name = entry.name.trim().to_ascii_lowercase();
    if !name.is_empty() {
        variants.push(name);
    }
    variants.sort();
    variants.dedup();
    variants
}

fn enabled_lookup(ids: &[String]) -> HashMap<String, usize> {
    let mut lookup = HashMap::new();
    for (position, id) in ids.iter().enumerate() {
        let normalized = id.trim().replace('\\', "/").to_ascii_lowercase();
        if normalized.is_empty() {
            continue;
        }
        lookup.entry(normalized.clone()).or_insert(position);
        if let Some(stripped) = normalized.strip_prefix("mod/") {
            lookup.entry(stripped.to_string()).or_insert(position);
        } else if !normalized.ends_with(".mod") && !normalized.contains('/') {
            lookup
                .entry(format!("mod/{normalized}.mod"))
                .or_insert(position);
        }
        if let Some(name) = Path::new(&normalized).file_name().and_then(|name| name.to_str()) {
            lookup.entry(format!("leaf:{name}")).or_insert(position);
        }
    }
    lookup
}

fn load_enabled_config(game: &GameInstallation) -> (Vec<String>, String, bool) {
    if crate::mods::cities1::is_cities1(game) {
        let _path = crate::mods::cities1::state_path(game);
        let Ok(inventory) = crate::mods::cities1::discover_inventory(game, &[]) else {
            return (Vec::new(), "unreadable".to_string(), false);
        };
        let mut ids = Vec::new();
        for package in inventory
            .packages
            .iter()
            .filter(|package| package.enabled == Some(true))
        {
            ids.push(package.id.clone());
            if let Some(game_path) = Some(package.folder.as_path())
                .map(crate::games::fs_util::norm_key)
                .filter(|key| !key.is_empty())
            {
                ids.push(game_path.replace('\\', "/"));
            }
            if let Some(workshop_id) = package.workshop_id.as_ref() {
                ids.push(workshop_id.clone());
                ids.push(format!("mod/ugc_{workshop_id}.mod"));
            }
        }
        return (ids, inventory.state_revision, inventory.state_exists);
    }
    let path = loadfile::load_file_path(game);
    let exists = path.is_file();
    if !exists {
        return (Vec::new(), "missing".to_string(), false);
    }
    let revision = loadfile::file_revision(&path).unwrap_or_else(|_| "missing".to_string());
    let Ok(content) = loadfile::read_load_file(&path) else {
        return (Vec::new(), revision, true);
    };
    let mut ids = Vec::new();
    match content.kind {
        LoadFileKind::DlcLoadV0 => {
            ids.extend(content.enabled_mods.iter().cloned());
        }
        LoadFileKind::ContentLoadV1 | LoadFileKind::ContentLoadV1_1 => {
            ids.extend(content.enabled_mods.iter().cloned());
            ids.extend(content.enabled_ugc.iter().cloned());
        }
        LoadFileKind::PlaysetsJsonV1 => collect_eu5_enabled(&content.raw, &mut ids),
        LoadFileKind::PlaysetConfigV1 => collect_cs2_enabled(&content.raw, &mut ids),
    }
    let mut seen = HashSet::new();
    ids.retain(|id| !id.trim().is_empty() && seen.insert(id.to_ascii_lowercase()));
    (ids, revision, true)
}

fn collect_eu5_enabled(raw: &serde_json::Value, ids: &mut Vec<String>) {
    let Some(playsets) = raw
        .get("playsets")
        .and_then(|value| value.as_array())
        .cloned()
    else {
        return;
    };
    let active = playsets
        .iter()
        .find(|node| {
            node.get("isActive")
                .and_then(|value| value.as_bool())
                .unwrap_or(false)
        })
        .or_else(|| playsets.iter().find(|node| node.get("isActive").is_none()));
    let Some(entries) = active
        .and_then(|node| node.get("orderedListMods"))
        .and_then(|value| value.as_array())
        .cloned()
    else {
        return;
    };
    for entry in entries {
        let enabled = entry
            .get("isEnabled")
            .and_then(|value| value.as_bool())
            .unwrap_or(true);
        if !enabled {
            continue;
        }
        for field in ["path", "descriptor"] {
            if let Some(value) = entry.get(field).and_then(|value| value.as_str()) {
                ids.push(value.to_string());
            }
        }
    }
}

fn collect_cs2_enabled(raw: &serde_json::Value, ids: &mut Vec<String>) {
    let active_id = raw
        .get("activePlaysetId")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let Some(playsets) = raw
        .get("playsets")
        .and_then(|value| value.as_array())
        .cloned()
    else {
        return;
    };
    let active = playsets
        .iter()
        .find(|node| {
            node.get("id")
                .and_then(|value| value.as_str())
                .map(|id| id.eq_ignore_ascii_case(active_id))
                .unwrap_or(false)
        })
        .or_else(|| playsets.first());
    let Some(mods) = active
        .and_then(|node| node.get("mods"))
        .and_then(|value| value.as_array())
        .cloned()
    else {
        return;
    };
    for item in mods {
        let enabled = item
            .get("isEnabled")
            .and_then(|value| value.as_bool())
            .unwrap_or(true);
        if !enabled {
            continue;
        }
        for field in ["sourceId", "path"] {
            if let Some(value) = item.get(field).and_then(|value| value.as_str()) {
                ids.push(value.to_string());
            }
        }
    }
}

fn resolve_enabled(
    game: &GameInstallation,
    rows: &[ModEntry],
) -> (Vec<(ModEntry, bool, usize)>, Vec<String>, String, bool) {
    let (ids, load_revision, load_exists) = load_enabled_config(game);
    let lookup = enabled_lookup(&ids);
    let mut resolved: Vec<(ModEntry, bool, usize)> = rows
        .iter()
        .map(|entry| {
            let variants = mod_id_variants(entry);
            let position = variants
                .iter()
                .filter_map(|variant| lookup.get(variant).copied())
                .min();
            let enabled = if load_exists {
                entry.enabled || position.is_some()
            } else {
                entry.enabled
            };
            (entry.clone(), enabled, position.unwrap_or(usize::MAX))
        })
        .collect();
    resolved.sort_by(|left, right| {
        let left_enabled = left.1;
        let right_enabled = right.1;
        right_enabled
            .cmp(&left_enabled)
            .then_with(|| left.2.cmp(&right.2))
            .then_with(|| {
                left.0
                    .name
                    .to_ascii_lowercase()
                    .cmp(&right.0.name.to_ascii_lowercase())
            })
            .then_with(|| {
                left.0
                    .id
                    .to_ascii_lowercase()
                    .cmp(&right.0.id.to_ascii_lowercase())
            })
            .then_with(|| left.0.id.cmp(&right.0.id))
    });
    (resolved, ids, load_revision, load_exists)
}

fn config_revision(
    game: &GameInstallation,
    mods: &[IndexedMod],
    load_ids: &[String],
    load_revision: &str,
    load_exists: bool,
) -> String {
    let mut parts = vec![
        format!("game:{}", game.id.to_ascii_lowercase()),
        format!("load_exists:{load_exists}"),
        format!("load_revision:{load_revision}"),
    ];
    for id in load_ids {
        parts.push(format!("load_id:{}", id.to_ascii_lowercase()));
    }
    for item in mods {
        let mut fields = vec![
            format!("id:{}", item.mod_id.to_ascii_lowercase()),
            format!("enabled:{}", item.enabled),
            format!("order:{}", item.order),
            format!("source:{}", source_key(item.source)),
        ];
        for path in [item.dir_path.as_deref(), item.archive_path.as_deref()]
            .into_iter()
            .flatten()
        {
            fields.push(fs_util::norm_key(path));
        }
        for file in &item.files {
            fields.push(format!(
                "file:{}:{}",
                file.relative_path.to_ascii_lowercase(),
                file.fingerprint
            ));
        }
        parts.push(fields.join("|"));
    }
    hash_strings(&parts)
}

/// Digest of the complete index payload, including file fingerprints,
/// definitions and diagnostics. Useful for cache freshness checks.
pub fn index_digest(index: &IndexedGame) -> String {
    let json = serde_json::to_string(index).unwrap_or_default();
    sha256_hex(json.as_bytes())
}

/// Whether a Mod's declared supported version matches the installed version.
///
/// Returns `None` when either side is unparsable/empty (unknown), `Some(true)`
/// for an exact or wildcard prefix match, and `Some(false)` otherwise.
pub fn version_compatible(declared: &str, game_version: &str) -> Option<bool> {
    let declared = declared.trim();
    let game_version = game_version.trim();
    if declared.is_empty() || game_version.is_empty() {
        return None;
    }
    let declared_parts: Vec<&str> = declared.split('.').collect();
    let game_parts: Vec<&str> = game_version.split('.').collect();
    if declared_parts.is_empty() || game_parts.is_empty() {
        return None;
    }
    for (index, part) in declared_parts.iter().enumerate() {
        if *part == "*" {
            return Some(true);
        }
        let Some(game_part) = game_parts.get(index) else {
            return Some(false);
        };
        if !part.eq_ignore_ascii_case(game_part) {
            if let (Ok(left), Ok(right)) = (part.parse::<u64>(), game_part.parse::<u64>()) {
                if left != right {
                    return Some(false);
                }
            } else {
                return Some(false);
            }
        }
    }
    Some(true)
}
fn issue_sort_key(issue: &ModIssue) -> (u8, String, usize, String, String, String) {
    let severity = match issue.severity {
        FindingSeverity::Critical => 0u8,
        FindingSeverity::Warning => 1,
        FindingSeverity::Info => 2,
    };
    let kind = format!("{:?}", issue.kind);
    (
        severity,
        issue.path.clone().unwrap_or_default().to_ascii_lowercase(),
        issue.line.unwrap_or(0),
        kind,
        issue.mod_ids.join(",").to_ascii_lowercase(),
        issue.summary.clone(),
    )
}

fn sort_and_dedup_issues(issues: &mut Vec<ModIssue>) {
    issues.sort_by(|left, right| issue_sort_key(left).cmp(&issue_sort_key(right)));
    issues.dedup();
}

fn normalize_replace_path(raw: &str) -> Option<String> {
    let normalized = raw
        .trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_end_matches('/')
        .to_ascii_lowercase();
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.contains(':')
        || normalized.split('/').any(|segment| segment == "..")
    {
        None
    } else {
        Some(normalized)
    }
}

fn dependency_matches(dependency: &str, enabled_mods: &[&IndexedMod]) -> bool {
    let trimmed = dependency.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.replace('\\', "/").to_ascii_lowercase();
    let base = lower.strip_prefix("mod/").unwrap_or(&lower).to_string();
    let base_no_ext = base
        .strip_suffix(".mod")
        .map(str::to_string)
        .unwrap_or_else(|| base.clone());
    let mut candidates = vec![lower.clone(), base.clone(), base_no_ext.clone()];
    if let Some((_, value)) = lower.split_once("workshop_item_id") {
        let value = value
            .trim_start_matches(|ch: char| matches!(ch, ' ' | '=' | '\t' | '"'))
            .trim_end_matches('"')
            .to_string();
        if !value.is_empty() {
            candidates.push(value);
        }
    }
    for item in enabled_mods {
        let mut keys = vec![
            item.mod_id.to_ascii_lowercase(),
            item.name.trim().to_ascii_lowercase(),
        ];
        let mod_id = item.mod_id.to_ascii_lowercase();
        if let Some(stripped) = mod_id.strip_prefix("mod/") {
            keys.push(stripped.to_string());
            if let Some(base) = stripped.strip_suffix(".mod") {
                keys.push(base.to_string());
            }
        }
        if let Some(workshop) = &item.workshop_id {
            let lower_id = workshop.to_ascii_lowercase();
            keys.push(lower_id.clone());
            keys.push(format!("mod/ugc_{lower_id}.mod"));
            keys.push(format!("workshop_item_id = {lower_id}"));
            keys.push(format!("workshop_item_id={lower_id}"));
        }
        if candidates.iter().any(|candidate| keys.iter().any(|key| key == candidate)) {
            return true;
        }
    }
    false
}

/// Build the deterministic index of the current enabled configuration and all
/// known mods. `previous` enables incremental reuse of unchanged non-script
/// files; script files are always re-parsed so definitions and diagnostics are
/// never stale.
pub fn build_index(
    game: &GameInstallation,
    previous: Option<&IndexedGame>,
) -> AppResult<IndexedGame> {
    let rows = mods::scan_mods(game, &[])?;
    let profile = profile_for_game(&game.id);
    let (resolved, load_ids, load_revision, load_exists) = resolve_enabled(game, &rows);
    let mut mods: Vec<IndexedMod> = Vec::with_capacity(resolved.len());
    let mut mod_namespaces: Vec<(String, HashSet<String>)> = Vec::new();
    let mut mod_event_refs: Vec<(String, Vec<EventRef>)> = Vec::new();
    for (order, (entry, enabled, _position)) in resolved.into_iter().enumerate() {
        let descriptor = descriptor_data_for(game, &entry);
        let dependencies = descriptor
            .as_ref()
            .map(|data| data.dependencies.clone())
            .filter(|items| !items.is_empty())
            .unwrap_or_else(|| mods::dependencies_for(game, &entry));
        let replace_paths = descriptor
            .as_ref()
            .map(|data| data.replace_paths.clone())
            .unwrap_or_default();
        let supported_version = if !entry.supported_version.is_empty() {
            entry.supported_version.clone()
        } else {
            descriptor
                .as_ref()
                .and_then(|data| data.supported_version.clone())
                .unwrap_or_default()
        };
        let mut mod_issues: Vec<ModIssue> = Vec::new();
        for data in descriptor.iter() {
            for field in [data.path.as_deref(), data.archive.as_deref()]
                .into_iter()
                .flatten()
            {
                if unsafe_declared_path(field) {
                    mod_issues.push(ModIssue {
                        kind: ModIssueKind::PathEscape,
                        severity: FindingSeverity::Warning,
                        mod_ids: vec![entry.id.clone()],
                        path: Some(field.to_string()),
                        line: None,
                        summary: "描述符中的路径指向了 Mod 目录之外".to_string(),
                        evidence: vec![field.to_string()],
                    });
                }
            }
        }
        for replace in &replace_paths {
            if normalize_replace_path(replace).is_none() {
                mod_issues.push(ModIssue {
                    kind: ModIssueKind::PathEscape,
                    severity: FindingSeverity::Warning,
                    mod_ids: vec![entry.id.clone()],
                    path: Some(replace.clone()),
                    line: None,
                    summary: "replace_path 不是安全可控的相对游戏路径".to_string(),
                    evidence: vec![replace.clone()],
                });
            }
        }
        if enabled && version_compatible(&supported_version, &game.version) == Some(false) {
            mod_issues.push(ModIssue {
                kind: ModIssueKind::VersionMismatch,
                severity: FindingSeverity::Info,
                mod_ids: vec![entry.id.clone()],
                path: None,
                line: None,
                summary: format!(
                    "Mod 声明的支持版本 {} 与当前游戏版本 {} 不一致",
                    supported_version.trim(),
                    game.version.trim()
                ),
                evidence: vec![format!(
                    "supported_version={} game_version={}",
                    supported_version.trim(),
                    game.version.trim()
                )],
            });
        }
        let previous_files: Option<HashMap<String, IndexedFile>> = previous
            .and_then(|cached| {
                cached
                    .mods
                    .iter()
                    .find(|item| item.mod_id.eq_ignore_ascii_case(&entry.id))
            })
            .map(|cached| {
                cached
                    .files
                    .iter()
                    .map(|file| (file.relative_path.to_ascii_lowercase(), file.clone()))
                    .collect()
            });
        let directory = entry.path.as_deref().filter(|path| path.is_dir());
        let archive = entry.archive_path.as_deref().filter(|path| path.is_file());
        let output = if let Some(directory) = directory {
            scan_directory(directory, profile, &entry.id, previous_files.as_ref())
        } else if let Some(archive) = archive {
            scan_archive(archive, profile, &entry.id)
        } else {
            ScanOutput::default()
        };
        mod_issues.extend(output.issues);
        mod_issues.extend(repeated_definition_issues(&entry.id, &output.files));
        sort_and_dedup_issues(&mut mod_issues);
        if enabled {
            mod_namespaces.push((
                entry.id.clone(),
                output.namespaces.iter().cloned().collect(),
            ));
            mod_event_refs.push((entry.id.clone(), output.event_refs.clone()));
        }
        mods.push(IndexedMod {
            mod_id: entry.id.clone(),
            name: entry.name.clone(),
            source: entry.source,
            enabled,
            order,
            dir_path: entry.path.clone(),
            archive_path: entry.archive_path.clone(),
            supported_version,
            dependencies,
            replace_paths,
            workshop_id: entry.workshop_id.clone(),
            files: output.files,
            diagnostics: mod_issues,
        });
    }
    let mut diagnostics: Vec<ModIssue> = mods
        .iter()
        .filter(|item| item.enabled)
        .flat_map(|item| item.diagnostics.clone())
        .collect();
    collect_cross_mod_diagnostics(
        &mods,
        &mod_namespaces,
        &mod_event_refs,
        &mut diagnostics,
        load_exists,
    );
    sort_and_dedup_issues(&mut diagnostics);
    diagnostics.truncate(MAX_GAME_DIAGNOSTICS);
    let config_revision = config_revision(game, &mods, &load_ids, &load_revision, load_exists);
    Ok(IndexedGame {
        game_id: game.id.clone(),
        config_revision,
        built_at: String::new(),
        roots: vec![
            fs_util::norm_key(&game.mod_path),
            fs_util::norm_key(&game.user_data_dir),
        ],
        mods,
        diagnostics,
    })
}

/// Best-effort wrapper: scan failure degrades to an empty index so callers can
/// still analyze logs without failing the page.
pub fn build_index_best_effort(
    game: &GameInstallation,
    previous: Option<&IndexedGame>,
) -> IndexedGame {
    match build_index(game, previous) {
        Ok(index) => index,
        Err(_) => IndexedGame {
            game_id: game.id.clone(),
            config_revision: "unavailable".to_string(),
            built_at: String::new(),
            roots: Vec::new(),
            mods: Vec::new(),
            diagnostics: Vec::new(),
        },
    }
}
fn repeated_definition_issues(mod_id: &str, files: &[IndexedFile]) -> Vec<ModIssue> {
    let mut seen: BTreeMap<(String, String), (String, usize)> = BTreeMap::new();
    let mut issues = Vec::new();
    for file in files {
        for definition in &file.definitions {
            let key = (
                definition.database.clone(),
                definition.key.to_ascii_lowercase(),
            );
            match seen.get(&key) {
                Some((first_path, first_line)) => {
                    issues.push(ModIssue {
                        kind: ModIssueKind::DuplicateDefinition,
                        severity: FindingSeverity::Warning,
                        mod_ids: vec![mod_id.to_string()],
                        path: Some(file.relative_path.clone()),
                        line: Some(definition.line),
                        summary: format!(
                            "同一 Mod 重复定义 {}::{}（首次 {}:{}）",
                            definition.database, definition.key, first_path, first_line
                        ),
                        evidence: vec![
                            format!("{}:{}", first_path, first_line),
                            format!("{}:{}", file.relative_path, definition.line),
                        ],
                    });
                }
                None => {
                    seen.insert(key, (file.relative_path.clone(), definition.line));
                }
            }
        }
    }
    issues
}

fn collect_cross_mod_diagnostics(
    mods: &[IndexedMod],
    mod_namespaces: &[(String, HashSet<String>)],
    mod_event_refs: &[(String, Vec<EventRef>)],
    diagnostics: &mut Vec<ModIssue>,
    load_exists: bool,
) {
    let enabled: Vec<&IndexedMod> = mods.iter().filter(|item| item.enabled).collect();
    if enabled.is_empty() {
        return;
    }
    let all_namespaces: HashSet<String> = mod_namespaces
        .iter()
        .flat_map(|(_, namespaces)| namespaces.iter().cloned())
        .collect();
    let mut defined_events: HashSet<String> = HashSet::new();
    for item in &enabled {
        for file in &item.files {
            for definition in &file.definitions {
                if definition.database.starts_with("events/") || definition.kind == "event" {
                    defined_events.insert(definition.key.to_ascii_lowercase());
                }
            }
        }
    }
    let mut event_refs: Vec<EventRef> = mod_event_refs
        .iter()
        .flat_map(|(_, refs)| refs.iter().cloned())
        .collect();
    event_refs.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.line.cmp(&right.line))
            .then_with(|| left.event_id.cmp(&right.event_id))
            .then_with(|| left.mod_id.cmp(&right.mod_id))
    });
    for event_ref in event_refs {
        let namespace = event_ref
            .event_id
            .split('.')
            .next()
            .unwrap_or("")
            .to_string();
        if namespace.is_empty()
            || !all_namespaces.contains(&namespace)
            || defined_events.contains(&event_ref.event_id)
        {
            continue;
        }
        diagnostics.push(ModIssue {
            kind: ModIssueKind::UnknownReference,
            severity: FindingSeverity::Warning,
            mod_ids: vec![event_ref.mod_id.clone()],
            path: Some(event_ref.path.clone()),
            line: Some(event_ref.line),
            summary: format!(
                "on_action 引用了未定义的事件 {}（命名空间 {} 已由启用 Mod 声明）",
                event_ref.event_id, namespace
            ),
            evidence: vec![format!("{}:{}", event_ref.path, event_ref.line)],
        });
    }
    let mut definitions: BTreeMap<(String, String), Vec<(&IndexedMod, String, usize)>> =
        BTreeMap::new();
    let mut files_by_path: BTreeMap<String, Vec<(&IndexedMod, String)>> = BTreeMap::new();
    for item in &enabled {
        for file in &item.files {
            files_by_path
                .entry(file.relative_path.to_ascii_lowercase())
                .or_default()
                .push((item, file.relative_path.clone()));
            for definition in &file.definitions {
                let key = (
                    definition.database.to_ascii_lowercase(),
                    definition.key.to_ascii_lowercase(),
                );
                definitions
                    .entry(key)
                    .or_default()
                    .push((item, file.relative_path.clone(), definition.line));
            }
        }
    }
    for ((database, key), entries) in &definitions {
        let distinct_mods: BTreeSet<&str> =
            entries.iter().map(|(item, _, _)| item.mod_id.as_str()).collect();
        if distinct_mods.len() < 2 {
            continue;
        }
        let mut ordered_entries = entries.clone();
        ordered_entries.sort_by(|left, right| {
            left.0
                .order
                .cmp(&right.0.order)
                .then_with(|| left.1.cmp(&right.1))
                .then_with(|| left.2.cmp(&right.2))
        });
        let Some((_, last_path, last_line)) = ordered_entries.last().cloned() else {
            continue;
        };
        let mod_ids: Vec<String> = ordered_entries
            .iter()
            .map(|(item, _, _)| item.mod_id.clone())
            .collect();
        diagnostics.push(ModIssue {
            kind: ModIssueKind::OverrideNotice,
            severity: FindingSeverity::Info,
            mod_ids,
            path: Some(last_path),
            line: Some(last_line),
            summary: format!(
                "{} 个已启用 Mod 定义了 {}::{}；按加载顺序后加载者覆盖前者（合法覆盖）",
                distinct_mods.len(),
                database,
                key
            ),
            evidence: ordered_entries
                .iter()
                .map(|(item, path, line)| format!("{}:{} {}", item.name, path, line))
                .collect(),
        });
    }
    for (_, entries) in &files_by_path {
        let distinct_mods: BTreeSet<&str> =
            entries.iter().map(|(item, _)| item.mod_id.as_str()).collect();
        if distinct_mods.len() < 2 {
            continue;
        }
        let mut ordered_entries = entries.clone();
        ordered_entries.sort_by(|left, right| {
            left.0
                .order
                .cmp(&right.0.order)
                .then_with(|| left.1.cmp(&right.1))
        });
        let mod_ids: Vec<String> = ordered_entries
            .iter()
            .map(|(item, _)| item.mod_id.clone())
            .collect();
        let last = ordered_entries.last().cloned();
        let path = last.map(|(_, path)| path);
        let summary_path = path.clone().unwrap_or_default();
        diagnostics.push(ModIssue {
            kind: ModIssueKind::OverrideNotice,
            severity: FindingSeverity::Info,
            mod_ids,
            path,
            line: None,
            summary: format!(
                "{} 个已启用 Mod 覆盖同一相对文件路径 {}（合法文件覆盖）",
                distinct_mods.len(),
                summary_path
            ),
            evidence: ordered_entries
                .iter()
                .map(|(item, path)| format!("{}:{}", item.name, path))
                .collect(),
        });
    }
    if load_exists {
        let enabled_refs: Vec<&IndexedMod> = enabled.iter().copied().collect();
        for item in &enabled {
            for dependency in &item.dependencies {
                let trimmed = dependency.trim();
                if trimmed.is_empty() || trimmed.to_ascii_lowercase().starts_with("game version") {
                    continue;
                }
                if !dependency_matches(trimmed, &enabled_refs) {
                    diagnostics.push(ModIssue {
                        kind: ModIssueKind::MissingDependency,
                        severity: FindingSeverity::Warning,
                        mod_ids: vec![item.mod_id.clone()],
                        path: None,
                        line: None,
                        summary: format!(
                            "已启用 Mod {} 声明的依赖 {} 未在当前启用配置中找到",
                            item.name, trimmed
                        ),
                        evidence: vec![format!("{} -> {}", item.name, trimmed)],
                    });
                }
            }
        }
    }
    let mut conflict_pairs: BTreeSet<(String, String, String)> = BTreeSet::new();
    for left in &enabled {
        for right in &enabled {
            if left.order >= right.order {
                continue;
            }
            for left_path in &left.replace_paths {
                let Some(normalized_left) = normalize_replace_path(left_path) else {
                    continue;
                };
                for right_path in &right.replace_paths {
                    let Some(normalized_right) = normalize_replace_path(right_path) else {
                        continue;
                    };
                    let overlaps = normalized_left == normalized_right
                        || normalized_left.starts_with(&format!("{normalized_right}/"))
                        || normalized_right.starts_with(&format!("{normalized_left}/"));
                    if !overlaps {
                        continue;
                    }
                    let key = (
                        left.mod_id.clone(),
                        right.mod_id.clone(),
                        normalized_left.clone(),
                    );
                    if !conflict_pairs.insert(key) {
                        continue;
                    }
                    diagnostics.push(ModIssue {
                        kind: ModIssueKind::ReplacePathConflict,
                        severity: FindingSeverity::Warning,
                        mod_ids: vec![left.mod_id.clone(), right.mod_id.clone()],
                        path: Some(normalized_left.clone()),
                        line: None,
                        summary: format!(
                            "replace_path 重叠：{} 与 {} 声明了重叠的目录替换",
                            left.name, right.name
                        ),
                        evidence: vec![
                            format!("{}: replace_path {}", left.name, left_path),
                            format!("{}: replace_path {}", right.name, right_path),
                        ],
                    });
                }
            }
        }
    }
    for replacer in &enabled {
        for replace_path in &replacer.replace_paths {
            let Some(directory) = normalize_replace_path(replace_path) else {
                continue;
            };
            let prefix = format!("{directory}/");
            for affected in &enabled {
                if affected.mod_id.eq_ignore_ascii_case(&replacer.mod_id)
                    || affected.order >= replacer.order
                {
                    continue;
                }
                let count = affected
                    .files
                    .iter()
                    .filter(|file| {
                        let lower = file.relative_path.to_ascii_lowercase();
                        lower == directory || lower.starts_with(&prefix)
                    })
                    .count();
                if count == 0 {
                    continue;
                }
                diagnostics.push(ModIssue {
                    kind: ModIssueKind::ReplacePathConflict,
                    severity: FindingSeverity::Warning,
                    mod_ids: vec![replacer.mod_id.clone(), affected.mod_id.clone()],
                    path: Some(directory.clone()),
                    line: None,
                    summary: format!(
                        "{} 的 replace_path {} 会覆盖先加载的 {} 的 {} 个文件",
                        replacer.name, directory, affected.name, count
                    ),
                    evidence: vec![format!("{}: replace_path {}", replacer.name, replace_path)],
                });
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::{Capabilities, GameInstallation};

    fn fixture_game(root: &Path, id: &str) -> GameInstallation {
        let user = root.join("user");
        let install = root.join("install");
        fs::create_dir_all(&install).unwrap();
        let support = games::known_support(id);
        GameInstallation {
            id: id.to_string(),
            raw_game_id: id.to_string(),
            display_name: games::known_display_name(id).unwrap_or(id).to_string(),
            version: "1.21.0".to_string(),
            raw_version: "1.21.0".to_string(),
            install_root: install.clone(),
            launcher_settings_path: install.join("launcher-settings.json"),
            user_data_dir: user.clone(),
            exe_path: install.join("game.exe"),
            exe_args: Vec::new(),
            format_version: "0".to_string(),
            support,
            capabilities: Capabilities::for_game(id, support),
            app_id: None,
            theme_file: None,
            dlc_path: install,
            mod_path: user.join("mod"),
            discovery_source: "fixture".to_string(),
            missing: false,
        }
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    fn add_mod(game: &GameInstallation, id: &str, descriptor_extra: &str, files: &[(&str, &str)]) {
        write_file(
            &game.mod_path.join(format!("{id}.mod")),
            format!("name=\"{id}\"\npath=\"mod/{id}\"\n{descriptor_extra}").as_bytes(),
        );
        for (relative, text) in files {
            write_file(&game.mod_path.join(id).join(relative), text.as_bytes());
        }
    }

    fn enable(game: &GameInstallation, ids: &[&str]) {
        let entries = ids
            .iter()
            .map(|id| format!("\"mod/{id}.mod\""))
            .collect::<Vec<_>>()
            .join(",");
        write_file(
            &game.user_data_dir.join("dlc_load.json"),
            format!("{{\"enabled_mods\":[{entries}]}}").as_bytes(),
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("pdxnext-crash-index-{name}-{}", stamp));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn enabled_config_attributes_definitions_and_keeps_overrides_as_hints() {
        let root = scratch("enabled");
        let game = fixture_game(&root, "ck3");
        add_mod(
            &game,
            "alpha",
            "",
            &[(
                "common/landed_titles/titles.txt",
                "namespace = shared\nalpha_title = { color = red }\n",
            )],
        );
        add_mod(
            &game,
            "beta",
            "",
            &[(
                "common/landed_titles/titles.txt",
                "shared_event = { color = blue }\n",
            )],
        );
        enable(&game, &["alpha", "beta"]);
        let index = build_index(&game, None).unwrap();
        assert_eq!(index.mods.len(), 2);
        assert!(index.mods.iter().all(|item| item.enabled));
        let alpha = index
            .mods
            .iter()
            .find(|item| item.mod_id == "mod/alpha.mod")
            .unwrap();
        let beta = index
            .mods
            .iter()
            .find(|item| item.mod_id == "mod/beta.mod")
            .unwrap();
        assert!(alpha.order < beta.order);
        assert!(index.mods[0]
            .files
            .iter()
            .any(|file| file.relative_path == "common/landed_titles/titles.txt"));
        let notices: Vec<&ModIssue> = index
            .diagnostics
            .iter()
            .filter(|issue| issue.kind == ModIssueKind::OverrideNotice)
            .collect();
        assert!(notices
            .iter()
            .any(|issue| issue.summary.contains("合法")));
        assert!(notices.iter().all(|issue| issue.severity == FindingSeverity::Info));
        assert!(index
            .diagnostics
            .iter()
            .all(|issue| issue.severity != FindingSeverity::Critical));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn disabled_mods_do_not_participate_in_enabled_diagnostics() {
        let root = scratch("disabled");
        let game = fixture_game(&root, "ck3");
        add_mod(
            &game,
            "alpha",
            "",
            &[("common/scripted_effects/effects.txt", "shared = { a = b }\n")],
        );
        add_mod(
            &game,
            "beta",
            "",
            &[("common/scripted_effects/effects.txt", "shared = { c = d }\n")],
        );
        enable(&game, &["alpha"]);
        let index = build_index(&game, None).unwrap();
        let beta = index.mods.iter().find(|item| item.mod_id == "mod/beta.mod").unwrap();
        assert!(!beta.enabled);
        assert!(beta
            .files
            .iter()
            .flat_map(|file| file.definitions.iter())
            .any(|definition| definition.key == "shared"));
        assert!(index
            .diagnostics
            .iter()
            .all(|issue| issue.kind != ModIssueKind::OverrideNotice));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn replace_path_and_missing_dependency_are_reported_conservatively() {
        let root = scratch("replace");
        let game = fixture_game(&root, "ck3");
        add_mod(
            &game,
            "alpha",
            "dependencies={ \"workshop_item_id = 123\" }\n",
            &[("common/landed_titles/titles.txt", "alpha_title = { color = red }\n")],
        );
        add_mod(
            &game,
            "beta",
            "replace_path=\"common/landed_titles\"\n",
            &[("common/landed_titles/other.txt", "beta_title = { color = blue }\n")],
        );
        enable(&game, &["alpha", "beta"]);
        let index = build_index(&game, None).unwrap();
        assert!(index
            .diagnostics
            .iter()
            .any(|issue| issue.kind == ModIssueKind::MissingDependency));
        assert!(index
            .diagnostics
            .iter()
            .any(|issue| issue.kind == ModIssueKind::ReplacePathConflict));
        assert!(index
            .diagnostics
            .iter()
            .all(|issue| issue.severity != FindingSeverity::Critical));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn syntax_errors_and_unknown_event_references_are_bounded() {
        let root = scratch("syntax");
        let game = fixture_game(&root, "ck3");
        add_mod(
            &game,
            "alpha",
            "",
            &[
                ("events/ns_events.txt", "namespace = ns\nns.one = { }\n"),
                (
                    "common/on_actions/actions.txt",
                    "on_start = { events = { ns.one ns.missing } }\n",
                ),
                ("common/scripted_effects/broken.txt", "broken = { a = b\n"),
                ("common/scripted_effects/quote.txt", "quoted = { a = \"unterminated }\n"),
            ],
        );
        enable(&game, &["alpha"]);
        let index = build_index(&game, None).unwrap();
        let issues = &index.diagnostics;
        assert!(issues
            .iter()
            .any(|issue| issue.kind == ModIssueKind::UnknownReference));
        assert!(issues
            .iter()
            .filter(|issue| issue.kind == ModIssueKind::SyntaxError)
            .count()
            >= 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn signatures_are_deterministic_and_invalidation_changes_revision() {
        let root = scratch("revision");
        let game = fixture_game(&root, "ck3");
        add_mod(
            &game,
            "alpha",
            "",
            &[("common/landed_titles/titles.txt", "alpha_title = { color = red }\n")],
        );
        enable(&game, &["alpha"]);
        let first = build_index(&game, None).unwrap();
        let second = build_index(&game, None).unwrap();
        assert_eq!(first, second);
        assert_ne!(first.config_revision, "missing");
        write_file(
            &game.mod_path.join("alpha/common/landed_titles/titles.txt"),
            b"alpha_title = { color = green }\n",
        );
        let third = build_index(&game, Some(&first)).unwrap();
        assert_ne!(first.config_revision, third.config_revision);
        assert_ne!(first.mods[0].files[0].fingerprint, third.mods[0].files[0].fingerprint);
        enable(&game, &[]);
        let fourth = build_index(&game, Some(&third)).unwrap();
        assert!(fourth.mods.iter().all(|item| !item.enabled));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn relative_paths_are_normalized_and_escape_attempts_are_rejected() {
        assert_eq!(normalize_relative_text("Common//titles.txt"), Some("Common/titles.txt".to_string()));
        assert_eq!(normalize_relative_text("a\\b\\c.txt"), Some("a/b/c.txt".to_string()));
        assert_eq!(normalize_relative_text("../secret.txt"), None);
        assert_eq!(normalize_relative_text("/abs/secret.txt"), None);
        assert_eq!(normalize_relative_text("C:/Users/secret.txt"), None);
        assert_eq!(normalize_relative_text("a/../b.txt"), None);
        assert!(unsafe_declared_path("../outside"));
        assert!(unsafe_declared_path("C:\\outside"));
        assert!(!unsafe_declared_path("mod/alpha"));
    }

    #[test]
    fn version_matching_distinguishes_unknown_wildcard_and_mismatch() {
        assert_eq!(version_compatible("1.21.*", "1.21.0"), Some(true));
        assert_eq!(version_compatible("1.20.*", "1.21.0"), Some(false));
        assert_eq!(version_compatible("", "1.21.0"), None);
        assert_eq!(version_compatible("1.21", ""), None);
        assert_eq!(version_compatible("1.21.0", "1.21.0"), Some(true));
    }

    #[test]
    fn archive_entries_are_indexed_with_definitions_and_descriptor_metadata() {
        let root = scratch("archive");
        let game = fixture_game(&root, "ck3");
        let archive = game.mod_path.join("alpha.zip");
        let bytes = stored_zip(&[
            (
                "descriptor.mod",
                b"name=\"Alpha\"\ndependencies={ \"workshop_item_id = 55\" }\nreplace_path=\"common/landed_titles\"\n",
            ),
            (
                "common/scripted_effects/alpha.txt",
                b"alpha_effect = { a = b }\n",
            ),
            ("events/ns.txt", b"namespace = ns\nns.one = { }\n"),
        ]);
        write_file(&archive, &bytes);
        write_file(
            &game.mod_path.join("alpha.mod"),
            b"name=\"Alpha\"\narchive=\"mod/alpha.zip\"\n",
        );
        enable(&game, &["alpha"]);
        let index = build_index(&game, None).unwrap();
        let alpha = index
            .mods
            .iter()
            .find(|item| item.mod_id == "mod/alpha.mod")
            .unwrap();
        assert!(alpha.enabled);
        assert!(alpha.files.iter().all(|file| file.archive));
        assert!(alpha
            .files
            .iter()
            .flat_map(|file| file.definitions.iter())
            .any(|definition| definition.key == "alpha_effect"));
        assert!(alpha
            .dependencies
            .iter()
            .any(|item| item.contains("workshop_item_id")));
        assert!(alpha
            .replace_paths
            .iter()
            .any(|item| item == "common/landed_titles"));
        let _ = fs::remove_dir_all(&root);
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut output = Vec::new();
        let mut central = Vec::new();
        for (name, data) in entries {
            let name = name.as_bytes();
            let offset = output.len() as u32;
            let crc = crc32(data);
            output.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            output.extend_from_slice(&20u16.to_le_bytes());
            output.extend_from_slice(&0x0800u16.to_le_bytes());
            output.extend_from_slice(&0u16.to_le_bytes());
            output.extend_from_slice(&0u16.to_le_bytes());
            output.extend_from_slice(&0u16.to_le_bytes());
            output.extend_from_slice(&crc.to_le_bytes());
            output.extend_from_slice(&(data.len() as u32).to_le_bytes());
            output.extend_from_slice(&(data.len() as u32).to_le_bytes());
            output.extend_from_slice(&(name.len() as u16).to_le_bytes());
            output.extend_from_slice(&0u16.to_le_bytes());
            output.extend_from_slice(name);
            output.extend_from_slice(data);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0x0800u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name);
        }
        let central_offset = output.len() as u32;
        let central_size = central.len() as u32;
        output.extend_from_slice(&central);
        output.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        output.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        output.extend_from_slice(&central_size.to_le_bytes());
        output.extend_from_slice(&central_offset.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output
    }}
