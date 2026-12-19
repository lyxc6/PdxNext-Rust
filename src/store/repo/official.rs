//! Persisted official-launcher snapshots.
//!
//! A missing, locked or empty official database must never erase what we
//! already know: only a `Ready` snapshot replaces the stored payload.

use super::super::official::{OfficialDbStatus, OfficialSnapshot};
use super::super::{now_ms, Store};
use crate::contracts::AppResult;
use rusqlite::{params, OptionalExtension};

/// One stored snapshot row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredOfficialSnapshot {
    pub game_id: String,
    pub status: OfficialDbStatus,
    pub fingerprint: Option<String>,
    pub captured_at: i64,
    pub payload: Option<String>,
    pub last_ready_at: Option<i64>,
}

impl StoredOfficialSnapshot {
    /// Parse the last ready snapshot, if any.
    pub fn snapshot(&self) -> Option<OfficialSnapshot> {
        self.payload
            .as_ref()
            .and_then(|payload| serde_json::from_str(payload).ok())
    }
}

/// Snapshot cache for official databases.
#[derive(Clone)]
pub struct OfficialSnapshotRepo {
    store: Store,
}

impl OfficialSnapshotRepo {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }

    /// Save a snapshot. Non-ready statuses update only `status`/`captured_at`.
    pub fn save(&self, snapshot: &OfficialSnapshot) -> AppResult<()> {
        let ready = snapshot.status.is_ready();
        let status = snapshot.status.as_str().to_string();
        let fingerprint = ready.then(|| snapshot.fingerprint.clone());
        let payload = if ready {
            Some(serde_json::to_string(snapshot).unwrap_or_default())
        } else {
            None
        };
        let captured_at = snapshot.captured_at;
        let game_id = snapshot.game_id.clone();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO official_snapshots
                    (game_id, status, fingerprint, captured_at, payload, last_ready_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(game_id) DO UPDATE SET
                    status = excluded.status,
                    captured_at = excluded.captured_at,
                    fingerprint = CASE WHEN excluded.status = 'ready'
                        THEN excluded.fingerprint ELSE official_snapshots.fingerprint END,
                    payload = CASE WHEN excluded.status = 'ready'
                        THEN excluded.payload ELSE official_snapshots.payload END,
                    last_ready_at = CASE WHEN excluded.status = 'ready'
                        THEN excluded.captured_at ELSE official_snapshots.last_ready_at END",
                params![
                    game_id,
                    status,
                    fingerprint,
                    captured_at,
                    payload,
                    ready.then_some(captured_at)
                ],
            )?;
            Ok(())
        })
    }

    /// Row for one game (status plus the last ready payload).
    pub fn latest(&self, game_id: &str) -> AppResult<Option<StoredOfficialSnapshot>> {
        let game_id = game_id.to_string();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT game_id, status, fingerprint, captured_at, payload, last_ready_at
                     FROM official_snapshots WHERE game_id = ?1",
                    params![game_id],
                    |row| {
                        Ok(StoredOfficialSnapshot {
                            game_id: row.get(0)?,
                            status: OfficialDbStatus::from_str(&row.get::<_, String>(1)?),
                            fingerprint: row.get(2)?,
                            captured_at: row.get::<_, Option<i64>>(3)?.unwrap_or(0),
                            payload: row.get(4)?,
                            last_ready_at: row.get(5)?,
                        })
                    },
                )
                .optional()?)
        })
    }

    /// Last ready snapshot for a game, if one was ever captured.
    pub fn snapshot(&self, game_id: &str) -> AppResult<Option<OfficialSnapshot>> {
        Ok(self.latest(game_id)?.and_then(|row| row.snapshot()))
    }

    /// Status currently stored for a game.
    pub fn status(&self, game_id: &str) -> AppResult<OfficialDbStatus> {
        Ok(self
            .latest(game_id)?
            .map(|row| row.status)
            .unwrap_or(OfficialDbStatus::Missing))
    }

    /// Timestamp used by callers that need the same clock.
    pub fn now() -> i64 {
        now_ms()
    }
}
