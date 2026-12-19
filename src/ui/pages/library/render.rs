//! Game library page: grid helpers, activation and rendering.

use std::ops::Range;

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{
    ContextMenuExt as _, PopupMenu, PopupMenuItem,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::contracts::*;

use crate::ui::motion;
use crate::ui::shared::*;
use crate::ui::shell::{game_monogram, AppView, LoadState};
use crate::ui::theme;

use super::super::shared_page::*;
use super::cover::{library_card_cover, LIBRARY_POSTER_RATIO};

/// Width of the fixed detail column and the gap between the two panes. The
/// grid gets whatever remains, so its posters follow the real viewport width
/// instead of a fixed-height tile stretched to the column width.
const LIBRARY_DETAIL_WIDTH: f32 = 430.0;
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
    let tile_width =
        ((inner - gap * columns.saturating_sub(1) as f32) / columns as f32).max(0.0);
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
        let Some(target) = self
            .games
            .iter()
            .find(|game| game.id == game_id)
            .cloned()
        else {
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
        let previous = self.active_game_id.clone();
        if previous.as_deref() != Some(target.id.as_str()) {
            self.set_active_game(target.id.clone(), cx);
        }
        if self
            .active_game()
            .map(|game| game.id != target.id)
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

    pub(crate) fn page_library(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let view = cx.entity();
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
                        .child(error_state(
                            pick(lang, "无法扫描游戏库", "Could not scan game library"),
                            error.clone(),
                            Some(action_button(
                                "library-retry",
                                pick(lang, "重新扫描", "Scan again"),
                                ButtonKind::Secondary,
                                cx.listener(|this, _, _, cx| this.reload(cx)),
                            )),
                        ))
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
        let body_size = typography.body();
        let table_size = typography.table();
        let helper_size = typography.helper();
        let title_size = typography.title_size();
        let ui_family = typography.font_family.clone();
        let mono_family = typography.mono_family.clone();
        let motion_resolution = motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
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
                cx,
                |this, index, cx| {
                    this.library_filter = library_filter_for_index(index);
                    cx.notify();
                },
            ))
            .child(action_button(
                "library-refresh",
                pick(lang, "刷新", "Refresh"),
                ButtonKind::Ghost,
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
                div()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .gap_2()
                    .child(
                        Label::new(count_label)
                            .text_color(gpui::rgb(theme::MUTED()))
                            .text_size(px(helper_size))
                            .font_family(ui_family.clone()),
                    ),
            )
            .child(toolbar);

        let no_filtered_games = games.is_empty();
        let selected_for_rows = selected_id.clone();
        let active_for_rows = active_id.clone();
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
        let grid_gap = grid_metrics.gap;
        let cover_width = grid_metrics.cover_width;
        let cover_height = grid_metrics.cover_height;
        let caption_height = typography.line_height() * 2.0 + 14.0;
        let tile_height = cover_height + caption_height;
        // Keep the viewport a whole number of tiles so the virtual list never
        // ends on a half row (blank strip) after clamping.
        let list_height = {
            let target = (grid_rows as f32 * tile_height).clamp(
                if self.narrow { 300.0 } else { 420.0 },
                if self.narrow { 620.0 } else { 780.0 },
            );
            (target / tile_height).floor().max(1.0) * tile_height
        };
        let cover_motion = motion::MotionSpec::preset(motion::MotionPreset::Quick)
            .opacity(0.72, 1.0)
            .resolve(motion_resolution);
        let list_content: AnyElement = if games.is_empty() {
            let query_empty = self.library_draft.trim().is_empty();
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .py_10()
                .child(
                    Label::new(if query_empty {
                        pick(lang, "此筛选下没有游戏", "No games in this filter")
                    } else {
                        pick(lang, "没有匹配的游戏", "No matching games")
                    })
                    .text_color(gpui::rgb(theme::MUTED()))
                    .text_size(px(body_size))
                    .font_family(ui_family.clone()),
                )
                .when(!query_empty, |this| {
                    this.child(action_button(
                        "library-clear-search",
                        pick(lang, "清除搜索", "Clear search"),
                        ButtonKind::Ghost,
                        cx.listener(|this, _, window, cx| {
                            this.library_draft.clear();
                            this.library_input
                                .update(cx, |state, cx| state.set_value("", window, cx));
                            cx.notify();
                        }),
                    ))
                })
                .into_any_element()
        } else {
            let rows_for_list = games.clone();
            let compact_tiles = self.narrow;
            let data_root_for_rows = self.data_root.clone();
            let allow_online_for_rows = self.settings.online_images_enabled;
            uniform_list(
                "library-games",
                grid_rows,
                cx.processor(move |_this: &mut Self, range: Range<usize>, _window, cx| {
                    // Resolve the families inside the closure so the outer
                    // copies stay available to the detail panel.
                    let ui_family = theme::typography().font_family;
                    let mono_family = theme::typography().mono_family;
                    range
                        .map(|row_index| {
                            let mut row = div()
                                .w_full()
                                .h(px(tile_height))
                                .flex()
                                .flex_row()
                                .items_start()
                                .gap(px(grid_gap));
                            let start = row_index * columns;
                            for column in 0..columns {
                                let index = start + column;
                                let Some(game) = rows_for_list.get(index) else {
                                    row = row.child(div().flex_1().min_w_0());
                                    continue;
                                };
                                let is_selected =
                                    selected_for_rows.as_deref() == Some(game.id.as_str());
                                let is_active =
                                    active_for_rows.as_deref() == Some(game.id.as_str());
                                let id_for_click = game.id.clone();
                                let id_for_menu = game.id.clone();
                                let version = if game.raw_version.trim().is_empty() {
                                    game.version.clone()
                                } else {
                                    game.raw_version.clone()
                                };
                                let name = ellipsize(
                                    &game.display_name,
                                    if compact_tiles { 18 } else { 22 },
                                );
                                row = row.child(
                                    div()
                                        .id(("library-tile", index))
                                        .role(gpui_kit::accesskit::Role::Button)
                                        .aria_label(game.display_name.clone())
                                        .accessibility_id(format!("library.game.{index}"))
                                        .flex_1()
                                        .min_w_0()
                                        .h(px(tile_height - 4.0))
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .p(px(6.0))
                                        .rounded_lg()
                                        .when(is_selected, |this| {
                                            this.bg(gpui::rgb(theme::SURFACE_HI()))
                                                .border_1()
                                                .border_color(gpui::rgb(theme::ACCENT()))
                                        })
                                        .cursor_pointer()
                                        .hover(|style| style.bg(gpui::rgb(theme::SURFACE())))
                                        .on_click(cx.listener(
                                            move |this, event: &ClickEvent, window, cx| {
                                                if event.click_count() >= 2 {
                                                    this.open_game_from_library(
                                                        id_for_click.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                } else {
                                                    this.set_library_selection(
                                                        id_for_click.clone(),
                                                        cx,
                                                    );
                                                    window.focus(&this.library_list_focus, cx);
                                                }
                                            },
                                        ))
                                        .context_menu({
                                            let menu_id = id_for_menu.clone();
                                            let menu_name = game.display_name.clone();
                                            let menu_root = game.install_root.clone();
                                            let menu_active = is_active;
                                            let menu_can_launch = game.capabilities.launch;
                                            let menu_has_root = game.install_root.is_dir();
                                            let view = view.clone();
                                            move |menu: PopupMenu, _, _| {
                                                let launch_id = menu_id.clone();
                                                let set_id = menu_id.clone();
                                                let open_path = menu_root.clone();
                                                let launch_view = view.clone();
                                                let set_view = view.clone();
                                                let menu = menu
                                                    .item(
                                                        PopupMenuItem::new(pick(lang, "启动游戏", "Launch game"))
                                                            .disabled(!menu_can_launch)
                                                            .on_click(move |_, _, cx| {
                                                                let _ = launch_view.update(cx, |this, cx| {
                                                                    this.launch_game_from_library(
                                                                        launch_id.clone(),
                                                                        cx,
                                                                    );
                                                                });
                                                            }),
                                                    )
                                                    .item(
                                                        PopupMenuItem::new(if menu_active {
                                                            pick(lang, "当前游戏", "Current game")
                                                        } else {
                                                            pick(lang, "设为当前游戏", "Set as current game")
                                                        })
                                                        .disabled(menu_active)
                                                        .on_click(move |_, _, cx| {
                                                            let _ = set_view.update(cx, |this, cx| {
                                                                this.set_active_game(set_id.clone(), cx);
                                                                this.notify_toast(
                                                                    pick(
                                                                        this.lang,
                                                                        "已切换当前游戏",
                                                                        "Active game switched",
                                                                    ),
                                                                    Tone::Green,
                                                                    cx,
                                                                );
                                                            });
                                                        }),
                                                    )
                                                    .separator()
                                                    .item(
                                                        PopupMenuItem::new(pick(lang, "打开安装目录", "Open install folder"))
                                                            .disabled(!menu_has_root)
                                                            .on_click({
                                                                let open_path = open_path.clone();
                                                                let menu_name = menu_name.clone();
                                                                move |_, _, _cx| {
                                                                    if let Err(error) = open_external_target(
                                                                        &open_path.display().to_string(),
                                                                    ) {
                                                                        eprintln!(
                                                                            "failed to open {}: {error}",
                                                                            menu_name
                                                                        );
                                                                    }
                                                                }
                                                            }),
                                                    );
                                                menu
                                            }
                                        })
                                        .child(
                                            {
                                                let cover = div()
                                                    .w(px(cover_width))
                                                    .h(px(cover_height))
                                                    .rounded_md()
                                                    .overflow_hidden()
                                                    .bg(gpui::rgb(theme::SURFACE_HI()))
                                                    .child(library_card_cover(game, &data_root_for_rows, allow_online_for_rows, cx));
                                                if is_selected {
                                                    page_motion(
                                                        cover,
                                                        ("library-cover", index),
                                                        cover_motion,
                                                        |this, resolved, raw| {
                                                            this.opacity(resolved.opacity(raw))
                                                        },
                                                    )
                                                } else {
                                                    cover.into_any_element()
                                                }
                                            },
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .child(
                                                            Label::new(name)
                                                                .text_color(gpui::rgb(theme::TEXT()))
                                                                .text_size(px(table_size))
                                                                .font_family(ui_family.clone()),
                                                        ),
                                                )
                                                .when(is_active, |this| {
                                                    this.child(
                                                        Label::new(pick(
                                                            lang, "当前", "Current",
                                                        ))
                                                        .text_color(gpui::rgb(if is_selected {
                                                            theme::ACCENT_HOVER()
                                                        } else {
                                                            theme::ACCENT()
                                                        }))
                                                        .text_size(px(helper_size))
                                                        .font_family(ui_family.clone()),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .child(
                                                    Label::new(meta_join(&[
                                                        version.as_str(),
                                                        support_level_label(game.support, lang),
                                                    ]))
                                                    .text_color(gpui::rgb(theme::MUTED()))
                                                    .text_size(px(helper_size))
                                                    .font_family(mono_family.clone()),
                                                ),
                                        ),
                                );
                            }
                            row
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.library_scroll)
            .w_full()
            .h(px(list_height))
            .into_any_element()
        };
        let list_panel = div()
            .id("library-list-region")
            .when(self.narrow || no_filtered_games, |this| this.w_full())
            .when(!(self.narrow || no_filtered_games), |this| {
                this.flex_1().min_w_0()
            })
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(gpui::rgb(theme::BG()))
            .border_1()
            .border_color(gpui::rgb(theme::BG()))
            .p(px(4.0))
            .overflow_hidden()
            .track_focus(&self.library_list_focus)
            .focus_visible(|style| {
                style
                    .border_color(gpui::rgb(theme::ACCENT()))
                    .bg(gpui::rgb(theme::BG()))
            })
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let modifiers = event.keystroke.modifiers;
                if key == "down" {
                    this.move_library_grid_selection(1, cx);
                    cx.stop_propagation();
                } else if key == "up" {
                    this.move_library_grid_selection(-1, cx);
                    cx.stop_propagation();
                } else if key == "enter" {
                    if let Some(id) = this.library_selected_id.clone() {
                        match library_activation(1, modifiers.control, modifiers.shift) {
                            LibraryActivation::SetCurrent => {
                                this.set_active_game(id, cx);
                                this.notify_toast(
                                    pick(this.lang, "已切换当前游戏", "Active game switched"),
                                    Tone::Green,
                                    cx,
                                );
                            }
                            LibraryActivation::Launch => {
                                this.launch_game_from_library(id, cx);
                            }
                            LibraryActivation::Open | LibraryActivation::Preview => {
                                this.open_game_from_library(id, window, cx);
                            }
                        }
                    }
                    cx.stop_propagation();
                } else if key == "o" && modifiers.control {
                    let install_root = this
                        .library_selected_id
                        .as_ref()
                        .and_then(|id| this.games.iter().find(|game| &game.id == id))
                        .map(|game| game.install_root.display().to_string());
                    if let Some(root) = install_root {
                        if let Err(error) = open_external_target(&root) {
                            this.action_error = Some(error.to_string());
                        }
                    }
                    cx.stop_propagation();
                } else if key == "escape" {
                    this.library_input
                        .update(cx, |state, cx| state.focus(window, cx));
                    cx.stop_propagation();
                }
                cx.notify();
            }))
            .child(list_content);

        let detail_panel: AnyElement = if let Some(game) = selected_game {
            let is_active = active_id.as_deref() == Some(game.id.as_str());
            let game_id_launch = game.id.clone();
            let game_id_set = game.id.clone();
            let game_id_mods = game.id.clone();
            let game_id_playsets = game.id.clone();
            let game_id_dlc = game.id.clone();
            let game_id_diag = game.id.clone();
            let capabilities = game.capabilities;
            let mut action_row = div().flex().flex_row().flex_wrap().items_center().gap_2();
            action_row = action_row.child(action_button(
                "library-launch",
                pick(lang, "启动游戏", "Launch game"),
                ButtonKind::Primary,
                cx.listener(move |this, _, _, cx| {
                    let id = game_id_launch.clone();
                    if this.active_game_id.as_deref() != Some(id.as_str()) {
                        this.set_active_game(id, cx);
                    }
                    this.launch_active(cx);
                }),
            ));
            if !is_active {
                action_row = action_row.child(action_button(
                    "library-set-active",
                    pick(lang, "设为当前游戏", "Set as current game"),
                    ButtonKind::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        let id = game_id_set.clone();
                        this.set_active_game(id, cx);
                        this.notify_toast(
                            pick(this.lang, "已切换当前游戏", "Active game switched"),
                            Tone::Green,
                            cx,
                        );
                    }),
                ));
            }
            if capabilities.mod_library {
                action_row = action_row.child(action_button(
                    "library-manage-mods",
                    pick(lang, "管理 Mod", "Manage mods"),
                    ButtonKind::Secondary,
                    cx.listener(move |this, _, window, cx| {
                        let id = game_id_mods.clone();
                        this.set_active_game(id, cx);
                        this.goto(Route::ModLibrary, window, cx);
                    }),
                ));
            }
            if capabilities.playsets {
                action_row = action_row.child(action_button(
                    "library-playsets",
                    pick(lang, "播放集", "Playsets"),
                    ButtonKind::Secondary,
                    cx.listener(move |this, _, window, cx| {
                        let id = game_id_playsets.clone();
                        this.set_active_game(id, cx);
                        this.goto(Route::Playsets, window, cx);
                    }),
                ));
            }
            let mut more_actions = div().flex().flex_row().flex_wrap().items_center().gap_1();
            if capabilities.dlc {
                more_actions = more_actions.child(action_button(
                    "library-dlc",
                    "DLC",
                    ButtonKind::Ghost,
                    cx.listener(move |this, _, window, cx| {
                        let id = game_id_dlc.clone();
                        this.set_active_game(id, cx);
                        this.goto(Route::Dlc, window, cx);
                    }),
                ));
            }
            more_actions = more_actions.child(action_button(
                "library-diagnostics",
                pick(lang, "诊断", "Diagnostics"),
                ButtonKind::Ghost,
                cx.listener(move |this, _, window, cx| {
                    let id = game_id_diag.clone();
                    this.set_active_game(id, cx);
                    this.goto(Route::Diagnostics, window, cx);
                }),
            ));
            let monogram = game_monogram(&game.id);
            let hero_height = if self.narrow { px(172.0) } else { px(220.0) };
            let hero: AnyElement = match game_detail_art(&game) {
                Some((path, true)) => {
                    let fallback_monogram = monogram.clone();
                    let fallback_family = ui_family.clone();
                    div()
                        .w_full()
                        .h(hero_height)
                        .flex_shrink_0()
                        .rounded_lg()
                        .bg(gpui::rgb(theme::SURFACE_HI()))
                        .border_1()
                        .border_color(gpui::rgb(theme::BORDER_SOFT()))
                        .overflow_hidden()
                        .child(
                            img(path)
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .with_fallback(move || {
                                    div()
                                        .size_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            Label::new(fallback_monogram.clone())
                                                .text_color(gpui::rgb(theme::MUTED()))
                                                .text_size(px(title_size))
                                                .font_family(fallback_family.clone())
                                                .font_semibold(),
                                        )
                                        .into_any_element()
                                }),
                        )
                        .into_any_element()
                }
                Some((path, false)) => {
                    let fallback_monogram = monogram.clone();
                    let fallback_family = ui_family.clone();
                    div()
                        .w_full()
                        .h(hero_height)
                        .flex_shrink_0()
                        .rounded_lg()
                        .bg(gpui::rgb(theme::SURFACE_HI()))
                        .border_1()
                        .border_color(gpui::rgb(theme::BORDER_SOFT()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            img(path)
                                .w(px(240.0))
                                .h(px(116.0))
                                .object_fit(ObjectFit::Contain)
                                .with_fallback(move || {
                                    div()
                                        .size_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            Label::new(fallback_monogram.clone())
                                                .text_color(gpui::rgb(theme::MUTED()))
                                                .text_size(px(title_size))
                                                .font_family(fallback_family.clone())
                                                .font_semibold(),
                                        )
                                        .into_any_element()
                                }),
                        )
                        .into_any_element()
                }
                None => match bundled_game_art(&game.id) {
                    Some(image) => div()
                        .w_full()
                        .h(hero_height)
                        .flex_shrink_0()
                        .rounded_lg()
                        .bg(gpui::rgb(theme::SURFACE_HI()))
                        .border_1()
                        .border_color(gpui::rgb(theme::BORDER_SOFT()))
                        .overflow_hidden()
                        .child(img(image).size_full().object_fit(ObjectFit::Cover))
                        .into_any_element(),
                    None => div()
                        .w_full()
                        .h(hero_height)
                        .flex_shrink_0()
                        .rounded_lg()
                        .bg(gpui::rgb(theme::SURFACE_HI()))
                        .border_1()
                        .border_color(gpui::rgb(theme::BORDER_SOFT()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Label::new(monogram)
                                .text_color(gpui::rgb(theme::MUTED()))
                                .text_size(px(title_size))
                                .font_family(ui_family.clone())
                                .font_semibold(),
                        )
                        .into_any_element(),
                },
            };
            let capability_rows = [
                (capabilities.launch, pick(lang, "启动", "Launch")),
                (capabilities.playsets, pick(lang, "播放集", "Playsets")),
                (
                    capabilities.mod_library,
                    pick(lang, "Mod 库", "Mod library"),
                ),
                (capabilities.workshop, pick(lang, "创意工坊", "Workshop")),
                (
                    capabilities.mod_studio,
                    pick(lang, "Mod 创作", "Mod Studio"),
                ),
                (capabilities.dlc, "DLC"),
                (capabilities.saves, pick(lang, "存档", "Saves")),
                (
                    capabilities.achievements,
                    pick(lang, "成就", "Achievements"),
                ),
                (capabilities.diagnostics, pick(lang, "诊断", "Diagnostics")),
            ];
            let available_capabilities: Vec<&'static str> = capability_rows
                .iter()
                .filter_map(|(available, label)| available.then_some(*label))
                .collect();
            let version_text = if game.raw_version.trim().is_empty() {
                game.version.clone()
            } else {
                game.raw_version.clone()
            };
            let support_text = support_level_label(game.support, lang);
            card()
                .p_5()
                .gap_4()
                .child(hero)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    Label::new(game.display_name.clone())
                                        .text_color(gpui::rgb(theme::TEXT()))
                                        .text_size(px(title_size))
                                        .font_family(ui_family.clone())
                                        .font_semibold(),
                                )
                                .when(is_active, |this| {
                                    this.child(
                                        Label::new(pick(lang, "当前游戏", "Current game"))
                                            .text_color(gpui::rgb(theme::ACCENT()))
                                            .text_size(px(helper_size))
                                            .font_family(ui_family.clone()),
                                    )
                                }),
                        )
                        .child(
                            Label::new(meta_join(&[version_text.as_str(), support_text]))
                                .text_color(gpui::rgb(theme::MUTED()))
                                .text_size(px(table_size))
                                .font_family(mono_family.clone()),
                        )
                        .child(
                            Label::new(pick(
                                lang,
                                "单击预览 · 双击切换并返回首页 · 右键更多操作",
                                "Click to preview · Double-click to switch and go home · Right-click for more",
                            ))
                            .text_color(gpui::rgb(theme::MUTED()))
                            .text_size(px(helper_size))
                            .font_family(ui_family.clone()),
                        ),
                )
                .child(action_row)
                .child(div().w_full().h(px(1.0)).bg(gpui::rgb(theme::BORDER_SOFT())))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            Label::new(pick(lang, "安装位置", "Install location"))
                                .text_color(gpui::rgb(theme::MUTED()))
                                .text_size(px(helper_size))
                                .font_family(ui_family.clone()),
                        )
                        .child(
                            Label::new(game.install_root.display().to_string())
                                .text_color(gpui::rgb(theme::MUTED()))
                                .text_size(px(helper_size))
                                .font_family(mono_family.clone()),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .child(key_value(
                            "Steam App ID",
                            game.app_id
                                .map(|id| id.to_string())
                                .unwrap_or_else(|| "…".into()),
                        ))
                        .child(key_value(
                            pick(lang, "格式版本", "Format version"),
                            format_version_label(&game, lang),
                        ))
                        .child(key_value(
                            pick(lang, "发现来源", "Discovery source"),
                            game.discovery_source.clone(),
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            Label::new(pick(lang, "支持的能力", "Supported capabilities"))
                                .text_color(gpui::rgb(theme::MUTED()))
                                .text_size(px(helper_size))
                                .font_family(ui_family.clone()),
                        )
                        .child(
                            Label::new(available_capabilities.join("  ·  "))
                                .text_color(gpui::rgb(theme::MUTED()))
                                .text_size(px(helper_size))
                                .font_family(ui_family.clone()),
                        ),
                )
                .child(more_actions)
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .justify_center()
                .p_10()
                .child(
                    Label::new(pick(lang, "从左侧选择游戏", "Select a game on the left"))
                            .text_color(gpui::rgb(theme::MUTED()))
                            .text_size(px(helper_size))
                            .font_family(ui_family.clone()),
                )
                .into_any_element()
        };
        let detail_panel = page_motion(
            div().w_full().child(detail_panel),
            (
                ElementId::from("library-detail"),
                selected_id.clone().unwrap_or_default(),
            ),
            motion::MotionSpec::fade_slide(6.0).resolve(motion_resolution),
            |this, resolved, raw| {
                this.opacity(resolved.opacity(raw))
                    .mt(px(resolved.offset_y(raw)))
            },
        );
        let detail_wrap = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            // Keep the last actions clear of the scroll viewport edge.
            .pb_8()
            .when(!self.narrow, |this| {
                this.w(px(430.0)).flex_shrink_0()
            })
            .child(detail_panel);
        let mut body = div().w_full().flex().items_start().gap_4();
        body = if self.narrow || no_filtered_games {
            body.flex_col()
        } else {
            body.flex_row()
        };
        body = body.child(list_panel);
        if !no_filtered_games {
            body = body.child(detail_wrap);
        }
        let mut content = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(header);
        match &self.load_state {
            LoadState::Loading => {
                content = content.child(info_banner(
                    pick(
                        lang,
                        "正在刷新已安装游戏与 Steam 库…",
                        "Refreshing installed games and Steam libraries…",
                    ),
                    Tone::Blue,
                ));
            }
            LoadState::Error(error) => {
                content = content.child(info_banner(
                    format!(
                        "{}：{}",
                        pick(lang, "刷新失败，当前显示上次结果", "Refresh failed; showing the previous scan"),
                        error
                    ),
                    Tone::Red,
                ));
            }
            LoadState::Ready => {}
        }
        self.page_shell(content.child(body).into_any_element())
    }

    #[allow(dead_code)]
    pub(crate) fn page_library_legacy(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let installed: Vec<GameInstallation> = if self.effective.is_some() {
            self.active_game().into_iter().collect()
        } else {
            self.games.clone()
        };
        let found = installed.len();
        let page_head = page_heading(
            "GAME LIBRARY / 游戏库",
            pick(lang, "游戏库", "Game Library"),
            pick(
                lang,
                "发现本机安装，查看支持级别与能力边界；切换游戏后各页面共享当前上下文。",
                "Discover local installs and inspect support tiers and capabilities. Switching a game updates the shared workspace context.",
            ),
            badge(
                format!("{} {}", found, pick(lang, "个已发现", "found")),
                if found > 0 { BadgeTone::Blue } else { BadgeTone::Gold },
            ),
        );
        if installed.is_empty() {
            let body = match &self.load_state {
                LoadState::Loading => loading_state(pick(
                    lang,
                    "正在扫描 Steam 库与官方独立安装目录…",
                    "Scanning Steam libraries and standalone installs…",
                ))
                .into_any_element(),
                LoadState::Error(error) => error_state(
                    pick(lang, "游戏发现失败", "Game discovery failed"),
                    error.clone(),
                    Some(action_button(
                        "library-retry-discovery",
                        pick(lang, "重新扫描", "Scan again"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.reload(cx)),
                    )),
                )
                .into_any_element(),
                LoadState::Ready => self.no_game_empty(cx),
            };
            return self.page_shell(
                div()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .child(page_head)
                    .child(body)
                    .into_any_element(),
            );
        }
        let active_id = self.active_game_id.clone();
        let full_count = installed
            .iter()
            .filter(|game| game.support == SupportLevel::Full)
            .count();
        let launch_only_count = installed
            .iter()
            .filter(|game| game.support == SupportLevel::LaunchOnly)
            .count();
        let active_name = self
            .active_game()
            .map(|game| game.display_name)
            .unwrap_or_else(|| "…".to_string());
        let stats = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap_3()
            .child(stat_card(
                pick(lang, "已发现", "Detected"),
                found.to_string(),
                pick(lang, "本机安装", "local installs"),
                Tone::Blue,
            ))
            .child(stat_card(
                pick(lang, "完整支持", "Full support"),
                full_count.to_string(),
                pick(lang, "内容管理", "content management"),
                Tone::Green,
            ))
            .child(stat_card(
                pick(lang, "仅启动", "Launch only"),
                launch_only_count.to_string(),
                pick(lang, "能力边界", "capability boundary"),
                Tone::Gold,
            ))
            .child(stat_card(
                pick(lang, "当前游戏", "Active game"),
                game_monogram(&self.active_game_id.clone().unwrap_or_default()),
                active_name,
                Tone::Accent,
            ));
        let mut cards = div().w_full().flex().flex_col().gap_3();
        for (index, game) in installed.into_iter().enumerate() {
            let is_active = active_id.as_deref() == Some(game.id.as_str());
            let monogram = game_monogram(&game.id);
            let game_id_for_switch = game.id.clone();
            let game_id_for_mods = game.id.clone();
            let app_id = game
                .app_id
                .map(|id| id.to_string())
                .unwrap_or_else(|| "…".to_string());
            let source = if self.is_demo() {
                pick(lang, "DEMO 工作区", "DEMO workspace")
            } else if game.discovery_source.to_ascii_lowercase().contains("steam") {
                "Steam"
            } else {
                pick(lang, "独立安装", "Standalone install")
            };
            let mut actions = div().flex().flex_row().flex_wrap().gap_2();
            if is_active {
                actions = actions
                    .child(badge(
                        pick(lang, "当前游戏", "Active game"),
                        BadgeTone::Accent,
                    ))
                    .child(action_button(
                        "library-open-home",
                        pick(lang, "打开主页", "Open Home"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, window, cx| this.goto(Route::Home, window, cx)),
                    ));
            } else {
                actions = actions.child(action_button(
                    ("library-activate", index),
                    pick(lang, "设为当前游戏", "Set as active game"),
                    ButtonKind::Primary,
                    cx.listener(move |this, _, _, cx| {
                        this.set_active_game(game_id_for_switch.clone(), cx);
                        this.notify_toast(
                            pick(this.lang, "已切换当前游戏", "Active game switched"),
                            Tone::Green,
                            cx,
                        );
                    }),
                ));
            }
            actions = actions.child(action_button(
                ("library-mods", index),
                pick(lang, "管理 Mod", "Manage mods"),
                ButtonKind::Secondary,
                cx.listener(move |this, _, window, cx| {
                    this.set_active_game(game_id_for_mods.clone(), cx);
                    this.goto(Route::ModLibrary, window, cx);
                }),
            ));
            let card_body = card()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_4()
                        .child(
                            div()
                                .w(px(68.0))
                                .h(px(68.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_lg()
                                .bg(gpui::rgb(if is_active {
                                    theme::ACCENT_SOFT()
                                } else {
                                    theme::GOLD_SOFT()
                                }))
                                .text_color(gpui::rgb(if is_active {
                                    theme::ACCENT()
                                } else {
                                    theme::GOLD()
                                }))
                                .text_xl()
                                .font_semibold()
                                .child(monogram),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .flex_wrap()
                                        .gap_2()
                                        .items_center()
                                        .child(heading(game.display_name.clone()))
                                        .child(badge(
                                            game.support.label_zh(),
                                            match game.support {
                                                SupportLevel::Full => BadgeTone::Green,
                                                SupportLevel::LaunchOnly => BadgeTone::Gold,
                                                SupportLevel::Unsupported => BadgeTone::Neutral,
                                            },
                                        ))
                                        .when(is_active, |this| {
                                            this.child(badge(
                                                pick(lang, "当前", "Active"),
                                                BadgeTone::Accent,
                                            ))
                                        }),
                                )
                                .child(muted(format!(
                                    "{} · {} · Steam App {} · {} {}",
                                    game.version,
                                    source,
                                    app_id,
                                    pick(lang, "格式", "format"),
                                    game.format_version
                                ))),
                        ),
                )
                .child(capability_chips(&game.capabilities, lang))
                .child(actions);
            cards = cards.child(card_body);
        }
        let note = info_banner(
            pick(
                lang,
                "游戏库来自真实本机发现。切换当前游戏后，主页、播放集、Mod 库与诊断会共享同一游戏上下文。",
                "The library reflects real local discovery. Switching the active game updates Home, Playsets, Mod Library and Diagnostics together.",
            ),
            Tone::Blue,
        );
        self.page_shell(
            div()
                .flex()
                .flex_col()
                .gap_5()
                .child(page_head)
                .child(stats)
                .child(note)
                .child(cards)
                .into_any_element(),
        )
    }

}


#[cfg(test)]
mod library_activation_tests {
    use crate::ui::pages::shared_page::{library_activation, LibraryActivation};

    #[::core::prelude::v1::test]
    fn segmented_index_maps_to_the_three_filters() {
        use crate::ui::shell::LibraryFilter;
        assert_eq!(super::library_filter_for_index(0), LibraryFilter::All);
        assert_eq!(super::library_filter_for_index(1), LibraryFilter::Full);
        assert_eq!(super::library_filter_for_index(2), LibraryFilter::LaunchOnly);
        assert_eq!(super::library_filter_for_index(3), LibraryFilter::All);
    }

    #[::core::prelude::v1::test]
    fn single_click_previews_without_switching() {
        assert_eq!(
            library_activation(1, false, false),
            LibraryActivation::Preview
        );
    }

    #[::core::prelude::v1::test]
    fn double_click_opens_and_returns_home() {
        assert_eq!(
            library_activation(2, false, false),
            LibraryActivation::Open
        );
        assert_eq!(
            library_activation(3, false, false),
            LibraryActivation::Open
        );
    }

    #[::core::prelude::v1::test]
    fn keyboard_equivalents_cover_launch_and_set_current() {
        assert_eq!(
            library_activation(1, false, false),
            LibraryActivation::Preview
        );
        assert_eq!(
            library_activation(1, true, false),
            LibraryActivation::Launch
        );
        assert_eq!(
            library_activation(1, true, true),
            LibraryActivation::SetCurrent
        );
    }

    #[::core::prelude::v1::test]
    fn control_modifier_wins_over_click_count() {
        assert_eq!(
            library_activation(2, true, false),
            LibraryActivation::Launch
        );
        assert_eq!(
            library_activation(2, true, true),
            LibraryActivation::SetCurrent
        );
    }
}

#[cfg(test)]
mod library_grid_metrics_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn posters_keep_a_two_by_three_ratio_at_every_width() {
        for width in [480.0_f32, 660.0, 880.0, 1040.0, 1400.0, 1680.0, 2200.0] {
            for narrow in [true, false] {
                let metrics = library_grid_metrics(width, narrow);
                if metrics.cover_width <= 0.0 {
                    continue;
                }
                let ratio = metrics.cover_width / metrics.cover_height;
                assert!(
                    (ratio - 2.0 / 3.0).abs() < 1e-4,
                    "width={width} narrow={narrow} ratio={ratio}"
                );
            }
        }
    }

    #[::core::prelude::v1::test]
    fn wide_windows_add_columns_instead_of_inflating_posters() {
        let compact = library_grid_metrics(660.0, true);
        let wide = library_grid_metrics(1680.0, false);
        assert!(compact.columns >= 2);
        assert!(wide.columns > compact.columns);
        assert!(wide.cover_width < 260.0);
    }

    #[::core::prelude::v1::test]
    fn the_detail_column_is_excluded_from_the_grid_width() {
        let wide = library_grid_metrics(1040.0, false);
        let narrow = library_grid_metrics(1040.0, true);
        assert!(wide.cover_width < narrow.cover_width);
        assert!(wide.columns <= narrow.columns);
    }
}