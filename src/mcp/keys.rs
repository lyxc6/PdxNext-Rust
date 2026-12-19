//! Persisted client grants. Only key digests enter this store.

use super::{generate_access_key, hash_key, now_unix};
use crate::contracts::{AppError, AppResult, ErrorKind};
use crate::settings::atomic_write;
use crate::store::{McpKeyRecord, McpRepo};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    BrowseGames,
    ReadPlaysets,
    WritePlaysets,
    ReadSettings,
    WriteSettings,
    ReadDraft,
    WriteDraft,
    ReadWorkshop,
    WriteWorkshop,
    ReadBackups,
    WriteBackups,
    ReadMcpStatus,
}

impl Capability {
    pub const ALL: [Self; 12] = [
        Self::BrowseGames,
        Self::ReadPlaysets,
        Self::WritePlaysets,
        Self::ReadSettings,
        Self::WriteSettings,
        Self::ReadDraft,
        Self::WriteDraft,
        Self::ReadWorkshop,
        Self::WriteWorkshop,
        Self::ReadBackups,
        Self::WriteBackups,
        Self::ReadMcpStatus,
    ];

    pub fn for_tool(tool: &str) -> Option<Self> {
        Some(match tool {
            "list_games" | "list_mods" => Self::BrowseGames,
            "get_playsets_page" | "get_play_set_detail" => Self::ReadPlaysets,
            "create_play_set" | "rename_play_set" | "delete_play_set" | "set_active_play_set"
            | "set_mod_enabled" | "set_mod_order" | "set_dlc_enabled" => Self::WritePlaysets,
            "get_settings_page" => Self::ReadSettings,
            "set_setting" => Self::WriteSettings,
            "get_upload_draft" => Self::ReadDraft,
            "save_upload_draft" | "clear_upload_draft" => Self::WriteDraft,
            "get_workshop_subscription" => Self::ReadWorkshop,
            "subscribe_workshop_item" | "unsubscribe_workshop_item" => Self::WriteWorkshop,
            "get_save_backups" => Self::ReadBackups,
            "create_save_backup" | "restore_save_backup" | "delete_save_backup" => Self::WriteBackups,
            "get_mcp_status" => Self::ReadMcpStatus,
            _ => return None,
        })
    }

    pub fn writes(self) -> bool {
        matches!(
            self,
            Self::WritePlaysets | Self::WriteSettings | Self::WriteDraft | Self::WriteWorkshop | Self::WriteBackups
        )
    }

    /// Stable machine identifier reported by `mcp_describe_capabilities`.
    pub fn id(self) -> &'static str {
        match self {
            Self::BrowseGames => "browse_games",
            Self::ReadPlaysets => "read_playsets",
            Self::WritePlaysets => "write_playsets",
            Self::ReadSettings => "read_settings",
            Self::WriteSettings => "write_settings",
            Self::ReadDraft => "read_draft",
            Self::WriteDraft => "write_draft",
            Self::ReadWorkshop => "read_workshop",
            Self::WriteWorkshop => "write_workshop",
            Self::ReadBackups => "read_backups",
            Self::WriteBackups => "write_backups",
            Self::ReadMcpStatus => "read_mcp_status",
        }
    }

    /// Parse a capability id persisted by the unified store.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|capability| capability.id() == id)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KeyInfo {
    pub id: String,
    pub grant: KeyGrant,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KeyGrant {
    pub label: String,
    pub capabilities: Vec<Capability>,
    pub enabled: bool,
    pub expires_at: Option<u64>,
}

impl KeyGrant {
    pub fn expired(&self) -> bool {
        self.expires_at.is_some_and(|expires_at| expires_at <= now_unix())
    }

    pub fn expires_in_days(days: u16) -> Option<u64> {
        Some(now_unix() + u64::from(days) * 86_400)
    }

    fn validate(&mut self) -> AppResult<()> {
        self.label = self.label.trim().to_owned();
        if self.label.is_empty() || self.label.chars().count() > 64 {
            return Err(AppError::new(ErrorKind::InvalidData, "密钥名称应包含 1–64 个字符"));
        }
        if self.label.chars().any(char::is_control) {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "密钥名称不能包含控制字符",
            ));
        }
        if self.capabilities.is_empty() {
            return Err(AppError::new(ErrorKind::InvalidData, "至少选择一项工具权限"));
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct StoredKey {
    info: KeyInfo,
    digest: String,
}

fn read_keys(root: &Path) -> AppResult<Vec<StoredKey>> {
    let path = root.join("mcp-keys.json");
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|_| AppError::new(ErrorKind::InvalidData, "MCP 密钥文件无效")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(AppError::path(&path, error)),
    }
}

fn update_keys<T>(
    root: &Path,
    apply: impl FnOnce(&mut Vec<StoredKey>) -> AppResult<T>,
) -> AppResult<T> {
    fs::create_dir_all(root).map_err(|error| AppError::path(root, error))?;
    let lock_path = root.join("mcp-keys.lock");
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .map_err(|error| AppError::path(&lock_path, error))?;
    // The kernel releases the lock on close, including after process termination.
    lock.lock().map_err(|error| AppError::path(&lock_path, error))?;
    let mut keys = read_keys(root)?;
    let result = apply(&mut keys)?;
    let bytes = serde_json::to_vec_pretty(&keys).map_err(|error| AppError::io("保存 MCP 密钥", error))?;
    atomic_write(&root.join("mcp-keys.json"), &bytes)?;
    Ok(result)
}

pub fn list_access_keys(root: &Path) -> AppResult<Vec<KeyInfo>> {
    Ok(read_keys(root)?.into_iter().map(|entry| entry.info).collect())
}

pub fn create_client_key(root: &Path, mut grant: KeyGrant) -> AppResult<String> {
    grant.validate()?;
    let token = generate_access_key()?;
    let id = generate_access_key()?.trim_start_matches("pdxmcp_").to_owned();
    let entry = StoredKey {
        info: KeyInfo { id, grant },
        digest: hash_key(&token),
    };
    update_keys(root, |entries| {
        entries.push(entry);
        Ok(token)
    })
}

pub fn update_client_key(root: &Path, id: &str, mut grant: KeyGrant) -> AppResult<()> {
    grant.validate()?;
    update_keys(root, |entries| {
        find_key_mut(entries, id)?.info.grant = grant;
        Ok(())
    })
}

pub fn rotate_client_key(root: &Path, id: &str) -> AppResult<String> {
    let token = generate_access_key()?;
    update_keys(root, |entries| {
        find_key_mut(entries, id)?.digest = hash_key(&token);
        Ok(token)
    })
}

pub fn revoke_client_key(root: &Path, id: &str) -> AppResult<()> {
    update_keys(root, |entries| {
        let index = entries.iter().position(|key| key.info.id == id)
            .ok_or_else(|| AppError::new(ErrorKind::NotFound, "访问密钥已移除"))?;
        entries.remove(index);
        Ok(())
    })
}

fn find_key_mut<'a>(entries: &'a mut [StoredKey], id: &str) -> AppResult<&'a mut StoredKey> {
    entries.iter_mut().find(|entry| entry.info.id == id)
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "访问密钥已移除"))
}

pub(super) fn authenticate(root: &Path, token: &str) -> Option<KeyGrant> {
    if !token.starts_with("pdxmcp_") || token.len() != 39 {
        return None;
    }
    let digest = hash_key(token);
    read_keys(root).ok()?.into_iter()
        .find(|entry| entry.digest == digest)
        .map(|entry| entry.info.grant)
        .filter(|grant| grant.enabled && !grant.expired() && !grant.capabilities.is_empty())
}

/// Persist a client key through the unified MCP repository.
///
/// The plaintext token is returned once and never stored. The repository keeps
/// only its SHA-256 digest and a short display prefix.
pub fn create_client_key_in_repo(repo: &McpRepo, mut grant: KeyGrant) -> AppResult<String> {
    grant.validate()?;
    let token = generate_access_key()?;
    let id = generate_access_key()?.trim_start_matches("pdxmcp_").to_owned();
    let record = key_record(&id, &token, &grant);
    repo.insert_key(&record)?;
    Ok(token)
}

/// List every client key from the unified repository.
pub fn list_access_keys_in_repo(repo: &McpRepo) -> AppResult<Vec<KeyInfo>> {
    Ok(repo
        .list_keys()?
        .into_iter()
        .map(key_info)
        .collect())
}

/// Set a key's enabled flag through the unified repository.
pub fn set_client_key_enabled_in_repo(
    repo: &McpRepo,
    id: &str,
    enabled: bool,
) -> AppResult<()> {
    if repo.set_key_enabled(id, enabled)? {
        Ok(())
    } else {
        Err(AppError::new(ErrorKind::NotFound, "访问密钥已移除"))
    }
}

/// Revoke a key through the unified repository.
pub fn revoke_client_key_in_repo(repo: &McpRepo, id: &str) -> AppResult<()> {
    if repo.delete_key(id)? {
        Ok(())
    } else {
        Err(AppError::new(ErrorKind::NotFound, "访问密钥已移除"))
    }
}

/// Authenticate a token against the unified repository.
///
/// Returns the key id together with its grant. The repository already filters
/// disabled and expired rows; this function additionally verifies the digest
/// without early-exit byte comparison and rejects a grant with no capability.
pub fn authenticate_in_repo(repo: &McpRepo, token: &str) -> Option<(String, KeyGrant)> {
    if !token.starts_with("pdxmcp_") || token.len() != 39 {
        return None;
    }
    let digest = hash_key(token);
    let record = repo
        .find_authenticatable(&digest)
        .ok()
        .flatten()
        .or_else(|| {
            let now = now_unix();
            repo.list_keys().ok()?.into_iter().find(|record| {
                digests_equal(record.key_hash.as_bytes(), digest.as_bytes())
                    && record.enabled
                    && expires_seconds(record.expires_at)
                        .map_or(true, |expires_at| expires_at > now)
            })
        })?;
    if !digests_equal(record.key_hash.as_bytes(), digest.as_bytes()) {
        return None;
    }
    let info = key_info(record);
    if info.grant.capabilities.is_empty() {
        return None;
    }
    if let Err(error) = repo.mark_key_used(&info.id) {
        eprintln!("MCP key last-used update failed: {error}");
    }
    Some((info.id, info.grant))
}

fn key_record(id: &str, token: &str, grant: &KeyGrant) -> McpKeyRecord {
    McpKeyRecord {
        id: id.to_owned(),
        display_name: grant.label.clone(),
        key_hash: hash_key(token),
        key_prefix: token.chars().take(12).collect(),
        enabled: grant.enabled,
        allowed_tools: grant
            .capabilities
            .iter()
            .map(|capability| capability.id())
            .collect::<Vec<_>>()
            .join(","),
        expires_at: grant
            .expires_at
            .map(|seconds| (seconds as i64).saturating_mul(1000)),
        created_at: crate::store::now_ms(),
        last_used_at: None,
    }
}

fn key_info(record: McpKeyRecord) -> KeyInfo {
    let capabilities = if record.allowed_tools.trim() == "*" {
        Capability::ALL.to_vec()
    } else {
        let mut parsed = Vec::new();
        for id in record.allowed_tools.split(',') {
            if let Some(capability) = Capability::from_id(id.trim()) {
                if !parsed.contains(&capability) {
                    parsed.push(capability);
                }
            }
        }
        parsed
    };
    KeyInfo {
        id: record.id,
        grant: KeyGrant {
            label: record.display_name,
            capabilities,
            enabled: record.enabled,
            expires_at: expires_seconds(record.expires_at),
        },
    }
}

/// Reads both the millisecond values written by the unified store and the
/// second values imported from the legacy JSON file.
fn expires_seconds(value: Option<i64>) -> Option<u64> {
    value.map(|value| {
        let value = value.max(0) as u64;
        if value >= 10_000_000_000 {
            value / 1000
        } else {
            value
        }
    })
}

fn digests_equal(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0_u8;
    for (left, right) in left.iter().zip(right) {
        difference |= left ^ right;
    }
    difference == 0
}
