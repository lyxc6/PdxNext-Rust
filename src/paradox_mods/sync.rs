use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub use super::Platform;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaysetEntry {
    pub platform: Platform,
    pub id: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaysetSnapshot {
    pub entries: Vec<PlaysetEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncBinding {
    pub account_id: String,
    pub game_id: String,
    pub local_playset_id: String,
    pub cloud_playset_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncBaseline {
    pub local: PlaysetSnapshot,
    pub cloud: PlaysetSnapshot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryState {
    pub present: bool,
    pub enabled: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SyncConflict {
    Entry {
        platform: Platform,
        id: String,
        baseline: EntryState,
        local: EntryState,
        cloud: EntryState,
    },
    Order {
        baseline: Vec<String>,
        local: Vec<String>,
        cloud: Vec<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictResolution {
    KeepLocal,
    UseCloud,
    Defer,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncMerge {
    pub binding: SyncBinding,
    pub local: PlaysetSnapshot,
    pub cloud: PlaysetSnapshot,
    pub baseline: SyncBaseline,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPlan {
    pub binding: SyncBinding,
    pub baseline: SyncBaseline,
    pub local: PlaysetSnapshot,
    pub cloud: PlaysetSnapshot,
    pub conflicts: Vec<SyncConflict>,
    pub resolution_options: Vec<ConflictResolution>,
    pub merged: Option<SyncMerge>,
}

impl SyncPlan {
    pub fn has_conflicts(&self) -> bool {
        !self.conflicts.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncDecision {
    Merged(SyncMerge),
    Unchanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotOrigin {
    BaselineLocal,
    BaselineCloud,
    Local,
    Cloud,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncError {
    MissingBindingField(&'static str),
    DuplicateEntry {
        snapshot: SnapshotOrigin,
        platform: Platform,
        id: String,
    },
    CloudOnlyAcceptsParadox {
        snapshot: SnapshotOrigin,
        platform: Platform,
        id: String,
    },
    BaselineMismatch,
}

impl fmt::Display for SyncError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingBindingField(field) => {
                write!(formatter, "sync binding field `{field}` is empty")
            }
            Self::DuplicateEntry {
                snapshot,
                platform,
                id,
            } => write!(
                formatter,
                "duplicate {platform:?} entry `{id}` in {snapshot:?}"
            ),
            Self::CloudOnlyAcceptsParadox {
                snapshot,
                platform,
                id,
            } => write!(
                formatter,
                "cloud snapshot {snapshot:?} cannot contain {platform:?} entry `{id}`"
            ),
            Self::BaselineMismatch => {
                formatter.write_str("baseline local and cloud Paradox entries differ")
            }
        }
    }
}

impl std::error::Error for SyncError {}

fn validate_binding(binding: &SyncBinding) -> Result<(), SyncError> {
    let fields = [
        ("account_id", &binding.account_id),
        ("game_id", &binding.game_id),
        ("local_playset_id", &binding.local_playset_id),
        ("cloud_playset_id", &binding.cloud_playset_id),
    ];
    for (name, value) in fields {
        if value.trim().is_empty() {
            return Err(SyncError::MissingBindingField(name));
        }
    }
    Ok(())
}

fn validate_entries(
    snapshot: &PlaysetSnapshot,
    origin: SnapshotOrigin,
    cloud_only: bool,
) -> Result<(), SyncError> {
    let mut seen = BTreeSet::new();
    for entry in &snapshot.entries {
        if cloud_only && entry.platform != Platform::Paradox {
            return Err(SyncError::CloudOnlyAcceptsParadox {
                snapshot: origin,
                platform: entry.platform,
                id: entry.id.clone(),
            });
        }
        if !seen.insert((entry.platform, entry.id.as_str())) {
            return Err(SyncError::DuplicateEntry {
                snapshot: origin,
                platform: entry.platform,
                id: entry.id.clone(),
            });
        }
    }
    Ok(())
}

fn paradox_projection(snapshot: &PlaysetSnapshot) -> PlaysetSnapshot {
    PlaysetSnapshot {
        entries: snapshot
            .entries
            .iter()
            .filter(|entry| entry.platform == Platform::Paradox)
            .cloned()
            .collect(),
    }
}

fn state_of(entries: &[PlaysetEntry], id: &str) -> Option<bool> {
    entries
        .iter()
        .find(|entry| entry.platform == Platform::Paradox && entry.id == id)
        .map(|entry| entry.enabled)
}

fn entry_state(state: Option<bool>) -> EntryState {
    EntryState {
        present: state.is_some(),
        enabled: state,
    }
}

fn resolve_entry_state(
    base: Option<bool>,
    local: Option<bool>,
    cloud: Option<bool>,
) -> Result<Option<bool>, ()> {
    let local_changed = local != base;
    let cloud_changed = cloud != base;
    if !local_changed {
        return Ok(cloud);
    }
    if !cloud_changed || local == cloud {
        return Ok(local);
    }
    Err(())
}

fn ordered_baseline_ids(baseline: &[PlaysetEntry]) -> Vec<String> {
    baseline.iter().map(|entry| entry.id.clone()).collect()
}

fn baseline_residual_order(
    base_ids: &[String],
    side_entries: &[PlaysetEntry],
    known: &BTreeMap<String, Option<bool>>,
) -> Vec<String> {
    let side_ids: BTreeSet<&str> = side_entries
        .iter()
        .filter(|entry| entry.platform == Platform::Paradox)
        .map(|entry| entry.id.as_str())
        .collect();
    base_ids
        .iter()
        .filter(|id| known.contains_key(id.as_str()) && side_ids.contains(id.as_str()))
        .cloned()
        .collect()
}

fn side_baseline_order(
    side_entries: &[PlaysetEntry],
    base_ids: &BTreeSet<&str>,
    known: &BTreeMap<String, Option<bool>>,
) -> Vec<String> {
    side_entries
        .iter()
        .filter(|entry| {
            entry.platform == Platform::Paradox
                && base_ids.contains(entry.id.as_str())
                && known.contains_key(&entry.id)
        })
        .map(|entry| entry.id.clone())
        .collect()
}

fn resolve_order(
    baseline_local: &[PlaysetEntry],
    baseline_cloud: &[PlaysetEntry],
    local_entries: &[PlaysetEntry],
    cloud_entries: &[PlaysetEntry],
    known: &BTreeMap<String, Option<bool>>,
) -> Result<(Vec<String>, Vec<String>), SyncConflict> {
    let base_ids = ordered_baseline_ids(baseline_cloud);
    let local_base_ids = ordered_baseline_ids(baseline_local);
    let base_set: BTreeSet<&str> = base_ids.iter().map(String::as_str).collect();
    let local_base_order = side_baseline_order(local_entries, &base_set, known);
    let cloud_base_order = side_baseline_order(cloud_entries, &base_set, known);
    let local_reordered =
        local_base_order != baseline_residual_order(&local_base_ids, local_entries, known);
    let cloud_reordered =
        cloud_base_order != baseline_residual_order(&base_ids, cloud_entries, known);

    match (local_reordered, cloud_reordered) {
        (false, false) => Ok((local_base_order, cloud_base_order)),
        (true, false) => Ok((local_base_order.clone(), local_base_order)),
        (false, true) => Ok((cloud_base_order.clone(), cloud_base_order)),
        (true, true) if local_base_order == cloud_base_order => {
            Ok((local_base_order, cloud_base_order))
        }
        (true, true) => Err(SyncConflict::Order {
            baseline: base_ids,
            local: local_entries
                .iter()
                .filter(|entry| entry.platform == Platform::Paradox)
                .map(|entry| entry.id.clone())
                .collect(),
            cloud: cloud_entries.iter().map(|entry| entry.id.clone()).collect(),
        }),
    }
}

fn merge_order(
    baseline_ids: &[String],
    winner_order: Vec<String>,
    local_entries: &[PlaysetEntry],
    cloud_entries: &[PlaysetEntry],
    resolved: &BTreeMap<String, Option<bool>>,
) -> Vec<String> {
    let base_set: BTreeSet<&str> = baseline_ids.iter().map(String::as_str).collect();
    let mut merged = winner_order
        .into_iter()
        .filter(|id| matches!(resolved.get(id), Some(Some(_))))
        .collect::<Vec<_>>();
    for entries in [local_entries, cloud_entries] {
        for entry in entries {
            if entry.platform == Platform::Paradox
                && !base_set.contains(entry.id.as_str())
                && matches!(resolved.get(&entry.id), Some(Some(_)))
                && !merged.contains(&entry.id)
            {
                merged.push(entry.id.clone());
            }
        }
    }
    merged
}

fn apply_with_slots(local: &PlaysetSnapshot, desired: &[PlaysetEntry]) -> PlaysetSnapshot {
    let local_paradox_ids: BTreeSet<&str> = local
        .entries
        .iter()
        .filter(|entry| entry.platform == Platform::Paradox)
        .map(|entry| entry.id.as_str())
        .collect();
    let desired_ids: BTreeSet<&str> = desired.iter().map(|entry| entry.id.as_str()).collect();
    let survivors: Vec<&PlaysetEntry> = desired
        .iter()
        .filter(|entry| local_paradox_ids.contains(entry.id.as_str()))
        .collect();
    let mut survivor_slot = 0;
    let mut entries = Vec::with_capacity(local.entries.len() + desired.len());
    for entry in &local.entries {
        if entry.platform != Platform::Paradox {
            entries.push(entry.clone());
        } else if desired_ids.contains(entry.id.as_str()) {
            entries.push(survivors[survivor_slot].clone());
            survivor_slot += 1;
        }
    }
    entries.extend(
        desired
            .iter()
            .filter(|entry| !local_paradox_ids.contains(entry.id.as_str()))
            .cloned(),
    );
    PlaysetSnapshot { entries }
}

fn build_merge(binding: &SyncBinding, local: PlaysetSnapshot, cloud: PlaysetSnapshot) -> SyncMerge {
    SyncMerge {
        binding: binding.clone(),
        baseline: SyncBaseline {
            local: local.clone(),
            cloud: cloud.clone(),
        },
        local,
        cloud,
    }
}

fn projected_states(snapshot: &PlaysetSnapshot) -> BTreeMap<&str, bool> {
    snapshot
        .entries
        .iter()
        .filter(|entry| entry.platform == Platform::Paradox)
        .map(|entry| (entry.id.as_str(), entry.enabled))
        .collect()
}

pub fn plan_sync(
    binding: &SyncBinding,
    baseline: &SyncBaseline,
    local: &PlaysetSnapshot,
    cloud: &PlaysetSnapshot,
) -> Result<SyncPlan, SyncError> {
    validate_binding(binding)?;
    validate_entries(&baseline.local, SnapshotOrigin::BaselineLocal, false)?;
    validate_entries(&baseline.cloud, SnapshotOrigin::BaselineCloud, true)?;
    validate_entries(local, SnapshotOrigin::Local, false)?;
    validate_entries(cloud, SnapshotOrigin::Cloud, true)?;
    if projected_states(&baseline.local) != projected_states(&baseline.cloud) {
        return Err(SyncError::BaselineMismatch);
    }

    let base_entries = &baseline.cloud.entries;
    let local_entries = &local.entries;
    let cloud_entries = &cloud.entries;
    let base_ids = ordered_baseline_ids(base_entries);
    let base_set: BTreeSet<&str> = base_ids.iter().map(String::as_str).collect();
    let mut keys = base_ids.clone();
    for entries in [local_entries, cloud_entries] {
        for entry in entries {
            if entry.platform == Platform::Paradox
                && !base_set.contains(entry.id.as_str())
                && !keys.contains(&entry.id)
            {
                keys.push(entry.id.clone());
            }
        }
    }

    let mut conflicts = Vec::new();
    let mut resolved: BTreeMap<String, Option<bool>> = BTreeMap::new();
    for id in &keys {
        let base = state_of(base_entries, id);
        let local_state = state_of(local_entries, id);
        let cloud_state = state_of(cloud_entries, id);
        match resolve_entry_state(base, local_state, cloud_state) {
            Ok(state) => {
                resolved.insert(id.clone(), state);
            }
            Err(()) => conflicts.push(SyncConflict::Entry {
                platform: Platform::Paradox,
                id: id.clone(),
                baseline: entry_state(base),
                local: entry_state(local_state),
                cloud: entry_state(cloud_state),
            }),
        }
    }
    let known_states: BTreeMap<String, Option<bool>> = resolved
        .iter()
        .filter_map(|(id, state)| state.map(|enabled| (id.clone(), Some(enabled))))
        .collect();
    let base_local = paradox_projection(&baseline.local);
    let orders = match resolve_order(
        &base_local.entries,
        base_entries,
        local_entries,
        cloud_entries,
        &known_states,
    ) {
        Ok(orders) => Some(orders),
        Err(conflict) => {
            conflicts.push(conflict);
            None
        }
    };

    let merged = orders
        .filter(|_| conflicts.is_empty())
        .map(|(local_order, cloud_order)| {
            let merge_entries = |order| {
                merge_order(&base_ids, order, local_entries, cloud_entries, &resolved)
                    .into_iter()
                    .filter_map(|id| {
                        resolved
                            .get(&id)
                            .copied()
                            .flatten()
                            .map(|enabled| PlaysetEntry {
                                platform: Platform::Paradox,
                                id,
                                enabled,
                            })
                    })
                    .collect::<Vec<_>>()
            };
            let original_order: Vec<_> = local_entries
                .iter()
                .filter(|entry| {
                    entry.platform == Platform::Paradox
                        && base_set.contains(entry.id.as_str())
                        && known_states.contains_key(&entry.id)
                })
                .map(|entry| entry.id.clone())
                .collect();
            let local_entries_merged = if local_order == original_order {
                let original_ids: BTreeSet<_> = local_entries
                    .iter()
                    .filter(|entry| entry.platform == Platform::Paradox)
                    .map(|entry| &entry.id)
                    .collect();
                let mut entries: Vec<_> = local_entries
                    .iter()
                    .filter(|entry| entry.platform == Platform::Paradox)
                    .filter_map(|entry| {
                        resolved
                            .get(&entry.id)
                            .copied()
                            .flatten()
                            .map(|enabled| PlaysetEntry {
                                enabled,
                                ..entry.clone()
                            })
                    })
                    .collect();
                entries.extend(
                    merge_entries(local_order)
                        .into_iter()
                        .filter(|entry| !original_ids.contains(&entry.id)),
                );
                entries
            } else {
                merge_entries(local_order)
            };
            let merged_local = apply_with_slots(local, &local_entries_merged);
            let merged_cloud = PlaysetSnapshot {
                entries: merge_entries(cloud_order),
            };
            build_merge(binding, merged_local, merged_cloud)
        });

    Ok(SyncPlan {
        binding: binding.clone(),
        baseline: baseline.clone(),
        local: local.clone(),
        cloud: cloud.clone(),
        conflicts,
        resolution_options: vec![
            ConflictResolution::KeepLocal,
            ConflictResolution::UseCloud,
            ConflictResolution::Defer,
        ],
        merged,
    })
}

pub fn resolve_sync(
    plan: &SyncPlan,
    resolution: ConflictResolution,
) -> Result<SyncDecision, SyncError> {
    if resolution == ConflictResolution::Defer {
        return Ok(SyncDecision::Unchanged);
    }
    if let Some(merged) = &plan.merged {
        return Ok(SyncDecision::Merged(merged.clone()));
    }
    match resolution {
        ConflictResolution::KeepLocal => {
            let cloud = paradox_projection(&plan.local);
            Ok(SyncDecision::Merged(build_merge(
                &plan.binding,
                plan.local.clone(),
                cloud,
            )))
        }
        ConflictResolution::UseCloud => {
            let local = apply_with_slots(&plan.local, &plan.cloud.entries);
            Ok(SyncDecision::Merged(build_merge(
                &plan.binding,
                local,
                plan.cloud.clone(),
            )))
        }
        ConflictResolution::Defer => Ok(SyncDecision::Unchanged),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steam(id: &str, enabled: bool) -> PlaysetEntry {
        PlaysetEntry {
            platform: Platform::Steam,
            id: id.to_string(),
            enabled,
        }
    }

    fn manual(id: &str, enabled: bool) -> PlaysetEntry {
        PlaysetEntry {
            platform: Platform::Manual,
            id: id.to_string(),
            enabled,
        }
    }

    fn paradox(id: &str, enabled: bool) -> PlaysetEntry {
        PlaysetEntry {
            platform: Platform::Paradox,
            id: id.to_string(),
            enabled,
        }
    }

    fn snapshot(entries: Vec<PlaysetEntry>) -> PlaysetSnapshot {
        PlaysetSnapshot { entries }
    }

    fn binding() -> SyncBinding {
        SyncBinding {
            account_id: "account-1".to_string(),
            game_id: "eu5".to_string(),
            local_playset_id: "local-1".to_string(),
            cloud_playset_id: "cloud-1".to_string(),
        }
    }

    fn baseline(local: Vec<PlaysetEntry>, cloud: Vec<PlaysetEntry>) -> SyncBaseline {
        SyncBaseline {
            local: snapshot(local),
            cloud: snapshot(cloud),
        }
    }

    fn ids(snapshot: &PlaysetSnapshot) -> Vec<(Platform, &str, bool)> {
        snapshot
            .entries
            .iter()
            .map(|entry| (entry.platform, entry.id.as_str(), entry.enabled))
            .collect()
    }

    #[test]
    fn cloud_reorder_preserves_other_platforms_in_their_slots() {
        let base_local = vec![
            steam("A", true),
            paradox("B", true),
            manual("C", false),
            paradox("D", false),
        ];
        let base_cloud = vec![paradox("B", true), paradox("D", false)];
        let local = snapshot(base_local.clone());
        let cloud = snapshot(vec![paradox("D", false), paradox("B", true)]);

        let plan = plan_sync(
            &binding(),
            &baseline(base_local, base_cloud.clone()),
            &local,
            &cloud,
        )
        .unwrap();
        assert!(!plan.has_conflicts());
        let merged = plan.merged.unwrap();
        assert_eq!(
            ids(&merged.local),
            vec![
                (Platform::Steam, "A", true),
                (Platform::Paradox, "D", false),
                (Platform::Manual, "C", false),
                (Platform::Paradox, "B", true),
            ]
        );
        assert_eq!(ids(&merged.cloud), ids(&cloud));
        assert_eq!(merged.baseline.cloud, merged.cloud);
        assert_eq!(merged.baseline.local, merged.local);
    }

    #[test]
    fn removal_frees_slots_and_additions_append_after_trailing_entries() {
        let base_local = vec![
            steam("A", true),
            paradox("B", true),
            manual("C", true),
            paradox("D", true),
        ];
        let base_cloud = vec![paradox("B", true), paradox("D", true)];
        let local = snapshot(base_local.clone());
        let cloud = snapshot(vec![paradox("D", true), paradox("E", false)]);

        let plan = plan_sync(
            &binding(),
            &baseline(base_local, base_cloud),
            &local,
            &cloud,
        )
        .unwrap();
        let merged = plan.merged.unwrap();
        assert_eq!(
            ids(&merged.local),
            vec![
                (Platform::Steam, "A", true),
                (Platform::Manual, "C", true),
                (Platform::Paradox, "D", true),
                (Platform::Paradox, "E", false),
            ]
        );
        assert_eq!(ids(&merged.cloud), ids(&cloud));
    }

    #[test]
    fn local_reorder_is_written_to_cloud_and_repeat_sync_is_idempotent() {
        let base_local = vec![
            steam("A", true),
            paradox("B", true),
            manual("C", true),
            paradox("D", false),
        ];
        let base_cloud = vec![paradox("B", true), paradox("D", false)];
        let local = snapshot(vec![
            steam("A", true),
            paradox("D", false),
            manual("C", true),
            paradox("B", true),
        ]);
        let cloud = snapshot(base_cloud.clone());
        let first = plan_sync(
            &binding(),
            &baseline(base_local.clone(), base_cloud),
            &local,
            &cloud,
        )
        .unwrap()
        .merged
        .unwrap();
        assert_eq!(
            ids(&first.cloud),
            vec![
                (Platform::Paradox, "D", false),
                (Platform::Paradox, "B", true),
            ]
        );
        assert_eq!(first.local, local);

        let second = plan_sync(&binding(), &first.baseline, &first.local, &first.cloud)
            .unwrap()
            .merged
            .unwrap();
        assert_eq!(second.local, first.local);
        assert_eq!(second.cloud, first.cloud);
    }

    #[test]
    fn incompatible_reorders_report_order_differences_and_all_choices() {
        let base_local = vec![paradox("A", true), paradox("B", true), paradox("C", true)];
        let local = snapshot(vec![
            steam("S", true),
            paradox("C", true),
            paradox("B", true),
            paradox("A", true),
        ]);
        let cloud = snapshot(vec![
            paradox("B", true),
            paradox("A", true),
            paradox("C", true),
        ]);
        let plan = plan_sync(
            &binding(),
            &baseline(base_local, base_local_cloud()),
            &local,
            &cloud,
        )
        .unwrap();
        assert_eq!(
            plan.resolution_options,
            vec![
                ConflictResolution::KeepLocal,
                ConflictResolution::UseCloud,
                ConflictResolution::Defer
            ]
        );
        assert_eq!(plan.conflicts.len(), 1);
        assert_eq!(
            plan.conflicts[0],
            SyncConflict::Order {
                baseline: vec!["A".into(), "B".into(), "C".into()],
                local: vec!["C".into(), "B".into(), "A".into()],
                cloud: vec!["B".into(), "A".into(), "C".into()],
            }
        );
        assert_eq!(
            resolve_sync(&plan, ConflictResolution::Defer).unwrap(),
            SyncDecision::Unchanged
        );

        let SyncDecision::Merged(keep_local) =
            resolve_sync(&plan, ConflictResolution::KeepLocal).unwrap()
        else {
            panic!("expected merged result");
        };
        assert_eq!(keep_local.local, local);
        assert_eq!(
            ids(&keep_local.cloud),
            vec![
                (Platform::Paradox, "C", true),
                (Platform::Paradox, "B", true),
                (Platform::Paradox, "A", true),
            ]
        );

        let SyncDecision::Merged(use_cloud) =
            resolve_sync(&plan, ConflictResolution::UseCloud).unwrap()
        else {
            panic!("expected merged result");
        };
        assert_eq!(use_cloud.cloud, cloud);
        assert_eq!(
            ids(&use_cloud.local),
            vec![
                (Platform::Steam, "S", true),
                (Platform::Paradox, "B", true),
                (Platform::Paradox, "A", true),
                (Platform::Paradox, "C", true),
            ]
        );
    }

    fn base_local_cloud() -> Vec<PlaysetEntry> {
        vec![paradox("A", true), paradox("B", true), paradox("C", true)]
    }

    #[test]
    fn removal_versus_enable_change_is_an_entry_conflict() {
        let base_local = vec![steam("S", true), paradox("A", true), manual("M", true)];
        let base_cloud = vec![paradox("A", true)];
        let local = snapshot(vec![steam("S", true), manual("M", true)]);
        let cloud = snapshot(vec![paradox("A", false)]);
        let plan = plan_sync(
            &binding(),
            &baseline(base_local.clone(), base_cloud),
            &local,
            &cloud,
        )
        .unwrap();
        assert_eq!(
            plan.conflicts,
            vec![SyncConflict::Entry {
                platform: Platform::Paradox,
                id: "A".into(),
                baseline: EntryState {
                    present: true,
                    enabled: Some(true),
                },
                local: EntryState {
                    present: false,
                    enabled: None,
                },
                cloud: EntryState {
                    present: true,
                    enabled: Some(false),
                },
            }]
        );
        let SyncDecision::Merged(use_cloud) =
            resolve_sync(&plan, ConflictResolution::UseCloud).unwrap()
        else {
            panic!("expected merged result");
        };
        assert_eq!(
            ids(&use_cloud.local),
            vec![
                (Platform::Steam, "S", true),
                (Platform::Manual, "M", true),
                (Platform::Paradox, "A", false),
            ]
        );
    }

    #[test]
    fn independent_enable_and_order_changes_merge_without_conflict() {
        let base_local = vec![
            steam("S", true),
            paradox("A", true),
            manual("M", true),
            paradox("B", true),
            paradox("C", true),
        ];
        let base_cloud = vec![paradox("A", true), paradox("B", true), paradox("C", true)];
        let local = snapshot(vec![
            steam("S", true),
            paradox("A", false),
            manual("M", true),
            paradox("B", true),
            paradox("C", true),
        ]);
        let cloud = snapshot(vec![
            paradox("C", true),
            paradox("B", true),
            paradox("A", true),
        ]);
        let merged = plan_sync(
            &binding(),
            &baseline(base_local, base_cloud),
            &local,
            &cloud,
        )
        .unwrap()
        .merged
        .unwrap();
        assert_eq!(
            ids(&merged.local),
            vec![
                (Platform::Steam, "S", true),
                (Platform::Paradox, "C", true),
                (Platform::Manual, "M", true),
                (Platform::Paradox, "B", true),
                (Platform::Paradox, "A", false),
            ]
        );
        assert_eq!(
            ids(&merged.cloud),
            vec![
                (Platform::Paradox, "C", true),
                (Platform::Paradox, "B", true),
                (Platform::Paradox, "A", false),
            ]
        );
    }

    #[test]
    fn additions_from_both_sides_are_appended_once() {
        let base_local = vec![steam("S", true), paradox("A", true), manual("M", true)];
        let base_cloud = vec![paradox("A", true)];
        let local = snapshot(vec![
            steam("S", true),
            paradox("A", true),
            manual("M", true),
            paradox("L", false),
            paradox("X", true),
        ]);
        let cloud = snapshot(vec![
            paradox("A", true),
            paradox("C", false),
            paradox("X", true),
        ]);
        let merged = plan_sync(
            &binding(),
            &baseline(base_local, base_cloud),
            &local,
            &cloud,
        )
        .unwrap()
        .merged
        .unwrap();
        assert_eq!(
            ids(&merged.local),
            vec![
                (Platform::Steam, "S", true),
                (Platform::Paradox, "A", true),
                (Platform::Manual, "M", true),
                (Platform::Paradox, "L", false),
                (Platform::Paradox, "X", true),
                (Platform::Paradox, "C", false),
            ]
        );
        assert_eq!(merged.baseline.cloud, merged.cloud);
    }

    #[test]
    fn same_numeric_id_on_different_platforms_is_not_a_duplicate() {
        let local = snapshot(vec![steam("4242", true), paradox("4242", false)]);
        let cloud = snapshot(vec![paradox("4242", false)]);
        let plan = plan_sync(
            &binding(),
            &baseline(local.entries.clone(), cloud.entries.clone()),
            &local,
            &cloud,
        )
        .unwrap();
        assert!(!plan.has_conflicts());
        assert_eq!(plan.merged.unwrap().local, local);
    }

    #[test]
    fn duplicate_ids_cloud_sources_and_invalid_bindings_are_rejected() {
        let valid = snapshot(vec![paradox("A", true)]);
        let duplicates = snapshot(vec![paradox("A", true), paradox("A", false)]);
        assert_eq!(
            plan_sync(
                &binding(),
                &baseline(valid.entries.clone(), valid.entries.clone()),
                &duplicates,
                &valid,
            ),
            Err(SyncError::DuplicateEntry {
                snapshot: SnapshotOrigin::Local,
                platform: Platform::Paradox,
                id: "A".into(),
            })
        );
        let mixed_cloud = snapshot(vec![steam("A", true)]);
        assert_eq!(
            plan_sync(
                &binding(),
                &baseline(valid.entries.clone(), valid.entries),
                &duplicates,
                &mixed_cloud,
            ),
            Err(SyncError::DuplicateEntry {
                snapshot: SnapshotOrigin::Local,
                platform: Platform::Paradox,
                id: "A".into(),
            })
        );
        let local = snapshot(vec![steam("S", true), paradox("A", true)]);
        let cloud = snapshot(vec![paradox("A", true)]);
        assert_eq!(
            plan_sync(
                &binding(),
                &baseline(local.entries.clone(), cloud.entries),
                &local,
                &mixed_cloud,
            ),
            Err(SyncError::CloudOnlyAcceptsParadox {
                snapshot: SnapshotOrigin::Cloud,
                platform: Platform::Steam,
                id: "A".into(),
            })
        );
        let mut invalid_binding = binding();
        invalid_binding.cloud_playset_id = " ".into();
        assert_eq!(
            plan_sync(
                &invalid_binding,
                &baseline(local.entries.clone(), vec![paradox("A", true)]),
                &local,
                &snapshot(vec![paradox("A", true)]),
            ),
            Err(SyncError::MissingBindingField("cloud_playset_id"))
        );
        assert_eq!(
            plan_sync(
                &binding(),
                &baseline(vec![paradox("A", true)], vec![paradox("A", false)]),
                &snapshot(vec![paradox("A", true)]),
                &snapshot(vec![paradox("A", false)]),
            ),
            Err(SyncError::BaselineMismatch)
        );
    }

    #[test]
    fn serde_keeps_platforms_conflict_kinds_and_explicit_resolution_choices() {
        let conflict = SyncConflict::Entry {
            platform: Platform::Paradox,
            id: "53:northroads".into(),
            baseline: entry_state(Some(true)),
            local: entry_state(None),
            cloud: entry_state(Some(false)),
        };
        let text = serde_json::to_string(&conflict).unwrap();
        assert!(text.contains("\"kind\":\"entry\""));
        assert!(text.contains("\"platform\":\"paradox\""));
        assert_eq!(
            serde_json::from_str::<SyncConflict>(&text).unwrap(),
            conflict
        );
        assert_eq!(
            serde_json::to_string(&ConflictResolution::KeepLocal).unwrap(),
            "\"keep_local\""
        );
        assert_eq!(
            serde_json::from_str::<Platform>("\"steam\"").unwrap(),
            Platform::Steam
        );
    }

    #[test]
    fn non_paradox_entry_cannot_mask_a_paradox_entry_with_the_same_id() {
        let local = snapshot(vec![steam("A", true)]);
        let cloud = snapshot(vec![paradox("A", false)]);
        let plan = plan_sync(
            &binding(),
            &baseline(
                vec![steam("A", true), paradox("A", true)],
                vec![paradox("A", true)],
            ),
            &local,
            &cloud,
        )
        .unwrap();
        assert_eq!(plan.conflicts.len(), 1);
        let merged = resolve_sync(&plan, ConflictResolution::UseCloud).unwrap();
        let SyncDecision::Merged(merged) = merged else {
            panic!("expected merged result");
        };
        assert_eq!(
            ids(&merged.local),
            vec![
                (Platform::Steam, "A", true),
                (Platform::Paradox, "A", false)
            ]
        );
    }
}
