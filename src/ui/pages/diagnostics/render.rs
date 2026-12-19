use super::prelude::*;
use super::helpers::*;
use super::model::*;

impl AppView {
    pub(crate) fn page_diagnostics(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // One observation per drawn frame. This never schedules a frame, and
        // the recorder collapses a second call site in the same frame.
        perf::record_frame();
        // The shell stops every task on leave; re-arm them the first time the
        // page renders after coming back.
        if !self.diagnostics_view.active {
            self.resume_diagnostics(cx);
        }
        let lang = self.lang;
        // The shell projects the real content area (window minus the painted
        // sidebar and the management-page margins) before dispatching.
        let layout = DiagnosticsLayout::from_width(self.content_width);
        let narrow = layout.narrow();
        let loading = self.diagnostics_loading;
        let report_path = self.diagnostics_report_path.clone();

        let head = page_heading(
            "",
            pick(lang, "诊断", "Diagnostics"),
            pick(
                lang,
                "进程监控 · 缓存 · 网络 · 启动耗时 · 日志尾部",
                "Process monitor · caches · network · startup · log tails",
            ),
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(action_button(
                    "diagnostics-refresh",
                    if loading {
                        pick(lang, "扫描中…", "Scanning…")
                    } else {
                        pick(lang, "刷新", "Refresh")
                    },
                    ButtonKind::Secondary,
                    cx.listener(|this, _, _, cx| this.refresh_diagnostics(cx)),
                ))
                .child(action_button(
                    "diagnostics-export",
                    pick(lang, "导出脱敏报告", "Export redacted report"),
                    ButtonKind::Primary,
                    cx.listener(|this, _, _, cx| this.export_diagnostics(cx)),
                )),
        );

        let tabs = self.diagnostics_tabs(lang, window, cx);

        if self.diagnostics.is_none() {
            let body = if loading {
                loading_state(pick(
                    lang,
                    "正在扫描日志、缓存与系统状态…",
                    "Scanning logs, caches and system state…",
                ))
                .into_any_element()
            } else {
                empty_state(
                    "◌",
                    pick(lang, "尚无诊断快照", "No diagnostics snapshot yet"),
                    pick(
                        lang,
                        "扫描游戏目录、应用数据与本进程状态。",
                        "Scan game folders, app data and this process.",
                    ),
                    Some(action_button(
                        "diagnostics-start",
                        pick(lang, "开始扫描", "Start scan"),
                        ButtonKind::Primary,
                        cx.listener(|this, _, _, cx| this.refresh_diagnostics(cx)),
                    )),
                )
                .into_any_element()
            };
            let mut panel = div()
                .w_full()
                .flex()
                .flex_col()
                .gap_3()
                .child(head)
                .child(tabs);
            if let Some(summary) = self.diagnostics_view.stored_summary.as_ref() {
                panel = panel.child(styled_text(
                    summary_line(summary, lang),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                ));
            }
            return panel.child(body).into_any_element();
        }

        let mut content = div().w_full().flex().flex_col().gap_3().child(head).child(tabs);
        if let Some(error) = self.diagnostics_view.operation_error.clone() {
            content = content.child(info_banner(
                format!("{} · {error}", pick(lang, "操作失败", "Operation failed")),
                Tone::Red,
            ));
        }
        if self.diagnostics_tab == DiagnosticsTab::Logs {
            // `render_logs` needs `&mut self` for the list state, so the
            // snapshot is moved through the call instead of cloned.
            if let Some(diag) = self.diagnostics.take() {
                content = content.child(self.render_logs(&diag, lang, narrow, cx));
                self.diagnostics = Some(diag);
            }
        } else {
            content = content.child(self.render_performance(lang, layout, report_path, cx));
        }
        content.into_any_element()
    }

    pub(super) fn diagnostics_tabs(
        &self,
        lang: Lang,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.diagnostics_tab;
        // Official gpui-component tab bar; the crash line uses the same
        // control, so both pages share focus, keyboard and hover behaviour.
        let selected = if active == DiagnosticsTab::Logs { 1 } else { 0 };
        TabBar::new("diagnostics-tabs")
            .underline()
            .selected_index(selected)
            .children([
                Tab::new().label(pick(lang, "性能与缓存", "Performance")),
                Tab::new().label(pick(lang, "日志", "Logs")),
                Tab::new().label(pick(lang, "崩溃分析", "Crash analysis")),
            ])
            .on_click(cx.listener(move |this, index, window, cx| match *index {
                0 => this.switch_diagnostics_tab(DiagnosticsTab::Performance, window, cx),
                1 => this.switch_diagnostics_tab(DiagnosticsTab::Logs, window, cx),
                _ => this.goto(Route::Crash, window, cx),
            }))
            .into_any_element()
    }

    pub(super) fn switch_diagnostics_tab(
        &mut self,
        tab: DiagnosticsTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _timer = PhaseTimer::start(TimingPhase::PageSwitch);
        // Coming back from the crash page the stored tab already matches, so
        // only short-circuit when this page is the current route.
        if self.diagnostics_tab == tab && self.route == Route::Diagnostics {
            return;
        }
        self.diagnostics_view.stop();
        self.diagnostics_tab = tab;
        self.goto(Route::Diagnostics, window, cx);
        self.diagnostics_view.active = true;
        match tab {
            DiagnosticsTab::Performance => self.start_process_sampling(cx),
            DiagnosticsTab::Logs => {
                self.load_diagnostic_log(cx);
                if self.diagnostics_view.follow {
                    self.start_log_follow(cx);
                }
            }
        }
    }

    /// Re-arms the background work the current tab needs.
    ///
    /// Leaving the page (sidebar, settings, the crash page) stops every task.
    /// Coming back goes straight to the page without a tab click, so the page
    /// starts its own sampler and tail follower again here.
    pub(super) fn resume_diagnostics(&mut self, cx: &mut Context<Self>) {
        self.diagnostics_view.active = true;
        match self.diagnostics_tab {
            DiagnosticsTab::Performance => {
                self.spawn_process_sampler(cx);
            }
            DiagnosticsTab::Logs => {
                if self.diagnostics_view.selected_log.is_some()
                    && !self.diagnostics_view.tail_loading
                {
                    // Refreshes the tail when the file changed and skips the
                    // read when its size and timestamps are unchanged.
                    self.load_diagnostic_log(cx);
                }
                if self.diagnostics_view.follow {
                    self.spawn_log_follow(cx);
                }
            }
        }
    }

    /// Longbridge-style performance view: aligned metrics, a process trend
    /// chart and the caches, without a wall of statistic cards.
    pub(super) fn render_performance(
        &mut self,
        lang: Lang,
        layout: DiagnosticsLayout,
        report_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let metrics = self.render_metrics(lang, cx);
        let monitor = self.render_monitor(lang, layout.two_columns(), cx);
        let runtime = self.render_runtime_perf(lang, cx);
        let timings = self.render_timings(lang);
        // Borrow the snapshot only after the monitor render, which needs
        // `&mut self` for its motion slot. No frame clones the whole
        // `SystemDiagnostics`.
        let Some(diag) = self.diagnostics.as_ref() else {
            return div().w_full().into_any_element();
        };
        let storage = self.render_storage(diag, lang, layout.narrow(), cx);
        let environment = self.render_environment(diag, lang, report_path, cx);
        // 4 DIP grid: 16 DIP between groups, 12 DIP between columns.
        let mut content = div().w_full().min_w(px(0.0)).flex().flex_col().gap_4();
        match layout {
            DiagnosticsLayout::Wide => {
                content = content.child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap_3()
                        // The metrics column yields before the charts do.
                        .child(
                            div()
                                .w(px(292.0))
                                .min_w(px(220.0))
                                .flex_shrink(1.0)
                                .child(metrics),
                        )
                        .child(div().flex_1().min_w(px(0.0)).child(monitor)),
                );
                content = content.child(runtime);
                if let Some(timings) = timings {
                    content = content.child(timings);
                }
                content = content.child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap_3()
                        .child(div().flex_1().min_w(px(0.0)).child(storage))
                        .child(div().flex_1().min_w(px(0.0)).child(environment)),
                );
            }
            DiagnosticsLayout::Medium | DiagnosticsLayout::Narrow => {
                content = content.child(metrics).child(monitor).child(runtime);
                if let Some(timings) = timings {
                    content = content.child(timings);
                }
                content = content.child(storage).child(environment);
            }
        }
        content.into_any_element()
    }

    /// Aligned process metrics plus the log counts that open the log view.
    pub(super) fn render_metrics(&self, lang: Lang, cx: &mut Context<Self>) -> AnyElement {
        let ui = &self.diagnostics_view;
        let sample = ui.sample;
        let unavailable = pick(lang, "不可用", "n/a");
        let (working_set, working_unit) = match sample.and_then(|value| value.working_set) {
            Some(bytes) => format_size_parts(bytes),
            None => (unavailable.to_string(), ""),
        };
        let (private_bytes, private_unit) = match sample.and_then(|value| value.private_bytes) {
            Some(bytes) => format_size_parts(bytes),
            None => (unavailable.to_string(), ""),
        };
        let cpu_value = ui
            .cpu_percent
            .map(|percent| format!("{percent:.1}"))
            .unwrap_or_else(|| unavailable.to_string());
        let handles = sample
            .and_then(|value| value.handles)
            .map(|value| value.to_string())
            .unwrap_or_else(|| unavailable.to_string());
        let threads = sample
            .and_then(|value| value.threads)
            .map(|value| value.to_string())
            .unwrap_or_else(|| unavailable.to_string());
        let (disk_read, disk_write) = match ui.disk_rates {
            Some((read, write)) => (monitor_rate(read), monitor_rate(write)),
            None => (unavailable.to_string(), unavailable.to_string()),
        };
        let (startup_value, startup_unit) = match self.diagnostics_view.startup_ms {
            Some(ms) => (ms.to_string(), "ms"),
            None => (unavailable.to_string(), ""),
        };
        let selected = self.diagnostics_view.selected_log;
        let log_name = self
            .diagnostics
            .as_ref()
            .and_then(|diag| selected.and_then(|index| diag.logs.get(index)))
            .map(|log| {
                log.path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_else(|| pick(lang, "未选择", "None").to_string());
        let errors = self.selected_log_errors();
        let warnings = self
            .diagnostics
            .as_ref()
            .and_then(|diag| selected.and_then(|index| diag.logs.get(index)))
            .map(|log| log.summary.warnings as u32)
            .unwrap_or_default();

        div()
            .w_full()
            .flex()
            .flex_col()
            .child(section_head(pick(lang, "进程", "Process"), None))
            .child(metric_line(
                pick(lang, "工作集", "Working set"),
                working_set,
                working_unit,
            ))
            .child(metric_line(
                pick(lang, "私有字节", "Private bytes"),
                private_bytes,
                private_unit,
            ))
            .child(metric_line("CPU", cpu_value, "%"))
            .child(metric_line(pick(lang, "句柄", "Handles"), handles, ""))
            .child(metric_line(pick(lang, "线程", "Threads"), threads, ""))
            .child(metric_line(pick(lang, "磁盘读", "Disk read"), disk_read, ""))
            .child(metric_line(pick(lang, "磁盘写", "Disk write"), disk_write, ""))
            .child(metric_line(
                pick(lang, "启动耗时", "Startup"),
                startup_value,
                startup_unit,
            ))
            .child(section_head(pick(lang, "日志联动", "Log link"), None))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .py_1()
                    .border_b_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(
                        styled_text(
                            pick(lang, "当前日志", "Current log"),
                            TextKind::Small,
                            theme::MUTED(),
                            false,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(
                        page_mono(log_name, TextKind::Small, theme::TEXT(), false)
                            .min_w_0()
                            .text_ellipsis()
                            .whitespace_nowrap(),
                    ),
            )
            .child(metric_link(
                "diagnostics-metric-errors",
                pick(lang, "错误", "Errors"),
                errors.to_string(),
                "E",
                cx.listener(|this, _, window, cx| {
                    this.open_log_filter(LogFilter::Error, window, cx)
                }),
            ))
            .child(metric_link(
                "diagnostics-metric-warnings",
                pick(lang, "警告", "Warnings"),
                warnings.to_string(),
                "W",
                cx.listener(|this, _, window, cx| {
                    this.open_log_filter(LogFilter::Warning, window, cx)
                }),
            ))
            .into_any_element()
    }
}
