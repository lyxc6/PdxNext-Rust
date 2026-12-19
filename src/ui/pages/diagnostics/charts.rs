use super::prelude::*;
use super::helpers::*;
use super::model::*;

impl AppView {
    /// Compact process monitor: target and window controls, then a 2×2 grid
    /// of metric charts driven by one shared sample list. A narrow window
    /// stacks the same tiles in one column.
    pub(super) fn render_monitor(
        &mut self,
        lang: Lang,
        two_columns: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = &self.diagnostics_view;
        let target = ui.monitor_target;
        let window = ui.monitor_window;
        let paused = ui.monitor_paused;
        let available = match target {
            MonitorTarget::Launcher => true,
            MonitorTarget::Game => self.active_game().is_some(),
        };
        let reduced = self.prefs.reduced_motion;

        let target_control = segmented_choice(
            "diagnostics-monitor-target",
            vec![
                (
                    pick(lang, "启动器", "Launcher").to_string(),
                    target == MonitorTarget::Launcher,
                ),
                (
                    pick(lang, "当前游戏", "Game").to_string(),
                    target == MonitorTarget::Game,
                ),
            ],
            |this, index, cx| {
                this.set_monitor_target(
                    if index == 0 {
                        MonitorTarget::Launcher
                    } else {
                        MonitorTarget::Game
                    },
                    cx,
                );
            },
            cx,
        );
        let window_control = segmented_choice(
            "diagnostics-monitor-window",
            MonitorWindow::ALL
                .iter()
                .map(|value| (value.label(lang).to_string(), *value == window))
                .collect(),
            |this, index, cx| this.set_monitor_window(MonitorWindow::ALL[index], cx),
            cx,
        );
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

        let source = match target {
            MonitorTarget::Launcher => {
                pick(lang, "监控对象：启动器进程", "Monitoring: launcher process").to_string()
            }
            MonitorTarget::Game => match self.active_game() {
                Some(game) => format!(
                    "{}{}",
                    pick(lang, "监控对象：", "Monitoring: "),
                    game.display_name
                ),
                None => pick(lang, "监控对象：未选择游戏", "Monitoring: no game selected")
                    .to_string(),
            },
        };
        let source = if paused {
            format!("{source} · {}", pick(lang, "已暂停", "Paused"))
        } else {
            source
        };

        let specs = [
            MonitorSeries {
                id: "diagnostics-monitor-cpu",
                heading: "CPU",
                title: "CPU",
                primary: |point| point.cpu.map(|value| value as f64),
                primary_color: theme::ACCENT(),
                secondary: None,
                format: monitor_percent,
                ceiling: Some(100.0),
            },
            MonitorSeries {
                id: "diagnostics-monitor-memory",
                heading: pick(lang, "内存", "Memory"),
                title: pick(lang, "工作集", "Working set"),
                primary: |point| point.memory.map(|value| value as f64),
                primary_color: theme::TEAL(),
                secondary: None,
                format: monitor_bytes,
                ceiling: None,
            },
            MonitorSeries {
                id: "diagnostics-monitor-disk",
                heading: pick(lang, "磁盘读写", "Disk I/O"),
                title: pick(lang, "读取", "Read"),
                primary: |point| point.read_bps.map(|value| value as f64),
                primary_color: theme::GREEN(),
                secondary: Some(MonitorSecondary {
                    title: pick(lang, "写入", "Write"),
                    value: |point| point.write_bps.map(|value| value as f64),
                    color: theme::PURPLE(),
                }),
                format: monitor_rate,
                ceiling: None,
            },
            MonitorSeries {
                id: "diagnostics-monitor-threads",
                heading: pick(lang, "线程与句柄", "Threads & handles"),
                title: pick(lang, "线程", "Threads"),
                primary: |point| point.threads.map(|value| value as f64),
                primary_color: theme::ACCENT_HOVER(),
                secondary: Some(MonitorSecondary {
                    title: pick(lang, "句柄", "Handles"),
                    value: |point| point.handles.map(|value| value as f64),
                    color: theme::PURPLE(),
                }),
                format: monitor_count,
                ceiling: None,
            },
        ];
        let tiles: Vec<AnyElement> = specs
            .into_iter()
            .map(|spec| self.monitor_tile(spec, lang, available, reduced))
            .collect();

        let mut grid = div().w_full().flex().flex_col().gap_2();
        if !two_columns {
            for tile in tiles {
                grid = grid.child(tile);
            }
        } else {
            let mut tiles = tiles.into_iter();
            while let (Some(left), Some(right)) = (tiles.next(), tiles.next()) {
                grid = grid.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_stretch()
                        .gap_2()
                        .child(div().flex_1().min_w(px(0.0)).child(left))
                        .child(div().flex_1().min_w(px(0.0)).child(right)),
                );
            }
        }

        // Business motion comes from the shared motion module: a short fade
        // and 4 DIP slide whenever the target, window or pause state changes.
        // The slot key keeps ordinary data updates from replaying it, and the
        // animate wrapper stops requesting frames once it leaves the tree.
        let resolution = crate::ui::motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        );
        let key = MotionSlot::key(
            "diagnostics-monitor",
            (target == MonitorTarget::Game, window.seconds(), paused),
        );
        let run = self.diagnostics_view.motion.advance(key, 1.0);
        let grid = run.animate(
            MotionSpec::preset(MotionPreset::Quick),
            resolution,
            grid,
            |grid, value| grid.opacity(value),
        );

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(section_head(pick(lang, "性能监控", "Performance monitor"), None))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(target_control)
                    .child(window_control)
                    .child(pause),
            )
            .child(styled_text(source, TextKind::Tiny, theme::MUTED(), false))
            .child(grid)
            .into_any_element()
    }

    /// One metric tile: heading, current value, chart and an optional legend.
    pub(super) fn monitor_tile(
        &self,
        spec: MonitorSeries,
        lang: Lang,
        available: bool,
        reduced: bool,
    ) -> AnyElement {
        let ui = &self.diagnostics_view;
        let points = &ui.monitor;
        // Every chart keeps one point per sample so all four share the same x
        // timeline. A counter that is momentarily missing holds its last
        // value; the leading gap repeats the first known value.
        let mut held_primary = points.iter().find_map(|point| (spec.primary)(point));
        let mut held_secondary = spec
            .secondary
            .and_then(|series| points.iter().find_map(|point| (series.value)(point)));
        let mut samples = Vec::with_capacity(points.len());
        for (index, point) in points.iter().enumerate() {
            if let Some(value) = (spec.primary)(point) {
                held_primary = Some(value);
            }
            if let Some(series) = spec.secondary {
                if let Some(value) = (series.value)(point) {
                    held_secondary = Some(value);
                }
            }
            let Some(primary) = held_primary else {
                continue;
            };
            let secondary = if spec.secondary.is_some() {
                held_secondary
            } else {
                None
            };
            samples.push(ChartSample {
                label: axis_label(points.len() - 1 - index, lang),
                primary,
                secondary,
            });
        }
        // The readout follows the newest sample attempt, not the newest point
        // the chart could draw: after the process exits the line keeps its
        // history, while the value must say it is unavailable.
        let latest = points.last().and_then(|point| (spec.primary)(point));
        let latest_secondary = points
            .last()
            .and_then(|point| spec.secondary.and_then(|series| (series.value)(point)));
        let readout = latest
            .map(|value| (spec.format)(value))
            .unwrap_or_else(|| pick(lang, "不可用", "n/a").to_string());

        let chart: AnyElement = if !available {
            chart_placeholder(pick(
                lang,
                "不可用：未找到目标进程",
                "Unavailable: target process not found",
            ))
        } else if samples.is_empty() {
            chart_placeholder(if ui.monitor_paused {
                pick(lang, "已暂停", "Paused")
            } else if ui.sample.is_none() {
                pick(lang, "正在采样…", "Sampling…")
            } else if ui.sample.map_or(false, |sample| sample.is_available()) {
                pick(lang, "不可用", "Unavailable")
            } else {
                pick(
                    lang,
                    "不可用：未找到目标进程",
                    "Unavailable: target process not found",
                )
            })
        } else {
            let window = ui.monitor_window.seconds();
            let generation = ui.lifecycle;
            let primary = Hsla::from(gpui::rgb(spec.primary_color));
            let headroom = if spec.ceiling.is_some() { 0.0 } else { 0.12 };
            let mut chart = AreaChart::new(samples)
                .id(spec.id)
                .x(|point: &ChartSample| point.label.clone())
                .y(|point: &ChartSample| point.primary)
                .stroke(primary)
                .fill(primary.opacity(0.12))
                .name(spec.title)
                .linear()
                .grid(true)
                .x_axis(true)
                .y_axis(true)
                .x_tick_count(4)
                .y_tick_count(3)
                // No bottom padding: a zero-based metric must not show a
                // negative tick. A pinned CPU domain gets no headroom either,
                // so it cannot read 100.2 %.
                .y_padding(headroom, 0.0)
                .y_tick_format(move |value| {
                    let value = match spec.ceiling {
                        Some(max) => value.clamp(0.0, max),
                        None => value.max(0.0),
                    };
                    (spec.format)(value)
                })
                .tooltip_value(
                    move |_point: &ChartSample, _series: usize, value: f64| {
                        (spec.format)(value).into()
                    },
                )
                .appear(!reduced)
                // Chart switching animates through the Kit's own appear
                // transition, keyed by window and sampling generation.
                .appear_key((spec.id, window, generation));
            if let Some(ceiling) = spec.ceiling {
                chart = chart.y_domain(0.0, ceiling);
            }
            if let Some(secondary) = spec.secondary {
                let color = Hsla::from(gpui::rgb(secondary.color));
                chart = chart
                    .y(move |point: &ChartSample| point.secondary.unwrap_or(0.0))
                    .stroke(color)
                    .fill(color.opacity(0.10))
                    .name(secondary.title);
            }
            div().w_full().h(px(84.0)).child(chart).into_any_element()
        };

        let legend = spec.secondary.map(|secondary| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .child(legend_item(
                    spec.primary_color,
                    spec.title,
                    latest.map(|value| (spec.format)(value)),
                ))
                .child(legend_item(
                    secondary.color,
                    secondary.title,
                    latest_secondary.map(|value| (spec.format)(value)),
                ))
        });

        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .py_2()
            .border_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .rounded_md()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(styled_text(spec.heading, TextKind::Small, theme::MUTED(), false))
                    .child(
                        page_mono(readout, TextKind::Small, theme::TEXT(), false).text_right(),
                    ),
            )
            .child(chart)
            .when_some(legend, |this, legend| this.child(legend))
            .into_any_element()
    }
}
