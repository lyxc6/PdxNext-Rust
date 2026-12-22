//! Diagnostics backend: bounded log discovery/tail, secret redaction, cache
//! sizes, network/proxy checks, startup timing and redacted report export.

pub mod perf;
pub mod runtime;
pub mod system;
pub mod summary;
pub mod viewer;

use crate::contracts::{AppError, AppResult, DiagnosticEntry, ErrorKind};
use crate::settings::{redact_proxy, AppSettings};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_LOG_TAIL_BYTES: u64 = 16 * 1024;
pub const MAX_LOG_TAIL_BYTES: u64 = 1024 * 1024;
const MAX_LOG_FILES: usize = 40;
const MAX_SCAN_DEPTH: usize = 3;
const MAX_SCAN_ENTRIES: usize = 20_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LogSummary {
    pub lines: usize,
    pub errors: usize,
    pub warnings: usize,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LogFileInfo {
    pub path: PathBuf,
    pub source: String,
    pub size_bytes: u64,
    pub modified: Option<String>,
    pub preview: String,
    pub truncated: bool,
    pub summary: LogSummary,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CacheInfo {
    pub name: String,
    pub path: PathBuf,
    pub exists: bool,
    pub size_bytes: u64,
    pub file_count: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SystemInfo {
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub cpu_threads: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SystemDiagnostics {
    pub system: SystemInfo,
    pub data_root: PathBuf,
    pub game_count: usize,
    pub logs: Vec<LogFileInfo>,
    pub caches: Vec<CacheInfo>,
    pub warnings: Vec<DiagnosticEntry>,
    pub proxy_summary: String,
    pub startup_ms: Option<u64>,
    pub settings_redacted_json: String,
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}

fn now_unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or_default()
}

pub fn system_info() -> SystemInfo {
    SystemInfo {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        cpu_threads: std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(1),
    }
}

/// Returns secrets from settings that must never appear in logs or exports.
pub fn log_secrets(settings: &AppSettings) -> Vec<String> {
    let mut secrets = Vec::new();
    if !settings.translation_api_key.trim().is_empty() {
        secrets.push(settings.translation_api_key.trim().to_string());
    }
    if !settings.proxy_url.trim().is_empty() {
        if let Some(credentials) = proxy_credentials(&settings.proxy_url) {
            secrets.push(credentials);
        }
    }
    if let Some(hash) = settings.mcp_access_key_sha256.as_ref() {
        if !hash.trim().is_empty() {
            secrets.push(hash.trim().to_string());
        }
    }
    secrets
}

fn proxy_credentials(url: &str) -> Option<String> {
    let (_, after_scheme) = url.split_once("://")?;
    let at = after_scheme.find('@')?;
    let credentials = &after_scheme[..at];
    (!credentials.is_empty()).then(|| credentials.to_string())
}

fn redact_url_credentials(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(scheme_pos) = rest.find("://") {
        output.push_str(&rest[..scheme_pos + 3]);
        let after = &rest[scheme_pos + 3..];
        let delimiter = after.char_indices().find(|(_, ch)| {
            *ch == '@' || ch.is_whitespace() || matches!(*ch, '"' | '\'' | '<' | '>')
        });
        match delimiter {
            Some((at, '@')) => {
                output.push_str("***");
                rest = &after[at..];
            }
            _ => {
                rest = after;
            }
        }
    }
    output.push_str(rest);
    output
}

fn redact_prefixed_tokens(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("pdxmcp_") {
        output.push_str(&rest[..pos]);
        output.push_str("pdxmcp_***");
        let after = &rest[pos + "pdxmcp_".len()..];
        let consumed = after
            .char_indices()
            .find(|(_, ch)| !(ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-'))
            .map(|(index, _)| index)
            .unwrap_or(after.len());
        rest = &after[consumed..];
    }
    output.push_str(rest);
    output
}

fn redact_bearer_tokens(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("Bearer ") {
        output.push_str(&rest[..pos]);
        output.push_str("Bearer ***");
        let after = &rest[pos + "Bearer ".len()..];
        let consumed = after
            .char_indices()
            .find(|(_, ch)| ch.is_whitespace() || matches!(*ch, '"' | '\'' | ',' | '}'))
            .map(|(index, _)| index)
            .unwrap_or(after.len());
        rest = &after[consumed..];
    }
    output.push_str(rest);
    output
}

/// Redacts explicit secrets plus URL credentials, bearer tokens and PdxNext
/// MCP access keys. Safe for rendering into diagnostics and writing reports.
pub fn redact_text(text: &str, secrets: &[String]) -> String {
    let mut redacted = text.to_string();
    for secret in secrets {
        let trimmed = secret.trim();
        if trimmed.len() >= 3 {
            redacted = redacted.replace(trimmed, "***");
        }
    }
    redacted = redact_url_credentials(&redacted);
    redacted = redact_prefixed_tokens(&redacted);
    redact_bearer_tokens(&redacted)
}

pub fn redacted_settings_json(settings: &AppSettings) -> String {
    let mut redacted = settings.redacted();
    if !redacted.proxy_url.is_empty() {
        redacted.proxy_url = redact_proxy(&redacted.proxy_url);
    }
    serde_json::to_string_pretty(&redacted).unwrap_or_else(|_| "{}".to_string())
}

/// Reads at most `max_bytes` from the end of a log file. `truncated` reports
/// whether earlier bytes were omitted; a partial leading line is dropped.
pub fn read_log_tail(path: &Path, max_bytes: u64) -> AppResult<(String, bool)> {
    let bound = max_bytes.clamp(1, MAX_LOG_TAIL_BYTES);
    let mut file = File::open(path).map_err(|error| AppError::path(path, error))?;
    let length = file
        .metadata()
        .map_err(|error| AppError::path(path, error))?
        .len();
    let truncated = length > bound;
    if truncated {
        file.seek(SeekFrom::Start(length - bound))
            .map_err(|error| AppError::path(path, error))?;
    }
    let mut buffer = Vec::new();
    file.take(bound).read_to_end(&mut buffer)
        .map_err(|error| AppError::path(path, error))?;
    let mut text = String::from_utf8_lossy(&buffer).into_owned();
    if truncated {
        if let Some(newline) = text.find('\n') {
            text.drain(..=newline);
        }
    }
    Ok((text, truncated))
}

pub fn summarize_log(text: &str) -> LogSummary {
    let mut summary = LogSummary {
        lines: 0,
        errors: 0,
        warnings: 0,
        last_error: None,
    };
    for line in text.lines() {
        summary.lines += 1;
        let lower = line.to_ascii_lowercase();
        if lower.contains("error") || lower.contains("exception") || lower.contains("crash") {
            summary.errors += 1;
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                summary.last_error = Some(trimmed.chars().take(300).collect());
            }
        }
        if lower.contains("warn") {
            summary.warnings += 1;
        }
    }
    summary
}

fn collect_log_paths(dir: &Path, depth: usize, output: &mut Vec<PathBuf>) {
    if depth > MAX_SCAN_DEPTH || output.len() >= MAX_LOG_FILES * 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if output.len() >= MAX_LOG_FILES * 4 {
            break;
        }
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if depth < MAX_SCAN_DEPTH
                && !matches!(
                    name.as_str(),
                    "content" | "gfx" | "sound" | "music" | "localisation" | "common" | "events"
                )
            {
                collect_log_paths(&path, depth + 1, output);
            }
        } else if file_type.is_file() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let is_log = name.ends_with(".log") || name.ends_with(".log.1") || name == "error.log";
            if is_log {
                output.push(path);
            }
        }
    }
}

fn timestamp_text(seconds: u64) -> String {
    seconds.to_string()
}

/// Discovers `.log` files in game directories and the application data root,
/// capped and ordered newest-first. Log previews are tailed and redacted.
pub fn discover_logs(
    game_dirs: &[PathBuf],
    data_root: &Path,
    settings: &AppSettings,
) -> Vec<LogFileInfo> {
    let secrets = log_secrets(settings);
    let mut paths = Vec::new();
    for game_dir in game_dirs {
        collect_log_paths(&game_dir.join("logs"), 0, &mut paths);
        collect_log_paths(game_dir, 0, &mut paths);
    }
    collect_log_paths(&data_root.join("logs"), 0, &mut paths);
    let mut seen = HashSet::new();
    let mut discovered: Vec<(PathBuf, u64, Option<u64>, bool)> = Vec::new();
    let app_root_key = data_root.to_string_lossy().to_ascii_lowercase();
    for path in paths {
        let key = path.to_string_lossy().to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs());
        let is_app = path
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with(&app_root_key);
        discovered.push((path, metadata.len(), modified, is_app));
    }
    discovered.sort_by(|left, right| right.2.cmp(&left.2).then_with(|| left.0.cmp(&right.0)));
    discovered.truncate(MAX_LOG_FILES);
    discovered
        .into_iter()
        .map(|(path, size_bytes, modified, is_app)| {
            let (preview, truncated) = read_log_tail(&path, DEFAULT_LOG_TAIL_BYTES)
                .unwrap_or_else(|_| (String::new(), false));
            let preview = redact_text(&preview, &secrets);
            let summary = summarize_log(&preview);
            LogFileInfo {
                path,
                source: if is_app {
                    "application".to_string()
                } else {
                    "game".to_string()
                },
                size_bytes,
                modified: modified.map(timestamp_text),
                preview,
                truncated,
                summary,
            }
        })
        .collect()
}

fn directory_stats(root: &Path) -> (u64, u64) {
    let mut stack = vec![root.to_path_buf()];
    let mut files = 0u64;
    let mut bytes = 0u64;
    let mut entries_seen = 0usize;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            entries_seen += 1;
            if entries_seen > MAX_SCAN_ENTRIES {
                return (bytes, files);
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                stack.push(entry.path());
            } else if file_type.is_file() {
                cells_add(&mut bytes, &mut files, &entry.path());
            }
        }
    }
    (bytes, files)
}

fn cells_add(bytes: &mut u64, files: &mut u64, path: &Path) {
    if let Ok(metadata) = fs::metadata(path) {
        *bytes = bytes.saturating_add(metadata.len());
        *files = files.saturating_add(1);
    }
}

pub fn cache_sizes(data_root: &Path) -> Vec<CacheInfo> {
    let candidates = [
        ("cache", "cache"),
        ("thumbnails", "thumbnails"),
        ("workshop-cache", "workshop-cache"),
        ("updates", "updates"),
        ("logs", "logs"),
    ];
    candidates
        .into_iter()
        .map(|(name, directory)| {
            let path = data_root.join(directory);
            let exists = fs::symlink_metadata(&path)
                .is_ok_and(|info| runtime::is_local_directory(&info));
            let (size_bytes, file_count) = if exists {
                directory_stats(&path)
            } else {
                (0, 0)
            };
            CacheInfo {
                name: name.to_string(),
                path,
                exists,
                size_bytes,
                file_count,
            }
        })
        .collect()
}

pub fn network_warnings(settings: &AppSettings) -> Vec<DiagnosticEntry> {
    let mut warnings = Vec::new();
    if settings.proxy_mode == "manual" {
        if settings.proxy_url.trim().is_empty() {
            warnings.push(DiagnosticEntry {
                id: "proxy-empty".to_string(),
                category: "network".to_string(),
                title: "手动代理未填写地址".to_string(),
                detail: "代理模式为 manual，但地址为空；网络请求将按直连处理。".to_string(),
                severity: "warning".to_string(),
                path: None,
                recommendation: "在设置中填写代理地址，或切换为直连/跟随系统。".to_string(),
            });
        } else if !settings.proxy_url.contains("://") {
            warnings.push(DiagnosticEntry {
                id: "proxy-scheme".to_string(),
                category: "network".to_string(),
                title: "手动代理缺少协议前缀".to_string(),
                detail: "解析时会补全 http://；建议显式填写 http:// 或 https://。".to_string(),
                severity: "info".to_string(),
                path: None,
                recommendation: "将代理地址写为完整 URL。".to_string(),
            });
        }
    }
    if settings.online_images_enabled
        && settings.proxy_mode == "manual"
        && settings.proxy_url.trim().is_empty()
    {
        warnings.push(DiagnosticEntry {
            id: "images-network".to_string(),
            category: "network".to_string(),
            title: "在线图片已开启但代理无效".to_string(),
            detail: "在线封面请求可能失败并回落到本地缓存。".to_string(),
            severity: "info".to_string(),
            path: None,
            recommendation: "检查代理，或关闭在线封面仅用本地图片。".to_string(),
        });
    }
    if !matches!(settings.translation_engine.as_str(), "off")
        && settings.translation_engine != "auto"
        && settings.translation_engine != "google_free"
        && settings.translation_api_base.trim().is_empty()
    {
        warnings.push(DiagnosticEntry {
            id: "translation-base".to_string(),
            category: "translation".to_string(),
            title: "翻译服务未配置 API 地址".to_string(),
            detail: format!(
                "翻译引擎为 {}，但 API 地址为空。",
                settings.translation_engine
            ),
            severity: "warning".to_string(),
            path: None,
            recommendation: "填写翻译 API 基础地址，或将翻译引擎设为关闭/自动。".to_string(),
        });
    }
    warnings
}

pub fn startup_marker_path(data_root: &Path) -> PathBuf {
    data_root.join("startup.json")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StartupMarker {
    started_unix_ms: u64,
}

/// Rotates `path` to `<path>.1` when its size exceeds `max_bytes`.
pub fn rotate_log_if_needed(path: &Path, max_bytes: u64) -> AppResult<bool> {
    let limit = max_bytes.max(1024);
    let Ok(meta) = fs::metadata(path) else {
        return Ok(false);
    };
    if meta.len() <= limit {
        return Ok(false);
    }
    let backup = PathBuf::from(format!("{}.1", path.display()));
    if backup.exists() {
        let _ = fs::remove_file(&backup);
    }
    fs::rename(path, &backup).map_err(|error| AppError::path(path, error))?;
    Ok(true)
}

/// Writes a startup marker if none exists for this process invocation.
pub fn write_startup_marker(data_root: &Path) -> AppResult<()> {
    fs::create_dir_all(data_root).map_err(|error| AppError::path(data_root, error))?;
    let path = startup_marker_path(data_root);
    let marker = StartupMarker {
        started_unix_ms: now_unix_millis(),
    };
    let bytes =
        serde_json::to_vec(&marker).map_err(|error| AppError::io("序列化启动标记", error))?;
    fs::write(&path, bytes).map_err(|error| AppError::path(&path, error))?;
    let settings = crate::settings::SettingsStore::new(data_root.to_path_buf()).load();
    let app_log = data_root.join("app.log");
    let _ = rotate_log_if_needed(&app_log, settings.max_log_bytes);
    Ok(())
}

/// Returns elapsed milliseconds since the last startup marker.
pub fn startup_elapsed_ms(data_root: &Path) -> Option<u64> {
    let bytes = fs::read(startup_marker_path(data_root)).ok()?;
    let marker: StartupMarker = serde_json::from_slice(&bytes).ok()?;
    now_unix_millis().checked_sub(marker.started_unix_ms)
}

pub fn collect_diagnostics(
    settings: &AppSettings,
    data_root: &Path,
    game_dirs: &[PathBuf],
    game_count: usize,
    startup_ms: Option<u64>,
) -> SystemDiagnostics {
    SystemDiagnostics {
        system: system_info(),
        data_root: data_root.to_path_buf(),
        game_count,
        logs: discover_logs(game_dirs, data_root, settings),
        caches: cache_sizes(data_root),
        warnings: network_warnings(settings),
        proxy_summary: settings.proxy_summary(),
        startup_ms,
        settings_redacted_json: redacted_settings_json(settings),
    }
}

/// Writes a redacted JSON diagnostics report and returns its path.
pub fn export_report(
    settings: &AppSettings,
    data_root: &Path,
    game_dirs: &[PathBuf],
    game_count: usize,
    startup_ms: Option<u64>,
) -> AppResult<PathBuf> {
    let report = runtime::shareable_report(
        collect_diagnostics(settings, data_root, game_dirs, game_count, startup_ms),
        settings,
    );
    let dir = data_root.join("diagnostics");
    fs::create_dir_all(&dir).map_err(|error| AppError::path(&dir, error))?;
    let path = dir.join(format!("report-{}.json", now_unix_secs()));
    let bytes = serde_json::to_vec_pretty(&report)
        .map_err(|error| AppError::io("序列化诊断报告", error))?;
    fs::write(&path, bytes).map_err(|error| AppError::path(&path, error))?;
    Ok(path)
}

#[allow(dead_code)]
fn _error_kind_is_used(kind: ErrorKind) -> ErrorKind {
    kind
}

