use super::*;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::{Icon, IconName};
use super::state::ensure_page_state;
use super::controls::achievement_column_header;
use super::detail::detail_panel;
use super::header::HeaderData;
use super::header::achievement_header;
use super::icons::renderable_icon;
use super::keyboard::handle_achievement_key;
use super::navigation::close_achievement_detail;
use super::preferences::sync_game_context;
use super::rows::achievement_row;
use super::rows::wall_tile;
use super::state::AchievementView;
use super::state::WallScope;
use super::state::AchievementsPage;
use super::state::Metrics;
use super::text::language_label;


#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct DetailLayout {
    pub(super) side_by_side: bool,
    pub(super) detail_width: f32,
    pub(super) drawer_width: f32,
}

/// Resolve wide side-column vs. narrow right-side overlay drawer.
/// The boundary is the app's 1040 DIP narrow threshold; an unknown viewport
/// width keeps the legacy side-by-side default when the shell is not narrow.
pub(super) fn detail_layout(narrow: bool, viewport_width: f32, content_width: f32) -> DetailLayout {
    let side_by_side = !narrow && (viewport_width <= 0.0 || viewport_width >= 1040.0);
    let detail_width = if viewport_width > 0.0 {
        (viewport_width * 0.28).clamp(300.0, 380.0)
    } else {
        340.0
    };
    let drawer_width = if content_width > 0.0 {
        // Never wider than the content area: an overlay that sticks out of
        // the window would hide its own close control.
        (content_width - 24.0).clamp(1.0, 380.0)
    } else {
        detail_width
    };
    DetailLayout {
        side_by_side,
        detail_width,
        drawer_width,
    }
}

/// Render the achievements page.
pub(crate) fn render(
    app: &mut AppView,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> AnyElement {
    ensure_page_state(app, cx);
    let lang = app.lang;
    let Some(game) = app.active_game() else {
        return app.page_shell(
            div()
                .flex()
                .flex_col()
                .gap_4()
                .child(page_heading(
                    "",
                    pick(lang, "成就", "Achievements"),
                    pick(lang, "需要先选择游戏。", "Choose a game first."),
                    div(),
                ))
                .child(app.no_game_empty(cx))
                .into_any_element(),
        );
    };

    let game_name = game.display_name.clone();
    let game_id = game.id.clone();
    sync_game_context(cx, &game_id);
    let supports_achievements = game.capabilities.achievements;
    let steam_app_id = crate::steam::app_id_for_game(&game);

    let loading = app.achievements_loading;
    let error = app.achievements_error.clone();
    let state = app.achievements_state.clone();
    let query = app.achievement_query.clone();
    let filter = app.achievement_filter.clone();
    let selected_id = app.achievement_selected.clone();
    // The technical fold belongs to one achievement; a new selection starts
    // collapsed so the next detail never opens on the previous script.
    // A cleared selection (search, filter) keeps the last detail on screen so
    // closing it still runs through the shared exit motion. Only a real new
    // selection retargets the technical fold.
    if selected_id.is_some()
        && cx.global::<AchievementsPage>().detail_open
        && cx.global::<AchievementsPage>().detail_api.as_deref() != selected_id.as_deref()
    {
        cx.update_global::<AchievementsPage, _>(|state, _| {
            state.detail_api = selected_id.clone();
            state.raw_open = false;
        });
    }
    let narrow = app.narrow;
    let viewport_width = app.home_news.viewport_width;
    // Below 1040 DIP the detail is a right-side overlay drawer that leaves
    // the list at its normal full width. Above it, the detail is a genuine
    // side column. The drawer's width is bounded by the content area so it
    // never pushes its close button off the right edge.
    let layout = detail_layout(narrow, viewport_width, app.content_width);
    let side_by_side = layout.side_by_side;
    let detail_width = layout.detail_width;
    let drawer_width = layout.drawer_width;
    let icons = app.achievement_icons.clone();
    let compact = app.settings.compact_lists;
    let typography = theme::typography();
    let metrics = Metrics {
        icon: COLUMN_ICON,
        time: COLUMN_TIME,
        global: COLUMN_GLOBAL,
        height: {
            // The design range is 88–96 DIP. Compact density uses the lower
            // bound, standard the middle; very large fonts may grow past the
            // range so a row never clips its three text lines.
            let base: f32 = if compact { 88.0 } else { 92.0 };
            // Title + one description line + the state line, the two gaps
            // and the vertical padding. Rows stay uniform, which
            // `uniform_list` requires, and grow with the font scale so the
            // first and last lines are never clipped.
            let text = typography.table() * 1.2
                + typography.helper() * 1.2 * 2.0
                + 6.0
                + 12.0;
            // The list header is item 0 of the uniform list, so its two
            // control rows must fit in the same height as an achievement row.
            let header = typography.control_height() * 2.0 + 4.0 + 8.0;
            base.max(text).max(header).ceil()
        },
        mark: 6.0,
    };

    let (
        view,
        wall_scope,
        sort,
        rarity,
        detail_open,
        detail_shown,
        detail_api,
        revealed,
        tracked,
        only_tracked,
        only_hidden,
    ) = {
        let page = cx.global::<AchievementsPage>();
        (
            page.view,
            page.wall_scope,
            page.sort,
            page.rarity,
            page.detail_open,
            page.detail_shown,
            page.detail_api.clone(),
            page.revealed.clone(),
            page.tracked.clone(),
            page.only_tracked,
            page.only_hidden,
        )
    };
    let wall_scroll = cx.global::<AchievementsPage>().wall_scroll.clone();

    let entries = state
        .as_ref()
        .map(|state| state.entries.clone())
        .unwrap_or_default();
    let unknown = state
        .as_ref()
        .map(|state| state.unknown.clone())
        .unwrap_or_default();
    let summary = state
        .as_ref()
        .map(|_| crate::achievements::summarize_achievements_with_unknown(&entries, &unknown));
    let total = summary.as_ref().map(|summary| summary.total).unwrap_or(0);
    let unlocked = summary
        .as_ref()
        .map(|summary| summary.unlocked)
        .unwrap_or(0);
    let unknown_total = summary
        .as_ref()
        .map(|summary| summary.unknown)
        .unwrap_or(0);
    let completion = summary
        .as_ref()
        .map(|summary| summary.completion_percent)
        .unwrap_or(0.0);
    let confirmed = total.saturating_sub(unknown_total);
    let missing_icons = entries
        .iter()
        .filter(|entry| {
            let local = entry.icon_path.as_deref().is_some_and(renderable_icon);
            let remote = entry
                .icon_url
                .as_deref()
                .map(|url| !url.trim().is_empty())
                .unwrap_or(false);
            !local && !remote
        })
        .count();

    let mut rows = matching_indices_with_options(
        &entries,
        filter.clone(),
        rarity,
        &query,
        &unknown,
        &revealed,
        sort,
    );
    if only_tracked {
        rows.retain(|index| {
            entries
                .get(*index)
                .map(|entry| tracked.contains(&entry.api_name))
                .unwrap_or(false)
        });
    }
    if only_hidden {
        rows.retain(|index| entries.get(*index).map(|entry| entry.hidden).unwrap_or(false));
    }
    let filtered_len = rows.len();
    let row_ids: Vec<String> = rows
        .iter()
        .filter_map(|index| entries.get(*index))
        .map(|entry| entry.api_name.clone())
        .collect();

    let selected_entry = selected_id
        .as_ref()
        .and_then(|id| entries.iter().find(|entry| &entry.api_name == id))
        .cloned();
    // While the panel is closing it keeps showing the achievement it was
    // opened for, even if the list selection already moved.
    let detail_visible = detail_open || detail_shown;
    let detail_entry = selected_entry
        .clone()
        .filter(|_| detail_open)
        .or_else(|| {
            detail_api
                .as_ref()
                .and_then(|id| entries.iter().find(|entry| &entry.api_name == id))
                .cloned()
        });

    let motion_resolution = motion::resolution(
        &app.settings.ui_motion,
        app.prefs.reduced_motion || cx.reduce_motion(),
    );
    let source_label = state.as_ref().map(|state| {
        let source = match lang {
            Lang::Zh => state.source.label(),
            Lang::En => state.source.label_en(),
        };
        let language = language_label(lang, &state.language);
        if language.is_empty() {
            source.to_string()
        } else {
            format!("{source} · {language}")
        }
    });
    let issue_note: Option<String> = state.as_ref().and_then(|state| {
        state.issue.map(|issue| match lang {
            Lang::Zh => issue.message_zh().to_string(),
            Lang::En => issue.message_en().to_string(),
        })
    });
    let warning_note = state
        .as_ref()
        .and_then(|state| match lang {
            Lang::Zh => state.warning.clone(),
            Lang::En => state.warning_en.clone().or_else(|| state.warning.clone()),
        })
        .filter(|warning| !warning.trim().is_empty());
    let info_note = {
        let mut parts = Vec::new();
        if let Some(label) = source_label.clone() {
            parts.push(label);
        }
        if let Some(warning) = warning_note.clone() {
            parts.push(warning);
        }
        if unknown_total > 0 {
            parts.push(format!(
                "{unknown_total} {}",
                pick(lang, "项状态未知", "unknown")
            ));
        }
        if missing_icons > 0 {
            parts.push(format!(
                "{missing_icons} {}",
                pick(lang, "项缺少图标", "without an icon")
            ));
        }
        (!parts.is_empty()).then(|| parts.join("\n"))
    };
    let status_line: Option<(String, bool)> = match (issue_note, warning_note) {
        (Some(issue), _) => Some((issue, true)),
        (None, Some(warning)) => Some((warning, false)),
        (None, None) => None,
    };

    let no_entries: Option<(&'static str, &'static str, String)> =
        state.as_ref().and_then(|state| {
            if !state.entries.is_empty() {
                return None;
            }
            match state.issue {
                None | Some(crate::achievements::AchievementIssue::InstallResourcesUnavailable) => {
                    Some((
                        "☆",
                        pick(lang, "此游戏没有成就", "This game has no achievements"),
                        pick(
                            lang,
                            "游戏安装目录与 Steam 都没有公布成就数据。",
                            "Neither the game install nor Steam publishes achievement data.",
                        )
                        .to_string(),
                    ))
                }
                Some(issue) => Some((
                    "!",
                    pick(
                        lang,
                        "无法读取 Steam 成就",
                        "Steam achievements are unavailable",
                    ),
                    match lang {
                        Lang::Zh => issue.message_zh().to_string(),
                        Lang::En => issue.message_en().to_string(),
                    },
                )),
            }
        });
    let status_line = if no_entries.is_some() {
        None
    } else {
        status_line
    };

    let (icon_prewarm, refresh_policy, refresh_minutes) = {
        let page = cx.global::<AchievementsPage>();
        (page.icon_prewarm, page.refresh_policy, page.refresh_minutes)
    };
    let header_data = HeaderData {
        game_name: game_name.clone(),
        total,
        unlocked,
        confirmed,
        completion,
        loading,
        filter: filter.clone(),
        view,
        wall_scope,
        sort,
        rarity,
        filtered_len,
        info_note,
        only_tracked,
        only_hidden,
        icon_prewarm,
        refresh_policy,
        refresh_minutes,
        // Below 1220 DIP the secondary controls collapse into the submenu
        // dropdown so the search field and state filter stay on one line.
        tight: narrow || (viewport_width > 0.0 && viewport_width < 1220.0),
        lang,
    };

    if !supports_achievements {
        let header = achievement_header(app, window, cx, &header_data, metrics.height);
        return app.page_shell(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(header)
                .child(
                    Empty::new()
                        .rounded_md()
                        .border_1()
                        .border_color(gpui::rgb(theme::BORDER_SOFT()))
                        .bg(gpui::rgb(theme::SURFACE()))
                        .header(
                            EmptyHeader::new()
                                .media(
                                    EmptyMedia::new()
                                        .with_variant(EmptyMediaVariant::Icon)
                                        .child(Icon::new(IconName::Star)),
                                )
                                .title(EmptyTitle::new().child(pick(
                                    lang,
                                    "此游戏不提供成就列表",
                                    "This game does not expose achievements",
                                )))
                                .description(EmptyDescription::new().child(pick(
                                    lang,
                                    "该游戏没有可读取的 Steam 成就数据。切换到支持成就的游戏即可查看进度。",
                                    "No Steam achievement data can be read for this game. Switch to a game that has achievements.",
                                ))),
                        ),
                )
                .into_any_element(),
        );
    }

    // The page fills the real viewport height via flex_1().min_h_0(); only
    // the inner list or wall scrolls, so there is no fixed subtraction cutting
    // off the bottom of the screen.
    let body: AnyElement = if let Some(message) = error {
        let header = achievement_header(app, window, cx, &header_data, metrics.height);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(header)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        Alert::error("achievements-load-error", message)
                            .title(pick(lang, "成就加载失败", "Could not load achievements"))
                            .w_full(),
                    )
                    .child(
                        div().child(
                            crate::ui::shared::kit_button("achievements-retry", crate::ui::shared::ButtonKind::Secondary)
                                .tab_stop(true)
                                .h(px(typography.control_height()))
                                .label(pick(lang, "重试", "Retry"))
                                .on_click(cx.listener(|this, _, _, cx| this.refresh_achievements(cx))),
                        ),
                    ),
            )
            .into_any_element()
    } else if loading && state.is_none() {
        let header = achievement_header(app, window, cx, &header_data, metrics.height);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap_3()
            .child(header)
            .child(loading_state(pick(
                lang,
                "正在读取本地成就…",
                "Loading local achievements…",
            )))
            .into_any_element()
    } else if rows.is_empty() {
        let header = achievement_header(app, window, cx, &header_data, metrics.height);
        let content: AnyElement = match no_entries {
            Some((icon, title, body)) => {
                let retry = state
                    .as_ref()
                    .filter(|state| state.issue.is_some())
                    .map(|_| {
                        crate::ui::shared::kit_button("achievements-empty-retry", crate::ui::shared::ButtonKind::Secondary)
                            .tab_stop(true)
                            .h(px(typography.control_height()))
                            .label(pick(lang, "重试", "Retry"))
                            .on_click(
                                cx.listener(|this, _, _, cx| this.refresh_achievements(cx)),
                            )
                            .into_any_element()
                    });
                let _ = icon;
                Empty::new()
                    .rounded_md()
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .bg(gpui::rgb(theme::SURFACE()))
                    .header(
                        EmptyHeader::new()
                            .media(
                                EmptyMedia::new()
                                    .with_variant(EmptyMediaVariant::Icon)
                                    .child(Icon::new(IconName::Info)),
                            )
                            .title(EmptyTitle::new().child(title))
                            .description(EmptyDescription::new().child(body)),
                    )
                    .when_some(retry, |this, retry| {
                        this.content(EmptyContent::new().child(retry))
                    })
                    .into_any_element()
            }
            None => Empty::new()
                .rounded_md()
                .border_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .bg(gpui::rgb(theme::SURFACE()))
                .header(
                    EmptyHeader::new()
                        .media(
                            EmptyMedia::new()
                                .with_variant(EmptyMediaVariant::Icon)
                                .child(Icon::new(IconName::Search)),
                        )
                        .title(EmptyTitle::new().child(if query.trim().is_empty() {
                            pick(lang, "此筛选下没有成就", "No achievements in this filter")
                        } else {
                            pick(lang, "没有匹配的成就", "No matching achievements")
                        }))
                        .description(EmptyDescription::new().child(pick(
                            lang,
                            "调整搜索词或筛选条件后重试。",
                            "Adjust the search text or the filter.",
                        ))),
                )
                .when_some(
                    (!query.trim().is_empty()).then(|| {
                        crate::ui::shared::kit_button("achievements-clear-search", crate::ui::shared::ButtonKind::Ghost)
                            .tab_stop(true)
                            .h(px(typography.control_height()))
                            .label(pick(lang, "清除搜索", "Clear search"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.achievement_query.clear();
                                this.achievement_input
                                    .update(cx, |state, cx| state.set_value("", window, cx));
                                this.achievement_selected = None;
                                cx.notify();
                            }))
                            .into_any_element()
                    }),
                    |this, action| this.content(EmptyContent::new().child(action)),
                )
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(header)
            .child(content)
            .into_any_element()
    } else if view == AchievementView::Wall {
        let wall_rows: Vec<usize> = rows
            .iter()
            .copied()
            .filter(|index| {
                wall_scope == WallScope::All
                    || entries
                        .get(*index)
                        .map(|entry| entry.unlocked)
                        .unwrap_or(false)
            })
            .collect();
        let header = achievement_header(app, window, cx, &header_data, metrics.height);
        if wall_rows.is_empty() {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(header)
                .child(
                    Empty::new()
                        .rounded_md()
                        .border_1()
                        .border_color(gpui::rgb(theme::BORDER_SOFT()))
                        .bg(gpui::rgb(theme::SURFACE()))
                        .header(
                            EmptyHeader::new()
                                .media(
                                    EmptyMedia::new()
                                        .with_variant(EmptyMediaVariant::Icon)
                                        .child(Icon::new(IconName::Star)),
                                )
                                .title(EmptyTitle::new().child(pick(
                                    lang,
                                    "收藏墙还是空的",
                                    "The collection wall is empty",
                                )))
                                .description(EmptyDescription::new().child(pick(
                                    lang,
                                    "解锁成就后，图标会出现在这里。也可以切换到全部成就。",
                                    "Unlocked achievements appear here. You can also switch the wall to all achievements.",
                                ))),
                        ),
                )
                .into_any_element()
        } else {
            let selected_for_wall = selected_id.clone();
            div()
                .id("achievements-wall-panel")
                .track_focus(&app.achievement_list_focus)
                .w_full()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .on_key_down({
                    let row_ids = row_ids.clone();
                    cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        handle_achievement_key(this, event, &row_ids, cx);
                    })
                })
                .child(header)
                .child(
                    div()
                        .id("achievements-wall-scroll")
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .track_scroll(&wall_scroll)
                        .overflow_y_scrollbar()
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .gap_3()
                                .p_1()
                                .pb_4()
                                .children(wall_rows.into_iter().map(|index| {
                                    let Some(entry) = entries.get(index).cloned() else {
                                        return div().into_any_element();
                                    };
                                    let masked = achievement_masked(&entry, &revealed);
                                    let selected = selected_for_wall.as_deref()
                                        == Some(entry.api_name.as_str());
                                    wall_tile(entry, index, selected, masked, lang, &icons, cx)
                                })),
                        ),
                )
                .into_any_element()
        }
    } else {
        let selected_for_rows = selected_id.clone();
        let first_visible = rows
            .first()
            .and_then(|index| entries.get(*index))
            .map(|entry| entry.api_name.clone());
        let revealed_for_rows = revealed.clone();
        let unknown_for_rows = unknown.clone();
        div()
            .id("achievements-list-panel")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .track_focus(&app.achievement_list_focus)
            .w_full()
            .on_key_down({
                let row_ids = row_ids.clone();
                cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "home" {
                        this.achievement_selected = first_visible.clone();
                        this.reset_achievement_scroll();
                        cx.notify();
                        cx.stop_propagation();
                        return;
                    }
                    handle_achievement_key(this, event, &row_ids, cx);
                })
            })
            .child(achievement_header(app, window, cx, &header_data, metrics.height))
            .child(achievement_column_header(lang, &metrics))
            .child(
                div().w_full().flex_1().min_h_0().child({
                    // The row delegate outlives this scope, so it gets its own
                    // copy of the icon map; the detail panel below still uses
                    // the original.
                    let icons_for_rows = icons.clone();
                uniform_list(
                    "achievements-list",
                    rows.len(),
                    cx.processor(move |_this: &mut AppView, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|position| {
                                let entry_index = rows.get(position)?;
                                let entry = entries.get(*entry_index)?.clone();
                                let is_selected =
                                    selected_for_rows.as_deref() == Some(entry.api_name.as_str());
                                let is_unknown = !entry.unlocked
                                    && unknown_for_rows.contains(&entry.api_name);
                                let masked = achievement_masked(&entry, &revealed_for_rows);
                                Some(achievement_row(
                                    entry,
                                    position,
                                    is_selected,
                                    is_unknown,
                                    masked,
                                    lang,
                                    &icons_for_rows,
                                    &metrics,
                                    cx,
                                ))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&app.achievement_scroll)
                .w_full()
                .h_full()
                }),
            )
            .into_any_element()
    };
    let view_run = {
        let key = motion::MotionSlot::key("achievement-view", (view, game_id.as_str()));
        let page = cx.global_mut::<AchievementsPage>();
        // A fresh slot replays the entrance from zero when the view or the
        // game changes. Re-rendering the same content keeps the same key and
        // stays idle.
        if page.view_motion_key != key {
            page.view_motion = motion::MotionSlot::new("achievement-view");
            page.view_motion_key = key;
        }
        page.view_motion.advance(key, 1.0)
    };
    let body = view_run.animate(
        motion::MotionSpec::preset(motion::MotionPreset::Quick),
        motion_resolution,
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(body),
        |content, value| content.opacity(value),
    );

    let detail = if detail_visible {
        detail_entry.as_ref().map(|entry| {
            let masked = achievement_masked(entry, &revealed);
            let is_unknown = !entry.unlocked && unknown.contains(&entry.api_name);
            let translation = cx.global::<AchievementsPage>().translation.clone();
            let pending_reveal =
                cx.global::<AchievementsPage>().pending_reveal.as_deref()
                    == Some(entry.api_name.as_str());
            let detail = state
                .as_ref()
                .and_then(|state| state.details.get(&entry.api_name))
                .cloned();
            let panel = detail_panel(
                entry,
                detail.as_ref(),
                masked,
                is_unknown,
                lang,
                &icons,
                state
                    .as_ref()
                    .map(|state| state.language.as_str())
                    .unwrap_or(""),
                source_label.as_deref().unwrap_or(""),
                &game_name,
                steam_app_id,
                !side_by_side,
                detail_width,
                translation,
                pending_reveal,
                cx,
            );
            let run = {
                let drawer_mode = !side_by_side;
                let layout_changed = cx
                    .global::<AchievementsPage>()
                    .detail_drawer_mode
                    .is_some_and(|previous| previous != drawer_mode);
                let key = motion::MotionSlot::key(
                    "achievement-detail",
                    (entry.api_name.as_str(), game_id.as_str(), drawer_mode),
                );
                let target = if detail_open { 1.0 } else { 0.0 };
                let page = cx.global_mut::<AchievementsPage>();
                if page.detail_motion_key != key || layout_changed {
                    page.detail_motion = motion::MotionSlot::new("achievement-detail");
                    page.detail_motion_key = key;
                    if target > 0.0 {
                        // Re-enter from the off-screen/transparent edge when
                        // the layout mode changes, never from a stale offset.
                        page.detail_motion.advance(key, 0.0);
                    }
                }
                page.detail_drawer_mode = Some(drawer_mode);
                let run = page.detail_motion.advance(key, target);
                // The exit has painted its last frame at zero: drop the
                // panel on the next render.
                let snapped = motion_resolution == motion::MotionResolution::Snap;
                if target == 0.0 && (snapped || page.detail_motion.painted() <= 0.001) {
                    // Motion off has no exit frames: drop the panel on this
                    // render instead of leaving hidden controls in the tree.
                    page.detail_shown = false;
                }
                run
            };
            let narrow_drawer = !side_by_side;
            let shell = div()
                .flex()
                .flex_col()
                .gap_1()
                .id("achievement-detail-drawer")
                .when(narrow_drawer, |this| {
                    this.absolute()
                        .top_0()
                        .bottom_0()
                        .w(px(drawer_width))
                        .h_full()
                        .min_h_0()
                        .bg(gpui::rgb(theme::SURFACE()))
                        .border_l_1()
                        .border_color(gpui::rgb(theme::BORDER_SOFT()))
                })
                .child(
                    div().w_full().flex().flex_row().justify_end().child(
                        crate::ui::shared::kit_button("achievement-detail-close", crate::ui::shared::ButtonKind::Ghost)
                            .tab_stop(true)
                            .h(px(theme::typography().control_height()))
                            .label(pick(lang, "关闭", "Close"))
                            .tooltip(pick(lang, "关闭详情（Esc）", "Close detail (Esc)"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                close_achievement_detail(cx);
                                this.focus_achievement_list(window, cx);
                            })),
                    ),
                )
                .child(panel);
            let slide_width = drawer_width + 8.0;
            let slides = motion_resolution == motion::MotionResolution::Animate;
            // Wide details enter upward 6 DIP and fade. Narrow details slide
            // in horizontally from the right edge and fade. Reduced motion
            // keeps only the short fade (no offset); motion off snaps.
            run.animate(
                motion::MotionSpec::preset(DETAIL_MOTION).easing(motion::Easing::EaseInOut),
                motion_resolution,
                shell,
                move |content, value| {
                    if narrow_drawer {
                        let offset = if slides {
                            -slide_width * (1.0 - value)
                        } else {
                            0.0
                        };
                        let fade = if slides { 0.4 + 0.6 * value } else { value };
                        content.right(px(offset)).opacity(fade)
                    } else {
                        let offset = if slides { 6.0 * (1.0 - value) } else { 0.0 };
                        content.mt(px(offset)).opacity(value)
                    }
                },
            )
        })
    } else {
        None
    };

    let list_and_detail = if !side_by_side {
        // The list keeps its full layout width beneath the drawer; opening
        // or closing the drawer never squeezes or reflows it.
        let drawer_host = div()
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(body);
        drawer_host
            .when_some(detail, |this, detail| this.child(detail))
            .into_any_element()
    } else {
        div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .items_stretch()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(body),
            )
            .when_some(detail, |this, detail| this.child(detail))
            .into_any_element()
    };

    app.page_shell(
        div()
            .flex()
            .flex_col()
            .gap_3()
            .flex_1()
            .min_h_0()
            .w_full()
            // One Escape path for focus that is not inside the list or the
            // detail panel itself: the search field, the close button and
            // any toolbar control. The list and panel stop propagation when
            // they have already handled the key.
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "escape" {
                    return;
                }
                if cx.global::<AchievementsPage>().pending_reveal.is_some() {
                    cx.update_global::<AchievementsPage, _>(|state, _| {
                        state.pending_reveal = None;
                    });
                } else if cx.global::<AchievementsPage>().detail_open {
                    close_achievement_detail(cx);
                } else if !this.achievement_query.is_empty() {
                    this.achievement_query.clear();
                    this.achievement_input
                        .update(cx, |state, cx| state.set_value("", window, cx));
                    this.achievement_selected = None;
                } else {
                    return;
                }
                cx.notify();
                cx.stop_propagation();
            }))
            .when_some(status_line, |this, (note, is_issue)| {
                if is_issue {
                    this.child(Alert::warning("achievements-status-warning", note).w_full())
                } else {
                    // Warnings live in the source tooltip; only a real issue
                    // keeps a permanent line.
                    this
                }
            })
            .child(list_and_detail)
            .into_any_element(),
    )
}
