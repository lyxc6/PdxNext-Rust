use super::*;
use super::state::RefreshPolicy;
use super::controls::achievement_controls;
use super::preferences::{choose_refresh_policy, queue_page_preferences, toggle_icon_prewarm};
use super::state::{AchievementView, AchievementsPage, WallScope};
use crate::ui::pages::shared_page::{segment_item, segmented_group};


/// Everything the compact header needs. Owned values only, so the same
/// header can be built from the virtual-list callback.
#[derive(Clone)]
pub(super) struct HeaderData {
    pub(super) game_name: String,
    pub(super) total: usize,
    pub(super) unlocked: usize,
    pub(super) confirmed: usize,
    pub(super) completion: f64,
    pub(super) loading: bool,
    pub(super) filter: crate::achievements::AchievementFilter,
    pub(super) view: AchievementView,
    pub(super) wall_scope: WallScope,
    pub(super) sort: AchievementSort,
    pub(super) rarity: RarityFilter,
    pub(super) filtered_len: usize,
    /// Source, language and cache state, shown in a tooltip instead of a
    /// permanent line under the toolbar.
    pub(super) info_note: Option<String>,
    pub(super) only_tracked: bool,
    pub(super) only_hidden: bool,
    pub(super) icon_prewarm: bool,
    pub(super) refresh_policy: RefreshPolicy,
    pub(super) refresh_minutes: u32,
    pub(super) tight: bool,
    pub(super) lang: Lang,
}

/// The two compact toolbar rows: real progress first, controls second.
///
/// The header is the first item of the achievement list, so it scrolls away
/// with the rows and the first achievement row is complete on screen.
pub(super) fn achievement_header(
    app: &mut AppView,
    window: &mut Window,
    cx: &mut Context<AppView>,
    data: &HeaderData,
    height: f32,
) -> Div {
    let lang = data.lang;
    let _typography = theme::typography();
    let count_label = if data.loading && data.total == 0 {
        "—".to_string()
    } else {
        format!("{}/{}", data.unlocked, data.total)
    };
    let percent_label = if data.total == 0 {
        if data.loading {
            pick(lang, "读取中…", "Loading…").to_string()
        } else {
            "0%".to_string()
        }
    } else if data.loading {
        if data.confirmed == 0 {
            pick(lang, "同步中…", "Syncing…").to_string()
        } else {
            format!("{:.1}% · {}", data.completion, pick(lang, "同步中…", "Syncing…"))
        }
    } else if data.confirmed == 0 {
        pick(lang, "未知", "Unknown").to_string()
    } else {
        format!("{:.1}%", data.completion)
    };
    let weak = cx.weak_entity();

    let progress = Progress::new("achievement-progress")
        .value(data.completion as f32)
        .color(gpui::rgb(theme::ACCENT()))
        .h(px(4.0));

    let view_group = segmented_group("achievement-view")
        .children(
            [
                (AchievementView::List, pick(lang, "列表", "List")),
                (AchievementView::Wall, pick(lang, "收藏墙", "Wall")),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (value, label))| {
                segment_item(("achievement-view-toggle", index), value == data.view).label(label)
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

    let refresh = crate::ui::shared::kit_button("achievements-refresh", ButtonKind::Secondary)
        .tab_stop(true)
        .label(pick(lang, "刷新", "Refresh"))
        .tooltip(pick(lang, "重新读取成就数据", "Reload achievements"))
        .on_click(cx.listener(|this, _, _, cx| this.refresh_achievements(cx)));

    let policy_options = [
        (
            RefreshPolicy::Off,
            data.refresh_minutes,
            pick(lang, "关闭", "Off"),
        ),
        (
            RefreshPolicy::AfterExit,
            data.refresh_minutes,
            pick(lang, "退出游戏后", "After game exit"),
        ),
        (
            RefreshPolicy::Interval,
            30,
            pick(lang, "每 30 分钟", "Every 30 minutes"),
        ),
        (
            RefreshPolicy::Interval,
            60,
            pick(lang, "每 60 分钟", "Every 60 minutes"),
        ),
    ];
    let policy_selected = policy_options
        .iter()
        .position(|(policy, minutes, _)| {
            data.refresh_policy == *policy
                && (*policy != RefreshPolicy::Interval || data.refresh_minutes == *minutes)
        })
        .map(|index| index.to_string());
    let policy_state = crate::ui::shared::kit_select_state(
        &app.selects,
        "achievements-refresh-policy",
        policy_options
            .iter()
            .enumerate()
            .map(|(index, (_, _, label))| {
                crate::ui::shared::SelectOption::new(index.to_string(), *label)
            })
            .collect(),
        policy_selected,
        window,
        cx,
        move |value, this, _, cx| {
            if let Ok(index) = value.parse::<usize>() {
                if let Some((policy, minutes, _)) = policy_options.get(index).copied() {
                    choose_refresh_policy(this, policy, minutes, cx);
                }
            }
        },
    );
    let icon_prewarm = data.icon_prewarm;
    let more = gpui_kit::component::popover::Popover::new("achievements-more")
        .anchor(Anchor::TopRight)
        .trigger(
            crate::ui::shared::kit_button("achievements-more-trigger", ButtonKind::Secondary)
                .tab_stop(true)
                .label(pick(lang, "更多", "More")),
        )
        .content(move |_, _, _| {
            use gpui_kit::component::checkbox::Checkbox;
            use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
            use gpui_kit::component::select::Select;
            use gpui_kit::component::Sizable as _;
            let weak_lib = weak.clone();
            let weak_prewarm = weak.clone();
            div()
                .w(px(240.0))
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    GroupBox::new()
                        .outline()
                        .title(pick(lang, "自动刷新", "Auto refresh"))
                        .child(
                            Select::new(&policy_state)
                                .id("achievements-refresh-policy-select")
                                .small()
                                .w_full()
                                .accessibility_label(pick(lang, "自动刷新", "Auto refresh")),
                        ),
                )
                .child(
                    Checkbox::new("achievements-icon-prewarm")
                        .label(pick(lang, "图标全量预热", "Prewarm all icons"))
                        .checked(icon_prewarm)
                        .on_click(move |_, _, app| {
                            let _ = weak_prewarm.update(app, |this, cx| {
                                toggle_icon_prewarm(this, cx);
                            });
                        }),
                )
                .child(crate::ui::shared::action_button(
                    "achievements-open-library",
                    pick(lang, "打开游戏库", "Open game library"),
                    ButtonKind::Secondary,
                    move |_, window, app| {
                        let _ = weak_lib.update(app, |this, cx| {
                            this.goto(Route::Library, window, cx)
                        });
                    },
                ))
        });

    div()
        .w_full()
        .h(px(height))
        .flex()
        .flex_col()
        .justify_center()
        .gap_2()
        .px_2()
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .min_w_0()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(styled_text(
                            data.game_name.clone(),
                            TextKind::Small,
                            theme::TEXT(),
                            true,
                        )),
                )
                .child(styled_text(
                    count_label,
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                ))
                .child(
                    div()
                        .w(px(120.0))
                        .flex_shrink_0()
                        .child(progress),
                )
                .child(styled_text(
                    percent_label,
                    TextKind::Tiny,
                    theme::TEXT(),
                    true,
                ))
                .child(div().flex_1().min_w(px(8.0)))
                .child(view_group)
                .child(refresh)
                .child(more),
        )
        .child(achievement_controls(app, window, cx, data))
}
