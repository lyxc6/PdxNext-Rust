use super::prelude::*;
use super::model::*;

impl AppView {
    /// Called by the shell once a diagnostics snapshot is available.
    pub(crate) fn sync_diagnostic_log(&mut self, cx: &mut Context<Self>) {
        self.persist_diagnostics_summary(cx);
        let Some(diagnostics) = self.diagnostics.as_ref() else {
            return;
        };
        let count = diagnostics.logs.len();
        if count == 0 {
            self.diagnostics_view.selected_log = None;
            self.diagnostics_view.tail = None;
            self.diagnostics_view.rebuild_rows();
            return;
        }
        let index = self
            .diagnostics_view
            .selected_log
            .unwrap_or(0)
            .min(count - 1);
        let changed = self.diagnostics_view.selected_log != Some(index);
        self.diagnostics_view.selected_log = Some(index);
        if changed {
            self.diagnostics_view.tail = None;
            self.diagnostics_view.rebuild_rows();
        }
        if self.route != Route::Diagnostics || self.diagnostics_tab != DiagnosticsTab::Logs {
            return;
        }
        // A selection change invalidates the in-flight read; for the same file
        // a background refresh only queues another read when none is running.
        if changed || !self.diagnostics_view.tail_loading {
            self.load_diagnostic_log(cx);
        }
    }

    pub(super) fn selected_log_path(&self) -> Option<PathBuf> {
        let diagnostics = self.diagnostics.as_ref()?;
        let index = self.diagnostics_view.selected_log?;
        diagnostics.logs.get(index).map(|log| log.path.clone())
    }

    /// Error count of the log file selected in the log view.
    pub(super) fn selected_log_errors(&self) -> u32 {
        let Some(index) = self.diagnostics_view.selected_log else {
            return 0;
        };
        self.diagnostics
            .as_ref()
            .and_then(|diag| diag.logs.get(index))
            .map(|log| log.summary.errors as u32)
            .unwrap_or_default()
    }

    pub(super) fn load_diagnostic_log(&mut self, cx: &mut Context<Self>) {
        self.read_diagnostic_log(false, cx);
    }

    /// Reads the selected log; `force` ignores the last stamp so an unchanged
    /// file is read once more.
    pub(super) fn read_diagnostic_log(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(path) = self.selected_log_path() else {
            return;
        };
        let secrets = crate::diagnostics::log_secrets(&self.settings);
        let previous = if force {
            None
        } else {
            self.diagnostics_view
                .tail
                .as_ref()
                .filter(|_| self.diagnostics_view.tail_error.is_none())
                .map(|tail| tail.stamp)
        };
        let generation = self.diagnostics_view.lifecycle;
        self.diagnostics_view.tail_loading = true;
        let task = cx.spawn(async move |view, cx| {
            let read_path = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let _task = perf::background_task();
                    crate::diagnostics::viewer::read_view_tail(&read_path, &secrets, previous)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                let ui = &mut this.diagnostics_view;
                if ui.lifecycle != generation {
                    return;
                }
                ui.tail_loading = false;
                match result {
                    Ok(Some(tail)) => {
                        ui.tail = Some(Arc::new(tail));
                        ui.tail_error = None;
                        ui.rebuild_rows();
                    }
                    Ok(None) => {}
                    Err(error) => ui.tail_error = Some(error.to_string()),
                }
                cx.notify();
            });
        });
        self.diagnostics_view.load_task = Some(task);
    }

    pub(super) fn start_process_sampling(&mut self, cx: &mut Context<Self>) {
        if self.spawn_process_sampler(cx) {
            cx.notify();
        }
    }

    /// Spawns the per-second sampler; returns whether one was started.
    ///
    /// Machine counters and the followed process are read in the same
    /// background tick. The process handle API is bounded and the PDH query
    /// is primed once, so no blocking work happens on the UI thread.
    pub(super) fn spawn_process_sampler(&mut self, cx: &mut Context<Self>) -> bool {
        if self.diagnostics_view.process_task.is_some() {
            return false;
        }
        if self.diagnostics_view.monitor_paused {
            return false;
        }
        let target = self.monitor_process_target();
        let lifecycle = self.diagnostics_view.lifecycle;
        let task = cx.spawn(async move |view, cx| {
            let executor = cx.background_executor().clone();
            let first_target = target.clone();
            // Constructing the PDH query can touch the counter registry, and
            // enumerating a game executable touches process snapshots. Both
            // happen on the background executor; the UI thread never samples.
            let mut state = cx
                .background_executor()
                .spawn(async move {
                    let _task = perf::background_task();
                    let monitor = first_target.map(ProcessMonitor::new);
                    let system = SystemMonitor::new();
                    (monitor, system)
                })
                .await;
            loop {
                let (mut monitors, mut sys) = state;
                let target = target.clone();
                let tick = cx
                    .background_executor()
                    .spawn(async move {
                        let _task = perf::background_task();
                        let sample = monitors.as_mut().map(ProcessMonitor::sample);
                        let cpu = monitors.as_ref().and_then(ProcessMonitor::cpu_percent);
                        let disk = monitors.as_ref().and_then(ProcessMonitor::disk_rates);
                        let process_generation = monitors
                            .as_ref()
                            .map(ProcessMonitor::generation)
                            .unwrap_or(0);
                        let system_sample = sys.sample();
                        let pid = monitors.as_ref().and_then(ProcessMonitor::process_id);
                        let process_gpu = match monitors.as_ref() {
                            Some(_) => pid
                                .map(|pid| sys.gpu_for_process(pid))
                                .unwrap_or((
                                    None,
                                    Some(crate::diagnostics::system::MetricGap::TargetNotRunning),
                                )),
                            None => (None, Some(Self::target_gap(target.as_ref()))),
                        };
                        (
                            sample,
                            cpu,
                            disk,
                            process_generation,
                            system_sample,
                            process_gpu,
                            pid,
                            monitors,
                            sys,
                        )
                    })
                    .await;
                // Bind the next tick's samplers outside the UI update.
                let (
                    sample,
                    cpu,
                    disk,
                    process_generation,
                    system_sample,
                    process_gpu,
                    pid,
                    next_monitors,
                    next_system,
                ) = tick;
                state = (next_monitors, next_system);
                let active = view
                    .update(cx, |this, cx| {
                        let current = this.route == Route::Diagnostics
                            && this.diagnostics_tab == DiagnosticsTab::Performance
                            && this.diagnostics_view.lifecycle == lifecycle
                            && !this.diagnostics_view.monitor_paused;
                        if current {
                            if process_generation
                                != this.diagnostics_view.monitor_generation
                            {
                                // The followed process appeared, exited or was
                                // replaced; the old line belongs to another
                                // incarnation.
                                this.diagnostics_view.drop_process_series();
                                this.diagnostics_view.monitor_generation = process_generation;
                            }
                            this.diagnostics_view.sample = sample;
                            this.diagnostics_view.cpu_percent = cpu;
                            this.diagnostics_view.disk_rates = disk;
                            this.diagnostics_view.monitor_pid = pid;
                            this.diagnostics_view.push_sample(
                                system_sample,
                                sample,
                                cpu,
                                disk,
                                process_gpu.0,
                                process_gpu.1,
                            );
                            cx.notify();
                        }
                        current
                    })
                    .unwrap_or(false);
                if !active {
                    break;
                }
                let wait = crate::settings::current_performance()
                    .poll_interval_for(SAMPLE_INTERVAL, true, false);
                executor.timer(wait).await;
            }
        });
        self.diagnostics_view.process_task = Some(task);
        true
    }

    /// Why a process tile has no reading when no process monitor exists.
    fn target_gap(target: Option<&ProcessTarget>) -> MetricGap {
        match target {
            Some(ProcessTarget::Game(_)) | None => MetricGap::TargetNotRunning,
            Some(ProcessTarget::Launcher) => MetricGap::CounterUnavailable,
        }
    }

    /// The process the monitor follows. A game target without an installed
    /// game resolves to nothing so launcher numbers are never shown as game
    /// numbers.
    pub(super) fn monitor_process_target(&self) -> Option<ProcessTarget> {
        match self.diagnostics_view.monitor_target {
            // The machine scope still follows the launcher's own row so the
            // process section below the tiles has real numbers.
            MonitorTarget::Machine | MonitorTarget::Launcher => Some(ProcessTarget::Launcher),
            MonitorTarget::Game => self
                .active_game()
                .map(|game| ProcessTarget::Game(game.exe_path)),
        }
    }

    pub(super) fn start_log_follow(&mut self, cx: &mut Context<Self>) {
        if self.spawn_log_follow(cx) {
            cx.notify();
        }
    }

    /// Spawns the tail follower; returns whether one was started.
    pub(super) fn spawn_log_follow(&mut self, cx: &mut Context<Self>) -> bool {
        if self.diagnostics_view.follow_task.is_some() {
            return false;
        }
        let generation = self.diagnostics_view.lifecycle;
        let task = cx.spawn(async move |view, cx| {
            let executor = cx.background_executor().clone();
            loop {
                let wait = crate::settings::current_performance()
                    .poll_interval_for(FOLLOW_INTERVAL, true, false);
                executor.timer(wait).await;
                let active = view
                    .update(cx, |this, cx| {
                        if this.route != Route::Diagnostics
                            || this.diagnostics_tab != DiagnosticsTab::Logs
                            || this.diagnostics_view.lifecycle != generation
                            || !this.diagnostics_view.follow
                        {
                            return false;
                        }
                        // A read is still in flight; try again on the next tick
                        // instead of cancelling it with a replacement.
                        if this.diagnostics_view.tail_loading {
                            return true;
                        }
                        this.load_diagnostic_log(cx);
                        true
                    })
                    .unwrap_or(false);
                if !active {
                    break;
                }
            }
        });
        self.diagnostics_view.follow_task = Some(task);
        true
    }

    pub(super) fn select_diagnostic_log(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(count) = self.diagnostics.as_ref().map(|value| value.logs.len()) else {
            return;
        };
        if index >= count {
            return;
        }
        let changed = self.diagnostics_view.selected_log != Some(index);
        self.diagnostics_view.selected_log = Some(index);
        if changed {
            self.diagnostics_view.tail = None;
            self.diagnostics_view.tail_error = None;
            self.diagnostics_view.rebuild_rows();
        }
        self.load_diagnostic_log(cx);
        cx.notify();
    }

    pub(super) fn probe_diagnostics_network(&mut self, cx: &mut Context<Self>) {
        if self.diagnostics_view.network_probing {
            return;
        }
        let settings = self.settings.clone();
        let generation = self.diagnostics_view.lifecycle;
        self.diagnostics_view.network_probing = true;
        self.diagnostics_view.operation_error = None;
        let task = cx.spawn(async move |view, cx| {
            let probe = cx
                .background_executor()
                .spawn(async move {
                    let _task = perf::background_task();
                    crate::diagnostics::runtime::probe_network(&settings)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.diagnostics_view.lifecycle != generation {
                    return;
                }
                this.diagnostics_view.network_probing = false;
                this.diagnostics_view.network_probe = Some(probe);
                cx.notify();
            });
        });
        self.diagnostics_view.network_task = Some(task);
        cx.notify();
    }

    pub(super) fn confirm_clear_cache(&mut self, name: String, cx: &mut Context<Self>) {
        if self.diagnostics_view.cache_busy.is_some() {
            return;
        }
        let data_root = self.data_root.clone();
        let generation = self.diagnostics_view.lifecycle;
        self.diagnostics_view.cache_busy = Some(name.clone());
        self.diagnostics_view.pending_clear = None;
        self.diagnostics_view.operation_error = None;
        let task = cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let _task = perf::background_task();
                    crate::diagnostics::runtime::clear_cache(&data_root, &name)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.diagnostics_view.lifecycle != generation {
                    return;
                }
                this.diagnostics_view.cache_busy = None;
                match result {
                    Ok(()) => this.refresh_diagnostics(cx),
                    Err(error) => {
                        this.diagnostics_view.operation_error = Some(error.to_string());
                        cx.notify();
                    }
                }
            });
        });
        self.diagnostics_view.cache_task = Some(task);
        cx.notify();
    }

    /// Attaches the unified store and loads its diagnostics summary in the
    /// background. The shell calls this once it owns a store handle.
    #[allow(dead_code)]
    pub(crate) fn attach_diagnostics_store(
        &mut self,
        store: crate::store::Store,
        cx: &mut Context<Self>,
    ) {
        self.diagnostics_view.store = Some(store);
        self.load_diagnostics_summary(cx);
    }

    /// Reads the stored summary and image-cache totals off the UI thread.
    pub(super) fn load_diagnostics_summary(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.diagnostics_view.store.clone() else {
            return;
        };
        let generation = self.diagnostics_view.lifecycle;
        let task = cx.spawn(async move |view, cx| {
            let (summary, image_cache) = cx
                .background_executor()
                .spawn(async move {
                    let _task = perf::background_task();
                    let _timer = PhaseTimer::start(TimingPhase::Sqlite);
                    (
                        DiagnosticsSummary::load(&store).ok().flatten(),
                        crate::diagnostics::summary::image_cache_usage(&store).ok(),
                    )
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.diagnostics_view.lifecycle != generation {
                    return;
                }
                this.diagnostics_view.stored_summary = summary;
                this.diagnostics_view.image_cache = image_cache;
                cx.notify();
            });
        });
        self.diagnostics_view.summary_load = Some(task);
    }

    /// Writes the current scan summary to the store on a background thread.
    pub(super) fn persist_diagnostics_summary(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.diagnostics_view.store.clone() else {
            return;
        };
        let Some(report) = self.diagnostics.clone() else {
            return;
        };
        let generation = self.diagnostics_view.lifecycle;
        let task = cx.spawn(async move |view, cx| {
            let (summary, result) = cx
                .background_executor()
                .spawn(async move {
                    let _task = perf::background_task();
                    let _timer = PhaseTimer::start(TimingPhase::Sqlite);
                    let image =
                        crate::diagnostics::summary::image_cache_usage(&store).unwrap_or_default();
                    let summary = DiagnosticsSummary::from_report(&report, image);
                    let result = summary.save(&store);
                    (summary, result)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.diagnostics_view.lifecycle != generation {
                    return;
                }
                if result.is_ok() {
                    this.diagnostics_view.image_cache = Some(ImageCacheUsage {
                        entries: summary.image_cache_entries,
                        bytes: summary.image_cache_bytes,
                    });
                    this.diagnostics_view.stored_summary = Some(summary);
                }
                cx.notify();
            });
        });
        self.diagnostics_view.summary_save = Some(task);
    }
}
