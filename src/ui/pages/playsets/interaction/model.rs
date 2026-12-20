//! Pure playset interaction model.
//!
//! Everything here is derived from the already loaded `ModEntry` rows and the
//! selected `PlaySet`. There is no filesystem access and no GPUI dependency.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::contracts::{ModEntry, ModSource, PlaySet, PlaySetMod};
use crate::playsets::{diff_playset, ModDiffOptions, ModDiffState};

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelinkCandidate {
    pub local_index: usize,
    pub mod_id: String,
    pub name: String,
    pub version: String,
    pub workshop_id: Option<String>,
    pub reason: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelinkPrompt {
    pub old_mod_id: String,
    pub candidates: Vec<RelinkCandidate>,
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

    pub fn relink_candidates(&self, old_mod_id: &str, library: &[ModEntry]) -> Vec<RelinkCandidate> {
        fn add(found: &mut Vec<(usize, &'static str)>, position: usize, reason: &'static str) {
            if !found.iter().any(|(existing, _)| *existing == position) {
                found.push((position, reason));
            }
        }
        let mut found: Vec<(usize, &'static str)> = Vec::new();
        if let Some(position) = self.position(old_mod_id) {
            add(&mut found, position, "匹配注册 ID");
        } else if old_mod_id.to_ascii_lowercase().ends_with(".mod") {
            if let Some(list) = self.by_trimmed_id.get(&normalized_reference(old_mod_id)) {
                for position in list {
                    add(&mut found, *position, "匹配注册 ID（忽略前缀/后缀）");
                }
            }
        }
        if found.is_empty() {
            for variant in workshop_keys(old_mod_id) {
                if let Some(list) = self.by_workshop.get(&variant) {
                    for position in list {
                        add(&mut found, *position, "匹配工坊 ID");
                    }
                }
            }
        }
        if found.is_empty() {
            if let Some(list) = self.by_name.get(&key(old_mod_id)) {
                for position in list {
                    add(&mut found, *position, "名称完全一致");
                }
            }
        }
        found
            .into_iter()
            .filter_map(|(position, reason)| {
                let entry = library.get(position)?;
                Some(RelinkCandidate {
                    local_index: position,
                    mod_id: entry.id.clone(),
                    name: entry.name.clone(),
                    version: entry.version.clone(),
                    workshop_id: entry.workshop_id.clone(),
                    reason,
                })
            })
            .collect()
    }

    pub fn dependency_hints_for_add(&self, set: &PlaySet, mod_ids: &[String], library: &[ModEntry]) -> Vec<DependencyIssue> {
        let mut prospective = set.clone();
        let len = prospective.mods.len();
        prospective.mods = insert_many_at(prospective.mods, mod_ids, len, true).0;
        self.dependency_issues(&prospective, library)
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRow {
    pub position: usize,
    pub mod_id: String,
    pub display_name: String,
    pub version: String,
    pub supported_version: String,
    pub enabled: bool,
    pub checked: bool,
    pub local_index: Option<usize>,
    pub state: ModDiffState,
    pub issue: Option<String>,
    pub dependency_issue_count: usize,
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

pub fn insert_at(mods: Vec<PlaySetMod>, mod_id: &str, index: usize, enabled: bool) -> Vec<PlaySetMod> {
    insert_many_at(mods, &[mod_id.to_string()], index, enabled).0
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MovePosition {
    Start,
    Before(String),
    After(String),
    End,
}

pub fn move_group(
    mods: &[PlaySetMod],
    moving_keys: &HashSet<String>,
    target: &MovePosition,
) -> Option<Vec<PlaySetMod>> {
    let ordered = ordered_mods(mods);
    let mut moving = Vec::new();
    let mut remaining = Vec::new();
    for item in ordered.iter().cloned() {
        if moving_keys.contains(&key(&item.mod_id)) {
            moving.push(item);
        } else {
            remaining.push(item);
        }
    }
    if moving.is_empty() {
        return None;
    }
    let insert_at = match target {
        MovePosition::Start => 0,
        MovePosition::End => remaining.len(),
        MovePosition::Before(target_id) | MovePosition::After(target_id) => {
            let target_key = key(target_id);
            if moving.iter().any(|item| key(&item.mod_id) == target_key) {
                return None;
            }
            let position = remaining
                .iter()
                .position(|item| key(&item.mod_id) == target_key)?;
            match target {
                MovePosition::Before(_) => position,
                MovePosition::After(_) => position + 1,
                _ => unreachable!(),
            }
        }
    };
    remaining.splice(insert_at..insert_at, moving);
    let before: Vec<String> = ordered.iter().map(|item| key(&item.mod_id)).collect();
    let after: Vec<String> = remaining.iter().map(|item| key(&item.mod_id)).collect();
    if before == after {
        return None;
    }
    renumber(&mut remaining);
    Some(remaining)
}

pub fn member_rows(
    library: &[ModEntry],
    set: &PlaySet,
    options: &ModDiffOptions,
    issues: &[DependencyIssue],
    selected: &BTreeSet<String>,
) -> Vec<MemberRow> {
    diff_playset(library, set, options)
        .entries
        .into_iter()
        .map(|entry| {
            let local = entry.local_index.and_then(|index| library.get(index));
            let display_name = local
                .map(|value| value.name.clone())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| safe_row_name(&entry.mod_id));
            let issue = match entry.state {
                ModDiffState::InSync | ModDiffState::Disabled => None,
                ModDiffState::Missing => Some("未在 Mod 库找到此条目".to_string()),
                ModDiffState::VersionMismatch => Some(format!(
                    "版本与播放集记录不同（记录 {}，本地 {}）",
                    entry.recorded_version.as_deref().unwrap_or("未知"),
                    entry.local_version
                )),
                ModDiffState::Unknown => Some("存在多个本地匹配，无法自动确定".to_string()),
            };
            let dependency_issue_count = issues
                .iter()
                .filter(|issue| key(&issue.mod_id) == key(&entry.mod_id))
                .count();
            MemberRow {
                position: entry.position,
                mod_id: entry.mod_id.clone(),
                display_name,
                version: entry.local_version.clone(),
                supported_version: entry.local_supported_version.clone(),
                enabled: entry.enabled_in_playset,
                checked: selected.contains(&key(&entry.mod_id)),
                local_index: entry.local_index,
                state: entry.state,
                issue,
                dependency_issue_count,
            }
        })
        .collect()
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
    fn drop_before_after_end_moves_checked_group_in_member_order() {
        let mods = set(&[("a", true), ("b", true), ("c", true), ("d", false)]).mods;
        let moving: HashSet<String> = ["a".to_string(), "b".to_string()].into_iter().collect();
        let moved = move_group(&mods, &moving, &MovePosition::After("c".to_string())).unwrap();
        assert_eq!(
            moved.iter().map(|item| item.mod_id.as_str()).collect::<Vec<_>>(),
            vec!["c", "a", "b", "d"]
        );
        let bottom = move_group(&mods, &moving, &MovePosition::End).unwrap();
        assert_eq!(
            bottom.iter().map(|item| item.mod_id.as_str()).collect::<Vec<_>>(),
            vec!["c", "d", "a", "b"]
        );
        assert!(move_group(&mods, &moving, &MovePosition::After("b".to_string())).is_none());
        assert!(move_group(&mods, &moving, &MovePosition::Start).is_none());
        assert!(move_group(&mods, &moving, &MovePosition::Before("c".to_string())).is_none());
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

    #[test]
    fn relink_uses_normalized_or_workshop_id_and_never_guesses_substring() {
        let library = vec![
            library_mod("mod/12345.mod", "New Workshop Name", Some("12345")),
            library_mod("mod/local.mod", "Exact Name", None),
            library_mod("mod/x.mod", "别称", None),
        ];
        let index = LibraryIndex::build(&library, |_| Vec::new());
        let workshop = index.relink_candidates("mod/ugc_12345.mod", &library);
        assert_eq!(workshop.len(), 1);
        assert_eq!(workshop[0].mod_id, "mod/12345.mod");
        assert_eq!(workshop[0].reason, "匹配工坊 ID");
        let exact = index.relink_candidates("mod/local.mod", &library);
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].mod_id, "mod/local.mod");
        assert!(index.relink_candidates("Exact", &library).is_empty());
    }
}
