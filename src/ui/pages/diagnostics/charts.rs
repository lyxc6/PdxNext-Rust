use super::prelude::*;
use super::helpers::*;
use super::model::*;

impl AppView {
    /// Live metric panel: a compact toolbar, then the five CPU/memory/disk/
    /// network/GPU readouts and their real history before any detail below.
    /// Columns use the monitor's actual parent width; there is no process
    /// column beside it anymore, so none is subtracted from that width.
    ///
    /// Every tile reads the same sample list. A metric the scope cannot read
    /// shows an em dash with its reason; it is never drawn as a zero.
    pub(super) fn render_monitor(
        &mut self,
        lang: Lang,
        content_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = self.diagnostics_view.monitor_target;
        let window = self.diagnostics_view.monitor_window;
        let paused = self.diagnostics_view.monitor_paused;
        let interval = perf::interval();
        let game_missing = target == MonitorTarget::Game && self.active_game().is_none();
        let type_scale = theme::typography().scale();
        let scope_line = match target {
            MonitorTarget::Machine => pick(
                lang,
                "整机硬件 · 无单一 PID",
                "This PC hardware · no single PID",
            )
            .to_string(),
            MonitorTarget::Launcher => match self.diagnostics_view.monitor_pid {
                Some(pid) => format!("{} · PID {pid}", pick(lang, "启动器进程", "Launcher process")),
                None => format!("{} · PID —", pick(lang, "启动器进程", "Launcher process")),
            },
            MonitorTarget::Game => {
                let name = self
                    .active_game()
                    .map(|game| game.display_name)
                    .unwrap_or_else(|| pick(lang, "未选择游戏", "No game selected").to_string());
                match self.diagnostics_view.monitor_pid {
                    Some(pid) => format!("{name} · PID {pid}"),
                    None => format!("{name} · PID —"),
                }
            }
        };

        let scope_kind = match target {
            MonitorTarget::Machine => MonitorScope::Machine,
            MonitorTarget::Launcher => MonitorScope::Launcher,
            MonitorTarget::Game => MonitorScope::Game,
        };
        let specs = monitor_specs(lang, scope_kind);
        // The rounded panel owns one DIP of border on each side. Columns are
        // chosen from the width inside that border, not the outer content box.
        let grid_width = monitor_inner_width(content_width);
        let columns = DiagnosticsLayout::metric_columns(grid_width, type_scale);
        let tile_width = monitor_tile_width(grid_width, columns);
        let monitor_fits = monitor_grid_fits(grid_width, columns);
        let tiles: Vec<AnyElement> = specs
            .iter()
            .map(|spec| self.monitor_tile(*spec, lang, game_missing, paused))
            .collect();
        let toolbar = self.monitor_toolbar(
            lang,
            content_width,
            type_scale,
            target,
            window,
            paused,
            interval,
            cx,
        );

        // Tiles fill their row; a partial row never stretches its last metric
        // across the whole panel. The checked width invariant rejects layout
        // values that would overflow the actual parent.
        let metrics = if monitor_fits {
            let mut rows = div().w_full().min_w(px(0.0)).flex().flex_col();
            let mut cursor = 0usize;
            let mut tiles = tiles.into_iter();
            for (_, span) in metric_rows(columns) {
                let mut row = div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .when(cursor > 0, |this| {
                        this.border_t_1().border_color(gpui::rgb(theme::BORDER_SOFT()))
                    });
                for offset in 0..span {
                    let Some(tile) = tiles.next() else {
                        break;
                    };
                    if offset > 0 {
                        row = row.child(
                            div()
                                .w(px(1.0))
                                .flex_shrink_0()
                                .bg(gpui::rgb(theme::BORDER_SOFT())),
                        );
                    }
                    row = row.child(
                        div()
                            .w(px(tile_width))
                            .min_w(px(0.0))
                            .flex_shrink_0()
                            .child(tile),
                    );
                }
                if span < columns {
                    row = row.child(div().flex_1().min_w(px(0.0)).h_full());
                }
                cursor += span;
                rows = rows.child(row);
            }
            rows.into_any_element()
        } else {
            div()
                .w_full()
                .min_w(px(0.0))
                .px_3()
                .py_2()
                .child(styled_text(
                    pick(
                        lang,
                        "当前宽度不足以安全排列监控读数，请放大窗口。",
                        "This width is too narrow to lay out the live readings safely; widen the window.",
                    ),
                    TextKind::Small,
                    theme::MUTED(),
                    false,
                ))
                .into_any_element()
        };

        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap_2()
            .child(toolbar)
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .rounded_md()
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .bg(gpui::rgb(theme::SURFACE()))
                    .overflow_hidden()
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.0))
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .child(
                                styled_text(scope_line, TextKind::Small, theme::TEXT(), true)
                                    .flex_1()
                                    .min_w(px(0.0)),
                            )
                            .when(paused, |header| {
                                header.child(badge(
                                    pick(lang, "已暂停 · 曲线保留", "Paused · history kept"),
                                    BadgeTone::Gold,
                                ))
                            })
                            .child(
                                styled_text(
                                    format!(
                                        "{} 1 {}",
                                        pick(lang, "进程/硬件周期：每", "Process/hardware cadence: every"),
                                        pick(lang, "秒", "s"),
                                    ),
                                    TextKind::Tiny,
                                    theme::MUTED(),
                                    false,
                                )
                                .whitespace_nowrap(),
                            ),
                    )
                    .child(metrics)
            )
            .into_any_element()
    }

    /// One compact toolbar directly under the tabs. Scope and PID sit on the
    /// left; history span, pause/resume and the frame-statistics interval sit
    /// on the right. Below the inline threshold each selector becomes a
    /// keyboard-reachable dropdown that still displays its current selection.
    ///
    /// `SampleInterval` only sizes the frame-statistics window (`perf.rs`);
    /// this toolbar therefore labels it as the frame sampling interval and
    /// does not claim that it changes the one-second process/hardware cadence.
    #[allow(clippy::too_many_arguments)]
    fn monitor_toolbar(
        &self,
        lang: Lang,
        content_width: f32,
        type_scale: f32,
        target: MonitorTarget,
        window: MonitorWindow,
        paused: bool,
        interval: SampleInterval,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let weak = cx.weak_entity();
        let inline = toolbar_inline_at(content_width, type_scale);
        let pid_text = match target {
            MonitorTarget::Machine => pick(lang, "无单一 PID", "no single PID").to_string(),
            MonitorTarget::Launcher | MonitorTarget::Game => {
                match self.diagnostics_view.monitor_pid {
                    Some(pid) => format!("PID {pid}"),
                    None => "PID —".to_string(),
                }
            }
        };
        let target_control: AnyElement = if inline {
            segmented_choice(
                "diagnostics-monitor-target",
                MonitorTarget::ALL
                    .iter()
                    .map(|value| (value.label(lang).to_string(), *value == target))
                    .collect(),
                |this, index, cx| this.set_monitor_target(MonitorTarget::ALL[index], cx),
                cx,
            )
        } else {
            let weak = weak.clone();
            Button::new("diagnostics-monitor-target")
                .secondary()
                .xsmall()
                .min_w(px(compact_toolbar_min_width()))
                .dropdown_caret(true)
                .label(target.label(lang))
                .dropdown_menu_with_anchor(gpui::Anchor::BottomLeft, move |menu, _, _| {
                    MonitorTarget::ALL
                        .iter()
                        .fold(menu, |menu, value| {
                            let weak = weak.clone();
                            let value = *value;
                            menu.item(
                                PopupMenuItem::new(value.label(lang))
                                    .checked(value == target)
                                    .on_click(move |_, _, app| {
                                        let _ = weak.update(app, |this, cx| {
                                            this.set_monitor_target(value, cx)
                                        });
                                    }),
                            )
                        })
                })
                .into_any_element()
        };
        let window_control: AnyElement = if inline {
            segmented_choice(
                "diagnostics-monitor-window",
                MonitorWindow::ALL
                    .iter()
                    .map(|value| (value.label(lang).to_string(), *value == window))
                    .collect(),
                |this, index, cx| this.set_monitor_window(MonitorWindow::ALL[index], cx),
                cx,
            )
        } else {
            let weak = weak.clone();
            Button::new("diagnostics-monitor-window")
                .secondary()
                .xsmall()
                .min_w(px(compact_toolbar_min_width()))
                .dropdown_caret(true)
                .label(window.label(lang))
                .dropdown_menu_with_anchor(gpui::Anchor::BottomRight, move |menu, _, _| {
                    MonitorWindow::ALL
                        .iter()
                        .fold(menu, |menu, value| {
                            let weak = weak.clone();
                            let value = *value;
                            menu.item(
                                PopupMenuItem::new(value.label(lang))
                                    .checked(value == window)
                                    .on_click(move |_, _, app| {
                                        let _ = weak.update(app, |this, cx| {
                                            this.set_monitor_window(value, cx)
                                        });
                                    }),
                            )
                        })
                })
                .into_any_element()
        };
        let interval_control: AnyElement = if inline {
            segmented_choice(
                "diagnostics-perf-interval",
                SampleInterval::ALL
                    .iter()
                    .map(|value| {
                        (
                            format!("{} {}", value.label(), pick(lang, "秒", "s")),
                            *value == interval,
                        )
                    })
                    .collect(),
                |_this, index, cx| {
                    perf::set_interval(SampleInterval::from_index(index));
                    cx.notify();
                },
                cx,
            )
        } else {
            let weak = weak.clone();
            Button::new("diagnostics-perf-interval")
                .secondary()
                .xsmall()
                .min_w(px(compact_toolbar_min_width()))
                .dropdown_caret(true)
                .label(format!("{} {}", interval.label(), pick(lang, "秒", "s")))
                .dropdown_menu_with_anchor(gpui::Anchor::BottomRight, move |menu, _, _| {
                    SampleInterval::ALL
                        .iter()
                        .fold(menu, |menu, value| {
                            let weak = weak.clone();
                            let value = *value;
                            menu.item(
                                PopupMenuItem::new(format!(
                                    "{} {}",
                                    value.label(),
                                    pick(lang, "秒", "s")
                                ))
                                .checked(value == interval)
                                .on_click(move |_, _, app| {
                                    let _ = weak.update(app, |this, cx| {
                                        perf::set_interval(value);
                                        cx.notify();
                                    });
                                }),
                            )
                        })
                })
                .into_any_element()
        };
        let pause = action_button(
            "diagnostics-monitor-pause",
            if paused {
                pick(lang, "恢复", "Resume")
            } else {
                pick(lang, "暂停", "Pause")
            },
            ButtonKind::Secondary,
            cx.listener(|this, _, _, cx| this.toggle_monitor_pause(cx)),
        );

        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_end()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_end()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(styled_text(
                                pick(lang, "监控对象", "Scope"),
                                TextKind::Tiny,
                                theme::MUTED(),
                                false,
                            ))
                            .child(target_control),
                    )
                    .child(
                        div()
                            .h(px(theme::typography().control_height()))
                            .flex()
                            .items_center()
                            .child(styled_text(pid_text, TextKind::Tiny, theme::TEXT(), false)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_end()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(styled_text(
                                pick(lang, "时间跨度", "History span"),
                                TextKind::Tiny,
                                theme::MUTED(),
                                false,
                            ))
                            .child(window_control),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(styled_text(
                                pick(lang, "帧采样间隔", "Frame sample interval"),
                                TextKind::Tiny,
                                theme::MUTED(),
                                false,
                            ))
                            .child(interval_control),
                    )
                    .child(pause),
            )
            .into_any_element()
    }

    /// One tile: dot + name and range on the first line, a large thin value
    /// with a small unit, a detail line, and a hairline trend at the bottom.
    fn monitor_tile(
        &self,
        spec: MonitorSeries,
        lang: Lang,
        game_missing: bool,
        paused: bool,
    ) -> AnyElement {
        let ui = &self.diagnostics_view;
        let points = &ui.monitor;
        let samples: Vec<ChartSample> = points
            .iter()
            .enumerate()
            .filter_map(|(index, point)| {
                ChartSample::from_point(
                    point,
                    spec.series,
                    spec.scope,
                    axis_label(points.len() - 1 - index, lang),
                )
            })
            .collect();
        let reading = tile_reading(spec, ui, lang, game_missing, paused, &samples);
        let (value, unit) = match reading.now.as_ref() {
            Some(now) => (now.value.clone(), now.unit),
            None => ("—".to_string(), ""),
        };
        let detail = reading
            .now
            .as_ref()
            .map(|now| now.secondary.clone())
            .or_else(|| reading.empty_reason.map(str::to_string))
            .unwrap_or_default();

        let chart: AnyElement = if samples.len() >= 2 {
            let mut chart = LineChart::new(samples.clone())
                .id(spec.id)
                .x(|point: &ChartSample| point.label.clone())
                .y(|point: &ChartSample| point.value)
                .stroke(Hsla::from(gpui::rgb(spec.color)))
                .linear()
                .grid(false)
                .x_axis(false)
                .y_axis(false)
                .y_padding(2.0, 2.0)
                .name(spec.name)
                .tooltip_value(move |point: &ChartSample, _value: f64| {
                    (spec.format)(point.value).into()
                })
                .appear(false);
            if let Some(ceiling) = spec.ceiling {
                chart = chart.y_domain(0.0, ceiling);
            }
            chart.into_any_element()
        } else {
            div().h_full().into_any_element()
        };

        let muted_note = detail.clone();
        let headline_size = monitor_headline_size(theme::typography().scale());
        div()
            .id(spec.id)
            .w_full()
            .min_w(px(0.0))
            .h_full()
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .pt_2()
            .pb_1()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .min_w(px(0.0))
                            .child(dot(spec.color, 5.0))
                            .child(
                                styled_text(spec.name, TextKind::Small, theme::TEXT(), false)
                                    .whitespace_nowrap(),
                            ),
                    )
                    .child(
                        styled_text(reading.range.clone(), TextKind::Tiny, theme::MUTED(), false)
                            .whitespace_nowrap(),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .gap_1()
                    .overflow_hidden()
                    .child(
                        styled_text(value, TextKind::Display, spec.value_color, false)
                            .text_size(px(headline_size))
                            .font_weight(FontWeight::LIGHT)
                            .line_height(px(headline_size))
                            .whitespace_nowrap(),
                    )
                    .child(
                        styled_text(unit, TextKind::Small, theme::MUTED(), false)
                            .whitespace_nowrap(),
                    ),
            )
            .child(
                styled_text(muted_note.clone(), TextKind::Tiny, theme::MUTED(), false)
                    .w_full()
                    .min_w_0()
                    .whitespace_normal(),
            )
            .child(div().w_full().flex_1().min_h(px(14.0)).child(chart))
            .into_any_element()
    }
}

/// The five tiles in display order. Names and counters are the panel's
/// contract; the scope only decides which readout each one uses.
fn monitor_specs(lang: Lang, scope: MonitorScope) -> [MonitorSeries; 5] {
    [
        MonitorSeries {
            id: "diagnostics-monitor-cpu",
            name: "CPU",
            color: theme::TEAL(),
            value_color: theme::TEXT(),
            series: MonitorMetric::Cpu,
            format: percent_format,
            ceiling: Some(100.0),
            scope,
            counter: "processor time",
        },
        MonitorSeries {
            id: "diagnostics-monitor-memory",
            name: pick(lang, "内存", "Memory"),
            color: theme::PURPLE(),
            value_color: theme::TEXT(),
            series: MonitorMetric::Memory,
            format: memory_format,
            ceiling: None,
            scope,
            counter: "working set / physical memory",
        },
        MonitorSeries {
            id: "diagnostics-monitor-disk",
            name: pick(lang, "磁盘", "Disk"),
            color: theme::GOLD(),
            value_color: theme::TEXT(),
            series: MonitorMetric::Disk,
            format: rate_format,
            ceiling: None,
            scope,
            counter: "disk read + write bytes/sec",
        },
        MonitorSeries {
            id: "diagnostics-monitor-network",
            name: pick(lang, "网络", "Network"),
            color: theme::GREEN(),
            value_color: theme::TEXT(),
            series: MonitorMetric::Network,
            format: rate_format,
            ceiling: None,
            scope,
            counter: "bytes received + sent/sec",
        },
        MonitorSeries {
            id: "diagnostics-monitor-gpu",
            name: "GPU",
            color: theme::RED(),
            value_color: theme::TEXT(),
            series: MonitorMetric::Gpu,
            format: percent_format,
            ceiling: Some(100.0),
            scope,
            counter: "GPU engine utilization",
        },
    ]
}

fn percent_format(value: f64) -> String {
    format!("{value:.0}%")
}

fn memory_format(value: f64) -> String {
    let (number, unit) = memory_parts(value.max(0.0) as u64);
    format!("{number} {unit}")
}

fn rate_format(value: f64) -> String {
    let (number, unit) = rate_parts(value);
    format!("{number} {unit}")
}

/// Builds the headline, range and missing-data reason from real state only.
fn tile_reading(
    spec: MonitorSeries,
    ui: &crate::ui::pages::diagnostics::DiagnosticsView,
    lang: Lang,
    game_missing: bool,
    paused: bool,
    samples: &[ChartSample],
) -> TileReading {
    let scope_missing = match spec.scope {
        MonitorScope::Machine => false,
        _ if game_missing => true,
        _ => ui.monitor_pid.is_none(),
    };
    if scope_missing {
        return TileReading {
            now: None,
            range: "—".to_string(),
            empty_reason: Some(if game_missing {
                pick(
                    lang,
                    "原因：游戏进程未运行",
                    "Reason: game process is not running",
                )
            } else {
                pick(
                    lang,
                    "原因：目标进程不可用",
                    "Reason: target process unavailable",
                )
            }),
        };
    }
    if spec.scope != MonitorScope::Machine && spec.series == MonitorMetric::Network {
        return TileReading {
            now: None,
            range: "—".to_string(),
            empty_reason: Some(pick(
                lang,
                "原因：Windows 无法按进程归因网络",
                "Reason: Windows cannot attribute network to one process",
            )),
        };
    }
    let peak = samples
        .iter()
        .map(|sample| sample.value)
        .fold(None::<f64>, |highest, value| {
            Some(highest.map_or(value, |current| current.max(value)))
        });
    let range = match spec.ceiling {
        Some(ceiling) => (spec.format)(ceiling),
        None => peak.map(spec.format).unwrap_or_else(|| "—".to_string()),
    };
    // `samples` keeps all older points while a counter is temporarily missing.
    // Only the newest sample may supply the live value; an older point remains
    // chart history and is never presented as current. Pausing freezes the
    // last real reading together with its history, as the toolbar promises.
    let latest = if paused {
        samples.last().map(|sample| sample.value)
    } else {
        ui.monitor.last().and_then(|point| {
            ChartSample::from_point(point, spec.series, spec.scope, String::new())
                .map(|sample| sample.value)
        })
    };
    if latest.is_none() {
        let reason = if paused && !ui.monitor.is_empty() {
            Some(MetricGap::AwaitingSample)
        } else {
            gap_for(spec, ui)
        };
        return TileReading {
            now: None,
            range: range.clone(),
            empty_reason: Some(gap_reason(reason, lang, paused)),
        };
    }
    let value = latest.unwrap_or_default();
    let (number, unit, secondary) = match (spec.series, spec.scope) {
        (MonitorMetric::Cpu, MonitorScope::Machine) => {
            let (number, unit) = percent_parts(value);
            (
                number,
                unit,
                pick(lang, "全部逻辑处理器", "all logical processors").to_string(),
            )
        }
        (MonitorMetric::Memory, MonitorScope::Machine) => {
            let (number, unit) = memory_parts(value as u64);
            let total = ui.system.memory_total_bytes.unwrap_or_default();
            let percent = if total > 0 {
                value / total as f64 * 100.0
            } else {
                0.0
            };
            (
                number,
                unit,
                format!(
                    "{percent:.0}% · {}",
                    pick(lang, "物理内存已用", "physical memory in use")
                ),
            )
        }
        (MonitorMetric::Disk, MonitorScope::Machine) => {
            let (number, unit) = rate_parts(value);
            (
                number,
                unit,
                format!(
                    "{} {} · {} {}",
                    format!("{:.0}", (ui.system.disk_read_bps.unwrap_or(0.0)) / 1024.0),
                    pick(lang, "KB/s 读", "KB/s read"),
                    format!("{:.0}", (ui.system.disk_write_bps.unwrap_or(0.0)) / 1024.0),
                    pick(lang, "KB/s 写", "KB/s write"),
                ),
            )
        }
        (MonitorMetric::Network, MonitorScope::Machine) => {
            let (number, unit) = rate_parts(value);
            (
                number,
                unit,
                format!(
                    "{} {} · {} {}",
                    rate_format(ui.system.net_recv_bps.unwrap_or(0.0)),
                    pick(lang, "收", "recv"),
                    rate_format(ui.system.net_send_bps.unwrap_or(0.0)),
                    pick(lang, "发", "send"),
                ),
            )
        }
        (MonitorMetric::Gpu, MonitorScope::Machine) => {
            let (number, unit) = percent_parts(value);
            (
                number,
                unit,
                ui.system
                    .gpu_dedicated_bytes
                    .map(|bytes| {
                        let (number, unit) = memory_parts(bytes);
                        format!("{number} {unit} {}", pick(lang, "显存", "VRAM"))
                    })
                    .unwrap_or_else(|| pick(lang, "显存不可用", "VRAM unavailable").to_string()),
            )
        }
        (MonitorMetric::Cpu, _) => {
            let (number, unit) = percent_parts(value);
            (
                number,
                unit,
                pick(lang, "目标进程", "target process").to_string(),
            )
        }
        (MonitorMetric::Memory, _) => {
            let (number, unit) = memory_parts(value as u64);
            (number, unit, pick(lang, "工作集", "working set").to_string())
        }
        (MonitorMetric::Disk, _) => {
            let (number, unit) = rate_parts(value);
            (
                number,
                unit,
                format!("{} {}", pick(lang, "读 + 写", "read + write"), ""),
            )
        }
        (MonitorMetric::Gpu, _) => {
            let (number, unit) = percent_parts(value);
            let memory = ui
                .process_gpu
                .and_then(|usage| usage.dedicated_bytes)
                .map(|bytes| {
                    let (number, unit) = memory_parts(bytes);
                    format!("{number} {unit}")
                })
                .unwrap_or_else(|| "—".to_string());
            (
                number,
                unit,
                format!("{memory} {}", pick(lang, "显存", "VRAM")),
            )
        }
        (MonitorMetric::Network, _) => (String::new(), "", String::new()),
    };
    TileReading {
        now: Some(MonitorReading {
            value: number,
            unit,
            secondary,
        }),
        range,
        empty_reason: None,
    }
}

fn gap_for(spec: MonitorSeries, ui: &crate::ui::pages::diagnostics::DiagnosticsView) -> Option<MetricGap> {
    if spec.series == MonitorMetric::Gpu {
        return if spec.scope == MonitorScope::Machine {
            machine_metric_gap(&ui.system, MonitorMetric::Gpu).or(ui.system_reason)
        } else {
            ui.process_gpu_gap
        };
    }
    if spec.scope == MonitorScope::Machine {
        return machine_metric_gap(&ui.system, spec.series).or(ui.system_reason);
    }
    if spec.scope != MonitorScope::Machine {
        return if ui.sample.is_none() {
            Some(MetricGap::TargetNotRunning)
        } else {
            ui.system_reason
        };
    }
    Some(ui.system_reason.unwrap_or(MetricGap::AwaitingSample))
}

fn gap_reason(gap: Option<MetricGap>, lang: Lang, paused: bool) -> &'static str {
    if paused {
        return pick(lang, "已暂停", "Paused");
    }
    match gap {
        Some(MetricGap::AwaitingSample) => {
            pick(lang, "原因：等待下一次采样", "Reason: waiting for the next sample")
        }
        Some(MetricGap::NoInstances) => pick(
            lang,
            "原因：系统未报告该计数器实例",
            "Reason: the system reports no counter instance",
        ),
        Some(MetricGap::TargetNotRunning) => {
            pick(lang, "原因：目标进程未运行", "Reason: target process is not running")
        }
        Some(MetricGap::ProcessScopeUnsupported) => pick(
            lang,
            "原因：无法按进程归因",
            "Reason: cannot attribute to one process",
        ),
        Some(MetricGap::CounterUnavailable) | None => pick(
            lang,
            "原因：系统计数器不可用",
            "Reason: system counter unavailable",
        ),
    }
}
