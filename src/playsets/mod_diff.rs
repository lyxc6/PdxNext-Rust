//! Mod differences between the local Mod library and a playset.
//!
//! This module is shared by the playset page and the save game page. It is
//! deliberately pure: no file access, no game launch, no subscription and no
//! writes to the source playset. Callers pass the already loaded local Mod
//! rows plus whatever version information the Store adapter recovered from
//! the official launcher database.

use crate::contracts::{ModEntry, PlaySet, PlaySetMod};
use std::collections::HashMap;

/// Why one playset entry does or does not line up with the local library.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModDiffState {
    /// Present locally, enabled in the playset and no recorded version clash.
    InSync,
    /// Present locally but disabled in the playset.
    Disabled,
    /// The playset references a Mod that is not installed.
    Missing,
    /// Installed, but the recorded playset version differs from the local one.
    VersionMismatch,
    /// Several local Mods match the same reference, so no safe guess is made.
    Unknown,
}

impl ModDiffState {
    /// Stable key for persistence and tests.
    pub fn key(self) -> &'static str {
        match self {
            Self::InSync => "in_sync",
            Self::Disabled => "disabled",
            Self::Missing => "missing",
            Self::VersionMismatch => "version_mismatch",
            Self::Unknown => "unknown",
        }
    }

    /// Whether this entry can be carried into a rebuilt playset.
    pub fn resolvable(self) -> bool {
        matches!(self, Self::InSync | Self::Disabled | Self::VersionMismatch)
    }
}

/// One playset entry compared with the local library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModDiffEntry {
    /// The id stored in the playset.
    pub mod_id: String,
    pub display_name: String,
    /// Position in the source playset (0-based, from `PlaySetMod::position`).
    pub position: usize,
    pub enabled_in_playset: bool,
    /// Index into the local slice passed to [`diff_playset`].
    pub local_index: Option<usize>,
    pub local_enabled: bool,
    pub local_version: String,
    pub local_supported_version: String,
    pub workshop_id: Option<String>,
    pub recorded_version: Option<String>,
    pub state: ModDiffState,
}

/// Aggregate view rendered by the playset and save pages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModDiffSummary {
    pub entries: Vec<ModDiffEntry>,
    pub in_sync: usize,
    pub disabled: usize,
    pub missing: usize,
    pub version_mismatch: usize,
    pub unknown: usize,
    /// `Some(true)` when the actual load order matches the enabled playset
    /// order, `Some(false)` when it differs, `None` when no actual order was
    /// supplied or the entries cannot be compared reliably.
    pub order_matches: Option<bool>,
}

impl ModDiffSummary {
    /// Entries that need the user's attention, in playset order.
    pub fn needs_attention(&self) -> impl Iterator<Item = &ModDiffEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.state != ModDiffState::InSync)
    }

    /// Whether there is nothing to reconcile.
    pub fn is_clean(&self) -> bool {
        self.missing == 0
            && self.unknown == 0
            && self.version_mismatch == 0
            && self.order_matches != Some(false)
    }

    /// Total entries considered.
    pub fn total(&self) -> usize {
        self.entries.len()
    }
}

/// Extra evidence the caller may have loaded already.
#[derive(Clone, Debug, Default)]
pub struct ModDiffOptions {
    /// Versions recorded by the official launcher, keyed by Mod id. The local
    /// playset JSON does not store versions, so this stays empty until the
    /// Store adapter provides the official snapshot.
    pub recorded_versions: HashMap<String, String>,
    /// Ids in the order the game load file actually lists them. Used to tell
    /// an order difference apart from an enabled-state difference.
    pub actual_load_order: Option<Vec<String>>,
}

fn normalized_id(id: &str) -> String {
    let lower = id.trim().to_ascii_lowercase();
    let lower = lower.strip_prefix("mod/").unwrap_or(&lower);
    lower.strip_suffix(".mod").unwrap_or(lower).to_string()
}

fn local_matches(index: &HashMap<String, Vec<usize>>, mod_id: &str) -> Vec<usize> {
    let mut matches = Vec::new();
    for key in [mod_id.trim().to_ascii_lowercase(), normalized_id(mod_id)] {
        if let Some(found) = index.get(&key) {
            for index in found {
                if !matches.contains(index) {
                    matches.push(*index);
                }
            }
        }
    }
    matches
}

fn recorded_version<'a>(
    versions: &'a HashMap<String, String>,
    mod_id: &str,
) -> Option<&'a str> {
    versions
        .get(mod_id)
        .or_else(|| versions.get(&normalized_id(mod_id)))
        .map(String::as_str)
        .filter(|version| !version.trim().is_empty())
}

/// Compare a playset with the local Mod library.
///
/// Matching is by reliable id first (case-insensitive, `mod/` prefix and
/// `.mod` suffix tolerated), then by Workshop id when the reference is a
/// numeric id. A reference that matches more than one local Mod is reported as
/// [`ModDiffState::Unknown`] instead of picking one arbitrarily.
pub fn diff_playset(
    local: &[ModEntry],
    playset: &PlaySet,
    options: &ModDiffOptions,
) -> ModDiffSummary {
    let mut by_id: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_workshop: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, entry) in local.iter().enumerate() {
        by_id
            .entry(entry.id.trim().to_ascii_lowercase())
            .or_default()
            .push(index);
        by_id
            .entry(normalized_id(&entry.id))
            .or_default()
            .push(index);
        if let Some(workshop_id) = entry
            .workshop_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            by_workshop
                .entry(workshop_id.to_ascii_lowercase())
                .or_default()
                .push(index);
        }
    }

    let mut ordered = playset.mods.clone();
    ordered.sort_by_key(|item| item.position);

    let mut summary = ModDiffSummary::default();
    for item in ordered {
        let mut matches = local_matches(&by_id, &item.mod_id);
        if matches.is_empty() {
            if let Some(found) = by_workshop.get(&item.mod_id.trim().to_ascii_lowercase()) {
                matches.extend(found.iter().copied());
            }
        }
        matches.sort_unstable();
        matches.dedup();

        let local_index = (matches.len() == 1).then(|| matches[0]);
        let entry = local_index.map(|index| &local[index]);
        let recorded = recorded_version(&options.recorded_versions, &item.mod_id).map(str::to_string);
        let state = if matches.len() > 1 {
            ModDiffState::Unknown
        } else if entry.is_some_and(crate::mods::content_missing) {
            ModDiffState::Missing
        } else if let Some(entry) = entry {
            match recorded.as_deref() {
                Some(recorded)
                    if !entry.version.trim().is_empty()
                        && recorded.trim() != entry.version.trim() =>
                {
                    ModDiffState::VersionMismatch
                }
                _ if !item.enabled => ModDiffState::Disabled,
                _ => ModDiffState::InSync,
            }
        } else {
            ModDiffState::Missing
        };

        match state {
            ModDiffState::InSync => summary.in_sync += 1,
            ModDiffState::Disabled => summary.disabled += 1,
            ModDiffState::Missing => summary.missing += 1,
            ModDiffState::VersionMismatch => summary.version_mismatch += 1,
            ModDiffState::Unknown => summary.unknown += 1,
        }

        summary.entries.push(ModDiffEntry {
            mod_id: item.mod_id.clone(),
            display_name: entry
                .map(|entry| entry.name.clone())
                .unwrap_or_else(|| item.mod_id.clone()),
            position: item.position,
            enabled_in_playset: item.enabled,
            local_index,
            local_enabled: entry.map(|entry| entry.enabled).unwrap_or(false),
            local_version: entry.map(|entry| entry.version.clone()).unwrap_or_default(),
            local_supported_version: entry
                .map(|entry| entry.supported_version.clone())
                .unwrap_or_default(),
            workshop_id: entry.and_then(|entry| entry.workshop_id.clone()),
            recorded_version: recorded,
            state,
        });
    }

    summary.order_matches = options.actual_load_order.as_ref().map(|actual| {
        let expected: Vec<String> = summary
            .entries
            .iter()
            .filter(|entry| entry.enabled_in_playset && entry.state.resolvable())
            .map(|entry| normalized_id(&entry.mod_id))
            .collect();
        let expected_set: std::collections::HashSet<&String> = expected.iter().collect();
        let actual: Vec<String> = actual
            .iter()
            .map(|id| normalized_id(id))
            .filter(|id| expected_set.contains(id))
            .collect();
        actual == expected
    });

    summary
}

/// Build playset rows from a diff without subscribing, enabling or modifying
/// anything in the game or in the source playset.
///
/// Only resolvable entries are carried over, in source order, with their
/// enabled flag preserved. Missing and ambiguous references are skipped and
/// remain visible in the summary for the user to resolve.
pub fn matching_mods(diff: &ModDiffSummary, local: &[ModEntry]) -> Vec<PlaySetMod> {
    diff.entries
        .iter()
        .filter(|entry| entry.state.resolvable())
        .filter_map(|entry| {
            let index = entry.local_index?;
            let local_entry = local.get(index)?;
            Some((local_entry.id.clone(), entry.enabled_in_playset, entry.position))
        })
        .collect::<Vec<_>>()
        .into_iter()
        .enumerate()
        .map(|(position, (mod_id, enabled, _))| PlaySetMod {
            mod_id,
            enabled,
            position,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::{ModSource, PlaySet};

    fn local_mod(id: &str, name: &str, version: &str, enabled: bool) -> ModEntry {
        ModEntry {
            id: id.to_string(),
            game_id: "ck3".to_string(),
            name: name.to_string(),
            version: version.to_string(),
            supported_version: "1.16.*".to_string(),
            path: None,
            archive_path: None,
            thumbnail_path: None,
            size_bytes: 0,
            workshop_id: None,
            source: ModSource::Local,
            description: String::new(),
            tags: Vec::new(),
            enabled,
            in_playset: false,
            unregistered: false,
            warning: None,
        }
    }

    fn playset(mods: &[(&str, bool)]) -> PlaySet {
        PlaySet {
            id: "set".to_string(),
            game_id: "ck3".to_string(),
            name: "Set".to_string(),
            active: false,
            mods: mods
                .iter()
                .enumerate()
                .map(|(position, (mod_id, enabled))| PlaySetMod {
                    mod_id: mod_id.to_string(),
                    enabled: *enabled,
                    position,
                })
                .collect(),
            disabled_dlcs: Vec::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn classifies_every_state_and_keeps_source_order() {
        let local = vec![
            local_mod("mod/alpha.mod", "Alpha", "1.0", true),
            local_mod("mod/beta.mod", "Beta", "1.0", false),
            local_mod("mod/gamma.mod", "Gamma", "1.0", true),
            local_mod("mod/delta.mod", "Delta", "1.0", true),
            local_mod("mod/dup.mod", "Dup A", "1.0", true),
            local_mod("dup", "Dup B", "1.0", true),
        ];
        let set = playset(&[
            ("mod/alpha.mod", true),
            ("mod/beta.mod", false),
            ("mod/missing.mod", true),
            ("mod/gamma.mod", true),
            ("mod/dup.mod", true),
        ]);
        let mut options = ModDiffOptions::default();
        options
            .recorded_versions
            .insert("mod/gamma.mod".to_string(), "2.0".to_string());
        let diff = diff_playset(&local, &set, &options);

        assert_eq!(diff.total(), 5);
        assert_eq!(diff.in_sync, 1);
        assert_eq!(diff.disabled, 1);
        assert_eq!(diff.missing, 1);
        assert_eq!(diff.version_mismatch, 1);
        assert_eq!(diff.unknown, 1);
        assert_eq!(
            diff.entries.iter().map(|entry| entry.position).collect::<Vec<_>>(),
            vec![0, 1, 2, 3, 4]
        );
        assert_eq!(diff.entries[2].state, ModDiffState::Missing);
        assert_eq!(diff.entries[4].state, ModDiffState::Unknown);
        assert!(!diff.is_clean());
    }

    #[test]
    fn matching_mods_skips_missing_and_ambiguous_references() {
        let local = vec![
            local_mod("mod/alpha.mod", "Alpha", "1.0", true),
            local_mod("mod/beta.mod", "Beta", "1.0", false),
        ];
        let set = playset(&[
            ("mod/alpha.mod", true),
            ("mod/missing.mod", true),
            ("mod/beta.mod", false),
        ]);
        let diff = diff_playset(&local, &set, &ModDiffOptions::default());
        let matched = matching_mods(&diff, &local);
        assert_eq!(matched.len(), 2);
        assert_eq!(matched[0].mod_id, "mod/alpha.mod");
        assert!(matched[0].enabled);
        assert_eq!(matched[1].mod_id, "mod/beta.mod");
        assert!(!matched[1].enabled);
        assert_eq!(matched.iter().map(|item| item.position).collect::<Vec<_>>(), vec![0, 1]);
    }

    #[test]
    fn order_comparison_uses_only_known_enabled_entries() {
        let local = vec![
            local_mod("mod/alpha.mod", "Alpha", "1.0", true),
            local_mod("mod/beta.mod", "Beta", "1.0", true),
        ];
        let set = playset(&[("mod/alpha.mod", true), ("mod/beta.mod", true)]);
        let mut options = ModDiffOptions::default();
        options.actual_load_order = Some(vec!["mod/beta.mod".to_string(), "mod/alpha.mod".to_string()]);
        assert_eq!(
            diff_playset(&local, &set, &options).order_matches,
            Some(false)
        );
        options.actual_load_order = Some(vec![
            "mod/alpha.mod".to_string(),
            "mod/beta.mod".to_string(),
        ]);
        assert_eq!(
            diff_playset(&local, &set, &options).order_matches,
            Some(true)
        );
    }

    #[test]
    fn no_recorded_order_is_not_reported_as_a_mismatch() {
        let local = vec![local_mod("mod/alpha.mod", "Alpha", "1.0", true)];
        let set = playset(&[("mod/alpha.mod", true)]);
        let diff = diff_playset(&local, &set, &ModDiffOptions::default());
        assert_eq!(diff.order_matches, None);
        assert!(diff.is_clean());
    }
}
