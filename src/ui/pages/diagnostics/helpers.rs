//! Stateless diagnostics formatting and overlay helpers.

use super::prelude::*;
use super::model::*;

pub(super) fn cache_display_name<'a>(name: &'a str, lang: Lang) -> &'a str {
    match name {
        "cache" => pick(lang, "下载缓存", "Download cache"),
        "thumbnails" => pick(lang, "缩略图缓存", "Thumbnail cache"),
        "workshop-cache" => pick(lang, "创意工坊缓存", "Workshop cache"),
        "updates" => pick(lang, "更新缓存", "Updates"),
        "logs" => pick(lang, "日志", "Logs"),
        _ => name,
    }
}

/// Thin adapter over the shared monospace factory: keeps the shared family
/// and adds this page's table sizes and status colours.
pub(super) fn page_mono(
    value: impl Into<SharedString>,
    kind: TextKind,
    color: u32,
    semibold: bool,
) -> Label {
    let typography = theme::typography();
    let size = match kind {
        TextKind::Display | TextKind::H1 => typography.title_size(),
        TextKind::H2 | TextKind::H3 => typography.section_size(),
        TextKind::Body => typography.body(),
        TextKind::Small => typography.table(),
        TextKind::Tiny | TextKind::Kicker => typography.helper(),
    };
    let label = mono_text(value)
        .text_size(px(size))
        .text_color(gpui::rgb(color));
    if semibold {
        label.font_semibold()
    } else {
        label
    }
}

/// Section title with an optional action on the right.
pub(super) fn section_head(title: &'static str, right: Option<AnyElement>) -> Div {
    let head = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .pb_2()
        .child(styled_text(title, TextKind::Small, theme::TEXT(), true));
    match right {
        Some(action) => head.child(action),
        None => head,
    }
}

/// Fixed-height stand-in that keeps the tile grid stable while a chart has no
/// data to draw.
pub(super) fn chart_placeholder(text: &'static str) -> AnyElement {
    div()
        .w_full()
        .h(px(84.0))
        .flex()
        .items_center()
        .justify_center()
        .child(styled_text(text, TextKind::Small, theme::MUTED(), false))
        .into_any_element()
}

/// One colored series entry under a multi-series chart.
pub(super) fn legend_item(color: u32, label: &'static str, value: Option<String>) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_1()
        .child(dot(color, 4.0))
        .child(styled_text(label, TextKind::Tiny, theme::MUTED(), false))
        .child(page_mono(
            value.unwrap_or_default(),
            TextKind::Tiny,
            theme::TEXT(),
            false,
        ))
}

/// An exclusive segmented control built from the official `ToggleGroup`.
///
/// `ToggleGroup::on_click` hands back a plain `App`, so the handler reaches the
/// page through a weak entity, the same way the settings page does it.
pub(super) fn segmented_choice(
    id: &'static str,
    options: Vec<(String, bool)>,
    on_pick: impl Fn(&mut AppView, usize, &mut Context<AppView>) + 'static,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let weak = cx.weak_entity();
    ToggleGroup::new(id)
        .single()
        .segmented()
        .xsmall()
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, (label, checked))| {
                    Toggle::new(format!("{id}-{index}"))
                        .label(label)
                        .checked(checked)
                }),
        )
        .on_click(move |states, _, app| {
            let Some(index) = states.iter().position(|checked| *checked) else {
                return;
            };
            let _ = weak.update(app, |this, cx| on_pick(this, index, cx));
        })
        .into_any_element()
}

/// Compact performance overlay for the shell's floating layer.
///
/// The shell decides whether it is shown. This only renders the current
/// snapshot and requests no frames, so it updates when the UI already draws.
#[allow(dead_code)]
pub(crate) fn performance_overlay(lang: Lang) -> AnyElement {
    let snapshot = perf::snapshot();
    let unavailable = pick(lang, "不可用", "n/a");
    let fps = if snapshot.is_idle() {
        pick(lang, "空闲", "Idle").to_string()
    } else {
        snapshot
            .fps
            .map(|value| format!("{value:.0}"))
            .unwrap_or_else(|| unavailable.to_string())
    };
    let ms = |value: Option<f64>| {
        value
            .map(|value| format!("{value:.1}"))
            .unwrap_or_else(|| unavailable.to_string())
    };
    div()
        .id("diagnostics-perf-overlay")
        .w(px(232.0))
        .flex()
        .flex_col()
        .px_3()
        .py_2()
        .bg(gpui::rgb(theme::SURFACE()))
        .border_1()
        .border_color(gpui::rgb(theme::BORDER()))
        .rounded_md()
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(styled_text(
                    pick(lang, "性能", "Performance"),
                    TextKind::Small,
                    theme::TEXT(),
                    true,
                ))
                .child(styled_text(
                    if snapshot.is_idle() {
                        pick(lang, "空闲", "Idle")
                    } else {
                        pick(lang, "采样中", "Sampling")
                    },
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                )),
        )
        .child(metric_line("FPS", fps, ""))
        .child(metric_line("P95", ms(snapshot.p95_ms), "ms"))
        .child(metric_line("P99", ms(snapshot.p99_ms), "ms"))
        .child(metric_line(
            pick(lang, "卡顿", "Jank"),
            snapshot.jank.to_string(),
            "",
        ))
        .child(metric_line(
            pick(lang, "后台任务", "Background"),
            snapshot.background_tasks.to_string(),
            "",
        ))
        .into_any_element()
}

/// One aligned metric line: label, right-aligned value and a unit column.
pub(super) fn metric_line(label: &'static str, value: String, unit: &'static str) -> Div {
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .py_1()
        .min_h(px(theme::typography().line_height()))
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(
            styled_text(label, TextKind::Small, theme::MUTED(), false)
                .flex_1()
                .min_w_0(),
        )
        .child(
            page_mono(value, TextKind::Small, theme::TEXT(), false)
                .w(px(72.0))
                .text_right(),
        )
        .child(page_mono(unit, TextKind::Tiny, theme::MUTED(), false).w(px(36.0)))
}


pub(super) fn compact_metric_cell(label: String, value: String, unit: String) -> Div {
    let card = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .justify_center()
        .gap_1()
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .bg(gpui::rgb(theme::SURFACE()))
        .child(styled_text(label, TextKind::Tiny, theme::MUTED(), false).min_w(px(0.0)))
        .child(
            div()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_baseline()
                .gap_1()
                .child(
                    page_mono(value, TextKind::Small, theme::TEXT(), false)
                        .whitespace_nowrap()
                        .min_w(px(0.0)),
                )
                .child(
                    page_mono(unit, TextKind::Tiny, theme::MUTED(), false)
                        .whitespace_nowrap(),
                ),
        );
    card
}

/// A wrapping grid of uniform-width readouts. A partial final row keeps the
/// same column width instead of stretching one value across the whole page;
/// the remaining space is intentionally left empty.
pub(super) fn compact_metric_grid(
    inner_width: f32,
    entries: Vec<(String, String, String)>,
) -> AnyElement {
    let columns = diagnostics_grid_columns(inner_width, theme::typography().scale());
    let cell_width = diagnostics_grid_cell_width(inner_width, columns);
    let mut rows = div().w_full().min_w(px(0.0)).flex().flex_col().gap_2();
    let mut entries = entries.into_iter();
    loop {
        let mut row = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_stretch()
            .gap_3();
        let mut in_row = 0;
        for (label, value, unit) in entries.by_ref().take(columns) {
            row = row.child(
                div()
                    .w(px(cell_width))
                    .min_w(px(0.0))
                    .flex_shrink_0()
                    .h_full()
                    .child(compact_metric_cell(label, value, unit)),
            );
            in_row += 1;
        }
        if in_row == 0 {
            break;
        }
        rows = rows.child(row);
    }
    rows.into_any_element()
}

/// Process detail grouped into small cards: memory, threads/handles, disk I/O
/// and startup. Each group carries its own labels so no figure relies on the
/// order or meaning of a neighbouring metric.
pub(super) fn compact_group_grid(
    inner_width: f32,
    groups: Vec<(String, Vec<(String, String, String)>)>,
) -> AnyElement {
    let columns = diagnostics_grid_columns(inner_width, theme::typography().scale());
    let cell_width = diagnostics_grid_cell_width(inner_width, columns);
    let mut rows = div().w_full().min_w(px(0.0)).flex().flex_col().gap_2();
    let mut groups = groups.into_iter();
    loop {
        let mut row = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_stretch()
            .gap_3();
        let mut in_row = 0;
        for (title, entries) in groups.by_ref().take(columns) {
            let mut card = div()
                .w(px(cell_width))
                .min_w(px(0.0))
                .flex_shrink_0()
                .h_full()
                .flex()
                .flex_col()
                .gap_1()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .bg(gpui::rgb(theme::SURFACE()))
                .child(styled_text(title, TextKind::Small, theme::TEXT(), true));
            for (label, value, unit) in entries {
                card = card.child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_baseline()
                        .gap_2()
                        .py_1()
                        .child(
                            styled_text(label, TextKind::Small, theme::MUTED(), false)
                                .flex_1()
                                .min_w(px(0.0)),
                        )
                        .child(
                            page_mono(value, TextKind::Small, theme::TEXT(), false)
                                .whitespace_nowrap(),
                        )
                        .child(
                            page_mono(unit, TextKind::Tiny, theme::MUTED(), false)
                                .whitespace_nowrap(),
                        ),
                );
            }
            row = row.child(card);
            in_row += 1;
        }
        if in_row == 0 {
            break;
        }
        rows = rows.child(row);
    }
    rows.into_any_element()
}

/// A small inline action for the one-line log summary. It has no flexible
/// width, so counts never squeeze the selected filename out of its cell.
pub(super) fn compact_metric_link(
    id: &'static str,
    label: &'static str,
    value: String,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .role(gpui_kit::accesskit::Role::Button)
        .aria_label(label.to_string())
        .accessibility_id(format!("diagnostics.{id}"))
        .flex()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .gap_1()
        .px_2()
        .py_1()
        .rounded_sm()
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(|style| style.border_color(gpui::rgb(theme::ACCENT_HOVER())))
        .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
        .on_click(on_click)
        .child(styled_text(label, TextKind::Tiny, theme::MUTED(), false).whitespace_nowrap())
        .child(
            page_mono(value, TextKind::Tiny, theme::ACCENT_HOVER(), false)
                .whitespace_nowrap(),
        )
        .into_any_element()
}

/// A metric line that opens the log view filtered by that level.
pub(super) fn metric_link(
    id: &'static str,
    label: &'static str,
    value: String,
    unit: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .role(gpui_kit::accesskit::Role::Button)
        .aria_label(label.to_string())
        .accessibility_id(format!("diagnostics.{id}"))
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .py_1()
        .min_h(px(theme::typography().line_height()))
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(|style| style.border_color(gpui::rgb(theme::ACCENT_HOVER())))
        .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
        .on_click(on_click)
        .child(
            styled_text(label, TextKind::Small, theme::MUTED(), false)
                .flex_1()
                .min_w_0(),
        )
        .child(
            page_mono(value, TextKind::Small, theme::ACCENT_HOVER(), false)
                .w(px(72.0))
                .text_right(),
        )
        .child(page_mono(unit, TextKind::Tiny, theme::MUTED(), false).w(px(36.0)))
        .into_any_element()
}

/// One environment row; the label column keeps the values aligned.
pub(super) fn env_row(label: &'static str, value: String, mono: bool) -> Div {
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_start()
        .gap_3()
        .py_1()
        .min_h(px(theme::typography().line_height()))
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(
            styled_text(label, TextKind::Small, theme::MUTED(), false)
                .w(px(96.0))
                .flex_shrink_0(),
        )
        .child(if mono {
            mono_text(value)
                .text_size(px(theme::typography().table()))
                .flex_1()
                .min_w_0()
                .into_any_element()
        } else {
            styled_text(value, TextKind::Small, theme::TEXT(), false)
                .flex_1()
                .min_w_0()
                .into_any_element()
        })
}

/// Splits a byte count into an aligned number and unit.
pub(super) fn format_size_parts(bytes: u64) -> (String, &'static str) {
    if bytes < 1024 {
        (format!("{bytes}"), "B")
    } else if bytes < 1024 * 1024 {
        (format!("{:.1}", bytes as f64 / 1024.0), "KB")
    } else if bytes < 1024 * 1024 * 1024 {
        (format!("{:.1}", bytes as f64 / (1024.0 * 1024.0)), "MB")
    } else {
        (
            format!("{:.2}", bytes as f64 / (1024.0 * 1024.0 * 1024.0)),
            "GB",
        )
    }
}

pub(super) fn format_size(bytes: u64) -> String {
    let (value, unit) = format_size_parts(bytes);
    format!("{value} {unit}")
}
