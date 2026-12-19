use super::*;
use super::state::RefreshPolicy;
use super::controls::achievement_controls;
use super::preferences::toggle_icon_prewarm;
use super::preferences::choose_refresh_policy;
use super::state::AchievementView;
use super::state::WallScope;


/// Everything the compact header needs. Owned values only, so the same
/// header can be built from the virtual-list callback.
#[derive(Clone)]
pub(super) struct HeaderData {
    pub(super) game_name: String,    pub(super) total: usize,    pub(super) unlocked: usize,    pub(super) unknown_total: usize,    pub(super) confirmed: usize,    pub(super) completion: f64,    pub(super) loading: bool,    pub(super) filter: crate::achievements::AchievementFilter,    pub(super) view: AchievementView,    pub(super) wall_scope: WallScope,    pub(super) sort: AchievementSort,    pub(super) rarity: RarityFilter,    pub(super) filtered_len: usize,    /// Source, language and cache state, shown in a tooltip instead of a
    /// permanent line under the toolbar.
    pub(super) info_note: Option<String>,    pub(super) only_tracked: bool,    pub(super) only_hidden: bool,    pub(super) icon_prewarm: bool,    pub(super) refresh_policy: RefreshPolicy,    pub(super) refresh_minutes: u32,    pub(super) tight: bool,    pub(super) lang: Lang,}

/// The two compact toolbar rows: real progress first, controls second.
///
/// The header is the first item of the achievement list, so it scrolls away
/// with the rows and the first achievement row is complete on screen.
pub(super) fn achievement_header(
    app: &mut AppView,
    cx: &mut Context<AppView>,
    data: &HeaderData,
    height: f32,
) -> Div {
    let lang = data.lang;
    let typography = theme::typography();
    let percent_label = if data.total == 0 {
        if data.loading {
            pick(lang, "读取中…", "Loading…").to_string()
        } else {
            "0%".to_string()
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

    let refresh = Button::new("achievements-refresh")
        .ghost()
        .tab_stop(true)
        .h(px(typography.control_height()))
        .label(pick(lang, "刷新", "Refresh"))
        .tooltip(pick(lang, "重新读取成就数据", "Reload achievements"))
        .on_click(cx.listener(|this, _, _, cx| this.refresh_achievements(cx)));

    let more = Button::new("achievements-more")
        .ghost()
        .tab_stop(true)
        .h(px(typography.control_height()))
        .label(pick(lang, "更多", "More"))
        .dropdown_caret(true)
        .dropdown_menu_with_anchor(Anchor::TopRight, {
            let weak = weak.clone();
            let icon_prewarm = data.icon_prewarm;
            let refresh_policy = data.refresh_policy;
            let refresh_minutes = data.refresh_minutes;
            move |menu, _, _| {
                let policy_item = |label: &'static str, policy: RefreshPolicy, minutes: u32| {
                    let weak = weak.clone();
                    PopupMenuItem::new(label)
                        .checked(
                            refresh_policy == policy
                                && (policy != RefreshPolicy::Interval
                                    || refresh_minutes == minutes),
                        )
                        .on_click(move |_, _, app| {
                            let _ = weak.update(app, |this, cx| {
                                choose_refresh_policy(this, policy, minutes, cx)
                            });
                        })
                };
                menu.item(
                    PopupMenuItem::new(pick(lang, "打开游戏库", "Open game library")).on_click({
                        let weak = weak.clone();
                        move |_, window, app| {
                            let _ = weak.update(app, |this, cx| {
                                this.goto(Route::Library, window, cx)
                            });
                        }
                    }),
                )
                .item(PopupMenuItem::separator())
                .item(
                    PopupMenuItem::new(pick(lang, "图标全量预热", "Prewarm all icons"))
                        .checked(icon_prewarm)
                        .on_click({
                            let weak = weak.clone();
                            move |_, _, app| {
                                let _ = weak.update(app, |this, cx| {
                                    toggle_icon_prewarm(this, cx);
                                });
                            }
                        }),
                )
                .item(PopupMenuItem::separator())
                .item(policy_item(
                    pick(lang, "自动刷新：关闭", "Auto refresh: off"),
                    RefreshPolicy::Off,
                    refresh_minutes,
                ))
                .item(policy_item(
                    pick(lang, "自动刷新：退出游戏后", "Auto refresh: after game exit"),
                    RefreshPolicy::AfterExit,
                    refresh_minutes,
                ))
                .item(policy_item(
                    pick(lang, "自动刷新：每 30 分钟", "Auto refresh: every 30 minutes"),
                    RefreshPolicy::Interval,
                    30,
                ))
                .item(policy_item(
                    pick(lang, "自动刷新：每 60 分钟", "Auto refresh: every 60 minutes"),
                    RefreshPolicy::Interval,
                    60,
                ))
            }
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
                    format!("{}/{}", data.unlocked, data.total),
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
                .child(refresh)
                .child(more),
        )
        .child(achievement_controls(app, cx, data))
}
