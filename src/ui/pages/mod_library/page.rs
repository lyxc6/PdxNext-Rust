//! Mod library page rendering.

use std::path::PathBuf;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::button::{
    Button as KitButton, ButtonVariants as _, Toggle as KitToggle, ToggleGroup as KitToggleGroup,
};
use gpui_kit::component::input::Input;
use gpui_kit::component::label::Label;
use gpui_kit::component::{Sizable as _, Size as KitSize};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::contracts::*;

use crate::ui::motion;
use crate::ui::shared::*;
use crate::ui::shell::{AppView, LoadState, ModFilter};
use crate::ui::theme;

use super::super::shared_page::*;
use super::helpers::*;

impl AppView {

    pub(crate) fn page_mod_library(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let section_size = typography.section_size();
        let table_size = typography.table();
        let helper_size = typography.helper();
        let ui_font = typography.font_family.clone();
        let motion_resolution = motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        );
        let Some(game) = self.active_game() else {
            return self.page_shell(
                div()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .child(self.no_game_empty(cx))
                    .into_any_element(),
            );
        };
        // Launch-only games have no Mod management at all: no counters,
        // search/sort toolbar, playset action or list/detail split.
        if !game.capabilities.mod_library {
            let message = match lang {
                Lang::Zh => format!(
                    "PdxNext 暂不支持管理 {} 的 Mod",
                    game.display_name
                ),
                Lang::En => format!(
                    "PdxNext can't manage mods for {} yet",
                    game.display_name
                ),
            };
            return self.page_shell(
                div()
                    .w_full()
                    .h(px((self.content_height - 32.0).max(260.0)))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(
                        div()
                            .w(px(40.0))
                            .h(px(40.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(gpui::rgb(theme::SURFACE_ACTIVE()))
                            .child(
                                Label::new("!")
                                    .text_color(gpui::rgb(theme::MUTED()))
                                    .text_size(px(section_size)),
                            ),
                    )
                    .child(
                        Label::new(message)
                            .text_color(gpui::rgb(theme::TEXT()))
                            .text_size(px(section_size))
                            .font_family(ui_font.clone()),
                    )
                    .child(action_button(
                        "modlib-switch-game",
                        pick(lang, "切换游戏", "Switch game"),
                        ButtonKind::Primary,
                        cx.listener(|this, _, window, cx| this.goto(Route::Library, window, cx)),
                    ))
                    .into_any_element(),
            );
        }
        let loading = matches!(self.load_state, LoadState::Loading);
        let load_error = match &self.load_state {
            LoadState::Error(message) => Some(message.clone()),
            _ => None,
        };
        let total = self.mods.len();
        let enabled_count = self.mods.iter().filter(|entry| entry.enabled).count();
        let disabled_count = total.saturating_sub(enabled_count);
        let page_head = div()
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
                    .flex_wrap()
                    .items_baseline()
                    .gap_2()
                    .flex_1()
                    .min_w_0()
                    .child(
                        Label::new(format!(
                            "{} · {} {} · {} {}",
                            game.display_name,
                            total,
                            pick(lang, "个 Mod", "mods"),
                            enabled_count,
                            pick(lang, "已启用", "enabled")
                        ))
                        .text_color(gpui::rgb(theme::MUTED()))
                        .text_size(px(helper_size))
                        .font_family(ui_font.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(action_button(
                        "modlib-playsets",
                        pick(lang, "进入播放集", "Open playsets"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, window, cx| this.goto(Route::Playsets, window, cx)),
                    ))
                    .child(action_button(
                        "modlib-reload",
                        pick(lang, "刷新", "Refresh"),
                        ButtonKind::Ghost,
                        cx.listener(|this, _, _, cx| this.reload(cx)),
                    )),
            );

        if !self.has_data() {
            let body = if let Some(error) = load_error {
                error_state(
                    pick(
                        lang,
                        "无法加载 Mod 配置",
                        "Could not load mod configuration",
                    ),
                    error,
                    Some(action_button(
                        "modlib-retry",
                        pick(lang, "重试", "Retry"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.reload(cx)),
                    )),
                )
                .into_any_element()
            } else if loading {
                loading_state(pick(
                    lang,
                    "正在后台扫描 Mod 描述符与加载配置…",
                    "Scanning mod descriptors and load configuration in the background…",
                ))
                .into_any_element()
            } else {
                let mut actions = div().flex().flex_row().flex_wrap().items_center().gap_2();
                if game.capabilities.workshop {
                    actions = actions.child(action_button(
                        "modlib-empty-workshop",
                        pick(lang, "浏览工坊", "Browse Workshop"),
                        ButtonKind::Primary,
                        cx.listener(|this, _, window, cx| this.goto(Route::Workshop, window, cx)),
                    ));
                }
                actions = actions.child(action_button(
                    "modlib-empty-rescan",
                    pick(lang, "重新扫描", "Rescan"),
                    if game.capabilities.workshop {
                        ButtonKind::Secondary
                    } else {
                        ButtonKind::Primary
                    },
                    cx.listener(|this, _, _, cx| this.reload(cx)),
                ));
                div()
                    .w_full()
                    .min_h(px(if self.narrow { 240.0 } else { 360.0 }))
                    .child(empty_state(
                        "⌕",
                        pick(lang, "尚未读取 Mod 列表", "Mod list not loaded yet"),
                        pick(
                            lang,
                            "当前游戏支持 Mod 管理，重新扫描以读取本地与工坊内容。",
                            "This game supports mod management; rescan to read local and Workshop content.",
                        ),
                        Some(actions.into_any_element()),
                    ))
                    .into_any_element()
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
        let read_only = self.config_read_only();
        let translations = super::translated_mod_names();
        let translation_enabled = super::translation_wanted(&self.settings);
        if translation_enabled {
            let names: Vec<String> = self
                .mods
                .iter()
                .map(|entry| entry.name.clone())
                .collect();
            super::ensure_mod_names_translated(
                self.settings.clone(),
                self.data_root.clone(),
                names,
                cx,
            );
        }
        let rows = if self.mod_query.trim().is_empty() || !translation_enabled {
            self.filtered_mods()
        } else {
            super::filtered_mods_with_translations(
                &self.mods,
                &self.mod_query,
                self.mod_filter,
                self.mod_sort,
                &translations,
            )
        };
        let row_count = rows.len();
        let selected_id = self.selected_mod_id.clone();
        // The detail panel follows the visible rows: a selection hidden by the
        // current search or filter must not keep showing (or acting on) an
        // invisible Mod.
        let selected_entry = selected_id
            .as_ref()
            .and_then(|id| rows.iter().find(|entry| &entry.id == id).cloned());
        let saving = self.saving;
        let action_error = self.action_error.clone();
        let query_empty = self.mod_query.trim().is_empty();
        let filter = self.mod_filter;
        let checked_ids = self.checked_mods.clone();
        let checked_count = checked_ids.len();
        let workshop_app_id =
            game.app_id.or_else(|| crate::games::known_steam_app_id(&game.id));
        let cached_workshop_thumbnails: Vec<(String, PathBuf)> = workshop_app_id
            .map(|app_id| load_cached_workshop_thumbnails(&self.data_root, app_id))
            .unwrap_or_default();

        let toolbar = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(if self.narrow { 220.0 } else { 300.0 }))
                    .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        let key = event.keystroke.key.as_str();
                        if key == "down" || key == "up" || key == "tab" {
                            this.focus_list_from_search(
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
                        Input::new(&self.search)
                            .w_full()
                            .h(px(typography.control_height())),
                    ),
            )
            .child(
                KitToggleGroup::new("modlib-filter")
                    .segmented()
                    .single()
                    .with_size(KitSize::Small)
                    .child(
                        KitToggle::new("filter-all")
                            .label(format!("{} {}", pick(lang, "全部", "All"), total))
                            .checked(filter == ModFilter::All),
                    )
                    .child(
                        KitToggle::new("filter-enabled")
                            .label(format!("{} {}", pick(lang, "已启用", "Enabled"), enabled_count))
                            .checked(filter == ModFilter::Enabled),
                    )
                    .child(
                        KitToggle::new("filter-disabled")
                            .label(format!(
                                "{} {}",
                                pick(lang, "已停用", "Disabled"),
                                disabled_count
                            ))
                            .checked(filter == ModFilter::Disabled),
                    )
                    .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                        this.mod_filter = match checked.iter().position(|on| *on) {
                            Some(1) => ModFilter::Enabled,
                            Some(2) => ModFilter::Disabled,
                            _ => ModFilter::All,
                        };
                        this.selected_mod_id = None;
                        this.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .when(row_count != total, |this| {
                        this.child(
                            Label::new(format!(
                                "{} {}",
                                row_count,
                                pick(lang, "个结果", "results")
                            ))
                            .text_color(gpui::rgb(theme::MUTED()))
                            .text_size(px(helper_size))
                            .font_family(ui_font.clone()),
                        )
                    })
                    .child(KitButton::new("modlib-sort").small().ghost().label(format!(
                        "{} · {}",
                        pick(lang, "排序", "Sort"),
                        self.mod_sort.label(lang)
                    )).on_click(cx.listener(|this, _, _, cx| {
                        this.mod_sort = this.mod_sort.next();
                        this.selected_mod_id = None;
                        this.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
                        cx.notify();
                    }))),
            );

        let batch_bar: Option<AnyElement> = if checked_count == 0 {
            None
        } else {
            let mut actions = div().flex().flex_row().flex_wrap().items_center().gap_2();
            if read_only || saving {
                actions = actions.child(muted(pick(
                    lang,
                    "当前不可写入，仍可清除选择。",
                    "Writing is unavailable; you can still clear the selection.",
                )));
            } else {
                actions = actions
                    .child(dense_button(
                        "mod-batch-enable",
                        pick(lang, "启用所选", "Enable selected"),
                        pick(lang, "启用所有已勾选的 Mod", "Enable all checked mods"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.set_checked_mods_enabled(true, cx)),
                    ))
                    .child(dense_button(
                        "mod-batch-disable",
                        pick(lang, "停用所选", "Disable selected"),
                        pick(lang, "停用所有已勾选的 Mod", "Disable all checked mods"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.set_checked_mods_enabled(false, cx)),
                    ));
            }
            actions = actions.child(dense_button(
                "mod-batch-clear",
                pick(lang, "清除选择", "Clear selection"),
                pick(lang, "清除批量选择", "Clear batch selection"),
                ButtonKind::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.checked_mods.clear();
                    cx.notify();
                }),
            ));
            Some(page_motion(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(gpui::rgb(theme::SURFACE_HI()))
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER()))
                    .child(
                        Label::new(format!(
                            "{} {} {}",
                            pick(lang, "已选", "Selected"),
                            checked_count,
                            pick(lang, "须", "items")
                        ))
                        .text_color(gpui::rgb(theme::TEXT()))
                        .text_size(px(table_size))
                        .font_family(ui_font.clone()),
                    )
                    .child(actions),
                ("modlib-batch", 0usize),
                motion::MotionSpec::fade_slide(4.0).resolve(motion_resolution),
                |this, resolved, raw| {
                    this.opacity(resolved.opacity(raw))
                        .mt(px(resolved.offset_y(raw)))
                },
            ))
        };

        let mut metrics = mod_list_metrics(self.settings.compact_lists);
        if translation_enabled {
            metrics.row_height += 18.0;
            metrics.dense = false;
        }
        // Fill the real page area instead of a fixed 13-row viewport.
        // `content_height` is the visible page height in DIP for this frame;
        // the header, toolbar, optional batch bar/banners and their gaps are
        // subtracted so the table reaches the bottom of the page.
        let chrome_height = 168.0
            + if batch_bar.is_some() { 64.0 } else { 0.0 }
            + if loading || saving || read_only || action_error.is_some() {
                56.0
            } else {
                0.0
            };
        let target_height = if self.narrow {
            // The narrow layout stacks the preview under the table; filling
            // the whole page here would push it out of sight.
            metrics.row_height * 8.0
        } else if self.content_height > 0.0 {
            (self.content_height - chrome_height).max(metrics.row_height * 6.0)
        } else {
            metrics.row_height * 13.0
        };
        // Whole rows only: with hundreds of entries the virtual list must not
        // end on a partial row, which paints as blank space under the last
        // item, and the scroll offset must match the rendered height.
        let list_height = {
            let target = target_height.clamp(180.0, 1400.0);
            (target / metrics.row_height).floor().max(1.0) * metrics.row_height
        };
        let list_panel: AnyElement = self.mod_library_list_panel(
            cx,
            &game,
            rows,
            total,
            query_empty,
            filter,
            metrics,
            list_height,
            &translations,
            &selected_id,
            &checked_ids,
            workshop_app_id,
            &cached_workshop_thumbnails,
            read_only,
            saving,
        );

        let detail_panel: AnyElement = self.mod_library_detail_panel(
            cx,
            selected_entry,
            &game,
            &translations,
            &cached_workshop_thumbnails,
            workshop_app_id,
            read_only,
            saving,
        );

        let list_card = card()
            .flex_1()
            .min_w_0()
            .p_0()
            .gap_0()
            .overflow_hidden()
            .track_focus(&self.list_focus)
            .focus_visible(|style| {
                style
                    .border_color(gpui::rgb(theme::ACCENT()))
                    .bg(gpui::rgb(theme::SURFACE()))
            })
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let selected_visible = this.selected_mod_id.as_ref().is_some_and(|id| {
                    this.filtered_mods().iter().any(|entry| &entry.id == id)
                });
                if key == "down" {
                    this.move_mod_selection(1, cx);
                    cx.stop_propagation();
                    cx.notify();
                } else if key == "up" {
                    this.move_mod_selection(-1, cx);
                    cx.stop_propagation();
                    cx.notify();
                } else if (key == "space" || key == " " || key == "enter") && selected_visible {
                    this.toggle_selected_mod(cx);
                    cx.stop_propagation();
                } else if key == "x" {
                    if let Some(id) = this
                        .selected_mod_id
                        .clone()
                        .filter(|_| selected_visible)
                    {
                        if !this.checked_mods.remove(&id) {
                            this.checked_mods.insert(id);
                        }
                        cx.notify();
                    }
                    cx.stop_propagation();
                } else if key == "escape" {
                    this.search.update(cx, |state, cx| state.focus(window, cx));
                    cx.stop_propagation();
                }
            }))
            .when(row_count > 0, |this| {
                this.child(mod_list_header(
                    lang,
                    self.narrow,
                    self.settings.compact_lists,
                ))
            })
            .child(list_panel);
        let detail_panel = page_motion(
            div().w_full().child(detail_panel),
            (
                ElementId::from("modlib-detail"),
                selected_id.clone().unwrap_or_default(),
            ),
            motion::MotionSpec::fade_slide(4.0).resolve(motion_resolution),
            |this, resolved, raw| {
                this.opacity(resolved.opacity(raw))
                    .mt(px(resolved.offset_y(raw)))
            },
        );
        // The detail scrolls inside its own column; it must not stretch the
        // row (or the virtual list) when the selection changes. Kit's scroll
        // helper wraps the Div, so the two branches are unified as AnyElement.
        let detail_base = div().w_full().min_w_0();
        let detail_wrap: AnyElement = if self.narrow {
            detail_base.child(detail_panel).into_any_element()
        } else {
            detail_base
                .w(px(336.0))
                .flex_shrink_0()
                .h(px(list_height + metrics.header_height))
                .overflow_y_scrollbar()
                .child(detail_panel)
                .into_any_element()
        };
        let mut body = div().w_full().flex().items_start().gap_4();
        body = if self.narrow || row_count == 0 {
            body.flex_col()
        } else {
            body.flex_row()
        };
        body = body.child(list_card);
        if row_count > 0 {
            body = body.child(detail_wrap);
        }

        let mut stack = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(page_head)
            .child(toolbar);
        if let Some(batch_bar) = batch_bar {
            stack = stack.child(batch_bar);
        }
        if loading {
            stack = stack.child(info_banner(
                pick(lang, "正在重新加载配置…", "Reloading configuration…"),
                Tone::Blue,
            ));
        }
        if saving {
            stack = stack.child(info_banner(
                pick(
                    lang,
                    "正在保存更改并校验加载配置…",
                    "Saving changes and verifying the load file…",
                ),
                Tone::Blue,
            ));
        }
        if read_only {
            stack = stack.child(info_banner(
                format!(
                    "{} {}：{}",
                    pick(lang, "只读模式：缺少", "Read-only: missing"),
                    load_format_label(&game),
                    pick(
                        lang,
                        "启停与批量写入已停用。",
                        "enable/disable and batch writes are disabled."
                    )
                ),
                Tone::Gold,
            ));
        }
        if let Some(error) = action_error {
            stack = stack.child(error_state(
                pick(lang, "写入未完成", "Write did not complete"),
                error,
                Some(action_button(
                    "modlib-error-reload",
                    pick(lang, "重新加载", "Reload"),
                    ButtonKind::Secondary,
                    cx.listener(|this, _, _, cx| this.reload(cx)),
                )),
            ));
        }
        stack.child(body).into_any_element()
    }

}

