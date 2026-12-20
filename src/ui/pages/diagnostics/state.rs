//! Diagnostics view state and monitor buffering.

use super::prelude::*;
use super::model::*;

/// State owned by the diagnostics page. The shell keeps one instance alive for
/// the whole application; samplers are cancelled when the page is left and
/// re-armed by `resume_diagnostics` when it is shown again.
pub(crate) struct DiagnosticsView {
    /// Startup time in milliseconds, captured once per process.
    pub(crate) startup_ms: Option<u64>,
    pub(super) selected_log: Option<usize>,
    pub(super) log_filter: LogFilter,
    pub(super) follow: bool,
    pub(super) wrap: bool,
    pub(super) show_redacted: bool,
    /// Latest tail of the selected log. Shared so the virtual list can read
    /// lines without copying them out of the tail.
    pub(super) tail: Option<Arc<LogTail>>,
    pub(super) tail_loading: bool,
    pub(super) tail_error: Option<String>,
    /// Indices into `tail.lines` that pass `log_filter`, in display order.
    pub(super) rows: Arc<Vec<usize>>,
    pub(super) log_list: Option<ListState>,
    /// Row height the log list last laid out with.
    pub(super) row_height: f32,
    /// Monospace family the page last rendered with.
    pub(super) mono_family: String,
    /// Rolling samples shared by every monitor chart.
    pub(super) monitor: Vec<MonitorPoint>,
    pub(super) monitor_target: MonitorTarget,
    pub(super) monitor_window: MonitorWindow,
    pub(super) monitor_paused: bool,
    /// Incarnation of the followed process the series belongs to.
    pub(super) monitor_generation: u64,
    /// Latest hardware observation for this visit, at most one second old.
    pub(super) system: crate::diagnostics::system::SystemSample,
    pub(super) system_reason: Option<crate::diagnostics::system::MetricGap>,
    /// GPU attribution for the followed target's current PID.
    pub(super) process_gpu: Option<crate::diagnostics::system::GpuProcessUsage>,
    pub(super) process_gpu_gap: Option<crate::diagnostics::system::MetricGap>,
    pub(super) monitor_pid: Option<u32>,
    /// Drives the shared enter transition of the monitor grid.
    pub(super) motion: MotionSlot,
    pub(super) tab_swap: crate::ui::shared::TabSwap,
    pub(super) sample: Option<ProcessSample>,
    pub(super) cpu_percent: Option<f64>,
    pub(super) disk_rates: Option<(f64, f64)>,
    pub(super) network_probe: Option<NetworkProbe>,
    pub(super) network_probing: bool,
    pub(super) cache_busy: Option<String>,
    pub(super) pending_clear: Option<String>,
    pub(super) operation_error: Option<String>,
    /// Whether the page currently owns its background tasks.
    pub(super) active: bool,
    pub(super) lifecycle: u64,
    /// Unified store handle once the shell opens the database.
    pub(super) store: Option<crate::store::Store>,
    /// Last summary read back from the store.
    pub(super) stored_summary: Option<DiagnosticsSummary>,
    /// Indexed image-cache totals.
    pub(super) image_cache: Option<ImageCacheUsage>,
    pub(super) process_task: Option<Task<()>>,
    pub(super) follow_task: Option<Task<()>>,
    pub(super) load_task: Option<Task<()>>,
    pub(super) network_task: Option<Task<()>>,
    pub(super) cache_task: Option<Task<()>>,
    pub(super) summary_load: Option<Task<()>>,
    pub(super) summary_save: Option<Task<()>>,
}

impl Default for DiagnosticsView {
    fn default() -> Self {
        Self {
            startup_ms: None,
            selected_log: None,
            log_filter: LogFilter::All,
            follow: false,
            wrap: true,
            show_redacted: false,
            tail: None,
            tail_loading: false,
            tail_error: None,
            rows: Arc::default(),
            log_list: None,
            row_height: 0.0,
            mono_family: String::new(),
            monitor: Vec::new(),
            monitor_target: MonitorTarget::Launcher,
            monitor_window: MonitorWindow::Sec60,
            monitor_paused: false,
            monitor_generation: 0,
            system: crate::diagnostics::system::SystemSample::default(),
            system_reason: Some(crate::diagnostics::system::MetricGap::AwaitingSample),
            process_gpu: None,
            process_gpu_gap: Some(crate::diagnostics::system::MetricGap::AwaitingSample),
            monitor_pid: None,
            motion: MotionSlot::new("diagnostics-monitor"),
            tab_swap: crate::ui::shared::TabSwap::new(),
            sample: None,
            cpu_percent: None,
            disk_rates: None,
            network_probe: None,
            network_probing: false,
            cache_busy: None,
            pending_clear: None,
            operation_error: None,
            active: false,
            lifecycle: 0,
            store: None,
            stored_summary: None,
            image_cache: None,
            process_task: None,
            follow_task: None,
            load_task: None,
            network_task: None,
            cache_task: None,
            summary_load: None,
            summary_save: None,
        }
    }
}

impl DiagnosticsView {
    /// Cancels every running sampler when the page is left.
    pub(crate) fn stop(&mut self) {
        self.active = false;
        self.lifecycle = self.lifecycle.wrapping_add(1);
        self.process_task = None;
        self.follow_task = None;
        self.load_task = None;
        self.network_task = None;
        self.cache_task = None;
        self.summary_load = None;
        self.summary_save = None;
        self.tail_loading = false;
        self.network_probing = false;
        self.cache_busy = None;
        self.pending_clear = None;
        // The timeline stops with the page; keeping old points would draw
        // samples from another visit as if they were current.
        self.clear_monitor();
    }

    /// Rebuilds the visible rows for the active filter and keeps the list
    /// element in sync with the new item count.
    ///
    /// The count is updated with `splice` so the reading position survives a
    /// refresh. `reset` drops the scroll anchor and would jump back to the
    /// first line every time the tail grows.
    pub(super) fn rebuild_rows(&mut self) {
        // Only indices are collected here. Copying the line text into the row
        // list would move megabytes on the UI thread on every refresh.
        let rows = self
            .tail
            .as_ref()
            .map(|tail| tail.matching_indices(self.log_filter))
            .unwrap_or_default();
        self.rows = Arc::new(rows);
        let count = self.rows.len();
        let follow = self.follow;
        match self.log_list.as_ref() {
            Some(state) => {
                let previous = state.item_count();
                state.splice(0..previous, count);
                if follow {
                    state.scroll_to_end();
                }
            }
            None => {
                let state = ListState::new(count, ListAlignment::Top, px(320.0));
                self.log_list = Some(state);
            }
        }
    }

    /// Records one sample shared by every monitor chart, trimming the list to
    /// the selected window.
    pub(super) fn push_sample(
        &mut self,
        system: crate::diagnostics::system::SystemSample,
        sample: Option<ProcessSample>,
        cpu: Option<f64>,
        disk: Option<(f64, f64)>,
        process_gpu: Option<crate::diagnostics::system::GpuProcessUsage>,
        process_gpu_gap: Option<crate::diagnostics::system::MetricGap>,
    ) {
        self.monitor.push(MonitorPoint {
            system,
            process_cpu: cpu,
            process_memory: sample.and_then(|sample| sample.working_set),
            process_disk_bps: disk.map(|(read, write)| read + write),
            process_gpu,
        });
        self.system = system;
        self.system_reason = None;
        self.process_gpu = process_gpu;
        self.process_gpu_gap = process_gpu_gap;
        let limit = self.monitor_window.seconds();
        if self.monitor.len() > limit {
            let overflow = self.monitor.len() - limit;
            self.monitor.drain(0..overflow);
        }
    }

    /// Drops the series and the latest readout so a new target or a new visit
    /// never continues another process's line.
    pub(super) fn clear_monitor(&mut self) {
        self.monitor.clear();
        self.sample = None;
        self.cpu_percent = None;
        self.disk_rates = None;
        self.system = crate::diagnostics::system::SystemSample::default();
        self.system_reason = Some(crate::diagnostics::system::MetricGap::AwaitingSample);
        self.process_gpu = None;
        self.process_gpu_gap = Some(crate::diagnostics::system::MetricGap::AwaitingSample);
        self.monitor_pid = None;
    }

    /// Drops only the followed process's series, keeping the hardware lines.
    ///
    /// Used when the game process appears, exits or is replaced: the old PID's
    /// CPU, memory, disk and GPU points must not continue under the new one,
    /// while machine-wide counters are unaffected by that incarnation.
    pub(super) fn drop_process_series(&mut self) {
        for point in &mut self.monitor {
            point.process_cpu = None;
            point.process_memory = None;
            point.process_disk_bps = None;
            point.process_gpu = None;
        }
        self.sample = None;
        self.cpu_percent = None;
        self.disk_rates = None;
        self.process_gpu = None;
        self.process_gpu_gap = Some(crate::diagnostics::system::MetricGap::AwaitingSample);
        self.monitor_pid = None;
    }
}
