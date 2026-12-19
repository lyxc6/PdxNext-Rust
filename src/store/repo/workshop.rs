//! Persistent workshop cache: item rows, cover bookkeeping and cached pages.

use super::super::error::StoreError;
use super::super::Store;
use super::mods::fts_query;
use crate::contracts::AppResult;
use rusqlite::{params, OptionalExtension};

/// One workshop cache row. `None` means "unknown"; upserts keep the previous
/// value instead of overwriting it with NULL.
#[derive(Clone, Debug, Default)]
pub struct WorkshopItemRow {
    pub source: String,
    pub id: String,
    pub game_id: Option<String>,
    pub name: Option<String>,
    pub author: Option<String>,
    pub rating: Option<f64>,
    pub ratings_total: Option<i64>,
    pub subscriptions: Option<i64>,
    pub updated_at: Option<i64>,
    pub size_bytes: Option<i64>,
    pub cover_url: Option<String>,
    pub cover_file: Option<String>,
    pub cover_fetched_at: Option<i64>,
    pub detail_text: Option<String>,
    pub detail_screenshots: Option<String>,
    pub detail_fetched_at: Option<i64>,
    pub fetched_at: i64,
    pub creator_steam_id: Option<String>,
    pub tags: Option<String>,
    pub views: Option<i64>,
    pub lifetime_subscriptions: Option<i64>,
    pub is_collection: bool,
}

/// Workshop cache persistence.
#[derive(Clone)]
pub struct WorkshopRepo {
    store: Store,
}

impl WorkshopRepo {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }

    /// Upsert a list entry, keeping richer fields (cover, detail) that the
    /// incoming row does not carry.
    pub fn upsert(&self, row: &WorkshopItemRow) -> AppResult<()> {
        let row = row.clone();
        if row.id.trim().is_empty() || row.source.trim().is_empty() {
            return Err(StoreError::Invalid("工坊条目缺少来源或 id".to_string()).into_app());
        }
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO workshop_items
                    (source, id, game_id, name, author, rating, ratings_total,
                     subscriptions, updated_at, size_bytes, cover_url, fetched_at,
                     is_collection)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(source, id) DO UPDATE SET
                    game_id = COALESCE(excluded.game_id, workshop_items.game_id),
                    name = COALESCE(excluded.name, workshop_items.name),
                    author = COALESCE(excluded.author, workshop_items.author),
                    rating = COALESCE(excluded.rating, workshop_items.rating),
                    ratings_total = COALESCE(excluded.ratings_total, workshop_items.ratings_total),
                    subscriptions = COALESCE(excluded.subscriptions, workshop_items.subscriptions),
                    updated_at = COALESCE(excluded.updated_at, workshop_items.updated_at),
                    size_bytes = COALESCE(excluded.size_bytes, workshop_items.size_bytes),
                    cover_url = COALESCE(excluded.cover_url, workshop_items.cover_url),
                    fetched_at = excluded.fetched_at,
                    is_collection = MAX(excluded.is_collection, workshop_items.is_collection)",
                params![
                    row.source, row.id, row.game_id, row.name, row.author, row.rating,
                    row.ratings_total, row.subscriptions, row.updated_at, row.size_bytes,
                    row.cover_url, row.fetched_at, i64::from(row.is_collection)
                ],
            )?;
            if row.cover_file.is_some() {
                transaction.execute(
                    "UPDATE workshop_items SET cover_file = ?1, cover_fetched_at = ?2
                     WHERE source = ?3 AND id = ?4",
                    params![row.cover_file, row.cover_fetched_at, row.source, row.id],
                )?;
            }
            if row.detail_text.is_some() {
                transaction.execute(
                    "UPDATE workshop_items SET detail_text = ?1, detail_screenshots = ?2,
                        detail_fetched_at = ?3,
                        creator_steam_id = COALESCE(?4, creator_steam_id),
                        tags = COALESCE(?5, tags),
                        views = CASE WHEN ?6 > 0 THEN ?6 ELSE views END,
                        lifetime_subscriptions = CASE WHEN ?7 > 0 THEN ?7 ELSE lifetime_subscriptions END
                     WHERE source = ?8 AND id = ?9",
                    params![
                        row.detail_text, row.detail_screenshots, row.detail_fetched_at,
                        row.creator_steam_id, row.tags, row.views, row.lifetime_subscriptions,
                        row.source, row.id
                    ],
                )?;
            }
            Ok(())
        })
    }

    /// Find one item (falls back to the cover table for collection children).
    pub fn get(&self, source: &str, id: &str) -> AppResult<Option<WorkshopItemRow>> {
        let source = source.to_string();
        let id = id.to_string();
        self.store.read(move |connection| {
            let row = connection
                .query_row(
                    "SELECT * FROM workshop_items WHERE source = ?1 AND id = ?2",
                    params![source, id],
                    map_row,
                )
                .optional()?;
            if row.is_some() {
                return Ok(row);
            }
            let cover = connection
                .query_row(
                    "SELECT cover_file, cover_url, cover_fetched_at, fetched_at
                     FROM workshop_covers WHERE source = ?1 AND id = ?2",
                    params![source, id],
                    |row| {
                        Ok(WorkshopItemRow {
                            source: source.clone(),
                            id: id.clone(),
                            cover_file: row.get(0)?,
                            cover_url: row.get(1)?,
                            cover_fetched_at: row.get(2)?,
                            fetched_at: row.get::<_, Option<i64>>(3)?.unwrap_or(0),
                            ..WorkshopItemRow::default()
                        })
                    },
                )
                .optional()?;
            Ok(cover)
        })
    }

    /// List cached items, newest first.
    pub fn list(
        &self,
        source: &str,
        game_id: Option<&str>,
        limit: usize,
    ) -> AppResult<Vec<WorkshopItemRow>> {
        let source = source.to_string();
        let game_id = game_id.map(str::to_string);
        let limit = limit.clamp(1, 10_000) as i64;
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT * FROM workshop_items
                 WHERE source = ?1 AND (?2 IS NULL OR game_id = ?2)
                 ORDER BY COALESCE(updated_at, 0) DESC, fetched_at DESC
                 LIMIT ?3",
            )?;
            let rows = statement.query_map(params![source, game_id, limit], map_row)?;
            let mut items = Vec::new();
            for row in rows {
                items.push(row?);
            }
            Ok(items)
        })
    }

    /// Record a downloaded cover file.
    pub fn set_cover(
        &self,
        source: &str,
        id: &str,
        file: &str,
        url: Option<&str>,
        fetched_at: i64,
    ) -> AppResult<()> {
        let source = source.to_string();
        let id = id.to_string();
        let file = file.to_string();
        let url = url.map(str::to_string);
        self.store.write_tx(move |transaction| {
            let updated = transaction.execute(
                "UPDATE workshop_items SET cover_file = ?1, cover_url = COALESCE(?2, cover_url),
                    cover_fetched_at = ?3 WHERE source = ?4 AND id = ?5",
                params![file, url, fetched_at, source, id],
            )?;
            if updated == 0 {
                transaction.execute(
                    "INSERT INTO workshop_covers
                        (source, id, cover_file, cover_url, cover_fetched_at, fetched_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?5)
                     ON CONFLICT(source, id) DO UPDATE SET
                        cover_file = excluded.cover_file,
                        cover_url = COALESCE(excluded.cover_url, workshop_covers.cover_url),
                        cover_fetched_at = excluded.cover_fetched_at",
                    params![source, id, file, url, fetched_at],
                )?;
            }
            Ok(())
        })
    }

    /// Forget a cover file that no longer exists on disk.
    pub fn clear_cover_file(&self, source: &str, id: &str, file: &str) -> AppResult<()> {
        let source = source.to_string();
        let id = id.to_string();
        let file = file.to_string();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "UPDATE workshop_items SET cover_file = NULL, cover_fetched_at = NULL
                 WHERE source = ?1 AND id = ?2 AND cover_file = ?3",
                params![source, id, file],
            )?;
            transaction.execute(
                "DELETE FROM workshop_covers WHERE source = ?1 AND id = ?2 AND cover_file = ?3",
                params![source, id, file],
            )?;
            Ok(())
        })
    }

    /// Every cover file still referenced by the cache.
    pub fn list_cover_files(&self) -> AppResult<Vec<String>> {
        self.store.read(|connection| {
            let mut statement = connection.prepare(
                "SELECT cover_file FROM workshop_items
                 WHERE cover_file IS NOT NULL AND cover_file <> ''
                 UNION
                 SELECT cover_file FROM workshop_covers
                 WHERE cover_file IS NOT NULL AND cover_file <> ''",
            )?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            let mut files = Vec::new();
            for row in rows {
                files.push(row?);
            }
            Ok(files)
        })
    }

    /// Keep only the `max_entries` most recently fetched items.
    pub fn trim(&self, max_entries: usize) -> AppResult<usize> {
        let max_entries = max_entries as i64;
        self.store.write_tx(move |transaction| {
            let count: i64 =
                transaction.query_row("SELECT COUNT(*) FROM workshop_items", [], |row| row.get(0))?;
            let overflow = count - max_entries;
            if overflow <= 0 {
                return Ok(0);
            }
            let removed = transaction.execute(
                "DELETE FROM workshop_items WHERE rowid IN (
                    SELECT rowid FROM workshop_items ORDER BY COALESCE(fetched_at, 0) ASC LIMIT ?1)",
                params![overflow],
            )?;
            Ok(removed)
        })
    }

    /// Drop every cached item.
    pub fn clear(&self) -> AppResult<()> {
        self.store.write_tx(|transaction| {
            transaction.execute("DELETE FROM workshop_items", [])?;
            transaction.execute("DELETE FROM workshop_covers", [])?;
            Ok(())
        })
    }

    /// Read a cached detail page payload.
    pub fn get_page(&self, published_file_id: &str) -> AppResult<Option<(i64, String)>> {
        let id = published_file_id.to_string();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT fetched_at, payload FROM workshop_pages WHERE published_file_id = ?1",
                    params![id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?)
        })
    }

    /// Store a cached detail page payload.
    pub fn set_page(&self, published_file_id: &str, fetched_at: i64, payload: &str) -> AppResult<()> {
        let id = published_file_id.to_string();
        let payload = payload.to_string();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO workshop_pages (published_file_id, fetched_at, payload)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(published_file_id) DO UPDATE SET
                    fetched_at = excluded.fetched_at, payload = excluded.payload",
                params![id, fetched_at, payload],
            )?;
            Ok(())
        })
    }

    /// Remove one cached page.
    pub fn remove_page(&self, published_file_id: &str) -> AppResult<()> {
        let id = published_file_id.to_string();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "DELETE FROM workshop_pages WHERE published_file_id = ?1",
                params![id],
            )?;
            Ok(())
        })
    }

    /// Keep only the `max_entries` most recently fetched pages.
    pub fn trim_pages(&self, max_entries: usize) -> AppResult<usize> {
        let max_entries = max_entries as i64;
        self.store.write_tx(move |transaction| {
            let count: i64 =
                transaction.query_row("SELECT COUNT(*) FROM workshop_pages", [], |row| row.get(0))?;
            let overflow = count - max_entries;
            if overflow <= 0 {
                return Ok(0);
            }
            let removed = transaction.execute(
                "DELETE FROM workshop_pages WHERE published_file_id IN (
                    SELECT published_file_id FROM workshop_pages ORDER BY fetched_at ASC LIMIT ?1)",
                params![overflow],
            )?;
            Ok(removed)
        })
    }

    /// Full-text search across cached workshop names, authors and details.
    pub fn search(&self, query: &str, limit: usize) -> AppResult<Vec<WorkshopItemRow>> {
        let Some(match_query) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let limit = limit.clamp(1, 500) as i64;
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT w.* FROM workshop_items w
                 JOIN workshop_fts f ON f.rowid = w.rowid
                 WHERE workshop_fts MATCH ?1
                 ORDER BY rank LIMIT ?2",
            )?;
            let rows = statement.query_map(params![match_query, limit], map_row)?;
            let mut items = Vec::new();
            for row in rows {
                items.push(row?);
            }
            Ok(items)
        })
    }

    /// Rebuild the workshop FTS index.
    pub fn rebuild_search_index(&self) -> AppResult<()> {
        self.store.write_tx(|transaction| {
            transaction.execute("INSERT INTO workshop_fts(workshop_fts) VALUES('rebuild')", [])?;
            Ok(())
        })
    }

}

fn map_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkshopItemRow> {
    Ok(WorkshopItemRow {
        source: row.get("source")?,
        id: row.get("id")?,
        game_id: row.get("game_id")?,
        name: row.get("name")?,
        author: row.get("author")?,
        rating: row.get("rating")?,
        ratings_total: row.get("ratings_total")?,
        subscriptions: row.get("subscriptions")?,
        updated_at: row.get("updated_at")?,
        size_bytes: row.get("size_bytes")?,
        cover_url: row.get("cover_url")?,
        cover_file: row.get("cover_file")?,
        cover_fetched_at: row.get("cover_fetched_at")?,
        detail_text: row.get("detail_text")?,
        detail_screenshots: row.get("detail_screenshots")?,
        detail_fetched_at: row.get("detail_fetched_at")?,
        fetched_at: row.get::<_, Option<i64>>("fetched_at")?.unwrap_or(0),
        creator_steam_id: row.get("creator_steam_id")?,
        tags: row.get("tags")?,
        views: row.get("views")?,
        lifetime_subscriptions: row.get("lifetime_subscriptions")?,
        is_collection: row.get::<_, i64>("is_collection")? != 0,
    })
}
