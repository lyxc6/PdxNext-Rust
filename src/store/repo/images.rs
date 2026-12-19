//! Image cache index. The image files themselves stay on disk.

use super::super::{now_ms, Store};
use crate::contracts::AppResult;
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;

/// One cached image: where it came from, where the file is and how it was
/// validated. `relative_path` is always relative to the cache root.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageRecord {
    pub key: String,
    pub source: String,
    pub url: Option<String>,
    pub relative_path: String,
    pub content_hash: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bytes: Option<u64>,
    pub validated_at: Option<i64>,
    pub accessed_at: i64,
    pub last_used_at: Option<i64>,
}

/// Index over image files.
#[derive(Clone)]
pub struct ImageRepo {
    store: Store,
}

/// Result of reconciling the index with the files that actually exist.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageReconcile {
    /// Index rows dropped because their file is gone.
    pub removed_rows: usize,
    /// Files on disk that no row points at; the caller can rebuild indexes.
    pub untracked_files: Vec<String>,
}

impl ImageRepo {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }

    /// Insert or update an index row.
    pub fn upsert(&self, record: &ImageRecord) -> AppResult<()> {
        let record = record.clone();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO image_cache
                    (key, source, url, relative_path, content_hash, width, height, bytes,
                     validated_at, accessed_at, last_used_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(key) DO UPDATE SET
                    source = excluded.source,
                    url = COALESCE(excluded.url, image_cache.url),
                    relative_path = excluded.relative_path,
                    content_hash = COALESCE(excluded.content_hash, image_cache.content_hash),
                    width = COALESCE(excluded.width, image_cache.width),
                    height = COALESCE(excluded.height, image_cache.height),
                    bytes = COALESCE(excluded.bytes, image_cache.bytes),
                    validated_at = COALESCE(excluded.validated_at, image_cache.validated_at),
                    accessed_at = excluded.accessed_at,
                    last_used_at = COALESCE(excluded.last_used_at, image_cache.last_used_at)",
                params![
                    record.key, record.source, record.url, record.relative_path,
                    record.content_hash, record.width, record.height,
                    record.bytes.map(|value| value as i64),
                    record.validated_at, record.accessed_at, record.last_used_at
                ],
            )?;
            Ok(())
        })
    }

    /// Look up by cache key.
    pub fn get(&self, key: &str) -> AppResult<Option<ImageRecord>> {
        let key = key.to_string();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT key, source, url, relative_path, content_hash, width, height,
                            bytes, validated_at, accessed_at, last_used_at
                     FROM image_cache WHERE key = ?1",
                    params![key],
                    map_row,
                )
                .optional()?)
        })
    }

    /// Look up a row that already points at the same content hash.
    pub fn find_by_hash(&self, hash: &str) -> AppResult<Option<ImageRecord>> {
        let hash = hash.to_string();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT key, source, url, relative_path, content_hash, width, height,
                            bytes, validated_at, accessed_at, last_used_at
                     FROM image_cache WHERE content_hash = ?1 LIMIT 1",
                    params![hash],
                    map_row,
                )
                .optional()?)
        })
    }

    /// Mark an entry as used now.
    pub fn touch(&self, key: &str) -> AppResult<()> {
        let key = key.to_string();
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "UPDATE image_cache SET accessed_at = ?1, last_used_at = ?1 WHERE key = ?2",
                params![now, key],
            )?;
            Ok(())
        })
    }

    /// Every indexed relative path.
    pub fn referenced_paths(&self) -> AppResult<HashSet<String>> {
        self.store.read(|connection| {
            let mut statement = connection.prepare("SELECT relative_path FROM image_cache")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            let mut paths = HashSet::new();
            for row in rows {
                paths.insert(row?);
            }
            Ok(paths)
        })
    }

    /// Drop rows whose file is no longer on disk.
    pub fn prune_missing(&self, existing: &HashSet<String>) -> AppResult<usize> {
        let existing: Vec<String> = existing.iter().cloned().collect();
        self.store.write_tx(move |transaction| {
            let mut statement = transaction.prepare("SELECT key, relative_path FROM image_cache")?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut stale = Vec::new();
            for row in rows {
                let (key, path) = row?;
                if !existing.iter().any(|known| known == &path) {
                    stale.push(key);
                }
            }
            drop(statement);
            for key in &stale {
                transaction.execute("DELETE FROM image_cache WHERE key = ?1", params![key])?;
            }
            Ok(stale.len())
        })
    }

    /// Keep only the `max_entries` most recently accessed rows.
    pub fn trim(&self, max_entries: usize) -> AppResult<usize> {
        let max_entries = max_entries as i64;
        self.store.write_tx(move |transaction| {
            let count: i64 =
                transaction.query_row("SELECT COUNT(*) FROM image_cache", [], |row| row.get(0))?;
            let overflow = count - max_entries;
            if overflow <= 0 {
                return Ok(0);
            }
            let removed = transaction.execute(
                "DELETE FROM image_cache WHERE key IN (
                    SELECT key FROM image_cache ORDER BY accessed_at ASC LIMIT ?1)",
                params![overflow],
            )?;
            Ok(removed)
        })
    }

    /// Drop rows whose file disappeared and report files that have no row.
    ///
    /// The caller decides whether to rebuild an index for the untracked files
    /// (validate the file first) or to delete them as orphans.
    pub fn reconcile(&self, existing: &HashSet<String>) -> AppResult<ImageReconcile> {
        let existing: Vec<String> = existing.iter().cloned().collect();
        self.store.write_tx(move |transaction| {
            let rows: Vec<(String, String)> = {
                let mut statement =
                    transaction.prepare("SELECT key, relative_path FROM image_cache")?;
                let rows = statement.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                let mut collected = Vec::new();
                for row in rows {
                    collected.push(row?);
                }
                collected
            };
            let tracked: HashSet<&str> = rows.iter().map(|(_, path)| path.as_str()).collect();
            let mut stale = Vec::new();
            for (key, path) in &rows {
                if !existing.iter().any(|known| known == path) {
                    stale.push(key.clone());
                }
            }
            for key in &stale {
                transaction.execute("DELETE FROM image_cache WHERE key = ?1", params![key])?;
            }
            let untracked = existing
                .into_iter()
                .filter(|path| !tracked.contains(path.as_str()))
                .collect();
            Ok(ImageReconcile {
                removed_rows: stale.len(),
                untracked_files: untracked,
            })
        })
    }
}

fn map_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ImageRecord> {
    Ok(ImageRecord {
        key: row.get(0)?,
        source: row.get(1)?,
        url: row.get(2)?,
        relative_path: row.get(3)?,
        content_hash: row.get(4)?,
        width: row.get(5)?,
        height: row.get(6)?,
        bytes: row.get::<_, Option<i64>>(7)?.map(|value| value.max(0) as u64),
        validated_at: row.get(8)?,
        accessed_at: row.get::<_, Option<i64>>(9)?.unwrap_or(0),
        last_used_at: row.get(10)?,
    })
}
