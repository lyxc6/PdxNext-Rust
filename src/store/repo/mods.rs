//! Mod library rows plus FTS5 search.

use super::super::error::StoreError;
use super::super::{now_ms, Store};
use crate::contracts::{AppResult, ModEntry};
use rusqlite::{params, OptionalExtension};

/// Mod library stored per game.
#[derive(Clone)]
pub struct ModRepo {
    store: Store,
}

impl ModRepo {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }

    /// Insert or update one mod.
    pub fn upsert(&self, entry: &ModEntry) -> AppResult<()> {
        self.upsert_many(std::slice::from_ref(entry))
    }

    /// Insert or update many mods in one transaction.
    pub fn upsert_many(&self, entries: &[ModEntry]) -> AppResult<()> {
        let rows: Vec<ModRow> = entries.iter().map(ModRow::from_entry).collect::<Result<_, _>>()?;
        if rows.is_empty() {
            return Ok(());
        }
        let updated = now_ms();
        self.store.write_tx(move |transaction| {
            let mut statement = transaction.prepare(
                "INSERT INTO mods
                    (game_id, mod_id, display_name, json, dir_path, registry_id, steam_id, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(game_id, mod_id) DO UPDATE SET
                    display_name = excluded.display_name,
                    json = excluded.json,
                    dir_path = excluded.dir_path,
                    registry_id = excluded.registry_id,
                    steam_id = excluded.steam_id,
                    updated_at = excluded.updated_at",
            )?;
            for row in &rows {
                statement.execute(params![
                    row.game_id,
                    row.mod_id,
                    row.display_name,
                    row.json,
                    row.dir_path,
                    row.registry_id,
                    row.steam_id,
                    updated
                ])?;
            }
            Ok(())
        })
    }

    /// One mod by id.
    pub fn get(&self, game_id: &str, mod_id: &str) -> AppResult<Option<ModEntry>> {
        let game_id = game_id.to_string();
        let mod_id = mod_id.to_string();
        self.store.read(move |connection| {
            let json = connection
                .query_row(
                    "SELECT json FROM mods WHERE game_id = ?1 AND mod_id = ?2",
                    params![game_id, mod_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            json.map(|json| decode_entry(&json)).transpose()
        })
    }

    /// All mods of one game, ordered by display name.
    pub fn list(&self, game_id: &str) -> AppResult<Vec<ModEntry>> {
        let game_id = game_id.to_string();
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT json FROM mods WHERE game_id = ?1
                 ORDER BY display_name COLLATE NOCASE, mod_id",
            )?;
            let rows = statement.query_map(params![game_id], |row| row.get::<_, String>(0))?;
            let mut entries = Vec::new();
            for row in rows {
                entries.push(decode_entry(&row?)?);
            }
            Ok(entries)
        })
    }

    /// FTS5 search over name, directory and registry id, scoped to one game.
    pub fn search(&self, game_id: &str, query: &str, limit: usize) -> AppResult<Vec<ModEntry>> {
        let Some(match_query) = fts_query(query) else {
            return self.list(game_id);
        };
        let game_id = game_id.to_string();
        let limit = limit.clamp(1, 500) as i64;
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT m.json FROM mods m
                 JOIN mods_fts f ON f.rowid = m.rowid
                 WHERE mods_fts MATCH ?1 AND m.game_id = ?2
                 ORDER BY rank LIMIT ?3",
            )?;
            let rows = statement.query_map(params![match_query, game_id, limit], |row| {
                row.get::<_, String>(0)
            })?;
            let mut entries = Vec::new();
            for row in rows {
                entries.push(decode_entry(&row?)?);
            }
            Ok(entries)
        })
    }

    /// Delete one mod row.
    pub fn remove(&self, game_id: &str, mod_id: &str) -> AppResult<bool> {
        let game_id = game_id.to_string();
        let mod_id = mod_id.to_string();
        self.store.write_tx(move |transaction| {
            let changed = transaction.execute(
                "DELETE FROM mods WHERE game_id = ?1 AND mod_id = ?2",
                params![game_id, mod_id],
            )?;
            Ok(changed > 0)
        })
    }

    /// Rebuild the FTS index from the content table (used after corruption).
    pub fn rebuild_search_index(&self) -> AppResult<()> {
        self.store.write_tx(|transaction| {
            transaction.execute("INSERT INTO mods_fts(mods_fts) VALUES('rebuild')", [])?;
            Ok(())
        })
    }

    /// Number of stored mods for one game.
    pub fn count(&self, game_id: &str) -> AppResult<u64> {
        let game_id = game_id.to_string();
        self.store.read(move |connection| {
            let count: i64 = connection.query_row(
                "SELECT COUNT(*) FROM mods WHERE game_id = ?1",
                params![game_id],
                |row| row.get(0),
            )?;
            Ok(count.max(0) as u64)
        })
    }
}

struct ModRow {
    game_id: String,
    mod_id: String,
    display_name: String,
    json: String,
    dir_path: Option<String>,
    registry_id: Option<String>,
    steam_id: Option<String>,
}

impl ModRow {
    fn from_entry(entry: &ModEntry) -> Result<Self, StoreError> {
        Ok(Self {
            game_id: entry.game_id.clone(),
            mod_id: entry.id.clone(),
            display_name: entry.name.clone(),
            json: serde_json::to_string(entry)?,
            dir_path: entry.path.as_ref().map(|path| path.to_string_lossy().into_owned()),
            registry_id: entry.workshop_id.clone(),
            steam_id: entry.workshop_id.clone(),
        })
    }
}

fn decode_entry(json: &str) -> Result<ModEntry, StoreError> {
    let value: serde_json::Value = serde_json::from_str(json)?;
    serde_json::from_value(value)
        .map_err(|error| StoreError::Invalid(format!("mod 行无法反序列化: {error}")))
}

/// Turn free text into a safe FTS5 query: every token is quoted and
/// prefix-matched, joined with AND. Returns `None` for an empty query.
pub fn fts_query(text: &str) -> Option<String> {
    let tokens: Vec<String> = text
        .split(|character: char| character.is_whitespace() || character == '"')
        .filter(|token| !token.is_empty())
        .map(|token| {
            let cleaned: String = token
                .chars()
                .filter(|character| !matches!(character, '(' | ')' | ':' | '^' | '-' | '*'))
                .collect();
            format!("\"{}\"*", cleaned.replace('"', ""))
        })
        .filter(|token| token.len() > 3)
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" AND "))
    }
}

#[cfg(test)]
mod tests {
    use super::fts_query;

    #[test]
    fn quotes_and_prefixes_tokens() {
        assert_eq!(fts_query("hello world").as_deref(), Some("\"hello\"* AND \"world\"*"));
        assert_eq!(fts_query("  "), None);
        assert_eq!(fts_query("a(b):c*"), Some("\"abc\"*".to_string()));
    }
}
