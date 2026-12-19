//! Achievement tracking isolated by game and user, save selection and a
//! parse cache that expires when the parser, script or save changes.

use super::super::{now_ms, Store};
use crate::contracts::AppResult;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Identity that owns achievement state. `account_id` is a stable id
/// (SteamID64 / Paradox user id), never a display name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AchievementScope {
    pub game_id: String,
    pub account_id: String,
}

impl AchievementScope {
    pub fn new(game_id: impl Into<String>, account_id: impl Into<String>) -> Self {
        Self {
            game_id: game_id.into(),
            account_id: account_id.into(),
        }
    }
}

/// Fingerprints that make a parsed result reusable only while all of them
/// still match. Changing any field produces a different cache key.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParseCacheKey {
    pub save_fingerprint: String,
    pub script_version: String,
    pub parser_version: String,
}

impl ParseCacheKey {
    /// Stable cache key for one game/user scope.
    pub fn digest(&self, game_id: &str, account_id: &str) -> String {
        let mut hasher = Sha256::new();
        for part in [
            game_id,
            account_id,
            self.save_fingerprint.as_str(),
            self.script_version.as_str(),
            self.parser_version.as_str(),
        ] {
            hasher.update(part.as_bytes());
            hasher.update([0u8]);
        }
        crate::store::secret::to_hex(&hasher.finalize())
    }
}

/// Save the user picked for achievement tracking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveSelection {
    pub game_id: String,
    pub account_id: String,
    pub save_key: String,
    pub save_path: Option<String>,
    pub selected_at: i64,
}

/// One achievement's known state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AchievementProgress {
    pub game_id: String,
    pub account_id: String,
    pub achievement_id: String,
    pub unlocked: bool,
    pub unlocked_at: Option<i64>,
    pub progress_json: Option<String>,
    pub updated_at: i64,
}

/// Achievement persistence.
#[derive(Clone)]
pub struct AchievementRepo {
    store: Store,
}

impl AchievementRepo {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }

    /// Read the opaque per-user profile document.
    pub fn profile(&self, scope: &AchievementScope) -> AppResult<Option<String>> {
        let game_id = scope.game_id.clone();
        let account_id = scope.account_id.clone();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT json FROM achievement_profiles
                     WHERE game_id = ?1 AND account_id = ?2",
                    params![game_id, account_id],
                    |row| row.get(0),
                )
                .optional()?)
        })
    }

    /// Replace the opaque per-user profile document.
    pub fn set_profile(&self, scope: &AchievementScope, json: &str) -> AppResult<()> {
        let game_id = scope.game_id.clone();
        let account_id = scope.account_id.clone();
        let json = json.to_string();
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO achievement_profiles (game_id, account_id, json, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(game_id, account_id) DO UPDATE SET
                    json = excluded.json, updated_at = excluded.updated_at",
                params![game_id, account_id, json, now],
            )?;
            Ok(())
        })
    }

    /// Remember which save the user selected for this game/account.
    pub fn select_save(
        &self,
        scope: &AchievementScope,
        save_key: &str,
        save_path: Option<&str>,
    ) -> AppResult<SaveSelection> {
        let game_id = scope.game_id.clone();
        let account_id = scope.account_id.clone();
        let save_key = save_key.to_string();
        let save_path = save_path.map(str::to_string);
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO achievement_save_selection
                    (game_id, account_id, save_key, save_path, selected_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(game_id, account_id) DO UPDATE SET
                    save_key = excluded.save_key, save_path = excluded.save_path,
                    selected_at = excluded.selected_at",
                params![game_id, account_id, save_key, save_path, now],
            )?;
            Ok(SaveSelection {
                game_id,
                account_id,
                save_key,
                save_path,
                selected_at: now,
            })
        })
    }

    /// Currently selected save, if any.
    pub fn selected_save(&self, scope: &AchievementScope) -> AppResult<Option<SaveSelection>> {
        let game_id = scope.game_id.clone();
        let account_id = scope.account_id.clone();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT save_key, save_path, selected_at
                     FROM achievement_save_selection
                     WHERE game_id = ?1 AND account_id = ?2",
                    params![game_id, account_id],
                    |row| {
                        Ok(SaveSelection {
                            game_id: game_id.clone(),
                            account_id: account_id.clone(),
                            save_key: row.get(0)?,
                            save_path: row.get(1)?,
                            selected_at: row.get(2)?,
                        })
                    },
                )
                .optional()?)
        })
    }

    /// Drop the save selection. Returns whether a row existed.
    pub fn clear_save_selection(&self, scope: &AchievementScope) -> AppResult<bool> {
        let game_id = scope.game_id.clone();
        let account_id = scope.account_id.clone();
        self.store.write_tx(move |transaction| {
            let changed = transaction.execute(
                "DELETE FROM achievement_save_selection
                 WHERE game_id = ?1 AND account_id = ?2",
                params![game_id, account_id],
            )?;
            Ok(changed > 0)
        })
    }

    /// Insert or update one achievement state.
    pub fn record_progress(
        &self,
        scope: &AchievementScope,
        achievement_id: &str,
        unlocked: bool,
        unlocked_at: Option<i64>,
        progress_json: Option<&str>,
    ) -> AppResult<()> {
        let game_id = scope.game_id.clone();
        let account_id = scope.account_id.clone();
        let achievement_id = achievement_id.to_string();
        let progress_json = progress_json.map(str::to_string);
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO achievement_progress
                    (game_id, account_id, achievement_id, unlocked, unlocked_at,
                     progress_json, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(game_id, account_id, achievement_id) DO UPDATE SET
                    unlocked = excluded.unlocked,
                    unlocked_at = COALESCE(excluded.unlocked_at, achievement_progress.unlocked_at),
                    progress_json = COALESCE(excluded.progress_json, achievement_progress.progress_json),
                    updated_at = excluded.updated_at",
                params![
                    game_id,
                    account_id,
                    achievement_id,
                    i64::from(unlocked),
                    unlocked_at,
                    progress_json,
                    now
                ],
            )?;
            Ok(())
        })
    }

    /// All known achievement states for a game/user.
    pub fn progress(&self, scope: &AchievementScope) -> AppResult<Vec<AchievementProgress>> {
        let game_id = scope.game_id.clone();
        let account_id = scope.account_id.clone();
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT achievement_id, unlocked, unlocked_at, progress_json, updated_at
                 FROM achievement_progress
                 WHERE game_id = ?1 AND account_id = ?2
                 ORDER BY achievement_id",
            )?;
            let rows = statement.query_map(params![game_id, account_id], |row| {
                Ok(AchievementProgress {
                    game_id: game_id.clone(),
                    account_id: account_id.clone(),
                    achievement_id: row.get(0)?,
                    unlocked: row.get::<_, i64>(1)? != 0,
                    unlocked_at: row.get(2)?,
                    progress_json: row.get(3)?,
                    updated_at: row.get(4)?,
                })
            })?;
            let mut entries = Vec::new();
            for row in rows {
                entries.push(row?);
            }
            Ok(entries)
        })
    }

    /// Cached parse result for the exact parser/script/save fingerprints.
    pub fn cache_get(
        &self,
        scope: &AchievementScope,
        key: &ParseCacheKey,
    ) -> AppResult<Option<String>> {
        let cache_key = key.digest(&scope.game_id, &scope.account_id);
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT payload FROM achievement_parse_cache WHERE cache_key = ?1",
                    params![cache_key],
                    |row| row.get(0),
                )
                .optional()?)
        })
    }

    /// Store a parse result. The key includes all fingerprints, so an older
    /// row can never be mistaken for a newer parser/script/save.
    pub fn cache_put(
        &self,
        scope: &AchievementScope,
        key: &ParseCacheKey,
        payload: &str,
    ) -> AppResult<()> {
        let cache_key = key.digest(&scope.game_id, &scope.account_id);
        let game_id = scope.game_id.clone();
        let account_id = scope.account_id.clone();
        let save_fingerprint = key.save_fingerprint.clone();
        let script_version = key.script_version.clone();
        let parser_version = key.parser_version.clone();
        let payload = payload.to_string();
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO achievement_parse_cache
                    (cache_key, game_id, account_id, save_fingerprint, script_version,
                     parser_version, payload, created_at, accessed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
                 ON CONFLICT(cache_key) DO UPDATE SET
                    payload = excluded.payload, accessed_at = excluded.accessed_at",
                params![
                    cache_key,
                    game_id,
                    account_id,
                    save_fingerprint,
                    script_version,
                    parser_version,
                    payload,
                    now
                ],
            )?;
            Ok(())
        })
    }

    /// Mark a cached entry as used now.
    pub fn cache_touch(&self, scope: &AchievementScope, key: &ParseCacheKey) -> AppResult<()> {
        let cache_key = key.digest(&scope.game_id, &scope.account_id);
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "UPDATE achievement_parse_cache SET accessed_at = ?1 WHERE cache_key = ?2",
                params![now, cache_key],
            )?;
            Ok(())
        })
    }

    /// Drop one cache entry. Returns whether it existed.
    pub fn cache_invalidate(
        &self,
        scope: &AchievementScope,
        key: &ParseCacheKey,
    ) -> AppResult<bool> {
        let cache_key = key.digest(&scope.game_id, &scope.account_id);
        self.store.write_tx(move |transaction| {
            let changed = transaction.execute(
                "DELETE FROM achievement_parse_cache WHERE cache_key = ?1",
                params![cache_key],
            )?;
            Ok(changed > 0)
        })
    }

    /// Drop every cached parse for one game/user (for example after a script
    /// update that the caller knows changed all results).
    pub fn cache_invalidate_scope(&self, scope: &AchievementScope) -> AppResult<usize> {
        let game_id = scope.game_id.clone();
        let account_id = scope.account_id.clone();
        self.store.write_tx(move |transaction| {
            let removed = transaction.execute(
                "DELETE FROM achievement_parse_cache
                 WHERE game_id = ?1 AND account_id = ?2",
                params![game_id, account_id],
            )?;
            Ok(removed)
        })
    }

    /// Drop every cached parse for one save fingerprint, regardless of
    /// parser/script version.
    pub fn cache_invalidate_save(
        &self,
        scope: &AchievementScope,
        save_fingerprint: &str,
    ) -> AppResult<usize> {
        let game_id = scope.game_id.clone();
        let account_id = scope.account_id.clone();
        let save_fingerprint = save_fingerprint.to_string();
        self.store.write_tx(move |transaction| {
            let removed = transaction.execute(
                "DELETE FROM achievement_parse_cache
                 WHERE game_id = ?1 AND account_id = ?2 AND save_fingerprint = ?3",
                params![game_id, account_id, save_fingerprint],
            )?;
            Ok(removed)
        })
    }

    /// Keep only the `max_entries` most recently accessed cache rows.
    pub fn cache_trim(&self, max_entries: usize) -> AppResult<usize> {
        let max_entries = max_entries as i64;
        self.store.write_tx(move |transaction| {
            let count: i64 = transaction.query_row(
                "SELECT COUNT(*) FROM achievement_parse_cache",
                [],
                |row| row.get(0),
            )?;
            let overflow = count - max_entries;
            if overflow <= 0 {
                return Ok(0);
            }
            let removed = transaction.execute(
                "DELETE FROM achievement_parse_cache WHERE cache_key IN (
                    SELECT cache_key FROM achievement_parse_cache
                    ORDER BY accessed_at ASC LIMIT ?1)",
                params![overflow],
            )?;
            Ok(removed)
        })
    }
}
