//! Persistent, rebuildable index of Mod files and script definitions used by
//! local crash analysis.
//!
//! The index is derived data. The whole `IndexedGame` payload is stored once
//! per game for atomic round-trips, while the normalized `crash_index_files`
//! table supports reverse lookup by relative path or fingerprint without
//! deserializing every Mod. A missing, corrupt or older payload is simply
//! ignored and rebuilt by the caller.

use super::super::error::StoreError;
use super::super::{now_ms, Store};
use crate::contracts::AppResult;
use crate::crash::model::IndexedGame;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Schema objects for schema version 9. Main-line registration runs this once
/// inside the migration transaction; every statement is idempotent.
pub const CRASH_INDEX_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS crash_index_games (
    game_id         TEXT PRIMARY KEY,
    config_revision TEXT NOT NULL,
    built_at        TEXT NOT NULL DEFAULT '',
    index_digest    TEXT NOT NULL,
    payload_json    TEXT NOT NULL,
    updated_at      INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS crash_index_files (
    game_id       TEXT NOT NULL,
    mod_id        TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    archive       INTEGER NOT NULL DEFAULT 0,
    size          INTEGER NOT NULL DEFAULT 0,
    mtime         INTEGER,
    fingerprint   TEXT NOT NULL,
    PRIMARY KEY (game_id, mod_id, relative_path)
);
CREATE INDEX IF NOT EXISTS ix_crash_index_files_path
    ON crash_index_files (game_id, relative_path);
CREATE INDEX IF NOT EXISTS ix_crash_index_files_fingerprint
    ON crash_index_files (game_id, fingerprint);
";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashIndexFileLocation {
    pub game_id: String,
    pub mod_id: String,
    pub relative_path: String,
    pub archive: bool,
    pub size: u64,
    pub mtime: Option<i64>,
    pub fingerprint: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashIndexStats {
    pub game_id: String,
    pub config_revision: String,
    pub index_digest: String,
    pub updated_at: i64,
    pub mods: usize,
    pub enabled_mods: usize,
    pub files: usize,
    pub archive_files: usize,
    pub diagnostics: usize,
}

#[derive(Clone)]
pub struct CrashIndexRepo {
    store: Store,
}

impl CrashIndexRepo {
    /// Bind to an existing shared store. Tables are created on first use.
    pub fn new(store: Store) -> Self {
        Self { store }
    }

    /// Create this repository's tables and indexes if they do not exist.
    ///
    /// This is an additive CREATE TABLE IF NOT EXISTS batch in one immediate
    /// transaction. It does not alter the shared schema version.
    pub fn ensure_schema(&self) -> AppResult<()> {
        self.store.write_tx(|transaction| {
            transaction.execute_batch(CRASH_INDEX_SCHEMA_SQL)?;
            Ok(())
        })
    }

    /// The store this repository is bound to.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Load the last saved index for one game. Corrupt or missing payloads are
    /// treated as absent so callers rebuild instead of failing the page.
    pub fn load(&self, game_id: &str) -> AppResult<Option<IndexedGame>> {
        let game_id = game_id.to_string();
        let json: Option<String> = self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT payload_json FROM crash_index_games WHERE game_id = ?1",
                    params![game_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()?)
        })?;
        Ok(json.and_then(|text| serde_json::from_str::<IndexedGame>(&text).ok()))
    }

    /// Load only when the stored configuration revision still matches.
    pub fn load_fresh(&self, game_id: &str, config_revision: &str) -> AppResult<Option<IndexedGame>> {
        let game_id = game_id.to_string();
        let wanted = config_revision.to_string();
        let json: Option<String> = self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT payload_json FROM crash_index_games
                     WHERE game_id = ?1 AND config_revision = ?2",
                    params![game_id, wanted],
                    |row| row.get::<_, String>(0),
                )
                .optional()?)
        })?;
        Ok(json.and_then(|text| serde_json::from_str::<IndexedGame>(&text).ok()))
    }

    /// Save one game's index and replace its reverse-lookup rows atomically.
    pub fn save(&self, index: &IndexedGame) -> AppResult<()> {
        self.ensure_schema()?;
        if index.game_id.trim().is_empty() {
            return Err(StoreError::Invalid("索引缺少游戏标识".to_string()).into_app());
        }
        let payload = serde_json::to_string(index).map_err(|error| {
            StoreError::Invalid(format!("索引无法序列化: {error}")).into_app()
        })?;
        let digest = payload_digest(index);
        let index = index.clone();
        let updated = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO crash_index_games
                    (game_id, config_revision, built_at, index_digest, payload_json, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(game_id) DO UPDATE SET
                    config_revision = excluded.config_revision,
                    built_at = excluded.built_at,
                    index_digest = excluded.index_digest,
                    payload_json = excluded.payload_json,
                    updated_at = excluded.updated_at",
                params![
                    index.game_id,
                    index.config_revision,
                    index.built_at,
                    digest,
                    payload,
                    updated
                ],
            )?;
            transaction.execute(
                "DELETE FROM crash_index_files WHERE game_id = ?1",
                params![index.game_id],
            )?;
            let mut statement = transaction.prepare(
                "INSERT INTO crash_index_files
                    (game_id, mod_id, relative_path, archive, size, mtime, fingerprint)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for item in &index.mods {
                for file in &item.files {
                    statement.execute(params![
                        index.game_id,
                        item.mod_id,
                        file.relative_path,
                        if file.archive { 1i64 } else { 0 },
                        file.size as i64,
                        file.mtime,
                        file.fingerprint
                    ])?;
                }
            }
            Ok(())
        })
    }

    /// Remove one game's index; missing rows succeed.
    pub fn remove(&self, game_id: &str) -> AppResult<bool> {
        self.ensure_schema()?;
        let game_id = game_id.to_string();
        self.store.write_tx(move |transaction| {
            let files = transaction.execute(
                "DELETE FROM crash_index_files WHERE game_id = ?1",
                params![game_id],
            )?;
            let games = transaction.execute(
                "DELETE FROM crash_index_games WHERE game_id = ?1",
                params![game_id],
            )?;
            Ok(files > 0 || games > 0)
        })
    }

    /// Reverse lookup: which Mods own this relative path in the saved index.
    pub fn find_file(
        &self,
        game_id: &str,
        relative_path: &str,
    ) -> AppResult<Vec<CrashIndexFileLocation>> {
        let game_id = game_id.to_string();
        let normalized = relative_path
            .trim()
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_ascii_lowercase();
        if normalized.is_empty() {
            return Ok(Vec::new());
        }
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT game_id, mod_id, relative_path, archive, size, mtime, fingerprint
                 FROM crash_index_files
                 WHERE game_id = ?1 AND relative_path COLLATE NOCASE = ?2
                 ORDER BY mod_id, relative_path",
            )?;
            let rows = statement.query_map(params![game_id, normalized], map_location)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Reverse lookup by content fingerprint (for duplicate-file detection).
    pub fn find_by_fingerprint(
        &self,
        game_id: &str,
        fingerprint: &str,
    ) -> AppResult<Vec<CrashIndexFileLocation>> {
        let game_id = game_id.to_string();
        let fingerprint = fingerprint.to_string();
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT game_id, mod_id, relative_path, archive, size, mtime, fingerprint
                 FROM crash_index_files
                 WHERE game_id = ?1 AND fingerprint = ?2
                 ORDER BY mod_id, relative_path",
            )?;
            let rows = statement.query_map(params![game_id, fingerprint], map_location)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Lightweight metadata without loading the payload JSON.
    pub fn stats(&self, game_id: &str) -> AppResult<Option<CrashIndexStats>> {
        let game_id = game_id.to_string();
        self.store.read(move |connection| {
            let meta = connection
                .query_row(
                    "SELECT config_revision, index_digest, updated_at, payload_json
                     FROM crash_index_games WHERE game_id = ?1",
                    params![game_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, i64>(2)?,
                            row.get::<_, String>(3)?,
                        ))
                    },
                )
                .optional()?;
            let Some((config_revision, index_digest, updated_at, payload)) = meta else {
                return Ok(None);
            };
            let parsed: Option<IndexedGame> = serde_json::from_str(&payload).ok();
            let (mods, enabled_mods, files, archive_files, diagnostics) = match parsed {
                Some(index) => {
                    let files: usize = index.mods.iter().map(|item| item.files.len()).sum();
                    let archives: usize = index
                        .mods
                        .iter()
                        .flat_map(|item| item.files.iter())
                        .filter(|file| file.archive)
                        .count();
                    (
                        index.mods.len(),
                        index.mods.iter().filter(|item| item.enabled).count(),
                        files,
                        archives,
                        index.diagnostics.len(),
                    )
                }
                None => (0, 0, 0, 0, 0),
            };
            Ok(Some(CrashIndexStats {
                game_id,
                config_revision,
                index_digest,
                updated_at,
                mods,
                enabled_mods,
                files,
                archive_files,
                diagnostics,
            }))
        })
    }

    /// Saved game ids ordered for deterministic tests and cleanup.
    pub fn list_games(&self) -> AppResult<Vec<String>> {
        self.store.read(|connection| {
            let mut statement =
                connection.prepare("SELECT game_id FROM crash_index_games ORDER BY game_id")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }
}

fn map_location(row: &rusqlite::Row<'_>) -> Result<CrashIndexFileLocation, rusqlite::Error> {
    Ok(CrashIndexFileLocation {
        game_id: row.get(0)?,
        mod_id: row.get(1)?,
        relative_path: row.get(2)?,
        archive: row.get::<_, i64>(3)? != 0,
        size: row.get::<_, i64>(4)?.max(0) as u64,
        mtime: row.get(5)?,
        fingerprint: row.get(6)?,
    })
}

/// SHA-256 over the serialized payload; stored beside it for cheap freshness
/// checks without comparing whole documents.
fn payload_digest(index: &IndexedGame) -> String {
    let json = serde_json::to_string(index).unwrap_or_default();
    format!("{:x}", Sha256::digest(json.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::ModSource;
    use crate::crash::model::{
        Definition, FindingSeverity, IndexedFile, IndexedMod, ModIssue, ModIssueKind,
    };
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(label: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pdxnext-crash-index-repo-{label}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn sample_index(game_id: &str, revision: &str) -> IndexedGame {
        IndexedGame {
            game_id: game_id.to_string(),
            config_revision: revision.to_string(),
            built_at: String::new(),
            roots: vec!["c:\\users\\tester\\mod".to_string()],
            mods: vec![IndexedMod {
                mod_id: "mod/alpha.mod".to_string(),
                name: "Alpha".to_string(),
                source: ModSource::Local,
                enabled: true,
                order: 0,
                dir_path: Some(PathBuf::from("C:/mods/alpha")),
                archive_path: None,
                supported_version: "1.21.*".to_string(),
                dependencies: Vec::new(),
                replace_paths: vec!["common/landed_titles".to_string()],
                workshop_id: None,
                files: vec![IndexedFile {
                    relative_path: "common/scripted_effects/alpha.txt".to_string(),
                    size: 12,
                    mtime: Some(7),
                    fingerprint: "v1:12:7:abc".to_string(),
                    archive: false,
                    definitions: vec![Definition {
                        database: "common/scripted_effects".to_string(),
                        key: "alpha_effect".to_string(),
                        kind: "scripted_effect".to_string(),
                        line: 3,
                    }],
                }],
                diagnostics: vec![ModIssue {
                    kind: ModIssueKind::VersionMismatch,
                    severity: FindingSeverity::Info,
                    mod_ids: vec!["mod/alpha.mod".to_string()],
                    path: None,
                    line: None,
                    summary: "版本提示".to_string(),
                    evidence: Vec::new(),
                }],
            }],
            diagnostics: Vec::new(),
        }
    }

    #[test]
    fn save_and_load_round_trip_per_game() {
        let root = temp_root("roundtrip");
        let store = Store::open(&root).unwrap();
        let repo = CrashIndexRepo::new(store);
        let index = sample_index("ck3", "rev-1");
        repo.save(&index).unwrap();
        assert_eq!(repo.load("ck3").unwrap(), Some(index.clone()));
        assert_eq!(repo.load("victoria3").unwrap(), None);
        assert_eq!(repo.list_games().unwrap(), vec!["ck3".to_string()]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn load_fresh_rejects_a_changed_configuration() {
        let root = temp_root("fresh");
        let store = Store::open(&root).unwrap();
        let repo = CrashIndexRepo::new(store);
        repo.save(&sample_index("ck3", "rev-1")).unwrap();
        assert!(repo.load_fresh("ck3", "rev-1").unwrap().is_some());
        assert!(repo.load_fresh("ck3", "rev-2").unwrap().is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reverse_lookup_is_case_insensitive_and_parameterized() {
        let root = temp_root("lookup");
        let store = Store::open(&root).unwrap();
        let repo = CrashIndexRepo::new(store);
        repo.save(&sample_index("ck3", "rev-1")).unwrap();
        let found = repo
            .find_file("ck3", "Common\\Scripted_Effects\\alpha.TXT")
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].mod_id, "mod/alpha.mod");
        assert_eq!(found[0].size, 12);
        assert_eq!(found[0].mtime, Some(7));
        assert!(!found[0].archive);
        let by_hash = repo.find_by_fingerprint("ck3", "v1:12:7:abc").unwrap();
        assert_eq!(by_hash.len(), 1);
        assert!(repo
            .find_file("ck3", "common/'; DROP TABLE crash_index_files; --")
            .unwrap()
            .is_empty());
        assert!(repo.find_file("victoria3", "common/scripted_effects/alpha.txt").unwrap().is_empty());
        assert!(repo.find_file("ck3", "   ").unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_deletes_payload_and_lookup_rows() {
        let root = temp_root("remove");
        let store = Store::open(&root).unwrap();
        let repo = CrashIndexRepo::new(store);
        repo.save(&sample_index("ck3", "rev-1")).unwrap();
        assert!(repo.remove("ck3").unwrap());
        assert!(!repo.remove("ck3").unwrap());
        assert_eq!(repo.load("ck3").unwrap(), None);
        assert!(repo
            .find_file("ck3", "common/scripted_effects/alpha.txt")
            .unwrap()
            .is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_payload_is_reported_as_absent() {
        let root = temp_root("corrupt");
        let store = Store::open(&root).unwrap();
        let repo = CrashIndexRepo::new(store.clone());
        repo.ensure_schema().unwrap();
        store
            .write_tx(|transaction| {
                transaction.execute(
                    "INSERT INTO crash_index_games
                        (game_id, config_revision, built_at, index_digest, payload_json, updated_at)
                     VALUES ('ck3', 'rev', '', 'digest', '{not json', 1)",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        assert_eq!(repo.load("ck3").unwrap(), None);
        let stats = repo.stats("ck3").unwrap().unwrap();
        assert_eq!(stats.mods, 0);
        assert_eq!(stats.files, 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stats_are_computed_and_missing_rows_are_none() {
        let root = temp_root("stats");
        let store = Store::open(&root).unwrap();
        let repo = CrashIndexRepo::new(store);
        assert_eq!(repo.stats("ck3").unwrap(), None);
        repo.save(&sample_index("ck3", "rev-1")).unwrap();
        let stats = repo.stats("ck3").unwrap().unwrap();
        assert_eq!(stats.mods, 1);
        assert_eq!(stats.enabled_mods, 1);
        assert_eq!(stats.files, 1);
        assert_eq!(stats.archive_files, 0);
        assert_eq!(stats.config_revision, "rev-1");
        assert!(!stats.index_digest.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ensure_schema_is_idempotent_and_save_replaces_rows() {
        let root = temp_root("schema");
        let store = Store::open(&root).unwrap();
        let repo = CrashIndexRepo::new(store);
        repo.ensure_schema().unwrap();
        repo.ensure_schema().unwrap();
        repo.save(&sample_index("ck3", "rev-1")).unwrap();
        let mut second = sample_index("ck3", "rev-2");
        second.mods[0].files.push(IndexedFile {
            relative_path: "common/landed_titles/beta.txt".to_string(),
            size: 4,
            mtime: None,
            fingerprint: "v1:4:0:def".to_string(),
            archive: true,
            definitions: Vec::new(),
        });
        repo.save(&second).unwrap();
        let stats = repo.stats("ck3").unwrap().unwrap();
        assert_eq!(stats.files, 2);
        assert_eq!(stats.archive_files, 1);
        assert_eq!(stats.config_revision, "rev-2");
        assert_eq!(repo.find_file("ck3", "common/landed_titles/beta.txt").unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
