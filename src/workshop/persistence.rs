//! Bridge from the workshop cache directory to the unified SQLite store.
//!
//! Workshop code receives a cache directory, not a `Store` handle, because
//! the pages and the Steam host keep their existing signatures. This module
//! resolves the data root that owns the cache and keeps a very small number of
//! open stores so background work does not reopen the database per request.

use crate::contracts::AppResult;
use crate::store::Store;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The data root that owns `cache_root`.
///
/// The canonical workshop cache is `<data_root>/workshop-cache`. A few older
/// call sites pass the data root itself (or `<data_root>/cache`), so existing
/// markers are checked before falling back to the given directory.
pub(crate) fn data_root_for(cache_root: &Path) -> PathBuf {
    if cache_root.file_name().and_then(|name| name.to_str()) == Some("workshop-cache") {
        if let Some(parent) = cache_root.parent() {
            return parent.to_path_buf();
        }
    }
    let mut candidate = cache_root.to_path_buf();
    for _ in 0..3 {
        if candidate.join("pdxnext.sqlite").is_file()
            || candidate.join("settings.json").is_file()
            || candidate.join("workshop-cache").is_dir()
        {
            return candidate;
        }
        let Some(parent) = candidate.parent() else {
            break;
        };
        if parent == candidate {
            break;
        }
        candidate = parent.to_path_buf();
    }
    cache_root.to_path_buf()
}

/// Shared store for one data root.
///
/// Callers run this from background executors. The handle is cheap to clone
/// and all clones share one writer thread.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WorkshopPreferences {
    pub view_mode: String,
    pub days: Option<i32>,
    pub show_incompatible: bool,
    /// One of Steam's honoured page sizes (15, 30, 50). Missing in older
    /// documents, so serde's default keeps the old 30-row layout on upgrade.
    #[serde(default = "default_page_size")]
    pub per_page: u32,
}

fn default_page_size() -> u32 {
    super::online::STEAM_PAGE_SIZE_DEFAULT
}

const PREFERENCES_KEY: &str = "workshop/page-preferences";

pub fn load_workshop_preferences(cache_root: &Path) -> AppResult<WorkshopPreferences> {
    let store = store_for_cache_root(cache_root)?;
    Ok(store
        .repos()
        .documents
        .get(PREFERENCES_KEY)?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default())
}

pub fn save_workshop_preferences(
    cache_root: &Path,
    preferences: &WorkshopPreferences,
) -> AppResult<()> {
    let store = store_for_cache_root(cache_root)?;
    let json = serde_json::to_string(preferences)
        .map_err(|error| crate::contracts::AppError::new(crate::contracts::ErrorKind::InvalidData, error.to_string()))?;
    store.repos().documents.put(PREFERENCES_KEY, &json)
}

pub(crate) fn store_for_cache_root(cache_root: &Path) -> AppResult<Store> {
    // One shared handle per data root for the whole process, including the
    // one-time legacy import performed by the store owner's entry point.
    crate::app_data::shared_store(&data_root_for(cache_root))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_workshop_cache_resolves_to_its_data_root() {
        let root = Path::new("G:/data");
        assert_eq!(data_root_for(&root.join("workshop-cache")), root);
    }
    #[test]
    fn page_size_survives_the_preferences_round_trip_and_defaults_when_missing() {
        let preferences = WorkshopPreferences {
            view_mode: "grid".into(),
            days: Some(30),
            show_incompatible: true,
            per_page: 50,
        };
        let json = serde_json::to_string(&preferences).unwrap();
        let restored: WorkshopPreferences = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.per_page, 50);
        assert_eq!(restored.view_mode, "grid");
        // Documents saved before the page-size selector have no field; they
        // keep the old 30-row layout instead of failing to load.
        let legacy: WorkshopPreferences = serde_json::from_str(
            r#"{"view_mode":"list","days":null,"show_incompatible":false}"#,
        )
        .unwrap();
        assert_eq!(legacy.per_page, 30);
        assert_eq!(legacy.view_mode, "list");
    }
}
