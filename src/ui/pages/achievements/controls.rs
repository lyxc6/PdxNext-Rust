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
    cx: &mut Context<AppView>,
    data: &HeaderData,
) -> Div {
    use crate::achievements::AchievementFilter;

    let lang = data.lang;
    let tight = data.tight;
    let filter = &data.filter;
    let typography = theme::typography();

    let filter_group = ToggleGroup::new("achievement-filters")
        .single()
        .segmented()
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
                Toggle::new(("achievement-filter", index))
                    .label(label)
                    .checked(*filter == value)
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

    let view_group = ToggleGroup::new("achievement-view")
        .single()
        .segmented()
        .children(
            [
                (AchievementView::List, pick(lang, "列表", "List")),
                (AchievementView::Wall, pick(lang, "收藏墙", "Wall")),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (value, label))| {
                Toggle::new(("achievement-view-toggle", index))
                    .label(label)
                    .checked(value == data.view)
            }),
        )
        .on_click(cx.listener(|this, states: &Vec<bool>, _, cx| {
            let Some(index) = states.iter().position(|checked| *checked) else {
                return;
            };
            let view = if index == 1 {
                AchievementView::Wall
            } else {
                AchievementView::List
            };
            let filter = this.achievement_filter.clone();
            cx.update_global::<AchievementsPage, _>(|state, _| state.view = view);
            queue_page_preferences(cx, &filter);
            cx.notify();
        }));

    let wall_scope_group = ToggleGroup::new("achievement-wall-scope")
        .single()
        .segmented()
        .children(
            [
                (WallScope::Unlocked, pick(lang, "已解锁", "Unlocked")),
                (WallScope::All, pick(lang, "全部", "All")),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (value, label))| {
                Toggle::new(("achievement-wall-scope-toggle", index))
                    .label(label)
                    .checked(value == data.wall_scope)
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

    let weak = cx.weak_entity();
    let sort_label = match lang {
        Lang::Zh => data.sort.label_zh(),
        Lang::En => data.sort.label_en(),
    };
    let sort_button = Button::new("achievement-sort")
        .label(sort_label)
        .dropdown_caret(true)
        .outline()
        .min_w(px(132.0))
        .dropdown_menu_with_anchor(Anchor::TopRight, {
            let weak = weak.clone();
            let sort = data.sort;
            move |menu, _, _| {
                [
                    AchievementSort::Default,
                    AchievementSort::RarityRarest,
                    AchievementSort::RarityCommonest,
                    AchievementSort::UnlockNewest,
                    AchievementSort::UnlockOldest,
                    AchievementSort::Name,
                    AchievementSort::LockedFirst,
                ]
                .into_iter()
                .fold(menu, |menu, value| {
                    let weak = weak.clone();
                    menu.item(
                        PopupMenuItem::new(match lang {
                            Lang::Zh => value.label_zh(),
                            Lang::En => value.label_en(),
                        })
                        .checked(value == sort)
                        .on_click(move |_, _, app| {
                            let _ = weak.update(app, |this, cx| {
                                let filter = this.achievement_filter.clone();
                                cx.update_global::<AchievementsPage, _>(|state, _| {
                                    state.sort = value
                                });
                                queue_page_preferences(cx, &filter);
                                cx.notify();
                            });
                        }),
                    )
                })
            }
        });

    let rarity_label = match lang {
        Lang::Zh => data.rarity.label_zh(),
        Lang::En => data.rarity.label_en(),
    };
    let rarity_button = Button::new("achievement-rarity")
        .label(rarity_label)
        .dropdown_caret(true)
        .outline()
        .min_w(px(112.0))
        .dropdown_menu_with_anchor(Anchor::TopRight, {
            let weak = weak.clone();
            let rarity = data.rarity;
            move |menu, _, _| {
                [
                    RarityFilter::All,
                    RarityFilter::Common,
                    RarityFilter::Uncommon,
                    RarityFilter::Rare,
                    RarityFilter::VeryRare,
                    RarityFilter::Legendary,
                    RarityFilter::Unknown,
                ]
                .into_iter()
                .fold(menu, |menu, value| {
                    let weak = weak.clone();
                    menu.item(
                        PopupMenuItem::new(match lang {
                            Lang::Zh => value.label_zh(),
                            Lang::En => value.label_en(),
                        })
                        .checked(value == rarity)
                        .on_click(move |_, _, app| {
                            let _ = weak.update(app, |this, cx| {
                                let filter = this.achievement_filter.clone();
                                cx.update_global::<AchievementsPage, _>(|state, _| {
                                    state.rarity = value
                                });
                                queue_page_preferences(cx, &filter);
                                cx.notify();
                            });
                        }),
                    )
                })
            }
        });

    // In a narrow window the secondary controls move into one overflow menu
    // so the search field and the state filter stay on one line.
    let overflow = Button::new("achievement-overflow")
        .label(pick(lang, "视图", "View"))
        .dropdown_caret(true)
        .outline()
        .min_w(px(96.0))
        .dropdown_menu_with_anchor(Anchor::TopRight, {
            let weak = weak.clone();
            let sort = data.sort;
            let rarity = data.rarity;
            let view = data.view;
            let wall_scope = data.wall_scope;
            let only_tracked = data.only_tracked;
            let only_hidden = data.only_hidden;
            move |menu, _, _| {
                let menu = menu.item(PopupMenuItem::separator());
                let menu = [
                    RarityFilter::All,
                    RarityFilter::Common,
                    RarityFilter::Uncommon,
                    RarityFilter::Rare,
                    RarityFilter::VeryRare,
                    RarityFilter::Legendary,
                    RarityFilter::Unknown,
                ]
                .into_iter()
                .fold(menu, |menu, value| {
                    let weak = weak.clone();
                    menu.item(
                        PopupMenuItem::new(format!(
                            "{} · {}",
                            pick(lang, "稀有度", "Rarity"),
                            match lang {
                                Lang::Zh => value.label_zh(),
                                Lang::En => value.label_en(),
                            }
                        ))
                        .checked(value == rarity)
                        .on_click(move |_, _, app| {
                            let _ = weak.update(app, |this, cx| {
                                let filter = this.achievement_filter.clone();
                                cx.update_global::<AchievementsPage, _>(|state, _| {
                                    state.rarity = value
                                });
                                queue_page_preferences(cx, &filter);
                                cx.notify();
                            });
                        }),
                    )
                });
                let menu = menu.item(PopupMenuItem::separator());
                let menu = [
                    AchievementSort::Default,
                    AchievementSort::RarityRarest,
                    AchievementSort::RarityCommonest,
                    AchievementSort::UnlockNewest,
                    AchievementSort::UnlockOldest,
                    AchievementSort::Name,
                    AchievementSort::LockedFirst,
                ]
                .into_iter()
                .fold(menu, |menu, value| {
                    let weak = weak.clone();
                    menu.item(
                        PopupMenuItem::new(format!(
                            "{} · {}",
                            pick(lang, "排序", "Sort"),
                            match lang {
                                Lang::Zh => value.label_zh(),
                                Lang::En => value.label_en(),
                            }
                        ))
                        .checked(value == sort)
                        .on_click(move |_, _, app| {
                            let _ = weak.update(app, |this, cx| {
                                let filter = this.achievement_filter.clone();
                                cx.update_global::<AchievementsPage, _>(|state, _| {
                                    state.sort = value
                                });
                                queue_page_preferences(cx, &filter);
                                cx.notify();
                            });
                        }),
                    )
                });
                let menu = menu.item(PopupMenuItem::separator());
                let menu = [AchievementView::List, AchievementView::Wall]
                    .into_iter()
                    .fold(menu, |menu, value| {
                        let weak = weak.clone();
                        menu.item(
                            PopupMenuItem::new(match value {
                                AchievementView::List => pick(lang, "列表视图", "List view"),
                                AchievementView::Wall => {
                                    pick(lang, "收藏墙视图", "Collection wall")
                                }
                            })
                            .checked(value == view)
                            .on_click(move |_, _, app| {
                                let _ = weak.update(app, |this, cx| {
                                    let filter = this.achievement_filter.clone();
                                    cx.update_global::<AchievementsPage, _>(|state, _| {
                                        state.view = value
                                    });
                                    queue_page_preferences(cx, &filter);
                                    cx.notify();
                                });
                            }),
                        )
                    });
                let menu = menu.item(PopupMenuItem::separator());
                let menu = menu.item(
                    PopupMenuItem::new(pick(lang, "仅已追踪", "Tracked only"))
                        .checked(only_tracked)
                        .on_click({
                            let weak = weak.clone();
                            move |_, _, app| {
                                let _ = weak.update(app, |this, cx| {
                                    cx.update_global::<AchievementsPage, _>(|state, _| {
                                        state.only_tracked = !state.only_tracked
                                    });
                                    let filter = this.achievement_filter.clone();
                                    queue_page_preferences(cx, &filter);
                                    cx.notify();
                                });
                            }
                        }),
                );
                let menu = menu.item(
                    PopupMenuItem::new(pick(lang, "仅隐藏", "Hidden only"))
                        .checked(only_hidden)
                        .on_click({
                            let weak = weak.clone();
                            move |_, _, app| {
                                let _ = weak.update(app, |this, cx| {
                                    cx.update_global::<AchievementsPage, _>(|state, _| {
                                        state.only_hidden = !state.only_hidden
                                    });
                                    let filter = this.achievement_filter.clone();
                                    queue_page_preferences(cx, &filter);
                                    cx.notify();
                                });
                            }
                        }),
                );
                if view != AchievementView::Wall {
                    return menu;
                }
                [WallScope::Unlocked, WallScope::All]
                    .into_iter()
                    .fold(menu, |menu, value| {
                        let weak = weak.clone();
                        menu.item(
                            PopupMenuItem::new(match value {
                                WallScope::Unlocked => {
                                    pick(lang, "墙：仅已解锁", "Wall: unlocked")
                                }
                                WallScope::All => pick(lang, "墙：全部", "Wall: all"),
                            })
                            .checked(value == wall_scope)
                            .on_click(move |_, _, app| {
                                let _ = weak.update(app, |this, cx| {
                                    let filter = this.achievement_filter.clone();
                                    cx.update_global::<AchievementsPage, _>(|state, _| {
                                        state.wall_scope = value
                                    });
                                    queue_page_preferences(cx, &filter);
                                    cx.notify();
                                });
                            }),
                        )
                    })
            }
        });

    let mut row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .min_w_0()
        .child(
            div()
                .w(px(200.0))
                .min_w(px(110.0))
                .flex_shrink(1.0)
                .child(
                    Input::new(&app.achievement_input)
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
            .child(tracked_chip)
            .child(hidden_chip)
            .child(rarity_button)
            .child(sort_button)
            .child(view_group);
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
