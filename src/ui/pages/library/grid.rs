//! Poster grid and its virtual list for the library page.

use std::ops::Range;

use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::contracts::GameInstallation;
use crate::ui::motion;
use crate::ui::shared::*;
use crate::ui::shell::AppView;
use crate::ui::theme;

use super::super::shared_page::*;
use super::cover::library_card_cover;

/// Everything the grid needs that the page already computed: the filtered
/// games, the current selection and active game, and the poster metrics.
pub(super) struct LibraryGridContext {
    pub(super) games: Vec<GameInstallation>,
    pub(super) selected_id: Option<String>,
    pub(super) active_id: Option<String>,
    pub(super) columns: usize,
    pub(super) grid_rows: usize,
    pub(super) tile_height: f32,
    pub(super) gap: f32,
    pub(super) cover_width: f32,
    pub(super) cover_height: f32,
    pub(super) compact_tiles: bool,
    pub(super) allow_online: bool,
    pub(super) cover_motion: motion::ResolvedMotion,
    pub(super) lang: Lang,
}

/// Narrow layouts show whole rows and let the page scroll; wide layouts use
/// the flex remaining height for the virtual list.
pub(super) fn library_list_height(grid_rows: usize, tile_height: f32) -> f32 {
    grid_rows.max(1) as f32 * tile_height
}

impl AppView {
    /// The poster grid plus its keyboard and pointer handling. The detail
    /// column stays in the page; this panel owns only the list side.
    pub(super) fn library_grid_panel(
        &mut self,
        context: LibraryGridContext,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let LibraryGridContext {
            games,
            selected_id,
            active_id,
            columns,
            grid_rows,
            tile_height,
            gap: grid_gap,
            cover_width,
            cover_height,
            compact_tiles,
            allow_online: allow_online_for_rows,
            cover_motion,
            lang,
        } = context;
        let _no_filtered_games = games.is_empty();
        let selected_for_rows = selected_id.clone();
        let active_for_rows = active_id.clone();
        let list_height = library_list_height(grid_rows, tile_height);
        let table_size = theme::typography().table();
        let ui_family = theme::typography().font_family;
        let helper_size = theme::typography().helper();
        let body_size = theme::typography().body();
        let view = cx.entity();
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
            uniform_list(
                "library-games",
                grid_rows,
                cx.processor(move |this: &mut Self, range: Range<usize>, _window, cx| {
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
                                                    .child(library_card_cover(game, &this.library_art, allow_online_for_rows));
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
                                                                .id(("library-game-name", index))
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
                                                        .id(("library-game-active", index))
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
                                                    Label::new(
                                                        if this.library_home_pending.as_deref() == Some(game.id.as_str()) {
                                                            pick(lang, "正在准备首页…", "Preparing Home…").to_owned()
                                                        } else {
                                                            meta_join(&[
                                                                version.as_str(),
                                                                support_level_label(game.support, lang),
                                                            ])
                                                        },
                                                    )
                                                    .id(("library-game-meta", index))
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
            .when(self.narrow, |this| this.h(px(list_height)))
            .when(!self.narrow, |this| this.h_full())
            .into_any_element()
        };
        let list_panel = div()
            .id("library-list-region")
            .when(self.narrow, |this| this.w_full())
            .when(!self.narrow, |this| {
                this.flex_1().min_w_0().h_full().min_h_0()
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
        list_panel.into_any_element()
    }
}
