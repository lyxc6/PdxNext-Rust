//! One-time import of the legacy JSON/JSONL data root.
//!
//! Every domain is imported in its own `BEGIN IMMEDIATE` transaction together
//! with a `migration_log` row, so a crash or a parse error leaves the domain
//! untouched and the next run retries it. The source files are copied to
//! `migration-backup-<stamp>/` and otherwise left exactly as they are: the
//! caller switches writers to SQLite only after the marker is `done`.

use super::error::StoreError;
use super::repo::documents::write_settings_tx;
use super::{now_ms, secret, Store};
use crate::contracts::AppResult;
use rusqlite::{params, OptionalExtension, Transaction};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Prefix of the safety copy made before importing.
pub const BACKUP_PREFIX: &str = "migration-backup-";

/// Outcome of one domain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DomainStatus {
    Done,
    Skipped,
    Failed,
}

/// Per-domain migration result.
#[derive(Clone, Debug)]
pub struct DomainReport {
    pub domain: String,
    pub source: Option<PathBuf>,
    pub status: DomainStatus,
    pub imported: u64,
    pub message: Option<String>,
}

/// Whole-run result.
#[derive(Clone, Debug)]
pub struct MigrationReport {
    pub backup_dir: Option<PathBuf>,
    pub domains: Vec<DomainReport>,
}

impl MigrationReport {
    /// True when no domain failed.
    pub fn all_done(&self) -> bool {
        self.domains
            .iter()
            .all(|domain| domain.status != DomainStatus::Failed)
    }

    /// Domains that still need a retry.
    pub fn failed(&self) -> impl Iterator<Item = &DomainReport> {
        self.domains
            .iter()
            .filter(|domain| domain.status == DomainStatus::Failed)
    }
}

/// Import every known legacy file found under `data_root`.
///
/// Missing files are skipped silently. Import failures are reported and never
/// abort the run or the application start.
pub fn migrate_legacy_json(store: &Store, data_root: &Path) -> AppResult<MigrationReport> {
    // Only back up inputs that still need importing. A second run over an
    // unchanged data root must not create another backup directory.
    let sources = pending_sources(store, data_root)?;
    let backup_dir = if sources.is_empty() {
        None
    } else {
        Some(backup_sources(data_root, &sources)?)
    };

    let mut domains = Vec::new();
    for (domain, relative, importer) in FILE_DOMAINS {
        let path = data_root.join(relative);
        if !path.is_file() {
            continue;
        }
        domains.push(import_file(store, domain, &path, *importer));
    }

    for (domain, relative, key) in DOCUMENT_FILES {
        let path = data_root.join(relative);
        if !path.is_file() {
            continue;
        }
        domains.push(import_file(store, domain, &path, move |tx, bytes| {
            import_document(tx, key, bytes)
        }));
    }

    for (domain, relative, prefix) in DOCUMENT_DIRECTORIES {
        let path = data_root.join(relative);
        if path.is_dir() {
            domains.push(import_documents_dir(store, domain, &path, prefix));
        }
    }

    // The file has no consumer in the current product; only the backup keeps it.
    let pending = data_root.join("updates").join("pending-update.json");
    if pending.is_file() {
        domains.push(DomainReport {
            domain: "updates-pending".to_string(),
            source: Some(pending.clone()),
            status: DomainStatus::Skipped,
            imported: 0,
            message: Some("无消费者，只备份不导入".to_string()),
        });
        record_note(
            store,
            "updates-pending",
            &pending,
            "skipped",
            "无消费者，只备份不导入",
        );
    }

    Ok(MigrationReport {
        backup_dir,
        domains,
    })
}

fn record_note(store: &Store, domain: &str, path: &Path, status: &str, message: &str) {
    let domain = domain.to_string();
    let source = path.to_string_lossy().into_owned();
    let status = status.to_string();
    let message = message.to_string();
    let _ = store.write_tx(move |transaction| {
        transaction.execute(
            "INSERT INTO migration_log (domain, source, sha256, status, imported, message, updated_at)
             VALUES (?1, ?2, NULL, ?3, 0, ?4, ?5)
             ON CONFLICT(domain) DO UPDATE SET
                source = excluded.source, status = excluded.status,
                imported = 0, message = excluded.message, updated_at = excluded.updated_at",
            params![domain, source, status, message, now_ms()],
        )?;
        Ok(())
    });
}

type Importer = fn(&Transaction<'_>, &[u8]) -> Result<u64, StoreError>;

const FILE_DOMAINS: &[(&str, &str, Importer)] = &[
    ("settings", "settings.json", import_settings),
    ("playsets", "playsets.json", import_playsets),
    ("mcp-calls", "mcp-calls.jsonl", import_mcp_calls),
    ("mcp-keys", "mcp-keys.json", import_mcp_keys),
    ("account-session", "account-session.json", import_account_session),
    ("workshop-cache", "workshop-cache.json", import_workshop_cache),
    (
        "updates-last-install",
        "updates/last-install.txt",
        import_install_result,
    ),
];

const DOCUMENT_FILES: &[(&str, &str, &str)] = &[
    ("news-cards", "news-cards.json", "news-cards"),
    ("upload-draft", "upload-draft.json", "upload-draft"),
    (
        "workshop-subscriptions",
        "workshop-subscriptions.json",
        "workshop-subscriptions",
    ),
    (
        "page-preferences",
        "page-preferences.json",
        "page-preferences",
    ),
];

const DOCUMENT_DIRECTORIES: &[(&str, &str, &str)] = &[
    ("achievement-cache", "achievement-cache", "achievement-cache/"),
    ("dlc-cache", "cache/dlc", "dlc-cache/"),
];

/// Sources whose domain is not imported yet (or whose content changed).
fn pending_sources(store: &Store, data_root: &Path) -> AppResult<Vec<PathBuf>> {
    let mut sources = Vec::new();
    for (domain, relative, _) in FILE_DOMAINS {
        let path = data_root.join(relative);
        if !path.is_file() {
            continue;
        }
        let bytes =
            fs::read(&path).map_err(|error| crate::contracts::AppError::path(&path, error))?;
        if !domain_current(store, domain, &hash_bytes(&bytes))? {
            sources.push(path);
        }
    }
    for (domain, relative, _) in DOCUMENT_FILES {
        let path = data_root.join(relative);
        if !path.is_file() {
            continue;
        }
        let bytes =
            fs::read(&path).map_err(|error| crate::contracts::AppError::path(&path, error))?;
        if !domain_current(store, domain, &hash_bytes(&bytes))? {
            sources.push(path);
        }
    }
    for (domain, relative, _) in DOCUMENT_DIRECTORIES {
        let path = data_root.join(relative);
        if !path.is_dir() {
            continue;
        }
        let files = read_dir_files(&path)
            .map_err(|error| crate::contracts::AppError::path(&path, error))?;
        if !domain_current(store, domain, &hash_dir_files(&files))? {
            for name in files.keys() {
                sources.push(path.join(name));
            }
        }
    }
    let pending = data_root.join("updates").join("pending-update.json");
    if pending.is_file() && migration_row(store, "updates-pending")?.is_none() {
        sources.push(pending);
    }
    Ok(sources)
}

fn migration_row(store: &Store, domain: &str) -> AppResult<Option<(String, Option<String>)>> {
    let domain = domain.to_string();
    store.read(move |connection| {
        Ok(connection
            .query_row(
                "SELECT status, sha256 FROM migration_log WHERE domain = ?1",
                params![domain],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    })
}

fn domain_current(store: &Store, domain: &str, hash: &str) -> AppResult<bool> {
    Ok(matches!(
        migration_row(store, domain)?,
        Some((status, Some(seen))) if status == "done" && seen == hash
    ))
}

/// Same check as [`domain_current`], inside the import transaction.
///
/// The GUI and the MCP helper can migrate the same data root at the same
/// time; `BEGIN IMMEDIATE` serializes them, so re-checking here means only the
/// first process imports a domain (important for append-only inputs such as
/// `mcp-calls.jsonl`).
fn domain_current_tx(
    transaction: &Transaction<'_>,
    domain: &str,
    hash: &str,
) -> Result<bool, StoreError> {
    let row: Option<(String, Option<String>)> = transaction
        .query_row(
            "SELECT status, sha256 FROM migration_log WHERE domain = ?1",
            params![domain],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(matches!(
        row,
        Some((status, Some(seen))) if status == "done" && seen == hash
    ))
}

fn read_dir_files(path: &Path) -> std::io::Result<BTreeMap<String, Vec<u8>>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if !entry.path().is_file() {
            continue;
        }
        files.insert(
            entry.file_name().to_string_lossy().into_owned(),
            fs::read(entry.path())?,
        );
    }
    Ok(files)
}

fn hash_dir_files(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut hasher = Sha256::new();
    for (name, bytes) in files {
        hasher.update(name.as_bytes());
        hasher.update(bytes);
    }
    secret::to_hex(&hasher.finalize())
}

fn backup_sources(data_root: &Path, sources: &[PathBuf]) -> AppResult<PathBuf> {
    let backup = data_root.join(format!("{BACKUP_PREFIX}{}", now_ms()));
    for source in sources {
        let relative = source.strip_prefix(data_root).unwrap_or(source);
        let target = backup.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| crate::contracts::AppError::path(parent, error))?;
        }
        copy_with_retry(source, &target)?;
    }
    Ok(backup)
}

/// Copy a source into the backup directory, retrying transient sharing
/// violations (the running app may still hold the JSON open) and skipping a
/// copy that already has the right size from an earlier attempt.
fn copy_with_retry(source: &Path, target: &Path) -> AppResult<()> {
    if let (Ok(from), Ok(to)) = (fs::metadata(source), fs::metadata(target)) {
        if from.len() == to.len() {
            return Ok(());
        }
    }
    let mut last_error = None;
    for attempt in 0..3 {
        match fs::copy(source, target) {
            Ok(_) => return Ok(()),
            Err(error) => {
                last_error = Some(error);
                if attempt < 2 {
                    std::thread::sleep(std::time::Duration::from_millis(150));
                }
            }
        }
    }
    Err(crate::contracts::AppError::path(
        source,
        last_error
            .map(|error| error.to_string())
            .unwrap_or_else(|| "备份失败".to_string()),
    ))
}

fn import_file<F>(store: &Store, domain: &str, path: &Path, importer: F) -> DomainReport
where
    F: FnOnce(&Transaction<'_>, &[u8]) -> Result<u64, StoreError> + Send + 'static,
{
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            return DomainReport {
                domain: domain.to_string(),
                source: Some(path.to_path_buf()),
                status: DomainStatus::Failed,
                imported: 0,
                message: Some(format!("读取失败: {error}")),
            };
        }
    };
    let hash = hash_bytes(&bytes);
    let previous = store.read({
        let domain = domain.to_string();
        move |connection| -> Result<Option<(String, Option<String>)>, StoreError> {
            Ok(connection
                .query_row(
                    "SELECT status, sha256 FROM migration_log WHERE domain = ?1",
                    params![domain],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
                )
                .optional()?)
        }
    });
    if let Ok(Some((status, Some(seen)))) = previous {
        if status == "done" && seen == hash {
            return DomainReport {
                domain: domain.to_string(),
                source: Some(path.to_path_buf()),
                status: DomainStatus::Skipped,
                imported: 0,
                message: Some("已导入且源文件未变".to_string()),
            };
        }
    }

    let source = path.to_string_lossy().into_owned();
    let domain_owned = domain.to_string();
    let hash_for_write = hash.clone();
    let result = store.write_tx(move |transaction| {
        if domain_current_tx(transaction, &domain_owned, &hash_for_write)? {
            return Ok(None);
        }
        let imported = importer(transaction, &bytes)?;
        transaction.execute(
            "INSERT INTO migration_log (domain, source, sha256, status, imported, message, updated_at)
             VALUES (?1, ?2, ?3, 'done', ?4, NULL, ?5)
             ON CONFLICT(domain) DO UPDATE SET
                source = excluded.source, sha256 = excluded.sha256, status = 'done',
                imported = excluded.imported, message = NULL, updated_at = excluded.updated_at",
            params![domain_owned, source, hash_for_write, imported as i64, now_ms()],
        )?;
        Ok(Some(imported))
    });

    match result {
        Ok(None) => DomainReport {
            domain: domain.to_string(),
            source: Some(path.to_path_buf()),
            status: DomainStatus::Skipped,
            imported: 0,
            message: Some("已由另一进程导入".to_string()),
        },
        Ok(Some(imported)) => DomainReport {
            domain: domain.to_string(),
            source: Some(path.to_path_buf()),
            status: DomainStatus::Done,
            imported,
            message: None,
        },
        Err(error) => {
            record_failure(store, domain, path, &hash, &error.to_string());
            DomainReport {
                domain: domain.to_string(),
                source: Some(path.to_path_buf()),
                status: DomainStatus::Failed,
                imported: 0,
                message: Some(error.to_string()),
            }
        }
    }
}

fn record_failure(store: &Store, domain: &str, path: &Path, hash: &str, message: &str) {
    let domain = domain.to_string();
    let source = path.to_string_lossy().into_owned();
    let hash = hash.to_string();
    let message = message.to_string();
    let _ = store.write_tx(move |transaction| {
        transaction.execute(
            "INSERT INTO migration_log (domain, source, sha256, status, imported, message, updated_at)
             VALUES (?1, ?2, ?3, 'failed', 0, ?4, ?5)
             ON CONFLICT(domain) DO UPDATE SET
                source = excluded.source, sha256 = excluded.sha256, status = 'failed',
                imported = 0, message = excluded.message, updated_at = excluded.updated_at",
            params![domain, source, hash, message, now_ms()],
        )?;
        Ok(())
    });
}

fn import_documents_dir(store: &Store, domain: &str, path: &Path, prefix: &str) -> DomainReport {
    let files = match read_dir_files(path) {
        Ok(files) => files,
        Err(error) => {
            return DomainReport {
                domain: domain.to_string(),
                source: Some(path.to_path_buf()),
                status: DomainStatus::Failed,
                imported: 0,
                message: Some(format!("读取失败: {error}")),
            }
        }
    };
    let hash = hash_dir_files(&files);
    let hash_for_write = hash.clone();
    let prefix = prefix.to_string();
    let domain_owned = domain.to_string();
    let source = path.to_string_lossy().into_owned();
    let result = store.write_tx(move |transaction| {
        if domain_current_tx(transaction, &domain_owned, &hash_for_write)? {
            return Ok(None);
        }
        let mut imported = 0u64;
        for (name, bytes) in &files {
            let value: Value = serde_json::from_slice(bytes)?;
            transaction.execute(
                "INSERT INTO app_state (key, json, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET json = excluded.json,
                                               updated_at = excluded.updated_at",
                params![
                    format!("{prefix}{name}"),
                    serde_json::to_string(&value)?,
                    now_ms()
                ],
            )?;
            imported += 1;
        }
        transaction.execute(
            "INSERT INTO migration_log (domain, source, sha256, status, imported, message, updated_at)
             VALUES (?1, ?2, ?3, 'done', ?4, NULL, ?5)
             ON CONFLICT(domain) DO UPDATE SET
                source = excluded.source, sha256 = excluded.sha256, status = 'done',
                imported = excluded.imported, message = NULL, updated_at = excluded.updated_at",
            params![domain_owned, source, hash_for_write, imported as i64, now_ms()],
        )?;
        Ok(Some(imported))
    });

    match result {
        Ok(None) => DomainReport {
            domain: domain.to_string(),
            source: Some(path.to_path_buf()),
            status: DomainStatus::Skipped,
            imported: 0,
            message: Some("已由另一进程导入".to_string()),
        },
        Ok(Some(imported)) => DomainReport {
            domain: domain.to_string(),
            source: Some(path.to_path_buf()),
            status: DomainStatus::Done,
            imported,
            message: None,
        },
        Err(error) => {
            record_failure(store, domain, path, &hash, &error.to_string());
            DomainReport {
                domain: domain.to_string(),
                source: Some(path.to_path_buf()),
                status: DomainStatus::Failed,
                imported: 0,
                message: Some(error.to_string()),
            }
        }
    }
}

fn import_settings(transaction: &Transaction<'_>, bytes: &[u8]) -> Result<u64, StoreError> {
    let value: Value = serde_json::from_slice(bytes)?;
    write_settings_tx(transaction, &value)?;
    Ok(1)
}

fn import_playsets(transaction: &Transaction<'_>, bytes: &[u8]) -> Result<u64, StoreError> {
    let value: Value = serde_json::from_slice(bytes)?;
    let playsets = value
        .get("playsets")
        .and_then(Value::as_array)
        .ok_or_else(|| StoreError::Invalid("playsets.json 缺少 playsets 数组".to_string()))?;
    let mut imported = 0u64;
    for (index, item) in playsets.iter().enumerate() {
        let playset: crate::contracts::PlaySet = serde_json::from_value(item.clone())
            .map_err(|error| StoreError::Invalid(format!("播放集无效: {error}")))?;
        transaction.execute(
            "INSERT INTO playsets
                (game_id, playset_id, name, is_active, load_order, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(game_id, playset_id) DO UPDATE SET
                name = excluded.name, is_active = excluded.is_active,
                load_order = excluded.load_order, updated_at = excluded.updated_at",
            params![
                playset.game_id,
                playset.id,
                playset.name,
                i64::from(playset.active),
                index as i64,
                now_ms(),
                playset.updated_at
            ],
        )?;
        transaction.execute(
            "DELETE FROM playset_mods WHERE game_id = ?1 AND playset_id = ?2",
            params![playset.game_id, playset.id],
        )?;
        transaction.execute(
            "DELETE FROM playset_dlcs WHERE game_id = ?1 AND playset_id = ?2",
            params![playset.game_id, playset.id],
        )?;
        for (position, entry) in playset.mods.iter().enumerate() {
            transaction.execute(
                "INSERT INTO playset_mods (game_id, playset_id, mod_id, enabled, position)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    playset.game_id,
                    playset.id,
                    entry.mod_id,
                    i64::from(entry.enabled),
                    position as i64
                ],
            )?;
        }
        for dlc in &playset.disabled_dlcs {
            transaction.execute(
                "INSERT INTO playset_dlcs (game_id, playset_id, dlc_id, enabled)
                 VALUES (?1, ?2, ?3, 0)",
                params![playset.game_id, playset.id, dlc],
            )?;
        }
        imported += 1;
    }
    Ok(imported)
}

fn import_mcp_calls(transaction: &Transaction<'_>, bytes: &[u8]) -> Result<u64, StoreError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| StoreError::Invalid("mcp-calls.jsonl 不是 UTF-8".to_string()))?;
    let mut imported = 0u64;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let started = value
            .get("at")
            .and_then(|at| at.as_str().and_then(|text| text.parse::<i64>().ok()).or_else(|| at.as_i64()))
            .unwrap_or(0)
            * 1000;
        let tool = value.get("tool").and_then(Value::as_str).unwrap_or("");
        let ok = value.get("ok").and_then(Value::as_bool).unwrap_or(false);
        transaction.execute(
            "INSERT INTO mcp_calls
                (started_at, duration_ms, tool_name, outcome, error_code, permission_mode, key_id)
             VALUES (?1, 0, ?2, ?3, NULL, 'legacy', NULL)",
            params![
                started,
                tool,
                if ok { "success" } else { "error" }
            ],
        )?;
        imported += 1;
    }
    Ok(imported)
}

fn import_mcp_keys(transaction: &Transaction<'_>, bytes: &[u8]) -> Result<u64, StoreError> {
    let value: Value = serde_json::from_slice(bytes)?;
    let keys = value
        .as_array()
        .ok_or_else(|| StoreError::Invalid("mcp-keys.json 顶层不是数组".to_string()))?;
    let mut imported = 0u64;
    for key in keys {
        let Some(info) = key.get("info") else {
            continue;
        };
        let id = info.get("id").and_then(Value::as_str).unwrap_or("");
        let digest = key.get("digest").and_then(Value::as_str).unwrap_or("");
        if id.is_empty() || digest.is_empty() {
            continue;
        }
        let grant = info.get("grant");
        let label = grant
            .and_then(|grant| grant.get("label"))
            .and_then(Value::as_str)
            .unwrap_or("MCP key");
        let capabilities = grant
            .and_then(|grant| grant.get("capabilities"))
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default();
        let enabled = grant
            .and_then(|grant| grant.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let expires = grant
            .and_then(|grant| grant.get("expires_at"))
            .and_then(Value::as_u64)
            .map(|value| value as i64);
        transaction.execute(
            "INSERT INTO mcp_access_keys
                (id, display_name, key_hash, key_prefix, enabled, allowed_tools,
                 expires_at, created_at, last_used_at)
             VALUES (?1, ?2, ?3, '', ?4, ?5, ?6, ?7, NULL)
             ON CONFLICT(id) DO UPDATE SET
                display_name = excluded.display_name, key_hash = excluded.key_hash,
                enabled = excluded.enabled, allowed_tools = excluded.allowed_tools,
                expires_at = excluded.expires_at",
            params![
                id,
                label,
                digest,
                i64::from(enabled),
                capabilities,
                expires,
                now_ms()
            ],
        )?;
        imported += 1;
    }
    Ok(imported)
}

fn import_account_session(transaction: &Transaction<'_>, _bytes: &[u8]) -> Result<u64, StoreError> {
    // The current product only needs "a session marker exists"; the content is
    // never read or copied. Credentials, if added later, must be DPAPI
    // ciphertext in the session table.
    transaction.execute(
        "INSERT INTO app_state (key, json, updated_at) VALUES ('account-session', '{\"present\":true}', ?1)
         ON CONFLICT(key) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
        params![now_ms()],
    )?;
    Ok(1)
}

fn import_document(transaction: &Transaction<'_>, key: &str, bytes: &[u8]) -> Result<u64, StoreError> {
    let value: Value = serde_json::from_slice(bytes)?;
    transaction.execute(
        "INSERT INTO app_state (key, json, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
        params![key, serde_json::to_string(&value)?, now_ms()],
    )?;
    Ok(1)
}

fn import_workshop_cache(
    transaction: &Transaction<'_>,
    bytes: &[u8],
) -> Result<u64, StoreError> {
    let value: Value = serde_json::from_slice(bytes)?;
    let items = value
        .get("items")
        .and_then(Value::as_object)
        .ok_or_else(|| StoreError::Invalid("workshop-cache.json 缺少 items 对象".to_string()))?;
    let mut imported = 0u64;
    for (key, entry) in items {
        let item = entry.get("item").cloned().unwrap_or(Value::Null);
        let fetched_at = entry
            .get("fetched_at")
            .and_then(Value::as_u64)
            .unwrap_or(0) as i64
            * 1000;
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or(key.as_str());
        let source = item
            .get("source")
            .and_then(Value::as_str)
            .unwrap_or("steam");
        let game_id = item
            .get("app_id")
            .and_then(Value::as_u64)
            .map(|id| id.to_string());
        let name = item.get("title").and_then(Value::as_str);
        let author = item.get("creator").and_then(Value::as_str);
        let detail = item.get("description").and_then(Value::as_str);
        let cover_url = item.get("preview_url").and_then(Value::as_str);
        let cover_file = item
            .get("preview_path")
            .and_then(Value::as_str)
            .and_then(|path| Path::new(path).file_name())
            .map(|name| name.to_string_lossy().into_owned());
        let updated = item.get("updated").and_then(Value::as_u64).map(|v| v as i64);
        let views = item.get("views").and_then(Value::as_u64).map(|v| v as i64);
        let subscriptions = item
            .get("subscriptions")
            .and_then(Value::as_u64)
            .map(|v| v as i64);
        transaction.execute(
            "INSERT INTO workshop_items
                (source, id, game_id, name, author, detail_text, cover_url, cover_file,
                 updated_at, views, subscriptions, fetched_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(source, id) DO UPDATE SET
                game_id = COALESCE(excluded.game_id, workshop_items.game_id),
                name = COALESCE(excluded.name, workshop_items.name),
                author = COALESCE(excluded.author, workshop_items.author),
                detail_text = COALESCE(excluded.detail_text, workshop_items.detail_text),
                cover_url = COALESCE(excluded.cover_url, workshop_items.cover_url),
                cover_file = COALESCE(excluded.cover_file, workshop_items.cover_file),
                updated_at = COALESCE(excluded.updated_at, workshop_items.updated_at),
                views = COALESCE(excluded.views, workshop_items.views),
                subscriptions = COALESCE(excluded.subscriptions, workshop_items.subscriptions),
                fetched_at = excluded.fetched_at",
            params![
                source,
                id,
                game_id,
                name,
                author,
                detail,
                cover_url,
                cover_file,
                updated,
                views,
                subscriptions,
                fetched_at
            ],
        )?;
        imported += 1;
    }
    Ok(imported)
}

fn import_install_result(
    transaction: &Transaction<'_>,
    bytes: &[u8],
) -> Result<u64, StoreError> {
    let text = String::from_utf8_lossy(bytes);
    let (state, detail) = text.split_once('\n').unwrap_or((text.as_ref(), ""));
    let ok = match state.trim() {
        "ok" => 1,
        "failed" => 0,
        _ => return Ok(0),
    };
    // The unique partial index on source_hash makes this idempotent even if
    // the migration marker is lost: the same install outcome is imported once.
    let source_hash = hash_bytes(bytes);
    let inserted = transaction.execute(
        "INSERT OR IGNORE INTO update_results
            (ok, detail, created_at, consumed_at, source_hash)
         VALUES (?1, ?2, ?3, NULL, ?4)",
        params![ok, detail.trim(), now_ms(), source_hash],
    )?;
    Ok(inserted as u64)
}

fn hash_bytes(bytes: &[u8]) -> String {
    secret::to_hex(&Sha256::digest(bytes))
}

/// One row of the migration bookkeeping table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationRecord {
    pub domain: String,
    pub source: Option<String>,
    pub sha256: Option<String>,
    pub status: String,
    pub imported: u64,
    pub message: Option<String>,
    pub updated_at: i64,
}

/// Current bookkeeping for every domain, sorted by name.
pub fn migration_records(store: &Store) -> AppResult<Vec<MigrationRecord>> {
    store.read(|connection| {
        let mut statement = connection.prepare(
            "SELECT domain, source, sha256, status, imported, message, updated_at
             FROM migration_log ORDER BY domain",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(MigrationRecord {
                domain: row.get(0)?,
                source: row.get(1)?,
                sha256: row.get(2)?,
                status: row.get(3)?,
                imported: row.get::<_, i64>(4)?.max(0) as u64,
                message: row.get(5)?,
                updated_at: row.get(6)?,
            })
        })?;
        let mut records = Vec::new();
        for row in rows {
            records.push(row?);
        }
        Ok(records)
    })
}

/// Whether the legacy local session marker was imported. Only the presence
/// bit is stored; the file content is never read.
pub fn account_session_present(store: &Store) -> AppResult<bool> {
    Ok(store.repos().documents.get("account-session")?.is_some())
}
