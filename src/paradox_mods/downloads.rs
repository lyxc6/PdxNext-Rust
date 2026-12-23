//! Persistent download queue domain for Paradox Mods.
//!
//! This module owns planning and queue transitions only. It performs no
//! network requests, account changes, subscription changes, filesystem
//! writes, or game launches. A caller persists the serialized queue through
//! [`DownloadStore::save_bytes`] and supplies fresh content observations for
//! every planning pass.

use crate::contracts::{AppError, AppResult, ErrorKind};
use crate::games::fs_util;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

const STATE_VERSION: u32 = 1;

fn invalid(message: impl Into<String>) -> AppError {
    AppError::new(ErrorKind::InvalidData, message)
}

fn required(value: &str, field: &str) -> AppResult<String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(invalid(format!("{field} 不能为空")));
    }
    Ok(value.to_string())
}

pub use super::Platform as ModPlatform;

/// Platform-qualified identity. Equal numeric IDs on different platforms are
/// never the same queue or playset item.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ModKey {
    pub platform: ModPlatform,
    pub mod_id: String,
}

impl ModKey {
    pub fn new(platform: ModPlatform, mod_id: &str) -> AppResult<Self> {
        Ok(Self {
            platform,
            mod_id: required(mod_id, "Mod ID")?,
        })
    }

    pub fn paradox(mod_id: &str) -> AppResult<Self> {
        Self::new(ModPlatform::Paradox, mod_id)
    }

    #[cfg(test)]
    fn steam(mod_id: &str) -> AppResult<Self> {
        Self::new(ModPlatform::Steam, mod_id)
    }

    pub fn is_paradox(&self) -> bool {
        self.platform == ModPlatform::Paradox
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetKey {
    pub account_id: String,
    pub game_id: String,
    pub playset_id: String,
}

impl TargetKey {
    pub fn new(account_id: &str, game_id: &str, playset_id: &str) -> AppResult<Self> {
        Ok(Self {
            account_id: required(account_id, "账号")?,
            game_id: required(game_id, "游戏")?,
            playset_id: required(playset_id, "播放集")?,
        })
    }
}

/// A duplicate key is retained only when every field is equal.
fn normalized_members(members: &[PlaysetMember]) -> AppResult<Vec<PlaysetMember>> {
    let mut normalized: BTreeMap<ModKey, PlaysetMember> = BTreeMap::new();
    for member in members {
        let member = member.clone().normalized()?;
        match normalized.get(&member.key) {
            Some(existing) if existing != &member => {
                return Err(invalid(format!(
                    "播放集中同一来源的 Mod ID 重复: {}/{}",
                    member.key.mod_id,
                    format_platform(member.key.platform)
                )));
            }
            Some(_) => {}
            None => {
                normalized.insert(member.key.clone(), member);
            }
        }
    }
    Ok(normalized.into_values().collect())
}

fn format_platform(platform: ModPlatform) -> &'static str {
    match platform {
        ModPlatform::Paradox => "paradox",
        ModPlatform::Steam => "steam",
        ModPlatform::Manual => "manual",
    }
}

/// One playset member with its independent source and cloud subscription
/// state. `installed` means local files were observed; a cached display name
/// never makes an item installed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaysetMember {
    pub key: ModKey,
    pub enabled: bool,
    pub position: usize,
    pub installed: bool,
    pub subscription: SubscriptionState,
    pub version: Option<String>,
    pub display_name: Option<String>,
}

impl PlaysetMember {
    fn normalized(mut self) -> AppResult<Self> {
        self.key.mod_id = required(&self.key.mod_id, "Mod ID")?;
        self.version = self.version.map(|value| value.trim().to_string());
        self.display_name = self.display_name.map(|value| value.trim().to_string());
        Ok(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionState {
    Subscribed,
    NotSubscribed,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    /// The item is not selected in this plan, for example a disabled member.
    Excluded,
    /// A fresh subscription is needed.
    Subscribe,
    /// Already subscribed, but the local files are missing.
    Repair,
    /// The online subscription state must be read before writing anything.
    BlockedUnknownSubscription,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingPlanItem {
    pub key: ModKey,
    pub display_name: Option<String>,
    pub version: Option<String>,
    pub enabled: bool,
    pub installed: bool,
    pub subscription: SubscriptionState,
    pub status: PlanStatus,
    pub dependencies: Vec<ModKey>,
}

/// A preview for one explicit account/account game/playset target.
///
/// Only enabled, missing Paradox entries have a selected status. Installed
/// entries, disabled entries and entries from Steam or local installation are
/// always excluded. Dependencies are preview-only here and do not silently
/// add items outside the selected missing scope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingPlan {
    pub target: TargetKey,
    pub items: Vec<MissingPlanItem>,
    pub selected_count: usize,
    pub repair_count: usize,
    pub blocked_count: usize,
    pub excluded_count: usize,
}

impl MissingPlan {
    pub fn selected(&self) -> Vec<&MissingPlanItem> {
        self.items
            .iter()
            .filter(|item| item.status != PlanStatus::Excluded)
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingPlanRequest {
    pub target: TargetKey,
    pub members: Vec<PlaysetMember>,
    /// Dependencies observed for each missing item. Dependency IDs are also
    /// source-qualified, so a Paradox dependency cannot match a Steam entry.
    pub dependencies: BTreeMap<ModKey, Vec<ModKey>>,
    /// Explicit subset chosen by the user. `None` selects every enabled
    /// missing item. Unknown IDs are rejected instead of silently dropped.
    pub selected: Option<Vec<ModKey>>,
}

/// Build a missing-content preview without changing the queue or any data.
pub fn plan_missing(request: &MissingPlanRequest) -> AppResult<MissingPlan> {
    let target = TargetKey::new(
        &request.target.account_id,
        &request.target.game_id,
        &request.target.playset_id,
    )?;
    let members = normalized_members(&request.members)?;
    let mut chosen = None;
    if let Some(keys) = &request.selected {
        let mut unique = HashSet::new();
        for key in keys {
            let key = ModKey::new(key.platform, &key.mod_id)?;
            unique.insert(key);
        }
        chosen = Some(unique);
    }

    let mut items = Vec::with_capacity(members.len());
    for member in &members {
        let key = member.key.clone();
        let missing = !member.installed;
        let eligible = missing && member.enabled && key.is_paradox();
        let explicitly_selected = chosen
            .as_ref()
            .map(|keys| keys.contains(&key))
            .unwrap_or(true);
        if let Some(keys) = &chosen {
            if keys.contains(&key) && !eligible {
                return Err(invalid(format!(
                    "只能选择已启用的缺失项: {}/{}",
                    key.mod_id,
                    format_platform(key.platform)
                )));
            }
        }
        let status = if !eligible || !explicitly_selected {
            PlanStatus::Excluded
        } else {
            match member.subscription {
                SubscriptionState::Subscribed => PlanStatus::Repair,
                SubscriptionState::NotSubscribed => PlanStatus::Subscribe,
                SubscriptionState::Unknown => PlanStatus::BlockedUnknownSubscription,
            }
        };
        let dependencies = if status == PlanStatus::Excluded {
            Vec::new()
        } else {
            request
                .dependencies
                .get(&key)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|dependency| ModKey::new(dependency.platform, &dependency.mod_id))
                .collect::<AppResult<Vec<_>>>()?
        };
        items.push(MissingPlanItem {
            key,
            display_name: member.display_name.clone(),
            version: member.version.clone(),
            enabled: member.enabled,
            installed: member.installed,
            subscription: member.subscription,
            status,
            dependencies,
        });
    }

    if let Some(keys) = &chosen {
        let known: HashSet<&ModKey> = items.iter().map(|item| &item.key).collect();
        for key in keys {
            if !known.contains(key) {
                return Err(invalid(format!(
                    "选择项不属于该播放集: {}/{}",
                    key.mod_id,
                    format_platform(key.platform)
                )));
            }
        }
    }

    items.sort_by_key(|item| {
        if item.status == PlanStatus::Excluded {
            usize::MAX
        } else {
            members
                .iter()
                .find(|member| member.key == item.key)
                .map(|member| member.position)
                .unwrap_or(usize::MAX)
        }
    });
    let selected_count = items
        .iter()
        .filter(|item| item.status == PlanStatus::Subscribe)
        .count();
    let repair_count = items
        .iter()
        .filter(|item| item.status == PlanStatus::Repair)
        .count();
    let blocked_count = items
        .iter()
        .filter(|item| item.status == PlanStatus::BlockedUnknownSubscription)
        .count();
    let excluded_count = items
        .iter()
        .filter(|item| item.status == PlanStatus::Excluded)
        .count();
    Ok(MissingPlan {
        target,
        items,
        selected_count,
        repair_count,
        blocked_count,
        excluded_count,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadState {
    Queued,
    WaitingForSubscription,
    WaitingDownload,
    Downloading,
    Installing,
    Installed,
    Failed,
    /// Process restarted while an operation was active. The caller must
    /// reconcile disk and online state before retrying.
    Interrupted,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadTask {
    pub target: TargetKey,
    pub key: ModKey,
    pub operation: PlanStatus,
    pub state: DownloadState,
    pub progress_percent: u8,
    pub attempts: u32,
    pub error: Option<String>,
    pub started_at: Option<String>,
    pub updated_at: String,
    pub display_name: Option<String>,
    pub version: Option<String>,
    pub dependencies: Vec<ModKey>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadQueue {
    pub version: u32,
    /// One queue is scoped to one account, game and playset.
    pub target: TargetKey,
    pub tasks: Vec<DownloadTask>,
}

impl DownloadQueue {
    pub fn new(target: TargetKey) -> Self {
        Self {
            version: STATE_VERSION,
            target,
            tasks: Vec::new(),
        }
    }

    pub fn validate(&self) -> AppResult<()> {
        if self.version != STATE_VERSION {
            return Err(invalid(format!("不支持的下载队列版本: {}", self.version)));
        }
        TargetKey::new(
            &self.target.account_id,
            &self.target.game_id,
            &self.target.playset_id,
        )?;
        let mut keys = HashSet::new();
        for task in &self.tasks {
            if !keys.insert(task.key.clone()) {
                return Err(invalid(format!(
                    "下载队列中存在重复目标: {}/{}",
                    task.key.mod_id,
                    format_platform(task.key.platform)
                )));
            }
            if !task.key.is_paradox() || task.key.mod_id.trim().is_empty() {
                return Err(invalid("下载队列只能包含有明确 Mod ID 的 Paradox 条目"));
            }
            validate_target(&self.target, &task.target)?;
            if !(0..=100).contains(&task.progress_percent) {
                return Err(invalid("下载进度必须在 0 到 100 之间"));
            }
            if task.operation != PlanStatus::Subscribe && task.operation != PlanStatus::Repair {
                return Err(invalid("下载任务必须是订阅或修复操作"));
            }
            match task.state {
                DownloadState::Queued
                | DownloadState::WaitingForSubscription
                | DownloadState::WaitingDownload => {
                    if task.progress_percent != 0 {
                        return Err(invalid("尚未开始的任务进度必须为 0"));
                    }
                }
                DownloadState::Downloading => {
                    if task.progress_percent == 100 {
                        return Err(invalid("下载中的任务进度不能为 100"));
                    }
                }
                DownloadState::Installing | DownloadState::Installed => {
                    if task.progress_percent != 100 {
                        return Err(invalid("正在安装或已安装的任务进度必须为 100"));
                    }
                }
                DownloadState::Failed | DownloadState::Interrupted | DownloadState::Cancelled => {}
            }
            if matches!(
                task.state,
                DownloadState::Failed | DownloadState::Interrupted
            ) && task
                .error
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                return Err(invalid("失败或中断任务必须记录原因"));
            }
        }
        Ok(())
    }
}

fn validate_target(expected: &TargetKey, actual: &TargetKey) -> AppResult<()> {
    if expected != actual {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "目标键与当前账号、游戏或播放集不匹配，拒绝写入队列",
        ));
    }
    TargetKey::new(&actual.account_id, &actual.game_id, &actual.playset_id)?;
    Ok(())
}

/// A versioned queue snapshot plus an optional write-conflict token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadStore {
    pub queue: DownloadQueue,
    #[serde(skip)]
    revision: Option<String>,
}

impl DownloadStore {
    pub fn new(target: TargetKey) -> Self {
        Self {
            queue: DownloadQueue::new(target),
            revision: None,
        }
    }

    pub fn validate(&self) -> AppResult<()> {
        self.queue.validate()
    }

    /// Verifies that an operation's account matches the queue's binding.
    /// A stale task from a previous account cannot be written through this
    /// queue after the active account changes.
    pub fn ensure_account(&self, active_account_id: &str) -> AppResult<()> {
        let active = required(active_account_id, "当前账号")?;
        if active != self.queue.target.account_id {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "当前账号与下载队列绑定的账号不一致，旧任务禁止写入",
            ));
        }
        Ok(())
    }

    /// Serializes the queue only. No filesystem or data-root operation occurs.
    pub fn save_bytes(&self, expected_revision: Option<&str>) -> AppResult<Vec<u8>> {
        self.validate()?;
        if expected_revision != self.revision.as_deref() {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "队列版本不匹配，请重新加载后再保存",
            ));
        }
        serde_json::to_vec_pretty(self).map_err(|error| invalid(format!("序列化队列失败: {error}")))
    }

    /// Restores the queue after restart. Tasks that were mid-operation are
    /// retained as `Interrupted`; callers must reconcile them before retrying.
    pub fn load_bytes(bytes: &[u8]) -> AppResult<Self> {
        let mut store: Self = serde_json::from_slice(bytes)
            .map_err(|error| invalid(format!("读取队列失败: {error}")))?;
        store.validate()?;
        let now = fs_util::now_iso();
        for task in &mut store.queue.tasks {
            if matches!(
                task.state,
                DownloadState::WaitingForSubscription
                    | DownloadState::Downloading
                    | DownloadState::Installing
            ) {
                task.state = DownloadState::Interrupted;
                task.error = Some("上次运行中断，重试前需核对订阅状态和本地文件".into());
                task.updated_at = now.clone();
            }
        }
        store.validate()?;
        Ok(store)
    }

    /// Convenience persistence adapter. The caller chooses an isolated data
    /// path and may pass this store's revision to reject concurrent changes.
    pub fn commit_to_path(&mut self, path: &Path) -> AppResult<()> {
        let expected = self.revision.as_deref();
        let bytes = self.save_bytes(expected)?;
        let absent = fs_util::revision_of_bytes(None);
        self.revision = Some(fs_util::atomic_write(
            path,
            &bytes,
            Some(expected.unwrap_or(&absent)),
            false,
        )?);
        Ok(())
    }

    pub fn load_from_path(path: &Path) -> AppResult<Self> {
        let bytes = std::fs::read(path).map_err(|error| AppError::path(path, error))?;
        let mut store = Self::load_bytes(&bytes)?;
        store.revision = Some(fs_util::revision_of_bytes(Some(&bytes)));
        Ok(store)
    }
}

impl DownloadQueue {
    /// Adds only newly selected items. Existing tasks for the same key are
    /// preserved so a repeated preview never duplicates or resets progress.
    pub fn enqueue_plan(&mut self, plan: &MissingPlan) -> AppResult<usize> {
        validate_target(&self.target, &plan.target)?;
        if plan
            .items
            .iter()
            .any(|item| item.status == PlanStatus::BlockedUnknownSubscription)
        {
            return Err(invalid("仍在等待订阅状态，拒绝写入下载队列"));
        }
        let mut existing: HashSet<ModKey> =
            self.tasks.iter().map(|task| task.key.clone()).collect();
        let mut pending = Vec::new();
        let now = fs_util::now_iso();
        for item in &plan.items {
            let operation = match item.status {
                PlanStatus::Subscribe | PlanStatus::Repair => item.status,
                PlanStatus::BlockedUnknownSubscription => {
                    return Err(invalid("订阅状态未知，不能加入下载队列"));
                }
                PlanStatus::Excluded => continue,
            };
            if !item.enabled || item.installed || !item.key.is_paradox() {
                return Err(invalid("计划包含不可下载的条目"));
            }
            if !existing.insert(item.key.clone()) {
                continue;
            }
            pending.push(DownloadTask {
                target: self.target.clone(),
                key: item.key.clone(),
                operation,
                state: if operation == PlanStatus::Repair {
                    DownloadState::WaitingDownload
                } else {
                    DownloadState::Queued
                },
                progress_percent: 0,
                attempts: 0,
                error: None,
                started_at: None,
                updated_at: now.clone(),
                display_name: item.display_name.clone(),
                version: item.version.clone(),
                dependencies: item.dependencies.clone(),
            });
        }
        let added = pending.len();
        self.tasks.extend(pending);
        Ok(added)
    }

    pub fn task(&self, key: &ModKey) -> Option<&DownloadTask> {
        self.tasks.iter().find(|task| &task.key == key)
    }

    fn task_mut(&mut self, key: &ModKey, target: &TargetKey) -> AppResult<&mut DownloadTask> {
        validate_target(&self.target, target)?;
        let task = self
            .tasks
            .iter_mut()
            .find(|task| &task.key == key)
            .ok_or_else(|| {
                AppError::new(
                    ErrorKind::NotFound,
                    format!(
                        "下载队列中没有目标 {}/{}",
                        key.mod_id,
                        format_platform(key.platform)
                    ),
                )
            })?;
        validate_target(&self.target, &task.target)?;
        Ok(task)
    }

    fn transition(
        &mut self,
        key: &ModKey,
        target: &TargetKey,
        state: DownloadState,
        progress: Option<u8>,
        error: Option<String>,
    ) -> AppResult<()> {
        let now = fs_util::now_iso();
        let task = self.task_mut(key, target)?;
        let valid = match (task.state, state) {
            (
                DownloadState::Queued,
                DownloadState::WaitingForSubscription | DownloadState::Cancelled,
            ) => true,
            (
                DownloadState::WaitingForSubscription,
                DownloadState::WaitingDownload | DownloadState::Failed | DownloadState::Cancelled,
            ) => true,
            (
                DownloadState::WaitingDownload,
                DownloadState::Downloading | DownloadState::Cancelled | DownloadState::Failed,
            ) => true,
            (
                DownloadState::Downloading,
                DownloadState::Installing | DownloadState::Failed | DownloadState::Cancelled,
            ) => true,
            (DownloadState::Installing, DownloadState::Installed | DownloadState::Failed) => true,
            (DownloadState::Failed, DownloadState::Queued) => {
                task.operation == PlanStatus::Subscribe
            }
            (DownloadState::Failed, DownloadState::WaitingDownload) => {
                task.operation == PlanStatus::Repair
            }
            (DownloadState::Interrupted, DownloadState::Installed | DownloadState::Failed) => true,
            _ => false,
        };
        if !valid {
            return Err(AppError::new(
                ErrorKind::Conflict,
                format!("不允许的下载状态转换: {:?} -> {:?}", task.state, state),
            ));
        }
        if !matches!(
            state,
            DownloadState::Failed | DownloadState::Installed | DownloadState::Cancelled
        ) && task.state != state
        {
            task.started_at.get_or_insert_with(|| now.clone());
        }
        if let Some(progress) = progress {
            if !(0..=100).contains(&progress) {
                return Err(invalid("下载进度必须在 0 到 100 之间"));
            }
            task.progress_percent = progress;
        } else if state == DownloadState::WaitingDownload {
            task.progress_percent = 0;
        } else if matches!(state, DownloadState::Installing | DownloadState::Installed) {
            task.progress_percent = 100;
        }
        task.state = state;
        task.updated_at = now;
        if state == DownloadState::Failed {
            task.error = error;
        } else {
            task.error = None;
        }
        self.validate()
    }

    pub fn wait_for_subscription(&mut self, key: &ModKey, target: &TargetKey) -> AppResult<()> {
        let task = self.task_mut(key, target)?;
        if task.operation != PlanStatus::Subscribe {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "已订阅但缺少文件的修复任务不能重新等待订阅",
            ));
        }
        self.transition(
            key,
            target,
            DownloadState::WaitingForSubscription,
            None,
            None,
        )
    }

    pub fn wait_download(&mut self, key: &ModKey, target: &TargetKey) -> AppResult<()> {
        self.transition(key, target, DownloadState::WaitingDownload, None, None)?;
        self.task_mut(key, target)?.operation = PlanStatus::Repair;
        Ok(())
    }

    pub fn start_download(&mut self, key: &ModKey, target: &TargetKey) -> AppResult<()> {
        let task = self.task_mut(key, target)?;
        let initial_progress = if task.progress_percent == 0 {
            1
        } else {
            task.progress_percent
        };
        self.transition(
            key,
            target,
            DownloadState::Downloading,
            Some(initial_progress),
            None,
        )
    }

    pub fn set_progress(
        &mut self,
        key: &ModKey,
        target: &TargetKey,
        progress: u8,
    ) -> AppResult<()> {
        if !(0..=100).contains(&progress) {
            return Err(invalid("下载进度必须在 0 到 100 之间"));
        }
        let task = self.task_mut(key, target)?;
        if task.state != DownloadState::Downloading || progress == 100 {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "只有下载中的任务可以报告 0 到 99 的进度",
            ));
        }
        task.progress_percent = progress;
        task.updated_at = fs_util::now_iso();
        self.validate()
    }

    pub fn start_install(&mut self, key: &ModKey, target: &TargetKey) -> AppResult<()> {
        self.transition(key, target, DownloadState::Installing, Some(100), None)
    }

    pub fn complete(&mut self, key: &ModKey, target: &TargetKey) -> AppResult<()> {
        self.transition(key, target, DownloadState::Installed, Some(100), None)
    }

    pub fn fail(&mut self, key: &ModKey, target: &TargetKey, reason: &str) -> AppResult<()> {
        let reason = required(reason, "失败原因")?;
        self.transition(
            key,
            target,
            DownloadState::Failed,
            None,
            Some(reason.clone()),
        )?;
        let task = self.task_mut(key, target)?;
        task.attempts = task.attempts.saturating_add(1);
        task.error = Some(reason);
        self.validate()
    }

    /// Reconciles a task interrupted by process restart with a fresh disk
    /// observation. Installed files complete the task; anything else becomes
    /// retryable failure, never a blind overwrite or duplicate subscription.
    pub fn reconcile_interrupted(
        &mut self,
        key: &ModKey,
        target: &TargetKey,
        subscription: SubscriptionState,
        installed_on_disk: bool,
    ) -> AppResult<()> {
        let state = self.task_mut(key, target)?.state;
        if state != DownloadState::Interrupted {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "只有重启中断的任务需要核对磁盘状态",
            ));
        }
        match subscription {
            SubscriptionState::Unknown => Err(invalid("需要先核对云端订阅状态")),
            SubscriptionState::Subscribed if installed_on_disk => {
                self.transition(key, target, DownloadState::Installed, Some(100), None)
            }
            observed => {
                self.transition(
                    key,
                    target,
                    DownloadState::Failed,
                    None,
                    Some("下载未完成，可按当前订阅状态重试".into()),
                )?;
                self.task_mut(key, target)?.operation = match observed {
                    SubscriptionState::Subscribed => PlanStatus::Repair,
                    _ => PlanStatus::Subscribe,
                };
                Ok(())
            }
        }
    }

    /// Retries exactly one failed item. Successful and unresolved interrupted
    /// tasks remain untouched. A retry starts a fresh download cycle while
    /// preserving the operation type and attempt count.
    pub fn retry(&mut self, key: &ModKey, target: &TargetKey) -> AppResult<()> {
        let task = self.task_mut(key, target)?;
        let state = task.state;
        if state != DownloadState::Failed {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "只能重试失败的任务；中断任务需先核对本地文件",
            ));
        }
        let retry_state = if task.operation == PlanStatus::Repair {
            DownloadState::WaitingDownload
        } else {
            DownloadState::Queued
        };
        self.transition(key, target, retry_state, Some(0), None)
    }

    /// Retry only the failed subset. No other tasks are changed.
    pub fn retry_failed(
        &mut self,
        target: &TargetKey,
        selected_failed: Option<&[ModKey]>,
    ) -> AppResult<Vec<ModKey>> {
        validate_target(&self.target, target)?;
        let retryable: Vec<ModKey> = self
            .tasks
            .iter()
            .filter(|task| task.state == DownloadState::Failed)
            .map(|task| task.key.clone())
            .collect();
        let keys = match selected_failed {
            Some(keys) => {
                for key in keys {
                    if !retryable.contains(key) {
                        return Err(invalid("重试列表包含非失败或非本队列的任务"));
                    }
                }
                keys.to_vec()
            }
            None => retryable,
        };
        let mut retried = Vec::new();
        for key in keys {
            if retried.contains(&key) {
                continue;
            }
            self.retry(&key, target)?;
            retried.push(key);
        }
        Ok(retried)
    }

    pub fn cancel(&mut self, key: &ModKey, target: &TargetKey) -> AppResult<()> {
        let state = self.task_mut(key, target)?.state;
        if !matches!(
            state,
            DownloadState::Queued
                | DownloadState::WaitingForSubscription
                | DownloadState::WaitingDownload
                | DownloadState::Downloading
        ) {
            return Err(AppError::new(ErrorKind::Conflict, "已结束的任务不能取消"));
        }
        self.transition(key, target, DownloadState::Cancelled, None, None)
    }
}

/// All local sets of one game that contain a Paradox item. A disabled member
/// still participates because removing it affects the set; membership requires
/// an exact game, account-independent item key and exact qualified identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaysetUsage {
    pub playset_id: String,
    pub playset_name: String,
    pub active: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsubscribePreview {
    pub game_id: String,
    pub key: ModKey,
    pub usages: Vec<PlaysetUsage>,
    pub other_playset_count: usize,
    pub can_confirm: bool,
    pub message: String,
}

/// Checks every supplied playset of `game_id` before unsubscribe. The caller
/// must pass all local playsets of that game, not only the active or current
/// one. `excluded_playset` lets the UI show references other than the set
/// where the user clicked unsubscribe; all usages are still reported.
pub fn preview_unsubscribe(
    game_id: &str,
    key: &ModKey,
    playsets: &[UnsubscribePlayset],
    excluded_playset: Option<&str>,
) -> AppResult<UnsubscribePreview> {
    let game_id = required(game_id, "游戏")?;
    let key = ModKey::new(key.platform, &key.mod_id)?;
    if !key.is_paradox() {
        return Err(invalid("只有 Paradox 条目可以退订"));
    }
    let excluded = excluded_playset.map(|id| id.trim().to_ascii_lowercase());
    let mut usages = Vec::new();
    let mut seen = HashSet::new();
    for playset in playsets {
        let playset_game = required(&playset.game_id, "播放集游戏")?;
        if !playset_game.eq_ignore_ascii_case(&game_id) {
            continue;
        }
        let playset_id = required(&playset.playset_id, "播放集")?;
        if !seen.insert(playset_id.to_ascii_lowercase()) {
            return Err(invalid(format!("播放集重复: {playset_id}")));
        }
        let keys = normalized_members(&playset.members)?;
        if let Some(member) = keys.iter().find(|member| member.key == key) {
            usages.push(PlaysetUsage {
                playset_id,
                playset_name: playset.playset_name.trim().to_string(),
                active: playset.active,
                enabled: member.enabled,
            });
        }
    }
    usages.sort_by_key(|usage| (!usage.active, usage.playset_id.to_ascii_lowercase()));
    let other_playset_count = usages
        .iter()
        .filter(|usage| {
            excluded
                .as_deref()
                .map(|id| usage.playset_id.to_ascii_lowercase() != id)
                .unwrap_or(true)
        })
        .count();
    let message = if usages.is_empty() {
        "该游戏的其他播放集中未找到此 Mod；退订仍会影响当前账号的云端订阅。".to_string()
    } else if other_playset_count == 0 {
        "此 Mod 未在其他播放集中使用；退订将移除云端订阅和本机文件。".to_string()
    } else {
        format!(
            "此 Mod 还被其他 {} 个播放集使用，退订会将这些播放集中的文件一并移除。",
            other_playset_count
        )
    };
    Ok(UnsubscribePreview {
        game_id,
        key,
        usages,
        other_playset_count,
        can_confirm: true,
        message,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsubscribePlayset {
    pub game_id: String,
    pub playset_id: String,
    pub playset_name: String,
    pub active: bool,
    pub members: Vec<PlaysetMember>,
}

impl DownloadStore {
    /// Account- and game-checked unsubscribe preview. The caller still owns
    /// the confirmation action and no subscription is changed here.
    pub fn preview_unsubscribe_for_active_account(
        &self,
        active_account_id: &str,
        game_id: &str,
        key: &ModKey,
        playsets: &[UnsubscribePlayset],
        excluded_playset: Option<&str>,
    ) -> AppResult<UnsubscribePreview> {
        self.ensure_account(active_account_id)?;
        if !self
            .queue
            .target
            .game_id
            .eq_ignore_ascii_case(game_id.trim())
        {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "游戏与该账号绑定的下载队列不一致",
            ));
        }
        preview_unsubscribe(game_id, key, playsets, excluded_playset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> TargetKey {
        TargetKey::new("account-a", "cities_skylines_2", "playset-main").unwrap()
    }

    fn member(
        platform: ModPlatform,
        id: &str,
        enabled: bool,
        installed: bool,
        subscription: SubscriptionState,
        position: usize,
    ) -> PlaysetMember {
        PlaysetMember {
            key: ModKey::new(platform, id).unwrap(),
            enabled,
            position,
            installed,
            subscription,
            version: None,
            display_name: Some("缓存名称".into()),
        }
    }

    #[test]
    fn plan_contains_only_enabled_missing_paradox_items_and_repairs_subscriptions() {
        let mut members = vec![
            member(
                ModPlatform::Paradox,
                "1",
                true,
                false,
                SubscriptionState::NotSubscribed,
                0,
            ),
            member(
                ModPlatform::Paradox,
                "2",
                true,
                false,
                SubscriptionState::Subscribed,
                1,
            ),
            member(
                ModPlatform::Paradox,
                "3",
                true,
                true,
                SubscriptionState::Subscribed,
                2,
            ),
            member(
                ModPlatform::Paradox,
                "4",
                false,
                false,
                SubscriptionState::Subscribed,
                3,
            ),
            member(
                ModPlatform::Steam,
                "1",
                true,
                false,
                SubscriptionState::NotSubscribed,
                4,
            ),
            member(
                ModPlatform::Manual,
                "9",
                true,
                false,
                SubscriptionState::Unknown,
                5,
            ),
            member(
                ModPlatform::Paradox,
                "5",
                true,
                false,
                SubscriptionState::Unknown,
                6,
            ),
        ];
        members[0].display_name = None;
        let mut dependencies = BTreeMap::new();
        dependencies.insert(
            ModKey::paradox("2").unwrap(),
            vec![ModKey::paradox("10").unwrap(), ModKey::steam("10").unwrap()],
        );
        let plan = plan_missing(&MissingPlanRequest {
            target: target(),
            members,
            dependencies,
            selected: None,
        })
        .unwrap();

        assert_eq!(plan.selected_count, 1);
        assert_eq!(plan.repair_count, 1);
        assert_eq!(plan.blocked_count, 1);
        assert_eq!(plan.excluded_count, 4);
        assert_eq!(plan.selected().len(), 3);
        assert_eq!(plan.items[0].status, PlanStatus::Subscribe);
        assert!(plan.items[0].display_name.is_none());
        assert_eq!(plan.items[1].status, PlanStatus::Repair);
        assert_eq!(plan.items[1].subscription, SubscriptionState::Subscribed);
        assert_eq!(plan.items[1].dependencies.len(), 2);
        assert_eq!(plan.items[2].status, PlanStatus::BlockedUnknownSubscription);
        assert!(plan.items[2].display_name.is_some());
        assert!(plan.items[2].dependencies.is_empty());
        assert!(plan.items[3..]
            .iter()
            .all(|item| item.status == PlanStatus::Excluded));
        assert!(plan
            .items
            .iter()
            .any(|item| item.key == ModKey::steam("1").unwrap()));
    }

    #[test]
    fn plan_only_echoes_observed_cloud_state_and_rejects_invalid_selection() {
        let subscribed_missing = member(
            ModPlatform::Paradox,
            "42",
            true,
            false,
            SubscriptionState::Subscribed,
            0,
        );
        let request = |selected| MissingPlanRequest {
            target: target(),
            members: vec![subscribed_missing.clone()],
            dependencies: BTreeMap::new(),
            selected,
        };
        let plan = plan_missing(&request(Some(vec![ModKey::paradox("42").unwrap()]))).unwrap();
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.repair_count, 1);
        assert_eq!(plan.selected_count, 0);

        assert!(plan_missing(&request(Some(vec![ModKey::steam("42").unwrap()]))).is_err());
        assert!(plan_missing(&request(Some(vec![ModKey::paradox("99").unwrap()]))).is_err());

        let mut installed_request = request(Some(vec![ModKey::paradox("42").unwrap()]));
        installed_request.members[0].installed = true;
        assert!(plan_missing(&installed_request).is_err());

        let mut disabled_request = request(Some(vec![ModKey::paradox("42").unwrap()]));
        disabled_request.members[0].enabled = false;
        assert!(plan_missing(&disabled_request).is_err());
        disabled_request.selected = None;
        let excluded = plan_missing(&disabled_request).unwrap();
        assert_eq!(excluded.selected_count + excluded.repair_count, 0);
        assert_eq!(excluded.excluded_count, 1);
    }

    #[test]
    fn duplicate_members_are_rejected_but_exactly_equal_duplicates_collapse() {
        let item = member(
            ModPlatform::Paradox,
            "7",
            true,
            false,
            SubscriptionState::NotSubscribed,
            0,
        );
        let request = |members| MissingPlanRequest {
            target: target(),
            members,
            dependencies: BTreeMap::new(),
            selected: None,
        };
        let collapsed = plan_missing(&request(vec![item.clone(), item.clone()])).unwrap();
        assert_eq!(collapsed.items.len(), 1);
        let mut changed = item.clone();
        changed.enabled = false;
        assert!(plan_missing(&request(vec![item, changed])).is_err());
    }

    #[test]
    fn enqueue_is_scoped_idempotent_and_keeps_subscription_vs_repair() {
        let members = vec![
            member(
                ModPlatform::Paradox,
                "1",
                true,
                false,
                SubscriptionState::NotSubscribed,
                0,
            ),
            member(
                ModPlatform::Paradox,
                "2",
                true,
                false,
                SubscriptionState::Subscribed,
                1,
            ),
            member(
                ModPlatform::Paradox,
                "3",
                true,
                true,
                SubscriptionState::Subscribed,
                2,
            ),
            member(
                ModPlatform::Paradox,
                "4",
                false,
                false,
                SubscriptionState::NotSubscribed,
                3,
            ),
            member(
                ModPlatform::Steam,
                "1",
                true,
                false,
                SubscriptionState::NotSubscribed,
                4,
            ),
        ];
        let plan = plan_missing(&MissingPlanRequest {
            target: target(),
            members,
            dependencies: BTreeMap::new(),
            selected: None,
        })
        .unwrap();
        let mut queue = DownloadQueue::new(target());
        assert_eq!(queue.enqueue_plan(&plan).unwrap(), 2);
        assert_eq!(queue.enqueue_plan(&plan).unwrap(), 0);
        assert_eq!(queue.tasks.len(), 2);
        assert_eq!(
            queue
                .task(&ModKey::paradox("1").unwrap())
                .unwrap()
                .operation,
            PlanStatus::Subscribe
        );
        assert_eq!(
            queue
                .task(&ModKey::paradox("2").unwrap())
                .unwrap()
                .operation,
            PlanStatus::Repair
        );
        assert!(queue.task(&ModKey::steam("1").unwrap()).is_none());
        assert!(queue.task(&ModKey::paradox("3").unwrap()).is_none());

        let other = TargetKey::new("account-b", "cities_skylines_2", "playset-main").unwrap();
        let other_plan = plan_missing(&MissingPlanRequest {
            target: other,
            members: vec![member(
                ModPlatform::Paradox,
                "9",
                true,
                false,
                SubscriptionState::NotSubscribed,
                0,
            )],
            dependencies: BTreeMap::new(),
            selected: None,
        })
        .unwrap();
        assert_eq!(
            queue.enqueue_plan(&other_plan).unwrap_err().kind,
            ErrorKind::Conflict
        );
        assert_eq!(queue.tasks.len(), 2);
    }

    #[test]
    fn unknown_subscription_state_cannot_be_enqueued() {
        let plan = plan_missing(&MissingPlanRequest {
            target: target(),
            members: vec![member(
                ModPlatform::Paradox,
                "1",
                true,
                false,
                SubscriptionState::Unknown,
                0,
            )],
            dependencies: BTreeMap::new(),
            selected: None,
        })
        .unwrap();
        let mut queue = DownloadQueue::new(target());
        assert!(queue.enqueue_plan(&plan).is_err());
        assert!(queue.tasks.is_empty());
    }

    #[test]
    fn state_machine_tracks_progress_install_failure_and_single_retry() {
        let members = vec![
            member(
                ModPlatform::Paradox,
                "1",
                true,
                false,
                SubscriptionState::NotSubscribed,
                0,
            ),
            member(
                ModPlatform::Paradox,
                "2",
                true,
                false,
                SubscriptionState::Subscribed,
                1,
            ),
        ];
        let plan = plan_missing(&MissingPlanRequest {
            target: target(),
            members,
            dependencies: BTreeMap::new(),
            selected: None,
        })
        .unwrap();
        let mut queue = DownloadQueue::new(target());
        queue.enqueue_plan(&plan).unwrap();
        let one = ModKey::paradox("1").unwrap();
        let two = ModKey::paradox("2").unwrap();
        let scope = target();

        queue.wait_for_subscription(&one, &scope).unwrap();
        queue.wait_download(&one, &scope).unwrap();
        queue.start_download(&one, &scope).unwrap();
        queue.set_progress(&one, &scope, 45).unwrap();
        queue.start_install(&one, &scope).unwrap();
        queue.complete(&one, &scope).unwrap();
        queue.start_download(&two, &scope).unwrap();
        queue.set_progress(&two, &scope, 80).unwrap();
        queue.fail(&two, &scope, "网络断开").unwrap();

        assert_eq!(queue.task(&one).unwrap().state, DownloadState::Installed);
        let failed = queue.task(&two).unwrap();
        assert_eq!(failed.state, DownloadState::Failed);
        assert_eq!(failed.attempts, 1);
        assert_eq!(failed.error.as_deref(), Some("网络断开"));
        assert_eq!(
            queue.retry(&one, &scope).unwrap_err().kind,
            ErrorKind::Conflict
        );

        let retried = queue.retry_failed(&scope, None).unwrap();
        assert_eq!(retried, vec![two.clone()]);
        assert_eq!(queue.task(&one).unwrap().state, DownloadState::Installed);
        assert_eq!(
            queue.task(&two).unwrap().state,
            DownloadState::WaitingDownload
        );
        assert_eq!(queue.task(&two).unwrap().progress_percent, 0);
        assert_eq!(queue.task(&two).unwrap().attempts, 1);
        assert!(queue.task(&two).unwrap().error.is_none());
        assert!(queue.retry_failed(&scope, None).unwrap().is_empty());
        assert!(queue.wait_for_subscription(&two, &scope).is_err());
        queue.start_download(&two, &scope).unwrap();
        queue.fail(&two, &scope, "下载超时").unwrap();
        assert_eq!(queue.task(&two).unwrap().attempts, 2);
        assert_eq!(queue.task(&two).unwrap().error.as_deref(), Some("下载超时"));
    }

    #[test]
    fn invalid_progress_and_transitions_do_not_corrupt_state() {
        let plan = plan_missing(&MissingPlanRequest {
            target: target(),
            members: vec![member(
                ModPlatform::Paradox,
                "1",
                true,
                false,
                SubscriptionState::Subscribed,
                0,
            )],
            dependencies: BTreeMap::new(),
            selected: None,
        })
        .unwrap();
        let mut queue = DownloadQueue::new(target());
        queue.enqueue_plan(&plan).unwrap();
        let key = ModKey::paradox("1").unwrap();
        let scope = target();
        assert_eq!(
            queue.task(&key).unwrap().state,
            DownloadState::WaitingDownload
        );
        assert!(queue.start_install(&key, &scope).is_err());
        assert!(queue.wait_download(&key, &scope).is_err());
        assert!(queue.start_install(&key, &scope).is_err());
        queue.start_download(&key, &scope).unwrap();
        assert!(queue.set_progress(&key, &scope, 100).is_err());
        assert!(queue.fail(&key, &scope, "  ").is_err());
        let mismatched = TargetKey::new("account-b", "cities_skylines_2", "playset-main").unwrap();
        assert_eq!(
            queue.cancel(&key, &mismatched).unwrap_err().kind,
            ErrorKind::Conflict
        );
        assert!(queue.task_mut(&key, &mismatched).is_err());
        assert_eq!(queue.task(&key).unwrap().state, DownloadState::Downloading);
        queue.fail(&key, &scope, "磁盘空间不足").unwrap();
        assert_eq!(queue.task(&key).unwrap().state, DownloadState::Failed);
        assert_eq!(
            queue.task(&key).unwrap().error.as_deref(),
            Some("磁盘空间不足")
        );
        assert!(queue.cancel(&key, &scope).is_err());
        queue.retry(&key, &scope).unwrap();
        assert_eq!(
            queue.task(&key).unwrap().state,
            DownloadState::WaitingDownload
        );
    }

    #[test]
    fn repair_skips_subscription_and_interrupted_requires_reconciliation() {
        let plan = plan_missing(&MissingPlanRequest {
            target: target(),
            members: vec![member(
                ModPlatform::Paradox,
                "1",
                true,
                false,
                SubscriptionState::Subscribed,
                0,
            )],
            dependencies: BTreeMap::new(),
            selected: None,
        })
        .unwrap();
        let mut queue = DownloadQueue::new(target());
        queue.enqueue_plan(&plan).unwrap();
        let key = ModKey::paradox("1").unwrap();
        let scope = target();
        assert_eq!(
            queue.task(&key).unwrap().state,
            DownloadState::WaitingDownload
        );
        assert!(queue.wait_for_subscription(&key, &scope).is_err());
        assert!(queue.wait_download(&key, &scope).is_err());
        queue.start_download(&key, &scope).unwrap();
        queue.fail(&key, &scope, "磁盘不可写").unwrap();
        queue.retry(&key, &scope).unwrap();
        assert_eq!(
            queue.task(&key).unwrap().state,
            DownloadState::WaitingDownload
        );

        let mut store = DownloadStore::new(target());
        store.queue = DownloadQueue::new(target());
        let fresh = plan_missing(&MissingPlanRequest {
            target: target(),
            members: vec![member(
                ModPlatform::Paradox,
                "2",
                true,
                false,
                SubscriptionState::NotSubscribed,
                0,
            )],
            dependencies: BTreeMap::new(),
            selected: None,
        })
        .unwrap();
        store.queue.enqueue_plan(&fresh).unwrap();
        let key = ModKey::paradox("2").unwrap();
        store.queue.wait_for_subscription(&key, &scope).unwrap();
        store.queue.wait_download(&key, &scope).unwrap();
        store.queue.start_download(&key, &scope).unwrap();
        let bytes = store.save_bytes(None).unwrap();
        let mut restored = DownloadStore::load_bytes(&bytes).unwrap();
        let interrupted_key = key.clone();
        assert_eq!(
            restored.queue.task(&key).unwrap().state,
            DownloadState::Interrupted
        );
        assert!(restored.queue.retry(&key, &scope).is_err());
        restored
            .queue
            .reconcile_interrupted(
                &interrupted_key,
                &scope,
                SubscriptionState::Subscribed,
                false,
            )
            .unwrap();
        assert_eq!(
            restored.queue.task(&key).unwrap().state,
            DownloadState::Failed
        );
        assert_eq!(
            restored.queue.retry_failed(&scope, None).unwrap(),
            vec![key.clone()]
        );
        assert_eq!(
            restored.queue.task(&key).unwrap().state,
            DownloadState::WaitingDownload
        );
        assert!(restored.queue.wait_for_subscription(&key, &scope).is_err());
        restored.queue.start_download(&key, &scope).unwrap();
        let complete_bytes = restored.save_bytes(None).unwrap();
        let mut completed = DownloadStore::load_bytes(&complete_bytes).unwrap();
        completed
            .queue
            .reconcile_interrupted(
                &interrupted_key,
                &scope,
                SubscriptionState::Subscribed,
                true,
            )
            .unwrap();
        assert_eq!(
            completed.queue.task(&key).unwrap().state,
            DownloadState::Installed
        );
    }

    #[test]
    fn queue_rejects_writes_after_account_switch() {
        let mut store = DownloadStore::new(target());
        let bytes = store.save_bytes(None).unwrap();
        assert_eq!(store.ensure_account("account-a").unwrap(), ());
        assert_eq!(
            store.ensure_account("account-b").unwrap_err().kind,
            ErrorKind::Conflict
        );
        assert!(!bytes.is_empty());
        let account_b = TargetKey::new("account-b", "cities_skylines_2", "playset-main").unwrap();
        let plan = plan_missing(&MissingPlanRequest {
            target: account_b,
            members: vec![member(
                ModPlatform::Paradox,
                "1",
                true,
                false,
                SubscriptionState::NotSubscribed,
                0,
            )],
            dependencies: BTreeMap::new(),
            selected: None,
        })
        .unwrap();
        assert_eq!(
            store.queue.enqueue_plan(&plan).unwrap_err().kind,
            ErrorKind::Conflict
        );
        assert!(store.queue.tasks.is_empty());
    }

    #[test]
    fn serialization_checks_conflicts_and_restart_marks_active_tasks_interrupted() {
        let plan = plan_missing(&MissingPlanRequest {
            target: target(),
            members: vec![
                member(
                    ModPlatform::Paradox,
                    "1",
                    true,
                    false,
                    SubscriptionState::Subscribed,
                    0,
                ),
                member(
                    ModPlatform::Paradox,
                    "2",
                    true,
                    false,
                    SubscriptionState::NotSubscribed,
                    1,
                ),
            ],
            dependencies: BTreeMap::new(),
            selected: None,
        })
        .unwrap();
        let mut store = DownloadStore::new(target());
        store.queue.enqueue_plan(&plan).unwrap();
        let one = ModKey::paradox("1").unwrap();
        let two = ModKey::paradox("2").unwrap();
        let scope = target();
        store.queue.wait_for_subscription(&two, &scope).unwrap();
        store.queue.wait_download(&two, &scope).unwrap();
        store.queue.start_download(&two, &scope).unwrap();
        store.queue.start_download(&one, &scope).unwrap();
        store.queue.start_install(&one, &scope).unwrap();
        let bytes = store.save_bytes(None).unwrap();
        let restored = DownloadStore::load_bytes(&bytes).unwrap();
        assert_eq!(
            restored.queue.task(&one).unwrap().state,
            DownloadState::Interrupted
        );
        assert_eq!(
            restored.queue.task(&two).unwrap().state,
            DownloadState::Interrupted
        );
        assert!(restored.queue.task(&one).unwrap().error.is_some());
        assert!(restored.queue.task(&two).unwrap().error.is_some());
        assert!(restored.save_bytes(None).is_ok());
        assert_eq!(
            restored.save_bytes(Some("other")).unwrap_err().kind,
            ErrorKind::Conflict
        );
    }

    #[test]
    fn invalid_state_files_are_rejected() {
        let mut store = DownloadStore::new(target());
        store.queue.tasks.push(DownloadTask {
            target: TargetKey::new("account-a", "cities_skylines_2", "other").unwrap(),
            key: ModKey::paradox("1").unwrap(),
            operation: PlanStatus::Subscribe,
            state: DownloadState::Queued,
            progress_percent: 0,
            attempts: 0,
            error: None,
            started_at: None,
            updated_at: "2026-01-01T00:00:00Z".into(),
            display_name: None,
            version: None,
            dependencies: Vec::new(),
        });
        assert_eq!(store.validate().unwrap_err().kind, ErrorKind::Conflict);
        let bytes = serde_json::to_vec(&store).unwrap();
        assert!(DownloadStore::load_bytes(&bytes).is_err());
        assert!(DownloadStore::load_bytes(b"not json").is_err());
        let mut duplicate = DownloadStore::new(target());
        duplicate.queue.tasks.push(DownloadTask {
            target: target(),
            key: ModKey::paradox("1").unwrap(),
            operation: PlanStatus::Subscribe,
            state: DownloadState::Queued,
            progress_percent: 0,
            attempts: 0,
            error: None,
            started_at: None,
            updated_at: "2026-01-01T00:00:00Z".into(),
            display_name: None,
            version: None,
            dependencies: Vec::new(),
        });
        duplicate.queue.tasks.push(duplicate.queue.tasks[0].clone());
        assert!(duplicate.validate().is_err());
    }

    #[test]
    fn unsubscribe_preview_counts_all_playsets_and_keeps_games_separate() {
        let key = ModKey::paradox("77").unwrap();
        let member = PlaysetMember {
            key: key.clone(),
            enabled: true,
            position: 2,
            installed: true,
            subscription: SubscriptionState::Subscribed,
            version: Some("1".into()),
            display_name: None,
        };
        let playsets = vec![
            UnsubscribePlayset {
                game_id: "cities_skylines_2".into(),
                playset_id: "set-active".into(),
                playset_name: "活动".into(),
                active: true,
                members: vec![member.clone()],
            },
            UnsubscribePlayset {
                game_id: "cities_skylines_2".into(),
                playset_id: "set-two".into(),
                playset_name: "另一个".into(),
                active: false,
                members: vec![PlaysetMember {
                    enabled: false,
                    installed: false,
                    ..member.clone()
                }],
            },
            UnsubscribePlayset {
                game_id: "stellaris".into(),
                playset_id: "set-different-game".into(),
                playset_name: "不同游戏".into(),
                active: true,
                members: vec![member],
            },
        ];
        let preview =
            preview_unsubscribe("cities_skylines_2", &key, &playsets, Some("set-active")).unwrap();
        assert_eq!(preview.usages.len(), 2);
        assert_eq!(preview.other_playset_count, 1);
        assert!(preview.can_confirm);
        assert!(preview.message.contains("其他 1 个"));
        assert!(preview_unsubscribe(
            "cities_skylines_2",
            &ModKey::steam("77").unwrap(),
            &playsets,
            None
        )
        .is_err());
        let store = DownloadStore::new(
            TargetKey::new("account-a", "cities_skylines_2", "set-active").unwrap(),
        );
        assert!(store
            .preview_unsubscribe_for_active_account(
                "account-a",
                "cities_skylines_2",
                &key,
                &playsets,
                Some("set-active"),
            )
            .is_ok());
        assert_eq!(
            store
                .preview_unsubscribe_for_active_account(
                    "account-b",
                    "cities_skylines_2",
                    &key,
                    &playsets,
                    Some("set-active"),
                )
                .unwrap_err()
                .kind,
            ErrorKind::Conflict
        );
    }
}
