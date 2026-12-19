//! Filesystem scan bookkeeping for incremental rescans.

use super::super::{now_ms, Store};
use crate::contracts::AppResult;
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;

/// What the scanner last saw for one path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanState {
    pub path: String,
    pub kind: String,
    pub size: u64,
    pub mtime: i64,
    pub hash: Option<String>,
    pub scanned_at: i64,
}

/// Persistent scan state.
#[derive(Clone)]
pub struct ScanRepo {
    store: Store,
}

impl ScanRepo {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }

    /// Read the state for one path.
    pub fn get(&self, path: &str) -> AppResult<Option<ScanState>> {
        let path = path.to_string();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT path, kind, size, mtime, hash, scanned_at
                     FROM scan_state WHERE path = ?1",
                    params![path],
                    |row| {
                        Ok(ScanState {
                            path: row.get(0)?,
                            kind: row.get(1)?,
                            size: row.get::<_, i64>(2)?.max(0) as u64,
                            mtime: row.get(3)?,
                            hash: row.get(4)?,
                            scanned_at: row.get(5)?,
                        })
                    },
                )
                .optional()?)
        })
    }

    /// Record a scanned path.
    pub fn put(&self, state: &ScanState) -> AppResult<()> {
        let state = state.clone();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO scan_state (path, kind, size, mtime, hash, scanned_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(path) DO UPDATE SET
                    kind = excluded.kind, size = excluded.size, mtime = excluded.mtime,
                    hash = excluded.hash, scanned_at = excluded.scanned_at",
                params![
                    state.path,
                    state.kind,
                    state.size as i64,
                    state.mtime,
                    state.hash,
                    state.scanned_at
                ],
            )?;
            Ok(())
        })
    }

    /// Put many states in one transaction.
    pub fn put_many(&self, states: &[ScanState]) -> AppResult<()> {
        let states = states.to_vec();
        if states.is_empty() {
            return Ok(());
        }
        self.store.write_tx(move |transaction| {
            let mut statement = transaction.prepare(
                "INSERT INTO scan_state (path, kind, size, mtime, hash, scanned_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(path) DO UPDATE SET
                    kind = excluded.kind, size = excluded.size, mtime = excluded.mtime,
                    hash = excluded.hash, scanned_at = excluded.scanned_at",
            )?;
            for state in &states {
                statement.execute(params![
                    state.path,
                    state.kind,
                    state.size as i64,
                    state.mtime,
                    state.hash,
                    state.scanned_at
                ])?;
            }
            Ok(())
        })
    }

    /// All known paths of one kind.
    pub fn list(&self, kind: &str) -> AppResult<Vec<ScanState>> {
        let kind = kind.to_string();
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT path, kind, size, mtime, hash, scanned_at
                 FROM scan_state WHERE kind = ?1 ORDER BY path",
            )?;
            let rows = statement.query_map(params![kind], |row| {
                Ok(ScanState {
                    path: row.get(0)?,
                    kind: row.get(1)?,
                    size: row.get::<_, i64>(2)?.max(0) as u64,
                    mtime: row.get(3)?,
                    hash: row.get(4)?,
                    scanned_at: row.get(5)?,
                })
            })?;
            let mut states = Vec::new();
            for row in rows {
                states.push(row?);
            }
            Ok(states)
        })
    }

    /// Forget paths that disappeared from disk.
    pub fn prune_missing(&self, existing: &HashSet<String>) -> AppResult<usize> {
        let existing: Vec<String> = existing.iter().cloned().collect();
        self.store.write_tx(move |transaction| {
            let mut statement = transaction.prepare("SELECT path FROM scan_state")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            let mut stale = Vec::new();
            for row in rows {
                let path = row?;
                if !existing.iter().any(|known| known == &path) {
                    stale.push(path);
                }
            }
            drop(statement);
            for path in &stale {
                transaction.execute("DELETE FROM scan_state WHERE path = ?1", params![path])?;
            }
            Ok(stale.len())
        })
    }

    /// Current timestamp helper.
    pub fn now() -> i64 {
        now_ms()
    }
}
