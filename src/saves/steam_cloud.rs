//! Read-only Steam Cloud status for saves.
//!
//! The Steam client persists per-account RemoteStorage metadata in
//! `userdata/<account>/<appid>/remotecache.vdf`. That file is useful evidence
//! of what Steam last indexed for the account, but it is a cache, not a
//! promise that a cloud transfer is currently in sync.
//!
//! This module only reads Steam's local cache and registry. It never initializes
//! Steamworks, writes a remote file, changes sync state, or touches a save body.

use crate::contracts::GameInstallation;
use crate::steam::{app_id_for_game, find_steam_root};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use super::container::format_system_time;

mod sync_log;
pub use sync_log::{SteamSyncEvent, SteamSyncOutcome};

/// A Steam Cloud status shown on the Saves page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamCloudStatus {
    pub state: SteamCloudState,
    pub app_id: Option<u32>,
    pub account_id: Option<u32>,
    pub cache_path: Option<PathBuf>,
    pub file_count: usize,
    pub latest_remote_unix_secs: Option<u64>,
    pub total_cache_bytes: u64,
    pub detail: Option<String>,
    #[serde(default)]
    pub sync_event: Option<SteamSyncEvent>,
}

/// The confidence level shown by the Saves page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SteamCloudState {
    /// No AppID can be resolved for the selected game.
    Unsupported,
    /// Steam is not installed or the active account's cache cannot be read.
    Unknown,
    /// The account's local `remotecache.vdf` exists. Its entries are cached
    /// client metadata, not a confirmed synchronization result.
    Cached,
    /// Steam is signed in and the account's cache exists, but no entries are
    /// present in it. This does not prove that the cloud copy is empty.
    EmptyCache,
}

impl SteamCloudStatus {
    pub fn unsupported(app_id: Option<u32>) -> Self {
        Self {
            state: SteamCloudState::Unsupported,
            app_id,
            account_id: None,
            cache_path: None,
            file_count: 0,
            latest_remote_unix_secs: None,
            total_cache_bytes: 0,
            detail: None,
            sync_event: None,
        }
    }

    pub fn unknown(app_id: Option<u32>, detail: Option<String>) -> Self {
        Self {
            state: SteamCloudState::Unknown,
            app_id,
            account_id: None,
            cache_path: None,
            file_count: 0,
            latest_remote_unix_secs: None,
            total_cache_bytes: 0,
            detail,
            sync_event: None,
        }
    }
}

/// Read the signed-in account's account/AppID-scoped Steam cache.
///
/// Account identity comes only from the active Steam client registry value.
/// We never fall back to another account's userdata directory.
pub fn local_cloud_status(game: &GameInstallation) -> SteamCloudStatus {
    let Some(app_id) = app_id_for_game(game) else {
        return SteamCloudStatus::unsupported(None);
    };
    let Some(root) = find_steam_root() else {
        return SteamCloudStatus::unknown(Some(app_id), None);
    };
    let Some(account_id) = active_account_id() else {
        return SteamCloudStatus::unknown(Some(app_id), None);
    };
    let mut status = read_account_cache(&root, app_id, account_id);
    status.sync_event = sync_log::latest(&root, app_id, account_id);
    if active_account_id() != Some(account_id) {
        return SteamCloudStatus::unknown(Some(app_id), None);
    }
    status
}

/// Read the current account id from Steam's live-client registry entry.
fn active_account_id() -> Option<u32> {
    if !cfg!(windows) {
        return None;
    }
    let mut command = std::process::Command::new("reg");
    command.args([
        "query",
        r"HKCU\Software\Valve\Steam\ActiveProcess",
        "/v",
        "ActiveUser",
    ]);
    crate::updates::hide_console(&mut command);
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    active_user_from_registry(&String::from_utf8_lossy(&output.stdout)).filter(|id| *id != 0)
}

fn active_user_from_registry(output: &str) -> Option<u32> {
    output.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        if !fields.next()?.eq_ignore_ascii_case("ActiveUser")
            || fields.next()? != "REG_DWORD"
        {
            return None;
        }
        let value = fields.next()?;
        u32::from_str_radix(value.strip_prefix("0x").or_else(|| value.strip_prefix("0X"))?, 16).ok()
    })
}

/// Read the active account and AppID cache without falling back to another
/// account. The cache root is a parameter so this is testable without Steam.
fn read_account_cache(root: &Path, app_id: u32, account_id: u32) -> SteamCloudStatus {
    let cache_path = root
        .join("userdata")
        .join(account_id.to_string())
        .join(app_id.to_string())
        .join("remotecache.vdf");
    let Ok(metadata) = fs::metadata(&cache_path) else {
        return unknown_for_account(app_id, account_id, None);
    };
    if !metadata.is_file() {
        return unknown_for_account(app_id, account_id, Some(cache_path));
    }
    let Ok(text) = fs::read_to_string(&cache_path) else {
        return unknown_for_account(app_id, account_id, Some(cache_path));
    };
    let Some(document) = parse_remote_cache(&text, app_id) else {
        return unknown_for_account(app_id, account_id, Some(cache_path));
    };
    let state = if document.files.is_empty() {
        SteamCloudState::EmptyCache
    } else {
        SteamCloudState::Cached
    };
    SteamCloudStatus {
        state,
        app_id: Some(app_id),
        account_id: Some(account_id),
        cache_path: Some(cache_path),
        file_count: document.files.len(),
        latest_remote_unix_secs: document
            .files
            .iter()
            .filter_map(|file| file.remote_unix_secs.or(file.local_unix_secs))
            .max(),
        total_cache_bytes: document.files.iter().map(|file| file.size_bytes).sum(),
        detail: None,
        sync_event: None,
    }
}

fn unknown_for_account(
    app_id: u32,
    account_id: u32,
    cache_path: Option<PathBuf>,
) -> SteamCloudStatus {
    SteamCloudStatus {
        state: SteamCloudState::Unknown,
        app_id: Some(app_id),
        account_id: Some(account_id),
        cache_path,
        file_count: 0,
        latest_remote_unix_secs: None,
        total_cache_bytes: 0,
        detail: None,
        sync_event: None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RemoteCacheFile {
    size_bytes: u64,
    local_unix_secs: Option<u64>,
    remote_unix_secs: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RemoteCacheDocument {
    files: Vec<RemoteCacheFile>,
}

/// Parse the narrow subset of `remotecache.vdf` used for read-only status.
///
/// Each file block is keyed by Steam's stable 16-hex file name. We read only
/// size and timestamps; hashes and path keys are deliberately not retained.
fn parse_remote_cache(text: &str, expected_app_id: u32) -> Option<RemoteCacheDocument> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let root = parse_key_values(text).ok()?;
    let entries = root.object_entries()?;
    let (root_key, _) = entries.first()?;
    if root_key.trim() != expected_app_id.to_string() {
        return None;
    }
    let app = entries
        .iter()
        .find_map(|(key, value)| (key.trim() == expected_app_id.to_string()).then_some(value))?;
    let mut files = Vec::new();
    for (key, value) in app.object_entries()? {
        if !is_cache_file_name(key) {
            continue;
        }
        let Some(entries) = value.object_entries() else {
            continue;
        };
        let field = |name: &str| {
            entries.iter().find_map(|(candidate, value)| {
                candidate
                    .eq_ignore_ascii_case(name)
                    .then(|| value.as_string())
            })
        };
        files.push(RemoteCacheFile {
            size_bytes: field("size")
                .and_then(|value| value.trim().parse::<u64>().ok())
                .unwrap_or(0),
            local_unix_secs: field("time")
                .and_then(|value| value.trim().parse::<u64>().ok()),
            remote_unix_secs: field("remotetime")
                .and_then(|value| value.trim().parse::<u64>().ok()),
        });
    }
    Some(RemoteCacheDocument { files })
}

fn is_cache_file_name(value: &str) -> bool {
    value.len() == 16 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kv {
    String(String),
    Object(Vec<(String, Kv)>),
}

impl Kv {
    fn as_string(&self) -> &str {
        match self {
            Self::String(value) => value,
            Self::Object(_) => "",
        }
    }

    fn object_entries(&self) -> Option<&[(String, Kv)]> {
        match self {
            Self::Object(entries) => Some(entries),
            Self::String(_) => None,
        }
    }
}

#[derive(Clone, Debug)]
enum Token {
    Text(String),
    Open,
    Close,
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() {
            index += 1;
            continue;
        }
        match ch {
            '{' => {
                tokens.push(Token::Open);
                index += 1;
            }
            '}' => {
                tokens.push(Token::Close);
                index += 1;
            }
            '"' => {
                index += 1;
                let mut value = String::new();
                let mut closed = false;
                while index < chars.len() {
                    let current = chars[index];
                    if current == '\\' && index + 1 < chars.len() {
                        value.push(chars[index + 1]);
                        index += 2;
                        continue;
                    }
                    if current == '"' {
                        index += 1;
                        closed = true;
                        break;
                    }
                    value.push(current);
                    index += 1;
                }
                if !closed {
                    return Err("unterminated quoted string".into());
                }
                tokens.push(Token::Text(value));
            }
            _ => {
                let mut value = String::new();
                while index < chars.len()
                    && !chars[index].is_whitespace()
                    && chars[index] != '{'
                    && chars[index] != '}'
                {
                    value.push(chars[index]);
                    index += 1;
                }
                tokens.push(Token::Text(value));
            }
        }
    }
    Ok(tokens)
}

fn parse_key_values(text: &str) -> Result<Kv, String> {
    let tokens = tokenize(text)?;
    let mut position = 0;
    let entries = parse_object(&tokens, &mut position, false)?;
    if position != tokens.len() {
        return Err("trailing tokens".into());
    }
    Ok(Kv::Object(entries))
}

fn parse_object(
    tokens: &[Token],
    position: &mut usize,
    expect_close: bool,
) -> Result<Vec<(String, Kv)>, String> {
    let mut entries = Vec::new();
    while *position < tokens.len() {
        match &tokens[*position] {
            Token::Close if expect_close => {
                *position += 1;
                return Ok(entries);
            }
            Token::Close => return Err("unexpected closing brace".into()),
            Token::Text(key) => {
                let key = key.clone();
                *position += 1;
                match tokens.get(*position) {
                    Some(Token::Text(value)) => {
                        entries.push((key, Kv::String(value.clone())));
                        *position += 1;
                    }
                    Some(Token::Open) => {
                        *position += 1;
                        let nested = parse_object(tokens, position, true)?;
                        entries.push((key, Kv::Object(nested)));
                    }
                    _ => return Err("key without value".into()),
                }
            }
            Token::Open => return Err("unexpected opening brace".into()),
        }
    }
    if expect_close {
        Err("unterminated object".into())
    } else {
        Ok(entries)
    }
}

pub fn formatted_remote_time(unix_secs: Option<u64>) -> String {
    let Some(seconds) = unix_secs else {
        return String::new();
    };
    let seconds = seconds.min(i64::MAX as u64);
    let time = UNIX_EPOCH + std::time::Duration::from_secs(seconds);
    format_system_time(time)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(app: u32, change: &str) -> String {
        format!(
            r#""{app}"
{{
    "ChangeNumber" "{change}"
    "OSType" "0"
    "0123456789abcdef"
    {{
        "root" "0"
        "size" "12"
        "time" "1795504659"
        "remotetime" "1733214827"
        "sha" "ignored"
        "syncstate" "1"
    }}
}}
"#,
            app = app,
            change = change
        )
    }

    #[test]
    fn parses_cache_entries_and_ignores_other_app_blocks() {
        let root = std::env::temp_dir().join(format!(
            "pdxnext-cloud-cache-{}",
            std::process::id()
        ));
        let dir = root.join("userdata/410/949230");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("remotecache.vdf"), fixture(949230, "70")).unwrap();
        let status = read_account_cache(&root, 949230, 410);
        assert_eq!(status.state, SteamCloudState::Cached);
        assert_eq!(status.app_id, Some(949230));
        assert_eq!(status.account_id, Some(410));
        assert_eq!(status.file_count, 1);
        assert_eq!(status.latest_remote_unix_secs, Some(1733214827));
        assert_eq!(status.total_cache_bytes, 12);
        assert!(parse_remote_cache(&fixture(255710, "1"), 949230).is_none());
        std::fs::write(
            dir.join("remotecache.vdf"),
            "\"949230\"\n{\n    \"ChangeNumber\" \"0\"\n}\n",
        )
        .unwrap();
        assert_eq!(
            read_account_cache(&root, 949230, 410).state,
            SteamCloudState::EmptyCache
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reads_only_a_nonzero_active_user_dword() {
        assert_eq!(
            active_user_from_registry("ActiveUser REG_DWORD 0x187705ce"),
            Some(410_453_454)
        );
        assert_eq!(
            active_user_from_registry("ActiveUser REG_DWORD 0x0"),
            Some(0)
        );
        assert_eq!(
            active_user_from_registry("ActiveUser REG_SZ 0x187705ce"),
            None
        );
    }

    #[test]
    fn missing_active_account_cache_stays_unknown_without_another_account_fallback() {
        let root = std::env::temp_dir().join(format!(
            "pdxnext-cloud-missing-{}",
            std::process::id()
        ));
        let dir = root.join("userdata/999/949230");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("remotecache.vdf"), fixture(949230, "1")).unwrap();
        let status = read_account_cache(&root, 949230, 410);
        assert_eq!(status.state, SteamCloudState::Unknown);
        assert_eq!(status.account_id, Some(410));
        let _ = std::fs::remove_dir_all(root);
    }

}
