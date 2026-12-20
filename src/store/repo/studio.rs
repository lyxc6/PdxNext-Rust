//! Mod Studio projects: account/game/project binding, file fingerprints,
//! publication history, disk snapshot index and idempotent restore tasks.

use super::super::error::StoreError;
use super::super::{now_ms, Store};
use super::DocumentRepo;
use crate::contracts::AppResult;
use rusqlite::{params, OptionalExtension, Row, Transaction};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Sidecar written by the existing Mod Studio.
pub const STUDIO_SIDECAR: &str = ".pdxnext-studio.json";

/// Key of the studio preferences document in `app_state`.
pub const STUDIO_PREFERENCES_KEY: &str = "studio/preferences";

/// Maximum restore attempts before a task needs a manual retry.
pub const RESTORE_MAX_ATTEMPTS: i64 = 5;

/// Preferences owned by the studio/settings lines.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StudioPreferences {
    /// Custom snapshot/backup directory. `None` uses the app default.
    pub backup_dir: Option<PathBuf>,
    /// Automatically restore the newest snapshot on start. Off by default.
    pub auto_restore: bool,
}

/// A project bound to one account and one game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StudioProject {
    pub project_id: String,
    pub game_id: String,
    /// Stable account id (SteamID64 / Paradox user id), never a display name.
    pub account_id: String,
    pub project_path: String,
    pub name: String,
    pub workshop_id: Option<String>,
    pub published: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One file as hashed by the studio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFingerprint {
    pub relative_path: String,
    pub size: u64,
    pub mtime: i64,
    pub fingerprint: String,
}

/// Publication history row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StudioPublication {
    pub id: i64,
    pub project_id: String,
    pub workshop_id: Option<String>,
    pub action: String,
    pub status: String,
    pub payload: Option<String>,
    pub created_at: i64,
}

/// Disk snapshot index row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StudioSnapshot {
    pub id: i64,
    pub project_id: String,
    pub path: String,
    pub fingerprint: String,
    pub bytes: Option<i64>,
    pub created_at: i64,
    pub validated_at: Option<i64>,
}

/// Restore task row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreTask {
    pub id: i64,
    pub project_id: String,
    pub snapshot_id: i64,
    pub target_path: String,
    /// `pending`, `running`, `done`, `failed` or `cancelled`.
    pub state: String,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub idempotency_key: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub completed_at: Option<i64>,
}

/// Result of importing one legacy sidecar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StudioImportOutcome {
    Missing,
    Imported,
    Skipped,
}

/// Outcome plus the bound project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StudioImport {
    pub outcome: StudioImportOutcome,
    pub project: Option<StudioProject>,
}

/// Studio persistence.
#[derive(Clone)]
pub struct StudioRepo {
    store: Store,
    documents: DocumentRepo,
}

impl StudioRepo {
    pub(crate) fn new(store: Store) -> Self {
        Self {
            documents: DocumentRepo::new(store.clone()),
            store,
        }
    }

    /// Bind a project folder to an account, or update its display name.
    ///
    /// A folder already bound to another account returns an error; use
    /// [`StudioRepo::rebind_project`] for an explicit, compare-and-swap move.
    pub fn bind_project(
        &self,
        game_id: &str,
        account_id: &str,
        project_path: &Path,
        name: &str,
    ) -> AppResult<StudioProject> {
        let game_id = game_id.to_string();
        let account_id = account_id.to_string();
        let path = project_path.to_string_lossy().into_owned();
        let name = name.to_string();
        self.store.write_tx(move |transaction| {
            bind_in_tx(transaction, &game_id, &account_id, &path, &name)
        })
    }

    /// Explicitly move a binding to another account.
    ///
    /// `expected_account` is a compare-and-swap guard: if the project is bound
    /// to something else, nothing changes.
    pub fn rebind_project(
        &self,
        game_id: &str,
        project_path: &Path,
        expected_account: &str,
        new_account: &str,
    ) -> AppResult<StudioProject> {
        if new_account.trim().is_empty() {
            return Err(StoreError::Invalid("账号 id 不能为空".to_string()).into_app());
        }
        let game_id = game_id.to_string();
        let path = project_path.to_string_lossy().into_owned();
        let expected = expected_account.to_string();
        let new_account = new_account.to_string();
        self.store.write_tx(move |transaction| {
            let current: Option<String> = transaction
                .query_row(
                    "SELECT account_id FROM studio_projects WHERE game_id = ?1 AND project_path = ?2",
                    params![game_id, path],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(current) = current else {
                return Err(StoreError::Invalid(format!("项目未绑定: {path}")));
            };
            if current != expected {
                return Err(StoreError::Invalid(format!(
                    "项目已绑定到账号 {current}，拒绝按 {expected} 重绑"
                )));
            }
            transaction.execute(
                "UPDATE studio_projects SET account_id = ?1, updated_at = ?2
                 WHERE game_id = ?3 AND project_path = ?4 AND account_id = ?5",
                params![new_account, now_ms(), game_id, path, expected],
            )?;
            read_project_by_path(transaction, &game_id, &path)?
                .ok_or_else(|| StoreError::Invalid("重绑后项目不存在".to_string()))
        })
    }

    /// Project by id.
    pub fn project(&self, project_id: &str) -> AppResult<Option<StudioProject>> {
        let project_id = project_id.to_string();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT project_id, game_id, account_id, project_path, name,
                            workshop_id, published, created_at, updated_at
                     FROM studio_projects WHERE project_id = ?1",
                    params![project_id],
                    map_project,
                )
                .optional()?)
        })
    }

    /// Project bound to a folder.
    pub fn project_by_path(
        &self,
        game_id: &str,
        project_path: &Path,
    ) -> AppResult<Option<StudioProject>> {
        let game_id = game_id.to_string();
        let path = project_path.to_string_lossy().into_owned();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT project_id, game_id, account_id, project_path, name,
                            workshop_id, published, created_at, updated_at
                     FROM studio_projects WHERE game_id = ?1 AND project_path = ?2",
                    params![game_id, path],
                    map_project,
                )
                .optional()?)
        })
    }

    /// All projects of a game, newest first.
    pub fn projects(&self, game_id: &str) -> AppResult<Vec<StudioProject>> {
        let game_id = game_id.to_string();
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT project_id, game_id, account_id, project_path, name,
                        workshop_id, published, created_at, updated_at
                 FROM studio_projects WHERE game_id = ?1
                 ORDER BY updated_at DESC, project_id",
            )?;
            let rows = statement.query_map(params![game_id], map_project)?;
            let mut projects = Vec::new();
            for row in rows {
                projects.push(row?);
            }
            Ok(projects)
        })
    }

    /// Replace the fingerprint table for a project.
    pub fn record_files(&self, project_id: &str, files: &[FileFingerprint]) -> AppResult<()> {
        let project_id = project_id.to_string();
        let files = files.to_vec();
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "DELETE FROM studio_project_files WHERE project_id = ?1",
                params![project_id],
            )?;
            let mut statement = transaction.prepare(
                "INSERT INTO studio_project_files
                    (project_id, relative_path, size, mtime, fingerprint, scanned_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for file in &files {
                statement.execute(params![
                    project_id,
                    file.relative_path,
                    file.size as i64,
                    file.mtime,
                    file.fingerprint,
                    now
                ])?;
            }
            Ok(())
        })
    }

    /// Files whose size, mtime or hash differ from the stored fingerprint.
    pub fn changed_files(
        &self,
        project_id: &str,
        current: &[FileFingerprint],
    ) -> AppResult<Vec<FileFingerprint>> {
        let stored = self.files(project_id)?;
        let stored: HashMap<&str, &FileFingerprint> = stored
            .iter()
            .map(|file| (file.relative_path.as_str(), file))
            .collect();
        Ok(current
            .iter()
            .filter(|file| {
                stored
                    .get(file.relative_path.as_str())
                    .map(|known| {
                        known.size != file.size
                            || known.mtime != file.mtime
                            || known.fingerprint != file.fingerprint
                    })
                    .unwrap_or(true)
            })
            .cloned()
            .collect())
    }

    /// Stored fingerprints for a project.
    pub fn files(&self, project_id: &str) -> AppResult<Vec<FileFingerprint>> {
        let project_id = project_id.to_string();
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT relative_path, size, mtime, fingerprint
                 FROM studio_project_files WHERE project_id = ?1
                 ORDER BY relative_path",
            )?;
            let rows = statement.query_map(params![project_id], |row| {
                Ok(FileFingerprint {
                    relative_path: row.get(0)?,
                    size: row.get::<_, i64>(1)?.max(0) as u64,
                    mtime: row.get(2)?,
                    fingerprint: row.get(3)?,
                })
            })?;
            let mut files = Vec::new();
            for row in rows {
                files.push(row?);
            }
            Ok(files)
        })
    }

    /// Stable hash over the stored fingerprint table.
    pub fn project_fingerprint(&self, project_id: &str) -> AppResult<Option<String>> {
        let files = self.files(project_id)?;
        if files.is_empty() {
            return Ok(None);
        }
        let mut hasher = Sha256::new();
        for file in files {
            hasher.update(file.relative_path.as_bytes());
            hasher.update(b"\0");
            hasher.update(file.size.to_le_bytes());
            hasher.update(file.mtime.to_le_bytes());
            hasher.update(file.fingerprint.as_bytes());
            hasher.update(b"\n");
        }
        Ok(Some(crate::store::secret::to_hex(&hasher.finalize())))
    }

    /// Append publication history.
    pub fn record_publication(
        &self,
        project_id: &str,
        workshop_id: Option<&str>,
        action: &str,
        status: &str,
        payload: Option<&str>,
    ) -> AppResult<i64> {
        let project_id = project_id.to_string();
        let workshop_id = workshop_id.map(str::to_string);
        let action = action.to_string();
        let status = status.to_string();
        let payload = payload.map(str::to_string);
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO studio_publications
                    (project_id, workshop_id, action, status, payload, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![project_id, workshop_id, action, status, payload, now],
            )?;
            let id = transaction.last_insert_rowid();
            transaction.execute(
                "UPDATE studio_projects SET workshop_id = COALESCE(?1, workshop_id),
                    published = CASE WHEN ?2 = 'published' THEN 1 ELSE published END,
                    updated_at = ?3
                 WHERE project_id = ?4",
                params![workshop_id, status, now, project_id],
            )?;
            Ok(id)
        })
    }

    /// Publication history, newest first.
    pub fn publications(
        &self,
        project_id: &str,
        limit: usize,
    ) -> AppResult<Vec<StudioPublication>> {
        let project_id = project_id.to_string();
        let limit = limit.clamp(1, 1000) as i64;
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT id, project_id, workshop_id, action, status, payload, created_at
                 FROM studio_publications WHERE project_id = ?1
                 ORDER BY created_at DESC, id DESC LIMIT ?2",
            )?;
            let rows = statement.query_map(params![project_id, limit], |row| {
                Ok(StudioPublication {
                    id: row.get(0)?,
                    project_id: row.get(1)?,
                    workshop_id: row.get(2)?,
                    action: row.get(3)?,
                    status: row.get(4)?,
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

    /// Index a snapshot already written to disk.
    pub fn register_snapshot(
        &self,
        project_id: &str,
        path: &Path,
        fingerprint: &str,
        bytes: Option<i64>,
        validated: bool,
    ) -> AppResult<i64> {
        let project_id = project_id.to_string();
        let path = path.to_string_lossy().into_owned();
        let fingerprint = fingerprint.to_string();
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO studio_snapshots
                    (project_id, path, fingerprint, bytes, created_at, validated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    project_id,
                    path,
                    fingerprint,
                    bytes,
                    now,
                    if validated { Some(now) } else { None }
                ],
            )?;
            Ok(transaction.last_insert_rowid())
        })
    }

    /// Mark a snapshot as verified against its fingerprint.
    pub fn mark_snapshot_validated(&self, id: i64) -> AppResult<bool> {
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            let changed = transaction.execute(
                "UPDATE studio_snapshots SET validated_at = ?1
                 WHERE id = ?2 AND validated_at IS NULL",
                params![now, id],
            )?;
            Ok(changed > 0)
        })
    }

    /// Snapshots of a project, newest first.
    pub fn snapshots(&self, project_id: &str, limit: usize) -> AppResult<Vec<StudioSnapshot>> {
        let project_id = project_id.to_string();
        let limit = limit.clamp(1, 1000) as i64;
        self.snapshots_page(&project_id, 0, limit as usize)
    }

    /// One page of a project's snapshots, newest first. `offset` is the
    /// number of newer rows to skip.
    pub fn snapshots_page(
        &self,
        project_id: &str,
        offset: i64,
        limit: usize,
    ) -> AppResult<Vec<StudioSnapshot>> {
        let project_id = project_id.to_string();
        let limit = limit.clamp(1, 1000) as i64;
        let offset = offset.max(0);
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT id, project_id, path, fingerprint, bytes, created_at, validated_at
                 FROM studio_snapshots WHERE project_id = ?1
                 ORDER BY created_at DESC, id DESC LIMIT ?2 OFFSET ?3",
            )?;
            let rows = statement.query_map(params![project_id, limit, offset], |row| {
                Ok(StudioSnapshot {
                    id: row.get(0)?,
                    project_id: row.get(1)?,
                    path: row.get(2)?,
                    fingerprint: row.get(3)?,
                    bytes: row.get(4)?,
                    created_at: row.get(5)?,
                    validated_at: row.get(6)?,
                })
            })?;
            let mut snapshots = Vec::new();
            for row in rows {
                snapshots.push(row?);
            }
            Ok(snapshots)
        })
    }

    /// Snapshots across every project, newest first. Used by the recovery
    /// service to detect lost snapshot content without guessing project ids.
    pub fn all_snapshots(&self, limit: usize) -> AppResult<Vec<StudioSnapshot>> {
        self.all_snapshots_page(0, limit)
    }

    /// One page across every project's snapshots, newest first.
    pub fn all_snapshots_page(&self, offset: i64, limit: usize) -> AppResult<Vec<StudioSnapshot>> {
        let limit = limit.clamp(1, 1000) as i64;
        let offset = offset.max(0);
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT id, project_id, path, fingerprint, bytes, created_at, validated_at
                 FROM studio_snapshots
                 ORDER BY created_at DESC, id DESC LIMIT ?1 OFFSET ?2",
            )?;
            let rows = statement.query_map(params![limit, offset], |row| {
                Ok(StudioSnapshot {
                    id: row.get(0)?,
                    project_id: row.get(1)?,
                    path: row.get(2)?,
                    fingerprint: row.get(3)?,
                    bytes: row.get(4)?,
                    created_at: row.get(5)?,
                    validated_at: row.get(6)?,
                })
            })?;
            let mut snapshots = Vec::new();
            for row in rows {
                snapshots.push(row?);
            }
            Ok(snapshots)
        })
    }

    /// Read one snapshot row by id without relying on a bounded list.
    pub fn snapshot_by_id(&self, id: i64) -> AppResult<Option<StudioSnapshot>> {
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT id, project_id, path, fingerprint, bytes, created_at, validated_at
                     FROM studio_snapshots WHERE id = ?1",
                    params![id],
                    |row| {
                        Ok(StudioSnapshot {
                            id: row.get(0)?,
                            project_id: row.get(1)?,
                            path: row.get(2)?,
                            fingerprint: row.get(3)?,
                            bytes: row.get(4)?,
                            created_at: row.get(5)?,
                            validated_at: row.get(6)?,
                        })
                    },
                )
                .optional()?)
        })
    }

    /// Enqueue a restore, or return the existing task for the same
    /// idempotency key. The key must not describe a different target.
    pub fn enqueue_restore(
        &self,
        project_id: &str,
        snapshot_id: i64,
        target_path: &Path,
        idempotency_key: &str,
    ) -> AppResult<RestoreTask> {
        if idempotency_key.trim().is_empty() {
            return Err(StoreError::Invalid("幂等键不能为空".to_string()).into_app());
        }
        let project_id = project_id.to_string();
        let target_path = target_path.to_string_lossy().into_owned();
        let idempotency_key = idempotency_key.to_string();
        self.store.write_tx(move |transaction| {
            if let Some(existing) = read_restore_by_key(transaction, &idempotency_key)? {
                if existing.project_id != project_id
                    || existing.snapshot_id != snapshot_id
                    || existing.target_path != target_path
                {
                    return Err(StoreError::Invalid(
                        "幂等键已用于不同的恢复目标".to_string(),
                    ));
                }
                return Ok(existing);
            }
            let now = now_ms();
            transaction.execute(
                "INSERT INTO studio_restore_tasks
                    (project_id, snapshot_id, target_path, state, attempts, last_error,
                     idempotency_key, created_at, updated_at, completed_at)
                 VALUES (?1, ?2, ?3, 'pending', 0, NULL, ?4, ?5, ?5, NULL)",
                params![project_id, snapshot_id, target_path, idempotency_key, now],
            )?;
            read_restore(transaction, transaction.last_insert_rowid())?
                .ok_or_else(|| StoreError::Invalid("恢复任务写入失败".to_string()))
        })
    }

    /// Atomically claim a pending or failed task for one attempt.
    pub fn claim_restore(&self, id: i64) -> AppResult<bool> {
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            let changed = transaction.execute(
                "UPDATE studio_restore_tasks
                 SET state = 'running', attempts = attempts + 1, updated_at = ?1
                 WHERE id = ?2 AND state IN ('pending', 'failed') AND attempts < ?3",
                params![now, id, RESTORE_MAX_ATTEMPTS],
            )?;
            Ok(changed > 0)
        })
    }

    /// Finish a running task. A failed task stays retryable until the limit.
    pub fn finish_restore(&self, id: i64, ok: bool, error: Option<&str>) -> AppResult<bool> {
        let error = error.map(str::to_string);
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            let changed = transaction.execute(
                "UPDATE studio_restore_tasks
                 SET state = CASE WHEN ?1 THEN 'done' ELSE 'failed' END,
                     last_error = ?2,
                     completed_at = CASE WHEN ?1 THEN ?3 ELSE NULL END,
                     updated_at = ?3
                 WHERE id = ?4 AND state = 'running'",
                params![i64::from(ok), error, now, id],
            )?;
            Ok(changed > 0)
        })
    }

    /// Put a failed task back in the queue.
    pub fn retry_restore(&self, id: i64) -> AppResult<bool> {
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            let changed = transaction.execute(
                "UPDATE studio_restore_tasks SET state = 'pending', updated_at = ?1
                 WHERE id = ?2 AND state = 'failed' AND attempts < ?3",
                params![now, id, RESTORE_MAX_ATTEMPTS],
            )?;
            Ok(changed > 0)
        })
    }

    /// Tasks ready to run (pending or retryable failed), oldest first.
    pub fn pending_restores(&self, limit: usize) -> AppResult<Vec<RestoreTask>> {
        let limit = limit.clamp(1, 1000) as i64;
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT id, project_id, snapshot_id, target_path, state, attempts,
                        last_error, idempotency_key, created_at, updated_at, completed_at
                 FROM studio_restore_tasks
                 WHERE state IN ('pending', 'failed') AND attempts < ?1
                 ORDER BY created_at, id LIMIT ?2",
            )?;
            let rows = statement.query_map(params![RESTORE_MAX_ATTEMPTS, limit], map_restore)?;
            let mut tasks = Vec::new();
            for row in rows {
                tasks.push(row?);
            }
            Ok(tasks)
        })
    }

    /// Read one restore task.
    pub fn restore_task(&self, id: i64) -> AppResult<Option<RestoreTask>> {
        self.store
            .read(move |connection| read_restore(connection, id))
    }

    /// Studio preferences (auto-restore is off by default).
    pub fn preferences(&self) -> AppResult<StudioPreferences> {
        Ok(self
            .documents
            .get(STUDIO_PREFERENCES_KEY)?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default())
    }

    /// Replace studio preferences.
    pub fn set_preferences(&self, preferences: &StudioPreferences) -> AppResult<()> {
        let json = serde_json::to_string(preferences)
            .map_err(|error| StoreError::Json(error).into_app())?;
        self.documents.put(STUDIO_PREFERENCES_KEY, &json)
    }

    /// Import `.pdxnext-studio.json` once per content hash.
    pub fn import_sidecar(
        &self,
        game_id: &str,
        account_id: &str,
        project_path: &Path,
        name: &str,
    ) -> AppResult<StudioImport> {
        let sidecar = project_path.join(STUDIO_SIDECAR);
        let bytes = match fs::read(&sidecar) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(StudioImport {
                    outcome: StudioImportOutcome::Missing,
                    project: self.project_by_path(game_id, project_path)?,
                })
            }
            Err(error) => return Err(crate::contracts::AppError::path(&sidecar, error)),
        };
        let sha256 = crate::store::secret::to_hex(&Sha256::digest(&bytes));
        let source = sidecar.to_string_lossy().into_owned();

        let previous: Option<(String, Option<String>)> = self.store.read({
            let source = source.clone();
            move |connection| {
                Ok(connection
                    .query_row(
                        "SELECT status, sha256 FROM studio_migrations WHERE source_path = ?1",
                        params![source],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?)
            }
        })?;
        if let Some((status, seen)) = previous {
            if status == "done" && seen.as_deref() == Some(sha256.as_str()) {
                return Ok(StudioImport {
                    outcome: StudioImportOutcome::Skipped,
                    project: self.project_by_path(game_id, project_path)?,
                });
            }
        }

        let value: serde_json::Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => {
                self.record_sidecar_failure(&source, &sha256, &error.to_string())?;
                return Err(StoreError::Invalid(format!("sidecar 解析失败: {error}")).into_app());
            }
        };
        // Keep a copy of the legacy JSON next to the project before the
        // database becomes the only reader. The original file is not touched.
        let backup = project_path.join(format!(
            ".pdxnext-studio.json.imported-{}",
            &sha256[..12.min(sha256.len())]
        ));
        if !backup.is_file() {
            fs::copy(&sidecar, &backup)
                .map_err(|error| crate::contracts::AppError::path(&backup, error))?;
        }
        let workshop_id = value
            .get("workshop_id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        let published = value
            .get("published")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let sidecar_json =
            serde_json::to_string(&value).map_err(|error| StoreError::Json(error).into_app())?;

        let game_id = game_id.to_string();
        let account_id = account_id.to_string();
        let path = project_path.to_string_lossy().into_owned();
        let name = name.to_string();
        let project = self.store.write_tx(move |transaction| {
            let project = bind_in_tx(transaction, &game_id, &account_id, &path, &name)?;
            transaction.execute(
                "UPDATE studio_projects SET
                    workshop_id = COALESCE(?1, workshop_id),
                    published = ?2,
                    sidecar_json = ?3,
                    updated_at = ?4
                 WHERE project_id = ?5",
                params![
                    workshop_id,
                    i64::from(published),
                    sidecar_json,
                    now_ms(),
                    project.project_id
                ],
            )?;
            transaction.execute(
                "INSERT INTO studio_migrations (source_path, sha256, status, message, imported_at)
                 VALUES (?1, ?2, 'done', NULL, ?3)
                 ON CONFLICT(source_path) DO UPDATE SET
                    sha256 = excluded.sha256, status = 'done',
                    message = NULL, imported_at = excluded.imported_at",
                params![source, sha256, now_ms()],
            )?;
            read_project(transaction, &project.project_id)?
                .ok_or_else(|| StoreError::Invalid("导入后项目不存在".to_string()))
        })?;

        Ok(StudioImport {
            outcome: StudioImportOutcome::Imported,
            project: Some(project),
        })
    }

    fn record_sidecar_failure(&self, source: &str, sha256: &str, message: &str) -> AppResult<()> {
        let source = source.to_string();
        let sha256 = sha256.to_string();
        let message = message.to_string();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO studio_migrations (source_path, sha256, status, message, imported_at)
                 VALUES (?1, ?2, 'failed', ?3, ?4)
                 ON CONFLICT(source_path) DO UPDATE SET
                    sha256 = excluded.sha256, status = 'failed',
                    message = excluded.message, imported_at = excluded.imported_at",
                params![source, sha256, message, now_ms()],
            )?;
            Ok(())
        })
    }
}

fn bind_in_tx(
    transaction: &Transaction<'_>,
    game_id: &str,
    account_id: &str,
    path: &str,
    name: &str,
) -> Result<StudioProject, StoreError> {
    if account_id.trim().is_empty() {
        return Err(StoreError::Invalid("账号 id 不能为空".to_string()));
    }
    if let Some(existing) = read_project_by_path(transaction, game_id, path)? {
        if existing.account_id != account_id {
            return Err(StoreError::Invalid(format!(
                "项目 {path} 已绑定到账号 {}，拒绝绑定到 {account_id}",
                existing.account_id
            )));
        }
        transaction.execute(
            "UPDATE studio_projects SET name = ?1, updated_at = ?2 WHERE project_id = ?3",
            params![name, now_ms(), existing.project_id],
        )?;
        return Ok(StudioProject {
            name: name.to_string(),
            updated_at: now_ms(),
            ..existing
        });
    }

    let now = now_ms();
    let project_id = new_project_id();
    transaction.execute(
        "INSERT INTO studio_projects
            (project_id, game_id, account_id, project_path, name, workshop_id,
             published, sidecar_json, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, NULL, 0, NULL, ?6, ?6)",
        params![project_id, game_id, account_id, path, name, now],
    )?;
    read_project(transaction, &project_id)?
        .ok_or_else(|| StoreError::Invalid("项目写入后不存在".to_string()))
}

fn read_project(
    connection: &rusqlite::Connection,
    project_id: &str,
) -> Result<Option<StudioProject>, StoreError> {
    Ok(connection
        .query_row(
            "SELECT project_id, game_id, account_id, project_path, name,
                    workshop_id, published, created_at, updated_at
             FROM studio_projects WHERE project_id = ?1",
            params![project_id],
            map_project,
        )
        .optional()?)
}

fn read_project_by_path(
    connection: &rusqlite::Connection,
    game_id: &str,
    path: &str,
) -> Result<Option<StudioProject>, StoreError> {
    Ok(connection
        .query_row(
            "SELECT project_id, game_id, account_id, project_path, name,
                    workshop_id, published, created_at, updated_at
             FROM studio_projects WHERE game_id = ?1 AND project_path = ?2",
            params![game_id, path],
            map_project,
        )
        .optional()?)
}

fn map_project(row: &Row<'_>) -> rusqlite::Result<StudioProject> {
    Ok(StudioProject {
        project_id: row.get(0)?,
        game_id: row.get(1)?,
        account_id: row.get(2)?,
        project_path: row.get(3)?,
        name: row.get(4)?,
        workshop_id: row.get(5)?,
        published: row.get::<_, i64>(6)? != 0,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

fn read_restore(
    connection: &rusqlite::Connection,
    id: i64,
) -> Result<Option<RestoreTask>, StoreError> {
    Ok(connection
        .query_row(
            "SELECT id, project_id, snapshot_id, target_path, state, attempts,
                    last_error, idempotency_key, created_at, updated_at, completed_at
             FROM studio_restore_tasks WHERE id = ?1",
            params![id],
            map_restore,
        )
        .optional()?)
}

fn read_restore_by_key(
    connection: &rusqlite::Connection,
    key: &str,
) -> Result<Option<RestoreTask>, StoreError> {
    Ok(connection
        .query_row(
            "SELECT id, project_id, snapshot_id, target_path, state, attempts,
                    last_error, idempotency_key, created_at, updated_at, completed_at
             FROM studio_restore_tasks WHERE idempotency_key = ?1",
            params![key],
            map_restore,
        )
        .optional()?)
}

fn map_restore(row: &Row<'_>) -> rusqlite::Result<RestoreTask> {
    Ok(RestoreTask {
        id: row.get(0)?,
        project_id: row.get(1)?,
        snapshot_id: row.get(2)?,
        target_path: row.get(3)?,
        state: row.get(4)?,
        attempts: row.get(5)?,
        last_error: row.get(6)?,
        idempotency_key: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
        completed_at: row.get(10)?,
    })
}

fn new_project_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("sp-{:x}-{:x}-{sequence:x}", now_ms(), std::process::id())
}
