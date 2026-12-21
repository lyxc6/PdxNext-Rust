//! Unified application storage.
//!
//! One SQLite database per data root (`<data_root>/pdxnext.sqlite`) holds all
//! structured data owned by this application: preferences, window state,
//! playsets, persistent cache indexes, drafts and call history. JSON/JSONL
//! files are only migration inputs and backups.
//!
//! - Writes are serialized on a dedicated thread and use short
//!   `BEGIN IMMEDIATE` transactions, so the GUI and the MCP helper can share a
//!   data root safely across processes (WAL + busy timeout).
//! - `BoundedCache` is the in-memory hot layer.
//! - `migrate` imports the legacy JSON layout exactly once per domain.
//! - `watch` turns filesystem notifications into incremental scans.

pub mod cache;
pub mod error;
pub mod migrate;
pub mod official;
pub mod repo;
pub mod schema;
pub mod secret;
pub mod watch;

mod pool;

pub use cache::BoundedCache;
pub use error::StoreError;
pub use official::{
    OfficialDb, OfficialDbStatus, OfficialMissingMod, OfficialMod, OfficialPlaySet,
    OfficialPlaySetDlc, OfficialPlaySetMod, OfficialSnapshot,
};
pub use repo::{
    AchievementProgress, AchievementRepo, AchievementScope, CallRecord, CustomTheme,
    DocumentRepo, FileFingerprint, ImageReconcile, ImageRecord, ImageRepo, LaunchSession,
    McpKeyRecord, McpRepo, ModRepo, OfficialImport, OfficialImportOutcome, OfficialSnapshotRepo,
    ParseCacheKey, PlaySetHistoryEntry, PlaySetRepo, RestoreTask, SaveSelection, ScanRepo,
    ScanState, SearchHistoryRepo, SettingsRepo, StoreRepos, StoredOfficialSnapshot, StudioImport,
    StudioImportOutcome, StudioPreferences, StudioProject, StudioPublication, StudioRepo,
    StudioSnapshot, ThemeMode, ThemeRepo, UpdateCheck, UpdatePackage, UpdateRepo, UpdateTransfer,
    WorkshopItemRow, WorkshopRepo, normalize_color, normalize_token,
};
pub use secret::{manifest_key, redact_url};

use parking_lot::Mutex;
use pool::{open_connection, ReaderPool, Writer};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Database file name inside the data root.
pub const DB_FILE_NAME: &str = "pdxnext.sqlite";

/// Milliseconds since the Unix epoch (wall clock, for stored timestamps).
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

struct Inner {
    path: PathBuf,
    writer: Writer,
    readers: ReaderPool,
    _open_guard: Mutex<()>,
}

/// Handle to the unified database. Cheap to clone; all clones share one
/// writer thread and one reader pool.
#[derive(Clone)]
pub struct Store {
    inner: Arc<Inner>,
}

impl Store {
    /// Open (creating if needed) the database under `data_root`.
    pub fn open(data_root: impl AsRef<Path>) -> Result<Self, crate::contracts::AppError> {
        Self::open_path(data_root.as_ref().join(DB_FILE_NAME))
    }

    /// Open (creating if needed) a database at an explicit path.
    pub fn open_path(path: PathBuf) -> Result<Self, crate::contracts::AppError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| crate::contracts::AppError::path(parent, error))?;
        }

        // Another process may be migrating the same file. SQLite already waits
        // up to busy_timeout; a few extra attempts cover a slow first-time
        // migration without ever giving up on a transient lock.
        let mut retries = 0;
        let mut recovered = false;
        loop {
            match Self::try_open(path.clone()) {
                Ok(store) => return Ok(store),
                Err(error) if is_corruption(&error) && !recovered => {
                    recover_corrupt(&path)?;
                    recovered = true;
                }
                Err(error) if error.retryable() && retries < 3 => {
                    retries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
                Err(error) => return Err(error.into_app()),
            }
        }
    }

    fn try_open(path: PathBuf) -> Result<Self, StoreError> {
        let writer = Writer::spawn(path.clone())?;
        writer.submit(schema::migrate)?;
        let readers = ReaderPool::new(path.clone(), 4);
        Ok(Self {
            inner: Arc::new(Inner {
                path,
                writer,
                readers,
                _open_guard: Mutex::new(()),
            }),
        })
    }

    /// Database file path.
    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    /// Data root that contains the database.
    pub fn data_root(&self) -> &Path {
        self.inner.path.parent().unwrap_or(Path::new("."))
    }

    /// Run a read query on a pooled connection.
    pub fn read<T>(
        &self,
        body: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, crate::contracts::AppError> {
        self.inner.readers.with(body).map_err(Into::into)
    }

    /// Run a write job on the writer thread. The job owns its transaction
    /// boundary; prefer [`Store::write_tx`] for the common case.
    pub fn write<T>(
        &self,
        body: impl FnOnce(&mut Connection) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, crate::contracts::AppError>
    where
        T: Send + 'static,
    {
        self.inner.writer.submit(body).map_err(Into::into)
    }

    /// Run `body` inside one `BEGIN IMMEDIATE` transaction and commit on
    /// success. Any error rolls the whole transaction back.
    pub fn write_tx<T>(
        &self,
        body: impl FnOnce(&Transaction<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, crate::contracts::AppError>
    where
        T: Send + 'static,
    {
        self.write(move |connection| {
            let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let value = body(&transaction)?;
            transaction.commit()?;
            Ok(value)
        })
    }

    /// Typed repositories bound to this store.
    pub fn repos(&self) -> StoreRepos {
        StoreRepos::new(self.clone())
    }

    /// Re-key token-bearing manifest URLs already stored in plaintext.
    /// Idempotent; the schema migration runs the same logic.
    pub fn rekey_manifest_urls(&self) -> Result<usize, crate::contracts::AppError> {
        self.write(|connection| {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let rewritten = schema::rekey_manifest_urls(&transaction)?;
            transaction.commit()?;
            Ok(rewritten)
        })
    }

    /// Open a connection directly. Only for maintenance and tests; normal
    /// callers use [`Store::read`] / [`Store::write_tx`].
    pub fn raw_connection(&self) -> Result<Connection, crate::contracts::AppError> {
        open_connection(&self.inner.path).map_err(Into::into)
    }
}

fn is_corruption(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _))
            if code.code == rusqlite::ErrorCode::DatabaseCorrupt
                || code.code == rusqlite::ErrorCode::NotADatabase
    )
}

/// Move a corrupt database (and its WAL side files) aside, like the legacy
/// launcher did, so the application can still start with an empty store.
fn recover_corrupt(path: &Path) -> Result<(), crate::contracts::AppError> {
    if !path.exists() {
        return Ok(());
    }
    let suffix = format!(
        "corrupt-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0)
    );
    for suffix_kind in ["", "-wal", "-shm"] {
        let from = if suffix_kind.is_empty() {
            path.to_path_buf()
        } else {
            PathBuf::from(format!("{}{}", path.display(), suffix_kind))
        };
        if !from.exists() {
            continue;
        }
        let to = PathBuf::from(format!("{}.{}", from.display(), suffix));
        fs::rename(&from, &to)
            .map_err(|error| crate::contracts::AppError::path(&from, error))?;
    }
    Ok(())
}
