//! Unified Workshop download tracker and optional persistent daemon manager.
//!
//! Both host modes (`short_lived` local sampling and `persistent` Steamworks
//! daemon) feed the same `TrackedDownload` table on `AppView`, so the Workshop
//! detail sidebar, Workshop tiles, and Mod library always display consistent
//! progress bars and automatically rescan when a download completes.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use parking_lot::Mutex;

use crate::contracts::{AppError, WorkshopItem};
use crate::settings::WorkshopHostMode;
use crate::ui::shared::{pick, Tone};
use crate::ui::shell::AppView;
use crate::workshop::local_progress::{self, LocalDownloadSample};
use crate::workshop::subscription::{self, DaemonHandle, DownloadProgress, SubscriptionState};

const LOCAL_POLL_INTERVAL: Duration = Duration::from_millis(1500);
const DAEMON_POLL_INTERVAL: Duration = Duration::from_millis(1000);

/// Source supplying the current download progress reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProgressSource {
    /// Pure local filesystem sampling (`workshop/downloads` + ACF).
    Local,
    /// Live `ISteamUGC::GetItemDownloadInfo` from the persistent daemon.
    SteamDaemon,
}

/// One Workshop item currently being downloaded or queued in Steam.
#[derive(Clone, Debug)]
pub(crate) struct TrackedDownload {
    pub(crate) game_id: String,
    pub(crate) app_id: u32,
    pub(crate) item_id: u64,
    pub(crate) title: String,
    #[allow(dead_code)]
    pub(crate) preview_path: Option<PathBuf>,
    pub(crate) expected_total: Option<u64>,
    pub(crate) state: SubscriptionState,
    pub(crate) download: Option<DownloadProgress>,
    pub(crate) speed_bps: Option<u64>,
    pub(crate) last_bytes: u64,
    pub(crate) last_sample_at: Instant,
    pub(crate) source: ProgressSource,
    pub(crate) last_error: Option<String>,
}

impl TrackedDownload {
    pub(crate) fn percent(&self) -> Option<f32> {
        self.download
            .and_then(|d| d.fraction())
            .map(|f| (f * 100.0).clamp(0.0, 100.0))
    }

    pub(crate) fn progress_summary(&self, lang: crate::ui::shared::Lang) -> String {
        let mut parts = Vec::new();
        match self.download {
            Some(d) if d.bytes_total > 0 => {
                let prefix = if self.source == ProgressSource::Local {
                    "≈ "
                } else {
                    ""
                };
                parts.push(format!(
                    "{prefix}{} / {}",
                    format_bytes(d.bytes_downloaded),
                    format_bytes(d.bytes_total)
                ));
                if let Some(pct) = d.fraction() {
                    parts.push(format!("{}%", (pct * 100.0).round() as u32));
                }
            }
            Some(d) if d.bytes_downloaded > 0 => {
                parts.push(format!(
                    "{} {}",
                    pick(lang, "已下载", "Downloaded"),
                    format_bytes(d.bytes_downloaded)
                ));
            }
            _ => {
                if self.state.downloading {
                    parts.push(pick(lang, "正在下载…", "Downloading…").to_string());
                } else {
                    parts.push(pick(lang, "等待 Steam 开始下载…", "Waiting for Steam…").to_string());
                }
            }
        }
        if let Some(speed) = self.speed_bps.filter(|s| *s > 0) {
            parts.push(format_speed(speed));
        }
        let source_tag = match self.source {
            ProgressSource::Local => pick(lang, "本地估算", "Local estimate"),
            ProgressSource::SteamDaemon => pick(lang, "Steam 实时", "Steam live"),
        };
        parts.push(source_tag.to_string());
        parts.join(" · ")
    }
}

/// Shared state for tracked downloads and optional persistent Steam daemons.
pub(crate) struct WorkshopDownloadsState {
    pub(crate) items: BTreeMap<(u32, u64), TrackedDownload>,
    pub(crate) history: BTreeMap<(u32, u64), TrackedDownload>,
    pub(crate) daemons: Arc<Mutex<HashMap<u32, DaemonHandle>>>,
    pub(crate) active_daemon_apps: Vec<u32>,
    pub(crate) polling: bool,
    pub(crate) poll_epoch: u64,
}

impl WorkshopDownloadsState {
    pub(crate) fn new(root: &std::path::Path) -> Self {
        let saved: Vec<SavedDownload> = std::fs::read(root.join("steam-workshop-downloads.json"))
            .ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        let mut items = BTreeMap::new();
        let mut history = BTreeMap::new();
        for item in saved {
            let table = if item.completed { &mut history } else { &mut items };
            table.insert((item.app_id, item.item_id), item.into_tracked());
        }
        Self {
            items,
            history,
            daemons: Arc::new(Mutex::new(HashMap::new())),
            active_daemon_apps: Vec::new(),
            polling: false,
            poll_epoch: 0,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedDownload {
    game_id: String,
    app_id: u32,
    item_id: u64,
    title: String,
    expected_total: Option<u64>,
    completed: bool,
}

impl SavedDownload {
    fn into_tracked(self) -> TrackedDownload {
        TrackedDownload {
            game_id: self.game_id, app_id: self.app_id, item_id: self.item_id, title: self.title,
            preview_path: None, expected_total: self.expected_total,
            state: SubscriptionState::from_bits(if self.completed { 5 } else { 1 }),
            download: None, speed_bps: None, last_bytes: 0, last_sample_at: Instant::now(),
            source: ProgressSource::Local, last_error: None,
        }
    }
}

impl Drop for WorkshopDownloadsState {
    fn drop(&mut self) {
        // Dropping every `DaemonHandle` sends `shutdown` and waits briefly so
        // no orphan child can keep marking a game as running in Steam.
        let mut guard = self.daemons.lock();
        guard.clear();
    }
}

/// Compute bytes-per-second without underflowing if Steam retries or shrinks a file.
pub(crate) fn compute_speed(
    prev_bytes: u64,
    prev_at: Instant,
    next_bytes: u64,
    next_at: Instant,
) -> Option<u64> {
    let dt = next_at.checked_duration_since(prev_at)?;
    let secs = dt.as_secs_f64();
    if secs < 0.25 || next_bytes <= prev_bytes {
        return None;
    }
    Some(((next_bytes - prev_bytes) as f64 / secs).round() as u64)
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub(crate) fn format_speed(bps: u64) -> String {
    format!("{}/s", format_bytes(bps))
}

#[derive(Debug)]
enum PollItemOutcome {
    Running {
        state: SubscriptionState,
        download: Option<DownloadProgress>,
        source: ProgressSource,
    },
    Completed {
        state: SubscriptionState,
    },
    Unsubscribed {
        state: SubscriptionState,
    },
    Error {
        message: String,
        daemon_died: bool,
    },
}

fn ensure_daemon(
    daemons: &Arc<Mutex<HashMap<u32, DaemonHandle>>>,
    app_id: u32,
) -> Result<(), AppError> {
    let mut guard = daemons.lock();
    let need_spawn = match guard.get_mut(&app_id) {
        Some(handle) => !handle.is_alive(),
        None => true,
    };
    if need_spawn {
        guard.remove(&app_id);
        let handle = DaemonHandle::spawn(app_id)?;
        guard.insert(app_id, handle);
    }
    Ok(())
}

impl AppView {
    pub(crate) fn workshop_host_mode(&self) -> WorkshopHostMode {
        WorkshopHostMode::parse(&self.settings.workshop_host_mode)
    }

    pub(crate) fn active_workshop_daemon_apps(&self) -> Vec<u32> {
        self.workshop_downloads.active_daemon_apps.clone()
    }

    pub(crate) fn tracked_workshop_download(
        &self,
        app_id: u32,
        item_id: u64,
    ) -> Option<&TrackedDownload> {
        self.workshop_downloads.items.get(&(app_id, item_id))
    }

    pub(crate) fn tracked_downloads_for_game(&self, game_id: &str) -> Vec<&TrackedDownload> {
        self.workshop_downloads
            .items
            .values()
            .filter(|entry| entry.game_id == game_id)
            .collect()
    }

    /// Stop all persistent Workshop daemon processes immediately.
    pub(crate) fn stop_workshop_daemons(&mut self, cx: &mut Context<Self>) {
        let daemons = Arc::clone(&self.workshop_downloads.daemons);
        self.workshop_downloads.active_daemon_apps.clear();
        for entry in self.workshop_downloads.items.values_mut() {
            if entry.source == ProgressSource::SteamDaemon {
                entry.source = ProgressSource::Local;
            }
        }
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .spawn(async move {
                    let mut guard = daemons.lock();
                    guard.clear();
                })
                .await;
        })
        .detach();
        cx.notify();
    }

    fn persist_workshop_downloads(&self) {
        let snapshot = self.workshop_downloads.items.values().map(|item| (item, false))
            .chain(self.workshop_downloads.history.values().map(|item| (item, true)))
            .map(|(item, completed)| SavedDownload {
                game_id: item.game_id.clone(), app_id: item.app_id, item_id: item.item_id,
                title: item.title.clone(), expected_total: item.expected_total, completed,
            }).collect::<Vec<_>>();
        if let Ok(bytes) = serde_json::to_vec(&snapshot) {
            if let Err(error) = crate::settings::atomic_write(&self.data_root.join("steam-workshop-downloads.json"), &bytes) {
                eprintln!("Steam download history: {error}");
            }
        }
    }

    pub(crate) fn track_workshop_download(
        &mut self,
        game_id: String,
        item: &WorkshopItem,
        state: SubscriptionState,
        expected_total: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let Ok(item_id) = item.id.parse::<u64>() else {
            return;
        };
        if !state.subscribed || (state.installed && !state.downloading && !state.download_pending && !state.needs_update) {
            self.workshop_downloads.items.remove(&(item.app_id, item_id));
            return;
        }
        let source = match self.workshop_host_mode() {
            WorkshopHostMode::ShortLived => ProgressSource::Local,
            WorkshopHostMode::Persistent => ProgressSource::SteamDaemon,
        };
        let title = if item.title.trim().is_empty() {
            item.id.clone()
        } else {
            item.title.clone()
        };
        self.workshop_downloads.history.remove(&(item.app_id, item_id));
        self.workshop_downloads.items.insert(
            (item.app_id, item_id),
            TrackedDownload {
                game_id,
                app_id: item.app_id,
                item_id,
                title,
                preview_path: item.preview_path.clone(),
                expected_total,
                state,
                download: None,
                speed_bps: None,
                last_bytes: 0,
                last_sample_at: Instant::now(),
                source,
                last_error: None,
            },
        );
        self.persist_workshop_downloads();
        self.ensure_workshop_download_poller(cx);
        cx.notify();
    }

    pub(crate) fn untrack_workshop_download(&mut self, app_id: u32, item_id: u64) {
        self.workshop_downloads.items.remove(&(app_id, item_id));
        self.persist_workshop_downloads();
    }

    pub(crate) fn execute_workshop_subscription_change(
        &mut self,
        app_id: u32,
        item_id: u64,
        subscribe: bool,
        callback: impl FnOnce(&mut AppView, Result<SubscriptionState, AppError>, &mut Context<AppView>)
            + 'static,
        cx: &mut Context<Self>,
    ) {
        let mode = self.workshop_host_mode();
        let daemons = Arc::clone(&self.workshop_downloads.daemons);
        let cache = self.data_root.join("workshop-cache");
        cx.spawn(async move |view, cx| {
            let (result, daemon_apps) = cx
                .background_executor()
                .spawn(async move {
                    let result = match mode {
                        WorkshopHostMode::ShortLived => {
                            if subscribe {
                                subscription::subscribe(app_id, item_id)
                            } else {
                                subscription::unsubscribe(app_id, item_id)
                            }
                        }
                        WorkshopHostMode::Persistent => {
                            let res = ensure_daemon(&daemons, app_id).and_then(|()| {
                                let mut guard = daemons.lock();
                                let handle = guard.get_mut(&app_id).ok_or_else(|| {
                                    AppError::new(
                                        crate::contracts::ErrorKind::Io,
                                        "Steam Workshop daemon unavailable",
                                    )
                                })?;
                                let status = if subscribe {
                                    handle.subscribe(item_id)?
                                } else {
                                    handle.unsubscribe(item_id)?
                                };
                                Ok(status.state)
                            });
                            if res.is_err() {
                                let mut guard = daemons.lock();
                                if let Some(handle) = guard.get_mut(&app_id) {
                                    if !handle.is_alive() {
                                        guard.remove(&app_id);
                                    }
                                }
                            }
                            res
                        }
                    };
                    if let Ok(state) = &result {
                        subscription::remember_state(&cache, app_id, item_id, *state);
                    }
                    let apps = {
                        let guard = daemons.lock();
                        let mut list: Vec<u32> = guard.keys().copied().collect();
                        list.sort_unstable();
                        list
                    };
                    (result, apps)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.workshop_downloads.active_daemon_apps = daemon_apps;
                callback(this, result, cx);
            });
        })
        .detach();
    }

    pub(crate) fn ensure_workshop_download_poller(&mut self, cx: &mut Context<Self>) {
        if self.workshop_downloads.polling || self.workshop_downloads.items.is_empty() {
            return;
        }
        self.workshop_downloads.polling = true;
        self.workshop_downloads.poll_epoch = self.workshop_downloads.poll_epoch.wrapping_add(1);
        let epoch = self.workshop_downloads.poll_epoch;
        let daemons = Arc::clone(&self.workshop_downloads.daemons);
        let cache = self.data_root.join("workshop-cache");

        cx.spawn(async move |view, cx| {
            loop {
                let snapshot = view.update(cx, |this, _| {
                    if this.workshop_downloads.poll_epoch != epoch
                        || this.workshop_downloads.items.is_empty()
                    {
                        this.workshop_downloads.polling = false;
                        return None;
                    }
                    let mode = this.workshop_host_mode();
                    let batch: Vec<(u32, u64, Option<u64>)> = this
                        .workshop_downloads
                        .items
                        .values()
                        .map(|entry| (entry.app_id, entry.item_id, entry.expected_total))
                        .collect();
                    Some((mode, batch))
                });
                let Some(Some((mode, batch))) = snapshot.ok() else {
                    break;
                };
                let base_interval = match mode {
                    WorkshopHostMode::ShortLived => LOCAL_POLL_INTERVAL,
                    WorkshopHostMode::Persistent => DAEMON_POLL_INTERVAL,
                };
                let interval = crate::settings::current_performance()
                    .poll_interval_for(base_interval, true, false);
                cx.background_executor().timer(interval).await;

                let daemons_bg = Arc::clone(&daemons);
                let cache_bg = cache.clone();
                let (outcomes, daemon_apps) = cx
                    .background_executor()
                    .spawn(async move {
                        let mut results: HashMap<(u32, u64), PollItemOutcome> = HashMap::new();
                        match mode {
                            WorkshopHostMode::ShortLived => {
                                let libraries = crate::games::steam_libraries();
                                for (app_id, item_id, expected_total) in batch {
                                    let sample = local_progress::sample_local_download(
                                        &libraries,
                                        app_id,
                                        item_id,
                                        expected_total,
                                    );
                                    let outcome = match sample {
                                        LocalDownloadSample::Installed { .. } => {
                                            let state = SubscriptionState {
                                                subscribed: true,
                                                installed: true,
                                                needs_update: false,
                                                downloading: false,
                                                download_pending: false,
                                                disabled_locally: false,
                                            };
                                            subscription::remember_state(
                                                &cache_bg, app_id, item_id, state,
                                            );
                                            PollItemOutcome::Completed { state }
                                        }
                                        LocalDownloadSample::Downloading {
                                            bytes_downloaded,
                                            bytes_total,
                                        } => PollItemOutcome::Running {
                                            state: SubscriptionState {
                                                subscribed: true,
                                                installed: false,
                                                needs_update: false,
                                                downloading: true,
                                                download_pending: false,
                                                disabled_locally: false,
                                            },
                                            download: Some(DownloadProgress {
                                                bytes_downloaded,
                                                bytes_total,
                                            }),
                                            source: ProgressSource::Local,
                                        },
                                        LocalDownloadSample::Pending { bytes_total } => {
                                            PollItemOutcome::Running {
                                                state: SubscriptionState {
                                                    subscribed: true,
                                                    installed: false,
                                                    needs_update: false,
                                                    downloading: false,
                                                    download_pending: true,
                                                    disabled_locally: false,
                                                },
                                                download: (bytes_total > 0).then_some(
                                                    DownloadProgress {
                                                        bytes_downloaded: 0,
                                                        bytes_total,
                                                    },
                                                ),
                                                source: ProgressSource::Local,
                                            }
                                        }
                                    };
                                    results.insert((app_id, item_id), outcome);
                                }
                            }
                            WorkshopHostMode::Persistent => {
                                let mut by_app: BTreeMap<u32, Vec<u64>> = BTreeMap::new();
                                for (app_id, item_id, _) in batch {
                                    by_app.entry(app_id).or_default().push(item_id);
                                }
                                for (app_id, ids) in by_app {
                                    let res = ensure_daemon(&daemons_bg, app_id).and_then(|()| {
                                        let mut guard = daemons_bg.lock();
                                        let handle = guard.get_mut(&app_id).ok_or_else(|| {
                                            AppError::new(
                                                crate::contracts::ErrorKind::Io,
                                                "Steam Workshop daemon unavailable",
                                            )
                                        })?;
                                        handle.progress(&ids)
                                    });
                                    match res {
                                        Ok(items) => {
                                            for status in items {
                                                let outcome = if !status.state.subscribed {
                                                    subscription::remember_state(
                                                        &cache_bg,
                                                        app_id,
                                                        status.item_id,
                                                        status.state,
                                                    );
                                                    PollItemOutcome::Unsubscribed {
                                                        state: status.state,
                                                    }
                                                } else if status.state.installed
                                                    && !status.state.downloading
                                                    && !status.state.download_pending
                                                    && !status.state.needs_update
                                                {
                                                    subscription::remember_state(
                                                        &cache_bg,
                                                        app_id,
                                                        status.item_id,
                                                        status.state,
                                                    );
                                                    PollItemOutcome::Completed {
                                                        state: status.state,
                                                    }
                                                } else {
                                                    PollItemOutcome::Running {
                                                        state: status.state,
                                                        download: status.download,
                                                        source: ProgressSource::SteamDaemon,
                                                    }
                                                };
                                                results.insert((app_id, status.item_id), outcome);
                                            }
                                        }
                                        Err(err) => {
                                            let mut guard = daemons_bg.lock();
                                            let died = guard
                                                .get_mut(&app_id)
                                                .is_some_and(|h| !h.is_alive())
                                                || !guard.contains_key(&app_id);
                                            if died {
                                                guard.remove(&app_id);
                                            }
                                            let message = err.to_string();
                                            for item_id in ids {
                                                results.insert(
                                                    (app_id, item_id),
                                                    PollItemOutcome::Error {
                                                        message: message.clone(),
                                                        daemon_died: died,
                                                    },
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        let apps = {
                            let guard = daemons_bg.lock();
                            let mut list: Vec<u32> = guard.keys().copied().collect();
                            list.sort_unstable();
                            list
                        };
                        (results, apps)
                    })
                    .await;

                let keep_going = view.update(cx, |this, cx| {
                    this.workshop_downloads.active_daemon_apps = daemon_apps;
                    let now = Instant::now();
                    let mut completed_titles = Vec::new();
                    let mut any_finished = false;
                    let mut stop_for_daemon_error = false;

                    for ((app_id, item_id), outcome) in outcomes {
                        match outcome {
                            PollItemOutcome::Running {
                                state,
                                download,
                                source,
                            } => {
                                if let Some(entry) =
                                    this.workshop_downloads.items.get_mut(&(app_id, item_id))
                                {
                                    let next_bytes =
                                        download.map_or(entry.last_bytes, |d| d.bytes_downloaded);
                                    if let Some(speed) = compute_speed(
                                        entry.last_bytes,
                                        entry.last_sample_at,
                                        next_bytes,
                                        now,
                                    ) {
                                        entry.speed_bps = Some(speed);
                                    } else if next_bytes != entry.last_bytes {
                                        entry.speed_bps = None;
                                    }
                                    entry.last_bytes = next_bytes;
                                    entry.last_sample_at = now;
                                    entry.state = state;
                                    entry.download = download;
                                    entry.source = source;
                                    entry.last_error = None;
                                }
                                this.workshop_ui
                                    .apply_account_state(app_id, item_id, state);
                            }
                            PollItemOutcome::Completed { state } => {
                                if let Some(mut entry) =
                                    this.workshop_downloads.items.remove(&(app_id, item_id))
                                {
                                    completed_titles.push(entry.title.clone());
                                    entry.state = state;
                                    entry.last_error = None;
                                    this.workshop_downloads.history.insert((app_id, item_id), entry);
                                }
                                this.workshop_ui
                                    .apply_account_state(app_id, item_id, state);
                                any_finished = true;
                            }
                            PollItemOutcome::Unsubscribed { state } => {
                                this.workshop_downloads.items.remove(&(app_id, item_id));
                                this.workshop_ui
                                    .apply_account_state(app_id, item_id, state);
                                any_finished = true;
                            }
                            PollItemOutcome::Error {
                                message,
                                daemon_died,
                            } => {
                                if let Some(entry) =
                                    this.workshop_downloads.items.get_mut(&(app_id, item_id))
                                {
                                    entry.last_error = Some(message);
                                }
                                if daemon_died {
                                    stop_for_daemon_error = true;
                                }
                            }
                        }
                    }

                    if any_finished {
                        this.persist_workshop_downloads();
                        this.start_load_active(cx);
                    }
                    if !completed_titles.is_empty() {
                        let msg = if completed_titles.len() == 1 {
                            format!(
                                "{}: {}",
                                pick(this.lang, "已下载完成", "Download complete"),
                                completed_titles[0]
                            )
                        } else {
                            format!(
                                "{} {} {}",
                                pick(this.lang, "已完成", "Completed"),
                                completed_titles.len(),
                                pick(this.lang, "个工坊订阅下载", "Workshop downloads")
                            )
                        };
                        this.notify_toast(msg, Tone::Green, cx);
                    }
                    let should_continue = !stop_for_daemon_error
                        && !this.workshop_downloads.items.is_empty()
                        && this.workshop_downloads.poll_epoch == epoch;
                    if !should_continue {
                        this.workshop_downloads.polling = false;
                    }
                    cx.notify();
                    should_continue
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{compute_speed, format_bytes};
    use std::time::{Duration, Instant};

    #[test]
    fn speed_handles_normal_growth_and_ignores_retries() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(2);
        assert_eq!(compute_speed(100, t0, 2100, t1), Some(1000));
        // Smaller byte count after a retry never underflows.
        assert_eq!(compute_speed(2000, t0, 100, t1), None);
        // Very short interval is skipped.
        assert_eq!(compute_speed(0, t0, 1000, t0 + Duration::from_millis(50)), None);
    }

    #[test]
    fn byte_formatting_scales_cleanly() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    }
}
