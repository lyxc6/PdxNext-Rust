//! Plan B Mod library: membership model, filters and single-add planning.
//!
//! The Mod library no longer writes the game's load configuration. It only
//! edits local playset membership; the loader/playsets pages activate a set.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::collections::{HashMap, HashSet};

use crate::contracts::{ModEntry, ModSource, PlaySet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ModLibraryFilter {
    All,
    Workshop,
    Local,
    Unassigned,
    InTarget,
    OutsideTarget,
    VersionMismatch,
    MissingDependency,
    DuplicateInstall,
    RecentlyUpdated,
}

#[derive(Clone, Debug)]
pub(crate) struct ModLibraryPageState {
    pub(crate) target_playset_id: Option<String>,
    pub(crate) filter: ModLibraryFilter,
    /// Cached derived flags for the current Mod inventory signature.
    pub(crate) derived: Rc<DerivedFlags>,
    pub(crate) derived_sig: Option<(u64, String, String)>,
    pub(crate) derived_pending_sig: Option<(u64, String, String)>,
    /// Cached descriptor dependencies keyed by `mod_stable_key`.
    pub(crate) dependencies: HashMap<String, Vec<String>>,
    pub(super) files: Rc<HashMap<String, ModFiles>>,
    /// The last playsets the page read from the local store; used for
    /// membership lookups while async annotations catch up.
    pub(crate) playsets: Rc<Vec<Rc<IndexedPlayset>>>,
    pub(crate) context_key: String,
    /// The detail drawer is hidden by the user (narrow overlay or drawer).
    pub(crate) detail_closed: bool,
}

impl Default for ModLibraryPageState {
    fn default() -> Self {
        Self {
            target_playset_id: None,
            filter: ModLibraryFilter::All,
            derived: Rc::default(),
            derived_sig: None,
            derived_pending_sig: None,
            dependencies: HashMap::new(),
            files: Rc::default(),
            playsets: Rc::default(),
            context_key: String::new(),
            detail_closed: false,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct ModFiles {
    pub(super) has_directory: bool,
    pub(super) thumbnail: Option<PathBuf>,
}

thread_local! {
    static PAGE_STATE: RefCell<ModLibraryPageState> = RefCell::new(ModLibraryPageState::default());
}

pub(crate) fn with_page_state<R>(f: impl FnOnce(&mut ModLibraryPageState) -> R) -> R {
    PAGE_STATE.with(|cell| f(&mut cell.borrow_mut()))
}

/// Stable identity for a Mod. The contract with the playset domain is the Mod
/// id as stored by the game/loader; the Workshop id is only a suffix in that
/// id. We never guess a different identity.
pub(crate) fn mod_stable_key(entry: &ModEntry) -> String {
    entry.id.trim().to_ascii_lowercase()
}

#[derive(Debug)]
pub(crate) struct IndexedPlayset {
    pub(crate) set: PlaySet,
    members: HashMap<String, bool>,
}

impl IndexedPlayset {
    pub(crate) fn new(set: PlaySet) -> Self {
        let mut members = HashMap::with_capacity(set.mods.len());
        for member in &set.mods {
            members
                .entry(member.mod_id.trim().to_ascii_lowercase())
                .or_insert(member.enabled);
        }
        Self { set, members }
    }

    pub(crate) fn member_enabled(&self, entry: &ModEntry) -> Option<bool> {
        self.members.get(&mod_stable_key(entry)).copied()
    }
}

#[cfg(test)]
pub(crate) fn rebuild_memberships(playsets: &[PlaySet], mods: &[ModEntry]) -> HashMap<String, HashSet<String>> {
    let mut map: HashMap<String, HashSet<String>> = HashMap::new();
    for playset in playsets {
        for item in &playset.mods {
            let key = item.mod_id.trim().to_ascii_lowercase();
            map.entry(key).or_default().insert(playset.id.clone());
        }
    }
    for entry in mods {
        map.entry(mod_stable_key(entry)).or_default();
    }
    map
}

/// Identity-shape collisions among installed entries. Two entries with the
/// same stable key are a duplicated install; different identities are never
/// merged by name.
pub(crate) fn duplicate_ids(mods: &[ModEntry]) -> HashSet<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for entry in mods {
        *counts.entry(mod_stable_key(entry)).or_default() += 1;
    }
    counts
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(key, _)| key)
        .collect()
}

/// Mods whose declared dependency is not installed. Unknown or empty
/// dependency data is not treated as missing.
pub(crate) fn missing_dependencies(
    mods: &[ModEntry],
    dependencies: &HashMap<String, Vec<String>>,
) -> HashSet<String> {
    let installed: HashSet<String> = mods.iter().map(mod_stable_key).collect();
    let mut missing = HashSet::new();
    for entry in mods {
        let Some(deps) = dependencies.get(&mod_stable_key(entry)) else {
            continue;
        };
        let is_missing = deps.iter().any(|dep| {
            let key = dep.trim().to_ascii_lowercase();
            !key.is_empty() && !installed.contains(&key)
        });
        if is_missing {
            missing.insert(mod_stable_key(entry));
        }
    }
    missing
}

/// Game load descriptions that were changed on the local filesystem. The
/// caller supplies the timestamps it actually has; a missing timestamp is not
/// treated as "recently updated".
pub(crate) fn recently_updated(
    mods: &[ModEntry],
    modified_unix_secs: &HashMap<String, u64>,
    now_unix_secs: u64,
    window_secs: u64,
) -> HashSet<String> {
    mods.iter()
        .filter_map(|entry| {
            let modified = modified_unix_secs.get(&mod_stable_key(entry))?;
            (now_unix_secs.saturating_sub(*modified) <= window_secs)
                .then(|| mod_stable_key(entry))
        })
        .collect()
}

#[derive(Clone, Debug, Default)]
pub(crate) struct DerivedFlags {
    pub(crate) duplicates: HashSet<String>,
    pub(crate) missing_dependencies: HashSet<String>,
    pub(crate) recently_updated: HashSet<String>,
}

pub(crate) fn filter_rows(
    rows: &[ModEntry],
    filter: ModLibraryFilter,
    target: Option<&IndexedPlayset>,
    flags: &DerivedFlags,
    game_version: &str,
) -> Vec<ModEntry> {
    rows.iter()
        .filter(|entry| match filter {
            ModLibraryFilter::All => true,
            ModLibraryFilter::Workshop => entry.source == ModSource::Workshop,
            ModLibraryFilter::Local => entry.source == ModSource::Local,
            ModLibraryFilter::Unassigned => target
                .map(|set| set.member_enabled(entry).is_none())
                .unwrap_or(true),
            ModLibraryFilter::InTarget => target.is_some_and(|set| set.member_enabled(entry).is_some()),
            ModLibraryFilter::OutsideTarget => target
                .map(|set| set.member_enabled(entry).is_none())
                .unwrap_or(true),
            ModLibraryFilter::VersionMismatch => {
                crate::ui::pages::mod_library::helpers::mod_supported_mismatch(
                    &entry.supported_version,
                    game_version,
                )
            }
            ModLibraryFilter::MissingDependency => {
                flags.missing_dependencies.contains(&mod_stable_key(entry))
            }
            ModLibraryFilter::DuplicateInstall => flags.duplicates.contains(&mod_stable_key(entry)),
            ModLibraryFilter::RecentlyUpdated => {
                flags.recently_updated.contains(&mod_stable_key(entry))
            }
        })
        .cloned()
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AddPlan {
    /// Empty when the identity is already a member, enabled or disabled.
    pub(crate) add: Vec<String>,
}

/// One-row add planning. Existing members are never sent again and a disabled
/// member is never implicitly enabled. Only a brand new identity is written.
pub(crate) fn plan_add(target: &PlaySet, mod_ids: &[String]) -> AddPlan {
    let mut add = Vec::new();
    for raw in mod_ids {
        let id = raw.trim();
        if id.is_empty() {
            continue;
        }
        let key = id.to_ascii_lowercase();
        let present = target
            .mods
            .iter()
            .any(|item| item.mod_id.trim().to_ascii_lowercase() == key);
        if !present && !add.iter().any(|queued: &String| queued.eq_ignore_ascii_case(id)) {
            add.push(id.to_string());
        }
    }
    AddPlan { add }
}

#[cfg(test)]
mod plan_b_tests {
    use super::*;
    use crate::contracts::{PlaySet, PlaySetMod};

    fn entry(id: &str, workshop: Option<&str>, source: ModSource, supported: &str) -> ModEntry {
        ModEntry {
            id: id.to_string(),
            game_id: "ck3".to_string(),
            name: id.to_string(),
            version: "1.0".to_string(),
            supported_version: supported.to_string(),
            path: None,
            archive_path: None,
            thumbnail_path: None,
            size_bytes: 0,
            workshop_id: workshop.map(str::to_string),
            source,
            description: String::new(),
            tags: Vec::new(),
            enabled: false,
            in_playset: false,
            unregistered: false,
            warning: None,
        }
    }

    fn playset(id: &str, name: &str, members: &[(&str, bool)]) -> PlaySet {
        PlaySet {
            id: id.to_string(),
            game_id: "ck3".to_string(),
            name: name.to_string(),
            active: false,
            mods: members
                .iter()
                .enumerate()
                .map(|(index, (mod_id, enabled))| PlaySetMod {
                    mod_id: mod_id.to_string(),
                    enabled: *enabled,
                    position: index,
                })
                .collect(),
            disabled_dlcs: Vec::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn disabled_members_still_count_as_joined() {
        let e = entry("ugc_3344414337.mod", Some("3344414337"), ModSource::Workshop, "1.16.*");
        let set = playset("s1", "Current", &[("ugc_3344414337.mod", false)]);
        let indexed = IndexedPlayset::new(set);
        assert!(indexed.member_enabled(&e).is_some());
        assert_eq!(indexed.member_enabled(&e), Some(false));
    }

    #[test]
    fn member_index_keeps_the_first_normalized_match() {
        let row = entry("mod/qa.mod", None, ModSource::Local, "1.16.*");
        let set = playset("s1", "Target", &[(" MOD/QA.MOD ", false), ("mod/qa.mod", true)]);
        let indexed = IndexedPlayset::new(set);
        assert_eq!(indexed.member_enabled(&row), Some(false));
        assert_eq!(indexed.member_enabled(&entry("qa.mod", None, ModSource::Local, "1.16.*")), None);
    }

    #[test]
    fn single_add_skips_existing_members_and_never_enables_disabled_ones() {
        let set = playset(
            "s1",
            "Current",
            &[("ugc_a.mod", true), ("ugc_b.mod", false)],
        );
        let plan = plan_add(
            &set,
            &[
                "ugc_a.mod".to_string(),
                "ugc_b.mod".to_string(),
                "ugc_new.mod".to_string(),
                "ugc_new.mod".to_string(),
                "".to_string(),
            ],
        );
        assert_eq!(plan.add, vec!["ugc_new.mod".to_string()]);
    }

    #[test]
    fn filters_separate_sources_and_membership_without_guessing() {
        let a = entry("ugc_3344414337.mod", Some("3344414337"), ModSource::Workshop, "1.16.*");
        let b = entry("local_b.mod", None, ModSource::Local, "1.16.*");
        let rows = vec![a.clone(), b.clone()];
        let target = IndexedPlayset::new(playset("s1", "Target", &[("ugc_3344414337.mod", false)]));
        let flags = DerivedFlags::default();
        assert_eq!(
            filter_rows(&rows, ModLibraryFilter::Workshop, Some(&target), &flags, "1.16.0")
                .iter()
                .map(|e| e.id.clone())
                .collect::<Vec<_>>(),
            vec!["ugc_3344414337.mod"]
        );
        assert_eq!(
            filter_rows(&rows, ModLibraryFilter::Local, Some(&target), &flags, "1.16.0")
                .iter()
                .map(|e| e.id.clone())
                .collect::<Vec<_>>(),
            vec!["local_b.mod"]
        );
        assert_eq!(
            filter_rows(&rows, ModLibraryFilter::InTarget, Some(&target), &flags, "1.16.0").len(),
            1
        );
        assert_eq!(
            filter_rows(&rows, ModLibraryFilter::OutsideTarget, Some(&target), &flags, "1.16.0").len(),
            1
        );
    }

    #[test]
    fn missing_dependency_and_duplicate_filters_need_real_evidence() {
        let a = entry("mod/a.mod", None, ModSource::Local, "1.16.*");
        let b = entry("mod/a.mod", None, ModSource::Local, "1.16.*");
        let c = entry("mod/other.mod", None, ModSource::Local, "1.16.*");
        let rows = vec![a.clone(), b.clone(), c.clone()];
        let dupes = duplicate_ids(&rows);
        assert!(dupes.contains("mod/a.mod"));
        assert!(!dupes.contains("mod/other.mod"));
        let mut deps: HashMap<String, Vec<String>> = HashMap::new();
        deps.insert("mod/a.mod".to_string(), vec!["mod/absent.mod".to_string()]);
        let missing = missing_dependencies(&rows, &deps);
        assert!(missing.contains("mod/a.mod"));
        assert!(!missing.contains("mod/other.mod"));
        let mut flags = DerivedFlags::default();
        flags.duplicates = dupes;
        flags.missing_dependencies = missing;
        assert_eq!(
            filter_rows(&rows, ModLibraryFilter::MissingDependency, None, &flags, "1.16.0").len(),
            2
        );
    }

    #[test]
    fn missing_timestamps_and_unknown_dependencies_do_not_match_recent_or_missing() {
        let a = entry("ugc_1.mod", Some("1"), ModSource::Workshop, "1.16.*");
        let rows = vec![a];
        assert!(recently_updated(&rows, &HashMap::new(), 1_000_000, 86_400).is_empty());
        assert!(missing_dependencies(&rows, &HashMap::new()).is_empty());
        let mut times = HashMap::new();
        times.insert("ugc_1.mod".to_string(), 999_900_u64);
        assert!(recently_updated(&rows, &times, 1_000_000, 86_400).contains("ugc_1.mod"));
    }

    #[test]
    fn rebuild_memberships_keeps_identity_and_ignores_enabled_flag() {
        let a = entry("ugc_3344414337.mod", Some("3344414337"), ModSource::Workshop, "1.16.*");
        let sets = vec![playset("s1", "A", &[("ugc_3344414337.mod", false)])];
        let map = rebuild_memberships(&sets, std::slice::from_ref(&a));
        assert!(map.get("ugc_3344414337.mod").is_some_and(|set| set.contains("s1")));
    }
}
