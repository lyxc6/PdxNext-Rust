//! Game library page: grid helpers, activation and rendering.

use gpui_kit::component::alert::Alert;
use gpui_kit::component::input::Input;
use gpui_kit::component::label::Label;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::contracts::*;

use crate::ui::motion;
use crate::ui::shared::*;
use crate::ui::shell::{AppView, LoadState};
use crate::ui::theme;

use super::cover::LIBRARY_POSTER_RATIO;
use super::detail::{library_detail_panel, LIBRARY_DETAIL_WIDTH};
use super::grid::LibraryGridContext;

/// Width of the fixed detail column and the gap between the two panes. The
/// grid gets whatever remains, so its posters follow the real viewport width
/// instead of a fixed-height tile stretched to the column width.
const LIBRARY_BODY_GAP: f32 = 16.0;
const LIBRARY_PANEL_PADDING: f32 = 4.0;
const LIBRARY_TILE_PADDING: f32 = 6.0;
/// Narrowest usable tile (padding included); wider windows add columns rather
/// than inflating each poster past a comfortable size.
const LIBRARY_MIN_TILE_WIDTH: f32 = 168.0;
const LIBRARY_MIN_GAP: f32 = 12.0;
const LIBRARY_MAX_GAP: f32 = 20.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct LibraryGridMetrics {
    pub(crate) columns: usize,
    pub(crate) gap: f32,
    pub(crate) cover_width: f32,
    pub(crate) cover_height: f32,
}

/// Lay out the poster grid from the projected content width: equal columns,
/// adaptive gutters and a true 2:3 cover at every size.
pub(crate) fn library_grid_metrics(content_width: f32, narrow: bool) -> LibraryGridMetrics {
    let panel_width = if narrow {
        content_width
    } else {
        (content_width - LIBRARY_DETAIL_WIDTH - LIBRARY_BODY_GAP).max(0.0)
    };
    let inner = (panel_width - LIBRARY_PANEL_PADDING * 2.0).max(0.0);
    let gap = (inner / 64.0).clamp(LIBRARY_MIN_GAP, LIBRARY_MAX_GAP);
    let columns = (((inner + gap) / (LIBRARY_MIN_TILE_WIDTH + gap)).floor() as usize).max(1);
    let tile_width = ((inner - gap * columns.saturating_sub(1) as f32) / columns as f32).max(0.0);
    let cover_width = (tile_width - LIBRARY_TILE_PADDING * 2.0).max(0.0);
    let cover_height = cover_width / LIBRARY_POSTER_RATIO;
    LibraryGridMetrics {
        columns,
        gap,
        cover_width,
        cover_height,
    }
}

/// Map a selected segment index to its library filter.
///
/// `0` (or any out-of-range position) is "all"; `1` and `2` are the two
/// narrower filters. Kept pure so the segmented control wiring stays testable
/// without a window.
pub(crate) fn library_filter_for_index(index: usize) -> crate::ui::shell::LibraryFilter {
    use crate::ui::shell::LibraryFilter;
    match index {
        1 => LibraryFilter::Full,
        2 => LibraryFilter::LaunchOnly,
        _ => LibraryFilter::All,
    }
}

impl AppView {
    pub(crate) fn focus_library_grid_from_search(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let games = self.filtered_games();
        if games.is_empty() {
            return;
        }
        let current = self
            .library_selected_id
            .as_ref()
            .and_then(|id| games.iter().position(|game| &game.id == id));
        let next = match current {
            Some(index) if delta > 0 => (index + 1).min(games.len() - 1),
            Some(index) if delta < 0 => index.saturating_sub(1),
            Some(index) => index,
            None if delta < 0 => games.len() - 1,
            None => 0,
        };
        self.library_selected_id = Some(games[next].id.clone());
        let columns = library_grid_metrics(self.content_width, self.narrow).columns;
        self.library_scroll
            .scroll_to_item(next / columns, ScrollStrategy::Nearest);
        self.library_list_focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn move_library_grid_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let games = self.filtered_games();
        if games.is_empty() {
            return;
        }
        let current = self
            .library_selected_id
            .as_ref()
            .and_then(|id| games.iter().position(|game| &game.id == id))
            .unwrap_or(0);
        let next = if delta > 0 {
            (current + 1).min(games.len() - 1)
        } else if current == 0 {
            games.len() - 1
        } else {
            current - 1
        };
        self.library_selected_id = Some(games[next].id.clone());
        let columns = library_grid_metrics(self.content_width, self.narrow).columns;
        self.library_scroll
            .scroll_to_item(next / columns, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Open a game from the library: switch the active game and return home.
    ///
    /// A failed switch restores the previous game so the user never lands on a
    /// blank shell. The active game is persisted by `set_active_game`, which is
    /// what makes the next launch restore the same selection.
    pub(crate) fn open_game_from_library(
        &mut self,
        game_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Single-game mode has nothing to switch; the library card still acts
        // as a way back to the home page.
        if self.effective.is_some() {
            self.goto(Route::Home, window, cx);
            return;
        }
        let Some(target) = self.games.iter().find(|game| game.id == game_id).cloned() else {
            self.notify_toast(
                pick(
                    self.lang,
                    "切换失败：未找到该游戏",
                    "Switch failed: game not found",
                ),
                Tone::Red,
                cx,
            );
            return;
        };
        if !self.is_demo() && !target.install_root.exists() {
            self.notify_toast(
                pick(
                    self.lang,
                    "切换失败：安装目录不可用",
                    "Switch failed: install folder is unavailable",
                ),
                Tone::Red,
                cx,
            );
            return;
        }
        if self.active_game_id.as_deref() == Some(target.id.as_str()) {
            self.goto(Route::Home, window, cx);
            return;
        }
        self.library_selected_id = Some(target.id.clone());
        self.library_home_pending = Some(target.id);
        cx.notify();
    }

    pub(crate) fn finish_library_home_switch(
        &mut self,
        target_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.route != Route::Library
            || self.library_home_pending.as_deref() != Some(target_id)
            || self.library_selected_id.as_deref() != Some(target_id)
        {
            return;
        }
        self.library_home_pending = None;
        let previous = self.active_game_id.clone();
        self.set_active_game(target_id.to_owned(), cx);
        if self
            .active_game()
            .map(|game| game.id != target_id)
            .unwrap_or(true)
        {
            if let Some(previous) = previous {
                self.set_active_game(previous, cx);
            }
            self.notify_toast(
                pick(
                    self.lang,
                    "切换失败，已恢复原游戏",
                    "Switch failed; restored the previous game",
                ),
                Tone::Red,
                cx,
            );
            return;
        }
        self.goto(Route::Home, window, cx);
    }

    /// Launch a game directly from its library card, making it active first so
    /// the launch reads the right install and writes the right configuration.
    pub(crate) fn launch_game_from_library(&mut self, game_id: String, cx: &mut Context<Self>) {
        if self.effective.is_none() && self.active_game_id.as_deref() != Some(game_id.as_str()) {
            self.set_active_game(game_id, cx);
        }
        self.launch_active(cx);
    }

    pub(crate) fn page_library(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let games = self.filtered_games();
        let total_games = if self.effective.is_some() {
            1
        } else {
            self.games.len()
        };
        let active_id = self.active_game_id.clone();
        let selected_id = self
            .library_selected_id
            .clone()
            .filter(|id| games.iter().any(|game| &game.id == id))
            .or_else(|| {
                games
                    .iter()
                    .find(|game| active_id.as_deref() == Some(game.id.as_str()))
                    .map(|game| game.id.clone())
            })
            .or_else(|| games.first().map(|game| game.id.clone()));
        let selected_game = selected_id
            .as_ref()
            .and_then(|id| games.iter().find(|game| &game.id == id).cloned());

        if games.is_empty() && self.load_state == LoadState::Loading {
            return self.page_shell(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(loading_state(pick(
                        lang,
                        "正在扫描已安装游戏…",
                        "Scanning installed games…",
                    )))
                    .into_any_element(),
            );
        }
        if games.is_empty() && total_games == 0 {
            if let LoadState::Error(error) = &self.load_state {
                return self.page_shell(
                    div()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    Alert::error("library-scan-error", error.clone())
                                        .title(pick(lang, "无法扫描游戏库", "Could not scan game library"))
                                        .w_full(),
                                )
                                .child(div().child(action_button(
                                    "library-retry",
                                    pick(lang, "重新扫描", "Scan again"),
                                    ButtonKind::Secondary,
                                    cx.listener(|this, _, _, cx| this.reload(cx)),
                                ))),
                        )
                        .into_any_element(),
                );
            }
            return self.page_shell(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(self.no_game_empty(cx))
                    .into_any_element(),
            );
        }

        let count_label = if games.len() == total_games {
            format!("{} {}", total_games, pick(lang, "个游戏", "games"))
        } else {
            format!(
                "{} / {} {}",
                games.len(),
                total_games,
                pick(lang, "个游戏", "games")
            )
        };
        let typography = theme::typography();
        let helper_size = typography.helper();
        let ui_family = typography.font_family.clone();
        let motion_resolution = motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        );
        let suggest_items: Vec<SuggestItem> = self
            .games
            .iter()
            .flat_map(|game| {
                let mut rows = vec![SuggestItem::new(
                    game.display_name.clone(),
                    pick(lang, "游戏", "Game"),
                )];
                if !game.id.is_empty() && !game.id.eq_ignore_ascii_case(&game.display_name) {
                    rows.push(SuggestItem::new(game.id.clone(), pick(lang, "简称", "ID")));
                }
                rows
            })
            .collect();
        let search_repo = self
            .app_data
            .as_ref()
            .map(|d| d.repos().search_history.clone());
        let library_suggest = search_suggest_state(
            &self.search_suggests,
            "library",
            &self.library_input,
            search_repo,
            suggest_items,
            lang,
            window,
            cx,
            None,
        );
        let toolbar = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(if self.narrow { 210.0 } else { 260.0 }))
                    .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        let key = event.keystroke.key.as_str();
                        if (key == "down" || key == "up")
                            && this.search_suggests.has_suggestions("library", cx)
                        {
                            return;
                        }
                        if key == "down" || key == "up" || key == "tab" {
                            this.focus_library_grid_from_search(
                                match key {
                                    "down" => 1,
                                    "up" => -1,
                                    _ => 0,
                                },
                                window,
                                cx,
                            );
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        Input::new(&self.library_input)
                            .list(&library_suggest)
                            .w_full()
                            .h(px(typography.control_height())),
                    ),
            )
            .child(segmented_choice(
                "library-filter",
                vec![
                    (
                        pick(lang, "全部", "All").to_string(),
                        self.library_filter == crate::ui::shell::LibraryFilter::All,
                    ),
                    (
                        pick(lang, "完整支持", "Full support").to_string(),
                        self.library_filter == crate::ui::shell::LibraryFilter::Full,
                    ),
                    (
                        pick(lang, "仅启动", "Launch only").to_string(),
                        self.library_filter == crate::ui::shell::LibraryFilter::LaunchOnly,
                    ),
                ],
                true,
                cx,
                |this, index, cx| {
                    this.library_filter = library_filter_for_index(index);
                    cx.notify();
                },
            ))
            .child(action_button(
                "library-refresh",
                pick(lang, "刷新", "Refresh"),
                ButtonKind::Secondary,
                cx.listener(|this, _, _, cx| this.reload(cx)),
            ));
        let header = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div().flex().flex_row().items_baseline().gap_2().child(
                    Label::new(count_label)
                        .text_color(gpui::rgb(theme::MUTED()))
                        .text_size(px(helper_size))
                        .font_family(ui_family.clone()),
                ),
            )
            .child(toolbar);
        let no_filtered_games = games.is_empty();
        let columns = library_grid_metrics(self.content_width, self.narrow).columns;
        let grid_rows = if games.is_empty() {
            0
        } else {
            games.len().div_ceil(columns)
        };
        // The tile keeps the cover art at a stable size and grows the caption
        // band with the density preset, so the grid rhythm matches the list
        // rows on the other product pages.
        let grid_metrics = library_grid_metrics(self.content_width, self.narrow);
        let cover_width = grid_metrics.cover_width;
        let cover_height = grid_metrics.cover_height;
        let caption_height = typography.line_height() * 2.0 + 14.0;
        let tile_height = cover_height + caption_height;
        let cover_motion = motion::MotionSpec::preset(motion::MotionPreset::Quick)
            .opacity(0.72, 1.0)
            .resolve(motion_resolution);
        let grid_context = LibraryGridContext {
            games: games.clone(),
            selected_id: selected_id.clone(),
            active_id: active_id.clone(),
            columns,
            grid_rows,
            tile_height,
            gap: grid_metrics.gap,
            cover_width,
            cover_height,
            compact_tiles: self.narrow,
            allow_online: self.settings.online_images_enabled,
            cover_motion,
            lang,
        };
        let list_panel = self.library_grid_panel(grid_context, cx);
        let detail_wrap =
            library_detail_panel(self, selected_game.as_ref(), active_id.as_deref(), lang, cx);
        let mut body = div().w_full().flex().items_start().gap_4().when(!self.narrow, |this| this.flex_1().min_h_0());
        body = if self.narrow || no_filtered_games {
            body.flex_col()
        } else {
            body.flex_row()
        };
        body = body.child(list_panel);
        if !no_filtered_games {
            body = body.child(detail_wrap);
        }
        let mut content = div().flex().flex_col().gap_4().child(header).when(!self.narrow, |this| this.flex_1().min_h_0());
        match &self.load_state {
            LoadState::Loading => {
                content = content.child(
                    Alert::info(
                        "library-loading",
                        pick(
                            lang,
                            "正在刷新已安装游戏与 Steam 库…",
                            "Refreshing installed games and Steam libraries…",
                        ),
                    )
                    .w_full(),
                );
            }
            LoadState::Error(error) => {
                content = content.child(
                    Alert::error(
                        "library-load-error",
                        format!(
                            "{}：{}",
                            pick(
                                lang,
                                "刷新失败，当前显示上次结果",
                                "Refresh failed; showing the previous scan"
                            ),
                            error
                        ),
                    )
                    .w_full(),
                );
            }
            LoadState::Ready => {}
        }
        // Wide windows give the two panes a definite viewport: the shell must
        // not also scroll. Narrow windows keep one outer page scroll for the
        // stacked list and detail, with no inner scrolling viewport.
        if self.narrow {
            return self.page_shell(content.child(body).into_any_element());
        }
        div()
            .w_full()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .child(content.flex_1().min_h_0().child(body))
            .into_any_element()
    }
}

#[cfg(test)]
#[path = "render_tests.rs"]
mod tests;
