//! DLC page rendering.

use crate::ui::pages::*;
use gpui_kit::component::button::{Button, ButtonVariants as _, Toggle, ToggleGroup};
use gpui_kit::component::input::{Input};
use gpui_kit::component::{Disableable as _, Sizable as _, Size};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;

use crate::ui::motion;
use crate::ui::theme;
use crate::ui::shell::AppView;

use super::cover::*;
use super::details::*;
use super::state::*;

pub(crate) fn render(app: &mut AppView, cx: &mut Context<AppView>) -> AnyElement {
    let lang = app.lang;
    let Some(game) = app.active_game() else {
        return div()
            .flex()
            .flex_col()
            .gap_4()
            .child(page_heading(
                "",
                "DLC",
                pick(lang, "选择游戏后查看可用内容。", "Choose a game to browse its DLC."),
                div(),
            ))
            .child(app.no_game_empty(cx))
            .into_any_element();
    };
    if !game.capabilities.dlc {
        return div()
            .flex()
            .flex_col()
            .gap_4()
            .child(page_heading(
                "",
                "DLC",
                format!("{} · {}", game.display_name, pick(lang, "仅支持启动", "Launch only")),
                div(),
            ))
            .child(muted(pick(lang, "此游戏仅支持启动，没有可管理的 DLC。", "DLC management is unavailable for this game.")))
            .into_any_element();
    }
    let needs_refresh = {
        let page = &app.dlc_page;
        page.game.as_ref() != Some(&game) || page.language != lang
    };
    if needs_refresh {
        app.refresh_dlc_page(cx);
        return div().child(loading_state(pick(lang, "读取 DLC…", "Loading DLC…"))).into_any_element();
    }
    let query = app.dlc_page.search.read(cx).value().trim().to_lowercase();
    let motion_resolution = motion::resolution(
        &app.settings.ui_motion,
        app.prefs.reduced_motion || cx.reduce_motion(),
    );
    let cover_targets: Vec<_> = {
        let page = &app.dlc_page;
        page.entries
            .iter()
            .filter(|entry| page.matches_query(entry, &query))
            .filter_map(|entry| cover_motion_key(entry).map(|key| (entry.id.clone(), key)))
            .collect()
    };
    let known_ids: Vec<String> = app.dlc_page.entries.iter().map(|entry| entry.id.clone()).collect();
    let cover_runs = {
        let page = &mut app.dlc_page;
        // Drop slots for entries that no longer exist, but keep the rest so
        // changing a filter does not replay a cover that already faded in.
        page.cover_motions.retain(|id, _| known_ids.contains(id));
        let mut runs = HashMap::new();
        for (id, key) in cover_targets {
            let slot = page
                .cover_motions
                .entry(id.clone())
                .or_insert_with(|| motion::MotionSlot::new("dlc-cover"));
            runs.insert(id, slot.advance(key, 1.0));
        }
        runs
    };
    let (details_key, details_target) = {
        let page = &app.dlc_page;
        let shown = page.details_shown.as_deref();
        let target = if page.selected.as_deref() == shown { 1.0 } else { 0.0 };
        let key = shown
            .and_then(|id| page.entries.iter().find(|entry| entry.id == id))
            // A closing panel stays mounted until its fade-out finishes even
            // if a filter change removed the cover from the grid.
            .filter(|entry| target <= 0.0 || page.matches_query(entry, &query))
            .map(details_motion_key);
        (key, target)
    };
    let details_run = details_key.map(|key| {
        let page = &mut app.dlc_page;
        if page.details_motion_key != key {
            page.details_motion = motion::MotionSlot::new("dlc-details");
            page.details_motion_key = key;
        }
        page.details_motion.advance(key, details_target)
    });
    let page = &app.dlc_page;
    let visible: Vec<_> = page
        .entries
        .iter()
        .filter(|entry| page.matches_query(entry, &query))
        .collect();
    let owned_count = page.entries.iter().filter(|entry| entry.owned == Some(true)).count();
    let unowned_count = page.entries.iter().filter(|entry| entry.owned == Some(false)).count();
    let unknown_count = page.entries.iter().filter(|entry| entry.owned.is_none()).count();
    let tools_busy = page.loading || page.checking_account || page.saving;
    let refresh_label = pick(lang, "刷新", "Refresh");
    let field_width = 208.0 * theme::typography().scale();
    let mut toolbar = div().flex().gap_2().flex_wrap().items_center()
        // Grow with the shared typography size instead of clipping at a fixed height.
        .child(
            div()
                .w(px(field_width))
                .child(
                    Input::new(&page.search)
                        .w_full()
                        .min_h(px(theme::typography().control_height())),
                ),
        );
    // One exclusive segmented Kit control owns the filter choice.
    toolbar = toolbar.child(
        ToggleGroup::new("dlc-filters")
            .single()
            .segmented()
            .children(
                [Filter::All, Filter::Owned, Filter::NotOwned, Filter::Unknown]
                    .into_iter()
                    .enumerate()
                    .map(|(index, filter)| {
                        Toggle::new(("dlc-filter", index))
                            .label(filter.label(lang))
                            .tooltip(filter.label(lang))
                            .checked(page.filter == filter)
                    }),
            )
            .on_click(cx.listener(|this, states: &Vec<bool>, _, cx| {
                // A single group can also hold no selection; treat that as
                // "All" so the visible choice always matches the list.
                let filter = match states.iter().position(|checked| *checked) {
                    Some(1) => Filter::Owned,
                    Some(2) => Filter::NotOwned,
                    Some(3) => Filter::Unknown,
                    _ => Filter::All,
                };
                this.dlc_page.filter = filter;
                cx.notify();
            })),
    );
    let status = if page.loading {
        pick(lang, "读取本地清单…", "Reading local catalog…")
    } else if page.checking_account {
        pick(lang, "读取本地授权…", "Reading local ownership…")
    } else if page.account_verified {
        pick(lang, "本地授权信息", "Local ownership info")
    } else {
        pick(lang, "授权未知", "Ownership unknown")
    };
    let refresh = Button::new("dlc-refresh")
        .label(refresh_label)
        .tooltip(refresh_label)
        .with_size(Size::Small)
        .ghost()
        .disabled(tools_busy)
        .on_click(cx.listener(|this, _, _, cx| this.refresh_dlc_page(cx)));
    let mut content = div().w_full().flex().flex_col().gap_4().pb_6()
        .child(page_heading(
            "",
            "DLC",
            format!(
                "{status} · {} {} · {} {} · {} {} · {} {}",
                pick(lang, "共", "total"),
                page.entries.len(),
                Filter::Owned.label(lang),
                owned_count,
                Filter::NotOwned.label(lang),
                unowned_count,
                Filter::Unknown.label(lang),
                unknown_count
            ),
            refresh,
        ))
        .child(toolbar);
    if let Some(error) = &page.error {
        content = content.child(info_banner(error.clone(), Tone::Red));
    }
    if !page.can_write && visible.iter().any(|entry| entry.owned != Some(false) && entry.manageable) {
        content = content.child(muted(pick(lang, "游戏加载配置只读。", "The game load configuration is read-only.")));
    }
    if page.loading && page.entries.is_empty() {
        content = content.child(loading_state(pick(lang, "读取 DLC…", "Loading DLC…")));
    } else if visible.is_empty() && page.error.is_none() {
        let message = if !page.entries.is_empty() {
            pick(lang, "没有符合筛选条件的 DLC。", "No DLC match your filters.")
        } else if game.id == "cities_skylines_2" {
            pick(lang, "连接 Steam 后刷新 DLC 清单。", "Connect Steam and refresh to load the DLC catalog.")
        } else {
            pick(lang, "没有发现本地 DLC。", "No local DLC found.")
        };
        content = content.child(muted(message));
    }
    let columns = grid_columns(app.narrow);
    let focus_handle = page.focus.clone();
    let mut grid = div()
        .id("dlc-grid")
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .border(px(2.0))
        .border_color(gpui::rgb(theme::BG()))
        .track_focus(&focus_handle)
        .tab_index(0)
        .focus_visible(|style| style.border_color(gpui::rgb(theme::ACCENT_HOVER())))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            // The details panel holds its own controls; only the grid itself
            // should consume arrow keys.
            if !focus_handle.is_focused(window) {
                return;
            }
            let key = event.keystroke.key.as_str();
            let step = grid_columns(this.narrow) as isize;
            match key {
                "left" => this.move_dlc_selection(-1, cx),
                "right" => this.move_dlc_selection(1, cx),
                "up" => this.move_dlc_selection(-(step), cx),
                "down" => this.move_dlc_selection(step, cx),
                "enter" | "space" => {
                    if this.dlc_page.selected.is_none() {
                        this.move_dlc_selection(0, cx);
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
        }));
    for row in visible.chunks(columns) {
        let mut covers = div().flex().items_start().gap_3();
        for entry in row {
            covers = covers.child(render_cover(
                entry,
                page,
                lang,
                &cover_runs,
                motion_resolution,
                cx,
            ));
        }
        for _ in row.len()..columns {
            covers = covers.child(div().flex_1());
        }
        grid = grid.child(covers);
        if let Some(entry) = row.iter().find(|entry| page.details_shown.as_deref() == Some(entry.id.as_str())) {
            grid = grid.child(render_details(
                entry,
                page,
                lang,
                details_run.clone(),
                motion_resolution,
                cx,
            ));
        }
    }
    if !visible.is_empty() {
        content = content.child(grid);
    }
    if let Some(patch) = &page.patch {
        let patch_label = pick(lang, "本地补丁状态", "Local patch status");
        content = content.child(div().border_t_1().border_color(gpui::rgb(theme::BORDER_SOFT())).pt_2()
            .child(Button::new("dlc-patch-info")
                .label(patch_label)
                .tooltip(patch_label)
                .with_size(Size::Small)
                .ghost()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dlc_page.show_patch = !this.dlc_page.show_patch;
                    cx.notify();
                })))
            .when(page.show_patch, |this| this.child(
                div().flex().flex_col().gap_1().px_2().py_2()
                    .child(muted(if !patch.supported {
                        pick(lang, "未找到 Steam API 文件。", "No Steam API library found.")
                    } else if patch.loader_present || patch.configured {
                        pick(lang, "检测到本地补丁标记。", "Local patch markers detected.")
                    } else {
                        pick(lang, "未检测到本地补丁标记。", "No local patch markers detected.")
                    }))
                    .child(muted(format!("{} {}", patch.backups.len(), pick(lang, "份备份 · 只读", "backups · Read-only"))))
            )));
    }
    content.into_any_element()
}
