//! Compact, non-secret diagnostics summary persisted in the unified store.
//!
//! The summary is one JSON document under the `diagnostics/` namespace of
//! `app_state`; it never contains user paths, proxy URLs, settings values or
//! log text. Store calls block on the writer/reader, so callers must run them
//! off the UI thread.

use serde::{Deserialize, Serialize};

use crate::contracts::AppResult;
use crate::store::{now_ms, Store};

use super::SystemDiagnostics;

/// Document key of the latest summary.
pub const SUMMARY_KEY: &str = "diagnostics/latest";

/// How much of the image cache the unified index tracks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageCacheUsage {
    pub entries: u64,
    pub bytes: u64,
}

/// Small view of the last scan. Safe to persist and to show outside the page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticsSummary {
    pub scanned_at_ms: i64,
    pub app_version: String,
    pub startup_ms: Option<u64>,
    pub game_count: u64,
    pub log_count: u64,
    pub log_lines: u64,
    pub log_errors: u64,
    pub log_warnings: u64,
    pub cache_bytes: u64,
    pub cache_files: u64,
    pub warning_count: u64,
    pub image_cache_entries: u64,
    pub image_cache_bytes: u64,
}

impl DiagnosticsSummary {
    /// Builds the summary from an in-memory snapshot. Only counts and sizes
    /// are copied, so nothing private can leak through the document.
    pub fn from_report(report: &SystemDiagnostics, image_cache: ImageCacheUsage) -> Self {
        Self {
            scanned_at_ms: now_ms(),
            app_version: report.system.app_version.clone(),
            startup_ms: report.startup_ms,
            game_count: report.game_count as u64,
            log_count: report.logs.len() as u64,
            log_lines: report
                .logs
                .iter()
                .map(|log| log.summary.lines as u64)
                .sum(),
            log_errors: report
                .logs
                .iter()
                .map(|log| log.summary.errors as u64)
                .sum(),
            log_warnings: report
                .logs
                .iter()
                .map(|log| log.summary.warnings as u64)
                .sum(),
            cache_bytes: report.caches.iter().map(|cache| cache.size_bytes).sum(),
            cache_files: report.caches.iter().map(|cache| cache.file_count as u64).sum(),
            warning_count: report.warnings.len() as u64,
            image_cache_entries: image_cache.entries,
            image_cache_bytes: image_cache.bytes,
        }
    }

    /// Reads the stored summary, if the database has one.
    pub fn load(store: &Store) -> AppResult<Option<Self>> {
        let Some(json) = store.repos().documents.get(SUMMARY_KEY)? else {
            return Ok(None);
        };
        // A corrupt or older document is a cache miss, not a page failure.
        Ok(serde_json::from_str(&json).ok())
    }

    /// Inserts or replaces the stored summary.
    pub fn save(&self, store: &Store) -> AppResult<()> {
        let json = serde_json::to_string(self)
            .map_err(|error| crate::contracts::AppError::io("序列化诊断摘要", error))?;
        store.repos().documents.put(SUMMARY_KEY, &json)
    }
}

/// Totals from the persistent image index. The original and thumbnail files
/// stay on disk; this only reads their indexed byte counts.
pub fn image_cache_usage(store: &Store) -> AppResult<ImageCacheUsage> {
    store.read(|connection| {
        Ok(connection.query_row(
            "SELECT COUNT(*), COALESCE(SUM(bytes), 0) FROM image_cache",
            [],
            |row| {
                let entries: i64 = row.get(0)?;
                let bytes: i64 = row.get(1)?;
                Ok(ImageCacheUsage {
                    entries: entries.max(0) as u64,
                    bytes: bytes.max(0) as u64,
                })
            },
        )?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_round_trips_through_json() {
        let summary = DiagnosticsSummary {
            scanned_at_ms: 7,
            app_version: "0.1.0".into(),
            startup_ms: Some(120),
            log_count: 2,
            cache_bytes: 4096,
            image_cache_entries: 3,
            image_cache_bytes: 2048,
            ..Default::default()
        };
        let json = serde_json::to_string(&summary).expect("serialize");
        assert_eq!(
            serde_json::from_str::<DiagnosticsSummary>(&json).expect("parse"),
            summary
        );
    }

    #[test]
    fn the_document_key_stays_in_its_namespace() {
        assert!(SUMMARY_KEY.starts_with("diagnostics/"));
        assert!(!SUMMARY_KEY.contains('\\'));
    }
}
