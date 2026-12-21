//! Pure playset interaction model.
//!
//! Everything here is derived from the already loaded `ModEntry` rows and the
//! selected `PlaySet`. There is no filesystem access and no GPUI dependency.


use std::collections::{BTreeSet, HashMap, HashSet};

use crate::contracts::{ModEntry, ModSource, PlaySet, PlaySetMod};

pub(crate) fn key(value: &str) -> String {
    value.trim().to_lowercase()
}

fn normalized_reference(value: &str) -> String {
    let lower = key(value);
    let lower = lower.strip_prefix("mod/").unwrap_or(&lower);
    lower.strip_suffix(".mod").unwrap_or(lower).to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DependencyState {
    Missing,
    Disabled,
    Cycle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyIssue {
    pub mod_id: String,
    pub target: String,
    pub state: DependencyState,
    pub message: String,
}

/// Lookup table built once from the loaded library rows. It never re-reads
/// descriptors; callers pass the dependency lists they already recovered with
/// `mods::dependencies_for`.
#[derive(Clone, Debug, Default)]
pub struct LibraryIndex {
    by_id: HashMap<String, usize>,
    by_trimmed_id: HashMap<String, Vec<usize>>,
    by_workshop: HashMap<String, Vec<usize>>,
    by_name: HashMap<String, Vec<usize>>,
    dependencies: HashMap<String, Vec<String>>,
}

impl LibraryIndex {
    pub fn build(
        library: &[ModEntry],
        dependency_of: impl Fn(&ModEntry) -> Vec<String>,
    ) -> Self {
        let mut index = Self::default();
        for (position, entry) in library.iter().enumerate() {
            index.by_id.entry(key(&entry.id)).or_insert(position);
            index
                .by_trimmed_id
                .entry(normalized_reference(&entry.id))
                .or_default()
                .push(position);
            index
                .by_name
                .entry(key(&entry.name))
                .or_default()
                .push(position);
            if let Some(workshop) = entry.workshop_id.as_deref() {
                for variant in workshop_keys(workshop) {
                    let list = index.by_workshop.entry(variant).or_default();
                    if !list.contains(&position) {
                        list.push(position);
                    }
                }
            }
            let mut dependencies = Vec::new();
            for dependency in dependency_of(entry) {
                let token = dependency.trim().to_string();
                if !token.is_empty() && !dependencies.contains(&token) {
                    dependencies.push(token);
                }
            }
            index.dependencies.insert(key(&entry.id), dependencies);
        }
        index
    }

    pub fn position(&self, mod_id: &str) -> Option<usize> {
        self.by_id.get(&key(mod_id)).copied()
    }

    pub fn dependencies_of(&self, mod_id: &str) -> &[String] {
        self.dependencies
            .get(&key(mod_id))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn unique(&self, list: Option<&Vec<usize>>) -> Option<usize> {
        list.filter(|list| list.len() == 1).map(|list| list[0])
    }

    fn resolve_dependency(&self, reference: &str, library: &[ModEntry]) -> Option<usize> {
        if let Some(position) = self.position(reference) {
            return Some(position);
        }
        if let Some(position) = self.unique(self.by_trimmed_id.get(&normalized_reference(reference))) {
            return Some(position);
        }
        for variant in workshop_keys(reference) {
            if let Some(position) = self.unique(self.by_workshop.get(&variant)) {
                return Some(position);
            }
        }
        self.unique(self.by_name.get(&key(reference)))
            .filter(|position| library.get(*position).is_some())
    }

    pub fn dependency_issues(&self, set: &PlaySet, library: &[ModEntry]) -> Vec<DependencyIssue> {
        let ordered = ordered_mods(&set.mods);
        let enabled_keys: HashSet<String> = ordered
            .iter()
            .filter(|item| item.enabled)
            .map(|item| key(&item.mod_id))
            .collect();
        let mut issues = Vec::new();
        for item in ordered.iter().filter(|item| item.enabled) {
            for dependency in self.dependencies_of(&item.mod_id) {
                match self.resolve_dependency(dependency, library) {
                    None => issues.push(DependencyIssue {
                        mod_id: item.mod_id.clone(),
                        target: dependency.clone(),
                        state: DependencyState::Missing,
                        message: "依赖未安装或无法唯一定位".to_string(),
                    }),
                    Some(position) => {
                        let entry = &library[position];
                        let entry_key = key(&entry.id);
                        if !enabled_keys.contains(&entry_key) {
                            let disabled = ordered
                                .iter()
                                .any(|candidate| key(&candidate.mod_id) == entry_key && !candidate.enabled);
                            issues.push(DependencyIssue {
                                mod_id: item.mod_id.clone(),
                                target: entry.id.clone(),
                                state: if disabled {
                                    DependencyState::Disabled
                                } else {
                                    DependencyState::Missing
                                },
                                message: if disabled {
                                    "依赖已在播放集中但未启用".to_string()
                                } else {
                                    "依赖尚未启用或尚未加入播放集".to_string()
                                },
                            });
                        }
                    }
                }
            }
        }
        let mut cycle_owners = BTreeSet::new();
        for item in ordered.iter().filter(|item| item.enabled) {
            let origin = key(&item.mod_id);
            let mut visited = HashSet::new();
            self.walk_cycle(&origin, &origin, library, &enabled_keys, &mut visited, &mut cycle_owners);
        }
        for owner in cycle_owners {
            issues.push(DependencyIssue {
                mod_id: owner.clone(),
                target: owner,
                state: DependencyState::Cycle,
                message: "依赖成环，需手动调整顺序或禁用其中一项".to_string(),
            });
        }
        issues.sort_by(|left, right| {
            (key(&left.mod_id), key(&left.target), left.state.clone() as u8)
                .cmp(&(key(&right.mod_id), key(&right.target), right.state.clone() as u8))
        });
        issues.dedup();
        issues
    }

    fn walk_cycle(
        &self,
        origin: &str,
        current: &str,
        library: &[ModEntry],
        enabled: &HashSet<String>,
        visited: &mut HashSet<String>,
        cycles: &mut BTreeSet<String>,
    ) {
        for dependency in self.dependencies_of(current) {
            let Some(position) = self.resolve_dependency(dependency, library) else {
                continue;
            };
            let target = key(&library[position].id);
            if !enabled.contains(&target) {
                continue;
            }
            if target == origin {
                cycles.insert(origin.to_string());
                continue;
            }
            if visited.insert(target.clone()) {
                self.walk_cycle(origin, &target, library, enabled, visited, cycles);
            }
        }
    }

}

fn workshop_keys(value: &str) -> Vec<String> {
    let lower = key(value);
    let digits = normalized_reference(&lower)
        .trim_start_matches("ugc_")
        .trim_start_matches("steam_")
        .to_string();
    if digits.is_empty() || !digits.chars().all(|ch| ch.is_ascii_digit()) {
        return Vec::new();
    }
    let without_zeros = digits.trim_start_matches('0').to_string();
    let without_zeros = if without_zeros.is_empty() {
        "0".to_string()
    } else {
        without_zeros
    };
    if without_zeros == digits {
        vec![digits]
    } else {
        vec![digits, without_zeros]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateRow {
    pub local_index: usize,
    pub mod_id: String,
    pub name: String,
    pub version: String,
    pub supported_version: String,
    pub workshop_id: Option<String>,
    pub source: ModSource,
    pub checked: bool,
}

pub fn ordered_mods(mods: &[PlaySetMod]) -> Vec<PlaySetMod> {
    let mut ordered = mods.to_vec();
    ordered.sort_by_key(|item| item.position);
    ordered
}

pub fn normalize_set(set: &PlaySet) -> PlaySet {
    let mut next = set.clone();
    next.mods = ordered_mods(&set.mods);
    renumber(&mut next.mods);
    next
}

pub fn renumber(mods: &mut [PlaySetMod]) {
    for (position, item) in mods.iter_mut().enumerate() {
        item.position = position;
    }
}

pub fn insert_many_at(
    mods: Vec<PlaySetMod>,
    mod_ids: &[String],
    index: usize,
    enabled: bool,
) -> (Vec<PlaySetMod>, Vec<String>) {
    let mut next = mods;
    let at = index.min(next.len());
    let mut added = Vec::new();
    let mut cursor = at;
    for mod_id in mod_ids {
        if mod_id.trim().is_empty()
            || next
                .iter()
                .any(|item| key(&item.mod_id) == key(mod_id))
        {
            continue;
        }
        next.insert(
            cursor.min(next.len()),
            PlaySetMod {
                mod_id: mod_id.clone(),
                enabled,
                position: cursor,
            },
        );
        cursor += 1;
        added.push(mod_id.clone());
        renumber(&mut next);
    }
    (next, added)
}

pub fn candidate_rows(
    library: &[ModEntry],
    set: &PlaySet,
    query: &str,
    translations: &HashMap<String, String>,
    checked: &BTreeSet<String>,
) -> Vec<CandidateRow> {
    let members: HashSet<String> = set.mods.iter().map(|item| key(&item.mod_id)).collect();
    let mut seen = HashSet::new();
    library
        .iter()
        .enumerate()
        .filter(|(_, entry)| super::super::layout::can_add(entry))
        .filter(|(_, entry)| !members.contains(&key(&entry.id)))
        .filter(|(_, entry)| seen.insert(key(&entry.id)))
        .filter(|(_, entry)| {
            let translated = translations
                .get(&entry.name)
                .or_else(|| translations.get(&key(&entry.name)))
                .map(String::as_str);
            matches_query(entry, query, translated)
        })
        .map(|(local_index, entry)| CandidateRow {
            local_index,
            mod_id: entry.id.clone(),
            name: if entry.name.trim().is_empty() {
                safe_row_name(&entry.id)
            } else {
                entry.name.clone()
            },
            version: entry.version.clone(),
            supported_version: entry.supported_version.clone(),
            workshop_id: entry.workshop_id.clone(),
            source: entry.source,
            checked: checked.contains(&key(&entry.id)),
        })
        .collect()
}

pub fn matches_query(entry: &ModEntry, query: &str, translation: Option<&str>) -> bool {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    entry.name.to_lowercase().contains(&needle)
        || translation
            .is_some_and(|text| text.to_lowercase().contains(&needle))
        || entry.id.to_lowercase().contains(&needle)
        || normalized_reference(&entry.id).contains(&needle)
        || entry.version.to_lowercase().contains(&needle)
        || entry.supported_version.to_lowercase().contains(&needle)
        || entry.description.to_lowercase().contains(&needle)
        || entry
            .tags
            .iter()
            .any(|tag| tag.to_lowercase().contains(&needle))
        || entry
            .workshop_id
            .as_deref()
            .is_some_and(|id| id.to_lowercase().contains(&needle))
        || source_label(entry.source, false)
            .to_lowercase()
            .contains(&needle)
        || source_label(entry.source, true)
            .to_lowercase()
            .contains(&needle)
}

pub fn source_label(source: ModSource, english: bool) -> &'static str {
    match (source, english) {
        (ModSource::Local, false) => "本地",
        (ModSource::Local, true) => "Local",
        (ModSource::Workshop, false) => "工坊",
        (ModSource::Workshop, true) => "Workshop",
        (ModSource::Registered, false) => "已注册",
        (ModSource::Registered, true) => "Registered",
        (ModSource::BuiltIn, false) => "内置",
        (ModSource::BuiltIn, true) => "Built-in",
    }
}

pub fn safe_row_name(mod_id: &str) -> String {
    let trimmed = mod_id.trim();
    if trimmed.is_empty() || looks_like_uuid(trimmed) {
        "未安装或已失效的 Mod".to_string()
    } else {
        trimmed.to_string()
    }
}

fn looks_like_uuid(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.len() == 36
        && trimmed.chars().enumerate().all(|(index, ch)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                ch == '-'
            } else {
                ch.is_ascii_hexdigit()
            }
        })
}

#[cfg(test)]
mod interaction_model_tests {
    use super::*;
    use crate::contracts::ModSource;
    use std::collections::HashMap;

    fn library_mod(id: &str, name: &str, workshop: Option<&str>) -> ModEntry {
        ModEntry {
            id: id.to_string(),
            game_id: "ck3".to_string(),
            name: name.to_string(),
            version: "1.0".to_string(),
            supported_version: "1.15.*".to_string(),
            path: None,
            archive_path: None,
            thumbnail_path: None,
            size_bytes: 0,
            workshop_id: workshop.map(str::to_string),
            source: if workshop.is_some() {
                ModSource::Workshop
            } else {
                ModSource::Local
            },
            description: "中文描述".to_string(),
            tags: vec!["Overhaul".to_string()],
            enabled: false,
            in_playset: false,
            unregistered: false,
            warning: None,
        }
    }

    fn set(mods: &[(&str, bool)]) -> PlaySet {
        PlaySet {
            id: "set-1".to_string(),
            game_id: "ck3".to_string(),
            name: "My set".to_string(),
            active: false,
            mods: mods
                .iter()
                .enumerate()
                .map(|(position, (id, enabled))| PlaySetMod {
                    mod_id: (*id).to_string(),
                    enabled: *enabled,
                    position,
                })
                .collect(),
            disabled_dlcs: Vec::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn candidate_search_hits_chinese_english_desc_and_workshop_id_without_members() {
        let library = vec![
            library_mod("mod/a.mod", "Alpha", Some("123456")),
            library_mod("mod/b.mod", "测试模组", Some("987654")),
            library_mod("mod/c.mod", "Gamma", None),
        ];
        let set = set(&[("mod/a.mod", false)]);
        let translations = HashMap::new();
        for query in ["alpha", "中文", "987654", "workshop", "overhaul", "mod/b"] {
            let rows = candidate_rows(&library, &set, query, &translations, &BTreeSet::new());
            assert!(rows.iter().all(|row| row.mod_id != "mod/a.mod"));
        }
        for query in ["中文", "987654", "workshop", "overhaul", "mod/b"] {
            let rows = candidate_rows(&library, &set, query, &translations, &BTreeSet::new());
            assert!(
                !rows.is_empty(),
                "query {query} should hit at least one row"
            );
        }
        assert!(candidate_rows(&library, &set, "alpha", &translations, &BTreeSet::new()).is_empty());
        let rows = candidate_rows(&library, &set, "测试", &translations, &BTreeSet::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].mod_id, "mod/b.mod");
    }

    #[test]
    fn candidates_only_list_not_added_and_keep_disabled_members_out() {
        let library = vec![
            library_mod("mod/a.mod", "Alpha", None),
            library_mod("mod/b.mod", "Beta", None),
        ];
        let rows = candidate_rows(
            &library,
            &set(&[("mod/a.mod", false)]),
            "",
            &HashMap::new(),
            &BTreeSet::new(),
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].mod_id, "mod/b.mod");
    }

    #[test]
    fn insert_many_preserves_order_at_real_position_and_skips_existing() {
        let base = set(&[("a", true), ("b", false)]).mods;
        let (next, added) = insert_many_at(
            base,
            &["x".to_string(), "b".to_string(), "y".to_string()],
            1,
            false,
        );
        assert_eq!(added, vec!["x".to_string(), "y".to_string()]);
        assert_eq!(
            next.iter().map(|item| item.mod_id.as_str()).collect::<Vec<_>>(),
            vec!["a", "x", "y", "b"]
        );
        assert_eq!(next.iter().map(|item| item.position).collect::<Vec<_>>(), vec![0, 1, 2, 3]);
        assert!(!next[1].enabled && !next[2].enabled);
    }

    #[test]
    fn dependency_diagnostics_distinguish_missing_disabled_satisfied_and_cycle() {
        let library = vec![
            library_mod("A", "A", None),
            library_mod("B", "B", None),
            library_mod("C", "C", None),
            library_mod("D", "D", None),
        ];
        let deps = |entry: &ModEntry| match entry.id.as_str() {
            "A" => vec!["B".to_string()],
            "B" => vec!["C".to_string(), "missing".to_string()],
            "C" => vec!["B".to_string()],
            _ => Vec::new(),
        };
        let index = LibraryIndex::build(&library, deps);
        let clean = index.dependency_issues(
            &set(&[("A", true), ("B", true), ("C", true)]),
            &library,
        );
        assert_eq!(clean.iter().filter(|issue| issue.state == DependencyState::Missing).count(), 1);
        assert_eq!(clean.iter().filter(|issue| issue.state == DependencyState::Cycle).count(), 2);
        let disabled = index.dependency_issues(&set(&[("A", true), ("B", false)]), &library);
        assert!(disabled
            .iter()
            .any(|issue| issue.state == DependencyState::Disabled && issue.mod_id == "A"));
        let satisfied = index.dependency_issues(&set(&[("A", true), ("B", true)]), &library);
        assert!(!satisfied
            .iter()
            .any(|issue| issue.mod_id == "A" && issue.target == "B"));
    }

}
