use crate::ui::pages::shared_page::{segment_item, segmented_group};
use super::*;
use super::header::HeaderData;
use super::preferences::queue_page_preferences;
use super::state::AchievementView;
use super::state::WallScope;
use super::state::AchievementsPage;
use super::state::Metrics;


/// The search, filter, rarity, sort and view controls.
pub(super) fn achievement_controls(
    app: &mut AppView,
    window: &mut Window,
    cx: &mut Context<AppView>,
    data: &HeaderData,
) -> Div {
    use crate::achievements::AchievementFilter;

    let lang = data.lang;
    let tight = data.tight;
    let filter = &data.filter;
    let typography = theme::typography();

    let filter_group = segmented_group("achievement-filters")
        .children(
            [
                (AchievementFilter::All, pick(lang, "全部", "All")),
                (
                    AchievementFilter::Unlocked,
                    pick(lang, "已解锁", "Unlocked"),
                ),
                (AchievementFilter::Locked, pick(lang, "未解锁", "Locked")),
                (AchievementFilter::Unknown, pick(lang, "未知", "Unknown")),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (value, label))| {
                segment_item(("achievement-filter", index), *filter == value)
                    .label(label)
            }),
        )
        .on_click(cx.listener(|this, states: &Vec<bool>, _, cx| {
            let Some(index) = states.iter().position(|checked| *checked) else {
                return;
            };
            let next_filter = match index {
                0 => AchievementFilter::All,
                1 => AchievementFilter::Unlocked,
                2 => AchievementFilter::Locked,
                3 => AchievementFilter::Unknown,
                _ => return,
            };
            this.set_achievement_filter(next_filter.clone(), cx);
            queue_page_preferences(cx, &next_filter);
        }));

    let weak = cx.weak_entity();
    let sort_options = [
        AchievementSort::Default,
        AchievementSort::RarityRarest,
        AchievementSort::RarityCommonest,
        AchievementSort::UnlockNewest,
        AchievementSort::UnlockOldest,
        AchievementSort::Name,
        AchievementSort::LockedFirst,
    ];
    let sort_items: Vec<crate::ui::shared::SelectOption> = sort_options
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            crate::ui::shared::SelectOption::new(
                index.to_string(),
                match lang {
                    Lang::Zh => value.label_zh(),
                    Lang::En => value.label_en(),
                },
            )
        })
        .collect();
    let sort_selected = sort_options
        .iter()
        .position(|value| *value == data.sort)
        .map(|index| index.to_string());
    let sort_button = crate::ui::shared::kit_select(
        &app.selects,
        "achievement-sort",
        sort_items,
        sort_selected,
        window,
        cx,
        move |value, this, _, cx| {
            if let Ok(index) = value.parse::<usize>() {
                if let Some(sort) = sort_options.get(index).copied() {
                    let filter = this.achievement_filter.clone();
                    cx.update_global::<AchievementsPage, _>(|state, _| state.sort = sort);
                    queue_page_preferences(cx, &filter);
                    cx.notify();
                }
            }
        },
    )
    .min_w(px(132.0))
    .accessibility_label(pick(lang, "成就排序", "Achievement sort"));

    let rarity_options = [
        RarityFilter::All,
        RarityFilter::Common,
        RarityFilter::Uncommon,
        RarityFilter::Rare,
        RarityFilter::VeryRare,
        RarityFilter::Legendary,
        RarityFilter::Unknown,
    ];
    let rarity_items: Vec<crate::ui::shared::SelectOption> = rarity_options
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            crate::ui::shared::SelectOption::new(
                index.to_string(),
                match lang {
                    Lang::Zh => value.label_zh(),
                    Lang::En => value.label_en(),
                },
            )
        })
        .collect();
    let rarity_selected = rarity_options
        .iter()
        .position(|value| *value == data.rarity)
        .map(|index| index.to_string());
    let rarity_button = crate::ui::shared::kit_select(
        &app.selects,
        "achievement-rarity",
        rarity_items,
        rarity_selected,
        window,
        cx,
        move |value, this, _, cx| {
            if let Ok(index) = value.parse::<usize>() {
                if let Some(rarity) = rarity_options.get(index).copied() {
                    let filter = this.achievement_filter.clone();
                    cx.update_global::<AchievementsPage, _>(|state, _| state.rarity = rarity);
                    queue_page_preferences(cx, &filter);
                    cx.notify();
                }
            }
        },
    )
    .min_w(px(112.0))
    .accessibility_label(pick(lang, "成就稀有度", "Achievement rarity"));

    let wall_scope_group = segmented_group("achievement-wall-scope")
        .children(
            [
                (WallScope::Unlocked, pick(lang, "已解锁", "Unlocked")),
                (WallScope::All, pick(lang, "全部", "All")),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (value, label))| {
                segment_item(("achievement-wall-scope-toggle", index), value == data.wall_scope)
                    .label(label)
            }),
        )
        .on_click(cx.listener(|this, states: &Vec<bool>, _, cx| {
            let Some(index) = states.iter().position(|checked| *checked) else {
                return;
            };
            let scope = if index == 1 {
                WallScope::All
            } else {
                WallScope::Unlocked
            };
            let filter = this.achievement_filter.clone();
            cx.update_global::<AchievementsPage, _>(|state, _| state.wall_scope = scope);
            queue_page_preferences(cx, &filter);
            cx.notify();
        }));

    // In a narrow window (< 1040 DIP) the secondary controls collapse into a
    // compact Popover with official GroupBox, Select and Checkbox controls.
    let overflow_rarity_state = crate::ui::shared::kit_select_state(
        &app.selects,
        "achievement-overflow-rarity",
        rarity_options
            .into_iter()
            .enumerate()
            .map(|(index, value)| {
                crate::ui::shared::SelectOption::new(
                    index.to_string(),
                    match lang {
                        Lang::Zh => value.label_zh(),
                        Lang::En => value.label_en(),
                    },
                )
            })
            .collect(),
        rarity_options
            .iter()
            .position(|value| *value == data.rarity)
            .map(|index| index.to_string()),
        window,
        cx,
        move |value, this, _, cx| {
            if let Ok(index) = value.parse::<usize>() {
                if let Some(rarity) = rarity_options.get(index).copied() {
                    let filter = this.achievement_filter.clone();
                    cx.update_global::<AchievementsPage, _>(|state, _| state.rarity = rarity);
                    queue_page_preferences(cx, &filter);
                    cx.notify();
                }
            }
        },
    );
    let overflow_sort_state = crate::ui::shared::kit_select_state(
        &app.selects,
        "achievement-overflow-sort",
        sort_options
            .into_iter()
            .enumerate()
            .map(|(index, value)| {
                crate::ui::shared::SelectOption::new(
                    index.to_string(),
                    match lang {
                        Lang::Zh => value.label_zh(),
                        Lang::En => value.label_en(),
                    },
                )
            })
            .collect(),
        sort_options
            .iter()
            .position(|value| *value == data.sort)
            .map(|index| index.to_string()),
        window,
        cx,
        move |value, this, _, cx| {
            if let Ok(index) = value.parse::<usize>() {
                if let Some(sort) = sort_options.get(index).copied() {
                    let filter = this.achievement_filter.clone();
                    cx.update_global::<AchievementsPage, _>(|state, _| state.sort = sort);
                    queue_page_preferences(cx, &filter);
                    cx.notify();
                }
            }
        },
    );
    let wall_scopes = [WallScope::Unlocked, WallScope::All];
    let overflow_wall_state = crate::ui::shared::kit_select_state(
        &app.selects,
        "achievement-overflow-wall-scope",
        wall_scopes
            .into_iter()
            .enumerate()
            .map(|(index, value)| {
                crate::ui::shared::SelectOption::new(
                    index.to_string(),
                    match value {
                        WallScope::Unlocked => pick(lang, "仅已解锁", "Unlocked only"),
                        WallScope::All => pick(lang, "全部", "All"),
                    },
                )
            })
            .collect(),
        wall_scopes
            .iter()
            .position(|value| *value == data.wall_scope)
            .map(|index| index.to_string()),
        window,
        cx,
        move |value, this, _, cx| {
            if let Ok(index) = value.parse::<usize>() {
                if let Some(scope) = wall_scopes.get(index).copied() {
                    let filter = this.achievement_filter.clone();
                    cx.update_global::<AchievementsPage, _>(|state, _| state.wall_scope = scope);
                    queue_page_preferences(cx, &filter);
                    cx.notify();
                }
            }
        },
    );
    let view = data.view;
    let only_tracked = data.only_tracked;
    let only_hidden = data.only_hidden;
    let overflow = gpui_kit::component::popover::Popover::new("achievement-overflow")
        .anchor(Anchor::TopRight)
        .trigger(
            crate::ui::shared::kit_button("achievement-overflow-trigger", ButtonKind::Secondary)
                .label(pick(lang, "筛选", "Filters"))
                .min_w(px(88.0)),
        )
        .content(move |_, _, _| {
            use gpui_kit::component::checkbox::Checkbox;
            use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
            use gpui_kit::component::select::Select;
            use gpui_kit::component::Sizable as _;
            let mut filter_group = GroupBox::new()
                .outline()
                .title(pick(lang, "筛选与排序", "Filter & sort"))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(styled_text(
                            pick(lang, "稀有度", "Rarity"),
                            TextKind::Tiny,
                            theme::MUTED(),
                            false,
                        ))
                        .child(
                            Select::new(&overflow_rarity_state)
                                .id("achievement-overflow-rarity-select")
                                .small()
                                .w_full()
                                .accessibility_label(pick(lang, "稀有度", "Rarity")),
                        )
                        .child(styled_text(
                            pick(lang, "排序", "Sort"),
                            TextKind::Tiny,
                            theme::MUTED(),
                            false,
                        ))
                        .child(
                            Select::new(&overflow_sort_state)
                                .id("achievement-overflow-sort-select")
                                .small()
                                .w_full()
                                .accessibility_label(pick(lang, "排序", "Sort")),
                        ),
                );
            if view == AchievementView::Wall {
                filter_group = filter_group.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .pt_2()
                        .child(styled_text(
                            pick(lang, "收藏墙范围", "Wall scope"),
                            TextKind::Tiny,
                            theme::MUTED(),
                            false,
                        ))
                        .child(
                            Select::new(&overflow_wall_state)
                                .id("achievement-overflow-wall-scope-select")
                                .small()
                                .w_full()
                                .accessibility_label(pick(lang, "收藏墙范围", "Wall scope")),
                        ),
                );
            }
            let weak_tracked = weak.clone();
            let weak_hidden = weak.clone();
            let options_group = GroupBox::new()
                .outline()
                .title(pick(lang, "显示选项", "Display options"))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            Checkbox::new("achievement-overflow-tracked")
                                .label(pick(lang, "仅已追踪", "Tracked only"))
                                .checked(only_tracked)
                                .on_click(move |_, _, app| {
                                    let _ = weak_tracked.update(app, |this, cx| {
                                        cx.update_global::<AchievementsPage, _>(|state, _| {
                                            state.only_tracked = !state.only_tracked
                                        });
                                        let filter = this.achievement_filter.clone();
                                        queue_page_preferences(cx, &filter);
                                        cx.notify();
                                    });
                                }),
                        )
                        .child(
                            Checkbox::new("achievement-overflow-hidden")
                                .label(pick(lang, "仅隐藏", "Hidden only"))
                                .checked(only_hidden)
                                .on_click(move |_, _, app| {
                                    let _ = weak_hidden.update(app, |this, cx| {
                                        cx.update_global::<AchievementsPage, _>(|state, _| {
                                            state.only_hidden = !state.only_hidden
                                        });
                                        let filter = this.achievement_filter.clone();
                                        queue_page_preferences(cx, &filter);
                                        cx.notify();
                                    });
                                }),
                        ),
                );
            div()
                .w(px(248.0))
                .flex()
                .flex_col()
                .gap_3()
                .child(filter_group)
                .child(options_group)
        });

    let ach_suggest_items: Vec<SuggestItem> = app
        .achievements_state
        .as_ref()
        .map(|state| {
            state
                .entries
                .iter()
                .map(|entry| {
                    SuggestItem::new(
                        entry.name.clone(),
                        pick(lang, "成就", "Achievement"),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let ach_repo = app
        .app_data
        .as_ref()
        .map(|d| d.repos().search_history.clone());
    let ach_suggest = search_suggest_state(
        &app.search_suggests,
        "achievements",
        &app.achievement_input,
        ach_repo,
        ach_suggest_items,
        lang,
        window,
        cx,
        None,
    );
    let mut row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .min_w_0()
        .child(
            div()
                .w(px(230.0))
                .min_w(px(196.0))
                .flex_shrink(1.0)
                .child(
                    Input::new(&app.achievement_input)
                        .list(&ach_suggest)
                        .w_full()
                        .h(px(typography.control_height())),
                ),
        )
        .child(filter_group);
    let tracked_chip = filter_chip(
            "achievement-only-tracked",
            pick(lang, "追踪", "Tracked"),
            data.only_tracked,
            cx.listener(|this, _, _, cx| {
                cx.update_global::<AchievementsPage, _>(|state, _| {
                    state.only_tracked = !state.only_tracked
                });
                let filter = this.achievement_filter.clone();
                queue_page_preferences(cx, &filter);
                cx.notify();
            }),
        );
    let hidden_chip = filter_chip(
            "achievement-only-hidden",
            pick(lang, "隐藏", "Hidden"),
            data.only_hidden,
            cx.listener(|this, _, _, cx| {
                cx.update_global::<AchievementsPage, _>(|state, _| {
                    state.only_hidden = !state.only_hidden
                });
                let filter = this.achievement_filter.clone();
                queue_page_preferences(cx, &filter);
                cx.notify();
            }),
        );
    if tight {
        row = row.child(overflow);
    } else {
        row = row
            .child(rarity_button)
            .child(sort_button)
            .child(tracked_chip)
            .child(hidden_chip);
        if data.view == AchievementView::Wall {
            row = row.child(wall_scope_group);
        }
    }
    row.child(div().flex_1().min_w(px(8.0)))
        .child(styled_text(
            format!(
                "{} {}",
                pick(lang, "显示", "Showing"),
                data.filtered_len
            ),
            TextKind::Tiny,
            theme::MUTED(),
            false,
        ))
        .when_some(data.info_note.clone(), |this, note| {
            this.child(
                div()
                    .id("achievement-source-info")
                    .flex_shrink_0()
                    .tooltip(move |window, cx| Tooltip::new(note.clone()).build(window, cx))
                    .child(styled_text("ⓘ", TextKind::Tiny, theme::MUTED(), false)),
            )
        })
}

/// The fixed column labels above the scrolling achievement list.
pub(super) fn achievement_column_header(lang: Lang, metrics: &Metrics) -> Div {
    div()
        .w_full()
        .h(px(28.0))
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .px_2()
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(div().w(px(2.0)).flex_shrink_0())
        .child(div().w(px(metrics.icon)).flex_shrink_0())
        .child(div().flex_1().min_w_0().child(styled_text(
            pick(lang, "成就", "Achievement"),
            TextKind::Tiny,
            theme::MUTED(),
            false,
        )))
        .child(
            div()
                .w(px(metrics.time))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .child(styled_text(
                    pick(lang, "解锁时间", "Unlocked at"),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                )),
        )
        .child(
            div()
                .w(px(metrics.global))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .child(styled_text(
                    pick(lang, "全球", "Global"),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                )),
        )
}
