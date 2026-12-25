//! Queue execution against an injected Paradox Mods backend.
//!
//! This module only orchestrates. The backend owns account checks, cloud
//! reads, subscription and download requests. A task completes only after
//! both the cloud subscription and local files are read back. Ambiguous write
//! outcomes are reconciled by reading both sides before another write.

use super::downloads::{
    DownloadState, DownloadStore, DownloadTask, ModKey, SubscriptionState, TargetKey,
    UnsubscribePlayset, UnsubscribePreview,
};
use crate::contracts::{AppError, AppResult, ErrorKind};
use std::{collections::HashSet, path::Path, sync::Arc, time::{Duration, Instant}};

#[derive(Clone, Debug, Default)]
pub struct QueueControl(Arc<parking_lot::Mutex<QueueControlState>>);

#[derive(Debug, Default)]
struct QueueControlState {
    stop: bool,
    paused: HashSet<ModKey>,
    selected: Option<HashSet<ModKey>>,
    current: Option<ModKey>,
    transfer: Option<TransferReading>,
    reconnecting: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TransferReading {
    pub downloaded: u64,
    pub total: u64,
    pub speed_bps: Option<u64>,
    sampled_at: Instant,
}

impl QueueControl {
    pub fn stop(&self) {
        self.0.lock().stop = true;
    }

    pub fn stopping(&self) -> bool {
        self.0.lock().stop
    }

    pub fn pause(&self, key: &ModKey) -> bool {
        let mut state = self.0.lock();
        if state.current.as_ref() == Some(key) {
            return false;
        }
        state.paused.insert(key.clone());
        true
    }

    pub fn resume(&self, keys: Option<&[ModKey]>) {
        let mut state = self.0.lock();
        state.stop = false;
        state.selected = keys.map(|keys| keys.iter().cloned().collect());
        if let Some(keys) = keys {
            for key in keys {
                state.paused.remove(key);
            }
        } else {
            state.paused.clear();
        }
    }

    pub fn status(&self, key: &ModKey) -> (bool, bool, bool) {
        let state = self.0.lock();
        let selected = state.selected.as_ref().is_none_or(|keys| keys.contains(key));
        (state.current.as_ref() == Some(key), state.paused.contains(key) || (selected && state.stop), selected)
    }

    pub(crate) fn transfer(&self, key: &ModKey) -> Option<TransferReading> {
        let state = self.0.lock();
        state.transfer.filter(|reading| {
            state.current.as_ref() == Some(key) && reading.sampled_at.elapsed() < Duration::from_secs(3)
        })
    }

    pub(crate) fn reconnecting(&self, key: &ModKey) -> bool {
        let state = self.0.lock();
        state.current.as_ref() == Some(key) && state.reconnecting
    }

    pub(super) fn mark_reconnecting(&self, key: &ModKey) {
        let mut state = self.0.lock();
        if state.current.as_ref() == Some(key) {
            state.transfer = None;
            state.reconnecting = true;
        }
    }

    pub(super) fn update_transfer(&self, key: &ModKey, sample: Option<(u64, u64)>) {
        self.update_transfer_at(key, sample, Instant::now());
    }

    fn update_transfer_at(&self, key: &ModKey, sample: Option<(u64, u64)>, now: Instant) {
        let mut state = self.0.lock();
        if state.current.as_ref() != Some(key) {
            return;
        }
        state.reconnecting = false;
        state.transfer = sample.map(|(downloaded, total)| {
            let speed_bps = state.transfer.filter(|previous| previous.total == total)
                .and_then(|previous| {
                    let bytes = downloaded.checked_sub(previous.downloaded)?;
                    let seconds = now.checked_duration_since(previous.sampled_at)?.as_secs_f64();
                    (0.25..3.).contains(&seconds).then(|| (bytes as f64 / seconds).round() as u64)
                });
            TransferReading { downloaded, total, speed_bps, sampled_at: now }
        });
    }

    fn begin(&self, key: &ModKey) -> bool {
        let mut state = self.0.lock();
        if state.stop || state.paused.contains(key) {
            return false;
        }
        state.current = Some(key.clone());
        state.transfer = None;
        true
    }

    fn finish(&self) {
        let mut state = self.0.lock();
        state.current = None;
        state.transfer = None;
        state.reconnecting = false;
    }
}

#[cfg(test)]
use super::downloads::PlanStatus;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendError {
    Paused,
    Network(String),
    DiskFull(String),
    VersionUnavailable(String),
    NotSubscribed(String),
    Unauthenticated(String),
    WriteNotAcknowledged(String),
    Rejected(String),
}

impl BackendError {
    fn message(&self) -> &str {
        match self {
            Self::Paused => "下载已暂停",
            Self::Network(message)
            | Self::DiskFull(message)
            | Self::VersionUnavailable(message)
            | Self::NotSubscribed(message)
            | Self::Unauthenticated(message)
            | Self::WriteNotAcknowledged(message)
            | Self::Rejected(message) => message,
        }
    }

    fn may_have_written(&self) -> bool {
        matches!(self, Self::WriteNotAcknowledged(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    Bytes { downloaded: u64, total: u64 },
    Install,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteMod {
    pub subscribed: bool,
    pub playset_member: bool,
    pub installed_bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DriveOutcome {
    Complete(Option<Progress>),
    Failed(BackendError),
}

/// Cloud and disk integration required by the runner. Implementations must
/// check the signed-in account before every read or write. `drive` must
/// report `Complete` only for work it actually performed.
pub trait ModDownloadBackend {
    /// The currently signed-in account. An absence is never coerced to a name.
    fn current_account(&self) -> AppResult<Option<String>>;

    /// Read the cloud playset and local installation for this exact key.
    fn read_mod(&mut self, target: &TargetKey, key: &ModKey) -> Result<RemoteMod, BackendError>;

    /// Verify that the requested playset exists and belongs to `target`.
    fn ensure_cloud_playset(&mut self, target: &TargetKey) -> Result<(), BackendError>;

    fn subscribe(
        &mut self,
        target: &TargetKey,
        key: &ModKey,
        version: Option<&str>,
    ) -> Result<(), BackendError>;

    /// Ask the SDK to repair a subscription that already exists but lacks files.
    fn repair(
        &mut self,
        target: &TargetKey,
        key: &ModKey,
        version: Option<&str>,
    ) -> Result<(), BackendError>;

    fn update(
        &mut self,
        target: &TargetKey,
        key: &ModKey,
        version: Option<&str>,
    ) -> Result<(), BackendError>;

    fn unsubscribe(&mut self, target: &TargetKey, key: &ModKey) -> Result<(), BackendError>;

    /// All local playsets for the game, including disabled and inactive sets.
    fn playsets(&mut self, game_id: &str) -> Result<Vec<UnsubscribePlayset>, BackendError>;

    /// Drive already-started SDK work until it yields progress, ends, or fails.
    /// Progress is informational and is not trusted as proof of completion.
    fn drive(
        &mut self,
        target: &TargetKey,
        key: &ModKey,
        progress: &mut dyn FnMut(Progress),
    ) -> DriveOutcome;
}

/// Persistence is a single queue file at an isolated path. Tests use a fake.
pub trait QueueFile {
    fn load(&mut self) -> AppResult<DownloadStore>;
    fn save(&mut self, store: &mut DownloadStore) -> AppResult<()>;
}

impl<T: QueueFile + ?Sized> QueueFile for &mut T {
    fn load(&mut self) -> AppResult<DownloadStore> {
        (**self).load()
    }

    fn save(&mut self, store: &mut DownloadStore) -> AppResult<()> {
        (**self).save(store)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunFailure {
    AccountChanged,
    Backend(BackendError),
    Queue(AppError),
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct RunReport {
    pub installed: Vec<ModKey>,
    pub failed: Vec<(ModKey, RunFailure)>,
    pub skipped: Vec<ModKey>,
}

pub struct UnsubscribeRequest<'a> {
    pub target: &'a TargetKey,
    pub key: &'a ModKey,
    pub exclude_playset: Option<&'a str>,
    pub confirmed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsubscribeResult {
    pub preview: UnsubscribePreview,
    pub cloud_removed: bool,
    pub files_removed: bool,
    pub needs_reconciliation: bool,
    pub message: String,
}

/// Path adapter that deliberately uses the store's own revision checks.
pub struct StoreFile<'a>(pub &'a Path);

impl QueueFile for StoreFile<'_> {
    fn load(&mut self) -> AppResult<DownloadStore> {
        DownloadStore::load_from_path(self.0)
    }

    fn save(&mut self, store: &mut DownloadStore) -> AppResult<()> {
        store.commit_to_path(self.0)
    }
}

pub struct DownloadRunner<'a, B: ModDownloadBackend, F: QueueFile> {
    backend: &'a mut B,
    file: F,
    store: Option<DownloadStore>,
    control: QueueControl,
}

impl<'a, B: ModDownloadBackend, F: QueueFile> DownloadRunner<'a, B, F> {
    pub fn new(backend: &'a mut B, file: F) -> Self {
        Self {
            backend,
            file,
            store: None,
            control: QueueControl::default(),
        }
    }

    pub fn with_control(mut self, control: QueueControl) -> Self {
        self.control = control;
        self
    }

    /// Executes unfinished tasks in queue order. Each state change is saved
    /// before the next backend call so a restart sees the operation in flight.
    pub fn run(&mut self) -> AppResult<RunReport> {
        self.run_selected(None)
    }

    pub fn run_selected(&mut self, selected: Option<&[ModKey]>) -> AppResult<RunReport> {
        self.load_once()?;
        let active = self.verified_account_value()?;
        let target = self.store_ref()?.queue.target.clone();
        self.reconcile_interrupted(&active)?;
        self.run_prepared(&active, &target, selected)
    }

    fn run_prepared(
        &mut self,
        active: &str,
        target: &TargetKey,
        selected: Option<&[ModKey]>,
    ) -> AppResult<RunReport> {
        let mut report = RunReport::default();

        let pending: Vec<ModKey> = self
            .store
            .as_ref()
            .ok_or_else(not_loaded)?
            .queue
            .tasks
            .iter()
            .filter(|task| selected.is_none_or(|keys| keys.contains(&task.key)))
            .filter(|task| {
                matches!(
                    task.state,
                    DownloadState::Queued
                        | DownloadState::WaitingForSubscription
                        | DownloadState::WaitingDownload
                )
            })
            .map(|task| task.key.clone())
            .collect();

        for (index, key) in pending.iter().enumerate() {
            if !self.control.begin(key) {
                report.skipped.push(key.clone());
                continue;
            }
            let result = self.run_one(active, target, key);
            self.control.finish();
            match result {
                Ok(true) => report.installed.push(key.clone()),
                Ok(false) => report.skipped.push(key.clone()),
                Err(failure) => {
                    let account_changed = matches!(failure, RunFailure::AccountChanged);
                    report.failed.push((key.clone(), failure));
                    if account_changed {
                        // Drop the live copy so the next pass reloads from
                        // disk and reconciles the in-flight state as Interrupted.
                        self.store = None;
                        report.skipped.extend(pending[index + 1..].iter().cloned());
                        break;
                    }
                }
            }
        }
        Ok(report)
    }

    /// Retries failed items only. `Some` selects an explicit failed subset,
    /// `None` retries every failed item. Installed tasks stay untouched.
    pub fn retry_failed(&mut self, selected: Option<&[ModKey]>) -> AppResult<RunReport> {
        self.load_once()?;
        let active = self.verified_account_value()?;
        let target = self.store_ref()?.queue.target.clone();
        self.reconcile_interrupted(&active)?;
        let store = self.store.as_mut().ok_or_else(not_loaded)?;
        store.ensure_account(&active)?;
        let retried = store.queue.retry_failed(&target, selected)?;
        self.save()?;
        self.run_prepared(&active, &target, Some(&retried))
    }

    /// Reads both ends before previewing unsubscribe. Nothing is removed
    /// unless the caller passes an explicit confirmation.
    pub fn unsubscribe(&mut self, request: UnsubscribeRequest<'_>) -> AppResult<UnsubscribeResult> {
        let store = self.file.load()?;
        let account = self
            .backend
            .current_account()
            .map_err(|error| AppError::new(ErrorKind::Permission, error.message))?
            .ok_or_else(|| conflict("当前没有已登录的 Paradox 账号，停止退订"))?;
        store.ensure_account(&account)?;
        let active = account;
        if request.target != &store.queue.target {
            return Err(conflict("退订目标与队列绑定的账号、游戏或播放集不一致"));
        }
        let playsets = self
            .backend
            .playsets(&request.target.game_id)
            .map_err(|error| AppError::new(ErrorKind::Network, error.message()))?;
        self.account_confirmed(&active)
            .map_err(|error| AppError::new(ErrorKind::Permission, error.message()))?;
        let preview = store.preview_unsubscribe_for_active_account(
            &active,
            &request.target.game_id,
            request.key,
            &playsets,
            request.exclude_playset,
        )?;
        if !request.confirmed {
            return Ok(UnsubscribeResult {
                preview,
                cloud_removed: false,
                files_removed: false,
                needs_reconciliation: false,
                message: "退订前请确认其他播放集的影响".into(),
            });
        }
        let before = self
            .read_checked(request.target, request.key, &active)
            .map_err(|error| AppError::new(ErrorKind::Network, error.message()))?;
        if !before.subscribed {
            return Ok(UnsubscribeResult {
                preview,
                cloud_removed: false,
                files_removed: false,
                needs_reconciliation: false,
                message: "云端未订阅，未发送退订请求".into(),
            });
        }
        self.account_confirmed(&active)
            .map_err(|error| AppError::new(ErrorKind::Permission, error.message()))?;
        let _outcome = self.backend.unsubscribe(request.target, request.key);
        let after = self
            .read_checked(request.target, request.key, &active)
            .map_err(|error| AppError::new(ErrorKind::Network, error.message()))?;
        let cloud_removed = !after.subscribed;
        let files_removed = match before.installed_bytes {
            Some(bytes) => after.installed_bytes != Some(bytes),
            None => true,
        };
        if !cloud_removed || !files_removed {
            return Ok(UnsubscribeResult {
                preview,
                cloud_removed: false,
                files_removed: false,
                needs_reconciliation: true,
                message: "退订结果未确认，已保留队列；请重新核对云端和文件后再试".into(),
            });
        }
        let mut latest = self.file.load()?;
        latest.ensure_account(&active)?;
        if matches!(
            latest.queue.task(request.key).map(|task| task.state),
            Some(DownloadState::Queued)
                | Some(DownloadState::WaitingForSubscription)
                | Some(DownloadState::WaitingDownload)
                | Some(DownloadState::Downloading)
        ) {
            latest.queue.cancel(request.key, request.target)?;
            self.file.save(&mut latest)?;
        }
        Ok(UnsubscribeResult {
            preview,
            cloud_removed,
            files_removed,
            needs_reconciliation: false,
            message: if cloud_removed {
                "已读回确认退订".into()
            } else {
                "云端已未订阅，已读回确认".into()
            },
        })
    }

    fn load_once(&mut self) -> AppResult<()> {
        if self.store.is_none() {
            self.store = Some(self.file.load()?);
        }
        Ok(())
    }

    fn store_ref(&self) -> AppResult<&DownloadStore> {
        self.store
            .as_ref()
            .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "队列尚未加载"))
    }

    fn save(&mut self) -> AppResult<()> {
        let store = self
            .store
            .as_mut()
            .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "队列尚未加载"))?;
        self.file.save(store)
    }

    fn verified_account_value(&mut self) -> AppResult<String> {
        self.verified_account()?;
        let account = self
            .backend
            .current_account()
            .map_err(|error| AppError::new(ErrorKind::Permission, error.message))?
            .ok_or_else(|| conflict("当前没有已登录的 Paradox 账号，停止队列写入"))?;
        self.store_ref()?.ensure_account(&account)?;
        Ok(account)
    }

    fn verified_account(&mut self) -> AppResult<()> {
        self.store_ref()?.validate()?;
        let account = self
            .backend
            .current_account()
            .map_err(|error| AppError::new(ErrorKind::Permission, error.message))?
            .ok_or_else(|| conflict("当前没有已登录的 Paradox 账号，停止队列写入"))?;
        self.store_ref()?.ensure_account(&account)?;
        Ok(())
    }

    fn reconcile_interrupted(&mut self, active: &str) -> AppResult<()> {
        let interrupted: Vec<ModKey> = self
            .store_ref()?
            .queue
            .tasks
            .iter()
            .filter(|task| task.state == DownloadState::Interrupted)
            .map(|task| task.key.clone())
            .collect();
        if interrupted.is_empty() {
            return Ok(());
        }
        let target = self.store_ref()?.queue.target.clone();
        for key in interrupted {
            self.backend
                .ensure_cloud_playset(&target)
                .map_err(backend_error)?;
            let task = self
                .store_ref()?
                .queue
                .task(&key)
                .ok_or_else(|| not_found(&key))?
                .clone();
            if task.state != DownloadState::Interrupted {
                continue;
            }
            let observed = self.read_checked(&target, &key, active).map_err(|error| {
                if self.account_confirmed(active).is_err() {
                    self.store = None;
                    AppError::new(ErrorKind::Conflict, "账号已切换，停止中断核对")
                } else {
                    backend_error(error)
                }
            })?;
            let store = self
                .store
                .as_mut()
                .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "队列尚未加载"))?;
            store.ensure_account(active)?;
            store.ensure_account(&target.account_id)?;
            store.queue.reconcile_interrupted(
                &key,
                &target,
                if observed.subscribed {
                    SubscriptionState::Subscribed
                } else {
                    SubscriptionState::NotSubscribed
                },
                observed.installed_bytes.is_some(),
            )?;
            self.save()?;
        }
        Ok(())
    }

    fn run_one(
        &mut self,
        active: &str,
        target: &TargetKey,
        key: &ModKey,
    ) -> Result<bool, RunFailure> {
        let task = self
            .store_ref()
            .map_err(RunFailure::Queue)?
            .queue
            .task(key)
            .cloned()
            .ok_or_else(|| RunFailure::Queue(not_found(key)))?;
        if matches!(
            task.state,
            DownloadState::Installed
                | DownloadState::Failed
                | DownloadState::Interrupted
                | DownloadState::Cancelled
        ) {
            return Ok(false);
        }
        if self.account_confirmed(active).is_err() {
            self.store = None;
            return Err(RunFailure::AccountChanged);
        }
        if task.state == DownloadState::Queued {
            self.advance(
                active,
                target,
                key,
                DownloadState::WaitingForSubscription,
                0,
            )
            .map_err(RunFailure::Queue)?;
        }
        if let Err(error) = self.backend.ensure_cloud_playset(target) {
            return Err(self.fail_task(active, target, key, error));
        }
        let observed = match self.read_checked(target, key, active) {
            Ok(observed) => observed,
            Err(error) => return Err(self.fail_task(active, target, key, error)),
        };
        if self.control.stopping() && observed.installed_bytes.is_none() {
            return Ok(false);
        }
        if observed.installed_bytes.is_some() {
            if !observed.subscribed {
                return Err(self.fail_task(
                    active,
                    target,
                    key,
                    BackendError::NotSubscribed("本地有文件但云端未确认订阅，未自动写入".into()),
                ));
            }
            if self.account_confirmed(active).is_err() {
                self.store = None;
                return Err(RunFailure::AccountChanged);
            }
            self.finish_installed(active, target, key, &task)
                .map_err(RunFailure::Queue)?;
            return Ok(true);
        }
        if observed.subscribed {
            self.execute_subscribed(active, target, key, &task)
        } else {
            self.execute_unsubscribed(active, target, key, &task, observed.playset_member)
        }
    }

    fn execute_unsubscribed(
        &mut self,
        active: &str,
        target: &TargetKey,
        key: &ModKey,
        task: &DownloadTask,
        member: bool,
    ) -> Result<bool, RunFailure> {
        let mut write = || {
            if member {
                Err(BackendError::Rejected(
                    "云端播放集已有成员但未订阅，需核对后修复，不能重复订阅".into(),
                ))
            } else {
                self.backend.subscribe(target, key, task.version.as_deref())
            }
        };
        let result = write();
        match result {
            Ok(()) => {}
            Err(BackendError::Paused) => {
                self.advance(active, target, key, DownloadState::WaitingDownload, 0)
                    .map_err(RunFailure::Queue)?;
                return Ok(false);
            }
            Err(error) if error.may_have_written() => {
                if self.account_confirmed(active).is_err() {
                    self.store = None;
                    return Err(RunFailure::AccountChanged);
                }
                return self.reconcile_ambiguous(active, target, key, &error);
            }
            Err(error) => {
                if self.account_confirmed(active).is_err() {
                    return Err(RunFailure::AccountChanged);
                }
                return Err(self.fail_task(active, target, key, error));
            }
        }
        let after = match self.read_checked(target, key, active) {
            Ok(after) => after,
            Err(error) => return Err(self.fail_task(active, target, key, error)),
        };
        if !after.subscribed {
            return Err(self.fail_task(
                active,
                target,
                key,
                BackendError::WriteNotAcknowledged("订阅后读回仍未订阅".into()),
            ));
        }
        if after.installed_bytes.is_some() {
            self.finish_installed(active, target, key, task)
                .map_err(RunFailure::Queue)?;
            return Ok(true);
        }
        self.advance(active, target, key, DownloadState::WaitingDownload, 0)
            .map_err(RunFailure::Queue)?;
        self.drive_download(active, target, key, task)
    }

    fn execute_subscribed(
        &mut self,
        active: &str,
        target: &TargetKey,
        key: &ModKey,
        task: &DownloadTask,
    ) -> Result<bool, RunFailure> {
        let state = self
            .store_ref()
            .map_err(RunFailure::Queue)?
            .queue
            .task(key)
            .map(|task| task.state)
            .ok_or_else(|| RunFailure::Queue(not_found(key)))?;
        if state == DownloadState::Queued {
            self.advance(
                active,
                target,
                key,
                DownloadState::WaitingForSubscription,
                0,
            )
            .map_err(RunFailure::Queue)?;
        }
        let state = self
            .store_ref()
            .map_err(RunFailure::Queue)?
            .queue
            .task(key)
            .map(|task| task.state)
            .ok_or_else(|| RunFailure::Queue(not_found(key)))?;
        if state == DownloadState::WaitingForSubscription {
            self.advance(active, target, key, DownloadState::WaitingDownload, 0)
                .map_err(RunFailure::Queue)?;
        }
        let result = self.backend.repair(target, key, task.version.as_deref());
        if self.account_confirmed(active).is_err() {
            self.store = None;
            return Err(RunFailure::AccountChanged);
        }
        match result {
            Ok(()) => {}
            Err(BackendError::Paused) => return Ok(false),
            Err(error) if error.may_have_written() => {
                if self.account_confirmed(active).is_err() {
                    self.store = None;
                    return Err(RunFailure::AccountChanged);
                }
                return self.reconcile_ambiguous(active, target, key, &error);
            }
            Err(error) => {
                if self.account_confirmed(active).is_err() {
                    return Err(RunFailure::AccountChanged);
                }
                return Err(self.fail_task(active, target, key, error));
            }
        }
        self.drive_download(active, target, key, task)
    }

    fn drive_download(
        &mut self,
        active: &str,
        target: &TargetKey,
        key: &ModKey,
        task: &DownloadTask,
    ) -> Result<bool, RunFailure> {
        self.advance(active, target, key, DownloadState::Downloading, 1)
            .map_err(RunFailure::Queue)?;
        let mut last_progress = 1u8;
        let file = &mut self.file;
        let live = &mut self.store;
        let mut progress = |value: Progress| {
            let percent = match value {
                Progress::Bytes { downloaded, total } if total > 0 => {
                    ((downloaded.min(total) * 99) / total).max(1).min(99) as u8
                }
                Progress::Install => 100,
                _ => last_progress,
            };
            if percent <= last_progress || percent >= 100 {
                return;
            }
            let saved = live.as_mut().map_or_else(
                || Err(AppError::new(ErrorKind::InvalidData, "队列尚未加载")),
                |store| {
                    if store.queue.target.account_id != active {
                        return Err(conflict("账号已切换，停止进度写入"));
                    }
                    store.queue.set_progress(key, target, percent)?;
                    file.save(store)
                },
            );
            if saved.is_ok() {
                last_progress = percent;
            }
        };
        let outcome = self.backend.drive(target, key, &mut progress);
        let account_intact = self.account_confirmed(active).is_ok();
        if !account_intact {
            self.store = None;
            return Err(RunFailure::AccountChanged);
        }
        if self.account_confirmed(&target.account_id).is_err() {
            self.store = None;
            return Err(RunFailure::AccountChanged);
        }
        match outcome {
            DriveOutcome::Failed(error) if error.may_have_written() => {
                self.reconcile_ambiguous(active, target, key, &error)
            }
            DriveOutcome::Failed(error) => Err(self.fail_task(active, target, key, error)),
            DriveOutcome::Complete(_) => {
                let observed = match self.read_checked(target, key, active) {
                    Ok(observed) => observed,
                    Err(error) => return Err(self.fail_task(active, target, key, error)),
                };
                if observed.subscribed && observed.installed_bytes.is_some() {
                    self.advance(active, target, key, DownloadState::Installing, 100)
                        .map_err(RunFailure::Queue)?;
                    self.finish_installed(active, target, key, task)
                        .map_err(RunFailure::Queue)?;
                    Ok(true)
                } else {
                    Err(self.fail_task(
                        active,
                        target,
                        key,
                        BackendError::VersionUnavailable(
                            "下载结束后读回未确认云端订阅和本地文件".into(),
                        ),
                    ))
                }
            }
        }
    }

    fn reconcile_ambiguous(
        &mut self,
        active: &str,
        target: &TargetKey,
        key: &ModKey,
        cause: &BackendError,
    ) -> Result<bool, RunFailure> {
        if self.account_confirmed(active).is_err() {
            self.store = None;
            return Err(RunFailure::AccountChanged);
        }
        let observed = match self.read_checked(target, key, active) {
            Ok(observed) => observed,
            Err(error) => {
                if self.account_confirmed(active).is_err() {
                    self.store = None;
                    return Err(RunFailure::AccountChanged);
                }
                return Err(self.fail_task(active, target, key, error));
            }
        };
        if observed.subscribed && observed.installed_bytes.is_none() {
            let state = self
                .store_ref()
                .map_err(RunFailure::Queue)?
                .queue
                .task(key)
                .map(|task| task.state)
                .ok_or_else(|| RunFailure::Queue(not_found(key)))?;
            if state == DownloadState::WaitingForSubscription {
                self.advance(active, target, key, DownloadState::WaitingDownload, 0)
                    .map_err(RunFailure::Queue)?;
            }
        }
        if observed.subscribed && observed.installed_bytes.is_some() {
            let task = self
                .store_ref()
                .map_err(RunFailure::Queue)?
                .queue
                .task(key)
                .cloned()
                .ok_or_else(|| RunFailure::Queue(not_found(key)))?;
            self.finish_installed(active, target, key, &task)
                .map_err(RunFailure::Queue)?;
            return Ok(true);
        }
        Err(self.fail_task(
            active,
            target,
            key,
            BackendError::WriteNotAcknowledged(
                format!("{}。已核对云端和本地，下载尚未完成，可以重试。", cause.message()),
            ),
        ))
    }

    fn finish_installed(
        &mut self,
        active: &str,
        target: &TargetKey,
        key: &ModKey,
        _task: &DownloadTask,
    ) -> AppResult<()> {
        let store = self
            .store
            .as_mut()
            .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "队列尚未加载"))?;
        store.ensure_account(active)?;
        let current = store.queue.task(key).ok_or_else(|| not_found(key))?.state;
        if current == DownloadState::Installed {
            return Ok(());
        }
        match current {
            DownloadState::Queued => store.queue.wait_for_subscription(key, target)?,
            _ => {}
        }
        let current = store.queue.task(key).map(|task| task.state);
        if current == Some(DownloadState::WaitingForSubscription) {
            store.queue.wait_download(key, target)?;
        }
        let current = store.queue.task(key).map(|task| task.state);
        if current == Some(DownloadState::WaitingDownload) {
            store.queue.start_download(key, target)?;
        }
        let current = store.queue.task(key).map(|task| task.state);
        if current == Some(DownloadState::Downloading) {
            store.queue.start_install(key, target)?;
        }
        store.queue.complete(key, target)?;
        self.save()
    }

    fn advance(
        &mut self,
        active: &str,
        target: &TargetKey,
        key: &ModKey,
        state: DownloadState,
        progress: u8,
    ) -> AppResult<()> {
        let store = self
            .store
            .as_mut()
            .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "队列尚未加载"))?;
        store.ensure_account(active)?;
        let same = store
            .queue
            .task(key)
            .map(|task| task.state == state && task.progress_percent == progress);
        if same == Some(true) {
            return Ok(());
        }
        match state {
            DownloadState::WaitingForSubscription => {
                store.queue.wait_for_subscription(key, target)?
            }
            DownloadState::WaitingDownload => store.queue.wait_download(key, target)?,
            DownloadState::Downloading => store.queue.start_download(key, target)?,
            DownloadState::Installing => store.queue.start_install(key, target)?,
            _ => return Err(conflict("执行器不允许直接设置该任务状态")),
        }
        self.save()
    }

    fn fail_task(
        &mut self,
        active: &str,
        target: &TargetKey,
        key: &ModKey,
        error: BackendError,
    ) -> RunFailure {
        if self.account_confirmed(active).is_err() {
            self.store = None;
            return RunFailure::AccountChanged;
        }
        let message = nonempty(error.message(), "Paradox 后端失败");
        let saved = self
            .store
            .as_mut()
            .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "队列尚未加载"))
            .and_then(|store| {
                store.ensure_account(active)?;
                store.queue.fail(key, target, &message)?;
                Ok(())
            })
            .and_then(|()| self.save());
        match saved {
            Ok(()) => RunFailure::Backend(error),
            Err(error) => RunFailure::Queue(error),
        }
    }

    fn account_confirmed(&mut self, expected: &str) -> Result<(), BackendError> {
        match self.backend.current_account() {
            Ok(Some(account)) if account == expected => Ok(()),
            Ok(_) => Err(BackendError::Unauthenticated("当前账号不是预期账号".into())),
            Err(error) => Err(BackendError::Unauthenticated(error.message)),
        }
    }

    fn read_checked(
        &mut self,
        target: &TargetKey,
        key: &ModKey,
        active: &str,
    ) -> Result<RemoteMod, BackendError> {
        let observed = self.backend.read_mod(target, key)?;
        self.account_confirmed(active)?;
        Ok(observed)
    }
}

fn conflict(message: impl Into<String>) -> AppError {
    AppError::new(ErrorKind::Conflict, message)
}

fn not_found(key: &ModKey) -> AppError {
    AppError::new(
        ErrorKind::NotFound,
        format!("下载队列中没有目标 {}/paradox", key.mod_id),
    )
}

fn not_loaded() -> AppError {
    AppError::new(ErrorKind::InvalidData, "队列尚未加载")
}

fn backend_error(error: BackendError) -> AppError {
    let kind = match &error {
        BackendError::DiskFull(_) => ErrorKind::Io,
        BackendError::Unauthenticated(_) => ErrorKind::Permission,
        BackendError::Network(_) => ErrorKind::Network,
        BackendError::Paused | BackendError::NotSubscribed(_)
        | BackendError::WriteNotAcknowledged(_)
        | BackendError::Rejected(_)
        | BackendError::VersionUnavailable(_) => ErrorKind::Conflict,
    };
    AppError::new(kind, error.message().to_string())
}

fn nonempty<'a>(message: &'a str, fallback: &'a str) -> &'a str {
    if message.trim().is_empty() {
        fallback
    } else {
        message
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paradox_mods::downloads::{
        plan_missing, MissingPlanRequest, PlaysetMember, UnsubscribePlayset,
    };
    use std::collections::{BTreeMap, HashMap, VecDeque};

    fn target() -> TargetKey {
        TargetKey::new("account-a", "cities_skylines_2", "playset-main").unwrap()
    }

    fn key(id: &str) -> ModKey {
        ModKey::paradox(id).unwrap()
    }

    #[derive(Default)]
    struct MemoryFile(Vec<u8>);

    impl QueueFile for MemoryFile {
        fn load(&mut self) -> AppResult<DownloadStore> {
            if self.0.is_empty() {
                return Err(not_found(&key("1")));
            }
            DownloadStore::load_bytes(&self.0)
        }

        fn save(&mut self, store: &mut DownloadStore) -> AppResult<()> {
            self.0 = store.save_bytes(None)?;
            Ok(())
        }
    }

    fn initial_store(members: Vec<PlaysetMember>) -> MemoryFile {
        let plan = plan_missing(&MissingPlanRequest {
            target: target(),
            members,
            dependencies: BTreeMap::new(),
            selected: None,
        })
        .unwrap();
        let mut store = DownloadStore::new(target());
        store.queue.enqueue_plan(&plan).unwrap();
        MemoryFile(store.save_bytes(None).unwrap())
    }

    fn missing(id: &str, subscribed: bool, position: usize) -> PlaysetMember {
        PlaysetMember {
            key: key(id),
            enabled: true,
            position,
            installed: false,
            subscription: if subscribed {
                SubscriptionState::Subscribed
            } else {
                SubscriptionState::NotSubscribed
            },
            version: Some("1.2".into()),
            display_name: None,
        }
    }

    #[derive(Clone, Default)]
    struct Mod {
        subscribed: bool,
        member: bool,
        bytes: Option<u64>,
    }

    #[derive(Default)]
    struct FakeBackend {
        account: Option<String>,
        playset_exists: bool,
        mods: HashMap<String, Mod>,
        playsets: Vec<UnsubscribePlayset>,
        calls: Vec<String>,
        subscribes: HashMap<String, VecDeque<Result<(), BackendError>>>,
        repairs: HashMap<String, VecDeque<Result<(), BackendError>>>,
        drives: HashMap<String, VecDeque<DriveOutcome>>,
        progress: HashMap<String, Vec<Progress>>,
        switch_account_on_second_check: bool,
        reads: usize,
        unsubscribes: u32,
        writes: u32,
        on_drive: Option<Box<dyn FnMut(&mut FakeBackend)>>,
        cloud_unsubscribe_works: bool,
        cloud_unsubscribe_removes_file: bool,
        auto_install: bool,
    }

    impl FakeBackend {
        fn new(members: &[(&str, bool, usize)], playset_exists: bool) -> Self {
            let mut backend = Self {
                account: Some("account-a".into()),
                playset_exists,
                cloud_unsubscribe_works: true,
                cloud_unsubscribe_removes_file: true,
                auto_install: true,
                ..Self::default()
            };
            for (id, subscribed, _) in members {
                backend.mods.insert(
                    (*id).into(),
                    Mod {
                        subscribed: *subscribed,
                        member: *subscribed,
                        bytes: None,
                    },
                );
            }
            backend
        }

        fn prepared(&self) -> DownloadStore {
            // The file persists the queue; this helper deliberately has no
            // side channel for status.
            DownloadStore::new(target())
        }
    }

    impl ModDownloadBackend for FakeBackend {
        fn current_account(&self) -> AppResult<Option<String>> {
            Ok(self.account.clone())
        }

        fn read_mod(&mut self, _: &TargetKey, key: &ModKey) -> Result<RemoteMod, BackendError> {
            self.reads += 1;
            if self.switch_account_on_second_check && self.reads == 2 {
                self.account = Some("account-b".into());
            }
            let observed = self
                .mods
                .get(&key.mod_id)
                .cloned()
                .ok_or_else(|| BackendError::VersionUnavailable("该版本不可用".into()))?;
            Ok(RemoteMod {
                subscribed: observed.subscribed,
                playset_member: observed.member,
                installed_bytes: observed.bytes,
            })
        }

        fn ensure_cloud_playset(&mut self, _: &TargetKey) -> Result<(), BackendError> {
            self.calls.push("ensure".into());
            if self.playset_exists {
                Ok(())
            } else {
                Err(BackendError::Rejected("播放集不存在".into()))
            }
        }

        fn subscribe(
            &mut self,
            _: &TargetKey,
            key: &ModKey,
            _: Option<&str>,
        ) -> Result<(), BackendError> {
            self.writes += 1;
            self.calls.push(format!("subscribe:{}", key.mod_id));
            let result = self
                .subscribes
                .entry(key.mod_id.clone())
                .or_default()
                .pop_front()
                .unwrap_or(Ok(()));
            if result.is_ok() {
                let observed = self.mods.get_mut(&key.mod_id).unwrap();
                observed.subscribed = true;
                observed.member = true;
            }
            result
        }

        fn repair(
            &mut self,
            _: &TargetKey,
            key: &ModKey,
            _: Option<&str>,
        ) -> Result<(), BackendError> {
            self.writes += 1;
            self.calls.push(format!("repair:{}", key.mod_id));
            self.repairs.get_mut(&key.mod_id).and_then(VecDeque::pop_front).unwrap_or(Ok(()))
        }

        fn update(
            &mut self,
            _: &TargetKey,
            key: &ModKey,
            _: Option<&str>,
        ) -> Result<(), BackendError> {
            self.writes += 1;
            self.calls.push(format!("update:{}", key.mod_id));
            Ok(())
        }

        fn unsubscribe(&mut self, _: &TargetKey, key: &ModKey) -> Result<(), BackendError> {
            self.unsubscribes += 1;
            if self.cloud_unsubscribe_works {
                self.mods.get_mut(&key.mod_id).unwrap().subscribed = false;
                self.mods.get_mut(&key.mod_id).unwrap().member = false;
                if self.cloud_unsubscribe_removes_file {
                    self.mods.get_mut(&key.mod_id).unwrap().bytes = None;
                }
            }
            Ok(())
        }

        fn playsets(&mut self, _: &str) -> Result<Vec<UnsubscribePlayset>, BackendError> {
            Ok(self.playsets.clone())
        }

        fn drive(
            &mut self,
            _: &TargetKey,
            key: &ModKey,
            report: &mut dyn FnMut(Progress),
        ) -> DriveOutcome {
            self.calls.push(format!("drive:{}", key.mod_id));
            if let Some(mut handler) = self.on_drive.take() {
                handler(self);
                self.on_drive = Some(handler);
            }
            let scripted = self
                .progress
                .get(&key.mod_id)
                .map(|values| values.iter().cloned().collect::<Vec<_>>())
                .unwrap_or_default();
            for value in scripted {
                report(value);
            }
            let outcome = self
                .drives
                .get_mut(&key.mod_id)
                .and_then(|queue| queue.pop_front())
                .unwrap_or(DriveOutcome::Complete(None));
            if self.auto_install && matches!(outcome, DriveOutcome::Complete(_)) {
                let observed = self.mods.get_mut(&key.mod_id).unwrap();
                if observed.subscribed {
                    observed.bytes = Some(1024);
                }
            }
            outcome
        }
    }

    #[test]
    fn subscribes_without_duplicating_repairs_and_confirms_by_readback() {
        let members = vec![missing("1", false, 0), missing("2", true, 1)];
        let mut backend = FakeBackend::new(&[("1", false, 0), ("2", true, 1)], true);
        backend.subscribes.insert("1".into(), [Ok(())].into());
        let mut file = initial_store(members);
        let mut runner = DownloadRunner::new(&mut backend, &mut file);
        let report = runner.run().unwrap();
        drop(runner);
        let store = file.load().unwrap();
        assert_eq!(report.installed, vec![key("1"), key("2")]);
        assert!(backend.calls.contains(&"subscribe:1".into()));
        assert!(backend.calls.contains(&"repair:2".into()));
        assert!(!backend.calls.contains(&"subscribe:2".into()));
        for id in ["1", "2"] {
            let task = store.queue.task(&key(id)).unwrap();
            assert_eq!(task.state, DownloadState::Installed);
            assert_eq!(task.progress_percent, 100);
            assert_eq!(task.attempts, 0);
            assert!(task.error.is_none());
        }
        let mut again = DownloadRunner::new(&mut backend, &mut file);
        let report = again.run().unwrap();
        assert!(report.installed.is_empty());
        assert_eq!(backend.subscribes.get("1").unwrap().len(), 0);
        assert_eq!(backend.writes, 2);
        let _ = backend.prepared();
    }

    #[test]
    fn measures_current_task_speed_and_clears_on_stage_change() {
        let control = QueueControl::default();
        let task = key("1");
        let start = Instant::now();
        assert!(control.begin(&task));
        control.update_transfer_at(&task, Some((100, 1024)), start);
        assert_eq!(control.transfer(&task).unwrap().speed_bps, None);
        control.update_transfer_at(&task, Some((600, 1024)), start + Duration::from_secs(1));
        assert_eq!(control.transfer(&task).unwrap().speed_bps, Some(500));
        assert!(control.transfer(&key("2")).is_none());
        control.update_transfer_at(&task, Some((70, 1024)), start + Duration::from_secs(2));
        assert_eq!(control.transfer(&task).unwrap().speed_bps, None);
        control.update_transfer_at(&task, None, start + Duration::from_secs(3));
        assert!(control.transfer(&task).is_none());
    }

    #[test]
    fn stop_skips_pending_items_even_if_current_work_has_already_completed() {
        let mut file = initial_store(vec![missing("1", true, 0), missing("2", true, 1), missing("3", true, 2)]);
        let mut backend = FakeBackend::new(&[("1", true, 0), ("2", true, 1), ("3", true, 2)], true);
        let control = QueueControl::default();
        assert!(control.pause(&key("1")));
        let stop = control.clone();
        backend.on_drive = Some(Box::new(move |_| {
            assert!(!stop.pause(&key("2")));
            stop.stop();
        }));
        let report = DownloadRunner::new(&mut backend, &mut file).with_control(control.clone()).run().unwrap();
        assert_eq!(report.installed, vec![key("2")]);
        assert_eq!(report.skipped, vec![key("1"), key("3")]);
        assert_eq!(file.load().unwrap().queue.task(&key("3")).unwrap().state, DownloadState::WaitingDownload);

        backend.on_drive = None;
        control.resume(Some(&[key("3")]));
        let report = DownloadRunner::new(&mut backend, &mut file).with_control(control.clone()).run().unwrap();
        assert_eq!(report.installed, vec![key("3")]);
        assert_eq!(report.skipped, vec![key("1")]);

        control.resume(None);
        let report = DownloadRunner::new(&mut backend, &mut file).with_control(control).run().unwrap();
        assert_eq!(report.installed, vec![key("1")]);
        assert!(file.load().unwrap().queue.tasks.iter().all(|task| task.state == DownloadState::Installed));
    }

    #[test]
    fn stopped_transfer_stays_pending_and_can_resume_without_resubscribing() {
        let mut file = initial_store(vec![missing("1", true, 0), missing("2", true, 1)]);
        let mut backend = FakeBackend::new(&[("1", true, 0), ("2", true, 1)], true);
        backend.repairs.insert("1".into(), [Err(BackendError::Paused)].into());
        let control = QueueControl::default();
        let stopped = DownloadRunner::new(&mut backend, &mut file)
            .with_control(control.clone()).run_selected(Some(&[key("1")])).unwrap();
        assert!(stopped.failed.is_empty());
        assert_eq!(stopped.skipped, vec![key("1")]);
        assert_eq!(file.load().unwrap().queue.task(&key("1")).unwrap().state, DownloadState::WaitingDownload);

        let resumed = DownloadRunner::new(&mut backend, &mut file)
            .with_control(control).run_selected(Some(&[key("1")])).unwrap();
        assert_eq!(resumed.installed, vec![key("1")]);
        assert!(!backend.calls.iter().any(|call| call.starts_with("subscribe:")));
        assert!(!backend.calls.contains(&"repair:2".to_owned()));
    }

    #[test]
    fn drive_progress_is_display_only_and_persists_on_each_step() {
        let members = vec![missing("1", true, 0)];
        let mut backend = FakeBackend::new(&[("1", true, 0)], true);
        backend.on_drive = Some(Box::new(|backend| {
            backend.account = None;
        }));
        let mut file = initial_store(members);
        let mut runner = DownloadRunner::new(&mut backend, &mut file);
        let report = runner.run().unwrap();
        drop(runner);
        assert!(matches!(report.failed[0].1, RunFailure::AccountChanged));
        backend.on_drive = None;
        backend.account = Some("account-a".into());
        backend.mods.get_mut("1").unwrap().subscribed = true;
        backend.drives.clear();
        let mut runner = DownloadRunner::new(&mut backend, &mut file);
        let recovery = runner.run().unwrap();
        assert!(recovery.installed.is_empty());
        assert_eq!(
            file.load()
                .unwrap()
                .queue
                .task(&key("1"))
                .unwrap()
                .progress_percent,
            100
        );
        backend.mods.get_mut("1").unwrap().bytes = None;
    }

    #[test]
    fn disk_full_network_unavailable_version_and_partial_failure_retry_only_failed() {
        let members = vec![
            missing("1", false, 0),
            missing("2", false, 1),
            missing("3", false, 2),
            missing("4", false, 3),
            missing("5", false, 4),
        ];
        let mut backend = FakeBackend::new(
            &[
                ("1", false, 0),
                ("2", false, 1),
                ("3", false, 2),
                ("4", false, 3),
                ("5", false, 4),
            ],
            true,
        );
        backend.subscribes.insert(
            "1".into(),
            [Err(BackendError::DiskFull("磁盘空间不足".into()))].into(),
        );
        backend.subscribes.insert(
            "2".into(),
            [Err(BackendError::Network("断开".into()))].into(),
        );
        backend.subscribes.insert("3".into(), [Ok(())].into());
        backend.subscribes.insert("4".into(), [Ok(())].into());
        backend.subscribes.insert(
            "5".into(),
            [Err(BackendError::VersionUnavailable("版本不可用".into()))].into(),
        );
        backend.drives.insert(
            "3".into(),
            [DriveOutcome::Failed(BackendError::Network(
                "下载中断".into(),
            ))]
            .into(),
        );
        let four = backend.mods.get_mut("4").unwrap();
        four.bytes = Some(9);
        four.subscribed = true;
        four.member = true;
        let mut file = initial_store(members);
        let mut runner = DownloadRunner::new(&mut backend, &mut file);
        let report = runner.run().unwrap();
        drop(runner);
        assert_eq!(report.installed, vec![key("4")]);
        assert_eq!(report.failed.len(), 4);
        let store = file.load().unwrap();
        assert_eq!(
            store.queue.task(&key("1")).unwrap().error.as_deref(),
            Some("磁盘空间不足")
        );
        assert_eq!(
            store.queue.task(&key("2")).unwrap().error.as_deref(),
            Some("断开")
        );
        assert_eq!(
            store.queue.task(&key("4")).unwrap().state,
            DownloadState::Installed
        );
        assert_eq!(
            store.queue.task(&key("5")).unwrap().error.as_deref(),
            Some("版本不可用")
        );

        let mut runner = DownloadRunner::new(&mut backend, &mut file);
        let retry = runner.retry_failed(Some(&[key("1"), key("3")])).unwrap();
        drop(runner);
        assert_eq!(retry.installed, vec![key("1"), key("3")]);
        assert!(retry.failed.is_empty());
        let store = file.load().unwrap();
        assert_eq!(
            store.queue.task(&key("4")).unwrap().state,
            DownloadState::Installed
        );
        assert_eq!(store.queue.task(&key("1")).unwrap().attempts, 1);
        assert_eq!(store.queue.task(&key("5")).unwrap().attempts, 1);
        assert_eq!(
            store.queue.task(&key("5")).unwrap().state,
            DownloadState::Failed
        );
        backend.subscribes.insert("5".into(), [Ok(())].into());
        let mut runner = DownloadRunner::new(&mut backend, &mut file);
        let unreadable = runner.retry_failed(Some(&[key("5")])).unwrap();
        drop(runner);
        assert_eq!(unreadable.installed, vec![key("5")]);
        backend.mods.get_mut("3").unwrap().bytes = None;
    }

    #[test]
    fn ambiguous_writes_read_both_sides_and_only_repeat_after_recheck() {
        let members = vec![missing("1", false, 0), missing("2", false, 1)];
        let mut backend = FakeBackend::new(&[("1", false, 0), ("2", false, 1)], true);
        backend.subscribes.insert(
            "1".into(),
            [Err(BackendError::WriteNotAcknowledged("连接中断".into()))].into(),
        );
        let mut file = initial_store(members);
        let mut runner = DownloadRunner::new(&mut backend, &mut file);
        let report = runner.run().unwrap();
        drop(runner);
        assert_eq!(report.installed, vec![key("2")]);
        assert_eq!(report.failed.len(), 1);
        assert_eq!(
            file.load().unwrap().queue.task(&key("1")).unwrap().state,
            DownloadState::Failed
        );
        assert_eq!(
            backend
                .calls
                .iter()
                .filter(|call| *call == "subscribe:1")
                .count(),
            1
        );
        assert!(backend.reads >= 4);
    }

    #[test]
    fn restart_reconciles_interrupted_install_without_duplicate_subscription() {
        let members = vec![missing("1", false, 0)];
        let mut backend = FakeBackend::new(&[("1", false, 0)], true);
        backend.auto_install = false;
        backend.subscribes.insert("1".into(), [Ok(())].into());
        backend.on_drive = Some(Box::new(|backend| {
            backend.account = Some("account-b".into());
        }));
        let mut file = initial_store(members);
        let mut runner = DownloadRunner::new(&mut backend, &mut file);
        let report = runner.run().unwrap();
        drop(runner);
        assert!(matches!(report.failed[0].1, RunFailure::AccountChanged));
        assert_eq!(
            file.load().unwrap().queue.task(&key("1")).unwrap().state,
            DownloadState::Interrupted
        );
        backend.on_drive = None;
        backend.account = Some("account-a".into());
        backend.progress.clear();
        backend.subscribes.insert("1".into(), [Ok(())].into());
        let edited = DownloadStore::load_bytes(&file.0).unwrap();
        assert_eq!(
            edited.queue.task(&key("1")).unwrap().state,
            DownloadState::Interrupted
        );
        // A new process sees the task as interrupted. Readback finds neither
        // cloud subscription nor file, making only Repair retryable.
        backend.account = Some("account-a".into());
        let mut runner = DownloadRunner::new(&mut backend, &mut file);
        let report = runner.run().unwrap();
        drop(runner);
        assert!(report.installed.is_empty());
        let task = file.load().unwrap().queue.task(&key("1")).cloned().unwrap();
        assert_eq!(task.state, DownloadState::Failed);
        assert_eq!(task.operation, PlanStatus::Repair);
        let backend_sub_calls = backend
            .calls
            .iter()
            .filter(|call| call.starts_with("subscribe"))
            .count();
        assert_eq!(backend_sub_calls, 1);
    }

    #[test]
    fn restart_completes_only_after_fresh_disk_and_cloud_confirmation() {
        let members = vec![missing("1", false, 0)];
        let mut backend = FakeBackend::new(&[("1", false, 0)], true);
        backend.auto_install = false;
        backend.subscribes.insert("1".into(), [Ok(())].into());
        backend.on_drive = Some(Box::new(|backend| {
            backend.account = None;
        }));
        let mut file = initial_store(members);
        let mut runner = DownloadRunner::new(&mut backend, &mut file);
        let report = runner.run().unwrap();
        drop(runner);
        assert!(matches!(report.failed[0].1, RunFailure::AccountChanged));
        backend.on_drive = None;
        backend.account = Some("account-a".into());
        backend.mods.get_mut("1").unwrap().subscribed = true;
        backend.mods.get_mut("1").unwrap().member = true;
        backend.mods.get_mut("1").unwrap().bytes = Some(42);
        let mut runner = DownloadRunner::new(&mut backend, &mut file);
        let report = runner.run().unwrap();
        drop(runner);
        assert!(report.installed.is_empty());
        assert_eq!(
            file.load().unwrap().queue.task(&key("1")).unwrap().state,
            DownloadState::Installed
        );
        let store = DownloadStore::load_bytes(&file.0).unwrap();
        assert_eq!(
            store.queue.task(&key("1")).unwrap().operation,
            PlanStatus::Repair
        );
        assert_eq!(
            backend
                .calls
                .iter()
                .filter(|call| call.starts_with("subscribe"))
                .count(),
            1
        );
    }

    #[test]
    fn wrong_account_and_missing_playset_stop_without_any_write() {
        let members = vec![missing("1", false, 0)];
        let mut backend = FakeBackend::new(&[("1", false, 0)], true);
        backend.account = Some("account-b".into());
        let mut file = initial_store(members.clone());
        let before = file.0.clone();
        assert!(DownloadRunner::new(&mut backend, &mut file).run().is_err());
        assert_eq!(backend.writes, 0);
        assert_eq!(file.0, before);
        backend.account = Some("account-a".into());
        backend.playset_exists = false;
        let mut runner = DownloadRunner::new(&mut backend, &mut file);
        let report = runner.run().unwrap();
        drop(runner);
        assert_eq!(report.failed.len(), 1);
        assert_eq!(backend.writes, 0);
        assert_eq!(
            file.load().unwrap().queue.task(&key("1")).unwrap().state,
            DownloadState::Failed
        );
    }

    #[test]
    fn unsubscribe_preview_lists_other_playsets_requires_confirmation_and_verifies_removal() {
        let members = vec![missing("1", true, 0)];
        let mut backend = FakeBackend::new(&[("1", true, 0)], true);
        let member = super::super::downloads::PlaysetMember {
            key: key("1"),
            enabled: true,
            position: 0,
            installed: true,
            subscription: SubscriptionState::Subscribed,
            version: None,
            display_name: None,
        };
        backend.playsets = vec![
            UnsubscribePlayset {
                game_id: "cities_skylines_2".into(),
                playset_id: "playset-main".into(),
                playset_name: "主".into(),
                active: true,
                members: vec![member.clone()],
            },
            UnsubscribePlayset {
                game_id: "cities_skylines_2".into(),
                playset_id: "second".into(),
                playset_name: "第二".into(),
                active: false,
                members: vec![member],
            },
        ];
        backend.mods.get_mut("1").unwrap().bytes = Some(55);
        let mut file = initial_store(members);
        let mut runner = DownloadRunner::new(&mut backend, &mut file);
        let preview = runner
            .unsubscribe(UnsubscribeRequest {
                target: &target(),
                key: &key("1"),
                exclude_playset: Some("playset-main"),
                confirmed: false,
            })
            .unwrap();
        assert_eq!(preview.preview.other_playset_count, 1);
        assert!(!preview.cloud_removed);
        assert_eq!(runner.backend.unsubscribes, 0);
        let done = runner
            .unsubscribe(UnsubscribeRequest {
                target: &target(),
                key: &key("1"),
                exclude_playset: Some("playset-main"),
                confirmed: true,
            })
            .unwrap();
        assert!(done.cloud_removed && done.files_removed && !done.needs_reconciliation);
        runner.backend.cloud_unsubscribe_removes_file = false;
        runner.backend.mods.get_mut("1").unwrap().subscribed = true;
        runner.backend.mods.get_mut("1").unwrap().member = false;
        runner.backend.mods.get_mut("1").unwrap().bytes = Some(55);
        let stuck = runner
            .unsubscribe(UnsubscribeRequest {
                target: &target(),
                key: &key("1"),
                exclude_playset: None,
                confirmed: true,
            })
            .unwrap();
        assert!(stuck.needs_reconciliation);
    }
}
