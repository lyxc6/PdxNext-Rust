use super::*;
use super::icons::achievement_icon;
use super::navigation::open_achievement_detail;
use super::state::Metrics;
use super::text::rarity_color;
use super::text::rarity_label;
use super::text::display_name;
use super::text::display_description;
use super::text::state_label;
use super::text::unlock_time_text;
use super::text::global_text;
use super::translation::maybe_auto_translate;


/// One achievement row in the icon list.
#[allow(clippy::too_many_arguments)]
pub(super) fn achievement_row(
    entry: AchievementEntry,
    index: usize,
    selected: bool,
    unknown: bool,
    masked: bool,
    lang: Lang,
    icons: &HashMap<String, PathBuf>,
    metrics: &Metrics,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let title = display_name(&entry, masked, lang);
    let description = display_description(&entry, masked, lang, DESCRIPTION_LIMIT);
    let (status_text, status_color, mark_color) = state_label(&entry, unknown, lang);
    let rarity = Rarity::from_global_percent(entry.global_percent);
    // A masked hidden row must not hint at its real state through time or
    // rate text either; both stay placeholders until explicit reveal.
    let time_text = if masked {
        "…".to_string()
    } else {
        unlock_time_text(&entry)
    };
    let global = if masked {
        "…".to_string()
    } else {
        global_text(&entry)
    };
    let icon = achievement_icon(&entry, masked, icons, metrics.icon);
    let has_time = !masked && entry.unlock_time.is_some();

    ListItem::new(("achievement-row", index))
        .selected(selected)
        .accessibility_label(title.clone())
        .accessibility_id(format!("achievements.row.{index}"))
        .w_full()
        .h(px(metrics.height))
        .px_2()
        .py_1()
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .on_click({
            let api_name = entry.api_name.clone();
            let description = entry.description.clone();
            cx.listener(move |this, _, _, cx| {
                this.achievement_selected = Some(api_name.clone());
                open_achievement_detail(&api_name, cx);
                maybe_auto_translate(this, &api_name, &description, masked, cx);
                cx.notify();
            })
        })
        .child(
            div()
                .w_full()
                .h_full()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(2.0))
                        .h(px((metrics.height - 10.0).max(8.0)))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(gpui::rgb(if selected {
                            theme::ACCENT()
                        } else {
                            theme::BG()
                        })),
                )
                .child(icon)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .overflow_hidden()
                        .child(styled_text(title, TextKind::Small, theme::TEXT(), true))
                        .when(!description.is_empty(), |this| {
                            this.child(
                                styled_text(
                                    description,
                                    TextKind::Tiny,
                                    theme::MUTED(),
                                    false,
                                )
                                .line_clamp(1),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(dot(mark_color, metrics.mark))
                                .child(styled_text(
                                    status_text,
                                    TextKind::Tiny,
                                    status_color,
                                    false,
                                )),
                        ),
                )
                .child(
                    div()
                        .w(px(metrics.time))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .child(styled_text(
                            time_text,
                            TextKind::Tiny,
                            if has_time { theme::TEXT() } else { theme::MUTED() },
                            false,
                        )),
                )
                .child(
                    div()
                        .w(px(metrics.global))
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap_1()
                        .child(styled_text(global, TextKind::Tiny, theme::MUTED(), false))
                        .when(!masked, |this| {
                            this.child(styled_text(
                                rarity_label(rarity, lang).to_string(),
                                TextKind::Tiny,
                                rarity_color(rarity),
                                false,
                            ))
                        }),
                ),
        )
        .into_any_element()
}

/// One card of the collection wall.
pub(super) fn wall_tile(
    entry: AchievementEntry,
    index: usize,
    selected: bool,
    masked: bool,
    lang: Lang,
    icons: &HashMap<String, PathBuf>,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let api_name = entry.api_name.clone();
    let title = display_name(&entry, masked, lang);
    let rarity = Rarity::from_global_percent(entry.global_percent);
    let icon = achievement_icon(&entry, masked, icons, COLUMN_ICON);
    // Hover/focus text carries the visible name only. Screen readers and the
    // tooltip must never receive masked hidden text through the raw entry.
    let tooltip = if masked || entry.name.trim().is_empty() {
        title.clone()
    } else {
        entry.name.clone()
    };
    div()
        .id(format!("achievement-wall-{index}"))
        .role(gpui_kit::accesskit::Role::Button)
        .aria_label(title.clone())
        .accessibility_id(format!("achievements.wall.{index}"))
        .tab_index(0)
        .cursor_pointer()
        .w(px(168.0))
        // Tall enough for the 56 DIP icon, a two-line name and the rarity.
        .h(px(152.0))
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(gpui::rgb(if selected {
            theme::ACCENT()
        } else {
            theme::BORDER_SOFT()
        }))
        .bg(gpui::rgb(if selected {
            theme::SELECTED()
        } else {
            theme::SURFACE()
        }))
        .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .on_click({
            let description = entry.description.clone();
            cx.listener(move |this, _, _, cx| {
                this.achievement_selected = Some(api_name.clone());
                open_achievement_detail(&api_name, cx);
                maybe_auto_translate(this, &api_name, &description, masked, cx);
                cx.notify();
            })
        })
        .child(icon)
        .child(
            div().text_center().child(
                styled_text(title, TextKind::Tiny, theme::TEXT(), false).line_clamp(2),
            ),
        )
        .child(if masked {
            styled_text(
                pick(lang, "隐藏成就", "Hidden"),
                TextKind::Tiny,
                theme::MUTED(),
                false,
            )
        } else {
            styled_text(
                rarity_label(rarity, lang).to_string(),
                TextKind::Tiny,
                rarity_color(rarity),
                false,
            )
        })
        .into_any_element()
}
