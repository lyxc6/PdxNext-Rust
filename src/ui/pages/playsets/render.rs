//! Playsets page rendering.

use std::collections::HashMap;
use std::ops::Range;

use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::contracts::*;

use crate::ui::motion;
use crate::ui::shared::*;
use crate::ui::shell::{AppView, LoadState, PendingConfirmAction, PlaysetAction};
use crate::ui::theme;

use super::super::shared_page::*;
use super::data::*;

impl AppView {

    pub(crate) fn page_playsets(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let metrics = playset_list_metrics();
        let section_size = typography.section_size();
        let table_size = typography.table();
        let helper_size = typography.helper();
        let control_height = typography.control_height();
        let ui_font = typography.font_family.clone();
        let mono_font = typography.mono_family.clone();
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
        if !game.capabilities.playsets {
            return self.page_shell(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_end()
                            .child(action_button(
                                "playsets-switch-unsupported",
                                pick(lang, "去游戏库选择游戏", "Choose a game in the library"),
                                ButtonKind::Primary,
                                cx.listener(|this, _, window, cx| {
                                    this.goto(Route::Library, window, cx);
                                }),
                            )),
                    )
                    .child(
                        card()
                            .p_5()
                            .gap_2()
                            .child(
                                playset_typography_label(
                                    pick(
                                        lang,
                                        "此游戏仅支持启动",
                                        "This game is launch-only",
                                    ),
                                    table_size,
                                    &ui_font,
                                    theme::TEXT(),
                                    true,
                                ),
                            )
                            .child(styled_text(
                                pick(
                                    lang,
                                    "当前游戏不提供播放集写入能力；请前往游戏库切换到完整支持的游戏。",
                                    "This game does not provide playset writes; switch to a fully supported game in the game library.",
                                ),
                                TextKind::Small,
                                theme::MUTED(),
                                false,
                            )),
                    )
                    .into_any_element(),
            );
        }
        let page_head = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .child(action_button(
                "playsets-refresh",
                pick(lang, "刷新", "Refresh"),
                ButtonKind::Secondary,
                cx.listener(|this, _, _, cx| this.refresh_playsets(cx)),
            ));
        if !self.has_data() {
            let body = match &self.load_state {
                LoadState::Loading => loading_state(pick(
                    lang,
                    "正在读取当前游戏内容…",
                    "Loading current game content…",
                ))
                .into_any_element(),
                LoadState::Error(error) => error_state(
                    pick(lang, "加载失败", "Load failed"),
                    error.clone(),
                    Some(action_button(
                        "playsets-retry",
                        pick(lang, "重新加载", "Reload"),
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

        let playsets = self.playsets.clone();
        let selected_id = self.selected_playset_id.clone();
        let selected = playsets
            .iter()
            .find(|playset| selected_id.as_deref() == Some(playset.id.as_str()))
            .cloned();
        let mods = self.mods.clone();
        let active_name = playsets
            .iter()
            .find(|playset| playset.active)
            .map(|playset| playset.name.clone());
        let summary = match active_name {
            Some(name) => format!(
                "{} · {} {} · {}「{}」",
                game.display_name,
                playsets.len(),
                pick(lang, "个播放集", "playsets"),
                pick(lang, "当前激活", "Active"),
                ellipsize(&name, 24)
            ),
            None => format!(
                "{} · {} {} · {}",
                game.display_name,
                playsets.len(),
                pick(lang, "个播放集", "playsets"),
                pick(lang, "尚未激活播放集", "No active playset yet")
            ),
        };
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
                        playset_typography_label(
                            summary,
                            helper_size,
                            &ui_font,
                            theme::MUTED(),
                            false,
                        ),
                    ),
            )
            .child(action_button(
                "playsets-refresh",
                pick(lang, "刷新", "Refresh"),
                ButtonKind::Ghost,
                cx.listener(|this, _, _, cx| this.refresh_playsets(cx)),
            ));
        let action = self.playset_action.clone();
        let sort_preview = decode_playset_sort_preview(&self.playset_draft)
            .filter(|preview| selected_id.as_deref() == Some(preview.set_id.as_str()));
        let action_field: AnyElement = if let Some(preview) = sort_preview.as_ref() {
            self.playset_sort_preview_panel(preview, cx)
        } else if matches!(action, PlaysetAction::Create) {
            let game_for_create = game.clone();
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(if self.narrow { 230.0 } else { 320.0 }))
                        .child(
                            Input::new(&self.playset_input)
                                .w_full()
                                .h(px(control_height)),
                        ),
                )
                .child(action_button(
                    "playset-action-submit",
                    pick(lang, "新建播放集", "New playset"),
                    if playsets.is_empty() {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Secondary
                    },
                    cx.listener(move |this, _, window, cx| {
                        this.submit_playset_action(
                            PlaysetAction::Create,
                            game_for_create.clone(),
                            window,
                            cx,
                        );
                    }),
                ))
                .child(dense_button(
                    "playset-save-loaded",
                    pick(lang, "保存当前加载配置", "Save current load"),
                    pick(
                        lang,
                        "把实际启用的 Mod 与顺序另存为新播放集",
                        "Save the actually enabled mods and order as a new playset",
                    ),
                    ButtonKind::Ghost,
                    cx.listener(|this, _, _, cx| this.save_loaded_config_as_playset(cx)),
                ))
                .into_any_element()
        } else {
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .child(dense_button(
                    "playset-action-create",
                    pick(lang, "新建播放集", "New playset"),
                    pick(lang, "返回新建播放集", "Return to new playset"),
                    ButtonKind::Ghost,
                    cx.listener(|this, _, window, cx| {
                        this.playset_action = PlaysetAction::Create;
                        this.close_playset_sort_preview();
                        this.playset_input
                            .update(cx, |state, cx| state.set_value("", window, cx));
                        cx.notify();
                    }),
                ))
                .child(dense_button(
                    "playset-save-loaded",
                    pick(lang, "保存当前加载配置", "Save current load"),
                    pick(
                        lang,
                        "把实际启用的 Mod 与顺序另存为新播放集",
                        "Save the actually enabled mods and order as a new playset",
                    ),
                    ButtonKind::Ghost,
                    cx.listener(|this, _, _, cx| this.save_loaded_config_as_playset(cx)),
                ))
                .into_any_element()
        };

        let two_column = !self.narrow && self.settings.playset_layout == "two_column";
        let selected_mod_ids: Vec<String> = selected
            .as_ref()
            .map(|set| {
                set.mods
                    .iter()
                    .map(|item| item.mod_id.to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default();
        let candidate_query = self.playset_candidate_query.trim().to_lowercase();
        let candidates: Vec<ModEntry> = mods
            .iter()
            .filter(|entry| !selected_mod_ids.contains(&entry.id.to_ascii_lowercase()))
            .filter(|entry| {
                candidate_query.is_empty()
                    || entry.name.to_lowercase().contains(&candidate_query)
                    || entry.id.to_lowercase().contains(&candidate_query)
                    || entry.version.to_lowercase().contains(&candidate_query)
                    || entry
                        .workshop_id
                        .as_deref()
                        .is_some_and(|id| id.to_lowercase().contains(&candidate_query))
            })
            .cloned()
            .collect();
        let candidates_total = mods
            .iter()
            .filter(|entry| !selected_mod_ids.contains(&entry.id.to_ascii_lowercase()))
            .count();
        let candidate_ps_id = selected
            .as_ref()
            .map(|set| set.id.clone())
            .unwrap_or_default();
        let candidate_panel: AnyElement = div()
            .w(px(276.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(gpui::rgb(theme::SURFACE()))
            .border_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .overflow_hidden()
            .child(
                div()
                    .px_3()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        playset_typography_label(
                            format!(
                                "{} · {} / {}",
                                pick(lang, "可添加的 Mod", "Candidates"),
                                candidates.len(),
                                candidates_total
                            ),
                            helper_size,
                            &ui_font,
                            theme::MUTED(),
                            false,
                        ),
                    )
                    .child(
                        div().w_full().child(
                            Input::new(&self.playset_candidate_input)
                                .w_full()
                                .h(px(control_height)),
                        ),
                    ),
            )
            .child(self.playset_candidate_rows(cx, candidates.clone(), candidate_ps_id.clone()))
            .into_any_element();
        let playsets_column: AnyElement = if playsets.is_empty() {
            div()
                .w_full()
                .rounded_lg()
                .overflow_hidden()
                .child(empty_state(
                    "⌕",
                    pick(lang, "还没有播放集", "No playsets yet"),
                    pick(
                        lang,
                        "在上方输入名称并创建第一个播放集，再添加与排序 Mod。",
                        "Name a set above to get started, then add and order your mods.",
                    ),
                    None,
                ))
                .into_any_element()
        } else {
            let mut list = div()
                .when(self.narrow, |this| this.w_full())
                .when(!self.narrow, |this| this.w(px(244.0)).flex_shrink_0())
                .flex()
                .flex_col()
                .rounded_lg()
                .bg(gpui::rgb(theme::SURFACE()))
                .border_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .overflow_hidden();
            list = list.child(
                div()
                    .w_full()
                    .h(px(metrics.header_height))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .border_b_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(
                        playset_typography_label(
                            pick(lang, "集合", "Sets"),
                            helper_size,
                            &ui_font,
                            theme::MUTED(),
                            false,
                        ),
                    )
                    .child(
                        playset_typography_label(
                            pick(lang, "启用 / 总数", "Enabled / total"),
                            helper_size,
                            &ui_font,
                            theme::MUTED(),
                            false,
                        ),
                    ),
            );
            for (index, playset) in playsets.iter().enumerate() {
                let selected_now = selected_id.as_deref() == Some(playset.id.as_str());
                let set_id = playset.id.clone();
                let set_id_for_rename = playset.id.clone();
                let enabled_in_set = playset.mods.iter().filter(|item| item.enabled).count();
                let display_name = ellipsize(&playset.name, if self.narrow { 40 } else { 20 });
                let count_text = format!(
                    "{} / {} {}",
                    enabled_in_set,
                    playset.mods.len(),
                    pick(lang, "已启用", "enabled")
                );
                let primary_text = if metrics.two_line {
                    display_name.clone()
                } else {
                    ellipsize(&format!("{display_name} · {count_text}"), 32)
                };
                list = list.child(
                    div()
                        .id(("playset-card", index))
                        .aria_label(format!(
                            "{} · {} / {} {} · {}",
                            playset.name,
                            enabled_in_set,
                            playset.mods.len(),
                            pick(lang, "已启用", "enabled"),
                            if playset.active {
                                pick(lang, "已激活", "active")
                            } else {
                                pick(lang, "未激活", "inactive")
                            }
                        ))
                        .accessibility_id(format!("playset.card.{index}"))
                        .role(gpui_kit::accesskit::Role::Button)
                        .w_full()
                        .h(px(metrics.row_height))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .pl(px(8.0))
                        .pr_3()
                        .when(selected_now, |this| {
                            this.bg(gpui::rgb(theme::SELECTED()))
                        })
                        .border_b_1()
                        .border_color(gpui::rgb(theme::BORDER_SOFT()))
                        .cursor_pointer()
                        .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_playset_id = Some(set_id.clone());
                            let order_editing = matches!(
                                &this.playset_action,
                                PlaysetAction::Rename(value)
                                    if decode_playset_order_edit(value).is_some()
                            );
                            let renaming = matches!(
                                &this.playset_action,
                                PlaysetAction::Rename(_)
                            );
                            if order_editing {
                                this.playset_action = PlaysetAction::Create;
                                this.playset_draft.clear();
                            } else if renaming {
                                this.playset_action =
                                    PlaysetAction::Rename(set_id_for_rename.clone());
                            }
                            if decode_playset_sort_preview(&this.playset_draft).is_some() {
                                this.close_playset_sort_preview();
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .w(px(2.0))
                                .h(px((metrics.row_height - 12.0).clamp(14.0, 34.0)))
                                .rounded_full()
                                .bg(gpui::rgb(if selected_now {
                                    theme::ACCENT()
                                } else {
                                    theme::SURFACE()
                                })),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .items_start()
                                .gap_1()
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div().flex_1().min_w_0().overflow_hidden().child(
                                                playset_typography_label(
                                                    primary_text,
                                                    table_size,
                                                    &ui_font,
                                                    theme::TEXT(),
                                                    true,
                                                ),
                                            ),
                                        )
                                        .when(playset.active, |this| {
                                            this.child(
                                                playset_typography_label(
                                                    pick(lang, "激活", "Active"),
                                                    helper_size,
                                                    &ui_font,
                                                    if selected_now {
                                                        theme::ACCENT_HOVER()
                                                    } else {
                                                        theme::ACCENT()
                                                    },
                                                    true,
                                                ),
                                            )
                                        }),
                                )
                                .when(metrics.two_line, |this| {
                                    this.child(playset_typography_label(
                                        count_text,
                                        helper_size,
                                        &ui_font,
                                        theme::MUTED(),
                                        false,
                                    ))
                                }),
                        ),
                );
            }
            list.into_any_element()
        };

        let detail_motion_key = selected
            .as_ref()
            .map(|set| set.id.clone())
            .unwrap_or_default();
        let detail: AnyElement = if let Some(set) = selected.clone() {
            let set_id_add_enabled = set.id.clone();
            let set_id_enable_all = set.id.clone();
            let set_id_disable_all = set.id.clone();
            let set_id_auto = set.id.clone();
            let set_id_activate = set.id.clone();
            let set_id_duplicate = set.id.clone();
            let set_id_delete = set.id.clone();
            let set_id_export = set.id.clone();
            let set_name_export = set.name.clone();
            let is_active = set.active;
            let set_mods = set.mods.clone();
            // Shared with the save page: compare the local library with this
            // playset by reliable id and order. Read-only; nothing here
            // subscribes, enables or rewrites the source set.
            let mod_diff = crate::playsets::diff_playset(
                &self.mods,
                &set,
                &crate::playsets::ModDiffOptions::default(),
            );
            let diff_plan = crate::playsets::matching_mods(&mod_diff, &self.mods);
            let diff_missing = mod_diff.missing;
            let diff_summary_text = format!(
                "{} {} · {} {} · {} {} · {} {}",
                pick(lang, "缺失", "missing"),
                mod_diff.missing,
                pick(lang, "未启用", "disabled"),
                mod_diff.disabled,
                pick(lang, "版本不同", "version diff"),
                mod_diff.version_mismatch,
                pick(lang, "无法判断", "unknown"),
                mod_diff.unknown,
            );
            let diff_set_name = set.name.clone();
            let diff_game_id = set.game_id.clone();
            // Only the fields the load-order rows print are indexed, so a page
            // render no longer clones the whole Mod list several times.
            let mods_lookup: std::rc::Rc<HashMap<String, (String, String, String)>> =
                std::rc::Rc::new(
                    mods.iter()
                        .map(|entry| {
                            (
                                entry.id.to_ascii_lowercase(),
                                (
                                    entry.name.clone(),
                                    entry.version.clone(),
                                    entry.supported_version.clone(),
                                ),
                            )
                        })
                        .collect(),
                );
            let mod_rows: AnyElement = if set_mods.is_empty() {
                div()
                    .h(px(120.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(muted(pick(
                        lang,
                        "此播放集还没有 Mod",
                        "This playset has no mods",
                    )))
                    .into_any_element()
            } else {
                let ps_id_for_rows = set.id.clone();
                let active_for_rows = set.active;
                let mods_for_lookup = mods_lookup.clone();
                let rows_font = ui_font.clone();
                let rows_mono = mono_font.clone();
                let rows_table_size = table_size;
                let rows_helper_size = helper_size;
                uniform_list(
                    "playset-mod-list",
                    set_mods.len(),
                    cx.processor(move |_this, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|index| {
                                set_mods.get(index).map(|item| (index, item.clone()))
                            })
                            .map(|(index, item)| {
                                let entry = mods_for_lookup
                                    .get(&item.mod_id.to_ascii_lowercase());
                                let name = entry
                                    .map(|(name, _, _)| ellipsize(name, 40))
                                    .unwrap_or_else(|| ellipsize(&item.mod_id, 40));
                                let full_name = entry
                                    .map(|(name, _, _)| name.clone())
                                    .unwrap_or_else(|| item.mod_id.clone());
                                let meta = entry
                                    .map(|(_, version, supported)| {
                                        let meta = format!(
                                            "{} · {} {}",
                                            if version.trim().is_empty() {
                                                "…".to_string()
                                            } else {
                                                format!("v{version}")
                                            },
                                            pick(lang, "支持", "for"),
                                            supported
                                        );
                                        ellipsize(&meta, 40)
                                    })
                                    .unwrap_or_else(|| {
                                        pick(
                                            lang,
                                            "未在 Mod 库找到此条目",
                                            "Not found in the Mod library",
                                        )
                                        .to_string()
                                    });
                                let primary_text = if metrics.two_line {
                                    name.clone()
                                } else {
                                    ellipsize(&format!("{name} · {meta}"), 46)
                                };
                                let ps_id = ps_id_for_rows.clone();
                                let mod_id_toggle = item.mod_id.clone();
                                let target = !item.enabled;
                                let ps_id_toggle = ps_id.clone();
                                let ps_id_up = ps_id.clone();
                                let mod_id_up = item.mod_id.clone();
                                let ps_id_down = ps_id.clone();
                                let mod_id_down = item.mod_id.clone();
                                let ps_id_remove = ps_id.clone();
                                let mod_id_remove = item.mod_id.clone();
                                let ps_id_position = ps_id.clone();
                                let mod_id_position = item.mod_id.clone();
                                let ps_id_drag = ps_id.clone();
                                let mod_id_drag = item.mod_id.clone();
                                let drag_label = name.clone();
                                let ps_id_hover = ps_id.clone();
                                let ps_id_drop = ps_id.clone();
                                let position = index + 1;
                                let _ = active_for_rows;
                                div()
                                    .id(("playset-mod-row", index))
                                    .w_full()
                                    .h(px(metrics.row_height))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .px_3()
                                    .border_b_1()
                                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                                    .on_drag(
                                        PlaySetModDrag {
                                            set_id: ps_id_drag,
                                            mod_id: mod_id_drag,
                                            label: drag_label,
                                        },
                                        |drag: &PlaySetModDrag, position, _, cx| {
                                            cx.new(|_| PlaysetDragGhost {
                                                label: drag.label.clone(),
                                                position,
                                            })
                                        },
                                    )
                                    .drag_over::<PlaySetModDrag>(move |style, drag, _, _| {
                                        if drag.set_id == ps_id_hover {
                                            style
                                                .bg(gpui::rgb(theme::SURFACE_HI()))
                                                .border_t_1()
                                                .border_color(gpui::rgb(theme::ACCENT()))
                                        } else {
                                            style
                                        }
                                    })
                                    .on_drop(cx.listener(
                                        move |this, drag: &PlaySetModDrag, _, cx| {
                                            if drag.set_id != ps_id_drop {
                                                return;
                                            }
                                            let set_id = drag.set_id.clone();
                                            let mod_id = drag.mod_id.clone();
                                            let target = index;
                                            this.apply_playset_op(
                                                cx,
                                                move |service, _, _| {
                                                    service.move_mod_to(
                                                        &set_id, &mod_id, target,
                                                    )?;
                                                    Ok(String::new())
                                                },
                                                "顺序已更新",
                                                "Order updated",
                                            );
                                        },
                                    ))
                                    .child(
                                        div()
                                            .id(("ps-position", index))
                                            .role(gpui_kit::accesskit::Role::Button)
                                            .aria_label(pick(
                                                lang,
                                                "指定加载序号",
                                                "Set load position",
                                            ))
                                            .w(px(metrics.position_width))
                                            .h(px(metrics.hit_height))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_sm()
                                            .cursor_pointer()
                                            .hover(|style| {
                                                style.bg(gpui::rgb(theme::SURFACE_HI()))
                                            })
                                            .on_click(cx.listener(
                                                move |this, _, window, cx| {
                                                    this.playset_action =
                                                        PlaysetAction::Rename(
                                                            encode_playset_order_edit(
                                                                &ps_id_position,
                                                                &mod_id_position,
                                                            ),
                                                        );
                                                    this.playset_draft =
                                                        position.to_string();
                                                    this.playset_input.update(
                                                        cx,
                                                        |state, cx| {
                                                            state.set_value(
                                                                position.to_string(),
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    );
                                                    cx.notify();
                                                },
                                            ))
                                            .child(
                                                playset_typography_label(
                                                    format!("{position:02}"),
                                                    rows_helper_size,
                                                    &rows_mono,
                                                    theme::MUTED(),
                                                    false,
                                                ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .id(("playset-mod-name", index))
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(full_name.clone()).build(window, cx)
                                            })
                                            .child(div().overflow_hidden().child(
                                                playset_typography_label(
                                                    primary_text,
                                                    rows_table_size,
                                                    &rows_font,
                                                    if entry.is_some() {
                                                        theme::TEXT()
                                                    } else {
                                                        theme::GOLD()
                                                    },
                                                    true,
                                                ),
                                            ))
                                            .when(metrics.two_line, |this| {
                                                this.child(div().overflow_hidden().child(
                                                    playset_typography_label(
                                                        meta,
                                                        rows_helper_size,
                                                        &rows_font,
                                                        theme::MUTED(),
                                                        false,
                                                    ),
                                                ))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w(px(metrics.status_width))
                                            .flex_shrink_0()
                                            .child(playset_typography_label(
                                                if item.enabled {
                                                    pick(lang, "启用", "On")
                                                } else {
                                                    pick(lang, "停用", "Off")
                                                },
                                                rows_helper_size,
                                                &rows_font,
                                                if item.enabled {
                                                    theme::ACCENT()
                                                } else {
                                                    theme::MUTED()
                                                },
                                                false,
                                            ),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .w(px(metrics.action_width))
                                            .flex_shrink_0()
                                            .flex()
                                            .justify_end()
                                            .gap_1()
                                            .child(KitButton::new(("ps-move-up", index))
                                                .small()
                                                .ghost()
                                                .icon(IconName::ArrowUp)
                                                .tooltip(pick(lang, "上移", "Move up"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let id = ps_id_up.clone();
                                                    let mod_id = mod_id_up.clone();
                                                    this.apply_playset_op(
                                                        cx,
                                                        move |service, _, _| {
                                                            service.move_mod(&id, &mod_id, -1)?;
                                                            Ok(String::new())
                                                        },
                                                        "顺序已更新",
                                                        "Order updated",
                                                    );
                                                })))
                                            .child(KitButton::new(("ps-move-down", index))
                                                .small()
                                                .ghost()
                                                .icon(IconName::ArrowDown)
                                                .tooltip(pick(lang, "下移", "Move down"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let id = ps_id_down.clone();
                                                    let mod_id = mod_id_down.clone();
                                                    this.apply_playset_op(
                                                        cx,
                                                        move |service, _, _| {
                                                            service.move_mod(&id, &mod_id, 1)?;
                                                            Ok(String::new())
                                                        },
                                                        "顺序已更新",
                                                        "Order updated",
                                                    );
                                                })))
                                            .child({
                                                let toggle = KitButton::new(("ps-toggle-mod", index))
                                                    .small()
                                                    .label(if target {
                                                        pick(lang, "启用", "On")
                                                    } else {
                                                        pick(lang, "停用", "Off")
                                                    })
                                                    .tooltip(if target {
                                                        pick(lang, "启用", "Enable")
                                                    } else {
                                                        pick(lang, "停用", "Disable")
                                                    });
                                                let toggle = if target {
                                                    toggle.ghost()
                                                } else {
                                                    toggle.secondary()
                                                };
                                                toggle.on_click(cx.listener(move |this, _, _, cx| {
                                                    let id = ps_id_toggle.clone();
                                                    let mod_id = mod_id_toggle.clone();
                                                    this.apply_playset_op(
                                                        cx,
                                                        move |service, _, _| {
                                                            service.set_mod_enabled(
                                                                &id, &mod_id, target,
                                                            )?;
                                                            Ok(String::new())
                                                        },
                                                        "播放集启用状态已更新",
                                                        "Playset toggle saved",
                                                    );
                                                }))
                                            })
                                            .child(KitButton::new(("ps-remove-mod", index))
                                                .small()
                                                .ghost()
                                                .icon(IconName::Delete)
                                                .tooltip(pick(lang, "从播放集移除", "Remove from playset"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let id = ps_id_remove.clone();
                                                    let mod_id = mod_id_remove.clone();
                                                    this.apply_playset_op(
                                                        cx,
                                                        move |service, _, _| {
                                                            service.remove_mod(&id, &mod_id)?;
                                                            Ok(String::new())
                                                        },
                                                        "已从播放集移除",
                                                        "Removed from playset",
                                                    );
                                                }))),
                                    )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .w_full()
                .h(px(playset_viewport_height(
                    metrics.row_height,
                    3.0,
                    8.0,
                    set.mods.len() as f32,
                )))
                .into_any_element()
            };
            let current_enabled_ids: Vec<String> = mods
                .iter()
                .filter(|entry| entry.enabled)
                .map(|entry| entry.id.clone())
                .collect();
            let read_only = self.config_read_only();
            let enabled_set_count = set.mods.iter().filter(|item| item.enabled).count();
            let context_action: AnyElement = if is_active {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(
                        playset_typography_label(
                            pick(lang, "已激活", "Active"),
                            helper_size,
                            &ui_font,
                            theme::ACCENT(),
                            true,
                        ),
                    )
                    .into_any_element()
            } else if read_only {
                disabled_button(
                    pick(lang, "加载文件缺失，暂不能激活", "Load file missing"),
                    ButtonKind::Primary,
                )
            } else {
                action_button(
                    "playset-activate",
                    pick(lang, "激活并写入游戏", "Activate & write to game"),
                    ButtonKind::Primary,
                    cx.listener(move |this, _, _, cx| {
                        let id = set_id_activate.clone();
                        this.apply_playset_op(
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
                    }),
                )
            };
            let set_id_rename = set.id.clone();
            let successor_name = playsets
                .iter()
                .find(|playset| playset.id != set.id)
                .map(|playset| playset.name.clone());
            let delete_control: AnyElement = if is_active && successor_name.is_none() {
                dense_disabled_button(
                    "playset-delete-disabled",
                    pick(lang, "唯一激活集", "Only active set"),
                    ButtonKind::Ghost,
                )
            } else {
                let delete_name = set.name.clone();
                dense_button(
                    "playset-delete",
                    pick(lang, "删除", "Delete"),
                    pick(lang, "删除此播放集", "Delete this playset"),
                    ButtonKind::Ghost,
                    cx.listener(move |this, _, _, cx| {
                        let id = set_id_delete.clone();
                        let (title, body, confirm_label) = match (&successor_name, is_active) {
                            (Some(next), true) => (
                                pick(
                                    this.lang,
                                    "删除当前激活的播放集？",
                                    "Delete the active playset?",
                                )
                                .to_string(),
                                format!(
                                    "{}「{}」。{}「{}」，{}",
                                    pick(this.lang, "将删除", "This will delete"),
                                    ellipsize(&delete_name, 32),
                                    pick(
                                        this.lang,
                                        "激活状态将转移至",
                                        "Active state will move to"
                                    ),
                                    ellipsize(next, 32),
                                    pick(
                                        this.lang,
                                        "并重写游戏加载配置。此操作不可撤销。",
                                        " and rewrite the game load file. This cannot be undone."
                                    )
                                ),
                                pick(this.lang, "删除并切换", "Delete & switch").to_string(),
                            ),
                            _ => (
                                pick(this.lang, "删除播放集？", "Delete playset?").to_string(),
                                format!(
                                    "{}「{}」，{}",
                                    pick(this.lang, "将永久删除", "This permanently deletes"),
                                    ellipsize(&delete_name, 32),
                                    pick(
                                        this.lang,
                                        "包括其中的 Mod 顺序与启用状态。",
                                        "including its mod order and enabled states."
                                    )
                                ),
                                pick(this.lang, "删除", "Delete").to_string(),
                            ),
                        };
                        this.open_confirm_action(
                            ConfirmState {
                                title,
                                body,
                                confirm_label,
                                success_toast: String::new(),
                            },
                            PendingConfirmAction::DeletePlayset(id),
                            cx,
                        );
                    }),
                )
            };
            let manage_actions = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(dense_button(
                    "playset-rename",
                    pick(lang, "重命名", "Rename"),
                    pick(lang, "重命名此播放集", "Rename this playset"),
                    ButtonKind::Ghost,
                    cx.listener(move |this, _, window, cx| {
                        this.close_playset_sort_preview();
                        this.playset_action = PlaysetAction::Rename(set_id_rename.clone());
                        this.playset_draft.clear();
                        this.playset_input
                            .update(cx, |state, cx| state.set_value("", window, cx));
                        cx.notify();
                    }),
                ))
                .child(dense_button(
                    "playset-import-action",
                    pick(lang, "导入 JSON", "Import JSON"),
                    pick(lang, "从此播放集导入 JSON", "Import JSON into playsets"),
                    ButtonKind::Ghost,
                    cx.listener(|this, _, window, cx| {
                        this.close_playset_sort_preview();
                        this.playset_action = PlaysetAction::Import;
                        this.playset_draft.clear();
                        this.playset_input
                            .update(cx, |state, cx| state.set_value("", window, cx));
                        cx.notify();
                    }),
                ))
                .child(dense_button(
                    "playset-dup",
                    pick(lang, "复制", "Duplicate"),
                    pick(lang, "复制此播放集", "Duplicate this playset"),
                    ButtonKind::Ghost,
                    cx.listener(move |this, _, _, cx| {
                        let id = set_id_duplicate.clone();
                        let service = crate::playsets::PlaySetService::new(&this.data_root);
                        match service.duplicate(&id) {
                            Ok(copy) => {
                                this.selected_playset_id = Some(copy.id.clone());
                                let _ = this.reload_playsets_sync();
                                this.notify_toast(
                                    pick(this.lang, "播放集已复制", "Playset duplicated"),
                                    Tone::Green,
                                    cx,
                                );
                            }
                            Err(error) => this.notify_toast(error.to_string(), Tone::Red, cx),
                        }
                    }),
                ))
                .child(dense_button(
                    "playset-export",
                    pick(lang, "导出 JSON", "Export JSON"),
                    pick(lang, "导出此播放集到 JSON", "Export this playset to JSON"),
                    ButtonKind::Ghost,
                    cx.listener(move |this, _, _, cx| {
                        let id = set_id_export.clone();
                        let service = crate::playsets::PlaySetService::new(&this.data_root);
                        let safe: String = set_name_export
                            .chars()
                            .map(|ch| {
                                if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                                    ch
                                } else {
                                    '_'
                                }
                            })
                            .collect();
                        let dest = this.data_root.join("exports").join(format!(
                            "{}.json",
                            if safe.is_empty() { "playset" } else { &safe }
                        ));
                        match service.export(&id, &dest, &this.mods) {
                            Ok(result) => this.notify_toast(
                                format!(
                                    "已导出 {} 个 Mod，排除本地 {} 个 → {}",
                                    result.exported_mods,
                                    result.excluded_local,
                                    result.path.display()
                                ),
                                Tone::Green,
                                cx,
                            ),
                            Err(error) => this.notify_toast(error.to_string(), Tone::Red, cx),
                        }
                    }),
                ))
                .child(if diff_plan.is_empty() {
                    dense_disabled_button(
                        "playset-save-matching-disabled",
                        pick(lang, "另存为匹配集", "Save matching set"),
                        ButtonKind::Ghost,
                    )
                } else {
                    dense_button(
                        "playset-save-matching",
                        pick(lang, "另存为匹配集", "Save matching set"),
                        pick(
                            lang,
                            "只保留本地存在的 Mod；不修改原播放集",
                            "Keep installed mods only; the source set is untouched",
                        ),
                        ButtonKind::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            let service =
                                crate::playsets::PlaySetService::new(&this.data_root);
                            let name = format!("{} *", diff_set_name);
                            match service.create_from_plan(
                                &diff_game_id,
                                &name,
                                diff_plan.clone(),
                            ) {
                                Ok(created) => {
                                    this.selected_playset_id = Some(created.id.clone());
                                    let _ = this.reload_playsets_sync();
                                    this.notify_toast(
                                        pick(
                                            this.lang,
                                            "已另存为匹配集",
                                            "Matching playset saved",
                                        ),
                                        Tone::Green,
                                        cx,
                                    );
                                }
                                Err(error) => {
                                    this.notify_toast(error.to_string(), Tone::Red, cx)
                                }
                            }
                        }),
                    )
                })
                .child(delete_control);
            let add_enabled: AnyElement = if current_enabled_ids.is_empty() {
                dense_disabled_button(
                    "playset-add-enabled-disabled",
                    pick(lang, "加入当前已启用", "Add currently enabled"),
                    ButtonKind::Secondary,
                )
            } else {
                dense_button(
                    "playset-add-enabled",
                    pick(lang, "加入当前已启用 Mod", "Add currently enabled mods"),
                    pick(lang, "加入当前已启用 Mod", "Add currently enabled mods"),
                    ButtonKind::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        let id = set_id_add_enabled.clone();
                        let ids = current_enabled_ids.clone();
                        let count = ids.len();
                        this.apply_playset_op(
                            cx,
                            move |service, _, _| {
                                service.add_mods(&id, &ids)?;
                                Ok::<_, AppError>(format!("已加入 {} 个已启用 Mod", count))
                            },
                            "已加入当前启用项",
                            "Enabled mods added",
                        );
                    }),
                )
            };
            let bulk = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap_1()
                .child(dense_button(
                    "playset-enable-all",
                    pick(lang, "全部启用", "Enable all"),
                    pick(lang, "全部启用", "Enable all"),
                    ButtonKind::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        let id = set_id_enable_all.clone();
                        this.apply_playset_op(
                            cx,
                            move |service, _, _| {
                                service.set_all_enabled(&id, true)?;
                                Ok(String::new())
                            },
                            "播放集中全部 Mod 已启用",
                            "All mods in the playset enabled",
                        );
                    }),
                ))
                .child(dense_button(
                    "playset-disable-all",
                    pick(lang, "全部停用", "Disable all"),
                    pick(lang, "全部停用", "Disable all"),
                    ButtonKind::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        let id = set_id_disable_all.clone();
                        this.apply_playset_op(
                            cx,
                            move |service, _, _| {
                                service.set_all_enabled(&id, false)?;
                                Ok(String::new())
                            },
                            "播放集中全部 Mod 已停用",
                            "All mods in the playset disabled",
                        );
                    }),
                ))
                .child(dense_button(
                    "playset-auto-sort",
                    pick(lang, "预览自动排序", "Preview sort"),
                    pick(lang, "预览自动排序，可应用或撤销", "Preview automatic order"),
                    ButtonKind::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        this.preview_playset_auto_sort(
                            set_id_auto.clone(),
                            crate::mods::AutoSortMode::Dependencies,
                            cx,
                        );
                    }),
                ));
            let inline_action_form: Option<AnyElement> = match &action {
                PlaysetAction::Create => None,
                PlaysetAction::Rename(value) if decode_playset_order_edit(value).is_some() => {
                    let (order_set_id, order_mod_id) =
                        decode_playset_order_edit(value)
                            .unwrap_or_else(|| (String::new(), String::new()));
                    let order_mod_id_for_id = order_mod_id.clone();
                    let mod_name = mods
                        .iter()
                        .find(|entry| entry.id.eq_ignore_ascii_case(&order_mod_id))
                        .map(|entry| ellipsize(&entry.name, 24))
                        .unwrap_or_else(|| ellipsize(&order_mod_id, 24));
                    Some(page_motion(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .p_3()
                            .rounded_md()
                            .bg(gpui::rgb(theme::BG()))
                            .border_1()
                            .border_color(gpui::rgb(theme::BORDER()))
                            .child(
                                playset_typography_label(
                                    format!(
                                        "{}「{}」",
                                        pick(lang, "指定序号", "Set position"),
                                        mod_name
                                    ),
                                    table_size,
                                    &ui_font,
                                    theme::TEXT(),
                                    true,
                                ),
                            )
                            .child(
                                div()
                                    .w(px(88.0))
                                    .child(
                                        Input::new(&self.playset_input)
                                            .w_full()
                                            .h(px(control_height)),
                                    ),
                            )
                            .child(action_button(
                                "playset-position-submit",
                                pick(lang, "保存顺序", "Save position"),
                                ButtonKind::Primary,
                                cx.listener(move |this, _, window, cx| {
                                    let Ok(position) =
                                        this.playset_draft.trim().parse::<usize>()
                                    else {
                                        this.notify_toast(
                                            pick(
                                                this.lang,
                                                "请输入有效的序号",
                                                "Enter a valid position",
                                            ),
                                            Tone::Red,
                                            cx,
                                        );
                                        return;
                                    };
                                    if position == 0 {
                                        this.notify_toast(
                                            pick(
                                                this.lang,
                                                "序号从 1 开始",
                                                "Positions start at 1",
                                            ),
                                            Tone::Red,
                                            cx,
                                        );
                                        return;
                                    }
                                    let set_len = this
                                        .playsets
                                        .iter()
                                        .find(|set| set.id == order_set_id)
                                        .map(|set| set.mods.len())
                                        .unwrap_or(0);
                                    if position > set_len {
                                        this.notify_toast(
                                            format!(
                                                "{} {set_len}",
                                                pick(
                                                    this.lang,
                                                    "序号超出当前加载顺序长度，",
                                                    "Position is past the end of the load order:"
                                                )
                                            ),
                                            Tone::Red,
                                            cx,
                                        );
                                        return;
                                    }
                                    let set_id = order_set_id.clone();
                                    let mod_id = order_mod_id.clone();
                                    this.apply_playset_op(
                                        cx,
                                        move |service, _, _| {
                                            service.move_mod_to(
                                                &set_id,
                                                &mod_id,
                                                position - 1,
                                            )?;
                                            Ok(String::new())
                                        },
                                        "顺序已更新",
                                        "Order updated",
                                    );
                                    // Keep the form open with its error context
                                    // when the write failed.
                                    if matches!(
                                        this.toast.as_ref().map(|toast| toast.tone),
                                        Some(Tone::Green)
                                    ) {
                                        this.playset_action = PlaysetAction::Create;
                                        this.playset_draft.clear();
                                        this.playset_input.update(cx, |state, cx| {
                                            state.set_value("", window, cx);
                                        });
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(action_button(
                                "playset-position-cancel",
                                pick(lang, "取消", "Cancel"),
                                ButtonKind::Secondary,
                                cx.listener(|this, _, window, cx| {
                                    this.playset_action = PlaysetAction::Create;
                                    this.playset_draft.clear();
                                    this.playset_input.update(cx, |state, cx| {
                                        state.set_value("", window, cx);
                                    });
                                    cx.notify();
                                }),
                            )),
                        (ElementId::from("playset-position"), order_mod_id_for_id),
                        motion::MotionSpec::fade_slide(4.0).resolve(motion_resolution),
                        |this, resolved, raw| {
                            this.opacity(resolved.opacity(raw))
                                .mt(px(resolved.offset_y(raw)))
                        },
                    ))
                }
                PlaysetAction::Rename(_) => {
                    let action_for_submit = action.clone();
                    let game_for_submit = game.clone();
                    Some(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .p_3()
                            .rounded_md()
                            .bg(gpui::rgb(theme::BG()))
                            .border_1()
                            .border_color(gpui::rgb(theme::BORDER()))
                            .child(
                                playset_typography_label(
                                    format!(
                                        "{}「{}」",
                                        pick(lang, "重命名", "Rename"),
                                        ellipsize(&set.name, 24)
                                    ),
                                    table_size,
                                    &ui_font,
                                    theme::TEXT(),
                                    true,
                                ),
                            )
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
                            .child(action_button(
                                "playset-action-submit",
                                pick(lang, "保存名称", "Save name"),
                                ButtonKind::Primary,
                                cx.listener(move |this, _, window, cx| {
                                    this.submit_playset_action(
                                        action_for_submit.clone(),
                                        game_for_submit.clone(),
                                        window,
                                        cx,
                                    );
                                }),
                            ))
                            .child(action_button(
                                "playset-action-cancel",
                                pick(lang, "取消", "Cancel"),
                                ButtonKind::Secondary,
                                cx.listener(|this, _, window, cx| {
                                    this.playset_action = PlaysetAction::Create;
                                    this.playset_draft.clear();
                                    this.playset_input
                                        .update(cx, |state, cx| state.set_value("", window, cx));
                                    cx.notify();
                                }),
                            ))
                            .into_any_element(),
                    )
                }
                PlaysetAction::Import => {
                    let action_for_submit = action.clone();
                    let game_for_submit = game.clone();
                    Some(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .p_3()
                            .rounded_md()
                            .bg(gpui::rgb(theme::BG()))
                            .border_1()
                            .border_color(gpui::rgb(theme::BORDER()))
                            .child(
                                playset_typography_label(
                                    pick(lang, "导入 JSON 文件", "Import JSON file"),
                                    table_size,
                                    &ui_font,
                                    theme::TEXT(),
                                    true,
                                ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(220.0))
                                    .child(
                                        Input::new(&self.playset_input)
                                            .w_full()
                                            .h(px(control_height)),
                                    ),
                            )
                            .child(action_button(
                                "playset-action-submit",
                                pick(lang, "导入", "Import"),
                                ButtonKind::Primary,
                                cx.listener(move |this, _, window, cx| {
                                    this.submit_playset_action(
                                        action_for_submit.clone(),
                                        game_for_submit.clone(),
                                        window,
                                        cx,
                                    );
                                }),
                            ))
                            .child(action_button(
                                "playset-action-cancel",
                                pick(lang, "取消", "Cancel"),
                                ButtonKind::Secondary,
                                cx.listener(|this, _, window, cx| {
                                    this.playset_action = PlaysetAction::Create;
                                    this.playset_draft.clear();
                                    this.playset_input
                                        .update(cx, |state, cx| state.set_value("", window, cx));
                                    cx.notify();
                                }),
                            ))
                            .into_any_element(),
                    )
                }
            };
            card()
                .p_4()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(200.0))
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .flex_wrap()
                                                .items_baseline()
                                                .gap_2()
                                                .child(
                                                    playset_typography_label(
                                                        pick(
                                                            lang,
                                                            "正在编辑",
                                                            "Editing",
                                                        ),
                                                        helper_size,
                                                        &ui_font,
                                                        theme::MUTED(),
                                                        false,
                                                    ),
                                                )
                                                .child(
                                                    playset_typography_label(
                                                        ellipsize(&set.name, 40),
                                                        section_size,
                                                        &ui_font,
                                                        theme::TEXT(),
                                                        true,
                                                    ),
                                                ),
                                        )
                                        .child(
                                            playset_typography_label(
                                                format!(
                                                    "{} / {} {} · {} {}",
                                                    enabled_set_count,
                                                    set.mods.len(),
                                                    pick(lang, "已启用", "enabled"),
                                                    pick(lang, "保存于", "Saved"),
                                                    format_updated_at(&set.updated_at)
                                                ),
                                                helper_size,
                                                &ui_font,
                                                theme::MUTED(),
                                                false,
                                            ),
                                        ),
                                )
                                .child(context_action),
                        )
                        .when_some(inline_action_form, |this, form| this.child(form))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(playset_typography_label(
                                    diff_summary_text,
                                    helper_size,
                                    &ui_font,
                                    theme::MUTED(),
                                    false,
                                ))
                                .when(diff_missing > 0, |this| {
                                    this.child(dense_button(
                                        "playset-diff-workshop",
                                        pick(lang, "处理缺失项", "Resolve missing"),
                                        pick(
                                            lang,
                                            "打开工坊查找缺失 Mod",
                                            "Open the Workshop for missing mods",
                                        ),
                                        ButtonKind::Ghost,
                                        cx.listener(|this, _, window, cx| {
                                            this.goto(Route::Workshop, window, cx)
                                        }),
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_1()
                                .child(manage_actions),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(bulk)
                        .child(add_enabled),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .rounded_lg()
                        .overflow_hidden()
                        .child(playset_load_order_header(
                            lang,
                            &metrics,
                            enabled_set_count,
                            set.mods.len(),
                        ))
                        .child(mod_rows),
                )
                .when(!two_column, |this| {
                    this.child(
                        div()
                            .flex()
                            .flex_col()
                            .rounded_lg()
                            .overflow_hidden()
                            .child(
                                div()
                                    .px_3()
                                    .py_2()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .child(
                                        playset_typography_label(
                                            format!(
                                                "{} · {} / {}",
                                                pick(
                                                    lang,
                                                    "从 Mod 库添加",
                                                    "Add from Mod Library"
                                                ),
                                                candidates.len(),
                                                candidates_total
                                            ),
                                            helper_size,
                                            &ui_font,
                                            theme::MUTED(),
                                            false,
                                        ),
                                    )
                                    .child(
                                        div().w(px(if self.narrow { 200.0 } else { 260.0 })).child(
                                            Input::new(&self.playset_candidate_input)
                                                .w_full()
                                                .h(px(control_height)),
                                        ),
                                    ),
                            )
                            .child(self.playset_candidate_rows(
                                cx,
                                candidates.clone(),
                                candidate_ps_id.clone(),
                            )),
                    )
                })
                .into_any_element()
        } else {
            card()
                .p_5()
                .gap_2()
                .child(
                    playset_typography_label(
                        pick(lang, "选择一个播放集", "Select a playset"),
                        section_size,
                        &ui_font,
                        theme::TEXT(),
                        true,
                    ),
                )
                .child(muted(pick(
                    lang,
                    "从左侧选择播放集以编辑顺序、启停状态与激活配置。",
                    "Pick a playset on the left to edit order, toggles and activation.",
                )))
                .into_any_element()
        };

        let detail_column = div()
            .flex_1()
            .min_w_0()
            .when(self.narrow, |this| this.w_full())
            .child(page_motion(
                div().w_full().child(detail),
                (ElementId::from("playset-detail"), detail_motion_key),
                motion::MotionSpec::fade_slide(4.0).resolve(motion_resolution),
                |this, resolved, raw| {
                    this.opacity(resolved.opacity(raw))
                        .mt(px(resolved.offset_y(raw)))
                },
            ));
        let mut body = div().w_full().flex().gap_4();
        body = if !self.narrow && !playsets.is_empty() {
            body.flex_row()
        } else {
            body.flex_col()
        };
        body = body.child(playsets_column);
        if !playsets.is_empty() {
            if two_column {
                body = body.child(candidate_panel);
            }
            body = body.child(detail_column);
        }
        let mut stack = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(page_head)
            .child(action_field);
        if let Some(error) = self.playsets_error.clone() {
            stack = stack.child(error_state(
                pick(lang, "无法读取播放集", "Could not read playsets"),
                error,
                Some(action_button(
                    "playsets-error-retry",
                    pick(lang, "重新读取", "Reload"),
                    ButtonKind::Secondary,
                    cx.listener(|this, _, _, cx| this.refresh_playsets(cx)),
                )),
            ));
        }
        if matches!(self.load_state, LoadState::Loading) {
            stack = stack.child(info_banner(
                pick(
                    lang,
                    "正在读取当前游戏与播放集…",
                    "Loading the current game and playsets…",
                ),
                Tone::Blue,
            ));
        }
        if self.config_read_only() {
            stack = stack.child(info_banner(
                pick(lang, "当前游戏加载配置缺失；激活播放集前请确认游戏加载文件可初始化。", "The game load file is missing; confirm initialization before activating a playset."),
                Tone::Gold,
            ));
        }
        stack.child(body).into_any_element()
    }

    #[allow(dead_code)]
    pub(crate) fn page_playsets_legacy(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let Some(game) = self.active_game() else {
            return self.page_shell(
                div()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .child(page_heading(
                        "PLAYSETS / 播放集",
                        pick(lang, "播放集", "Playsets"),
                        pick(
                            lang,
                            "按游戏组织启用 Mod 与加载顺序。",
                            "Organize enabled mods and load order per game.",
                        ),
                        badge(pick(lang, "需要游戏", "Game required"), BadgeTone::Gold),
                    ))
                    .child(self.no_game_empty(cx))
                    .into_any_element(),
            );
        };
        let page_head = page_heading(
            "PLAYSETS / 播放集",
            pick(lang, "播放集", "Playsets"),
            format!(
                "{} · {}",
                game.display_name,
                pick(
                    lang,
                    "当前由真实加载配置驱动；完整播放集编排服务随后端接入。",
                    "Driven by the live load configuration; full playset orchestration follows backend integration."
                )
            ),
            div()
                .flex()
                .flex_row()
                .gap_2()
                .child(action_button(
                    "playset-new",
                    pick(lang, "新建播放集", "New playset"),
                    ButtonKind::Primary,
                    cx.listener(|this, _, _, cx| {
                        this.open_confirm(
                            ConfirmState {
                                title: pick(this.lang, "新建播放集", "New playset").to_string(),
                                body: pick(
                                    this.lang,
                                    "播放集编排服务正在接入。当前设置页会先验证交互流程，写入能力启用后将直接生效。",
                                    "Playset orchestration is being integrated. This confirms the interaction flow now; writes will take effect once enabled.",
                                )
                                .to_string(),
                                confirm_label: pick(this.lang, "知道了", "Got it").to_string(),
                                success_toast: pick(this.lang, "播放集服务待接入", "Playset service pending").to_string(),
                            },
                            cx,
                        );
                    }),
                ))
                .child(action_button(
                    "playset-import",
                    pick(lang, "导入 / 导出", "Import / Export"),
                    ButtonKind::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.notify_toast(
                            pick(this.lang, "播放集导入导出服务待接入", "Playset import/export pending"),
                            Tone::Gold,
                            cx,
                        );
                    }),
                )),
        );

        if !self.has_data() {
            let body = match &self.load_state {
                LoadState::Loading => {
                    loading_state(pick(lang, "正在读取播放集数据…", "Loading playsets…"))
                        .into_any_element()
                }
                LoadState::Error(error) => error_state(
                    pick(lang, "加载失败", "Load failed"),
                    error.clone(),
                    Some(action_button(
                        "playsets-retry",
                        pick(lang, "重新加载", "Reload"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.reload(cx)),
                    )),
                )
                .into_any_element(),
                _ => self.no_game_empty(cx),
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
        let enabled_mods: Vec<ModEntry> = self
            .mods
            .iter()
            .filter(|entry| entry.enabled)
            .cloned()
            .collect();
        let rows = if enabled_mods.is_empty() {
            empty_state(
                "⌕",
                pick(lang, "当前播放集还没有 Mod", "This playset has no mods yet"),
                pick(
                    lang,
                    "前往 Mod 库启用条目；成功写入后会立即出现在当前播放集中。",
                    "Open Mod Library to enable items. Successful writes appear here immediately.",
                ),
                Some(action_button(
                    "playsets-open-mods",
                    pick(lang, "打开 Mod 库", "Open Mod Library"),
                    ButtonKind::Primary,
                    cx.listener(|this, _, window, cx| this.goto(Route::ModLibrary, window, cx)),
                )),
            )
            .into_any_element()
        } else {
            let rows_for_list = enabled_mods;
            uniform_list(
                "playset-mods",
                rows_for_list.len(),
                cx.processor(move |_this, range: Range<usize>, _, _| {
                    range
                        .filter_map(|index| {
                            rows_for_list.get(index).map(|entry| (index, entry.clone()))
                        })
                        .map(|(index, entry)| {
                            div()
                                .id(("playset-mod", index))
                                .w_full()
                                .h(px(58.0))
                                .flex()
                                .items_center()
                                .gap_3()
                                .px_4()
                                .border_b_1()
                                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                                .child(styled_text(
                                    format!("{:02}", index + 1),
                                    TextKind::Small,
                                    theme::MUTED(),
                                    true,
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(styled_text(
                                            entry.name.clone(),
                                            TextKind::Small,
                                            theme::TEXT(),
                                            true,
                                        ))
                                        .child(styled_text(
                                            entry.id.clone(),
                                            TextKind::Tiny,
                                            theme::MUTED(),
                                            false,
                                        )),
                                )
                                .child(badge(entry.source.label_zh(), BadgeTone::Neutral))
                                .child(badge(pick(lang, "启用", "On"), BadgeTone::Green))
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .w_full()
            .h(px(
                (enabled_mods_len_hint(&self.mods) as f32 * 58.0).clamp(140.0, 464.0)
            ))
            .into_any_element()
        };
        let active_card = card()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(kicker("ACTIVE PLAYSET"))
                            .child(heading(pick(lang, "当前启用集合", "Current enabled set"))),
                    )
                    .child(badge(pick(lang, "已激活", "Active"), BadgeTone::Teal)),
            )
            .child(rows)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(action_button(
                        "playsets-add-mods",
                        pick(lang, "添加 Mod", "Add mods"),
                        ButtonKind::Primary,
                        cx.listener(|this, _, window, cx| this.goto(Route::ModLibrary, window, cx)),
                    ))
                    .child(action_button(
                        "playsets-refresh",
                        pick(lang, "重新加载", "Reload"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.reload(cx)),
                    )),
            );
        let pending_tools = card()
            .child(kicker("PLAYSET ORCHESTRATION"))
            .child(heading(pick(lang, "创建与编排能力", "Create & orchestrate")))
            .child(muted(pick(
                lang,
                "以下能力将随播放集服务接入；当前入口可见但不会修改磁盘或伪造成功。",
                "These actions follow playset-service integration. Entries are visible now but never modify disk or fake success.",
            )))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .children([
                        pick(lang, "重命名", "Rename"),
                        pick(lang, "复制", "Duplicate"),
                        pick(lang, "删除", "Delete"),
                        pick(lang, "手动排序", "Manual order"),
                        pick(lang, "自动排序", "Auto-sort"),
                        pick(lang, "批量操作", "Bulk actions"),
                    ]
                    .into_iter()
                    .map(|label| badge(label, BadgeTone::Gold))),
            );
        let mut body = div().w_full().flex().gap_4();
        body = if self.narrow {
            body.flex_col()
        } else {
            body.flex_row()
        };
        body = body
            .child(div().flex_1().min_w_0().child(active_card))
            .child(
                div()
                    .w(if self.narrow { px(300.0) } else { px(330.0) })
                    .child(pending_tools),
            );

        let mut stack = div().flex().flex_col().gap_5().child(page_head);
        if self.config_read_only() {
            stack = stack.child(info_banner(
                pick(lang, "加载配置缺失：当前为只读状态，启停操作不会写入。", "Load file missing: this workspace is read-only; toggle operations are blocked."),
                Tone::Gold,
            ));
        }
        stack.child(body).into_any_element()
    }

}

