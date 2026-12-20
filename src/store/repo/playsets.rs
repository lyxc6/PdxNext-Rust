//! Playsets, their mod order and their DLC switches.

use super::super::error::StoreError;
use super::super::official::OfficialSnapshot;
use super::super::{now_ms, Store};
use std::collections::HashMap;
use crate::contracts::{AppResult, PlaySet, PlaySetMod};
use rusqlite::{params, Connection, OptionalExtension};

/// Result of copying an official playset into our own store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfficialImportOutcome {
    /// A new local copy was created.
    Imported,
    /// The official playset has not changed since the local copy was made.
    Unchanged,
    /// The official playset changed and the local copy may have edits too;
    /// the local copy was kept and marked as a conflict.
    Conflict,
}

/// Outcome plus the local playset involved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfficialImport {
    pub outcome: OfficialImportOutcome,
    pub playset: PlaySet,
}

/// One entry of the playset audit trail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaySetHistoryEntry {
    pub id: i64,
    pub game_id: String,
    pub playset_id: Option<String>,
    pub action: String,
    pub detail: Option<String>,
    pub payload: Option<String>,
    pub created_at: i64,
}

/// Load-file state captured before a game launch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchSession {
    pub id: i64,
    pub game_id: String,
    pub playset_id: Option<String>,
    pub load_file_path: Option<String>,
    pub load_file_hash: Option<String>,
    pub snapshot_json: String,
    pub created_at: i64,
    pub restored_at: Option<i64>,
}

/// Playset persistence. Every query is scoped by `game_id`.
#[derive(Clone)]
pub struct PlaySetRepo {
    store: Store,
}

impl PlaySetRepo {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }

    /// All playsets of a game (mods and disabled DLCs included).
    pub fn list(&self, game_id: &str) -> AppResult<Vec<PlaySet>> {
        let game_id = game_id.to_string();
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT playset_id, name, is_active, updated_at FROM playsets
                 WHERE game_id = ?1 ORDER BY load_order, created_at, playset_id",
            )?;
            let rows = statement.query_map(params![game_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)? != 0,
                    row.get::<_, Option<String>>(3)?,
                ))
            })?;
            let mut playsets = Vec::new();
            for row in rows {
                let (id, name, active, updated_at) = row?;
                playsets.push(load_children(connection, &game_id, id, name, active, updated_at)?);
            }
            Ok(playsets)
        })
    }

    /// One playset.
    pub fn get(&self, game_id: &str, playset_id: &str) -> AppResult<Option<PlaySet>> {
        let game_id = game_id.to_string();
        let playset_id = playset_id.to_string();
        self.store.read(move |connection| {
            let row = connection
                .query_row(
                    "SELECT name, is_active, updated_at FROM playsets
                     WHERE game_id = ?1 AND playset_id = ?2",
                    params![game_id, playset_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)? != 0,
                            row.get::<_, Option<String>>(2)?,
                        ))
                    },
                )
                .optional()?;
            match row {
                Some((name, active, updated_at)) => Ok(Some(load_children(
                    connection,
                    &game_id,
                    playset_id,
                    name,
                    active,
                    updated_at,
                )?)),
                None => Ok(None),
            }
        })
    }

    /// The active playset of a game, if any.
    pub fn active(&self, game_id: &str) -> AppResult<Option<PlaySet>> {
        Ok(self.list(game_id)?.into_iter().find(|playset| playset.active))
    }

    /// Replace a playset (row, mod order and DLC switches) in one transaction.
    pub fn save(&self, playset: &PlaySet) -> AppResult<()> {
        let playset = PlaySet {
            updated_at: if playset.updated_at.is_empty() {
                now_ms().to_string()
            } else {
                playset.updated_at.clone()
            },
            ..playset.clone()
        };
        self.store.write_tx(move |transaction| {
            let order = next_order(transaction, &playset.game_id, &playset.id)?;
            if playset.active {
                // Exactly one active playset per game: clear the others as
                // part of the same write.
                transaction.execute(
                    "UPDATE playsets SET is_active = 0, updated_at = ?1
                     WHERE game_id = ?2 AND playset_id <> ?3 AND is_active = 1",
                    params![playset.updated_at, playset.game_id, playset.id],
                )?;
            }
            transaction.execute(
                "INSERT INTO playsets
                    (game_id, playset_id, name, is_active, load_order, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(game_id, playset_id) DO UPDATE SET
                    name = excluded.name,
                    is_active = excluded.is_active,
                    updated_at = excluded.updated_at",
                params![
                    playset.game_id,
                    playset.id,
                    playset.name,
                    i64::from(playset.active),
                    order,
                    now_ms(),
                    playset.updated_at
                ],
            )?;
            replace_children(transaction, &playset)?;
            Ok(())
        })
    }

    /// Create a playset and return it.
    pub fn create(&self, game_id: &str, name: &str) -> AppResult<PlaySet> {
        let playset = PlaySet {
            id: format!("ps-{}", uuid_like()),
            game_id: game_id.to_string(),
            name: if name.trim().is_empty() {
                "New Playset".to_string()
            } else {
                name.trim().to_string()
            },
            active: false,
            mods: Vec::new(),
            disabled_dlcs: Vec::new(),
            updated_at: now_ms().to_string(),
        };
        self.save(&playset)?;
        Ok(playset)
    }

    /// Rename a playset.
    pub fn rename(&self, game_id: &str, playset_id: &str, name: &str) -> AppResult<bool> {
        let game_id = game_id.to_string();
        let playset_id = playset_id.to_string();
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err(StoreError::Invalid("播放集名称不能为空".to_string()).into_app());
        }
        let updated = now_ms().to_string();
        self.store.write_tx(move |transaction| {
            let changed = transaction.execute(
                "UPDATE playsets SET name = ?1, updated_at = ?2
                 WHERE game_id = ?3 AND playset_id = ?4",
                params![name, updated, game_id, playset_id],
            )?;
            Ok(changed > 0)
        })
    }

    /// Activate one playset and deactivate the others of the same game.
    pub fn set_active(&self, game_id: &str, playset_id: &str) -> AppResult<bool> {
        let game_id = game_id.to_string();
        let playset_id = playset_id.to_string();
        let updated = now_ms().to_string();
        self.store.write_tx(move |transaction| {
            let exists: Option<i64> = transaction
                .query_row(
                    "SELECT 1 FROM playsets WHERE game_id = ?1 AND playset_id = ?2",
                    params![game_id, playset_id],
                    |row| row.get(0),
                )
                .optional()?;
            if exists.is_none() {
                // Never clear the current active playset for a missing target.
                return Ok(false);
            }
            transaction.execute(
                "UPDATE playsets SET is_active = 0, updated_at = ?1
                 WHERE game_id = ?2 AND is_active = 1",
                params![updated, game_id],
            )?;
            let changed = transaction.execute(
                "UPDATE playsets SET is_active = 1, updated_at = ?1
                 WHERE game_id = ?2 AND playset_id = ?3",
                params![updated, game_id, playset_id],
            )?;
            Ok(changed > 0)
        })
    }

    /// Delete a playset and its children. The active playset is protected.
    pub fn delete(&self, game_id: &str, playset_id: &str) -> AppResult<bool> {
        let game_id = game_id.to_string();
        let playset_id = playset_id.to_string();
        self.store.write_tx(move |transaction| {
            let active: Option<i64> = transaction
                .query_row(
                    "SELECT is_active FROM playsets WHERE game_id = ?1 AND playset_id = ?2",
                    params![game_id, playset_id],
                    |row| row.get(0),
                )
                .optional()?;
            match active {
                None => Ok(false),
                Some(1) => Err(StoreError::Invalid(format!(
                    "播放集 {playset_id} 处于激活状态，拒绝删除"
                ))),
                Some(_) => {
                    transaction.execute(
                        "DELETE FROM playset_mods WHERE game_id = ?1 AND playset_id = ?2",
                        params![game_id, playset_id],
                    )?;
                    transaction.execute(
                        "DELETE FROM playset_dlcs WHERE game_id = ?1 AND playset_id = ?2",
                        params![game_id, playset_id],
                    )?;
                    transaction.execute(
                        "DELETE FROM playsets WHERE game_id = ?1 AND playset_id = ?2",
                        params![game_id, playset_id],
                    )?;
                    Ok(true)
                }
            }
        })
    }

    /// Copy a playset (mods, order and DLC switches) under a new id.
    ///
    /// The copy is never active: activating it would silently change which
    /// load file the game uses.
    pub fn duplicate(
        &self,
        game_id: &str,
        playset_id: &str,
        new_name: &str,
    ) -> AppResult<Option<PlaySet>> {
        let Some(mut copy) = self.get(game_id, playset_id)? else {
            return Ok(None);
        };
        copy.id = format!("ps-{}", uuid_like());
        let previous_name = copy.name.clone();
        copy.name = if new_name.trim().is_empty() {
            format!("{previous_name} (copy)")
        } else {
            new_name.trim().to_string()
        };
        copy.active = false;
        copy.updated_at = now_ms().to_string();
        self.save(&copy)?;
        Ok(Some(copy))
    }

    /// Copy an official playset into our own store (copy-on-write).
    ///
    /// The official database is never written. When the official content
    /// changed after a local copy was made, the local copy is preserved and
    /// marked as a conflict instead of being overwritten.
    pub fn import_official(
        &self,
        snapshot: &OfficialSnapshot,
        official_id: &str,
        name_override: Option<&str>,
    ) -> AppResult<Option<OfficialImport>> {
        self.import_official_with_ids(snapshot, official_id, name_override, &HashMap::new())
    }

    /// Copy an official playset while resolving mod references to the scanned
    /// library's identities. Unresolved references keep the official UUID so
    /// no member is dropped.
    pub fn import_official_with_ids(
        &self,
        snapshot: &OfficialSnapshot,
        official_id: &str,
        name_override: Option<&str>,
        resolved_ids: &HashMap<String, String>,
    ) -> AppResult<Option<OfficialImport>> {
        let Some(official) = snapshot.playset(official_id).cloned() else {
            return Ok(None);
        };
        let game_id = snapshot.game_id.clone();
        let official_fingerprint = official.fingerprint();
        let conflict_payload = serde_json::to_string(&official).ok();
        let name_override = name_override.map(str::to_string);
        let resolved_ids = resolved_ids.clone();

        self.store.write_tx(move |transaction| {
            let existing = transaction
                .query_row(
                    "SELECT playset_id, name, is_active, updated_at, official_fingerprint,
                            conflict
                     FROM playsets WHERE game_id = ?1 AND official_id = ?2",
                    params![game_id, official.id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, i64>(2)? != 0,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, Option<String>>(4)?,
                            row.get::<_, i64>(5)? != 0,
                        ))
                    },
                )
                .optional()?;

            if let Some((playset_id, name, active, updated_at, base_fingerprint, conflict)) =
                existing
            {
                if base_fingerprint.as_deref() == Some(official_fingerprint.as_str()) {
                    let playset = load_children(
                        transaction,
                        &game_id,
                        playset_id,
                        name,
                        active,
                        updated_at,
                    )?;
                    return Ok(Some(OfficialImport {
                        outcome: if conflict {
                            OfficialImportOutcome::Conflict
                        } else {
                            OfficialImportOutcome::Unchanged
                        },
                        playset,
                    }));
                }

                transaction.execute(
                    "UPDATE playsets SET conflict = 1, conflict_json = ?1,
                            official_fingerprint = ?2
                     WHERE game_id = ?3 AND playset_id = ?4",
                    params![conflict_payload, official_fingerprint, game_id, playset_id],
                )?;
                insert_history(
                    transaction,
                    &game_id,
                    Some(&playset_id),
                    "official-conflict",
                    Some("官方播放集已变化，保留本地副本"),
                    conflict_payload.as_deref(),
                )?;
                let playset = load_children(
                    transaction,
                    &game_id,
                    playset_id,
                    name,
                    active,
                    updated_at,
                )?;
                return Ok(Some(OfficialImport {
                    outcome: OfficialImportOutcome::Conflict,
                    playset,
                }));
            }

            let playset = PlaySet {
                id: format!("ps-{}", uuid_like()),
                game_id: game_id.clone(),
                name: name_override.unwrap_or_else(|| official.name.clone()),
                active: false,
                mods: official
                    .mods
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| PlaySetMod {
                        mod_id: resolved_ids
                            .get(&entry.mod_id)
                            .cloned()
                            .unwrap_or_else(|| entry.mod_id.clone()),
                        enabled: entry.enabled,
                        position: index,
                    })
                    .collect(),
                disabled_dlcs: official
                    .dlcs
                    .iter()
                    .filter(|dlc| !dlc.enabled)
                    .map(|dlc| dlc.dlc_id.clone())
                    .collect(),
                updated_at: now_ms().to_string(),
            };
            let order = next_order(transaction, &playset.game_id, &playset.id)?;
            transaction.execute(
                "INSERT INTO playsets
                    (game_id, playset_id, name, is_active, load_order, created_at,
                     updated_at, origin, official_id, official_fingerprint, conflict)
                 VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, 'official', ?7, ?8, 0)",
                params![
                    playset.game_id,
                    playset.id,
                    playset.name,
                    order,
                    now_ms(),
                    playset.updated_at,
                    official.id,
                    official_fingerprint
                ],
            )?;
            replace_children(transaction, &playset)?;
            insert_history(
                transaction,
                &playset.game_id,
                Some(&playset.id),
                "official-import",
                Some(&format!("从官方播放集 {} 复制", official.id)),
                conflict_payload.as_deref(),
            )?;
            Ok(Some(OfficialImport {
                outcome: OfficialImportOutcome::Imported,
                playset,
            }))
        })
    }

    /// Rewrite official UUID references to the identities resolved from the
    /// official database. Only `playset_mods.mod_id` changes: order, enabled
    /// flags, local additions and playset metadata stay untouched. Idempotent;
    /// returns the number of rewritten rows.
    pub fn repair_official_mod_ids(
        &self,
        game_id: &str,
        mapping: &HashMap<String, String>,
    ) -> AppResult<usize> {
        if mapping.is_empty() {
            return Ok(0);
        }
        let game_id = game_id.to_string();
        let mapping = mapping.clone();
        let changed = self.store.write_tx(move |transaction| {
            let mut sets: Vec<String> = Vec::new();
            {
                let mut statement = transaction.prepare(
                    "SELECT playset_id FROM playsets
                     WHERE game_id = ?1 AND origin = 'official'",
                )?;
                let rows = statement.query_map([&game_id], |row| row.get(0))?;
                for row in rows {
                    sets.push(row?);
                }
            }
            let mut changed = 0usize;
            for set_id in sets {
                for (old_id, new_id) in &mapping {
                    if old_id.eq_ignore_ascii_case(new_id) {
                        continue;
                    }
                    let existing: i64 = transaction.query_row(
                        "SELECT count(*) FROM playset_mods
                         WHERE game_id = ?1 AND playset_id = ?2 AND mod_id = ?3 COLLATE NOCASE",
                        params![game_id, set_id, new_id],
                        |row| row.get(0),
                    )?;
                    if existing > 0 {
                        continue;
                    }
                    changed += transaction.execute(
                        "UPDATE playset_mods SET mod_id = ?1
                         WHERE game_id = ?2 AND playset_id = ?3 AND mod_id = ?4 COLLATE NOCASE",
                        params![new_id, game_id, set_id, old_id],
                    )?;
                }
            }
            Ok(changed)
        })?;
        Ok(changed)
    }

    /// Append one audit-trail entry.
    pub fn record_history(
        &self,
        game_id: &str,
        playset_id: Option<&str>,
        action: &str,
        detail: Option<&str>,
        payload: Option<&str>,
    ) -> AppResult<i64> {
        let game_id = game_id.to_string();
        let playset_id = playset_id.map(str::to_string);
        let action = action.to_string();
        let detail = detail.map(str::to_string);
        let payload = payload.map(str::to_string);
        self.store.write_tx(move |transaction| {
            insert_history(
                transaction,
                &game_id,
                playset_id.as_deref(),
                &action,
                detail.as_deref(),
                payload.as_deref(),
            )?;
            Ok(transaction.last_insert_rowid())
        })
    }

    /// Clear an official-import conflict after the user resolved it.
    ///
    /// The stored official fingerprint already tracks the last seen official
    /// content, so a later unchanged import reports `Unchanged` instead of
    /// raising the same conflict again.
    pub fn clear_official_conflict(&self, game_id: &str, playset_id: &str) -> AppResult<bool> {
        let game_id = game_id.to_string();
        let playset_id = playset_id.to_string();
        self.store.write_tx(move |transaction| {
            let changed = transaction.execute(
                "UPDATE playsets SET conflict = 0, conflict_json = NULL
                 WHERE game_id = ?1 AND playset_id = ?2 AND conflict = 1",
                params![game_id, playset_id],
            )?;
            Ok(changed > 0)
        })
    }

    /// Recent audit-trail entries, newest first.
    pub fn history(&self, game_id: &str, limit: usize) -> AppResult<Vec<PlaySetHistoryEntry>> {
        let game_id = game_id.to_string();
        let limit = limit.clamp(1, 1000) as i64;
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT id, game_id, playset_id, action, detail, payload, created_at
                 FROM playset_history WHERE game_id = ?1
                 ORDER BY created_at DESC, id DESC LIMIT ?2",
            )?;
            let rows = statement.query_map(params![game_id, limit], |row| {
                Ok(PlaySetHistoryEntry {
                    id: row.get(0)?,
                    game_id: row.get(1)?,
                    playset_id: row.get(2)?,
                    action: row.get(3)?,
                    detail: row.get(4)?,
                    payload: row.get(5)?,
                    created_at: row.get(6)?,
                })
            })?;
            let mut entries = Vec::new();
            for row in rows {
                entries.push(row?);
            }
            Ok(entries)
        })
    }

    /// Per-game rules document (JSON supplied by the playset line).
    pub fn rules(&self, game_id: &str) -> AppResult<Option<String>> {
        let game_id = game_id.to_string();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT json FROM playset_rules WHERE game_id = ?1",
                    params![game_id],
                    |row| row.get(0),
                )
                .optional()?)
        })
    }

    /// Replace the per-game rules document.
    pub fn set_rules(&self, game_id: &str, json: &str) -> AppResult<()> {
        let game_id = game_id.to_string();
        let json = json.to_string();
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO playset_rules (game_id, json, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(game_id) DO UPDATE SET json = excluded.json,
                                                   updated_at = excluded.updated_at",
                params![game_id, json, now],
            )?;
            Ok(())
        })
    }

    /// Remember the load-file state right before a launch.
    pub fn begin_launch_session(
        &self,
        game_id: &str,
        playset_id: Option<&str>,
        load_file_path: Option<&str>,
        load_file_hash: Option<&str>,
        snapshot_json: &str,
    ) -> AppResult<i64> {
        let game_id = game_id.to_string();
        let playset_id = playset_id.map(str::to_string);
        let load_file_path = load_file_path.map(str::to_string);
        let load_file_hash = load_file_hash.map(str::to_string);
        let snapshot_json = snapshot_json.to_string();
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO launch_sessions
                    (game_id, playset_id, load_file_path, load_file_hash,
                     snapshot_json, created_at, restored_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)",
                params![
                    game_id,
                    playset_id,
                    load_file_path,
                    load_file_hash,
                    snapshot_json,
                    now
                ],
            )?;
            Ok(transaction.last_insert_rowid())
        })
    }

    /// Newest not-yet-restored launch snapshot for a game.
    pub fn latest_launch_session(&self, game_id: &str) -> AppResult<Option<LaunchSession>> {
        let game_id = game_id.to_string();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT id, game_id, playset_id, load_file_path, load_file_hash,
                            snapshot_json, created_at, restored_at
                     FROM launch_sessions
                     WHERE game_id = ?1 AND restored_at IS NULL
                     ORDER BY created_at DESC, id DESC LIMIT 1",
                    params![game_id],
                    |row| {
                        Ok(LaunchSession {
                            id: row.get(0)?,
                            game_id: row.get(1)?,
                            playset_id: row.get(2)?,
                            load_file_path: row.get(3)?,
                            load_file_hash: row.get(4)?,
                            snapshot_json: row.get(5)?,
                            created_at: row.get(6)?,
                            restored_at: row.get(7)?,
                        })
                    },
                )
                .optional()?)
        })
    }

    /// Mark a launch snapshot as restored so it is not applied twice.
    pub fn mark_launch_session_restored(&self, id: i64) -> AppResult<bool> {
        self.store.write_tx(move |transaction| {
            let changed = transaction.execute(
                "UPDATE launch_sessions SET restored_at = ?1
                 WHERE id = ?2 AND restored_at IS NULL",
                params![now_ms(), id],
            )?;
            Ok(changed > 0)
        })
    }
}

fn insert_history(
    transaction: &rusqlite::Transaction<'_>,
    game_id: &str,
    playset_id: Option<&str>,
    action: &str,
    detail: Option<&str>,
    payload: Option<&str>,
) -> Result<(), StoreError> {
    transaction.execute(
        "INSERT INTO playset_history
            (game_id, playset_id, action, detail, payload, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![game_id, playset_id, action, detail, payload, now_ms()],
    )?;
    Ok(())
}


fn load_children(
    connection: &Connection,
    game_id: &str,
    playset_id: String,
    name: String,
    active: bool,
    updated_at: Option<String>,
) -> Result<PlaySet, StoreError> {
    let mut mods = Vec::new();
    {
        let mut statement = connection.prepare(
            "SELECT mod_id, enabled, position FROM playset_mods
             WHERE game_id = ?1 AND playset_id = ?2 ORDER BY position, mod_id",
        )?;
        let rows = statement.query_map(params![game_id, playset_id], |row| {
            Ok(PlaySetMod {
                mod_id: row.get(0)?,
                enabled: row.get::<_, i64>(1)? != 0,
                position: row.get::<_, i64>(2)?.max(0) as usize,
            })
        })?;
        for row in rows {
            mods.push(row?);
        }
    }
    let mut disabled_dlcs = Vec::new();
    {
        let mut statement = connection.prepare(
            "SELECT dlc_id FROM playset_dlcs WHERE game_id = ?1 AND playset_id = ?2
             AND enabled = 0 ORDER BY dlc_id",
        )?;
        let rows = statement.query_map(params![game_id, playset_id], |row| row.get::<_, String>(0))?;
        for row in rows {
            disabled_dlcs.push(row?);
        }
    }
    Ok(PlaySet {
        id: playset_id,
        game_id: game_id.to_string(),
        name,
        active,
        mods,
        disabled_dlcs,
        updated_at: updated_at.unwrap_or_default(),
    })
}

fn replace_children(transaction: &rusqlite::Transaction<'_>, playset: &PlaySet) -> Result<(), StoreError> {
    transaction.execute(
        "DELETE FROM playset_mods WHERE game_id = ?1 AND playset_id = ?2",
        params![playset.game_id, playset.id],
    )?;
    transaction.execute(
        "DELETE FROM playset_dlcs WHERE game_id = ?1 AND playset_id = ?2",
        params![playset.game_id, playset.id],
    )?;

    let mut insert_mod = transaction.prepare(
        "INSERT INTO playset_mods (game_id, playset_id, mod_id, enabled, position)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for (index, entry) in playset.mods.iter().enumerate() {
        insert_mod.execute(params![
            playset.game_id,
            playset.id,
            entry.mod_id,
            i64::from(entry.enabled),
            index as i64
        ])?;
    }

    let mut insert_dlc =
        transaction.prepare("INSERT INTO playset_dlcs (game_id, playset_id, dlc_id, enabled) VALUES (?1, ?2, ?3, 0)")?;
    for dlc in &playset.disabled_dlcs {
        insert_dlc.execute(params![playset.game_id, playset.id, dlc])?;
    }
    Ok(())
}

fn next_order(
    transaction: &rusqlite::Transaction<'_>,
    game_id: &str,
    playset_id: &str,
) -> Result<i64, StoreError> {
    let existing: Option<i64> = transaction
        .query_row(
            "SELECT load_order FROM playsets WHERE game_id = ?1 AND playset_id = ?2",
            params![game_id, playset_id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(order) = existing {
        return Ok(order);
    }
    let next: i64 = transaction.query_row(
        "SELECT COALESCE(MAX(load_order), 0) + 1 FROM playsets WHERE game_id = ?1",
        params![game_id],
        |row| row.get(0),
    )?;
    Ok(next)
}

fn uuid_like() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::hash::{Hash, Hasher};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    now_ms().hash(&mut hasher);
    std::process::id().hash(&mut hasher);
    std::thread::current().id().hash(&mut hasher);
    sequence.hash(&mut hasher);
    let low = hasher.finish();
    now_ms().hash(&mut hasher);
    sequence.hash(&mut hasher);
    let high = hasher.finish();
    format!("{high:016x}-{low:016x}")
}
