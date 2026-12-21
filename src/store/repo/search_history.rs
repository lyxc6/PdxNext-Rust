//! Persistent recent search queries per UI search scope.
//!
//! Each search box in the app writes accepted queries under a short stable
//! scope key (for example `library`, `mod_library`, `workshop`). Queries are
//! deduplicated per scope, ordered by recency, and capped so the table stays
//! tiny forever.

use super::super::{now_ms, Store};
use crate::contracts::AppResult;
use rusqlite::params;

/// SQL DDL for the `search_history` table and its recency index.
pub const SEARCH_HISTORY_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS search_history (
    scope        TEXT NOT NULL,
    query        TEXT NOT NULL,
    use_count    INTEGER NOT NULL DEFAULT 1,
    last_used_at INTEGER NOT NULL,
    PRIMARY KEY (scope, query)
);
CREATE INDEX IF NOT EXISTS ix_search_history_scope_recent
    ON search_history (scope, last_used_at DESC);
";

/// Maximum number of saved queries kept per scope.
pub const MAX_HISTORY_PER_SCOPE: usize = 50;

/// Maximum character length accepted for a saved search query.
const MAX_QUERY_CHARS: usize = 120;

/// Typed repository for per-scope search history.
#[derive(Clone)]
pub struct SearchHistoryRepo {
    store: Store,
}

impl SearchHistoryRepo {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }

    /// Record one submitted or accepted query under `scope`.
    ///
    /// Empty queries and excessively long strings are ignored silently.
    pub fn record(&self, scope: &str, query: &str) -> AppResult<()> {
        let scope = scope.trim();
        let query = query.trim();
        if scope.is_empty() || query.is_empty() {
            return Ok(());
        }
        if query.chars().count() > MAX_QUERY_CHARS {
            return Ok(());
        }
        let scope = scope.to_string();
        let query = query.to_string();
        self.store
            .write_tx(move |tx| {
                let now = now_ms();
                tx.execute(
                    "INSERT INTO search_history (scope, query, use_count, last_used_at)
                     VALUES (?1, ?2, 1, ?3)
                     ON CONFLICT(scope, query) DO UPDATE SET
                        use_count = use_count + 1,
                        last_used_at = excluded.last_used_at",
                    params![scope, query, now],
                )?;
                tx.execute(
                    "DELETE FROM search_history
                     WHERE scope = ?1
                       AND query NOT IN (
                           SELECT query FROM search_history
                           WHERE scope = ?1
                           ORDER BY last_used_at DESC
                           LIMIT ?2
                       )",
                    params![scope, MAX_HISTORY_PER_SCOPE as i64],
                )?;
                Ok(())
            })
    }

    /// List the most recently used queries for `scope`, newest first.
    pub fn list(&self, scope: &str, limit: usize) -> AppResult<Vec<String>> {
        let scope = scope.trim();
        if scope.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let scope = scope.to_string();
        self.store
            .read(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT query FROM search_history
                     WHERE scope = ?1
                     ORDER BY last_used_at DESC
                     LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![scope, limit as i64], |row| {
                    row.get::<_, String>(0)
                })?;
                let mut items = Vec::new();
                for row in rows {
                    items.push(row?);
                }
                Ok(items)
            })
    }

    /// Remove one query from `scope`.
    #[allow(dead_code)]
    pub fn remove(&self, scope: &str, query: &str) -> AppResult<()> {
        let scope = scope.trim().to_string();
        let query = query.trim().to_string();
        if scope.is_empty() || query.is_empty() {
            return Ok(());
        }
        self.store
            .write_tx(move |tx| {
                tx.execute(
                    "DELETE FROM search_history WHERE scope = ?1 AND query = ?2",
                    params![scope, query],
                )?;
                Ok(())
            })
    }

    /// Clear all saved queries under `scope`.
    #[allow(dead_code)]
    pub fn clear_scope(&self, scope: &str) -> AppResult<()> {
        let scope = scope.trim().to_string();
        if scope.is_empty() {
            return Ok(());
        }
        self.store
            .write_tx(move |tx| {
                tx.execute(
                    "DELETE FROM search_history WHERE scope = ?1",
                    params![scope],
                )?;
                Ok(())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn temp_store(label: &str) -> (std::path::PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!(
            "pdxnext-search-history-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::open(&dir).expect("open temp store");
        (dir, store)
    }

    #[test]
    fn records_deduplicates_orders_and_caps_per_scope() {
        let (dir, store) = temp_store("basic");
        let repo = store.repos().search_history.clone();

        repo.record("workshop", "  Kaiserreich ").unwrap();
        repo.record("workshop", "Road to 56").unwrap();
        repo.record("workshop", "").unwrap();
        repo.record("mod_library", "Better UI").unwrap();
        // Recording an existing query moves it back to the front.
        std::thread::sleep(std::time::Duration::from_millis(2));
        repo.record("workshop", "Kaiserreich").unwrap();

        let workshop = repo.list("workshop", 10).unwrap();
        assert_eq!(workshop, vec!["Kaiserreich", "Road to 56"]);
        assert_eq!(repo.list("mod_library", 10).unwrap(), vec!["Better UI"]);

        for i in 0..60 {
            repo.record("cap_test", &format!("q{i}")).unwrap();
        }
        assert_eq!(
            repo.list("cap_test", 100).unwrap().len(),
            MAX_HISTORY_PER_SCOPE
        );

        repo.remove("workshop", "Kaiserreich").unwrap();
        assert_eq!(repo.list("workshop", 10).unwrap(), vec!["Road to 56"]);
        repo.clear_scope("workshop").unwrap();
        assert!(repo.list("workshop", 10).unwrap().is_empty());

        drop(repo);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
