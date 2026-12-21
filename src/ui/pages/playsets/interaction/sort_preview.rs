//! Preview of the baseline automatic sort, with explicit reasons.
//!
//! Sorting itself stays in `mods::compute_auto_sort_report`; this module only
//! maps its result onto the loaded draft (disabled entries keep their slot)
//! and records before/after for apply + undo + stale detection.

use crate::mods::AutoSortMode;
use super::model::DependencyIssue;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SortReason {
    pub mod_id: String,
    pub display_name: String,
    pub from: usize,
    pub to: usize,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SortPreview {
    pub set_id: String,
    pub mode: AutoSortMode,
    /// Full ordered ids before the sort, including disabled rows.
    pub before: Vec<String>,
    /// Full ordered ids after the sort, including disabled rows.
    pub after: Vec<String>,
    /// Only rows whose final position changed.
    pub moves: Vec<SortReason>,
    /// Warnings from the baseline sort (cycles, empty footprint, vanilla index).
    pub warnings: Vec<String>,
    /// Dependency problems independent of the selected sort mode.
    pub dependency_issues: Vec<DependencyIssue>,
}

