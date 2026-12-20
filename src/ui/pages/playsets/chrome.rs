//! Playset page chrome: selector, compact toolbar, inline forms and details.

use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, Size as KitSize};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::contracts::*;
use crate::ui::shared::*;
use crate::ui::shell::{AppView, PendingConfirmAction, PlaysetAction};
use crate::ui::theme;

use super::super::shared_page::*;
use super::data::*;
use super::layout::*;

impl AppView {
    pub(super) fn playset_selector(
        &self,
        playsets: &[PlaySet],
        selected_id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let selected = playsets
            .iter()
            .find(|set| selected_id == Some(set.id.as_str()))
            .or_else(|| playsets.iter().find(|set| set.active))
            .or_else(|| playsets.first());
        let Some(current) = selected else {
            return playset_typography_label(
                pick(lang, "没有本地播放集", "No local playsets"),
                typography.table(),
                &typography.font_family,
                theme::MUTED(),
                false,
            )
            .into_any_element();
        };
        let enabled = current.mods.iter().filter(|item| item.enabled).count();
        let label = format!(
            "{} · {} · {} / {}",
            ellipsize(&current.name, 34),
            if current.active {
                pick(lang, "已激活", "Active")
            } else {
                pick(lang, "未激活", "Inactive")
            },
            enabled,
            current.mods.len()
        );
        let weak = cx.weak_entity();
        let rows: Vec<(String, String, bool, usize, usize)> = playsets
            .iter()
            .map(|set| {
                (
                    set.id.clone(),
                    set.name.clone(),
                    set.active,
                    set.mods.iter().filter(|item| item.enabled).count(),
                    set.mods.len(),
                )
            })
            .collect();
        let current_id = current.id.clone();
        playset_kit_button("playsets-selector", label, PlaysetButtonTone::Secondary)
            .tab_stop(true)
            .max_w(px(if self.narrow { 180.0 } else { 300.0 }))
            .tooltip(pick(lang, "选择本地播放集", "Choose a local playset"))
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                let mut menu = menu;
                for (id, name, active, enabled, total) in &rows {
                    let weak_item = weak.clone();
                    let chosen = id.clone();
                    let label = format!(
                        "{} · {} / {}{}",
                        ellipsize(name, 40),
                        enabled,
                        total,
                        if *active {
                            pick(lang, " · 已激活", " · Active")
                        } else {
                            ""
                        }
                    );
                    let checked = current_id == *id;
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(checked)
                            .on_click(move |_, window, app| {
                                let chosen = chosen.clone();
                                let _ = weak_item.update(app, |this, cx| {
                                    this.select_playset(chosen, window, cx);
                                });
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }

    /// Single-row toolbar: the selector keeps the active marker and counts,
    /// low-frequency management stays in More, and narrow windows collapse
    /// search first without wrapping or clipping any control.
    pub(super) fn playset_toolbar_inner(
        &mut self,
        game: &GameInstallation,
        playsets: &[PlaySet],
        selected: Option<&PlaySet>,
        layout: PlaysetEffectiveLayout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let narrow = self.narrow;
        let on_load_order = self.playset_page.view == PlaysetView::LoadOrder;
        let selected_id = selected.map(|set| set.id.as_str());
        let mut row = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap_2();

        // The local selector carries the active marker and the enabled/total
        // counts in its label; it is the first thing kept when space shrinks.
        row = row.child(
            div()
                .min_w_0()
                .flex_shrink(1.0)
                .child(self.playset_selector(playsets, selected_id, cx)),
        );

        if !on_load_order {
            row = row.child(
                div().flex_shrink_0().child(playset_text_button(
                    "playsets-back",
                    pick(lang, "返回", "Back"),
                    pick(lang, "返回", "Back"),
                    PlaysetButtonTone::Ghost,
                    cx.listener(|this, _, window, cx| this.playset_leave_subpage(window, cx)),
                )),
            );
            if let Some(set) = selected {
                let title = if self.playset_page.view == PlaysetView::AddMods {
                    format!(
                        "{}「{}」",
                        pick(lang, "添加模组到", "Add mods to"),
                        ellipsize(&set.name, 32)
                    )
                } else {
                    format!(
                        "{}「{}」",
                        pick(lang, "播放集历史", "Playset history"),
                        ellipsize(&set.name, 32)
                    )
                };
                row = row.child(
                    div().min_w_0().flex_shrink(1.0).overflow_hidden().child(
                        playset_typography_label(
                            title,
                            typography.section_size(),
                            &typography.font_family,
                            theme::TEXT(),
                            true,
                        ),
                    ),
                );
            }
        }

        // Single growing spacer: everything after it stays right-aligned.
        row = row.child(div().flex_1().min_w_0());

        // Search collapses first on narrow windows; two-column panes own
        // their own search inputs. Narrow windows keep it one click away via
        // the search icon and collapse it back with the close icon.
        let owns_toolbar_search = !layout.is_two_column();
        if owns_toolbar_search {
            let search_entity = if self.playset_page.view == PlaysetView::AddMods {
                &self.playset_candidate_input
            } else {
                &self.playset_search_input
            };
            if narrow {
                if self.playset_page.search_open {
                    row = row.child(
                        div().w(px(150.0)).min_w_0().flex_shrink(1.0).child(
                            Input::new(search_entity)
                                .w_full()
                                .h(px(typography.control_height())),
                        ),
                    );
                }
                let (id, icon, label) = if self.playset_page.search_open {
                    ("playsets-search-close", IconName::Close, pick(lang, "关闭搜索", "Close search"))
                } else {
                    ("playsets-search-open", IconName::Search, pick(lang, "搜索", "Search"))
                };
                row = row.child(
                    div().flex_shrink_0().child(
                        playset_icon_button(id, icon, label, PlaysetButtonTone::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.playset_page.search_open = !this.playset_page.search_open;
                                cx.notify();
                            })),
                    ),
                );
            } else {
                row = row.child(
                    div().w(px(240.0)).flex_shrink_0().child(
                        Input::new(search_entity)
                            .w_full()
                            .h(px(typography.control_height())),
                    ),
                );
            }
        }

        if on_load_order {
            let add_two_column = layout.is_two_column();
            row = row.child(
                div().flex_shrink_0().child(
                    playset_kit_button(
                        "playsets-add-mods",
                        pick(lang, "添加模组", "Add mods"),
                        PlaysetButtonTone::Secondary,
                    )
                    .icon(playset_add_icon())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // Two-column owns the left candidate list: reveal its
                        // first rows and focus the search; only single-column
                        // needs the standalone add subpage.
                        if add_two_column {
                            this.playset_page
                                .left_scroll
                                .scroll_to_item(0, ScrollStrategy::Top);
                            this.playset_candidate_input
                                .update(cx, |state, cx| state.focus(window, cx));
                        } else {
                            this.enter_add_mods_subpage(window, cx);
                        }
                        cx.notify();
                    })),
                ),
            );
            if !narrow && on_load_order {
                let (layout_text, layout_id) = if layout.is_two_column() {
                    (
                        pick(lang, "单列", "Single column"),
                        "playsets-layout-single",
                    )
                } else {
                    (
                        pick(lang, "双列", "Two columns"),
                        "playsets-layout-two",
                    )
                };
                let switch_to = if layout.is_two_column() {
                    PlaysetLayoutMode::Single
                } else {
                    PlaysetLayoutMode::TwoColumn
                };
                row = row.child(
                    div().flex_shrink_0().child(
                        playset_kit_button(
                            layout_id,
                            layout_text,
                            PlaysetButtonTone::Secondary,
                        )
                        .icon(IconName::LayoutDashboard)
                        .tooltip(pick(lang, "切换单列/双列", "Switch single/two columns"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_playset_layout(switch_to, cx);
                        })),
                    ),
                );
            }
            row = row.child(
                div()
                    .flex_shrink_0()
                    .child(self.playset_more_menu(game, playsets, selected, cx)),
            );
        }
        row.into_any_element()
    }

    fn playset_more_menu(
        &self,
        game: &GameInstallation,
        playsets: &[PlaySet],
        selected: Option<&PlaySet>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let weak = cx.weak_entity();
        let game_id = game.id.clone();
        let set_id_rename = selected.map(|set| set.id.clone()).unwrap_or_default();
        let set_id_duplicate = selected.map(|set| set.id.clone()).unwrap_or_default();
        let set_id_delete = selected.map(|set| set.id.clone()).unwrap_or_default();
        let set_name_delete = selected.map(|set| set.name.clone()).unwrap_or_default();
        let delete_active = selected.is_some_and(|set| set.active);
        let successor_name = selected.and_then(|set| {
            playsets
                .iter()
                .find(|playset| playset.id != set.id)
                .map(|playset| playset.name.clone())
        });
        let set_id_activate = selected.map(|set| set.id.clone()).unwrap_or_default();
        let set_id_all_on = selected.map(|set| set.id.clone()).unwrap_or_default();
        let set_id_all_off = selected.map(|set| set.id.clone()).unwrap_or_default();
        let set_id_sort = selected.map(|set| set.id.clone()).unwrap_or_default();
        let set_id_export = selected.map(|set| set.id.clone()).unwrap_or_default();
        let set_name_export = selected.map(|set| set.name.clone()).unwrap_or_default();
        let has_selected = selected.is_some();
        let selected_active = selected.is_some_and(|set| set.active);
        let read_only = self.config_read_only();
        playset_kit_button("playsets-more", pick(lang, "更多", "More"), PlaysetButtonTone::Secondary)
            .icon(IconName::Ellipsis)
            .tooltip(pick(lang, "管理播放集", "Manage playsets"))
            .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                let mut menu = menu
                    .item(
                        PopupMenuItem::new(pick(lang, "新建播放集", "New playset")).on_click({
                            let weak = weak.clone();
                            move |_, window, app| {
                                let _ = weak.update(app, |this, cx| {
                                    this.playset_action = PlaysetAction::Create;
                                    this.playset_draft.clear();
                                    this.playset_input
                                        .update(cx, |state, cx| state.set_value("", window, cx));
                                    this.playset_page.action_open = true;
                                    cx.notify();
                                });
                            }
                        }),
                    )
                    .item(
                        PopupMenuItem::new(pick(lang, "保存当前加载配置", "Save current load"))
                            .on_click({
                                let weak = weak.clone();
                                move |_, _, app| {
                                    let _ = weak.update(app, |this, cx| {
                                        this.save_loaded_config_as_playset(cx);
                                    });
                                }
                            }),
                    );
                if has_selected {
                    menu = menu
                        .item(
                            PopupMenuItem::new(pick(lang, "重命名", "Rename")).on_click({
                                let weak = weak.clone();
                                let id = set_id_rename.clone();
                                move |_, window, app| {
                                    let id = id.clone();
                                    let _ = weak.update(app, |this, cx| {
                                        this.close_playset_sort_preview();
                                        this.playset_action = PlaysetAction::Rename(id);
                                        this.playset_draft.clear();
                                        this.playset_input.update(cx, |state, cx| {
                                            state.set_value("", window, cx);
                                        });
                                        this.playset_page.action_open = true;
                                        cx.notify();
                                    });
                                }
                            }),
                        )
                        .item(
                            PopupMenuItem::new(pick(lang, "导入 JSON", "Import JSON")).on_click({
                                let weak = weak.clone();
                                move |_, window, app| {
                                    let _ = weak.update(app, |this, cx| {
                                        this.close_playset_sort_preview();
                                        this.playset_action = PlaysetAction::Import;
                                        this.playset_draft.clear();
                                        this.playset_input.update(cx, |state, cx| {
                                            state.set_value("", window, cx);
                                        });
                                        this.playset_page.action_open = true;
                                        cx.notify();
                                    });
                                }
                            }),
                        )
                        .item(
                            PopupMenuItem::new(pick(lang, "复制", "Duplicate")).on_click({
                                let weak = weak.clone();
                                let id = set_id_duplicate.clone();
                                move |_, _, app| {
                                    let id = id.clone();
                                    let _ = weak.update(app, |this, cx| {
                                        this.duplicate_playset(id.clone(), cx);
                                    });
                                }
                            }),
                        )
                        .item(
                            PopupMenuItem::new(pick(lang, "导出 JSON", "Export JSON")).on_click({
                                let weak = weak.clone();
                                let id = set_id_export.clone();
                                let name = set_name_export.clone();
                                move |_, _, app| {
                                    let id = id.clone();
                                    let name = name.clone();
                                    let _ = weak.update(app, |this, cx| {
                                        this.export_playset(id.clone(), name.clone(), cx);
                                    });
                                }
                            }),
                        )
                        .separator();
                    menu = if read_only || selected_active {
                        menu.item(
                            PopupMenuItem::new(if read_only {
                                pick(lang, "加载文件缺失，暂不能激活", "Load file missing")
                            } else {
                                pick(lang, "已激活", "Active")
                            })
                            .disabled(true),
                        )
                    } else {
                        menu.item(
                            PopupMenuItem::new(
                                pick(lang, "激活并写入游戏", "Activate & write to game"),
                            )
                            .on_click({
                                let weak = weak.clone();
                                let id = set_id_activate.clone();
                                move |_, _, app| {
                                    let id = id.clone();
                                    let _ = weak.update(app, |this, cx| {
                                        this.activate_playset(id.clone(), cx);
                                    });
                                }
                            }),
                        )
                    };
                    menu = menu
                        .item(
                            PopupMenuItem::new(pick(lang, "全部启用", "Enable all")).on_click({
                                let weak = weak.clone();
                                let id = set_id_all_on.clone();
                                move |_, _, app| {
                                    let id = id.clone();
                                    let _ = weak.update(app, |this, cx| {
                                        this.apply_playset_op(
                                            cx,
                                            move |service, _, _| {
                                                service.set_all_enabled(&id, true)?;
                                                Ok(String::new())
                                            },
                                            "播放集中全部 Mod 已启用",
                                            "All mods in the playset enabled",
                                        );
                                    });
                                }
                            }),
                        )
                        .item(
                            PopupMenuItem::new(pick(lang, "全部停用", "Disable all")).on_click({
                                let weak = weak.clone();
                                let id = set_id_all_off.clone();
                                move |_, _, app| {
                                    let id = id.clone();
                                    let _ = weak.update(app, |this, cx| {
                                        this.apply_playset_op(
                                            cx,
                                            move |service, _, _| {
                                                service.set_all_enabled(&id, false)?;
                                                Ok(String::new())
                                            },
                                            "播放集中全部 Mod 已停用",
                                            "All mods in the playset disabled",
                                        );
                                    });
                                }
                            }),
                        )
                        .item(
                            PopupMenuItem::new(pick(lang, "预览自动排序", "Auto-sort preview"))
                                .on_click({
                                    let weak = weak.clone();
                                    let id = set_id_sort.clone();
                                    move |_, _, app| {
                                        let id = id.clone();
                                        let _ = weak.update(app, |this, cx| {
                                            this.preview_playset_auto_sort(
                                                id,
                                                crate::mods::AutoSortMode::Dependencies,
                                                cx,
                                            );
                                        });
                                    }
                                }),
                        )
                        .item(PopupMenuItem::separator())
                        .item(
                            PopupMenuItem::new(pick(lang, "播放集历史", "Playset history"))
                                .on_click({
                                    let weak = weak.clone();
                                    let game_id = game_id.clone();
                                    move |_, _, app| {
                                        let game_id = game_id.clone();
                                        let _ = weak.update(app, |this, cx| {
                                            this.open_playset_history(game_id.clone(), cx);
                                        });
                                    }
                                }),
                        );
                    menu = if delete_active && successor_name.is_none() {
                        menu.item(
                            PopupMenuItem::new(pick(lang, "唯一激活集", "Only active set"))
                                .disabled(true),
                        )
                    } else {
                        menu.item(
                            PopupMenuItem::new(pick(lang, "删除", "Delete")).on_click({
                                let weak = weak.clone();
                                let id = set_id_delete.clone();
                                let name = set_name_delete.clone();
                                let successor = successor_name.clone();
                                move |_, _, app| {
                                    let id = id.clone();
                                    let name = name.clone();
                                    let successor = successor.clone();
                                    let _ = weak.update(app, |this, cx| {
                                        this.confirm_delete_playset(id, name, successor, cx);
                                    });
                                }
                            }),
                        )
                    };
                } else {
                    menu = menu.item(
                        PopupMenuItem::new(pick(lang, "导入 JSON", "Import JSON")).on_click({
                            let weak = weak.clone();
                            move |_, window, app| {
                                let _ = weak.update(app, |this, cx| {
                                    this.playset_action = PlaysetAction::Import;
                                    this.playset_draft.clear();
                                    this.playset_input.update(cx, |state, cx| {
                                        state.set_value("", window, cx);
                                    });
                                    this.playset_page.action_open = true;
                                    cx.notify();
                                });
                            }
                        }),
                    );
                }
                menu
            })
            .into_any_element()
    }

    pub(super) fn playset_inline_form(
        &mut self,
        game: &GameInstallation,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let lang = self.lang;
        let typography = theme::typography();
        let control_height = typography.control_height();
        let action = self.playset_action.clone();
        let row_style = || {
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .p_3()
                .rounded_md()
                .bg(gpui::rgb(theme::SURFACE()))
                .border_1()
                .border_color(gpui::rgb(theme::BORDER()))
        };
        let cancel = |view: &mut AppView, window: &mut Window, cx: &mut Context<AppView>| {
            view.playset_action = PlaysetAction::Create;
            view.playset_draft.clear();
            view.playset_page.action_open = false;
            view.playset_input
                .update(cx, |state, cx| state.set_value("", window, cx));
            cx.notify();
        };
        match &action {
            PlaysetAction::Create if self.playset_page.action_open => {
                let game = game.clone();
                Some(
                    row_style()
                        .child(
                            div()
                                .w(px(if self.narrow { 200.0 } else { 300.0 }))
                                .child(
                                    Input::new(&self.playset_input)
                                        .w_full()
                                        .h(px(control_height)),
                                ),
                        )
                        .child(playset_text_button(
                            "playset-action-submit",
                            pick(lang, "新建播放集", "New playset"),
                            pick(lang, "新建播放集", "New playset"),
                            PlaysetButtonTone::Primary,
                            cx.listener(move |this, _, window, cx| {
                                this.submit_playset_action(
                                    PlaysetAction::Create,
                                    game.clone(),
                                    window,
                                    cx,
                                );
                                this.playset_page.action_open = false;
                                cx.notify();
                            }),
                        ))
                        .child(playset_text_button(
                            "playset-action-cancel",
                            pick(lang, "取消", "Cancel"),
                            pick(lang, "取消新建", "Cancel new playset"),
                            PlaysetButtonTone::Ghost,
                            cx.listener(move |this, _, window, cx| cancel(this, window, cx)),
                        ))
                        .into_any_element(),
                )
            }
            PlaysetAction::Rename(value) if decode_playset_order_edit(value).is_some() => None,
            PlaysetAction::Rename(_) if self.playset_page.action_open => {
                let action = action.clone();
                let game = game.clone();
                let name = self
                    .selected_playset_id
                    .as_ref()
                    .and_then(|id| {
                        self.playsets
                            .iter()
                            .find(|set| set.id == *id)
                            .map(|set| set.name.clone())
                    })
                    .unwrap_or_default();
                Some(
                    row_style()
                        .child(playset_typography_label(
                            format!(
                                "{}「{}」",
                                pick(lang, "重命名", "Rename"),
                                ellipsize(&name, 32)
                            ),
                            typography.table(),
                            &typography.font_family,
                            theme::TEXT(),
                            true,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(180.0))
                                .child(
                                    Input::new(&self.playset_input)
                                        .w_full()
                                        .h(px(control_height)),
                                ),
                        )
                        .child(playset_text_button(
                            "playset-action-submit",
                            pick(lang, "保存名称", "Save name"),
                            pick(lang, "保存名称", "Save name"),
                            PlaysetButtonTone::Primary,
                            cx.listener(move |this, _, window, cx| {
                                this.submit_playset_action(
                                    action.clone(),
                                    game.clone(),
                                    window,
                                    cx,
                                );
                                this.playset_page.action_open = false;
                                cx.notify();
                            }),
                        ))
                        .child(playset_text_button(
                            "playset-action-cancel",
                            pick(lang, "取消", "Cancel"),
                            pick(lang, "取消重命名", "Cancel rename"),
                            PlaysetButtonTone::Ghost,
                            cx.listener(move |this, _, window, cx| cancel(this, window, cx)),
                        ))
                        .into_any_element(),
                )
            }
            PlaysetAction::Import if self.playset_page.action_open => {
                let action = action.clone();
                let game = game.clone();
                Some(
                    row_style()
                        .child(playset_typography_label(
                            pick(lang, "导入 JSON 文件", "Import JSON file"),
                            typography.table(),
                            &typography.font_family,
                            theme::TEXT(),
                            true,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(200.0))
                                .child(
                                    Input::new(&self.playset_input)
                                        .w_full()
                                        .h(px(control_height)),
                                ),
                        )
                        .child(playset_text_button(
                            "playset-action-submit",
                            pick(lang, "导入", "Import"),
                            pick(lang, "导入", "Import"),
                            PlaysetButtonTone::Primary,
                            cx.listener(move |this, _, window, cx| {
                                this.submit_playset_action(
                                    action.clone(),
                                    game.clone(),
                                    window,
                                    cx,
                                );
                                this.playset_page.action_open = false;
                                cx.notify();
                            }),
                        ))
                        .child(playset_text_button(
                            "playset-action-cancel",
                            pick(lang, "取消", "Cancel"),
                            pick(lang, "取消导入", "Cancel import"),
                            PlaysetButtonTone::Ghost,
                            cx.listener(move |this, _, window, cx| cancel(this, window, cx)),
                        ))
                        .into_any_element(),
                )
            }
            _ => None,
        }
    }

    pub(super) fn playset_detail_strip(
        &self,
        set: &PlaySet,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let enabled = set.mods.iter().filter(|item| item.enabled).count();
        let mod_diff = crate::playsets::diff_playset(
            &self.mods,
            set,
            &crate::playsets::ModDiffOptions::default(),
        );
        let mut strip = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(playset_typography_label(
                        format!("{} · {} / {}", set.name, enabled, set.mods.len()),
                        typography.section_size(),
                        &typography.font_family,
                        theme::TEXT(),
                        true,
                    ))
                    .child(playset_typography_label(
                        format!(
                            "{} {} · {} {} · {} {} · {} {}",
                            pick(lang, "缺失", "missing"),
                            mod_diff.missing,
                            pick(lang, "未启用", "disabled"),
                            mod_diff.disabled,
                            pick(lang, "版本不同", "version diff"),
                            mod_diff.version_mismatch,
                            pick(lang, "无法判断", "unknown"),
                            mod_diff.unknown
                        ),
                        typography.helper(),
                        &typography.font_family,
                        theme::MUTED(),
                        false,
                    )),
            );
        if mod_diff.missing > 0 {
            strip = strip.child(playset_text_button(
                "playset-diff-workshop",
                pick(lang, "处理缺失项", "Resolve missing"),
                pick(lang, "打开工坊查找缺失 Mod", "Open Workshop for missing mods"),
                PlaysetButtonTone::Ghost,
                cx.listener(|this, _, window, cx| this.goto(Route::Workshop, window, cx)),
            ));
        }
        strip.into_any_element()
    }

    pub(super) fn playset_row_detail(
        &self,
        entry: Option<&ModEntry>,
        supported: &str,
        size: &str,
        source: &'static str,
    ) -> Div {
        let lang = self.lang;
        let typography = theme::typography();
        let description = entry
            .map(|entry| ellipsize(entry.description.trim(), 180))
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| {
                pick(lang, "没有可用的描述。", "No description available.").to_string()
            });
        let mut detail = div()
            .w_full()
            .min_h(px(76.0))
            .px_4()
            .py_2()
            .bg(gpui::rgb(theme::BG()))
            .flex()
            .flex_col()
            .gap_1()
            .child(playset_typography_label(
                description,
                typography.helper(),
                &typography.font_family,
                theme::TEXT(),
                false,
            ))
            .child(playset_typography_label(
                format!(
                    "{} {} · {} {} · {}",
                    pick(lang, "版本", "Version"),
                    entry
                        .map(|entry| {
                            if entry.version.trim().is_empty() {
                                "…".to_string()
                            } else {
                                format!("v{}", entry.version.trim())
                            }
                        })
                        .unwrap_or_else(|| "…".to_string()),
                    pick(lang, "支持", "for"),
                    supported,
                    size
                ),
                typography.helper(),
                &typography.font_family,
                theme::MUTED(),
                false,
            ))
            .child(playset_typography_label(
                source,
                typography.helper(),
                &typography.font_family,
                theme::MUTED(),
                false,
            ));
        if let Some(path) = entry.and_then(|entry| entry.path.as_ref()) {
            detail = detail.child(playset_typography_label(
                ellipsize(&path.display().to_string(), 120),
                typography.helper(),
                &typography.mono_family,
                theme::MUTED(),
                false,
            ));
        }
        if let Some(warning) = entry.and_then(|entry| entry.warning.as_ref()) {
            detail = detail.child(playset_typography_label(
                ellipsize(warning, 160),
                typography.helper(),
                &typography.font_family,
                theme::GOLD(),
                false,
            ));
        }
        detail
    }

    fn activate_playset(&mut self, id: String, cx: &mut Context<Self>) {
        self.apply_playset_op(
            cx,
            move |service, game, mods| {
                let set = service.activate(&id, game, mods)?;
                Ok::<_, AppError>(format!(
                    "「{}」已激活，{} 个启用 Mod 已写入加载配置",
                    set.name,
                    set.mods.iter().filter(|item| item.enabled).count()
                ))
            },
            "播放集已激活",
            "Playset activated",
        );
    }

    fn duplicate_playset(&mut self, id: String, cx: &mut Context<Self>) {
        let service = crate::playsets::PlaySetService::new(&self.data_root);
        match service.duplicate(&id) {
            Ok(copy) => {
                self.selected_playset_id = Some(copy.id.clone());
                let _ = self.reload_playsets_sync();
                self.playset_page.reset_for_playset();
                self.notify_toast(
                    pick(self.lang, "播放集已复制", "Playset duplicated"),
                    Tone::Green,
                    cx,
                );
            }
            Err(error) => self.notify_toast(error.to_string(), Tone::Red, cx),
        }
    }

    fn export_playset(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let service = crate::playsets::PlaySetService::new(&self.data_root);
        let safe: String = name
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                    ch
                } else {
                    '_'
                }
            })
            .collect();
        let dest = self
            .data_root
            .join("exports")
            .join(format!("{}.json", if safe.is_empty() { "playset" } else { &safe }));
        match service.export(&id, &dest, &self.mods) {
            Ok(result) => self.notify_toast(
                format!(
                    "已导出 {} 个 Mod，排除本地 {} 个 → {}",
                    result.exported_mods,
                    result.excluded_local,
                    result.path.display()
                ),
                Tone::Green,
                cx,
            ),
            Err(error) => self.notify_toast(error.to_string(), Tone::Red, cx),
        }
    }

    fn confirm_delete_playset(
        &mut self,
        id: String,
        name: String,
        successor: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let (title, body, confirm_label) = match (&successor, self.playset_is_active(&id)) {
            (Some(next), true) => (
                pick(self.lang, "删除当前激活的播放集？", "Delete the active playset?").to_string(),
                format!(
                    "{}「{}」。{}「{}」，{}",
                    pick(self.lang, "将删除", "This will delete"),
                    ellipsize(&name, 32),
                    pick(self.lang, "激活状态将转移至", "Active state will move to"),
                    ellipsize(next, 32),
                    pick(
                        self.lang,
                        "并重写游戏加载配置。此操作不可撤销。",
                        " and rewrite the game load file. This cannot be undone."
                    )
                ),
                pick(self.lang, "删除并切换", "Delete & switch").to_string(),
            ),
            _ => (
                pick(self.lang, "删除播放集？", "Delete playset?").to_string(),
                format!(
                    "{}「{}」，{}",
                    pick(self.lang, "将永久删除", "This permanently deletes"),
                    ellipsize(&name, 32),
                    pick(
                        self.lang,
                        "包括其中的 Mod 顺序与启用状态。",
                        "including its mod order and enabled states."
                    )
                ),
                pick(self.lang, "删除", "Delete").to_string(),
            ),
        };
        self.open_confirm_action(
            ConfirmState {
                title,
                body,
                confirm_label,
                success_toast: String::new(),
            },
            PendingConfirmAction::DeletePlayset(id),
            cx,
        );
    }

    fn playset_is_active(&self, id: &str) -> bool {
        self.playsets
            .iter()
            .find(|set| set.id == id)
            .is_some_and(|set| set.active)
    }

}

#[allow(dead_code)]
fn _dense_form_button_variant() -> ButtonKind {
    ButtonKind::Secondary
}
