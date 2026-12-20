//! Compare a failing run with an evidenced successful baseline.
//!
//! The comparison is purely local and deterministic. It reports game version,
//! added/removed/updated mods and effective load-order changes. Missing or
//! uncomparable content digests remain explicit verification gaps; they are
//! never reported as unchanged.

use super::snapshot::{
    recent_successful_run, BaselineMissing, RunSnapshot, SnapshotMod,
};
use crate::contracts::{AppError, AppResult, ErrorKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Game version fields as seen in the two runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameVersionDiff {
    pub baseline_version: String,
    pub current_version: String,
    pub baseline_raw_version: String,
    pub current_raw_version: String,
    pub changed: bool,
}

/// Content identity result for one persistent mod.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum FingerprintComparison {
    Same {
        value: String,
    },
    Changed {
        baseline: String,
        current: String,
    },
    /// At least one side lacks a content digest, so equality is unknown.
    Unverified {
        baseline: Option<String>,
        current: Option<String>,
    },
}

impl FingerprintComparison {
    pub fn changed(&self) -> Option<bool> {
        match self {
            Self::Same { .. } => Some(false),
            Self::Changed { .. } => Some(true),
            Self::Unverified { .. } => None,
        }
    }

    pub fn is_unverified(&self) -> bool {
        matches!(self, Self::Unverified { .. })
    }
}

/// Changes to a mod present in both runs (matched by case-insensitive id).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotModUpdate {
    pub mod_id: String,
    pub name: String,
    pub baseline_version: String,
    pub current_version: String,
    pub baseline_supported_version: String,
    pub current_supported_version: String,
    pub version_changed: bool,
    pub supported_version_changed: bool,
    pub name_changed: bool,
    pub source_changed: bool,
    pub workshop_id_changed: bool,
    pub dependencies_changed: bool,
    pub enabled_baseline: bool,
    pub enabled_current: bool,
    pub enabled_changed: bool,
    pub metadata_found_changed: bool,
    pub fingerprint: FingerprintComparison,
}

impl SnapshotModUpdate {
    /// Any observed field or content difference. An unverified digest alone
    /// is a gap, not an observed update.
    pub fn has_observed_change(&self) -> bool {
        self.version_changed
            || self.supported_version_changed
            || self.name_changed
            || self.source_changed
            || self.workshop_id_changed
            || self.dependencies_changed
            || self.enabled_changed
            || self.metadata_found_changed
            || self.fingerprint.changed() == Some(true)
    }

    pub fn needs_verification(&self) -> bool {
        self.fingerprint.is_unverified()
    }

    fn plain_mod(entry: &SnapshotMod) -> Self {
        let id = entry.mod_id.clone();
        Self {
            mod_id: id,
            name: entry.name.clone(),
            baseline_version: entry.version.clone(),
            current_version: entry.version.clone(),
            baseline_supported_version: entry.supported_version.clone(),
            current_supported_version: entry.supported_version.clone(),
            version_changed: false,
            supported_version_changed: false,
            name_changed: false,
            source_changed: false,
            workshop_id_changed: false,
            dependencies_changed: false,
            enabled_baseline: entry.enabled,
            enabled_current: entry.enabled,
            enabled_changed: false,
            metadata_found_changed: false,
            fingerprint: FingerprintComparison::Unverified {
                baseline: None,
                current: None,
            },
        }
    }
}

/// A persistent enabled mod whose position among common enabled mods moved.
///
/// The indexes are ranks within the common enabled mods only, so adding or
/// removing a different mod does not fabricate an order change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderMove {
    pub mod_id: String,
    pub name: String,
    pub baseline_index: usize,
    pub current_index: usize,
}

/// Structured baseline-versus-current difference. Empty lists mean no
/// observed difference in that category, never that missing data was guessed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotDiff {
    pub baseline_id: String,
    pub current_id: String,
    pub baseline_captured_at: String,
    pub current_captured_at: String,
    pub game_version: GameVersionDiff,
    pub playset_changed: bool,
    pub baseline_playset_id: String,
    pub current_playset_id: String,
    pub baseline_playset_name: String,
    pub current_playset_name: String,
    pub load_file_changed: Option<bool>,
    pub added: Vec<SnapshotMod>,
    pub removed: Vec<SnapshotMod>,
    pub updated: Vec<SnapshotModUpdate>,
    /// Enabled mods whose relative load order moved.
    pub reordered: bool,
    pub order_changes: Vec<OrderMove>,
    /// Present on both sides with equal observed metadata and a matching
    /// verified digest.
    pub unchanged: Vec<String>,
    /// IDs present on both sides whose content digest cannot be compared.
    pub unverified: Vec<String>,
    pub notes: Vec<String>,
}

impl SnapshotDiff {
    pub fn has_observed_change(&self) -> bool {
        self.game_version.changed
            || self.playset_changed
            || self.load_file_changed == Some(true)
            || !self.added.is_empty()
            || !self.removed.is_empty()
            || self.reordered
            || self.updated.iter().any(SnapshotModUpdate::has_observed_change)
    }

    pub fn has_unverified(&self) -> bool {
        !self.unverified.is_empty()
    }

    /// Mod ids with a possible behavioral difference for troubleshooting.
    ///
    /// Disabled additions/removals are ignored because the game loads neither.
    /// Unverified common enabled mods are included conservatively.
    pub fn candidate_mod_ids(&self) -> Vec<String> {
        let mut ids: BTreeMap<String, String> = BTreeMap::new();
        for entry in &self.added {
            if entry.enabled {
                ids.entry(normalize(&entry.mod_id))
                    .or_insert_with(|| entry.mod_id.clone());
            }
        }
        for entry in &self.removed {
            if entry.enabled {
                ids.entry(normalize(&entry.mod_id))
                    .or_insert_with(|| entry.mod_id.clone());
            }
        }
        for update in &self.updated {
            if update.enabled_changed
                || (update.enabled_current
                    && (update.has_observed_change() || update.needs_verification()))
            {
                ids.entry(normalize(&update.mod_id))
                    .or_insert_with(|| update.mod_id.clone());
            }
        }
        if self.reordered {
            for moved in &self.order_changes {
                ids.entry(normalize(&moved.mod_id))
                    .or_insert_with(|| moved.mod_id.clone());
            }
        }
        ids.into_values().collect()
    }

    /// Human-readable conclusion lines for the diff page or handoff.
    pub fn summary_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if self.game_version.changed {
            lines.push(format!(
                "游戏版本发生变化：{} → {}（原始 {} → {}）",
                self.game_version.baseline_version,
                self.game_version.current_version,
                self.game_version.baseline_raw_version,
                self.game_version.current_raw_version
            ));
        }
        if !self.added.is_empty() {
            lines.push(format!(
                "新增 {} 个 Mod：{}",
                self.added.len(),
                self.added
                    .iter()
                    .map(|entry| entry.name.as_str())
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
        if !self.removed.is_empty() {
            lines.push(format!(
                "移除 {} 个 Mod：{}",
                self.removed.len(),
                self.removed
                    .iter()
                    .map(|entry| entry.name.as_str())
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
        if !self.updated.is_empty() {
            lines.push(format!(
                "变化 {} 个 Mod：{}",
                self.updated.len(),
                self.updated
                    .iter()
                    .map(|entry| entry.name.as_str())
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
        if self.reordered {
            lines.push(format!("加载顺序发生变化：{} 个 Mod 相对位置变化", self.order_changes.len()));
        }
        if !self.unverified.is_empty() {
            lines.push(format!(
                "{} 个 Mod 的内容指纹无法比较，不能判定为未更新",
                self.unverified.len()
            ));
        }
        if lines.is_empty() {
            lines.push("未观察到版本、增删、更新或有效加载顺序变化".to_string());
        }
        lines
    }
}

/// Compare two complete runs. The baseline must itself carry evidence of a
/// successful exit; comparing against an unevidenced run is rejected.
pub fn compare_runs(baseline: &RunSnapshot, current: &RunSnapshot) -> AppResult<SnapshotDiff> {
    if !baseline.game_id.eq_ignore_ascii_case(&current.game_id) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!(
                "不能跨游戏比较运行快照：{} 与 {}",
                baseline.game_id, current.game_id
            ),
        ));
    }
    if !baseline.evidence.is_evidenced_success() {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "基准运行缺少成功退出证据（退出码 0、退出已观测且无崩溃包）",
        ));
    }
    let before = index_unique(&baseline.mods, "baseline")?;
    let after = index_unique(&current.mods, "current")?;

    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut updated = Vec::new();
    let mut unchanged = Vec::new();
    let mut unverified = Vec::new();

    for (key, old) in &before {
        match after.get(key) {
            None => removed.push((**old).clone()),
            Some(new) => {
                let mut update = SnapshotModUpdate::plain_mod(new);
                update.mod_id = old.mod_id.clone();
                update.name = if new.name.trim().is_empty() {
                    old.name.clone()
                } else {
                    new.name.clone()
                };
                update.baseline_version = old.version.clone();
                update.current_version = new.version.clone();
                update.baseline_supported_version = old.supported_version.clone();
                update.current_supported_version = new.supported_version.clone();
                update.version_changed = old.version != new.version;
                update.supported_version_changed = old.supported_version != new.supported_version;
                update.name_changed = old.name != new.name;
                update.source_changed = old.source != new.source;
                update.workshop_id_changed = old.workshop_id != new.workshop_id;
                update.dependencies_changed = old.dependencies != new.dependencies;
                update.enabled_baseline = old.enabled;
                update.enabled_current = new.enabled;
                update.enabled_changed = old.enabled != new.enabled;
                update.metadata_found_changed = old.metadata_found != new.metadata_found;
                update.fingerprint = compare_fingerprints(old, new);
                if update.needs_verification() {
                    unverified.push(old.mod_id.clone());
                }
                if update.has_observed_change()
                    || update.needs_verification()
                    || update.metadata_found_changed
                {
                    updated.push(update);
                } else {
                    unchanged.push(old.mod_id.clone());
                }
            }
        }
    }
    for (key, new) in &after {
        if !before.contains_key(key) {
            added.push((**new).clone());
        }
    }
    added.sort_by(|left, right| {
        left.position
            .cmp(&right.position)
            .then_with(|| normalize(&left.mod_id).cmp(&normalize(&right.mod_id)))
    });
    removed.sort_by(|left, right| {
        left.position
            .cmp(&right.position)
            .then_with(|| normalize(&left.mod_id).cmp(&normalize(&right.mod_id)))
    });
    updated.sort_by(|left, right| normalize(&left.mod_id).cmp(&normalize(&right.mod_id)));
    unchanged.sort_by(|left, right| normalize(left).cmp(&normalize(right)));

    let old_enabled: Vec<(String, String)> = enabled_sequence(&before);
    let new_enabled: Vec<(String, String)> = enabled_sequence(&after);
    let common_old: Vec<(String, String)> = old_enabled
        .into_iter()
        .filter(|(key, _)| after.get(key).is_some_and(|entry| entry.enabled))
        .collect();
    let common_new: Vec<(String, String)> = new_enabled
        .into_iter()
        .filter(|(key, _)| before.get(key).is_some_and(|entry| entry.enabled))
        .collect();
    let old_rank: BTreeMap<&str, usize> = common_old
        .iter()
        .enumerate()
        .map(|(index, (key, _))| (key.as_str(), index))
        .collect();
    let new_rank: BTreeMap<&str, usize> = common_new
        .iter()
        .enumerate()
        .map(|(index, (key, _))| (key.as_str(), index))
        .collect();
    let mut order_changes = Vec::new();
    for (key, _) in &common_old {
        let (Some(old_index), Some(new_index)) = (old_rank.get(key.as_str()), new_rank.get(key.as_str()))
        else {
            continue;
        };
        if old_index != new_index {
            let source = before.get(key).or_else(|| after.get(key));
            let mod_id = source
                .map(|entry| entry.mod_id.clone())
                .unwrap_or_else(|| key.to_string());
            let name = source
                .map(|entry| entry.name.clone())
                .unwrap_or_else(|| mod_id.clone());
            order_changes.push(OrderMove {
                mod_id,
                name,
                baseline_index: *old_index,
                current_index: *new_index,
            });
        }
    }
    order_changes.sort_by(|left, right| {
        left.current_index
            .cmp(&right.current_index)
            .then_with(|| normalize(&left.mod_id).cmp(&normalize(&right.mod_id)))
    });
    let mut notes = Vec::new();
    if baseline.warnings.iter().any(|warning| warning.contains("未能核验") || warning.contains("不在当前 Mod 库"))
        || current.warnings.iter().any(|warning| warning.contains("未能核验") || warning.contains("不在当前 Mod 库"))
    {
        notes.push("快照采集有不完整项，缺失指纹不会被当作未变化".to_string());
    }
    if baseline.load_file_revision.is_none() || current.load_file_revision.is_none() {
        notes.push("至少一侧缺少加载文件指纹，无法比较加载文件内容是否变化".to_string());
    }
    let game_version_changed =
        baseline.game_version != current.game_version
            || baseline.raw_game_version != current.raw_game_version;
    let load_file_changed = match (&baseline.load_file_revision, &current.load_file_revision) {
        (Some(old), Some(new)) => Some(old != new),
        _ => None,
    };
    Ok(SnapshotDiff {
        baseline_id: baseline.id.clone(),
        current_id: current.id.clone(),
        baseline_captured_at: baseline.captured_at.clone(),
        current_captured_at: current.captured_at.clone(),
        game_version: GameVersionDiff {
            baseline_version: baseline.game_version.clone(),
            current_version: current.game_version.clone(),
            baseline_raw_version: baseline.raw_game_version.clone(),
            current_raw_version: current.raw_game_version.clone(),
            changed: game_version_changed,
        },
        playset_changed: baseline.playset_id != current.playset_id
            || baseline.playset_name != current.playset_name,
        baseline_playset_id: baseline.playset_id.clone(),
        current_playset_id: current.playset_id.clone(),
        baseline_playset_name: baseline.playset_name.clone(),
        current_playset_name: current.playset_name.clone(),
        load_file_changed,
        added,
        removed,
        updated,
        reordered: !order_changes.is_empty(),
        order_changes,
        unchanged,
        unverified,
        notes,
    })
}

fn normalize(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

fn index_unique<'a>(
    mods: &'a [SnapshotMod],
    side: &str,
) -> AppResult<BTreeMap<String, &'a SnapshotMod>> {
    let mut index = BTreeMap::new();
    for entry in mods {
        let key = normalize(&entry.mod_id);
        if key.is_empty() {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("{side} 运行快照含空的 Mod 标识"),
            ));
        }
        if index.insert(key, entry).is_some() {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("{side} 运行快照含重复 Mod 标识：{}", entry.mod_id),
            ));
        }
    }
    Ok(index)
}

fn compare_fingerprints(old: &SnapshotMod, new: &SnapshotMod) -> FingerprintComparison {
    match (&old.fingerprint, &new.fingerprint) {
        (Some(left), Some(right)) if left == right => FingerprintComparison::Same {
            value: left.clone(),
        },
        (Some(left), Some(right)) => FingerprintComparison::Changed {
            baseline: left.clone(),
            current: right.clone(),
        },
        (left, right) => FingerprintComparison::Unverified {
            baseline: left.clone(),
            current: right.clone(),
        },
    }
}

fn enabled_sequence<'a>(
    by_key: &BTreeMap<String, &'a SnapshotMod>,
) -> Vec<(String, String)> {
    let mut enabled: Vec<&SnapshotMod> = by_key
        .values()
        .copied()
        .filter(|entry| entry.enabled)
        .collect();
    enabled.sort_by(|left, right| {
        left.position
            .cmp(&right.position)
            .then_with(|| normalize(&left.mod_id).cmp(&normalize(&right.mod_id)))
    });
    enabled
        .into_iter()
        .map(|entry| (normalize(&entry.mod_id), normalize(&entry.mod_id)))
        .collect()
}

/// Result of automatically choosing the most recent evidenced successful
/// baseline for a current run. A missing baseline has its own message and does
/// not masquerade as an empty diff.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BaselineDiff {
    Ready {
        message: String,
        baseline: RunSnapshot,
        current: RunSnapshot,
        diff: SnapshotDiff,
    },
    MissingBaseline {
        message: String,
        missing: BaselineMissing,
        current: RunSnapshot,
    },
}

impl BaselineDiff {
    pub fn diff(&self) -> Option<&SnapshotDiff> {
        match self {
            Self::Ready { diff, .. } => Some(diff),
            Self::MissingBaseline { .. } => None,
        }
    }

    pub fn baseline(&self) -> Option<&RunSnapshot> {
        match self {
            Self::Ready { baseline, .. } => Some(baseline),
            Self::MissingBaseline { .. } => None,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Ready { message, .. } | Self::MissingBaseline { message, .. } => message,
        }
    }
}

/// Pick a baseline from a history of runs and compare it with `current`.
///
/// The current run itself is excluded from the baseline candidates. An
/// incomplete (unobserved exit, non-zero status or crash bundle) latest run
/// never replaces an older evidenced success.
pub fn compare_against_history(current: &RunSnapshot, history: &[RunSnapshot]) -> BaselineDiff {
    let candidates: Vec<RunSnapshot> = history
        .iter()
        .filter(|run| !run.id.eq_ignore_ascii_case(&current.id))
        .cloned()
        .collect();
    match recent_successful_run(&current.game_id, &candidates) {
        super::snapshot::BaselineChoice::Missing { missing } => BaselineDiff::MissingBaseline {
            message: missing.message_zh(),
            missing,
            current: current.clone(),
        },
        super::snapshot::BaselineChoice::Available { baseline } => {
            match compare_runs(&baseline, current) {
                Ok(diff) => BaselineDiff::Ready {
                    message: format!("已确定有证据的基准：{}", baseline.id),
                    baseline,
                    current: current.clone(),
                    diff,
                },
                Err(error) => BaselineDiff::MissingBaseline {
                    message: format!("基准不可用：{error}"),
                    missing: BaselineMissing::NoEvidencedSuccess { observed_runs: 0 },
                    current: current.clone(),
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crash::snapshot::RunEvidence;

    fn snapshot(id: &str, mods: Vec<SnapshotMod>) -> RunSnapshot {
        RunSnapshot {
            id: id.to_string(),
            game_id: "hoi4".to_string(),
            captured_at: "2026-04-01T00:00:00Z".to_string(),
            game_version: "1.17.0".to_string(),
            raw_game_version: "1.17.0".to_string(),
            playset_id: "ps".to_string(),
            playset_name: "Main".to_string(),
            playset_active: true,
            load_file_revision: Some("10:abcd".to_string()),
            mods,
            warnings: Vec::new(),
            evidence: RunEvidence {
                launch_id: id.to_string(),
                pid: Some(1),
                started_at: "2026-04-01T00:00:00Z".to_string(),
                ended_at: Some("2026-04-01T00:10:00Z".to_string()),
                exit_code: Some(0),
                exit_observed: true,
                crash_bundle_observed: false,
                crash_bundle: None,
                source: "test_observer".to_string(),
            },
        }
    }

    fn mod_entry(id: &str, name: &str, version: &str, enabled: bool, position: usize, fp: Option<&str>) -> SnapshotMod {
        SnapshotMod {
            mod_id: id.to_string(),
            name: name.to_string(),
            version: version.to_string(),
            supported_version: "*".to_string(),
            enabled,
            position,
            source: "local".to_string(),
            workshop_id: None,
            metadata_found: true,
            fingerprint: fp.map(str::to_string),
            dependencies: Vec::new(),
        }
    }

    #[test]
    fn reports_version_add_remove_update_and_effective_order() {
        let base = snapshot(
            "base",
            vec![
                mod_entry("mod/a.mod", "A", "1", true, 0, Some("sha256:a")),
                mod_entry("mod/b.mod", "B", "1", true, 1, Some("sha256:b")),
                mod_entry("mod/c.mod", "C", "1", true, 2, Some("sha256:c")),
                mod_entry("mod/old.mod", "Old", "1", false, 3, Some("sha256:o")),
            ],
        );
        let mut current = snapshot(
            "now",
            vec![
                mod_entry("mod/c.mod", "C", "1", true, 0, Some("sha256:c")),
                mod_entry("mod/a.mod", "A", "2", true, 1, Some("sha256:a2")),
                mod_entry("mod/new.mod", "New", "1", true, 2, Some("sha256:n")),
            ],
        );
        current.game_version = "1.18.0".to_string();
        let diff = compare_runs(&base, &current).unwrap();
        assert!(diff.game_version.changed);
        assert_eq!(diff.added[0].mod_id, "mod/new.mod");
        // Removed entries follow the same deterministic baseline-position
        // order as additions, so both removed members appear in load order.
        assert_eq!(
            diff.removed
                .iter()
                .map(|entry| entry.mod_id.as_str())
                .collect::<Vec<_>>(),
            vec!["mod/b.mod", "mod/old.mod"]
        );
        assert_eq!(diff.updated.len(), 1);
        let a = &diff.updated[0];
        assert_eq!(a.mod_id, "mod/a.mod");
        assert!(a.version_changed);
        assert_eq!(a.fingerprint.changed(), Some(true));
        assert!(!diff.order_changes.is_empty());
        assert!(diff.order_changes.iter().any(|row| row.mod_id == "mod/c.mod"));
    }

    #[test]
    fn missing_digest_is_a_gap_not_unchanged() {
        let base = snapshot(
            "base",
            vec![mod_entry("mod/a.mod", "A", "1", true, 0, None)],
        );
        let current = snapshot(
            "now",
            vec![mod_entry("mod/a.mod", "A", "1", true, 0, Some("sha256:a"))],
        );
        let diff = compare_runs(&base, &current).unwrap();
        assert!(diff.has_unverified());
        assert!(diff.unchanged.is_empty());
        assert_eq!(diff.updated[0].fingerprint.changed(), None);
        assert!(diff.updated[0].needs_verification());
        assert!(!diff.updated[0].has_observed_change());
    }

    #[test]
    fn missing_baseline_is_explicit_and_unevidenced_runs_do_not_qualify() {
        let mut failed = snapshot("base", vec![]);
        failed.evidence.exit_code = Some(2);
        let current = snapshot("now", vec![]);
        let outcome = compare_against_history(&current, &[failed]);
        assert!(matches!(outcome, BaselineDiff::MissingBaseline { .. }));
        assert!(outcome.message().contains("缺少运行基准"));
        assert!(outcome.diff().is_none());
    }

    #[test]
    fn relative_order_ignores_additions_but_reordering_disabled_mods_is_not_effective() {
        let base = snapshot(
            "base",
            vec![
                mod_entry("mod/a.mod", "A", "1", true, 0, Some("sha256:a")),
                mod_entry("mod/b.mod", "B", "1", true, 1, Some("sha256:b")),
                mod_entry("mod/x.mod", "X", "1", false, 2, Some("sha256:x")),
                mod_entry("mod/y.mod", "Y", "1", false, 3, Some("sha256:y")),
            ],
        );
        let current = snapshot(
            "now",
            vec![
                mod_entry("mod/new.mod", "New", "1", true, 0, Some("sha256:n")),
                mod_entry("mod/a.mod", "A", "1", true, 1, Some("sha256:a")),
                mod_entry("mod/b.mod", "B", "1", true, 2, Some("sha256:b")),
                mod_entry("mod/y.mod", "Y", "1", false, 3, Some("sha256:y")),
                mod_entry("mod/x.mod", "X", "1", false, 4, Some("sha256:x")),
            ],
        );
        let diff = compare_runs(&base, &current).unwrap();
        assert!(!diff.reordered);
        assert!(diff.order_changes.is_empty());
    }
}
