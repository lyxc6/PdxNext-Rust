use super::sync::{
    plan_sync, resolve_sync, ConflictResolution, PlaysetSnapshot, SyncBaseline, SyncBinding,
    SyncDecision, SyncError, SyncMerge, SyncPlan,
};
use crate::contracts::{AppError, AppResult, ErrorKind};
use crate::games::fs_util;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const STORE_VERSION: u32 = 1;
pub const STORE_FILE: &str = "paradox-mods-sync.json";

/// One end of a bound playset paired with its backend version token.
///
/// A backend must change `revision` whenever `snapshot` changes and must
/// reject a conditioned write carrying a revision other than its current one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub snapshot: PlaysetSnapshot,
    pub revision: String,
}

/// What the two backends actually returned after a verified write.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Readback {
    pub local: Endpoint,
    pub cloud: Endpoint,
}

/// Side-effect boundary injected by the caller for one bound playset.
///
/// `active_account` reports the live signed-in account, so the orchestrator
/// can stop a task before every external read and write, including when the
/// user switches accounts while a multi-end write is running. Returning `None`
/// means signed out. Backends should also enforce the same guard themselves;
/// a stale revision or inactive account is reported as `ErrorKind::Conflict`.
pub trait SyncBackend {
    fn active_account(&self) -> AppResult<Option<String>>;
    fn local(&mut self, binding: &SyncBinding) -> AppResult<Endpoint>;
    fn cloud(&mut self, binding: &SyncBinding) -> AppResult<Endpoint>;
    fn write_local(
        &mut self,
        binding: &SyncBinding,
        expected_revision: &str,
        desired: &PlaysetSnapshot,
    ) -> AppResult<()>;
    fn write_cloud(
        &mut self,
        binding: &SyncBinding,
        expected_revision: &str,
        desired: &PlaysetSnapshot,
    ) -> AppResult<()>;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSync {
    pub account_id: String,
    pub game_id: String,
    pub local_playset_id: String,
    pub cloud_playset_id: String,
    pub last_success: Option<SyncBaseline>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UploadState {
    Pending,
    Complete,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredUploadItem {
    pub mod_id: i32,
    pub enabled: bool,
    pub order: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredUpload {
    pub account_id: String,
    pub game_id: String,
    pub local_playset_id: String,
    pub cloud_name: String,
    #[serde(default)]
    pub staging_name: String,
    pub expected_ids: Vec<i32>,
    #[serde(default)]
    pub creation_attempted: bool,
    pub cloud_playset_id: Option<i32>,
    pub items: Vec<StoredUploadItem>,
    pub state: UploadState,
    pub last_error: Option<String>,
}

impl StoredUpload {
    fn validate(&self) -> AppResult<()> {
        if self.account_id.trim().is_empty()
            || self.game_id.trim().is_empty()
            || self.local_playset_id.trim().is_empty()
            || self.cloud_name.trim().is_empty()
            || self.cloud_name.chars().count() > 100
            || self.cloud_name.chars().any(char::is_control)
            || !self.staging_name.is_empty() && (
                self.staging_name.chars().count() > 100
                || self.staging_name.chars().any(char::is_control)
            )
        {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "云端上传任务缺少有效标识",
            ));
        }
        if self.cloud_playset_id.is_some_and(|id| id <= 0) {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "云端上传任务包含无效目标",
            ));
        }
        if self.creation_attempted
            && self.cloud_playset_id.is_none()
            && !self.staging_name.starts_with("PdxNext staging ")
        {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "云端上传任务缺少待找回的暂存名",
            ));
        }
        if self.items.iter().any(|item| {
            item.mod_id <= 0 || item.order < 0 || self.expected_ids.iter().filter(|id| **id == item.mod_id).count() != 1
        }) {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "云端上传任务的成员或顺序无效",
            ));
        }
        let mut orders: Vec<_> = self.items.iter().map(|item| item.order).collect();
        orders.sort_unstable();
        if orders != (0..orders.len() as i32).collect::<Vec<_>>() {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "云端上传任务的加载顺序不连续",
            ));
        }
        let mut ids: Vec<_> = self.items.iter().map(|item| item.mod_id).collect();
        ids.sort_unstable();
        let mut expected = self.expected_ids.clone();
        expected.sort_unstable();
        if ids != expected {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "云端上传任务的期望成员与写入项不一致",
            ));
        }
        Ok(())
    }
}

impl SyncStore {
    pub fn upsert_upload(&mut self, upload: StoredUpload) -> AppResult<()> {
        upload.validate()?;
        let previous = self.uploads.iter().position(|saved| {
            saved.account_id == upload.account_id
                && saved.game_id == upload.game_id
                && saved.local_playset_id == upload.local_playset_id
        });
        let previous = match previous {
            Some(index) => Some(std::mem::replace(&mut self.uploads[index], upload)),
            None => {
                self.uploads.push(upload);
                None
            }
        };
        if let Err(error) = self.persist() {
            if let Some(previous) = previous {
                if let Some(index) = self.uploads.iter().position(|saved| {
                    saved.account_id == previous.account_id
                        && saved.game_id == previous.game_id
                        && saved.local_playset_id == previous.local_playset_id
                }) {
                    self.uploads[index] = previous;
                }
            } else {
                self.uploads.pop();
            }
            return Err(error);
        }
        Ok(())
    }

    pub fn upload_for_account<'a>(
        &'a self,
        account: &'a str,
        game: &'a str,
    ) -> impl Iterator<Item = &'a StoredUpload> {
        self.uploads.iter().filter(move |saved| {
            saved.account_id == account && saved.game_id == game
        })
    }

    pub fn update_upload(&mut self, upload: StoredUpload) -> AppResult<()> {
        upload.validate()?;
        let Some(index) = self.uploads.iter().position(|saved| {
            saved.account_id == upload.account_id
                && saved.game_id == upload.game_id
                && saved.local_playset_id == upload.local_playset_id
        }) else {
            return Err(AppError::new(
                ErrorKind::NotFound,
                "云端上传任务尚未保存",
            ));
        };
        let previous = std::mem::replace(&mut self.uploads[index], upload);
        if let Err(error) = self.persist() {
            self.uploads[index] = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn upload(&self, account: &str, game: &str, local: &str) -> Option<&StoredUpload> {
        self.uploads.iter().find(|saved| {
            saved.account_id == account && saved.game_id == game && saved.local_playset_id == local
        })
    }

    pub fn forget_cloud(&mut self, account: &str, game: &str, cloud_id: i32) -> AppResult<()> {
        let id = cloud_id.to_string();
        let keys: Vec<_> = self
            .bindings
            .iter()
            .filter(|(_, saved)| {
                saved.account_id == account
                    && saved.game_id == game
                    && saved.cloud_playset_id == id
            })
            .map(|(key, _)| key.clone())
            .collect();
        if keys.is_empty() {
            return Ok(());
        }
        let removed: Vec<_> = keys
            .into_iter()
            .filter_map(|key| self.bindings.remove(&key).map(|saved| (key, saved)))
            .collect();
        if let Err(error) = self.persist() {
            for (key, saved) in removed {
                self.bindings.insert(key, saved);
            }
            return Err(error);
        }
        Ok(())
    }

}

impl StoredSync {
    pub fn binding(&self) -> SyncBinding {
        SyncBinding {
            account_id: self.account_id.clone(),
            game_id: self.game_id.clone(),
            local_playset_id: self.local_playset_id.clone(),
            cloud_playset_id: self.cloud_playset_id.clone(),
        }
    }
}

/// Bindings and last fully verified baselines keyed by account, game, local
/// playset and cloud playset. Uses the project's atomic file writer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStore {
    pub version: u32,
    pub bindings: BTreeMap<String, StoredSync>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uploads: Vec<StoredUpload>,
    #[serde(skip)]
    revision: Option<String>,
    #[serde(skip)]
    path: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncOutcome {
    /// Both ends already equal the last verified baseline.
    InSync(SyncPlan),
    /// A write was followed by matching readback from both ends and the new
    /// baseline was persisted.
    Synced {
        merge: SyncMerge,
        readback: Readback,
    },
    /// Unresolved differences. Nothing was written.
    Conflicts(SyncPlan),
    /// No conflict and a merge is available. Nothing was written yet; pass the
    /// accompanying `PresentedPlan` back to `apply` to perform it. This is also
    /// the first-pairing state before any baseline exists.
    Planned(SyncPlan),
    /// The user deferred. Nothing was written and the baseline is unchanged.
    Deferred(SyncPlan),
    /// A write failed or could not be confirmed by readback. The old baseline
    /// is retained; `readback` is the state actually observed when both ends
    /// could still be read. Run `inspect` or `sync` again to reconcile.
    Incomplete {
        old_baseline: Option<SyncBaseline>,
        error: AppError,
        readback: Option<Readback>,
    },
    /// Both endpoints changed since the plan was shown, or the returned
    /// choice was generated from a stale planned version. Nothing was written.
    StaleChoice(SyncPlan),
    /// Request rejected before any external write.
    Rejected(AppError),
}

impl SyncOutcome {
    pub fn plan(&self) -> Option<&SyncPlan> {
        match self {
            Self::InSync(plan)
            | Self::Conflicts(plan)
            | Self::Planned(plan)
            | Self::Deferred(plan)
            | Self::StaleChoice(plan) => Some(plan),
            _ => None,
        }
    }
}

/// The exact two versions and plan presented to the user. Passing this value
/// back proves the conflict decision belongs to those versions. `apply`
/// re-reads both ends and refuses the choice if either version, snapshot,
/// baseline or recomputed plan differs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresentedPlan {
    pub binding: SyncBinding,
    pub local_revision: String,
    pub cloud_revision: String,
    pub plan: SyncPlan,
}

#[derive(Debug)]
pub struct SyncOrchestrator<'a, B: SyncBackend> {
    store: &'a mut SyncStore,
    backend: B,
}

impl<'a, B: SyncBackend> SyncOrchestrator<'a, B> {
    pub fn new(store: &'a mut SyncStore, backend: B) -> Self {
        Self { store, backend }
    }

    /// Explicitly bind one account/game/local-playset/cloud-playset tuple and
    /// persist immediately. An exact existing binding is returned unchanged,
    /// preserving its baseline. Binding a local or cloud playset to a second
    /// target is rejected as ambiguous.
    pub fn bind(&mut self, active_account: &str, binding: SyncBinding) -> AppResult<StoredSync> {
        validate_binding(&binding)?;
        self.guard(active_account, &binding)?;
        for existing in self.store.bindings.values() {
            if existing.binding() != binding
                && existing.account_id == binding.account_id
                && existing.game_id == binding.game_id
                && (existing.local_playset_id == binding.local_playset_id
                    || existing.cloud_playset_id == binding.cloud_playset_id)
            {
                return Err(AppError::new(
                    ErrorKind::Conflict,
                    "该本地或云端播放集已绑定到另一个目标，请先解除旧绑定",
                ));
            }
        }
        let key = binding_key(&binding);
        if let Some(existing) = self.store.bindings.get(&key) {
            if existing.binding() == binding {
                return Ok(existing.clone());
            }
        }
        let stored = StoredSync {
            account_id: binding.account_id.clone(),
            game_id: binding.game_id.clone(),
            local_playset_id: binding.local_playset_id.clone(),
            cloud_playset_id: binding.cloud_playset_id.clone(),
            last_success: None,
        };
        let previous = self.store.bindings.insert(key.clone(), stored.clone());
        if let Err(error) = self.store.persist() {
            restore_binding(&mut self.store.bindings, key, previous);
            return Err(error);
        }
        Ok(stored)
    }

    /// Remove only this explicit binding and its baseline.
    pub fn unbind(&mut self, active_account: &str, binding: &SyncBinding) -> AppResult<()> {
        validate_binding(binding)?;
        self.guard(active_account, binding)?;
        let key = binding_key(binding);
        let Some(stored) = self.store.bindings.get(&key) else {
            return Err(AppError::new(ErrorKind::NotFound, "播放集尚未绑定同步目标"));
        };
        if stored.binding() != *binding {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "同步绑定标识与已保存目标不一致",
            ));
        }
        let previous = self.store.bindings.remove(&key);
        if let Err(error) = self.store.persist() {
            restore_binding(&mut self.store.bindings, key, previous);
            return Err(error);
        }
        Ok(())
    }

    /// Read both ends and plan without writing. The UI keeps the returned
    /// `PresentedPlan` when it needs to ask for a conflict resolution.
    pub fn inspect(&mut self, active_account: &str, binding: &SyncBinding) -> SyncOutcome {
        let established = self
            .store
            .bindings
            .get(&binding_key(binding))
            .is_some_and(|stored| stored.last_success.is_some());
        match self.inspect_inner(active_account, binding) {
            Ok(presented) => classify(&presented, established),
            Err(error) => SyncOutcome::Rejected(error),
        }
    }

    /// Product UI entry: read both ends and return the plan together with the
    /// exact revisions shown, without writing. Pass the result to [`Self::apply`]
    /// to perform a conflict choice or an approved merge. Returns `AppResult` so
    /// missing bindings, account switches and backend read errors can be shown
    /// without matching an outcome enum.
    pub fn inspect_for_choice(
        &mut self,
        active_account: &str,
        binding: &SyncBinding,
    ) -> AppResult<PresentedPlan> {
        self.inspect_inner(active_account, binding)
    }

    /// Preview a target before the user confirms any binding.
    pub fn preview_target(
        &mut self,
        active_account: &str,
        binding: &SyncBinding,
    ) -> AppResult<PresentedPlan> {
        validate_binding(binding)?;
        self.guard(active_account, binding)?;
        let baseline = self.store.bindings.get(&binding_key(binding))
            .and_then(|stored| stored.last_success.clone())
            .unwrap_or_else(empty_baseline);
        self.read_plan(active_account, binding, &baseline)
    }

    /// Read both ends and, when the plan is conflict-free, apply and verify it
    /// immediately. Conflicts are returned for an explicit user decision and
    /// never written.
    pub fn sync(&mut self, active_account: &str, binding: &SyncBinding) -> SyncOutcome {
        let presented = match self.inspect_inner(active_account, binding) {
            Ok(presented) => presented,
            Err(error) => return SyncOutcome::Rejected(error),
        };
        if presented.plan.has_conflicts() {
            return SyncOutcome::Conflicts(presented.plan);
        }
        let established = self
            .store
            .bindings
            .get(&binding_key(binding))
            .is_some_and(|stored| stored.last_success.is_some());
        if established && !presented.plan.has_conflicts() {
            if let Some(merge) = &presented.plan.merged {
                if merge.local == presented.plan.local && merge.cloud == presented.plan.cloud {
                    return SyncOutcome::InSync(presented.plan);
                }
            }
        }
        match self.apply_inner(active_account, &presented, ConflictResolution::KeepLocal) {
            Ok(outcome) => outcome,
            Err(error) => SyncOutcome::Rejected(error),
        }
    }

    /// Perform a planned merge or a user conflict decision. Both ends are
    /// always re-read and checked against `presented` before any write.
    pub fn apply(
        &mut self,
        active_account: &str,
        presented: &PresentedPlan,
        resolution: ConflictResolution,
    ) -> SyncOutcome {
        match self.apply_inner(active_account, presented, resolution) {
            Ok(outcome) => outcome,
            Err(error) => SyncOutcome::Rejected(error),
        }
    }

    fn inspect_inner(
        &mut self,
        active_account: &str,
        binding: &SyncBinding,
    ) -> AppResult<PresentedPlan> {
        validate_binding(binding)?;
        let stored = self.stored(active_account, binding)?;
        let baseline = stored.last_success.clone().unwrap_or_else(empty_baseline);
        self.read_plan(active_account, binding, &baseline)
    }

    fn read_plan(
        &mut self,
        active_account: &str,
        binding: &SyncBinding,
        baseline: &SyncBaseline,
    ) -> AppResult<PresentedPlan> {
        self.guard(active_account, binding)?;
        let local = self.backend.local(binding)?;
        self.guard(active_account, binding)?;
        let cloud = self.backend.cloud(binding)?;
        self.guard(active_account, binding)?;
        // No baseline yet: plan from an empty baseline. Existing entries are
        // then additions that must be written/read back before becoming the
        // baseline. If the same ID exists on both ends in different states,
        // `plan_sync` reports it as a conflict instead of guessing a winner.
        let plan =
            plan_sync(binding, baseline, &local.snapshot, &cloud.snapshot).map_err(sync_error)?;
        Ok(PresentedPlan {
            binding: binding.clone(),
            local_revision: local.revision,
            cloud_revision: cloud.revision,
            plan,
        })
    }

    fn apply_inner(
        &mut self,
        active_account: &str,
        presented: &PresentedPlan,
        resolution: ConflictResolution,
    ) -> AppResult<SyncOutcome> {
        let binding = &presented.binding;
        validate_binding(binding)?;
        let stored = self.stored(active_account, binding)?;
        self.guard(active_account, binding)?;
        let local = self.backend.local(binding)?;
        self.guard(active_account, binding)?;
        let cloud = self.backend.cloud(binding)?;
        self.guard(active_account, binding)?;
        if local.revision != presented.local_revision
            || cloud.revision != presented.cloud_revision
            || local.snapshot != presented.plan.local
            || cloud.snapshot != presented.plan.cloud
        {
            let fresh = self.inspect_inner(active_account, binding)?;
            return Ok(SyncOutcome::StaleChoice(fresh.plan));
        }
        let baseline = stored.last_success.clone().unwrap_or_else(empty_baseline);
        let current =
            plan_sync(binding, &baseline, &local.snapshot, &cloud.snapshot).map_err(sync_error)?;
        if current.local != presented.plan.local
            || current.cloud != presented.plan.cloud
            || current.baseline != presented.plan.baseline
            || current.conflicts != presented.plan.conflicts
            || current.merged != presented.plan.merged
        {
            let fresh = self.inspect_inner(active_account, binding)?;
            return Ok(SyncOutcome::StaleChoice(fresh.plan));
        }
        let decision = resolve_sync(&current, resolution).map_err(sync_error)?;
        let SyncDecision::Merged(merge) = decision else {
            return Ok(SyncOutcome::Deferred(current));
        };
        let old_baseline = stored.last_success.clone();
        if old_baseline.as_ref() == Some(&merge.baseline)
            && merge.local == local.snapshot
            && merge.cloud == cloud.snapshot
        {
            return Ok(if current.has_conflicts() {
                SyncOutcome::Conflicts(current)
            } else {
                SyncOutcome::InSync(current)
            });
        }
        if merge.local == local.snapshot && merge.cloud == cloud.snapshot {
            return self.commit_no_op(active_account, binding, merge, local, cloud, old_baseline);
        }
        self.write_and_verify(active_account, binding, local, cloud, merge, old_baseline)
    }

    fn commit_no_op(
        &mut self,
        active_account: &str,
        binding: &SyncBinding,
        merge: SyncMerge,
        local: Endpoint,
        cloud: Endpoint,
        old_baseline: Option<SyncBaseline>,
    ) -> AppResult<SyncOutcome> {
        self.guard(active_account, binding)?;
        let readback = Readback { local, cloud };
        let baseline = SyncBaseline {
            local: merge.local.clone(),
            cloud: merge.cloud.clone(),
        };
        if let Err(error) = self.store.record_success(binding, baseline.clone()) {
            return Ok(incomplete(old_baseline, error, Some(readback)));
        }
        Ok(SyncOutcome::Synced {
            merge: SyncMerge { baseline, ..merge },
            readback,
        })
    }

    fn write_and_verify(
        &mut self,
        active_account: &str,
        binding: &SyncBinding,
        local: Endpoint,
        cloud: Endpoint,
        merge: SyncMerge,
        old_baseline: Option<SyncBaseline>,
    ) -> AppResult<SyncOutcome> {
        let local_changed = merge.local != local.snapshot;
        let cloud_changed = merge.cloud != cloud.snapshot;
        if local_changed {
            if let Err(error) = self.guard(active_account, binding) {
                return Ok(incomplete(old_baseline, error, None));
            }
            if let Err(error) = self
                .backend
                .write_local(binding, &local.revision, &merge.local)
            {
                return self.incomplete_after(active_account, binding, old_baseline, error);
            }
        }
        if cloud_changed {
            if let Err(error) = self.guard(active_account, binding) {
                return Ok(incomplete(old_baseline, error, None));
            }
            if let Err(error) = self
                .backend
                .write_cloud(binding, &cloud.revision, &merge.cloud)
            {
                return self.incomplete_after(active_account, binding, old_baseline, error);
            }
        }
        if let Err(error) = self.guard(active_account, binding) {
            return Ok(incomplete(old_baseline, error, None));
        }
        let after_local = match self.backend.local(binding) {
            Ok(endpoint) => endpoint,
            Err(error) => return Ok(incomplete(old_baseline, error, None)),
        };
        if let Err(error) = self.guard(active_account, binding) {
            return Ok(incomplete(old_baseline, error, None));
        }
        let after_cloud = match self.backend.cloud(binding) {
            Ok(endpoint) => endpoint,
            Err(error) => return Ok(incomplete(old_baseline, error, None)),
        };
        let readback = Some(Readback {
            local: after_local.clone(),
            cloud: after_cloud.clone(),
        });
        if after_local.snapshot != merge.local || after_cloud.snapshot != merge.cloud {
            let error = AppError::new(
                ErrorKind::Conflict,
                "写入后的读回内容与合并结果不一致，基线保持不变",
            );
            return Ok(incomplete(old_baseline, error, readback));
        }
        if (local_changed && after_local.revision == local.revision)
            || (cloud_changed && after_cloud.revision == cloud.revision)
        {
            let error = AppError::new(
                ErrorKind::Conflict,
                "写入端版本没有变化，无法确认写入生效，基线保持不变",
            );
            return Ok(incomplete(old_baseline, error, readback));
        }
        if let Err(error) = self.guard(active_account, binding) {
            return Ok(incomplete(old_baseline, error, readback));
        }
        let baseline = SyncBaseline {
            local: after_local.snapshot,
            cloud: after_cloud.snapshot,
        };
        if let Err(error) = self.store.record_success(binding, baseline.clone()) {
            return Ok(incomplete(old_baseline, error, readback));
        }
        Ok(SyncOutcome::Synced {
            merge: SyncMerge { baseline, ..merge },
            readback: readback.expect("readback was built above"),
        })
    }

    fn incomplete_after(
        &mut self,
        active_account: &str,
        binding: &SyncBinding,
        old_baseline: Option<SyncBaseline>,
        error: AppError,
    ) -> AppResult<SyncOutcome> {
        let readback = if self.guard(active_account, binding).is_ok() {
            match (self.backend.local(binding), self.backend.cloud(binding)) {
                (Ok(local), Ok(cloud)) => Some(Readback { local, cloud }),
                _ => None,
            }
        } else {
            None
        };
        Ok(incomplete(old_baseline, error, readback))
    }

    fn stored(&self, active_account: &str, binding: &SyncBinding) -> AppResult<StoredSync> {
        ensure_account(active_account, &binding.account_id)?;
        let key = binding_key(binding);
        let stored = self
            .store
            .bindings
            .get(&key)
            .ok_or_else(|| AppError::new(ErrorKind::NotFound, "播放集尚未绑定同步目标"))?;
        if stored.binding() != *binding {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "同步绑定标识与已保存目标不一致",
            ));
        }
        Ok(stored.clone())
    }

    fn guard(&self, active_account: &str, binding: &SyncBinding) -> AppResult<()> {
        ensure_account(active_account, &binding.account_id)?;
        let live = self.backend.active_account()?;
        if live.as_deref() != Some(binding.account_id.as_str()) {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "当前登录账号与同步绑定账号不一致，已停止操作",
            ));
        }
        Ok(())
    }
}

fn incomplete(
    old_baseline: Option<SyncBaseline>,
    error: AppError,
    readback: Option<Readback>,
) -> SyncOutcome {
    SyncOutcome::Incomplete {
        old_baseline,
        error,
        readback,
    }
}

fn classify(presented: &PresentedPlan, established: bool) -> SyncOutcome {
    if presented.plan.has_conflicts() {
        return SyncOutcome::Conflicts(presented.plan.clone());
    }
    if let Some(merge) = &presented.plan.merged {
        if established && merge.local == presented.plan.local && merge.cloud == presented.plan.cloud
        {
            return SyncOutcome::InSync(presented.plan.clone());
        }
    }
    SyncOutcome::Planned(presented.plan.clone())
}

fn ensure_account(active_account: &str, bound_account: &str) -> AppResult<()> {
    if active_account.trim().is_empty() || active_account != bound_account {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "当前登录账号与同步绑定账号不一致，已停止操作",
        ));
    }
    Ok(())
}

fn validate_binding(binding: &SyncBinding) -> AppResult<()> {
    plan_sync(
        binding,
        &empty_baseline(),
        &PlaysetSnapshot::default(),
        &PlaysetSnapshot::default(),
    )
    .map_err(sync_error)?;
    Ok(())
}

fn sync_error(error: SyncError) -> AppError {
    AppError::new(ErrorKind::InvalidData, error.to_string())
}

fn empty_baseline() -> SyncBaseline {
    SyncBaseline {
        local: PlaysetSnapshot::default(),
        cloud: PlaysetSnapshot::default(),
    }
}

fn restore_binding(
    bindings: &mut BTreeMap<String, StoredSync>,
    key: String,
    previous: Option<StoredSync>,
) {
    match previous {
        Some(value) => {
            bindings.insert(key, value);
        }
        None => {
            bindings.remove(&key);
        }
    }
}

/// Collision-free composite key for a binding.
pub fn binding_key(binding: &SyncBinding) -> String {
    format!(
        "{}:{}|{}:{}|{}:{}|{}:{}",
        binding.account_id.len(),
        binding.account_id,
        binding.game_id.len(),
        binding.game_id,
        binding.local_playset_id.len(),
        binding.local_playset_id,
        binding.cloud_playset_id.len(),
        binding.cloud_playset_id
    )
}

impl SyncStore {
    pub fn new() -> Self {
        Self {
            version: STORE_VERSION,
            bindings: BTreeMap::new(),
            uploads: Vec::new(),
            revision: None,
            path: None,
        }
    }

    /// Open `<data_root>/paradox-mods-sync.json`. A missing file is an empty
    /// store whose next atomic write expects the file to still be missing.
    pub fn open(data_root: &Path) -> AppResult<Self> {
        Self::load_from_path(&data_root.join(STORE_FILE))
    }

    pub fn load_from_path(path: &Path) -> AppResult<Self> {
        let (bytes, revision) = fs_util::read_bytes_optional(path)?;
        let mut store = match bytes {
            Some(bytes) => Self::load_bytes(&bytes)?,
            None => Self::new(),
        };
        store.revision = Some(revision);
        store.path = Some(path.to_path_buf());
        Ok(store)
    }

    pub fn load_bytes(bytes: &[u8]) -> AppResult<Self> {
        let store: Self = serde_json::from_slice(bytes)
            .map_err(|error| AppError::new(ErrorKind::InvalidData, error.to_string()))?;
        store.validate()?;
        Ok(store)
    }

    pub fn save_bytes(&self) -> AppResult<Vec<u8>> {
        self.validate()?;
        serde_json::to_vec(self)
            .map_err(|error| AppError::new(ErrorKind::InvalidData, error.to_string()))
    }

    pub fn validate(&self) -> AppResult<()> {
        if self.version != STORE_VERSION {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("不支持的同步存储版本 {}", self.version),
            ));
        }
        for upload in &self.uploads {
            upload.validate()?;
        }
        for (index, upload) in self.uploads.iter().enumerate() {
            if self.uploads[..index].iter().any(|prior| {
                prior.account_id == upload.account_id
                    && prior.game_id == upload.game_id
                    && prior.local_playset_id == upload.local_playset_id
            }) {
                return Err(AppError::new(
                    ErrorKind::InvalidData,
                    "同步存储包含重复的云端上传任务",
                ));
            }
        }
        for (key, stored) in &self.bindings {
            let binding = stored.binding();
            validate_binding(&binding)?;
            if *key != binding_key(&binding) {
                return Err(AppError::new(
                    ErrorKind::InvalidData,
                    "同步存储的绑定索引与目标标识不符",
                ));
            }
            if let Some(baseline) = &stored.last_success {
                plan_sync(&binding, baseline, &baseline.local, &baseline.cloud)
                    .map_err(sync_error)?;
            }
        }
        Ok(())
    }

    fn persist(&mut self) -> AppResult<()> {
        let bytes = self.save_bytes()?;
        let revision = match &self.path {
            Some(path) => {
                let expected = self
                    .revision
                    .clone()
                    .unwrap_or_else(|| fs_util::revision_of_bytes(None));
                fs_util::atomic_write(path, &bytes, Some(&expected), true)?
            }
            None => fs_util::revision_of_bytes(Some(&bytes)),
        };
        self.revision = Some(revision);
        Ok(())
    }

    fn record_success(&mut self, binding: &SyncBinding, baseline: SyncBaseline) -> AppResult<()> {
        let key = binding_key(binding);
        let Some(stored) = self.bindings.get_mut(&key) else {
            return Err(AppError::new(ErrorKind::NotFound, "播放集尚未绑定同步目标"));
        };
        if stored.binding() != *binding {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "同步绑定标识与已保存目标不一致",
            ));
        }
        let old = stored.last_success.replace(baseline);
        if let Err(error) = self.persist() {
            if let Some(stored) = self.bindings.get_mut(&key) {
                stored.last_success = old;
            }
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paradox_mods::{sync::PlaysetEntry, Platform};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn paradox(id: &str, enabled: bool) -> PlaysetEntry {
        PlaysetEntry {
            platform: Platform::Paradox,
            id: id.into(),
            enabled,
        }
    }

    fn steam(id: &str, enabled: bool) -> PlaysetEntry {
        PlaysetEntry {
            platform: Platform::Steam,
            id: id.into(),
            enabled,
        }
    }

    fn snap(entries: Vec<PlaysetEntry>) -> PlaysetSnapshot {
        PlaysetSnapshot { entries }
    }

    fn binding() -> SyncBinding {
        SyncBinding {
            account_id: "account-1".into(),
            game_id: "cities_skylines_2".into(),
            local_playset_id: "local-1".into(),
            cloud_playset_id: "cloud-1".into(),
        }
    }

    #[derive(Clone, Default)]
    struct MockState {
        local: Endpoint,
        cloud: Endpoint,
        active: Option<String>,
        fail_cloud: bool,
        switch_after_local_write: bool,
        lie_on_local_write: bool,
        writes_local: usize,
        writes_cloud: usize,
    }

    #[derive(Clone)]
    struct Mock {
        state: Rc<RefCell<MockState>>,
    }

    impl Mock {
        fn new(local: Vec<PlaysetEntry>, cloud: Vec<PlaysetEntry>) -> Self {
            Self {
                state: Rc::new(RefCell::new(MockState {
                    local: Endpoint {
                        snapshot: snap(local),
                        revision: "l0".into(),
                    },
                    cloud: Endpoint {
                        snapshot: snap(cloud),
                        revision: "c0".into(),
                    },
                    active: Some("account-1".into()),
                    ..MockState::default()
                })),
            }
        }

        fn counts(&self) -> (usize, usize) {
            let state = self.state.borrow();
            (state.writes_local, state.writes_cloud)
        }
    }

    impl SyncBackend for Mock {
        fn active_account(&self) -> AppResult<Option<String>> {
            Ok(self.state.borrow().active.clone())
        }

        fn local(&mut self, binding: &SyncBinding) -> AppResult<Endpoint> {
            let state = self.state.borrow();
            if state.active.as_deref() != Some(binding.account_id.as_str()) {
                return Err(AppError::new(ErrorKind::Conflict, "account inactive"));
            }
            Ok(state.local.clone())
        }

        fn cloud(&mut self, binding: &SyncBinding) -> AppResult<Endpoint> {
            let state = self.state.borrow();
            if state.active.as_deref() != Some(binding.account_id.as_str()) {
                return Err(AppError::new(ErrorKind::Conflict, "account inactive"));
            }
            Ok(state.cloud.clone())
        }

        fn write_local(
            &mut self,
            binding: &SyncBinding,
            expected: &str,
            desired: &PlaysetSnapshot,
        ) -> AppResult<()> {
            let mut state = self.state.borrow_mut();
            if state.active.as_deref() != Some(binding.account_id.as_str()) {
                return Err(AppError::new(ErrorKind::Conflict, "account inactive"));
            }
            if state.local.revision != expected {
                return Err(AppError::new(ErrorKind::Conflict, "stale local"));
            }
            state.writes_local += 1;
            if state.lie_on_local_write {
                return Ok(());
            }
            state.local = Endpoint {
                snapshot: desired.clone(),
                revision: format!("{expected}+l{}", state.writes_local),
            };
            if state.switch_after_local_write {
                state.active = Some("account-2".into());
            }
            Ok(())
        }

        fn write_cloud(
            &mut self,
            binding: &SyncBinding,
            expected: &str,
            desired: &PlaysetSnapshot,
        ) -> AppResult<()> {
            let mut state = self.state.borrow_mut();
            if state.active.as_deref() != Some(binding.account_id.as_str()) {
                return Err(AppError::new(ErrorKind::Conflict, "account inactive"));
            }
            if state.fail_cloud {
                return Err(AppError::new(ErrorKind::Io, "cloud write failed"));
            }
            if state.cloud.revision != expected {
                return Err(AppError::new(ErrorKind::Conflict, "stale cloud"));
            }
            state.writes_cloud += 1;
            state.cloud = Endpoint {
                snapshot: desired.clone(),
                revision: format!("{expected}+c{}", state.writes_cloud),
            };
            Ok(())
        }
    }

    fn bound_store(mock: &Mock) -> (SyncStore, SyncBinding) {
        let mut store = SyncStore::new();
        let binding = binding();
        SyncOrchestrator::new(&mut store, mock.clone())
            .bind("account-1", binding.clone())
            .unwrap();
        (store, binding)
    }

    #[test]
    fn previewing_an_unbound_target_does_not_bind_or_write() {
        let mock = Mock::new(vec![], vec![paradox("10", true)]);
        let mut store = SyncStore::new();
        let target = binding();
        let mut sync = SyncOrchestrator::new(&mut store, mock.clone());
        let preview = sync.preview_target("account-1", &target).unwrap();
        assert_eq!(preview.plan.cloud.entries, vec![paradox("10", true)]);
        assert!(matches!(
            sync.apply("account-1", &preview, ConflictResolution::UseCloud),
            SyncOutcome::Rejected(_)
        ));
        assert!(store.bindings.is_empty());
        assert_eq!(mock.counts(), (0, 0));
    }

    #[test]
    fn bind_is_explicit_validated_and_round_trips() {
        let mock = Mock::new(vec![], vec![]);
        let mut store = SyncStore::new();
        let mut invalid = binding();
        invalid.cloud_playset_id = " ".into();
        assert_eq!(
            SyncOrchestrator::new(&mut store, mock.clone())
                .bind("account-1", invalid)
                .unwrap_err()
                .kind,
            ErrorKind::InvalidData
        );
        assert!(store.bindings.is_empty());
        assert_eq!(
            SyncOrchestrator::new(&mut store, mock.clone())
                .bind("account-2", binding())
                .unwrap_err()
                .kind,
            ErrorKind::Conflict
        );
        assert!(store.bindings.is_empty());
        let mut orchestrator = SyncOrchestrator::new(&mut store, mock);
        orchestrator.bind("account-1", binding()).unwrap();
        assert_eq!(
            orchestrator
                .bind("account-1", binding())
                .unwrap()
                .last_success,
            None
        );
        let audit = SyncBinding {
            cloud_playset_id: "cloud-2".into(),
            ..binding()
        };
        assert_eq!(
            orchestrator.bind("account-1", audit).unwrap_err().kind,
            ErrorKind::Conflict
        );
        let bytes = store.save_bytes().unwrap();
        assert_eq!(
            SyncStore::load_bytes(&bytes).unwrap().bindings[&binding_key(&binding())].binding(),
            binding()
        );
    }

    #[test]
    fn first_pairing_needs_explicit_apply_and_ambiguous_entries_conflict() {
        let mock = Mock::new(vec![paradox("B", true)], vec![paradox("B", true)]);
        let (mut store, binding) = bound_store(&mock);
        let SyncOutcome::Planned(plan) =
            SyncOrchestrator::new(&mut store, mock.clone()).inspect("account-1", &binding)
        else {
            panic!("expected explicit first pairing");
        };
        assert_eq!(mock.counts(), (0, 0));
        assert!(store.bindings[&binding_key(&binding)]
            .last_success
            .is_none());
        let presented = PresentedPlan {
            binding: binding.clone(),
            local_revision: "l0".into(),
            cloud_revision: "c0".into(),
            plan,
        };
        let outcome = SyncOrchestrator::new(&mut store, mock.clone()).apply(
            "account-1",
            &presented,
            ConflictResolution::Defer,
        );
        assert!(matches!(outcome, SyncOutcome::Deferred(_)));
        assert_eq!(mock.counts(), (0, 0));
        let outcome = SyncOrchestrator::new(&mut store, mock.clone()).apply(
            "account-1",
            &presented,
            ConflictResolution::KeepLocal,
        );
        assert!(matches!(outcome, SyncOutcome::Synced { .. }));
        assert_eq!(mock.counts(), (0, 0));
        assert_eq!(
            store.bindings[&binding_key(&binding)].last_success,
            presented.plan.merged.map(|merge| merge.baseline)
        );
        let ambiguous = Mock::new(vec![paradox("B", true)], vec![paradox("B", false)]);
        let ambiguous_mock = ambiguous.clone();
        let (mut store, binding) = bound_store(&ambiguous);
        assert!(matches!(
            SyncOrchestrator::new(&mut store, ambiguous).inspect("account-1", &binding),
            SyncOutcome::Conflicts(_)
        ));
        assert_eq!(ambiguous_mock.counts(), (0, 0));
    }

    #[test]
    fn single_sided_change_writes_other_end_reads_back_and_repeats_idempotently() {
        let mock = Mock::new(vec![paradox("B", true)], vec![paradox("B", true)]);
        let (mut store, binding) = bound_store(&mock);
        store
            .bindings
            .get_mut(&binding_key(&binding))
            .unwrap()
            .last_success = Some(SyncBaseline {
            local: snap(vec![steam("A", true), paradox("B", true)]),
            cloud: snap(vec![paradox("B", true)]),
        });
        mock.state.borrow_mut().local = Endpoint {
            snapshot: snap(vec![
                steam("A", true),
                paradox("D", false),
                paradox("B", true),
            ]),
            revision: "l1".into(),
        };
        let outcome = SyncOrchestrator::new(&mut store, mock.clone()).sync("account-1", &binding);
        let SyncOutcome::Synced { merge, readback } = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(
            merge.cloud,
            snap(vec![paradox("B", true), paradox("D", false)])
        );
        assert_eq!(readback.local.snapshot, merge.local);
        assert_eq!(readback.cloud.snapshot, merge.cloud);
        assert_eq!(mock.counts(), (0, 1));
        assert_eq!(
            store.bindings[&binding_key(&binding)].last_success.as_ref(),
            Some(&SyncBaseline {
                local: merge.local.clone(),
                cloud: merge.cloud.clone()
            })
        );
        let repeated = SyncOrchestrator::new(&mut store, mock.clone()).sync("account-1", &binding);
        assert!(matches!(repeated, SyncOutcome::InSync(_)));
        assert_eq!(mock.counts(), (0, 1));
    }

    #[test]
    fn unresolved_conflict_shows_differences_and_keeps_everything_untouched() {
        let mock = Mock::new(vec![paradox("A", false)], vec![paradox("A", true)]);
        let (mut store, binding) = bound_store(&mock);
        mock.state.borrow_mut().local.revision = "l1".into();
        mock.state.borrow_mut().cloud.revision = "c1".into();
        store
            .bindings
            .get_mut(&binding_key(&binding))
            .unwrap()
            .last_success = Some(SyncBaseline {
            local: PlaysetSnapshot::default(),
            cloud: PlaysetSnapshot::default(),
        });
        let old = store.bindings[&binding_key(&binding)].last_success.clone();
        let SyncOutcome::Conflicts(plan) =
            SyncOrchestrator::new(&mut store, mock.clone()).inspect("account-1", &binding)
        else {
            panic!("expected conflict");
        };
        assert!(plan.has_conflicts());
        let presented = PresentedPlan {
            binding: binding.clone(),
            local_revision: "l1".into(),
            cloud_revision: "c1".into(),
            plan,
        };
        let outcome = SyncOrchestrator::new(&mut store, mock.clone()).apply(
            "account-1",
            &presented,
            ConflictResolution::Defer,
        );
        assert!(matches!(outcome, SyncOutcome::Deferred(_)));
        assert_eq!(mock.counts(), (0, 0));
        assert_eq!(store.bindings[&binding_key(&binding)].last_success, old);
    }

    #[test]
    fn stale_choice_after_either_end_changes_is_refused_without_write() {
        let mock = Mock::new(vec![paradox("A", false)], vec![paradox("A", true)]);
        let (mut store, binding) = bound_store(&mock);
        mock.state.borrow_mut().local.revision = "l1".into();
        mock.state.borrow_mut().cloud.revision = "c1".into();
        let baseline = SyncBaseline {
            local: PlaysetSnapshot::default(),
            cloud: PlaysetSnapshot::default(),
        };
        store
            .bindings
            .get_mut(&binding_key(&binding))
            .unwrap()
            .last_success = Some(baseline.clone());
        let SyncOutcome::Conflicts(plan) =
            SyncOrchestrator::new(&mut store, mock.clone()).inspect("account-1", &binding)
        else {
            panic!("expected conflict");
        };
        let presented = PresentedPlan {
            binding: binding.clone(),
            local_revision: "l1".into(),
            cloud_revision: "c1".into(),
            plan,
        };
        mock.state.borrow_mut().cloud = Endpoint {
            snapshot: snap(vec![paradox("A", true), paradox("B", true)]),
            revision: "c2".into(),
        };
        let outcome = SyncOrchestrator::new(&mut store, mock.clone()).apply(
            "account-1",
            &presented,
            ConflictResolution::UseCloud,
        );
        let SyncOutcome::StaleChoice(fresh) = outcome else {
            panic!("expected stale choice");
        };
        assert_eq!(
            fresh.cloud,
            snap(vec![paradox("A", true), paradox("B", true)])
        );
        assert_eq!(mock.counts(), (0, 0));
        assert_eq!(
            store.bindings[&binding_key(&binding)].last_success.as_ref(),
            Some(&baseline)
        );
        let old_again = SyncOrchestrator::new(&mut store, mock).apply(
            "account-1",
            &presented,
            ConflictResolution::KeepLocal,
        );
        assert!(matches!(old_again, SyncOutcome::StaleChoice(_)));
    }

    #[test]
    fn chosen_side_is_written_to_both_ends_and_verified() {
        let mock = Mock::new(
            vec![steam("S", true), paradox("A", false)],
            vec![paradox("A", true)],
        );
        let (mut store, binding) = bound_store(&mock);
        mock.state.borrow_mut().local.revision = "l1".into();
        mock.state.borrow_mut().cloud.revision = "c1".into();
        store
            .bindings
            .get_mut(&binding_key(&binding))
            .unwrap()
            .last_success = Some(SyncBaseline {
            local: snap(vec![steam("S", true)]),
            cloud: PlaysetSnapshot::default(),
        });
        let SyncOutcome::Conflicts(plan) =
            SyncOrchestrator::new(&mut store, mock.clone()).inspect("account-1", &binding)
        else {
            panic!("expected conflict");
        };
        let presented = PresentedPlan {
            binding: binding.clone(),
            local_revision: "l1".into(),
            cloud_revision: "c1".into(),
            plan,
        };
        let outcome = SyncOrchestrator::new(&mut store, mock.clone()).apply(
            "account-1",
            &presented,
            ConflictResolution::KeepLocal,
        );
        let SyncOutcome::Synced { merge, readback } = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(
            readback.local.snapshot,
            snap(vec![steam("S", true), paradox("A", false)])
        );
        assert_eq!(readback.cloud.snapshot, snap(vec![paradox("A", false)]));
        assert_eq!(merge.baseline.local, readback.local.snapshot);
        assert_eq!(mock.counts(), (0, 1));
    }

    #[test]
    fn cross_end_partial_failure_keeps_old_baseline_then_reconciles() {
        let mock = Mock::new(
            vec![steam("S", true), paradox("A", true), paradox("L", true)],
            vec![paradox("A", true), paradox("C", true)],
        );
        let (mut store, binding) = bound_store(&mock);
        mock.state.borrow_mut().local.revision = "l1".into();
        mock.state.borrow_mut().cloud.revision = "c1".into();
        let base = SyncBaseline {
            local: snap(vec![steam("S", true), paradox("A", true)]),
            cloud: snap(vec![paradox("A", true)]),
        };
        store
            .bindings
            .get_mut(&binding_key(&binding))
            .unwrap()
            .last_success = Some(base.clone());
        mock.state.borrow_mut().fail_cloud = true;
        let outcome = SyncOrchestrator::new(&mut store, mock.clone()).sync("account-1", &binding);
        let SyncOutcome::Incomplete {
            old_baseline,
            readback,
            ..
        } = outcome
        else {
            panic!("{outcome:?}");
        };
        assert_eq!(old_baseline.as_ref(), Some(&base));
        assert_eq!(
            store.bindings[&binding_key(&binding)].last_success.as_ref(),
            Some(&base)
        );
        let readback = readback.expect("both ends can still be read");
        assert_eq!(
            readback.local.snapshot,
            snap(vec![
                steam("S", true),
                paradox("A", true),
                paradox("L", true),
                paradox("C", true)
            ])
        );
        assert_eq!(
            readback.cloud.snapshot,
            snap(vec![paradox("A", true), paradox("C", true)])
        );
        assert_eq!(mock.counts(), (1, 0));
        mock.state.borrow_mut().fail_cloud = false;
        let outcome = SyncOrchestrator::new(&mut store, mock.clone()).sync("account-1", &binding);
        let SyncOutcome::Synced { merge, readback } = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(
            merge.cloud,
            snap(vec![
                paradox("A", true),
                paradox("L", true),
                paradox("C", true)
            ])
        );
        assert_eq!(readback.cloud.snapshot, merge.cloud);
        assert_eq!(
            store.bindings[&binding_key(&binding)].last_success.as_ref(),
            Some(&merge.baseline)
        );
    }

    #[test]
    fn unconfirmed_readback_never_advances_baseline() {
        let mock = Mock::new(
            vec![paradox("A", true)],
            vec![paradox("A", true), paradox("L", true)],
        );
        let (mut store, binding) = bound_store(&mock);
        mock.state.borrow_mut().local.revision = "l1".into();
        mock.state.borrow_mut().cloud.revision = "c1".into();
        mock.state.borrow_mut().lie_on_local_write = true;
        let base = SyncBaseline {
            local: snap(vec![paradox("A", true)]),
            cloud: snap(vec![paradox("A", true)]),
        };
        store
            .bindings
            .get_mut(&binding_key(&binding))
            .unwrap()
            .last_success = Some(base.clone());
        let outcome = SyncOrchestrator::new(&mut store, mock.clone()).sync("account-1", &binding);
        assert!(matches!(outcome, SyncOutcome::Incomplete { .. }));
        assert_eq!(
            store.bindings[&binding_key(&binding)].last_success.as_ref(),
            Some(&base)
        );
        assert_eq!(mock.counts(), (1, 0));
    }

    #[test]
    fn account_switch_during_write_stops_next_end_and_keeps_baseline() {
        let mock = Mock::new(
            vec![steam("S", true), paradox("A", true)],
            vec![paradox("A", true), paradox("C", true)],
        );
        let (mut store, binding) = bound_store(&mock);
        mock.state.borrow_mut().local.revision = "l1".into();
        mock.state.borrow_mut().cloud.revision = "c1".into();
        let base = SyncBaseline {
            local: snap(vec![steam("S", true), paradox("A", true)]),
            cloud: snap(vec![paradox("A", true)]),
        };
        store
            .bindings
            .get_mut(&binding_key(&binding))
            .unwrap()
            .last_success = Some(base.clone());
        mock.state.borrow_mut().switch_after_local_write = true;
        let outcome = SyncOrchestrator::new(&mut store, mock.clone()).sync("account-1", &binding);
        assert!(matches!(outcome, SyncOutcome::Incomplete { .. }));
        assert_eq!(mock.counts(), (1, 0));
        assert_eq!(
            store.bindings[&binding_key(&binding)].last_success.as_ref(),
            Some(&base)
        );
        let rejected = SyncOrchestrator::new(&mut store, mock.clone()).sync("account-1", &binding);
        assert!(matches!(rejected, SyncOutcome::Rejected(_)));
        assert_eq!(mock.counts(), (1, 0));
    }

    #[test]
    fn isolated_file_store_round_trips_and_rejects_external_edit() {
        let root = std::env::temp_dir().join(format!(
            "pdxnext-sync-store-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let mock = Mock::new(vec![paradox("B", true)], vec![paradox("B", true)]);
        let mut opened = SyncStore::open(&root).unwrap();
        SyncOrchestrator::new(&mut opened, mock.clone())
            .bind("account-1", binding())
            .unwrap();
        assert!(root.join(STORE_FILE).is_file());
        assert_eq!(
            SyncStore::open(&root).unwrap().bindings[&binding_key(&binding())].binding(),
            binding()
        );
        let other_binding = SyncBinding {
            local_playset_id: "local-2".into(),
            cloud_playset_id: "cloud-2".into(),
            ..binding()
        };
        let mut competing = SyncStore::open(&root).unwrap();
        SyncOrchestrator::new(&mut competing, mock.clone())
            .bind("account-1", other_binding.clone())
            .unwrap();
        let rejected = SyncOrchestrator::new(&mut opened, mock).bind(
            "account-1",
            SyncBinding {
                local_playset_id: "local-3".into(),
                cloud_playset_id: "cloud-3".into(),
                ..binding()
            },
        );
        assert_eq!(rejected.unwrap_err().kind, ErrorKind::Conflict);
        let reloaded = SyncStore::open(&root).unwrap();
        assert_eq!(reloaded.bindings.len(), 2);
        assert!(reloaded.bindings.contains_key(&binding_key(&other_binding)));
        let _ = std::fs::remove_dir_all(root);
    }
}
