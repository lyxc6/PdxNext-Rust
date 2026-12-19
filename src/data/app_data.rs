//! Process-wide access to the unified application store.
//!
//! The GUI and the MCP helper both open the same SQLite database under one
//! data root. Within a process every caller shares one [`Store`] (one writer
//! thread, one reader pool); across processes SQLite's WAL and busy timeout
//! serialize writes.
//!
//! [`shared_store`] also runs the one-time legacy JSON import. It returns only
//! after every domain transaction has committed, so callers may consume
//! migrated state as soon as it returns. Failed domains keep their source
//! files and are retried on the next call/process start.

use crate::contracts::AppResult;
use crate::store::{migrate, Store, StoreRepos};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static STORES: OnceLock<Mutex<HashMap<PathBuf, Store>>> = OnceLock::new();

fn registry() -> &'static Mutex<HashMap<PathBuf, Store>> {
    STORES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn normalize(data_root: &Path) -> PathBuf {
    data_root
        .canonicalize()
        .unwrap_or_else(|_| data_root.to_path_buf())
}

/// Open the store for `data_root` once per process and import legacy JSON.
///
/// Readiness signal: a returned handle means the schema exists and every
/// import transaction that could run has committed. Per-domain status is
/// available through [`store_ready`] or [`migrate::migration_records`].
pub fn shared_store(data_root: &Path) -> AppResult<Store> {
    let key = normalize(data_root);
    if let Some(store) = registry().lock().get(&key).cloned() {
        return Ok(store);
    }
    let store = Store::open(&key)?;
    // Import failures never abort startup: they are recorded in
    // `migration_log`, the source files stay untouched and the next run
    // retries them.
    let _ = migrate::migrate_legacy_json(&store, &key);
    let mut guard = registry().lock();
    Ok(guard.entry(key).or_insert(store).clone())
}

/// Typed repositories for the shared store.
pub fn shared_repos(data_root: &Path) -> AppResult<StoreRepos> {
    Ok(shared_store(data_root)?.repos())
}

/// Whether a legacy domain finished importing (`None` when it was never seen).
///
/// This is the ready signal for consumers of migrated one-shot data: only
/// consume when the domain is `done` (or `skipped` because an identical source
/// was already imported).
pub fn store_ready(data_root: &Path, domain: &str) -> AppResult<Option<bool>> {
    let store = shared_store(data_root)?;
    let records = migrate::migration_records(&store)?;
    Ok(records
        .iter()
        .find(|record| record.domain == domain)
        .map(|record| record.status == "done" || record.status == "skipped"))
}

/// A store handle plus its repository bundle.
#[derive(Clone)]
pub struct AppData {
    root: PathBuf,
    store: Store,
    repos: StoreRepos,
}

impl AppData {
    /// Open the shared store for `data_root` and run the legacy import.
    pub fn open(data_root: impl AsRef<Path>) -> AppResult<Self> {
        let root = data_root.as_ref().to_path_buf();
        let store = shared_store(&root)?;
        let repos = store.repos();
        Ok(Self { root, store, repos })
    }

    /// Data root this handle belongs to.
    pub fn data_root(&self) -> &Path {
        &self.root
    }

    /// The shared database handle.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Typed repositories bound to the shared handle.
    pub fn repos(&self) -> &StoreRepos {
        &self.repos
    }
}
