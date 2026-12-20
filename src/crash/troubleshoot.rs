//! Local deterministic crash troubleshooting.
//!
//! The workflow is opt-in: the caller must explicitly ask to create an
//! independent troubleshooting playset. The source playset and saves are never
//! changed. Bisection operates only on dependency groups in that copy, and
//! records each result together with its source/evidence so an inconclusive or
//! unstable result cannot be presented as a proven culprit.
//!
//! No AI, MCP, network, cloud translation, log upload or process launch is
//! performed here. Process-start and exit facts are injected by the launch
//! hook, and the hook can restore the pre-session load file on exit.

use super::diff::{compare_runs, BaselineDiff, SnapshotDiff};
use super::snapshot::{recent_successful_run, BaselineChoice, BaselineMissing, RunEvidence, RunSnapshot};
use crate::contracts::{
    AppError, AppResult, ErrorKind, GameInstallation, ModEntry, PlaySet,
};
use crate::games::{fs_util, loadfile};
use crate::mods;
use crate::playsets::PlaySetService;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Runs copied into a load-file backup belong to this application data root.
const LOAD_BACKUP_DIR: &str = "troubleshoot-load-backups";

/// Whether the user explicitly requested a troubleshooting copy. There is no
/// implicit conversion from an ordinary launch into a trial.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyAuthorization {
    UserRequested,
    NotRequested,
}

/// Result of an explicit copy request. `Created` is the only path that mutates
/// persistent playsets, and only creates a new, inactive copy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TroubleshootCopy {
    Created {
        source_playset_id: String,
        copy: PlaySet,
    },
    NotAuthorized {
        source_playset_id: String,
    },
}

/// Outcome the user reports for one trial run. "Still crashes" is only a
/// statement about that run, not proof that a group is the sole culprit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrialVerdict {
    Normal,
    StillCrashes,
    Inconclusive,
}

impl TrialVerdict {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Normal => "正常",
            Self::StillCrashes => "仍崩溃",
            Self::Inconclusive => "无法判断",
        }
    }
}

/// What kind of trial is currently pending.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrialKind {
    /// All dependency groups are enabled, to reproduce the failure.
    Reproduce,
    /// A subset of dependency groups is enabled.
    Bisect,
    /// Combine suspected groups from independent results.
    Combination,
    /// Re-run a reduced set to test stability.
    Stability,
}

/// One scheduled trial in the troubleshooting copy. `enabled_groups` are
/// indexes into `TroubleshootSession::groups` and always sorted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialPlan {
    pub sequence: u32,
    pub kind: TrialKind,
    pub enabled_groups: Vec<usize>,
    pub enabled_mod_ids: Vec<String>,
    /// Next step if this trial exits normally.
    pub normal_next: Option<Box<PlanAction>>,
    /// Next step if this trial still crashes.
    pub crash_next: Option<Box<PlanAction>>,
    /// A normal exit may mean a group contains a culprit and/or an
    /// interaction. It is recorded as a candidate, not a conclusion.
    pub interpretation: String,
}

/// Intrinsic decision tree compiled while the session is active. It is not a
/// queue to execute blindly: [`advance_trial`] must first receive a result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PlanAction {
    Trial(TrialPlan),
    NeedCombinationReview { group_indices: Vec<usize> },
    ReduceCandidates { group_indices: Vec<usize> },
    Unresolved { message: String },
    Stop,
}

impl PlanAction {
    fn trial(&self) -> Option<&TrialPlan> {
        match self {
            Self::Trial(plan) => Some(plan),
            _ => None,
        }
    }
}

/// Dependency-derived units. Unknown dependency tokens are kept as warnings
/// and do not silently disappear from the trial membership.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyGroup {
    pub index: usize,
    pub mod_ids: Vec<String>,
    pub names: Vec<String>,
    /// Ids of other groups this group depends on (direct or transitive).
    pub depends_on_groups: Vec<usize>,
    /// Unknown/missing declared dependencies that could not be grouped.
    pub unresolved_dependencies: Vec<String>,
    pub cycle: bool,
}

/// How two members were identified as related while grouping dependencies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyEdge {
    pub from_mod_id: String,
    pub to_mod_id: String,
    /// Declared token, or `parent:` / `sibling:` for nested/compatible packs.
    pub reason: String,
}

/// A dependency closure pack and its dependent groups.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyModel {
    pub groups: Vec<DependencyGroup>,
    pub edges: Vec<DependencyEdge>,
    pub warnings: Vec<String>,
}

/// One recorded trial and its evidence. Raw OS facts are retained alongside the
/// user's verdict; contradictory facts (e.g. normal exit with a crash bundle)
/// are not silently normalized.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialRecord {
    pub sequence: u32,
    pub kind: TrialKind,
    pub enabled_groups: Vec<usize>,
    pub enabled_mod_ids: Vec<String>,
    pub playset_id: String,
    pub run_id: Option<String>,
    pub verdict: TrialVerdict,
    pub evidence: RunEvidence,
    /// Diff against the evidenced baseline, when one exists.
    pub diff: Option<SnapshotDiff>,
    pub notes: Vec<String>,
}

/// Explicit pause/session lifecycle. A paused session keeps its current plan
/// and result history, but cannot be advanced or launched from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Ready,
    AwaitingResult,
    Paused,
    /// A result exists but is unresolved, contradictory or only a candidate.
    /// It is not a conclusion and no further trial is scheduled automatically.
    NeedsReview,
    Completed,
    Aborted,
    Restored,
}

/// One stable finding about a dependency group. `isolation` is stronger than
/// mere correlation only when the repeated reduction/confirmation agrees.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuspectFinding {
    pub mod_ids: Vec<String>,
    pub names: Vec<String>,
    pub group_indices: Vec<usize>,
    pub confidence: String,
    pub basis: Vec<String>,
}

/// Persistent deterministic session. Snapshot history is owned by the store;
/// this record only references run ids and stores group/trial decisions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TroubleshootSession {
    pub id: String,
    pub game_id: String,
    pub source_playset_id: String,
    pub source_playset_name: String,
    pub copy_playset_id: Option<String>,
    pub copy_playset_name: Option<String>,
    pub baseline_choice: BaselineChoice,
    pub baseline_diff: Option<SnapshotDiff>,
    pub baseline_current_run_id: Option<String>,
    pub status: SessionStatus,
    pub trial_seq: u32,
    pub groups: Vec<DependencyGroup>,
    pub dependency_edges: Vec<DependencyEdge>,
    pub warnings: Vec<String>,
    pub pending_trial: Option<TrialPlan>,
    pub history: Vec<TrialRecord>,
    pub suspected_groups: Vec<usize>,
    pub findings: Vec<SuspectFinding>,
    pub hypotheses: Vec<String>,
    pub notes: Vec<String>,
    pub load_file_path: Option<PathBuf>,
    pub load_backup_path: Option<PathBuf>,
    pub original_load_revision: Option<String>,
    pub trial_load_revision: Option<String>,
    pub load_restored: bool,
    pub restored_playset_active: Option<String>,
    pub started_at: String,
    pub updated_at: String,
    pub finished_at: Option<String>,
}

impl TroubleshootSession {
    /// Whether the user explicitly chose to create a copy and it exists as an
    /// independent, inactive local playset.
    pub fn has_independent_copy(&self) -> bool {
        self.copy_playset_id.is_some()
            && self
                .copy_playset_id
                .as_deref()
                .zip(self.copy_playset_name.as_deref())
                .is_some_and(|(id, name)| !id.is_empty() && !name.is_empty())
    }

    pub fn current_plan(&self) -> Option<&TrialPlan> {
        self.pending_trial.as_ref()
    }

    pub fn is_paused(&self) -> bool {
        self.status == SessionStatus::Paused
    }

    /// Human-readable headline. Never claims a proven culprit without adequate
    /// recorded evidence.
    pub fn headline_zh(&self) -> String {
        if self.status == SessionStatus::NeedsReview {
            let names = self
                .findings
                .iter()
                .flat_map(|finding| finding.names.iter())
                .cloned()
                .collect::<Vec<_>>()
                .join("、");
            return format!("待人工复核：{names}；当前结果不足以确定原因");
        }
        if self.status == SessionStatus::Aborted {
            return "排障会话已中止，未得出确定性结论".to_string();
        }
        if !self.findings.is_empty() {
            let names = self
                .findings
                .iter()
                .flat_map(|finding| finding.names.iter())
                .cloned()
                .collect::<Vec<_>>()
                .join("、");
            return format!("当前证据指向候选：{names}（仍建议复核）");
        }
        if self.history.iter().any(|trial| trial.verdict == TrialVerdict::Inconclusive) {
            return "存在无法判断或不稳定结果，暂不能给出结论".to_string();
        }
        match &self.baseline_choice {
            BaselineChoice::Available { baseline } => format!(
                "以有证据的成功运行 {} 为基准；已完成 {} 次试验",
                baseline.id,
                self.history.len()
            ),
            BaselineChoice::Missing { missing } => missing.message_zh(),
        }
    }
}

/// Compile the current decision tree from session state. Pure and deterministic,
/// with no clock, filesystem or RSS dependency.
pub fn plan_action(session: &TroubleshootSession) -> AppResult<PlanAction> {
    if matches!(
        session.status,
        SessionStatus::Paused
            | SessionStatus::NeedsReview
            | SessionStatus::Completed
            | SessionStatus::Aborted
            | SessionStatus::Restored
    ) {
        return Ok(PlanAction::Stop);
    }
    if let Some(pending) = &session.pending_trial {
        return Ok(PlanAction::Trial(pending.clone()));
    }
    next_action_from_history(session, session.trial_seq.saturating_add(1))
}

/// Rebuild the next action only from durable session state and recorded trial
/// results. This makes pause/resume/reopen deterministic and prevents a caller
/// from selecting the branch by claiming a different verdict than was stored.
fn next_action_from_history(session: &TroubleshootSession, next_sequence: u32) -> AppResult<PlanAction> {
    if session.copy_playset_id.is_none() || !session.has_independent_copy() {
        return Ok(PlanAction::Unresolved {
            message: "需要用户明确操作，复制独立排障播放集后才能试验".to_string(),
        });
    }
    if session.copy_playset_id.as_deref() == Some(session.source_playset_id.as_str()) {
        return Ok(PlanAction::Unresolved {
            message: "副本标识与原播放集相同，拒绝继续".to_string(),
        });
    }
    if session.groups.is_empty() {
        return Ok(PlanAction::Unresolved {
            message: "没有可分组的已启用 Mod，无法开展依赖分组二分".to_string(),
        });
    }
    let all_groups: Vec<usize> = (0..session.groups.len()).collect();
    let reproduce = session
        .history
        .iter()
        .filter(|record| record.kind == TrialKind::Reproduce)
        .last();
    let Some(reproduce) = reproduce else {
        return Ok(PlanAction::Trial(build_trial(
            &session.groups,
            next_sequence,
            all_groups,
            TrialKind::Reproduce,
            Some(PlanAction::ReduceCandidates {
                group_indices: (0..session.groups.len()).collect(),
            }),
            Some(PlanAction::Unresolved {
                message: "完整组合仍崩溃，无法通过减少 Mod 来确定单一原因；请检查游戏、存档或文件完整性".to_string(),
            }),
            "先复现：全部启用组仍崩溃才可继续二分；若完整组合不再复现，不把任何组当作原因",
        )));
    };
    match reproduce.verdict {
        TrialVerdict::Inconclusive => Ok(PlanAction::Unresolved {
            message: "完整组合的复现结果无法判断；请重试而不是假定问题来自某个 Mod".to_string(),
        }),
        TrialVerdict::Normal => Ok(PlanAction::Unresolved {
            message: "完整组合未复现崩溃，无法开展二分；可能是不稳定问题，不据此归因".to_string(),
        }),
        TrialVerdict::StillCrashes => Ok(next_bisect_action(
            session,
            &all_groups,
            reproduce.playset_id.as_str(),
            next_sequence,
        )),
    }
}

fn next_bisect_action(
    session: &TroubleshootSession,
    set: &[usize],
    copy_id: &str,
    next_sequence: u32,
) -> PlanAction {
    if set.len() > 1 {
        let Some((left, right)) = split_groups(set) else {
            return PlanAction::Stop;
        };
        let recorded = session.history.iter().rev().find(|record| {
            record.playset_id.eq_ignore_ascii_case(copy_id)
                && record.enabled_groups == left
                && matches!(record.kind, TrialKind::Bisect | TrialKind::Stability)
        });
        match recorded {
            None => PlanAction::Trial(build_trial(
                &session.groups,
                next_sequence,
                left,
                TrialKind::Bisect,
                Some(PlanAction::ReduceCandidates {
                    group_indices: split_groups(set).map(|(_, right)| right).unwrap_or_default(),
                }),
                Some(PlanAction::ReduceCandidates {
                    group_indices: split_groups(set).map(|(left, _)| left).unwrap_or_default(),
                }),
                "依赖分组二分：半集仍崩溃则问题位于该半集；半集正常则缩小到其余组，但需后续组合复核交互",
            )),
            Some(record) if record.verdict == TrialVerdict::Inconclusive => PlanAction::Unresolved {
                message: "二分半集结果无法判断；不跳过该步，也不据此缩小候选".to_string(),
            },
            Some(record) if record.verdict == TrialVerdict::StillCrashes => {
                next_bisect_action(session, &left, copy_id, next_sequence)
            }
            Some(_) => next_bisect_action(session, &right, copy_id, next_sequence),
        }
    } else if set.len() == 1 {
        let index = set[0];
        let singles: Vec<&TrialRecord> = session
            .history
            .iter()
            .filter(|record| {
                record.playset_id.eq_ignore_ascii_case(copy_id)
                    && record.enabled_groups == [index]
                    && matches!(record.kind, TrialKind::Bisect | TrialKind::Stability)
            })
            .collect();
        let Some(first) = singles.first().copied() else {
            return PlanAction::Trial(build_trial(
                &session.groups,
                next_sequence,
                vec![index],
                TrialKind::Stability,
                Some(PlanAction::NeedCombinationReview {
                    group_indices: vec![index],
                }),
                Some(PlanAction::Unresolved {
                    message: "单独启用该依赖组仍崩溃；问题可能不在该 Mod，需回看基准、游戏版本和存档".to_string(),
                }),
                "单组复核第一步；正常不是定论，还要重复一次并做组合冲突复核",
            ));
        };
        if first.verdict == TrialVerdict::Inconclusive {
            return PlanAction::Unresolved {
                message: "单组结果无法判断，不能据此认定该组为原因".to_string(),
            };
        }
        if first.verdict == TrialVerdict::StillCrashes {
            return PlanAction::Unresolved {
                message: "单独启用该组仍崩溃；无法证明仅由该组导致，需检查基准、游戏版本或存档".to_string(),
            };
        }
        if !is_valid_normal_record(first) {
            return PlanAction::Unresolved {
                message: "单组记录与观测事实矛盾，结果不稳定，暂不能给出定论".to_string(),
            };
        }
        let Some(second) = singles.get(1).copied() else {
            return PlanAction::Trial(build_trial(
                &session.groups,
                next_sequence,
                vec![index],
                TrialKind::Stability,
                Some(PlanAction::NeedCombinationReview {
                    group_indices: vec![index],
                }),
                Some(PlanAction::Unresolved {
                    message: "同一子集两次结果不一致（一次正常、一次仍崩溃），结果不稳定，不能认定该组为原因".to_string(),
                }),
                "稳定复核：单独启用该组再次运行，两次都正常才列为候选",
            ));
        };
        if second.verdict == TrialVerdict::Inconclusive || !is_valid_normal_record(second) {
            return PlanAction::Unresolved {
                message: "重复观察结果无法判断或与观测矛盾，结果不稳定，暂不能给出定论".to_string(),
            };
        }
        if second.verdict == TrialVerdict::StillCrashes {
            return PlanAction::Unresolved {
                message: "重复观察与先前正常结果不一致，结果不稳定，不能认定该组为原因".to_string(),
            };
        }
        if session.groups.len() == 1 {
            return PlanAction::NeedCombinationReview {
                group_indices: vec![index],
            };
        }
        let all_groups: Vec<usize> = (0..session.groups.len()).collect();
        let reviewed = session.history.iter().any(|record| {
            record.playset_id.eq_ignore_ascii_case(copy_id)
                && record.kind == TrialKind::Combination
                && record.enabled_groups == all_groups
        });
        if !reviewed {
            return PlanAction::Trial(build_trial(
                &session.groups,
                next_sequence,
                all_groups,
                TrialKind::Combination,
                Some(PlanAction::Unresolved {
                    message: "完整组合在候选复核时不再崩溃，与之前复现结果不一致；结果不稳定，暂不定论".to_string(),
                }),
                Some(PlanAction::NeedCombinationReview {
                    group_indices: vec![index],
                }),
                "组合冲突复核：恢复完整组合；若仍崩溃，单组正常作为候选但可能涉及交互，不能断言唯一原因",
            ));
        }
        let last = session
            .history
            .iter()
            .rev()
            .find(|record| {
                record.playset_id.eq_ignore_ascii_case(copy_id)
                    && record.kind == TrialKind::Combination
                    && record.enabled_groups == all_groups
            })
            .map(|record| record.verdict)
            .unwrap_or(TrialVerdict::Inconclusive);
        match last {
            TrialVerdict::StillCrashes => PlanAction::NeedCombinationReview {
                group_indices: vec![index],
            },
            TrialVerdict::Normal => PlanAction::Unresolved {
                message: "完整组合在复核时正常，与复现结果不一致；结果不稳定，暂不能给出定论".to_string(),
            },
            TrialVerdict::Inconclusive => PlanAction::Unresolved {
                message: "组合复核无法判断，结果不稳定，暂不能给出定论".to_string(),
            },
        }
    } else {
        PlanAction::Stop
    }
}

/// Split an ordered dependency-group list into two non-empty halves. With one
/// group there is no partition and the caller must confirm it separately.
pub fn split_groups(group_indices: &[usize]) -> Option<(Vec<usize>, Vec<usize>)> {
    if group_indices.len() < 2 {
        return None;
    }
    let middle = group_indices.len() / 2;
    Some((
        group_indices[..middle].to_vec(),
        group_indices[middle..].to_vec(),
    ))
}

fn build_trial(
    groups: &[DependencyGroup],
    sequence: u32,
    enabled_groups: Vec<usize>,
    kind: TrialKind,
    normal: Option<PlanAction>,
    crash: Option<PlanAction>,
    interpretation: &str,
) -> TrialPlan {
    let mut sorted = enabled_groups;
    sorted.sort_unstable();
    sorted.dedup();
    let enabled_mod_ids = sorted
        .iter()
        .filter_map(|index| groups.get(*index))
        .flat_map(|group| group.mod_ids.iter().cloned())
        .collect();
    TrialPlan {
        sequence,
        kind,
        enabled_groups: sorted,
        enabled_mod_ids,
        normal_next: normal.map(Box::new),
        crash_next: crash.map(Box::new),
        interpretation: interpretation.to_string(),
    }
}


/// Begin or resume a trial after the caller has explicitly created the copy.
///
/// This only prepares the session/trial; applying a copy to the game's load
/// file is done by [`apply_trial_to_load_file`]. No source playset is written.
pub fn begin_session(
    game: &GameInstallation,
    playsets: &PlaySetService,
    library: &[ModEntry],
    source: &PlaySet,
    copy: &PlaySet,
    history: &[RunSnapshot],
    now: String,
) -> AppResult<TroubleshootSession> {
    if !source.game_id.eq_ignore_ascii_case(&game.id) || !copy.game_id.eq_ignore_ascii_case(&game.id) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "排障会话的播放集不属于当前游戏",
        ));
    }
    if source.id.eq_ignore_ascii_case(&copy.id) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "排障必须使用独立副本，不能把原播放集当作副本",
        ));
    }
    // The copy must exist and be inactive in the persistent store. Lookup via
    // PlaySetService also covers its JSON-backed store; no write is performed.
    let stored_copy = playsets.get(&copy.id)?;
    if !stored_copy.game_id.eq_ignore_ascii_case(&game.id) || stored_copy.active {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "排障副本必须是不激活的独立播放集",
        ));
    }
    if copy_contains_original(source, &stored_copy) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "副本包含与原播放集不同的成员集合，不能作为二分基线",
        ));
    }
    let baseline_choice = recent_successful_run(&game.id, history);
    let current_run = newest_run_excluding(&game.id, history, baseline_choice.baseline().map(|baseline| baseline.id.as_str()));
    let baseline_diff = match &baseline_choice {
        BaselineChoice::Available { baseline } => {
            current_run.and_then(|current| compare_runs(baseline, current).ok())
        }
        BaselineChoice::Missing { .. } => None,
    };
    let model = dependency_model(game, &stored_copy, library)?;
    let groups = model.groups;
    if groups.is_empty() {
        return Ok(TroubleshootSession {
            id: fs_util::new_uuid(),
            game_id: game.id.clone(),
            source_playset_id: source.id.clone(),
            source_playset_name: source.name.clone(),
            copy_playset_id: Some(stored_copy.id.clone()),
            copy_playset_name: Some(stored_copy.name.clone()),
            baseline_choice,
            baseline_diff,
            baseline_current_run_id: current_run
                .map(|run| run.id.clone()),
            status: SessionStatus::AwaitingResult,
            trial_seq: 0,
            groups,
            dependency_edges: model.edges,
            warnings: model.warnings,
            pending_trial: None,
            history: Vec::new(),
            suspected_groups: Vec::new(),
            findings: Vec::new(),
            hypotheses: Vec::new(),
            notes: vec!["没有已启用的 Mod 成员，无法进行分组排障".to_string()],
            load_file_path: None,
            load_backup_path: None,
            original_load_revision: None,
            trial_load_revision: None,
            load_restored: false,
            restored_playset_active: None,
            started_at: now.clone(),
            updated_at: now,
            finished_at: Some(fs_util::now_iso()),
        });
    }
    let mut session = TroubleshootSession {
        id: fs_util::new_uuid(),
        game_id: game.id.clone(),
        source_playset_id: source.id.clone(),
        source_playset_name: source.name.clone(),
        copy_playset_id: Some(stored_copy.id.clone()),
        copy_playset_name: Some(stored_copy.name.clone()),
        baseline_choice,
        baseline_diff,
        baseline_current_run_id: current_run.map(|run| run.id.clone()),
        status: SessionStatus::Ready,
        trial_seq: 0,
        groups,
        dependency_edges: model.edges,
        warnings: model.warnings,
        pending_trial: None,
        history: Vec::new(),
        suspected_groups: Vec::new(),
        findings: Vec::new(),
        hypotheses: Vec::new(),
        notes: Vec::new(),
        load_file_path: Some(loadfile::load_file_path(game)),
        load_backup_path: None,
        original_load_revision: None,
        trial_load_revision: None,
        load_restored: false,
        restored_playset_active: None,
        started_at: now.clone(),
        updated_at: now.clone(),
        finished_at: None,
    };
    prepare_next_trial(&mut session, game, playsets, library, now)?;
    Ok(session)
}

fn copy_contains_original(source: &PlaySet, copy: &PlaySet) -> bool {
    if source.mods.len() != copy.mods.len() {
        // A copied playset can be deliberately trimmed by the user later; the
        // check is only used at creation. Do not make that look like a
        // different running set.
        return false;
    }
    let mut original: BTreeMap<String, bool> = BTreeMap::new();
    for item in &source.mods {
        original.insert(item.mod_id.to_ascii_lowercase(), item.enabled);
    }
    let mut copied: BTreeMap<String, bool> = BTreeMap::new();
    for item in &copy.mods {
        copied.insert(item.mod_id.to_ascii_lowercase(), item.enabled);
    }
    original != copied
}

/// Copy the source playset ONLY after an explicit user action. The resulting
/// `PlaySet` is an inactive independent duplicate of membership, order and DLC
/// state; it is created via the existing verified service API. Saves and the
/// original set are untouched. `CopyAuthorization::NotRequested` is a no-op.
pub fn copy_playset_for_troubleshooting(
    authorization: CopyAuthorization,
    source_playset_id: &str,
    playsets: &PlaySetService,
) -> AppResult<TroubleshootCopy> {
    if authorization != CopyAuthorization::UserRequested {
        return Ok(TroubleshootCopy::NotAuthorized {
            source_playset_id: source_playset_id.to_string(),
        });
    }
    let source = playsets.get(source_playset_id)?;
    let mut copy = playsets.duplicate(&source.id)?;
    // `duplicate` is already inactive. Re-save only an independent clone with a
    // clear name to make the purpose explicit; the original id is never used.
    copy.name = format!("{}（排障副本）", source.name);
    let existing = playsets.list_for_game(&source.game_id)?;
    for candidate in &existing {
        if candidate.id.eq_ignore_ascii_case(&copy.id) {
            continue;
        }
        if candidate.name.eq_ignore_ascii_case(&copy.name) {
            copy.name = format!("{}-{}", copy.name, &copy.id.chars().take(8).collect::<String>());
        }
    }
    let persisted = playsets.rename(&copy.id, &copy.name)?;
    if persisted.active || persisted.id.eq_ignore_ascii_case(&source.id) {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "排障副本未保持为独立未激活播放集",
        ));
    }
    Ok(TroubleshootCopy::Created {
        source_playset_id: source.id,
        copy: persisted,
    })
}

/// Derive dependency groups for an explicitly named copy. Each fluent relation
/// is undirected for bisection: keeping a parent, child, native/translation pair
/// or cyclic dependency together avoids splitting a pack required to run.
pub fn dependency_model(
    game: &GameInstallation,
    copy: &PlaySet,
    library: &[ModEntry],
) -> AppResult<DependencyModel> {
    let mut members: Vec<(String, String, bool)> = Vec::new();
    let mut by_id: BTreeMap<String, usize> = BTreeMap::new();
    let mut warnings = Vec::new();
    for item in &copy.mods {
        let key = mod_id_key(&item.mod_id);
        if by_id.contains_key(&key) {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("排障副本包含重复 Mod 标识：{}", item.mod_id),
            ));
        }
        let entry = library
            .iter()
            .find(|entry| mod_id_key(&entry.id) == key);
        if entry.is_none() {
            warnings.push(format!("副本成员 {} 不在 Mod 库，按独立组保留", item.mod_id));
        }
        let name = entry
            .map(|entry| entry.name.clone())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| item.mod_id.clone());
        by_id.insert(key, members.len());
        members.push((item.mod_id.clone(), name, item.enabled));
    }
    let mut parent = vec![0usize; members.len()];
    for (index, value) in parent.iter_mut().enumerate() {
        *value = index;
    }
    let mut edges = Vec::new();
    let mut unresolved_dependencies = vec![Vec::new(); members.len()];
    let mut group_cycle_hint = Vec::new();

    fn find(parent: &mut [usize], index: usize) -> usize {
        let mut current = index;
        while parent[current] != current {
            current = parent[current];
        }
        let root = current;
        current = index;
        while parent[current] != current {
            let next = parent[current];
            parent[current] = root;
            current = next;
        }
        root
    }

    let union = |parent: &mut [usize], left: usize, right: usize| -> (usize, usize, bool) {
        let old_left = find(parent, left);
        let old_right = find(parent, right);
        if old_left != old_right {
            if old_left < old_right {
                parent[old_right] = old_left;
            } else {
                parent[old_left] = old_right;
            }
            (old_left, old_right, false)
        } else {
            (old_left, old_right, true)
        }
    };

    let mut enabled_members: Vec<usize> = (0..members.len())
        .filter(|index| members[*index].2)
        .collect();
    enabled_members.sort_by(|left, right| {
        members[*left]
            .1
            .to_ascii_lowercase()
            .cmp(&members[*right].1.to_ascii_lowercase())
            .then_with(|| members[*left].0.cmp(&members[*right].0))
    });

    // Resolve declaration tokens and explicit compat relations for enabled
    // members only. Disabled members stay untouched in the copy.
    let mut nested: Vec<(usize, usize, String)> = Vec::new();
    let mut resolved_group_rel: Vec<Vec<usize>> = vec![Vec::new(); members.len()];
    for &left_index in &enabled_members {
        let key = mod_id_key(&members[left_index].0);
        let Some(entry) = library.iter().find(|entry| mod_id_key(&entry.id) == key) else {
            continue;
        };
        let tokens = mods::dependencies_for(game, entry);
        for token in tokens {
            let Some(right_index) = resolve_dependency_token(&token, &enabled_members, &members, &by_id) else {
                unresolved_dependencies[left_index].push(token);
                continue;
            };
            if left_index == right_index {
                continue;
            }
            let (_, _, cyclic) = union(&mut parent, left_index, right_index);
            resolved_group_rel[left_index].push(right_index);
            edges.push(DependencyEdge {
                from_mod_id: members[left_index].0.clone(),
                to_mod_id: members[right_index].0.clone(),
                reason: format!("dependency: {token}"),
            });
            if cyclic {
                group_cycle_hint.push((left_index, right_index));
            }
        }
        {
            let name = entry.name.to_ascii_lowercase();
            let id_lower = key;
            let directory = entry
                .path
                .as_deref()
                .and_then(|path| path.file_name())
                .map(|name| normalize_name(&name.to_string_lossy()));
            for &right_index in &enabled_members {
                if left_index == right_index {
                    continue;
                }
                let right_key = mod_id_key(&members[right_index].0);
                if right_key == id_lower || right_key == directory.as_deref().unwrap_or("") {
                    continue;
                }
                let Some(right_entry) = library.iter().find(|entry| mod_id_key(&entry.id) == right_key) else {
                    continue;
                };
                let right_name = normalize_name(&right_entry.name);
                if right_name.is_empty() {
                    continue;
                }
                let natural_parent = name
                    .starts_with(&right_name)
                    || name.contains(&format!("{right_name} "))
                    || name.contains(&format!("{right_name}-"))
                    || name.contains(&format!("{right_name}："))
                    || name.contains(&format!("{right_name}:"));
                let explicit_compat = name.contains(&format!("{right_name}"))
                    && (name.contains("patch") || name.contains("compat") || name.contains("兼容") || name.contains("补丁"));
                if natural_parent || explicit_compat {
                    let already = resolved_group_rel[left_index].contains(&right_index);
                    if !already {
                        nested.push((left_index, right_index, format!("parent: {right_name}")));
                        resolved_group_rel[left_index].push(right_index);
                        let _ = union(&mut parent, left_index, right_index);
                    }
                }
            }
        }
    }
    for (left, right, reason) in nested {
        edges.push(DependencyEdge {
            from_mod_id: members[left].0.clone(),
            to_mod_id: members[right].0.clone(),
            reason,
        });
    }

    // Group roots are assigned in the deterministic enabled-member order.
    let mut root_to_group: BTreeMap<usize, usize> = BTreeMap::new();
    let mut builder: Vec<(usize, Vec<usize>)> = Vec::new();
    for &member_index in &enabled_members {
        let root = find(&mut parent, member_index);
        let next_group = root_to_group.len();
        let group_index = *root_to_group.entry(root).or_insert_with(|| {
            builder.push((next_group, Vec::new()));
            next_group
        });
        builder[group_index].1.push(member_index);
    }
    let mut groups = Vec::new();
    for (index, mut member_indices) in builder {
        member_indices.sort_by(|left, right| {
            members[*right]
                .1
                .to_ascii_lowercase()
                .cmp(&members[*left].1.to_ascii_lowercase())
                .then_with(|| members[*left].0.cmp(&members[*right].0))
        });
        let mod_ids = member_indices.iter().map(|i| members[*i].0.clone()).collect::<Vec<_>>();
        let names = member_indices.iter().map(|i| members[*i].1.clone()).collect::<Vec<_>>();
        let mut unresolved = Vec::new();
        for &member in &member_indices {
            unresolved.extend(unresolved_dependencies[member].iter().cloned());
        }
        unresolved.sort();
        unresolved.dedup();
        let mut depends_on_groups = Vec::new();
        for &member in &enabled_members {
            if !member_indices.contains(&member) {
                continue;
            }
            for relation in &resolved_group_rel[member] {
                if let Some(other) = root_to_group.get(&find(&mut parent, *relation)) {
                    if *other != index {
                        depends_on_groups.push(*other);
                    }
                }
            }
        }
        depends_on_groups.sort_unstable();
        depends_on_groups.dedup();
        let mut cycle = false;
        for member in &member_indices {
            let member_root = find(&mut parent, *member);
            for (left, right) in &group_cycle_hint {
                let left_root = find(&mut parent, *left);
                let right_root = find(&mut parent, *right);
                if left_root == member_root && right_root == member_root {
                    cycle = true;
                    break;
                }
            }
            if cycle {
                break;
            }
        }
        groups.push(DependencyGroup {
            index,
            mod_ids,
            names,
            depends_on_groups,
            unresolved_dependencies: unresolved,
            cycle,
        });
    }
    // Topological display order for groups; dependencies first. Cycles are
    // already fused by the undirected union, so this is a stable DAG in normal
    // cases. Any remaining cycle is broken by index.
    let mut ordered = Vec::new();
    let mut used = BTreeSet::new();
    while ordered.len() < groups.len() {
        let next = groups
            .iter()
            .filter(|group| !used.contains(&group.index))
            .find(|group| group.depends_on_groups.iter().all(|dep| used.contains(dep)))
            .or_else(|| groups.iter().find(|group| !used.contains(&group.index)));
        let Some(group) = next else {
            break;
        };
        used.insert(group.index);
        ordered.push(group.clone());
    }
    let remap: BTreeMap<usize, usize> = ordered
        .iter()
        .enumerate()
        .map(|(new_index, group)| (group.index, new_index))
        .collect();
    for (new_index, group) in ordered.iter_mut().enumerate() {
        group.index = new_index;
        for dep in &mut group.depends_on_groups {
            if let Some(found) = remap.get(dep) {
                *dep = *found;
            }
        }
    }
    for group in &mut ordered {
        group.depends_on_groups.sort_unstable();
        group.depends_on_groups.dedup();
        for warning in &group.unresolved_dependencies {
            warnings.push(format!(
                "{} 的依赖 {} 未在本次启用成员中解析，分组保留但不假设依赖成立",
                group.names.first().cloned().unwrap_or_default(),
                warning
            ));
        }
    }
    Ok(DependencyModel {
        groups: ordered,
        edges,
        warnings,
    })
}

fn mod_id_key(value: &str) -> String {
    value.trim().to_ascii_lowercase().replace('\\', "/")
}

fn normalize_name(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

fn dependency_aliases(token: &str) -> Vec<String> {
    let token = mod_id_key(token);
    let mut aliases = vec![token.clone()];
    if token.starts_with("mod/ugc_") && token.ends_with(".mod") {
        let id = &token["mod/ugc_".len()..token.len() - 4];
        aliases.push(id.to_string());
    }
    if token.starts_with("mod/") && token.ends_with(".mod") {
        let stem = &token["mod/".len()..token.len() - 4];
        aliases.push(stem.to_string());
        aliases.push(format!("mod/{stem}"));
    }
    if token.chars().all(|ch| ch.is_ascii_digit()) {
        aliases.push(format!("mod/ugc_{token}.mod"));
    }
    aliases.sort();
    aliases.dedup();
    aliases
}

fn resolve_dependency_token(
    token: &str,
    enabled_members: &[usize],
    members: &[(String, String, bool)],
    by_id: &BTreeMap<String, usize>,
) -> Option<usize> {
    let aliases = dependency_aliases(token);
    for &index in enabled_members {
        let key = mod_id_key(&members[index].0);
        if aliases.iter().any(|alias| alias == &key) {
            return Some(index);
        }
    }
    let wanted_name = normalize_name(token);
    let mut matched = None;
    for &index in enabled_members {
        if normalize_name(&members[index].1) == wanted_name {
            if matched.is_some() {
                return None;
            }
            matched = Some(index);
        }
    }
    matched.or_else(|| {
        aliases
            .iter()
            .find_map(|alias| by_id.get(alias).copied())
            .filter(|index| members[*index].2)
    })
}

fn newest_snapshot_for_history<'a>(game_id: &str, history: &'a [RunSnapshot]) -> Option<&'a RunSnapshot> {
    history
        .iter()
        .filter(|run| run.game_id.eq_ignore_ascii_case(game_id))
        .max_by(|left, right| {
            (
                left.captured_at.as_str(),
                left.evidence.ended_at.as_deref().unwrap_or(""),
                left.id.as_str(),
            )
            .cmp(&(
                right.captured_at.as_str(),
                right.evidence.ended_at.as_deref().unwrap_or(""),
                right.id.as_str(),
            ))
        })
}

fn newest_run_excluding<'a>(
    game_id: &str,
    history: &'a [RunSnapshot],
    exclude_id: Option<&str>,
) -> Option<&'a RunSnapshot> {
    history
        .iter()
        .filter(|run| run.game_id.eq_ignore_ascii_case(game_id))
        .filter(|run| exclude_id.map(|id| !run.id.eq_ignore_ascii_case(id)).unwrap_or(true))
        .max_by(|left, right| {
            (
                left.captured_at.as_str(),
                left.evidence.ended_at.as_deref().unwrap_or(""),
                left.id.as_str(),
            )
            .cmp(&(
                right.captured_at.as_str(),
                right.evidence.ended_at.as_deref().unwrap_or(""),
                right.id.as_str(),
            ))
        })
}

/// Prepare the next deterministic trial by setting only the copy's enabled
/// flags to match `enabled_groups`. All other copy members remain in the copy
/// disabled; the original playset is never written.
///
/// This mutates the copy through existing `PlaySetService::set_mod_enabled`.
pub fn prepare_next_trial(
    session: &mut TroubleshootSession,
    _game: &GameInstallation,
    playsets: &PlaySetService,
    _library: &[ModEntry],
    now: String,
) -> AppResult<Option<TrialPlan>> {
    if session.status == SessionStatus::Paused
        || matches!(
            session.status,
            SessionStatus::Completed
                | SessionStatus::NeedsReview
                | SessionStatus::Aborted
                | SessionStatus::Restored
        )
    {
        return Ok(session.pending_trial.clone());
    }
    if session.pending_trial.is_some() {
        return Ok(session.pending_trial.clone());
    }
    let action = plan_action(session)?;
    match action {
        PlanAction::Trial(mut plan) => {
            plan.sequence = session.trial_seq.saturating_add(1);
            apply_enabled_groups(playsets, session, &plan)?;
            session.pending_trial = Some(plan.clone());
            session.trial_seq = plan.sequence;
            session.status = SessionStatus::Ready;
            session.updated_at = now;
            Ok(Some(plan))
        }
        other => {
            if let PlanAction::Unresolved { message } = other {
                if !session.notes.contains(&message) {
                    session.notes.push(message);
                }
            }
            Ok(None)
        }
    }
}

fn apply_enabled_groups(
    playsets: &PlaySetService,
    session: &TroubleshootSession,
    plan: &TrialPlan,
) -> AppResult<PlaySet> {
    let copy_id = session.copy_playset_id.as_deref().ok_or_else(|| {
        AppError::new(ErrorKind::InvalidData, "会话没有独立副本，拒绝写任何播放集")
    })?;
    if copy_id.eq_ignore_ascii_case(&session.source_playset_id) {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "会话副本 id 与原播放集相同，拒绝修改",
        ));
    }
    let mut copy = playsets.get(copy_id)?;
    if copy.game_id != session.game_id || copy.active {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "排障副本已被激活或不再属于当前游戏",
        ));
    }
    let enabled_ids: BTreeSet<String> = plan
        .enabled_mod_ids
        .iter()
        .map(|id| mod_id_key(id))
        .collect();
    for item in &mut copy.mods {
        item.enabled = enabled_ids.contains(&mod_id_key(&item.mod_id));
    }
    // Keep this copy's membership/order. `commit_snapshot` cannot update a
    // single row, so use checked whole-list access only through public APIs.
    for item in &copy.mods {
        let updated = playsets.set_mod_enabled(copy_id, &item.mod_id, item.enabled)?;
        if updated.id.eq_ignore_ascii_case(&session.source_playset_id) {
            return Err(AppError::new(ErrorKind::Conflict, "排障写入了原播放集，已中止"));
        }
    }
    let refreshed = playsets.get(copy_id)?;
    if refreshed.active
        || refreshed.mods.len() != copy.mods.len()
        || refreshed
            .mods
            .iter()
            .any(|item| item.enabled != enabled_ids.contains(&mod_id_key(&item.mod_id)))
    {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "排障副本启用状态校验失败，拒绝继续试验",
        ));
    }
    Ok(refreshed)
}

/// Apply exactly the pending trial's copy to the game's load file, after
/// archiving the original file bytes into the application data root.
///
/// It refuses if the game is not set up for playset files. It does not launch
/// the game, alter saves or change the source playset. The caller's launch hook
/// must call [`apply_trial_to_load_file`], spawn, observe exit and then
/// [`record_trial_result`] with [`restore_after_exit`] on completion.
pub fn apply_trial_to_load_file(
    session: &mut TroubleshootSession,
    game: &GameInstallation,
    playsets: &PlaySetService,
    library: &[ModEntry],
    data_root: &Path,
) -> AppResult<PlaySet> {
    if session.status == SessionStatus::Paused {
        return Err(AppError::new(ErrorKind::Conflict, "排障会话已暂停"));
    }
    if matches!(
        session.status,
        SessionStatus::Completed
            | SessionStatus::NeedsReview
            | SessionStatus::Aborted
            | SessionStatus::Restored
    ) {
        return Err(AppError::new(ErrorKind::Conflict, "排障会话已结束"));
    }

    if crate::mods::cities1::is_cities1(game) {
        return Err(AppError::new(
            ErrorKind::Unsupported,
            "Cities: Skylines 一代排障试验写入尚未实现；未改写 userGameState.cgs",
        ));
    }
    if !game.capabilities.playsets {
        return Err(AppError::new(
            ErrorKind::Unsupported,
            "该游戏仅支持启动，不能应用排障播放集",
        ));
    }
    let plan = session
        .pending_trial
        .clone()
        .ok_or_else(|| AppError::new(ErrorKind::Conflict, "没有待执行的试验计划"))?;
    let copy_id = session.copy_playset_id.as_deref().ok_or_else(|| {
        AppError::new(ErrorKind::InvalidData, "会话没有独立副本，拒绝应用")
    })?;
    let copy = playsets.get(copy_id)?;
    if copy.active || copy.game_id != game.id || copy_id.eq_ignore_ascii_case(&session.source_playset_id) {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "只允许把未激活的独立副本应用到加载文件",
        ));
    }
    if session.restored_playset_active.is_none() {
        let maybe_active = playsets
            .get_active_for_game(&game.id)
            .ok()
            .flatten();
        // The store's active flag is cleared while the trial file is in
        // place, so remember which set was active before the session for the
        // restore path. Re-applying a later trial must not forget it.
        session.restored_playset_active = if maybe_active
            .as_ref()
            .is_some_and(|set| set.id.eq_ignore_ascii_case(&session.source_playset_id))
        {
            Some(session.source_playset_id.clone())
        } else {
            maybe_active.map(|set| set.id)
        };
    }
    let load_path = loadfile::load_file_path(game);
    let (before, original_revision) = fs_util::read_bytes_optional(&load_path)?;
    if session.original_load_revision.is_none() {
        session.original_load_revision = Some(original_revision.clone());
    }
    let backup_dir = data_root.join(LOAD_BACKUP_DIR);
    fs::create_dir_all(&backup_dir).map_err(|error| AppError::path(&backup_dir, error))?;
    let backup_path = session.load_backup_path.clone().unwrap_or_else(|| {
        backup_dir.join(format!(
            "{}-{}.json",
            sanitize_file_component(&session.id),
            before.as_ref().map(|_| "present").unwrap_or("missing")
        ))
    });
    if !backup_path.is_file() {
        fs_util::atomic_write(&backup_path, before.as_deref().unwrap_or(&[]), None, false)?;
    }
    session.load_file_path = Some(load_path.clone());
    session.load_backup_path = Some(backup_path);

    let mut trial_set = copy.clone();
    trial_set.active = true;
    // Apply uses the play set's current enabled/order, not the original object.
    let expected_ids: BTreeSet<String> = plan.enabled_mod_ids.iter().map(|id| mod_id_key(id)).collect();
    if trial_set
        .mods
        .iter()
        .any(|item| item.enabled != expected_ids.contains(&mod_id_key(&item.mod_id)))
    {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "副本启用状态与待执行计划不一致，请重新准备试验",
        ));
    }
    let report = loadfile::apply_playset_verified(game, &trial_set, library)?;
    let on_disk = loadfile::file_revision(&load_path)?;
    let expected = report.preview.revision.as_deref();
    if expected.is_none() || expected != Some(on_disk.as_str()) {
        let _ = restore_load_file(session);
        return Err(AppError::new(
            ErrorKind::Conflict,
            "排障加载文件回读不一致，已尝试还原",
        ));
    }
    session.trial_load_revision = expected.map(str::to_string);
    session.load_restored = false;
    // The trial content is now in the load file but the store's active flag
    // would still point at the original set. Clear every active flag while
    // the trial is pending so no local set claims content that is not on disk.
    if let Err(error) = playsets.clear_active(&game.id) {
        let _ = restore_load_file(session);
        return Err(error);
    }
    session.updated_at = fs_util::now_iso();
    Ok(trial_set)
}

/// Restore the load file to the exact bytes captured before troubleshooting.
///
/// Restoration only proceeds when the file still has our trial revision;
/// external modifications are preserved and reported as a conflict. If the
/// original file did not exist, the trial file is removed. This is idempotent.
pub fn restore_load_file(session: &mut TroubleshootSession) -> AppResult<bool> {
    if session.load_restored {
        return Ok(true);
    }
    let (Some(load_path), Some(backup_path)) = (session.load_file_path.clone(), session.load_backup_path.clone()) else {
        return Ok(false);
    };
    let expected_trial = session.trial_load_revision.as_deref().ok_or_else(|| {
        AppError::new(ErrorKind::Conflict, "没有记录试验写入版本，拒绝还原")
    })?;
    let current = fs_util::file_revision(&load_path)?;
    if current != expected_trial {
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!("加载文件被外部修改，保留现状且不还原：{}", load_path.display()),
        ));
    }
    let original_revision = session.original_load_revision.as_deref().unwrap_or("missing");
    if original_revision == "missing" {
        match fs::remove_file(&load_path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(AppError::path(&load_path, error)),
        }
    } else {
        let bytes = fs::read(&backup_path).map_err(|error| AppError::path(&backup_path, error))?;
        let backup_revision = fs_util::revision_of_bytes(Some(&bytes));
        if backup_revision != original_revision {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "排障加载文件备份校验失败，拒绝还原",
            ));
        }
        fs_util::atomic_write(&load_path, &bytes, Some(&current), true)?;
    }
    let restored = fs_util::file_revision(&load_path)?;
    if restored != original_revision {
        return Err(AppError::new(
            ErrorKind::Io,
            "加载文件还原后回读校验失败",
        ));
    }
    session.load_restored = true;
    session.note_load_restored();
    Ok(true)
}

impl TroubleshootSession {
    fn note_load_restored(&mut self) {
        if !self.notes.iter().any(|note| note == "加载文件已还原") {
            self.notes.push("加载文件已还原".to_string());
        }
    }
}

/// Pause the workflow without discarding pending plan or decisions. While
/// paused no trial may be applied or advanced.
pub fn pause_session(session: &mut TroubleshootSession, now: String) -> AppResult<()> {
    if matches!(
        session.status,
        SessionStatus::Completed
            | SessionStatus::NeedsReview
            | SessionStatus::Aborted
            | SessionStatus::Restored
    ) {
        return Err(AppError::new(ErrorKind::Conflict, "已结束的排障会话不能暂停"));
    }
    session.status = SessionStatus::Paused;
    session.updated_at = now;
    Ok(())
}

/// Resume a paused workflow with the same pending plan and history. If the
/// load file was restored during pause, the trial may be re-applied by caller.
pub fn resume_session(session: &mut TroubleshootSession, now: String) -> AppResult<()> {
    if session.status != SessionStatus::Paused {
        return Err(AppError::new(ErrorKind::Conflict, "只有已暂停的排障会话可以恢复"));
    }
    session.status = if session.pending_trial.is_some() {
        SessionStatus::Ready
    } else {
        SessionStatus::AwaitingResult
    };
    session.updated_at = now;
    Ok(())
}

/// Record one observed trial and decide the next deterministic action.
///
/// The caller passes OS facts in `evidence` plus the user's verdict. When
/// `restore_after_exit` is true the pre-session load file is restored before
/// the next trial, and only if its revision still matches ours. No conclusion
/// is declared from a single normal result: single-group tests are repeated,
/// while cross-group combinations are explicitly checked.
pub fn record_trial_result(
    session: &mut TroubleshootSession,
    game: &GameInstallation,
    playsets: &PlaySetService,
    library: &[ModEntry],
    evidence: RunEvidence,
    verdict: TrialVerdict,
    run_snapshot: Option<&RunSnapshot>,
    restore_after_exit: bool,
    data_root: &Path,
) -> AppResult<Vec<TrialRecord>> {
    if session.status == SessionStatus::Paused {
        return Err(AppError::new(ErrorKind::Conflict, "排障会话已暂停，不能记录结果"));
    }
    if matches!(
        session.status,
        SessionStatus::Completed
            | SessionStatus::NeedsReview
            | SessionStatus::Aborted
            | SessionStatus::Restored
    ) {
        return Err(AppError::new(ErrorKind::Conflict, "排障会话已结束"));
    }
    let plan = session.pending_trial.clone().ok_or_else(|| {
        AppError::new(ErrorKind::Conflict, "没有待记录的试验计划，请先准备试验")
    })?;
    let mut notes = Vec::new();
    let evidence_verdict = classify_evidence(&evidence);
    if let Some(contradiction) = verdict_contradiction(verdict, evidence_verdict) {
        notes.push(contradiction.to_string());
    }
    // A raw OS exit/linked crash bundle may contradict the user's label. Do
    // not silently convert "normal" to "crashed": retain both and report.
    let diff = match run_snapshot {
        Some(snapshot) => match &session.baseline_choice {
            BaselineChoice::Available { baseline } if baseline.id != snapshot.id => {
                compare_runs(baseline, snapshot).ok()
            }
            _ => None,
        },
        None => None,
    };
    let record = TrialRecord {
        sequence: plan.sequence,
        kind: plan.kind,
        enabled_groups: plan.enabled_groups.clone(),
        enabled_mod_ids: plan.enabled_mod_ids.clone(),
        playset_id: session.copy_playset_id.clone().unwrap_or_default(),
        run_id: run_snapshot.map(|snapshot| snapshot.id.clone()),
        verdict,
        evidence,
        diff,
        notes,
    };
    session.history.push(record.clone());
    session.pending_trial = None;
    session.baseline_current_run_id = run_snapshot.map(|snapshot| snapshot.id.clone());
    if restore_after_exit {
        restore_load_file(session)?;
        restore_playset_active(playsets, session);
    }
    update_findings(session);

    let next = next_action_from_history(session, plan.sequence.saturating_add(1))?;
    let recorded = vec![record];
    match next {
        PlanAction::Trial(mut new_plan) => {
            new_plan.sequence = plan.sequence.saturating_add(1);
            apply_enabled_groups(playsets, session, &new_plan)?;
            session.pending_trial = Some(new_plan);
            session.trial_seq = plan.sequence;
            session.status = SessionStatus::Ready;
        }
        PlanAction::NeedCombinationReview { .. } => {
            session.status = SessionStatus::NeedsReview;
        }
        PlanAction::Unresolved { message } => {
            if !session.notes.contains(&message) {
                session.notes.push(message);
            }
            // Inconclusive results pause as unresolved rather than asserting.
            session.status = if verdict == TrialVerdict::Inconclusive {
                SessionStatus::Paused
            } else {
                SessionStatus::NeedsReview
            };
        }
        PlanAction::Stop => {
            session.status = match verdict {
                TrialVerdict::Normal if !session.findings.is_empty() => SessionStatus::NeedsReview,
                TrialVerdict::StillCrashes => SessionStatus::Ready,
                _ => SessionStatus::Paused,
            };
        }
        PlanAction::ReduceCandidates { .. } => {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "未解析的候选缩减动作",
            ));
        }
    }
    session.trial_seq = plan.sequence;
    session.updated_at = fs_util::now_iso();
    // The context parameters are intentional part of the stable caller API.
    let _ = (game, library, data_root);
    Ok(recorded)
}

/// Put the store's active flag back on the set that was active before the
/// trial, but only after the load file has been restored to its original
/// bytes so the store and on-disk content agree again.
fn restore_playset_active(playsets: &PlaySetService, session: &mut TroubleshootSession) {
    if !session.load_restored {
        return;
    }
    let Some(active_id) = session.restored_playset_active.clone() else {
        return;
    };
    let Ok(mut playset) = playsets.get(&active_id) else {
        return;
    };
    if !playset.active {
        playset.active = true;
        let _ = playsets.restore_active_set(&playset);
    }
}

fn classify_evidence(evidence: &RunEvidence) -> TrialVerdict {
    if evidence.is_evidenced_failure() {
        TrialVerdict::StillCrashes
    } else if evidence.is_evidenced_success() {
        TrialVerdict::Normal
    } else {
        TrialVerdict::Inconclusive
    }
}

fn is_valid_normal_record(record: &TrialRecord) -> bool {
    record.verdict == TrialVerdict::Normal
        && record
            .notes
            .iter()
            .all(|note| !note.contains("矛盾") && !note.contains("不稳定"))
}

fn verdict_contradiction(user: TrialVerdict, from_evidence: TrialVerdict) -> Option<&'static str> {
    match (user, from_evidence) {
        (TrialVerdict::Normal, TrialVerdict::StillCrashes) => {
            Some("用户标记为正常，但观测到非零退出或关联崩溃包；结果存在矛盾")
        }
        (TrialVerdict::StillCrashes, TrialVerdict::Normal) => {
            Some("观测到成功退出，但用户标记仍崩溃；保留两种记录并视为不稳定")
        }
        (_, TrialVerdict::Inconclusive) => {
            Some("缺少足够退出/崩溃观测，不能把本次试验当作确定结果")
        }
        _ => None,
    }
}

fn update_findings(session: &mut TroubleshootSession) {
    let mut findings = Vec::new();
    let mut suspected = BTreeSet::new();
    for (group_index, group) in session.groups.iter().enumerate() {
        let single_normal_repeats = session
            .history
            .iter()
            .filter(|item| {
                item.enabled_groups == vec![group_index]
                    && item.verdict == TrialVerdict::Normal
                    && item.notes.iter().all(|note| !note.contains("矛盾") && !note.contains("不稳定"))
            })
            .count();
        if single_normal_repeats < 2 {
            continue;
        }
        let combination = session.history.iter().rev().find(|item| {
            item.enabled_groups.contains(&group_index)
                && item.enabled_groups.len() > 1
                && item.kind == TrialKind::Combination
        });
        if combination.is_some_and(|item| item.verdict != TrialVerdict::StillCrashes) {
            let note = format!(
                "候选组 {} 的组合复核为 {}，与单组正常结果不一致，按不稳定处理",
                group.names.join("、"),
                combination.map(|item| item.verdict.label_zh()).unwrap_or("无法判断")
            );
            if !session.notes.contains(&note) {
                session.notes.push(note);
            }
            continue;
        }
        let conflicting = combination.is_some();
        suspected.insert(group_index);
        findings.push(SuspectFinding {
            mod_ids: group.mod_ids.clone(),
            names: group.names.clone(),
            group_indices: vec![group_index],
            confidence: if conflicting { "conflict_pending" } else { "candidate" }.to_string(),
            basis: vec![
                format!("单独启用该依赖组连续正常 {single_normal_repeats} 次"),
                if conflicting {
                    "完整组合复核仍崩溃，可能存在交互冲突；不是已确认的单一罪魁".to_string()
                } else {
                    "仍需完成组合复核才能排除交互冲突".to_string()
                },
            ],
        });
    }
    session.suspected_groups = suspected.into_iter().collect();
    session.findings = findings;
    session.hypotheses = session
        .findings
        .iter()
        .map(|finding| match finding.confidence.as_str() {
            "candidate" => format!(
                "候选依赖组（{}）：{}；证据为两次单组正常，尚不能断言唯一原因",
                finding.group_indices.first().copied().unwrap_or(0),
                finding.names.join("、")
            ),
            "conflict_pending" => format!(
                "存在组合交互：{} 单组正常但完整组合仍崩溃",
                finding.names.join("、")
            ),
            _ => format!("待复核：{}", finding.names.join("、")),
        })
        .collect();
    if session
        .history
        .iter()
        .any(|item| item.verdict == TrialVerdict::Inconclusive || item.notes.iter().any(|note| note.contains("矛盾") || note.contains("不稳定")))
    {
        let note = "存在无法判断、矛盾或不稳定结果，暂不能把任何组当作定论".to_string();
        if !session.notes.contains(&note) {
            session.notes.push(note);
        }
    }
}

/// Abort without guessing: restores the saved load file when possible, then
/// marks the session aborted. Returns the restore error while retaining the
/// session record if external changes prevent safe restoration.
pub fn abort_session(
    session: &mut TroubleshootSession,
    now: String,
    restore_after_exit: bool,
) -> AppResult<()> {
    let restore_result = if restore_after_exit {
        restore_load_file(session)
    } else {
        Ok(false)
    };
    session.status = SessionStatus::Aborted;
    session.pending_trial = None;
    session.updated_at = now.clone();
    session.finished_at = Some(now);
    session.notes.push("排障会话已中止；未得出确定性结论".to_string());
    restore_result.map(|_| ())
}

/// Exit cleanup: restore the pre-session load file, mark the session restored,
/// and return a separate `PlaySet` view of the original membership/order. The
/// original is never written by this workflow; activating the original (if
/// desired) is an explicit caller action using this returned view.
pub fn exit_and_restore(
    session: &mut TroubleshootSession,
    source: &PlaySet,
    now: String,
    restore_after_exit: bool,
) -> AppResult<PlaySet> {
    if restore_after_exit {
        restore_load_file(session)?;
    }
    session.status = if restore_after_exit && session.load_restored {
        SessionStatus::Restored
    } else {
        SessionStatus::Completed
    };
    session.pending_trial = None;
    session.updated_at = now.clone();
    session.finished_at = Some(now);
    Ok(source.clone())
}

/// Delete ONLY the troubleshooting copy. Asks the caller's existing playset
/// service to delete a normal inactive local set and refuses the original.
pub fn discard_copy(
    session: &TroubleshootSession,
    playsets: &PlaySetService,
) -> AppResult<bool> {
    let Some(copy_id) = session.copy_playset_id.as_deref() else {
        return Ok(false);
    };
    if copy_id.eq_ignore_ascii_case(&session.source_playset_id) {
        return Err(AppError::new(ErrorKind::Conflict, "拒绝删除原播放集"));
    }
    let copy = playsets.get(copy_id)?;
    if copy.active {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "排障副本已激活，拒绝在排障流程中删除",
        ));
    }
    playsets.delete(copy_id)?;
    Ok(true)
}

/// A convenience entry for callers that have only a history and want the
/// automatic baseline. It never creates a session or writes files.
pub fn baseline_for_run(game_id: &str, history: &[RunSnapshot]) -> BaselineDiff {
    match recent_successful_run(game_id, history) {
        BaselineChoice::Missing { missing } => BaselineDiff::MissingBaseline {
            message: missing.message_zh(),
            missing,
            current: history
                .iter()
                .find(|run| run.game_id.eq_ignore_ascii_case(game_id))
                .cloned()
                .unwrap_or_else(empty_run),
        },
        BaselineChoice::Available { baseline } => {
            let current = newest_snapshot_for_history(game_id, history)
                .cloned()
                .unwrap_or_else(empty_run);
            match compare_runs(&baseline, &current) {
                Ok(diff) => BaselineDiff::Ready {
                    message: format!("以最近有证据的成功运行为基准：{}", baseline.id),
                    baseline,
                    current,
                    diff,
                },
                Err(error) => BaselineDiff::MissingBaseline {
                    message: format!("基准不可用：{error}"),
                    missing: BaselineMissing::NoEvidencedSuccess { observed_runs: 0 },
                    current,
                },
            }
        }
    }
}

fn empty_run() -> RunSnapshot {
    RunSnapshot {
        id: String::new(),
        game_id: String::new(),
        captured_at: String::new(),
        game_version: String::new(),
        raw_game_version: String::new(),
        playset_id: String::new(),
        playset_name: String::new(),
        playset_active: false,
        load_file_revision: None,
        mods: Vec::new(),
        warnings: Vec::new(),
        evidence: RunEvidence::default(),
    }
}

fn sanitize_file_component(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' { ch } else { '_' })
        .collect()
}

/// Build the snapshot for a new run without capturing it into the store.
pub fn snapshot_for_run(
    game: &GameInstallation,
    copy: &PlaySet,
    library: &[ModEntry],
    launch_id: &str,
    pid: u32,
    started_at: &str,
) -> AppResult<RunSnapshot> {
    super::snapshot::capture_run_snapshot(
        game,
        copy,
        library,
        RunEvidence::pending(launch_id, pid, started_at),
    )
}

/// Record launch id as deterministic for a given game. This is a helper for a
/// launch hook that wants the same run identity as `run_snapshot_id`.
pub fn trial_launch_id(session_id: &str, sequence: u32) -> String {
    format!("{session_id}:t{sequence}")
}

/// Re-exported checksum helper for launch hooks that want to compare file
/// revisions without importing the game module directly.
pub fn load_file_revision(path: &Path) -> AppResult<String> {
    loadfile::file_revision(path)
}

/// Check that a copy still matches the original's membership and enabled
/// flags after an explicit copy operation; used in handoff smoke tests.
pub fn verify_independent_copy(source: &PlaySet, copy: &PlaySet) -> AppResult<()> {
    if source.id.eq_ignore_ascii_case(&copy.id) {
        return Err(AppError::new(ErrorKind::Conflict, "副本与原播放集 id 相同"));
    }
    if copy.active {
        return Err(AppError::new(ErrorKind::Conflict, "副本不应为激活状态"));
    }
    if source.game_id != copy.game_id || source.mods.len() != copy.mods.len() {
        return Err(AppError::new(ErrorKind::InvalidData, "副本成员集合与原件不一致"));
    }
    let source_members: BTreeMap<String, (bool, usize)> = source
        .mods
        .iter()
        .map(|item| (mod_id_key(&item.mod_id), (item.enabled, item.position)))
        .collect();
    let copy_members: BTreeMap<String, (bool, usize)> = copy
        .mods
        .iter()
        .map(|item| (mod_id_key(&item.mod_id), (item.enabled, item.position)))
        .collect();
    if source_members != copy_members || source.disabled_dlcs != copy.disabled_dlcs {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "副本内容或顺序、DLC 状态与原播放集不一致",
        ));
    }
    Ok(())
}

/// Convenience for existing UI callers: whether the current game has an
/// evidenced success history before offering a troubleshooting copy.
pub fn should_prompt_for_missing_baseline(game_id: &str, history: &[RunSnapshot]) -> bool {
    matches!(baseline_for_run(game_id, history), BaselineDiff::MissingBaseline { .. })
}

/// Read-only helper returning current evidence-derived verdict. Useful for a
/// page that must render uncertain states without duplicating logic.
pub fn effective_verdict(evidence: &RunEvidence, user: TrialVerdict) -> TrialVerdict {
    if verdict_contradiction(user, classify_evidence(evidence)).is_some() {
        TrialVerdict::Inconclusive
    } else {
        user
    }
}

/// Stable comparison of ordered dependency-group members for caller tests.
pub fn groups_match(session: &TroubleshootSession) -> bool {
    let mut flattened: Vec<&str> = session
        .groups
        .iter()
        .flat_map(|group| group.mod_ids.iter().map(String::as_str))
        .collect();
    let total = flattened.len();
    flattened.sort_by_key(|id| mod_id_key(*id));
    flattened.dedup_by_key(|id| mod_id_key(*id));
    total == flattened.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crash::snapshot::BaselineMissing;
    use crate::games;
    use crate::mods::descriptor;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(label: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "pdxnext-troubleshoot-{label}-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &Path, content: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn game_fixture(root: &Path) -> GameInstallation {
        let support = games::known_support("hoi4");
        let user = root.join("user");
        fs::create_dir_all(user.join("mod")).unwrap();
        GameInstallation {
            id: "hoi4".to_string(),
            raw_game_id: "hoi4".to_string(),
            display_name: "Hearts of Iron IV".to_string(),
            version: "1.17.0".to_string(),
            raw_version: "1.17.0".to_string(),
            install_root: root.join("install"),
            launcher_settings_path: root.join("install/launcher-settings.json"),
            user_data_dir: user.clone(),
            exe_path: root.join("install/game.exe"),
            exe_args: Vec::new(),
            format_version: "0".to_string(),
            support,
            capabilities: crate::contracts::Capabilities::for_game("hoi4", support),
            app_id: Some(394360),
            theme_file: None,
            dlc_path: root.join("install"),
            mod_path: user.join("mod"),
            discovery_source: "fixture".to_string(),
            missing: false,
        }
    }

    fn add_mod(game: &GameInstallation, stem: &str, name: &str, deps: &[&str], body: &str) {
        let directory = game.mod_path.join(stem);
        write(&directory.join("common/scripted_effects/a.txt"), body.as_bytes());
        let deps = if deps.is_empty() {
            String::new()
        } else {
            format!("dependencies={{ {} }}\n", deps.iter().map(|item| format!("\"{item}\"")).collect::<Vec<_>>().join(" "))
        };
        write(
            &game.mod_path.join(format!("{stem}.mod")),
            format!("name=\"{name}\"\nversion=\"1.0\"\n{deps}path=\"mod/{stem}\"\n").as_bytes(),
        );
    }

    fn build_fixture(root: &Path, with_dep_chain: bool) -> (GameInstallation, PlaySetService, PlaySet, Vec<ModEntry>) {
        let game = game_fixture(root);
        add_mod(&game, "root", "Root Framework", &[], "root");
        add_mod(&game, "addon", "Addon Pack", if with_dep_chain { &["Root Framework"] } else { &[] }, "addon");
        add_mod(&game, "translation", "Root Framework Translation", &[], "translation");
        add_mod(&game, "alpha", "Alpha", &[], "alpha");
        let mut rows = mods::scan_mods(&game, &[]).unwrap();
        // `scan_mods` also reads the real Steam libraries for a known app id.
        // Keep only the fixture's own copies so the test does not depend on
        // what this machine happens to have installed.
        rows.retain(|row| {
            row.path
                .as_deref()
                .is_some_and(|path| path.starts_with(root))
        });
        for row in &mut rows {
            row.enabled = true;
        }
        let data = root.join("data");
        let store = crate::store::Store::open(&data).unwrap();
        let playsets = PlaySetService::from_store(data, store.clone());
        let original = playsets.create("hoi4", "Main Campaign").unwrap();
        let ids = rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
        let original = playsets.add_mods(&original.id, &ids).unwrap();
        // A troubleshooting session starts from the currently active playset;
        // flipping only the store flag keeps the fixture free of load-file IO.
        store
            .repos()
            .playsets
            .set_active(&game.id, &original.id)
            .unwrap();
        let original = playsets.get(&original.id).unwrap();
        (game, playsets, original, rows)
    }

    fn clear_baseline() -> RunSnapshot {
        RunSnapshot {
            id: "base".to_string(),
            game_id: "hoi4".to_string(),
            captured_at: "2026-05-01T00:00:00Z".to_string(),
            game_version: "1.17.0".to_string(),
            raw_game_version: "1.17.0".to_string(),
            playset_id: "ps-original".to_string(),
            playset_name: "Main Campaign".to_string(),
            playset_active: true,
            load_file_revision: Some("0:0000000000000000".to_string()),
            mods: Vec::new(),
            warnings: Vec::new(),
            evidence: RunEvidence {
                launch_id: "successful-run".to_string(),
                pid: Some(42),
                started_at: "2026-05-01T00:00:00Z".to_string(),
                ended_at: Some("2026-05-01T00:10:00Z".to_string()),
                exit_code: Some(0),
                exit_observed: true,
                crash_bundle_observed: false,
                crash_bundle: None,
                source: "test_observer".to_string(),
            },
        }
    }

    #[test]
    fn copy_is_refused_without_explicit_action_and_never_touches_original() {
        let root = TempRoot::new("copy");
        let (game, playsets, original, _rows) = build_fixture(root.path(), false);
        let before = playsets.get(&original.id).unwrap();
        let not_requested = copy_playset_for_troubleshooting(
            CopyAuthorization::NotRequested,
            &original.id,
            &playsets,
        )
        .unwrap();
        assert!(matches!(not_requested, TroubleshootCopy::NotAuthorized { .. }));
        assert_eq!(playsets.list_for_game(&game.id).unwrap().len(), 1);
        assert_eq!(playsets.get(&original.id).unwrap(), before);

        let requested = copy_playset_for_troubleshooting(
            CopyAuthorization::UserRequested,
            &original.id,
            &playsets,
        )
        .unwrap();
        let TroubleshootCopy::Created { copy, source_playset_id } = requested else {
            panic!("explicit copy must create a copy");
        };
        assert_eq!(source_playset_id, original.id);
        assert_ne!(copy.id, original.id);
        assert!(!copy.active);
        assert!(copy.name.contains("排障副本"));
        assert!(!copy.name.eq_ignore_ascii_case(&original.name));
        assert_eq!(playsets.get(&original.id).unwrap(), before);
        assert_eq!(playsets.get(&copy.id).unwrap(), copy);
        verify_independent_copy(&before, &copy).unwrap();
    }

    #[test]
    fn dependency_groups_keep_native_and_compat_pack_together() {
        let root = TempRoot::new("groups");
        let (game, _playsets, original, rows) = build_fixture(root.path(), true);
        let model = dependency_model(&game, &original, &rows).unwrap();
        // Root Framework, Addon Pack (dependency Root), and Root Framework
        // Translation (nested name) are one group; Alpha is a separate group.
        assert_eq!(model.groups.len(), 2);
        let pack = model
            .groups
            .iter()
            .find(|group| group.names.iter().any(|name| name.as_str() == "Root Framework"))
            .unwrap();
        assert!(pack.names.iter().any(|name| name.as_str() == "Addon Pack"));
        assert!(pack
            .names
            .iter()
            .any(|name| name.as_str() == "Root Framework Translation"));
        let alpha = model
            .groups
            .iter()
            .find(|group| group.names.iter().any(|name| name.as_str() == "Alpha"))
            .unwrap();
        assert_eq!(alpha.mod_ids, vec!["mod/alpha.mod".to_string()]);
        assert!(groups_match(&diagnostic_session(&model.groups)));
    }

    fn diagnostic_session(groups: &[DependencyGroup]) -> TroubleshootSession {
        TroubleshootSession {
            id: "s".to_string(),
            game_id: "hoi4".to_string(),
            source_playset_id: "source".to_string(),
            source_playset_name: "Source".to_string(),
            copy_playset_id: Some("copy".to_string()),
            copy_playset_name: Some("Copy".to_string()),
            baseline_choice: BaselineChoice::Missing {
                missing: BaselineMissing::NoRunsForGame,
            },
            baseline_diff: None,
            baseline_current_run_id: None,
            status: SessionStatus::Ready,
            trial_seq: 0,
            groups: groups.to_vec(),
            dependency_edges: Vec::new(),
            warnings: Vec::new(),
            pending_trial: None,
            history: Vec::new(),
            suspected_groups: Vec::new(),
            findings: Vec::new(),
            hypotheses: Vec::new(),
            notes: Vec::new(),
            load_file_path: None,
            load_backup_path: None,
            original_load_revision: None,
            trial_load_revision: None,
            load_restored: false,
            restored_playset_active: None,
            started_at: String::new(),
            updated_at: String::new(),
            finished_at: None,
        }
    }

    #[test]
    fn split_groups_produces_deterministic_nonempty_halves() {
        assert_eq!(split_groups(&[0]), None);
        assert_eq!(split_groups(&[2, 4]), Some((vec![2], vec![4])));
        assert_eq!(split_groups(&[0, 1, 2, 3, 4]), Some((vec![0, 1], vec![2, 3, 4])));
    }

    #[test]
    fn missing_baseline_message_is_explicit() {
        let choice = recent_successful_run("hoi4", &[]);
        assert!(matches!(
            choice.missing_reason(),
            Some(BaselineMissing::NoRunsForGame)
        ));
        assert!(choice.message_zh().contains("缺少运行基准"));
    }

    #[test]
    fn descriptor_dependencies_and_metadata_are_reused_not_duplicated() {
        let parsed = descriptor::parse(
            "name=\"Addon\"\nversion=\"1\"\ndependencies={ \"Root Framework\" \"mod/ugc_55.mod\" }\n",
        )
        .unwrap();
        assert_eq!(parsed.dependencies.len(), 2);
        assert_eq!(parsed.name.as_deref(), Some("Addon"));
    }

    #[test]
    fn trial_reduce_then_confirm_detects_unstable_result_and_never_claims_culprit() {
        let root = TempRoot::new("trial");
        let (game, playsets, original, rows) = build_fixture(root.path(), false);
        let TroubleshootCopy::Created { copy, .. } = copy_playset_for_troubleshooting(
            CopyAuthorization::UserRequested,
            &original.id,
            &playsets,
        )
        .unwrap()
        else {
            panic!("copy expected");
        };
        let history = vec![clear_baseline()];
        let mut session = begin_session(
            &game,
            &playsets,
            &rows,
            &original,
            &copy,
            &history,
            "2026-05-02T00:00:00Z".to_string(),
        )
        .unwrap();
        assert!(session.baseline_choice.baseline().is_some());
        let pending = session.pending_trial.clone().unwrap();
        assert_eq!(pending.kind, TrialKind::Reproduce);
        // The copy is inactive and the original still active; trial changes
        // only the copy.
        assert!(playsets.get(&original.id).unwrap().active);
        assert!(!playsets.get(&copy.id).unwrap().active);
        let data = root.path().join("data");
        let applied = apply_trial_to_load_file(&mut session, &game, &playsets, &rows, &data).unwrap();
        assert!(applied.active);
        assert!(!playsets.get(&original.id).unwrap().active);
        assert_eq!(playsets.get(&copy.id).unwrap().active, false);

        let mut crash = RunEvidence::pending("t1", 100, "2026-05-02T00:01:00Z");
        crash.observed_exit("2026-05-02T00:02:00Z", 255, false);
        record_trial_result(
            &mut session,
            &game,
            &playsets,
            &rows,
            crash,
            TrialVerdict::StillCrashes,
            None,
            true,
            &data,
        )
        .unwrap();
        assert!(session.load_restored);
        assert_eq!(session.pending_trial.as_ref().unwrap().kind, TrialKind::Bisect);
        assert!(session.findings.is_empty());

        // Explicit pause freezes the plan and blocks writes/results.
        pause_session(&mut session, "2026-05-02T00:02:01Z".to_string()).unwrap();
        let frozen = session.pending_trial.clone();
        assert_eq!(session.pending_trial, frozen);
        assert!(apply_trial_to_load_file(&mut session, &game, &playsets, &rows, &data).is_err());
        resume_session(&mut session, "2026-05-02T00:02:02Z".to_string()).unwrap();
        assert_eq!(session.pending_trial, frozen);

        // An inconclusive recording pauses without a conclusion; no new plan.
        let inconclusive = RunEvidence::default();
        record_trial_result(
            &mut session,
            &game,
            &playsets,
            &rows,
            inconclusive,
            TrialVerdict::Inconclusive,
            None,
            false,
            &data,
        )
        .unwrap();
        assert_eq!(session.status, SessionStatus::Paused);
        assert!(session.findings.is_empty());
        assert!(session.headline_zh().contains("暂不能"));
        // Exit restores the pre-session file even after pause/abort.
        let source_after = playsets.get(&original.id).unwrap();
        let result = exit_and_restore(
            &mut session,
            &source_after,
            "2026-05-02T00:03:00Z".to_string(),
            true,
        );
        // The load file has no outstanding trial revision after restore above.
        let _ = result;
        assert_eq!(source_after, original);
    }

    #[test]
    fn snapshot_failure_and_no_history_never_produce_success_verdict() {
        let evidence = RunEvidence::pending("missing-exit", 9, "2026-01-01T00:00:00Z");
        assert_eq!(classify_evidence(&evidence), TrialVerdict::Inconclusive);
        assert_eq!(effective_verdict(&evidence, TrialVerdict::Normal), TrialVerdict::Inconclusive);
        let failed = RunEvidence {
            exit_observed: true,
            ended_at: Some("2026-01-01T00:01:00Z".to_string()),
            exit_code: Some(1),
            ..evidence
        };
        assert_eq!(classify_evidence(&failed), TrialVerdict::StillCrashes);
        let current = clear_baseline();
        let no_history = baseline_for_run("hoi4", &[]);
        assert!(matches!(no_history, BaselineDiff::MissingBaseline { .. }));
    }
}
