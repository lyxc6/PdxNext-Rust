//! Independent persistence for deterministic crash troubleshooting.
//!
//! This repository owns only its `crash_troubleshoot_*` tables; it does not
//! change the shared schema version or the `StoreRepos` struct. Callers create
//! it with `CrashTroubleshootRepo::new(store)` and call [`Self::ensure_schema`]
//! before use. All reads and writes go through the store's reader pool and
//! single writer thread.
//!
//! Run snapshots are immutable evidence. Troubleshooting sessions are saved
//! with optimistic revision checks, and each recorded trial is append-only in
//! the same transaction as the session JSON.

use super::super::error::StoreError;
use super::super::{now_ms, Store};
use crate::contracts::AppResult;
use crate::crash::snapshot::RunSnapshot;
use crate::crash::troubleshoot::{TrialRecord, TroubleshootSession};
use rusqlite::{params, OptionalExtension};
use std::collections::{BTreeMap, BTreeSet};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS crash_troubleshoot_runs (
    game_id        TEXT NOT NULL,
    run_id         TEXT NOT NULL,
    captured_at    TEXT NOT NULL,
    launch_id      TEXT NOT NULL,
    payload_json   TEXT NOT NULL,
    stored_at      INTEGER NOT NULL,
    PRIMARY KEY (game_id, run_id),
    UNIQUE (game_id, launch_id)
);

CREATE INDEX IF NOT EXISTS ix_crash_troubleshoot_runs_game
    ON crash_troubleshoot_runs (game_id, captured_at DESC, run_id DESC);

CREATE TABLE IF NOT EXISTS crash_troubleshoot_sessions (
    session_id     TEXT PRIMARY KEY,
    game_id        TEXT NOT NULL,
    status         TEXT NOT NULL,
    updated_at     TEXT NOT NULL,
    revision       INTEGER NOT NULL DEFAULT 1 CHECK (revision >= 1),
    payload_json   TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS ix_crash_troubleshoot_sessions_game
    ON crash_troubleshoot_sessions (game_id, updated_at DESC, session_id DESC);

CREATE TABLE IF NOT EXISTS crash_troubleshoot_trials (
    session_id     TEXT NOT NULL,
    sequence       INTEGER NOT NULL CHECK (sequence > 0),
    verdict        TEXT NOT NULL,
    trial_kind     TEXT NOT NULL,
    run_id         TEXT,
    recorded_at    INTEGER NOT NULL,
    payload_json   TEXT NOT NULL,
    PRIMARY KEY (session_id, sequence),
    FOREIGN KEY (session_id) REFERENCES crash_troubleshoot_sessions (session_id)
        ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS ix_crash_troubleshoot_trials_session
    ON crash_troubleshoot_trials (session_id, sequence);
"#;

/// A stored session plus its optimistic revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredTroubleshootSession {
    pub revision: u64,
    pub session: TroubleshootSession,
}

/// Persistence for run snapshots and troubleshooting sessions.
#[derive(Clone)]
pub struct CrashTroubleshootRepo {
    store: Store,
}

impl CrashTroubleshootRepo {
    /// Bind to an existing shared store. Call [`Self::ensure_schema`] once on
    /// the repository obtained for a data root before other methods.
    pub fn new(store: Store) -> Self {
        Self { store }
    }

    /// The store this repository is bound to.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Create this repository's tables and indexes if they do not exist.
    ///
    /// This is a local, additive `CREATE TABLE IF NOT EXISTS` batch in one
    /// immediate transaction. It does not alter `SCHEMA_VERSION` or any other
    /// repository's tables.
    pub fn ensure_schema(&self) -> AppResult<()> {
        self.store.write_tx(|transaction| {
            transaction.execute_batch(SCHEMA)?;
            Ok(())
        })
    }

    /// Insert an immutable run snapshot. Repeating the exact same insertion is
    /// idempotent; reusing a run id or launch id with different content is a
    /// conflict instead of an overwrite.
    pub fn save_run(&self, run: &RunSnapshot) -> AppResult<()> {
        validate_run(run)?;
        let game_id = normalized(&run.game_id);
        let run_id = run.id.clone();
        let launch_id = run.evidence.launch_id.trim().to_string();
        let captured_at = run.captured_at.clone();
        let json = serde_json::to_string(run)
            .map_err(|error| StoreError::Invalid(format!("运行快照无法序列化: {error}")).into_app())?;
        self.store.write_tx(move |transaction| {
            transaction.execute_batch(SCHEMA)?;
            let same_id: Option<(String, String)> = transaction
                .query_row(
                    "SELECT game_id, payload_json FROM crash_troubleshoot_runs
                     WHERE run_id = ?1",
                    params![run_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if let Some((stored_game, stored_json)) = same_id {
                if stored_game != game_id || stored_json != json {
                    return Err(StoreError::Invalid(format!(
                        "运行快照 {} 已存在且内容不同，拒绝覆盖",
                        run_id
                    )));
                }
                return Ok(());
            }
            let same_launch: Option<(String, String, String)> = transaction
                .query_row(
                    "SELECT game_id, run_id, payload_json FROM crash_troubleshoot_runs
                     WHERE game_id = ?1 AND launch_id = ?2",
                    params![game_id, launch_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            if let Some((_, stored_id, stored_json)) = same_launch {
                if stored_json != json {
                    return Err(StoreError::Invalid(format!(
                        "启动 {} 已关联另一份不同的运行快照 {}，拒绝伪造多个结果",
                        launch_id, stored_id
                    )));
                }
                return Ok(());
            }
            transaction.execute(
                "INSERT INTO crash_troubleshoot_runs
                    (game_id, run_id, captured_at, launch_id, payload_json, stored_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![game_id, run_id, captured_at, launch_id, json, now_ms()],
            )?;
            Ok(())
        })
    }

    /// Read one run by its game and run id.
    pub fn get_run(&self, game_id: &str, run_id: &str) -> AppResult<Option<RunSnapshot>> {
        let game_id = normalized(game_id);
        let run_id = run_id.to_string();
        self.store.read(move |connection| {
            let row: Option<(String, String)> = connection
                .query_row(
                    "SELECT game_id, payload_json FROM crash_troubleshoot_runs
                     WHERE game_id = ?1 AND run_id = ?2",
                    params![game_id, run_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            decode_run_row(row)
        })
    }

    /// Recent runs for one game, newest observation first.
    ///
    /// `limit` is clamped to 1..=1000. A corrupt row is an error rather than a
    /// silently missing baseline.
    pub fn list_runs(&self, game_id: &str, limit: usize) -> AppResult<Vec<RunSnapshot>> {
        let game_id = normalized(game_id);
        let limit = limit.clamp(1, 1000) as i64;
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT game_id, payload_json FROM crash_troubleshoot_runs
                 WHERE game_id = ?1
                 ORDER BY captured_at DESC, run_id DESC LIMIT ?2",
            )?;
            let rows = statement.query_map(params![game_id, limit], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut runs = Vec::new();
            for row in rows {
                let row = row?;
                if let Some(run) = decode_run_row(Some(row))? {
                    runs.push(run);
                }
            }
            Ok(runs)
        })
    }

    /// Create a new session. Fails if the session id already exists, including
    /// a retry after a crash; callers can use [`Self::get_session`] to recover.
    pub fn create_session(&self, session: &TroubleshootSession) -> AppResult<u64> {
        validate_session(session)?;
        ensure_no_trial_payload_mismatch(session, &[])?;
        let session = session.clone();
        let json = serde_json::to_string(&session)
            .map_err(|error| StoreError::Invalid(format!("排障会话无法序列化: {error}")).into_app())?;
        let session_id = session.id.clone();
        let game_id = normalized(&session.game_id);
        let status = status_key(session.status);
        let updated_at = session.updated_at.clone();
        self.store.write_tx(move |transaction| {
            transaction.execute_batch(SCHEMA)?;
            let exists: Option<i64> = transaction
                .query_row(
                    "SELECT revision FROM crash_troubleshoot_sessions WHERE session_id = ?1",
                    params![session_id],
                    |row| row.get(0),
                )
                .optional()?;
            if exists.is_some() {
                return Err(StoreError::Invalid(format!(
                    "排障会话 {} 已存在，拒绝新建覆盖",
                    session_id
                )));
            }
            transaction.execute(
                "INSERT INTO crash_troubleshoot_sessions
                    (session_id, game_id, status, updated_at, revision, payload_json)
                 VALUES (?1, ?2, ?3, ?4, 1, ?5)",
                params![session_id, game_id, status, updated_at, json],
            )?;
            sync_trials(transaction, &session)?;
            Ok(1)
        })
    }

    /// Save a session only if its stored revision is still `expected_revision`.
    ///
    /// Returns the next revision. Recorded trial history is reconciled with
    /// the append-only trials table atomically; a previously stored trial can
    /// never be rewritten or removed through a session save.
    pub fn save_session(
        &self,
        session: &TroubleshootSession,
        expected_revision: u64,
    ) -> AppResult<u64> {
        validate_session(session)?;
        if expected_revision == 0 {
            return Err(StoreError::Invalid("会话修订号必须大于 0".to_string()).into_app());
        }
        let session = session.clone();
        let json = serde_json::to_string(&session)
            .map_err(|error| StoreError::Invalid(format!("排障会话无法序列化: {error}")).into_app())?;
        let session_id = session.id.clone();
        let status = status_key(session.status);
        let updated_at = session.updated_at.clone();
        self.store.write_tx(move |transaction| {
            transaction.execute_batch(SCHEMA)?;
            let current: Option<i64> = transaction
                .query_row(
                    "SELECT revision FROM crash_troubleshoot_sessions WHERE session_id = ?1",
                    params![session_id],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(current) = current else {
                return Err(StoreError::Invalid(format!(
                    "排障会话 {} 不存在",
                    session_id
                )));
            };
            if current as u64 != expected_revision {
                return Err(StoreError::Invalid(format!(
                    "排障会话 {} 已被并发修改（expected {}, actual {}），拒绝覆盖",
                    session_id, expected_revision, current
                )));
            }
            let stored_trials = load_trial_payloads(transaction, &session_id)?;
            ensure_no_trial_payload_mismatch(&session, &stored_trials)?;
            let next = current
                .checked_add(1)
                .ok_or_else(|| StoreError::Invalid("会话修订号溢出".to_string()))?;
            let changed = transaction.execute(
                "UPDATE crash_troubleshoot_sessions
                 SET status = ?1, updated_at = ?2, revision = ?3, payload_json = ?4
                 WHERE session_id = ?5 AND revision = ?6",
                params![status, updated_at, next, json, session_id, current],
            )?;
            if changed != 1 {
                return Err(StoreError::Invalid(format!(
                    "排障会话 {} 更新时发生并发修改",
                    session_id
                )));
            }
            sync_trials(transaction, &session)?;
            Ok(next as u64)
        })
    }

    /// Record one trial result by saving the whole session with its updated
    /// history. The trial sequence must be new; a retry with the same sequence
    /// and different content is rejected.
    pub fn record_trial(
        &self,
        session: &TroubleshootSession,
        expected_revision: u64,
        trial: &TrialRecord,
    ) -> AppResult<u64> {
        if trial.sequence == 0 {
            return Err(StoreError::Invalid("试验序号必须大于 0".to_string()).into_app());
        }
        let matching = session
            .history
            .iter()
            .filter(|entry| entry.sequence == trial.sequence)
            .collect::<Vec<_>>();
        if matching.len() != 1 || *matching[0] != *trial {
            return Err(StoreError::Invalid(
                "试验记录必须与会话历史中的同序号记录完全一致".to_string(),
            )
            .into_app());
        }
        self.save_session(session, expected_revision)
    }

    /// Read a session together with its current revision.
    pub fn get_session(&self, session_id: &str) -> AppResult<Option<StoredTroubleshootSession>> {
        let session_id = session_id.to_string();
        self.store.read(move |connection| {
            let row = connection
                .query_row(
                    "SELECT game_id, revision, payload_json
                     FROM crash_troubleshoot_sessions WHERE session_id = ?1",
                    params![session_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()?;
            let Some((stored_game, revision, json)) = row else {
                return Ok(None);
            };
            let session: TroubleshootSession = serde_json::from_str(&json).map_err(|error| {
                StoreError::Invalid(format!("排障会话 {session_id} 无法解析: {error}"))
            })?;
            if normalized(&session.game_id) != stored_game || revision <= 0 {
                return Err(StoreError::Invalid(format!(
                    "排障会话 {session_id} 的内容与索引列不一致"
                )));
            }
            let recorded = load_trial_payloads(connection, &session_id)?;
            ensure_no_trial_payload_mismatch(&session, &recorded)?;
            Ok(Some(StoredTroubleshootSession {
                revision: revision as u64,
                session,
            }))
        })
    }

    /// Sessions for one game, most recently updated first.
    pub fn list_sessions(
        &self,
        game_id: &str,
        limit: usize,
    ) -> AppResult<Vec<StoredTroubleshootSession>> {
        let game_id = normalized(game_id);
        let limit = limit.clamp(1, 1000) as i64;
        let ids: Vec<String> = self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT session_id FROM crash_troubleshoot_sessions
                 WHERE game_id = ?1
                 ORDER BY updated_at DESC, session_id DESC LIMIT ?2",
            )?;
            let rows = statement.query_map(params![game_id, limit], |row| row.get(0))?;
            let mut ids = Vec::new();
            for row in rows {
                ids.push(row?);
            }
            Ok(ids)
        })?;
        let mut sessions = Vec::new();
        for id in ids {
            if let Some(found) = self.get_session(&id)? {
                sessions.push(found);
            }
        }
        Ok(sessions)
    }

    /// Trial records for a session, oldest sequence first.
    pub fn list_trials(&self, session_id: &str) -> AppResult<Vec<TrialRecord>> {
        let session_id = session_id.to_string();
        self.store.read(move |connection| {
            let payloads = load_trial_payloads(connection, &session_id)?;
            decode_trials(payloads)
        })
    }

    /// Delete a session and its append-only trial log. Run snapshots are kept
    /// because they are independent observed evidence and may be a baseline for
    /// another session.
    pub fn delete_session(&self, session_id: &str) -> AppResult<bool> {
        let session_id = session_id.to_string();
        self.store.write_tx(move |transaction| {
            transaction.execute_batch(SCHEMA)?;
            transaction.execute(
                "DELETE FROM crash_troubleshoot_trials WHERE session_id = ?1",
                params![session_id],
            )?;
            let removed = transaction.execute(
                "DELETE FROM crash_troubleshoot_sessions WHERE session_id = ?1",
                params![session_id],
            )?;
            Ok(removed > 0)
        })
    }
}

fn normalized(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

fn status_key(status: crate::crash::troubleshoot::SessionStatus) -> &'static str {
    use crate::crash::troubleshoot::SessionStatus;
    match status {
        SessionStatus::Ready => "ready",
        SessionStatus::AwaitingResult => "awaiting_result",
        SessionStatus::Paused => "paused",
        SessionStatus::NeedsReview => "needs_review",
        SessionStatus::Completed => "completed",
        SessionStatus::Aborted => "aborted",
        SessionStatus::Restored => "restored",
    }
}

fn trial_kind_key(kind: crate::crash::troubleshoot::TrialKind) -> &'static str {
    use crate::crash::troubleshoot::TrialKind;
    match kind {
        TrialKind::Reproduce => "reproduce",
        TrialKind::Bisect => "bisect",
        TrialKind::Combination => "combination",
        TrialKind::Stability => "stability",
    }
}

fn verdict_key(verdict: crate::crash::troubleshoot::TrialVerdict) -> &'static str {
    use crate::crash::troubleshoot::TrialVerdict;
    match verdict {
        TrialVerdict::Normal => "normal",
        TrialVerdict::StillCrashes => "still_crashes",
        TrialVerdict::Inconclusive => "inconclusive",
    }
}

fn validate_run(run: &RunSnapshot) -> AppResult<()> {
    if run.id.trim().is_empty()
        || run.game_id.trim().is_empty()
        || run.evidence.launch_id.trim().is_empty()
        || run.captured_at.trim().is_empty()
    {
        return Err(StoreError::Invalid(
            "运行快照缺少 run/game/launch/captured 标识".to_string(),
        )
        .into_app());
    }
    if run.id != run_id_for(run) {
        return Err(StoreError::Invalid(format!(
            "运行快照 {} 的 id 与 game/launch 不匹配",
            run.id
        ))
        .into_app());
    }
    Ok(())
}

fn run_id_for(run: &RunSnapshot) -> String {
    crate::crash::snapshot::run_snapshot_id(&run.game_id, &run.evidence.launch_id)
}

fn validate_session(session: &TroubleshootSession) -> AppResult<()> {
    if session.id.trim().is_empty()
        || session.game_id.trim().is_empty()
        || session.source_playset_id.trim().is_empty()
    {
        return Err(StoreError::Invalid(
            "排障会话缺少 session/game/source_playset 标识".to_string(),
        )
        .into_app());
    }
    if session.copy_playset_id.as_deref() == Some(session.source_playset_id.as_str()) {
        return Err(StoreError::Invalid(
            "排障会话副本不能与原播放集相同".to_string(),
        )
        .into_app());
    }
    let mut sequences = BTreeSet::new();
    for trial in &session.history {
        if trial.sequence == 0 || !sequences.insert(trial.sequence) {
            return Err(StoreError::Invalid(
                "排障会话历史包含重复或零序号的试验".to_string(),
            )
            .into_app());
        }
        if trial.playset_id.trim().is_empty() {
            return Err(StoreError::Invalid(
                "试验记录缺少排障副本播放集标识".to_string(),
            )
            .into_app());
        }
    }
    if let Some(plan) = &session.pending_trial {
        if plan.sequence == 0 || sequences.contains(&plan.sequence) {
            return Err(StoreError::Invalid(
                "待执行试验序号与已完成历史冲突".to_string(),
            )
            .into_app());
        }
    }
    Ok(())
}

fn decode_run_row(row: Option<(String, String)>) -> Result<Option<RunSnapshot>, StoreError> {
    let Some((stored_game, json)) = row else {
        return Ok(None);
    };
    let run: RunSnapshot = serde_json::from_str(&json)
        .map_err(|error| StoreError::Invalid(format!("运行快照无法解析: {error}")))?;
    if normalized(&run.game_id) != stored_game {
        return Err(StoreError::Invalid(
            "运行快照的 game_id 与索引列不一致".to_string(),
        ));
    }
    Ok(Some(run))
}

fn load_trial_payloads(
    connection: &rusqlite::Connection,
    session_id: &str,
) -> Result<Vec<(i64, String)>, StoreError> {
    let mut statement = connection.prepare(
        "SELECT sequence, payload_json FROM crash_troubleshoot_trials
         WHERE session_id = ?1 ORDER BY sequence",
    )?;
    let rows = statement.query_map(params![session_id], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut output = Vec::new();
    for row in rows {
        output.push(row?);
    }
    Ok(output)
}

fn decode_trials(payloads: Vec<(i64, String)>) -> Result<Vec<TrialRecord>, StoreError> {
    let mut output = Vec::with_capacity(payloads.len());
    for (sequence, json) in payloads {
        let trial: TrialRecord = serde_json::from_str(&json)
            .map_err(|error| StoreError::Invalid(format!("试验记录 {sequence} 无法解析: {error}")))?;
        if trial.sequence as i64 != sequence {
            return Err(StoreError::Invalid(format!(
                "试验记录序号 {sequence} 与载荷不一致"
            )));
        }
        output.push(trial);
    }
    Ok(output)
}

fn ensure_no_trial_payload_mismatch(
    session: &TroubleshootSession,
    stored: &[(i64, String)],
) -> Result<(), StoreError> {
    let stored_map: BTreeMap<i64, &str> = stored
        .iter()
        .map(|(sequence, json)| (*sequence, json.as_str()))
        .collect();
    let history_map: BTreeMap<i64, &TrialRecord> = session
        .history
        .iter()
        .map(|trial| (trial.sequence as i64, trial))
        .collect();
    for (sequence, stored_json) in &stored_map {
        let Some(current) = history_map.get(sequence) else {
            return Err(StoreError::Invalid(format!(
                "已记录的试验 {sequence} 不能从会话历史中移除"
            )));
        };
        let current_json = serde_json::to_string(*current).map_err(|error| {
            StoreError::Invalid(format!("试验 {sequence} 序列化失败: {error}"))
        })?;
        if current_json.as_str() != *stored_json {
            return Err(StoreError::Invalid(format!(
                "已记录的试验 {sequence} 是不可变历史，拒绝改写"
            )));
        }
    }
    Ok(())
}

fn sync_trials(
    transaction: &rusqlite::Transaction<'_>,
    session: &TroubleshootSession,
) -> Result<(), StoreError> {
    let existing = load_trial_payloads(transaction, &session.id)?;
    let existing: BTreeSet<i64> = existing.into_iter().map(|(sequence, _)| sequence).collect();
    let now = now_ms();
    for trial in &session.history {
        let sequence = trial.sequence as i64;
        if existing.contains(&sequence) {
            continue;
        }
        let payload = serde_json::to_string(trial)?;
        transaction.execute(
            "INSERT INTO crash_troubleshoot_trials
                (session_id, sequence, verdict, trial_kind, run_id, recorded_at, payload_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                session.id,
                sequence,
                verdict_key(trial.verdict),
                trial_kind_key(trial.kind),
                trial.run_id,
                now,
                payload
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crash::snapshot::{capture_run_snapshot_at, RunEvidence};
    use crate::crash::troubleshoot::*;
    use crate::contracts::{GameInstallation, ModEntry};
    use crate::games;
    use crate::playsets::PlaySetService;
    use crate::mods;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(1);

    struct Temp(PathBuf);
    impl Temp {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "pdxnext-ct-repo-{label}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn game(root: &std::path::Path) -> GameInstallation {
        let support = games::known_support("hoi4");
        let user = root.join("user");
        fs::create_dir_all(user.join("mod")).unwrap();
        GameInstallation {
            id: "hoi4".into(),
            raw_game_id: "hoi4".into(),
            display_name: "HOI4".into(),
            version: "1.17".into(),
            raw_version: "1.17".into(),
            install_root: root.join("install"),
            launcher_settings_path: root.join("install/launcher-settings.json"),
            user_data_dir: user.clone(),
            exe_path: root.join("install/game.exe"),
            exe_args: Vec::new(),
            format_version: "0".into(),
            support,
            capabilities: crate::contracts::Capabilities::for_game("hoi4", support),
            app_id: None,
            theme_file: None,
            dlc_path: root.join("install"),
            mod_path: user.join("mod"),
            discovery_source: "fixture".into(),
            missing: false,
        }
    }

    fn fixture(root: &std::path::Path) -> (Store, GameInstallation, PlaySetService, crate::contracts::PlaySet, Vec<ModEntry>) {
        let g = game(root);
        for (stem, name, deps, body) in [
            ("root", "Root", "", "root"),
            ("addon", "Root Addon", "dependencies={ \"Root\" }", "addon"),
            ("other", "Other", "", "other"),
        ] {
            let dir = g.mod_path.join(stem);
            fs::create_dir_all(dir.join("common")).unwrap();
            fs::write(dir.join("common/a.txt"), body).unwrap();
            fs::write(
                g.mod_path.join(format!("{stem}.mod")),
                format!("name=\"{name}\"\nversion=\"1\"\n{deps}\npath=\"mod/{stem}\"\n"),
            )
            .unwrap();
        }
        let rows = mods::scan_mods(&g, &[]).unwrap();
        let store = Store::open(root.join("data")).unwrap();
        let service = PlaySetService::from_store(root.join("data"), store.clone());
        let source = service.create("hoi4", "Original").unwrap();
        let ids: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
        let source = service.add_mods(&source.id, &ids).unwrap();
        (store, g, service, source, rows)
    }

    fn evidence(id: &str, exit: i32, crash: bool) -> RunEvidence {
        RunEvidence {
            launch_id: id.into(),
            pid: Some(55),
            started_at: "2026-06-01T00:00:00Z".into(),
            ended_at: Some("2026-06-01T00:01:00Z".into()),
            exit_code: Some(exit),
            exit_observed: true,
            crash_bundle_observed: crash,
            crash_bundle: crash.then(|| "crashes/latest".into()),
            source: "fixture_os".into(),
        }
    }

    #[test]
    fn runs_are_immutable_idempotent_and_reopen_across_store_handles() {
        let temp = Temp::new("runs");
        let (store, g, service, source, rows) = fixture(&temp.0);
        let repo = CrashTroubleshootRepo::new(store.clone());
        repo.ensure_schema().unwrap();
        repo.ensure_schema().unwrap();
        let run = capture_run_snapshot_at(
            &g,
            &source,
            &rows,
            evidence("launch-1", 0, false),
            "2026-06-01T00:01:01Z".into(),
        )
        .unwrap();
        repo.save_run(&run).unwrap();
        repo.save_run(&run).unwrap();
        let reopened = Store::open(temp.0.join("data")).unwrap();
        let reopened_repo = CrashTroubleshootRepo::new(reopened);
        reopened_repo.ensure_schema().unwrap();
        assert_eq!(reopened_repo.get_run("hoi4", &run.id).unwrap(), Some(run.clone()));
        assert_eq!(reopened_repo.list_runs("HOI4", 10).unwrap(), vec![run.clone()]);
        let mut changed = run.clone();
        changed.game_version = "9".into();
        let error = reopened_repo.save_run(&changed).unwrap_err();
        assert!(error.message.contains("拒绝覆盖"));
        // Existing data unrelated to troubleshooting is intact.
        assert_eq!(service.list_for_game("hoi4").unwrap(), vec![source]);
    }

    #[test]
    fn session_history_is_append_only_and_optimistic_revision_rejects_stale_writer() {
        let temp = Temp::new("session");
        let (store, g, service, source, rows) = fixture(&temp.0);
        let repo = CrashTroubleshootRepo::new(store.clone());
        repo.ensure_schema().unwrap();
        let base = capture_run_snapshot_at(
            &g,
            &source,
            &rows,
            evidence("base-launch", 0, false),
            "2026-06-01T00:01:01Z".into(),
        )
        .unwrap();
        repo.save_run(&base).unwrap();
        let copy = copy_playset_for_troubleshooting(
            CopyAuthorization::UserRequested,
            &source.id,
            &service,
        )
        .unwrap();
        let TroubleshootCopy::Created { copy, .. } = copy else {
            panic!("copy");
        };
        let session = begin_session(
            &g,
            &service,
            &rows,
            &source,
            &copy,
            &[base],
            "2026-06-01T00:02:00Z".into(),
        )
        .unwrap();
        let revision = repo.create_session(&session).unwrap();
        assert_eq!(revision, 1);
        let mut first_writer = session.clone();
        let mut stale = session.clone();
        let plan = first_writer.pending_trial.clone().unwrap();
        let trial = TrialRecord {
            sequence: plan.sequence,
            kind: plan.kind,
            enabled_groups: plan.enabled_groups.clone(),
            enabled_mod_ids: plan.enabled_mod_ids.clone(),
            playset_id: copy.id.clone(),
            run_id: None,
            verdict: TrialVerdict::StillCrashes,
            evidence: evidence("trial", 255, false),
            diff: None,
            notes: Vec::new(),
        };
        first_writer.history.push(trial.clone());
        first_writer.pending_trial = None;
        let next = repo.record_trial(&first_writer, revision, &trial).unwrap();
        assert_eq!(next, 2);
        stale.history.clear();
        let error = repo.save_session(&stale, revision).unwrap_err();
        assert!(error.message.contains("并发修改"));
        let loaded = repo.get_session(&session.id).unwrap().unwrap();
        assert_eq!(loaded.revision, 2);
        assert_eq!(loaded.session.history, vec![trial.clone()]);

        // Rewriting/removing an existing trial is refused even with the latest
        // revision.
        let mut rewrite = loaded.session.clone();
        rewrite.history[0].verdict = TrialVerdict::Normal;
        let error = repo.save_session(&rewrite, loaded.revision).unwrap_err();
        assert!(error.message.contains("不可变历史"));
        let mut removal = loaded.session.clone();
        removal.history.clear();
        let error = repo.save_session(&removal, loaded.revision).unwrap_err();
        assert!(error.message.contains("不能从会话历史中移除"));
    }
}
