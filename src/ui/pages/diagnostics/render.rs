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
        let loading = self.diagnostics_loading;
        let report_path = self.diagnostics_report_path.clone();

        let actions = div()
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
            ));
        let tabs = self.diagnostics_tabs(lang, window, cx);
        let header = if header_inline_at(self.content_width, theme::typography().scale()) {
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .child(div().flex_1().min_w(px(0.0)).child(tabs))
                .child(actions.flex_shrink_0())
        } else {
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap_2()
                .child(tabs)
                .child(div().w_full().flex().flex_row().justify_end().child(actions))
        };

        if self.diagnostics.is_none() {
            let body = if loading {
                loading_state(pick(
                    lang,
                    "正在扫描日志、缓存与系统状态…",
                    "Scanning logs, caches and system state…",
                ))
                .into_any_element()
            } else {
                gpui_kit::component::empty::Empty::new()
                    .rounded_md()
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .bg(gpui::rgb(theme::SURFACE()))
                    .header(
                        gpui_kit::component::empty::EmptyHeader::new()
                            .media(
                                gpui_kit::component::empty::EmptyMedia::new()
                                    .with_variant(gpui_kit::component::empty::EmptyMediaVariant::Icon)
                                    .child(gpui_kit::component::Icon::new(gpui_kit::component::IconName::Info)),
                            )
                            .title(gpui_kit::component::empty::EmptyTitle::new().child(pick(
                                lang,
                                "尚无诊断快照",
                                "No diagnostics snapshot yet",
                            )))
                            .description(gpui_kit::component::empty::EmptyDescription::new().child(pick(
                                lang,
                                "扫描游戏目录、应用数据与本进程状态。",
                                "Scan game folders, app data and this process.",
                            ))),
                    )
                    .content(gpui_kit::component::empty::EmptyContent::new().child(action_button(
                        "diagnostics-start",
                        pick(lang, "开始扫描", "Start scan"),
                        ButtonKind::Primary,
                        cx.listener(|this, _, _, cx| this.refresh_diagnostics(cx)),
                    )))
                    .into_any_element()
            };
            let resolution = crate::ui::motion::resolution(
                &self.settings.ui_motion,
                self.prefs.reduced_motion || cx.reduce_motion(),
            );
            let swap = self.diagnostics_view.tab_swap.clone();
            let mut panel = div()
                .w_full()
                .min_h(px(self.content_height.max(200.0)))
                .flex()
                .flex_col()
                .gap_3()
                .child(header);
            if let Some(summary) = self.diagnostics_view.stored_summary.as_ref() {
                panel = panel.child(styled_text(
                    summary_line(summary, lang),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                ));
            }
            return panel
                .child(
                    div()
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(swap.render("diagnostics-swap", resolution, body)),
                )
                .into_any_element();
        }

        let mut content = div().w_full().flex().flex_col().gap_3().child(header);
        if let Some(error) = self.diagnostics_view.operation_error.clone() {
            content = content.child(
                gpui_kit::component::alert::Alert::error(
                    "diagnostics-operation-error",
                    format!("{} · {error}", pick(lang, "操作失败", "Operation failed")),
                )
                .w_full(),
            );
        }
        let resolution = crate::ui::motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        );
        let swap = self.diagnostics_view.tab_swap.clone();
        let desired = if self.diagnostics_tab == DiagnosticsTab::Logs { 1 } else { 0 };
        let body = if desired == 1 {
            if let Some(diag) = self.diagnostics.take() {
                let logs_stack = logs_stack_at(self.content_width, theme::typography().scale());
                let logs = self.render_logs(&diag, lang, logs_stack, cx);
                self.diagnostics = Some(diag);
                logs
            } else {
                div().into_any_element()
            }
        } else {
            self.render_performance(lang, layout, report_path, window, cx)
        };
        content
            .child(swap.render("diagnostics-swap", resolution, body))
            .into_any_element()
    }
    pub(super) fn diagnostics_tabs(
        &self,
        lang: Lang,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.diagnostics_tab;
        // Official gpui-component tab bar; the crash line uses the same
        // control, so both pages share focus, keyboard and hover behaviour.
        let selected = if active == DiagnosticsTab::Logs { 1 } else { 0 };
        self.diagnostics_view.tab_swap.sync(selected);
        crate::ui::shared::tab_bar(
            "diagnostics-tabs",
            [
                pick(lang, "性能与缓存", "Performance").into(),
                pick(lang, "日志", "Logs").into(),
                pick(lang, "崩溃分析", "Crash analysis").into(),
            ],
            selected,
            cx.listener(move |this, index, window, cx| match *index {
                0 => this.switch_diagnostics_tab(DiagnosticsTab::Performance, window, cx),
                1 => this.switch_diagnostics_tab(DiagnosticsTab::Logs, window, cx),
                _ => {
                    this.diagnostics_view.tab_swap.select(2, 1.0);
                    this.goto(Route::Crash, window, cx);
                }
            }),
        )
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
        let from: f32 = if self.diagnostics_tab == DiagnosticsTab::Logs { 1.0 } else { 0.0 };
        let to: f32 = if tab == DiagnosticsTab::Logs { 1.0 } else { 0.0 };
        self.diagnostics_view
            .tab_swap
            .select(to as usize, (to - from).signum());
        self.diagnostics_view.stop();
        self.diagnostics_tab = tab;
        if self.route != Route::Diagnostics {
            self.goto(Route::Diagnostics, window, cx);
        } else {
            cx.notify();
        }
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

    /// The performance tab puts the live monitor first at every width. Process
    /// details, runtime health, one log summary row, then caches and network
    /// follow below. The page scroll container reaches all of them on short
    /// windows; nothing below the monitor can push it off the first screen.
    pub(super) fn render_performance(
        &mut self,
        lang: Lang,
        layout: DiagnosticsLayout,
        report_path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let monitor = self.render_monitor(lang, self.content_width, window, cx);
        let metrics = self.render_metrics(lang, cx);
        let runtime = self.render_runtime_perf(lang, cx);
        let timings = self.render_timings(lang);
        let Some(diag) = self.diagnostics.as_ref() else {
            return div().w_full().into_any_element();
        };
        let storage = self.render_storage(diag, lang, layout.narrow(), cx);
        let environment = self.render_environment(diag, lang, report_path, cx);
        let mut content = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap_4()
            .child(monitor)
            .child(metrics)
            .child(runtime);
        if let Some(timings) = timings {
            content = content.child(timings);
        }
        if layout == DiagnosticsLayout::Wide {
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
        } else {
            content = content.child(storage).child(environment);
        }
        content.into_any_element()
    }
    /// Process metrics in four compact groups and a single log summary row.
    /// Each figure is a real sample or an explicit unavailable state; process
    /// figures never read a machine-wide counter and vice versa.
    pub(super) fn render_metrics(&self, lang: Lang, cx: &mut Context<Self>) -> AnyElement {
        let ui = &self.diagnostics_view;
        let sample = ui.sample;
        let unavailable = pick(lang, "—", "—").to_string();
        let pair = |value: Option<u64>| match value {
            Some(bytes) => {
                let (number, unit) = format_size_parts(bytes);
                (number, unit.to_ascii_lowercase())
            }
            None => (unavailable.clone(), String::new()),
        };
        let (working_set, working_unit) = pair(sample.and_then(|value| value.working_set));
        let (private_working_set, private_working_unit) =
            pair(sample.and_then(|value| value.private_working_set));
        let (private_bytes, private_unit) = pair(sample.and_then(|value| value.private_bytes));
        let cpu_value = ui
            .cpu_percent
            .map(|percent| format!("{percent:.1}"))
            .unwrap_or_else(|| unavailable.clone());
        let handles = sample
            .and_then(|value| value.handles)
            .map(|value| value.to_string())
            .unwrap_or_else(|| unavailable.clone());
        let threads = sample
            .and_then(|value| value.threads)
            .map(|value| value.to_string())
            .unwrap_or_else(|| unavailable.clone());
        let (disk_read, disk_write) = match ui.disk_rates {
            Some((read, write)) => (monitor_rate(read), monitor_rate(write)),
            None => (unavailable.clone(), unavailable.clone()),
        };
        let (startup_value, startup_unit) = match ui.startup_ms {
            Some(ms) => (ms.to_string(), "ms".to_string()),
            None => (unavailable.clone(), String::new()),
        };
        let groups = vec![
            (
                pick(lang, "内存", "Memory").to_string(),
                vec![
                    (
                        pick(lang, "专用工作集", "Private working set").to_string(),
                        private_working_set,
                        private_working_unit,
                    ),
                    (
                        pick(lang, "总工作集", "Total working set").to_string(),
                        working_set,
                        working_unit,
                    ),
                    (
                        pick(lang, "专用提交量", "Private commit").to_string(),
                        private_bytes,
                        private_unit,
                    ),
                    ("CPU %".to_string(), cpu_value, String::new()),
                ],
            ),
            (
                pick(lang, "线程与句柄", "Threads & handles").to_string(),
                vec![
                    (pick(lang, "线程", "Threads").to_string(), threads, String::new()),
                    (pick(lang, "句柄", "Handles").to_string(), handles, String::new()),
                ],
            ),
            (
                pick(lang, "读写速率", "Disk I/O").to_string(),
                vec![
                    (pick(lang, "读", "Read").to_string(), disk_read, String::new()),
                    (pick(lang, "写", "Write").to_string(), disk_write, String::new()),
                ],
            ),
            (
                pick(lang, "启动", "Startup").to_string(),
                vec![(
                    pick(lang, "启动耗时", "Startup time").to_string(),
                    startup_value,
                    startup_unit,
                )],
            ),
        ];
        let selected = ui.selected_log;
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
        let inner_width = (self.content_width - 2.0).max(0.0);
        let groups = compact_group_grid(inner_width, groups);
        let summary = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .bg(gpui::rgb(theme::SURFACE()))
            .child(styled_text(pick(lang, "日志", "Log"), TextKind::Tiny, theme::MUTED(), false))
            .child(
                page_mono(log_name, TextKind::Small, theme::TEXT(), false)
                    .min_w(px(0.0))
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .flex_1(),
            )
            .child(compact_metric_link(
                "diagnostics-metric-errors",
                pick(lang, "错误", "Errors"),
                format!("{errors} E"),
                cx.listener(|this, _, window, cx| {
                    this.open_log_filter(LogFilter::Error, window, cx)
                }),
            ))
            .child(compact_metric_link(
                "diagnostics-metric-warnings",
                pick(lang, "警告", "Warnings"),
                format!("{warnings} W"),
                cx.listener(|this, _, window, cx| {
                    this.open_log_filter(LogFilter::Warning, window, cx)
                }),
            ));
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap_2()
            .child(section_head(pick(lang, "进程详情", "Process detail"), None))
            .child(groups)
            .child(summary)
            .into_any_element()
    }
}
