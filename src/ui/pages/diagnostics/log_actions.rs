use super::prelude::*;
use super::model::*;

impl AppView {
    /// Opens the log view filtered by a level, linking metrics to the log.
    pub(super) fn open_log_filter(&mut self, filter: LogFilter, window: &mut Window, cx: &mut Context<Self>) {
        if self.diagnostics_view.log_filter != filter {
            self.diagnostics_view.log_filter = filter;
            self.diagnostics_view.rebuild_rows();
        }
        self.switch_diagnostics_tab(DiagnosticsTab::Logs, window, cx);
        cx.notify();
    }

    /// Switches the monitored process and drops the old series. Counters from
    /// two processes must never share a line.
    pub(super) fn set_monitor_target(&mut self, target: MonitorTarget, cx: &mut Context<Self>) {
        if self.diagnostics_view.monitor_target == target {
            return;
        }
        self.diagnostics_view.monitor_target = target;
        self.diagnostics_view.process_task = None;
        self.diagnostics_view.lifecycle = self.diagnostics_view.lifecycle.wrapping_add(1);
        // The target scope changes what every tile means. Keep the hardware
        // lines because they do not depend on the process, and drop only the
        // process readout and process history so one process never continues
        // another's line. Hardware history stays with the machine scope.
        self.diagnostics_view.drop_process_series();
        self.diagnostics_view.sample = None;
        self.diagnostics_view.cpu_percent = None;
        self.diagnostics_view.disk_rates = None;
        self.diagnostics_view.process_gpu = None;
        self.diagnostics_view.process_gpu_gap =
            Some(crate::diagnostics::system::MetricGap::AwaitingSample);
        self.spawn_process_sampler(cx);
        cx.notify();
    }

    /// Changes how much history the charts keep and trims immediately.
    pub(super) fn set_monitor_window(&mut self, window: MonitorWindow, cx: &mut Context<Self>) {
        if self.diagnostics_view.monitor_window == window {
            return;
        }
        self.diagnostics_view.monitor_window = window;
        let limit = window.seconds();
        if self.diagnostics_view.monitor.len() > limit {
            let overflow = self.diagnostics_view.monitor.len() - limit;
            self.diagnostics_view.monitor.drain(0..overflow);
        }
        cx.notify();
    }

    /// Pauses or resumes sampling. Pausing keeps the collected history so the
    /// user can inspect it; resuming continues on a fresh generation.
    pub(super) fn toggle_monitor_pause(&mut self, cx: &mut Context<Self>) {
        let paused = !self.diagnostics_view.monitor_paused;
        self.diagnostics_view.monitor_paused = paused;
        self.diagnostics_view.process_task = None;
        self.diagnostics_view.lifecycle = self.diagnostics_view.lifecycle.wrapping_add(1);
        if !paused {
            self.spawn_process_sampler(cx);
        }
        cx.notify();
    }

    /// Re-measures the log list when the shared typography changes.
    ///
    /// A density change alters the row height, so the virtual list has to
    /// measure its rows again. The reading position is restored afterwards and
    /// a following tail stays pinned to the newest line.
    pub(super) fn sync_typography(&mut self) {
        let typography = theme::typography();
        let row_height = log_row_height(&typography);
        let height_changed = self.diagnostics_view.row_height != row_height;
        let family_changed = self.diagnostics_view.mono_family != typography.mono_family;
        if !height_changed && !family_changed {
            return;
        }
        self.diagnostics_view.row_height = row_height;
        self.diagnostics_view.mono_family = typography.mono_family.clone();
        let count = self.diagnostics_view.rows.len();
        let follow = self.diagnostics_view.follow;
        if let Some(state) = self.diagnostics_view.log_list.as_ref() {
            let anchor = state.logical_scroll_top();
            state.reset(count);
            if follow {
                state.scroll_to_end();
            } else {
                state.scroll_to(anchor);
            }
        }
    }

    pub(super) fn set_log_filter(&mut self, filter: LogFilter, cx: &mut Context<Self>) {
        if self.diagnostics_view.log_filter == filter {
            return;
        }
        self.diagnostics_view.log_filter = filter;
        self.diagnostics_view.rebuild_rows();
        cx.notify();
    }

    pub(super) fn toggle_log_follow(&mut self, cx: &mut Context<Self>) {
        let follow = !self.diagnostics_view.follow;
        self.diagnostics_view.follow = follow;
        if follow {
            self.diagnostics_view.lifecycle = self.diagnostics_view.lifecycle.wrapping_add(1);
            self.load_diagnostic_log(cx);
            self.start_log_follow(cx);
        } else {
            self.diagnostics_view.follow_task = None;
            cx.notify();
        }
    }

    /// Forces a fresh read of the selected log.
    ///
    /// The current tail stays on screen until the new one arrives, and the
    /// stamp is ignored so an unchanged file is read once more.
    pub(super) fn reload_diagnostic_log(&mut self, cx: &mut Context<Self>) {
        if self.diagnostics_view.tail_loading {
            return;
        }
        self.read_diagnostic_log(true, cx);
        cx.notify();
    }
}
