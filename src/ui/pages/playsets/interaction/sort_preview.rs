//! Preview of the baseline automatic sort, with explicit reasons.
//!
//! Sorting itself stays in `mods::compute_auto_sort_report`; this module only
//! maps its result onto the loaded draft (disabled entries keep their slot)
//! and records before/after for apply + undo + stale detection.

use std::collections::HashMap;

use crate::contracts::{GameInstallation, ModEntry, PlaySet};
use crate::mods::{compute_auto_sort_report, AutoSortMode};

use super::model::{key, ordered_mods, DependencyIssue, LibraryIndex};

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

impl SortPreview {
    pub fn changed_positions(&self) -> usize {
        self.moves.len()
    }
    pub fn is_noop(&self) -> bool {
        self.before == self.after && self.dependency_issues.is_empty()
    }
    pub fn is_stale(&self, set: &PlaySet) -> bool {
        self.set_id != set.id || self.before != ordered_id_list(set)
    }
}

pub fn ordered_id_list(set: &PlaySet) -> Vec<String> {
    ordered_mods(&set.mods)
        .into_iter()
        .map(|item| item.mod_id)
        .collect()
}

pub fn mode_label(mode: AutoSortMode, english: bool) -> &'static str {
    match (mode, english) {
        (AutoSortMode::Footprint, false) => "足迹",
        (AutoSortMode::Footprint, true) => "Footprint",
        (AutoSortMode::Dependencies, false) => "依赖",
        (AutoSortMode::Dependencies, true) => "Dependencies",
        (AutoSortMode::Alphabetical, false) => "名称",
        (AutoSortMode::Alphabetical, true) => "Name",
    }
}

/// Compute an applicable order using the already loaded library index. The
/// caller should invoke this off the render path (it may read descriptors and
/// the vanilla footprint when the selected mode needs them).
pub fn compute_sort_preview(
    game: Option<&GameInstallation>,
    library: &[ModEntry],
    index: &LibraryIndex,
    set: &PlaySet,
    mode: AutoSortMode,
) -> SortPreview {
    let mut ordered = ordered_mods(&set.mods);
    let before: Vec<String> = ordered.iter().map(|item| item.mod_id.clone()).collect();
    let mut enabled_entries: Vec<ModEntry> = Vec::new();
    let mut enabled_mod_ids: Vec<String> = Vec::new();
    for item in ordered.iter().filter(|item| item.enabled) {
        if let Some(position) = index.position(&item.mod_id) {
            if let Some(entry) = library.get(position) {
                if enabled_entries
                    .iter()
                    .all(|existing| key(&existing.id) != key(&entry.id))
                {
                    enabled_entries.push(entry.clone());
                    enabled_mod_ids.push(item.mod_id.clone());
                }
            }
        }
    }
    let report = compute_auto_sort_report(game, &enabled_entries, mode);
    let mut sorted: Vec<String> = report
        .ordered_ids
        .iter()
        .filter(|id| {
            enabled_mod_ids
                .iter()
                .any(|existing| key(existing) == key(id))
        })
        .cloned()
        .collect();
    for original in &enabled_mod_ids {
        if !sorted.iter().any(|id| key(id) == key(original)) {
            sorted.push(original.clone());
        }
    }
    let by_key: HashMap<String, crate::contracts::PlaySetMod> = ordered
        .drain(..)
        .map(|item| (key(&item.mod_id), item))
        .collect();
    let mut sorted_iter = sorted.into_iter();
    let original_enabled_keys: Vec<String> = before
        .iter()
        .filter(|id| {
            by_key
                .get(&key(id))
                .is_some_and(|item| item.enabled)
        })
        .map(|id| key(id))
        .collect();
    let mut result_enabled: Vec<crate::contracts::PlaySetMod> = Vec::new();
    for original_key in &original_enabled_keys {
        let replacement = sorted_iter
            .next()
            .and_then(|id| by_key.get(&key(&id)).cloned())
            .or_else(|| by_key.get(original_key).cloned());
        if let Some(item) = replacement {
            result_enabled.push(item);
        }
    }
    let mut result: Vec<crate::contracts::PlaySetMod> = Vec::new();
    let mut next_enabled = result_enabled.into_iter();
    let disabled: Vec<crate::contracts::PlaySetMod> = before
        .iter()
        .filter_map(|id| by_key.get(&key(id)).cloned())
        .filter(|item| !item.enabled)
        .collect();
    let mut disabled_index = 0usize;
    for id in &before {
        let is_enabled = by_key.get(&key(id)).is_some_and(|item| item.enabled);
        if is_enabled {
            if let Some(item) = next_enabled.next() {
                result.push(item);
            }
        } else {
            if let Some(item) = disabled.get(disabled_index) {
                result.push(item.clone());
                disabled_index += 1;
            }
        }
    }
    let after: Vec<String> = result.iter().map(|item| item.mod_id.clone()).collect();
    let original_positions: HashMap<String, usize> = before
        .iter()
        .enumerate()
        .map(|(position, id)| (key(id), position))
        .collect();
    let reasons_by_id: HashMap<String, String> = report
        .moves
        .iter()
        .map(|movement| (key(&movement.mod_id), movement.reason.clone()))
        .collect();
    let mut moves = Vec::new();
    for (to, id) in after.iter().enumerate() {
        let Some(&from) = original_positions.get(&key(id)) else {
            continue;
        };
        if from == to {
            continue;
        }
        let display_name = index
            .position(id)
            .and_then(|position| library.get(position))
            .map(|entry| entry.name.clone())
            .unwrap_or_else(|| id.clone());
        let reason = reasons_by_id
            .get(&key(id))
            .cloned()
            .unwrap_or_else(|| "随已启用项重排（停用项保留原槽位）".to_string());
        moves.push(SortReason {
            mod_id: id.clone(),
            display_name,
            from,
            to,
            reason,
        });
    }
    let mut warnings = report.warnings;
    warnings.sort();
    warnings.dedup();
    SortPreview {
        set_id: set.id.clone(),
        mode,
        before,
        after,
        moves,
        warnings,
        dependency_issues: index.dependency_issues(set, library),
    }
}

/// Reorder a set to a validated preview. Returns None when stale or when the
/// id set no longer matches (never drops or invents an entry).
pub fn apply_preview(set: &PlaySet, preview: &SortPreview) -> Option<PlaySet> {
    if preview.is_stale(set) || preview.after.len() != set.mods.len() {
        return None;
    }
    let mut by_key: HashMap<String, crate::contracts::PlaySetMod> = set
        .mods
        .iter()
        .cloned()
        .map(|item| (key(&item.mod_id), item))
        .collect();
    let mut mods = Vec::with_capacity(preview.after.len());
    for id in &preview.after {
        let mut item = by_key.remove(&key(id))?;
        item.position = mods.len();
        mods.push(item);
    }
    if !by_key.is_empty() {
        return None;
    }
    let mut next = set.clone();
    next.mods = mods;
    Some(next)
}
