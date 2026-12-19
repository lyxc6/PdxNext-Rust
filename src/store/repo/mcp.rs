//! MCP access-key digests and bounded call history.

use super::super::{now_ms, Store};
use crate::contracts::AppResult;
use rusqlite::{params, OptionalExtension};

/// Stored key metadata. The plaintext token is never persisted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpKeyRecord {
    pub id: String,
    pub display_name: String,
    pub key_hash: String,
    pub key_prefix: String,
    pub enabled: bool,
    pub allowed_tools: String,
    pub expires_at: Option<i64>,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

/// One MCP call. Arguments and paths are never recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallRecord {
    pub id: i64,
    pub started_at: i64,
    pub duration_ms: i64,
    pub tool_name: String,
    pub outcome: String,
    pub error_code: Option<String>,
    pub permission_mode: String,
    pub key_id: Option<String>,
}

/// MCP persistence. Subprocess and GUI share the same database.
#[derive(Clone)]
pub struct McpRepo {
    store: Store,
}

impl McpRepo {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }

    /// Insert a key digest.
    pub fn insert_key(&self, key: &McpKeyRecord) -> AppResult<()> {
        let key = key.clone();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO mcp_access_keys
                    (id, display_name, key_hash, key_prefix, enabled, allowed_tools,
                     expires_at, created_at, last_used_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    key.id, key.display_name, key.key_hash, key.key_prefix,
                    i64::from(key.enabled), key.allowed_tools, key.expires_at,
                    key.created_at, key.last_used_at
                ],
            )?;
            Ok(())
        })
    }

    /// All keys, newest first.
    pub fn list_keys(&self) -> AppResult<Vec<McpKeyRecord>> {
        self.store.read(|connection| {
            let mut statement = connection.prepare(
                "SELECT id, display_name, key_hash, key_prefix, enabled, allowed_tools,
                        expires_at, created_at, last_used_at
                 FROM mcp_access_keys ORDER BY created_at DESC, id DESC",
            )?;
            let rows = statement.query_map([], map_key)?;
            let mut keys = Vec::new();
            for row in rows {
                keys.push(row?);
            }
            Ok(keys)
        })
    }

    /// One key by id.
    pub fn key(&self, id: &str) -> AppResult<Option<McpKeyRecord>> {
        let id = id.to_string();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT id, display_name, key_hash, key_prefix, enabled, allowed_tools,
                            expires_at, created_at, last_used_at
                     FROM mcp_access_keys WHERE id = ?1",
                    params![id],
                    map_key,
                )
                .optional()?)
        })
    }

    /// Enabled, non-expired keys matching a hash. The caller compares the
    /// hash in constant time.
    pub fn find_authenticatable(&self, key_hash: &str) -> AppResult<Option<McpKeyRecord>> {
        let key_hash = key_hash.to_string();
        let now = now_ms();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT id, display_name, key_hash, key_prefix, enabled, allowed_tools,
                            expires_at, created_at, last_used_at
                     FROM mcp_access_keys
                     WHERE key_hash = ?1 AND enabled = 1
                       AND (expires_at IS NULL OR expires_at > ?2)
                     LIMIT 1",
                    params![key_hash, now],
                    map_key,
                )
                .optional()?)
        })
    }

    /// Stamp last use.
    pub fn mark_key_used(&self, id: &str) -> AppResult<()> {
        let id = id.to_string();
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "UPDATE mcp_access_keys SET last_used_at = ?1 WHERE id = ?2",
                params![now, id],
            )?;
            Ok(())
        })
    }

    /// Enable or disable a key.
    pub fn set_key_enabled(&self, id: &str, enabled: bool) -> AppResult<bool> {
        let id = id.to_string();
        self.store.write_tx(move |transaction| {
            let changed = transaction.execute(
                "UPDATE mcp_access_keys SET enabled = ?1 WHERE id = ?2",
                params![i64::from(enabled), id],
            )?;
            Ok(changed > 0)
        })
    }

    /// Delete a key.
    pub fn delete_key(&self, id: &str) -> AppResult<bool> {
        let id = id.to_string();
        self.store.write_tx(move |transaction| {
            let changed =
                transaction.execute("DELETE FROM mcp_access_keys WHERE id = ?1", params![id])?;
            Ok(changed > 0)
        })
    }

    /// Append a call and trim history to `capacity`.
    pub fn record_call(&self, record: &CallRecord, capacity: usize) -> AppResult<i64> {
        let record = record.clone();
        let capacity = capacity.max(1) as i64;
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO mcp_calls
                    (started_at, duration_ms, tool_name, outcome, error_code,
                     permission_mode, key_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    record.started_at, record.duration_ms, record.tool_name,
                    record.outcome, record.error_code, record.permission_mode,
                    record.key_id
                ],
            )?;
            transaction.execute(
                "DELETE FROM mcp_calls WHERE id NOT IN (
                    SELECT id FROM mcp_calls ORDER BY started_at DESC, id DESC LIMIT ?1)",
                params![capacity],
            )?;
            Ok(transaction.last_insert_rowid())
        })
    }

    /// Most recent calls, newest first.
    pub fn recent_calls(&self, limit: usize) -> AppResult<Vec<CallRecord>> {
        let limit = limit.clamp(1, 10_000) as i64;
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT id, started_at, duration_ms, tool_name, outcome, error_code,
                        permission_mode, key_id
                 FROM mcp_calls ORDER BY started_at DESC, id DESC LIMIT ?1",
            )?;
            let rows = statement.query_map(params![limit], map_call)?;
            let mut calls = Vec::new();
            for row in rows {
                calls.push(row?);
            }
            Ok(calls)
        })
    }

    /// `(total, success)` for the overview card.
    pub fn call_stats(&self) -> AppResult<(i64, i64)> {
        self.store.read(|connection| {
            let total = connection.query_row("SELECT COUNT(*) FROM mcp_calls", [], |row| {
                row.get::<_, i64>(0)
            })?;
            let success = connection.query_row(
                "SELECT COUNT(*) FROM mcp_calls WHERE outcome = 'success'",
                [],
                |row| row.get::<_, i64>(0),
            )?;
            Ok((total, success))
        })
    }

    /// Delete all call history.
    pub fn clear_calls(&self) -> AppResult<()> {
        self.store.write_tx(|transaction| {
            transaction.execute("DELETE FROM mcp_calls", [])?;
            Ok(())
        })
    }
}

fn map_key(row: &rusqlite::Row<'_>) -> rusqlite::Result<McpKeyRecord> {
    Ok(McpKeyRecord {
        id: row.get(0)?,
        display_name: row.get(1)?,
        key_hash: row.get(2)?,
        key_prefix: row.get(3)?,
        enabled: row.get::<_, i64>(4)? != 0,
        allowed_tools: row.get(5)?,
        expires_at: row.get(6)?,
        created_at: row.get::<_, Option<i64>>(7)?.unwrap_or(0),
        last_used_at: row.get(8)?,
    })
}

fn map_call(row: &rusqlite::Row<'_>) -> rusqlite::Result<CallRecord> {
    Ok(CallRecord {
        id: row.get(0)?,
        started_at: row.get(1)?,
        duration_ms: row.get(2)?,
        tool_name: row.get(3)?,
        outcome: row.get(4)?,
        error_code: row.get(5)?,
        permission_mode: row.get(6)?,
        key_id: row.get(7)?,
    })
}

