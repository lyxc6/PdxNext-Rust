//! Mod library virtual list panel: rows, empty states and per-row controls.

//! Mod library page rendering.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;

use gpui_kit::component::checkbox::Checkbox as KitCheckbox;
use gpui_kit::component::switch::Switch as KitSwitch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Sizable as _, Size as KitSize};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::contracts::*;

use crate::ui::shared::*;
use crate::ui::shell::{AppView, ModFilter};
use crate::ui::theme;

use super::super::shared_page::*;
use super::helpers::*;
impl AppView {
    pub(crate) fn mod_library_list_panel(
        &self,
        cx: &mut Context<Self>,
        game: &GameInstallation,
        rows: Vec<ModEntry>,
        total: usize,
        query_empty: bool,
        filter: ModFilter,
        metrics: ModListMetrics,
        list_height: f32,
        translations: &HashMap<String, String>,
        selected_id: &Option<String>,
        checked_ids: &HashSet<String>,
        workshop_app_id: Option<u32>,
        cached_workshop_thumbnails: &[(String, PathBuf)],
        read_only: bool,
        saving: bool,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let table_size = typography.table();
        let helper_size = typography.helper();
        let ui_font = typography.font_family.clone();
        let row_count = rows.len();
        if row_count == 0 {
            let (empty_title, empty_body) = if total == 0 {
                (
                    pick(lang, "未发现 Mod", "No mods found"),
                    pick(
                        lang,
                        "当前游戏目录中没有可显示的 .mod 描述符。",
                        "No .mod descriptors are available for the current game.",
                    ),
                )
            } else if !query_empty {
                (
                    pick(lang, "没有匹配的 Mod", "No matching mods"),
                    pick(
                        lang,
                        "换一个关键词，或清除搜索与筛选查看全部条目。",
                        "Try another query or clear the search and filter to see every item.",
                    ),
                )
            } else {
                (
                    pick(lang, "该筛选下没有 Mod", "No mods in this filter"),
                    pick(
                        lang,
                        "切换筛选或清除搜索。",
                        "Switch the filter or clear the search.",
                    ),
                )
            };
            let action = if total == 0 {
                let mut actions = div().flex().flex_row().flex_wrap().items_center().gap_2();
                if game.capabilities.workshop {
                    actions = actions.child(action_button(
                        "modlib-browse-workshop",
                        pick(lang, "浏览工坊", "Browse Workshop"),
                        ButtonKind::Primary,
                        cx.listener(|this, _, window, cx| this.goto(Route::Workshop, window, cx)),
                    ));
                }
                actions = actions.child(action_button(
                    "modlib-empty-reload",
                    pick(lang, "重新扫描", "Rescan"),
                    if game.capabilities.workshop {
                        ButtonKind::Secondary
                    } else {
                        ButtonKind::Primary
                    },
                    cx.listener(|this, _, _, cx| this.reload(cx)),
                ));
                Some(actions.into_any_element())
            } else if !query_empty || filter != ModFilter::All {
                Some(action_button(
                    "modlib-clear-search",
                    if query_empty {
                        pick(lang, "清除筛选", "Clear filter")
                    } else {
                        pick(lang, "清除搜索与筛选", "Clear search & filter")
                    },
                    ButtonKind::Secondary,
                    cx.listener(|this, _, window, cx| {
                        this.mod_query.clear();
                        this.mod_filter = ModFilter::All;
                        this.selected_mod_id = None;
                        this.search
                            .update(cx, |state, cx| state.set_value("", window, cx));
                        this.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
                        cx.notify();
                    }),
                ))
            } else {
                Some(action_button(
                    "modlib-empty-reload",
                    pick(lang, "重新加载", "Reload"),
                    ButtonKind::Secondary,
                    cx.listener(|this, _, _, cx| this.reload(cx)),
                ))
            };
            div()
                .w_full()
                .min_h(px(if self.narrow { 240.0 } else { 360.0 }))
                .child(empty_state("⌕", empty_title, empty_body, action))
                .into_any_element()
        } else {
            let compact_rows = self.narrow;
            let rows_for_list = rows;
            let translations_for_rows = translations.clone();
            let thumbnails_for_rows = cached_workshop_thumbnails.to_vec();
            let checked_ids_for_rows = checked_ids.clone();
            let game_id_for_rows = game.id.clone();
            let game_version_for_rows = game.version.clone();
            let mod_row_height = metrics.row_height;
            let dense_rows = metrics.dense;
            let row_font = ui_font.clone();
            let row_mono_font = typography.mono_family.clone();
            let row_table_size = table_size;
            let row_helper_size = helper_size;
            let text_scale = typography.scale().max(0.75);
            let name_budget =
                (((if compact_rows { 42.0 } else { 60.0 }) / text_scale).floor() as usize).max(12);
            let version_budget = ((7.0 / text_scale).floor() as usize).max(4);
            let supported_budget = ((12.0 / text_scale).floor() as usize).max(6);
            let selected_id_for_rows = selected_id.clone();
            uniform_list(
                "product-mod-rows",
                row_count,
                cx.processor(move |_this: &mut Self, range: Range<usize>, _window, cx| {
                    range
                        .filter_map(|index| {
                            rows_for_list.get(index).map(|row| (index, row.clone()))
                        })
                        .map(|(index, entry)| {
                            let selected =
                                selected_id_for_rows.as_deref() == Some(entry.id.as_str());
                            let checked = checked_ids_for_rows.contains(&entry.id);
                            let bg = if selected {
                                theme::SURFACE_ACTIVE()
                            } else {
                                theme::SURFACE()
                            };
                            let id_for_select = entry.id.clone();
                            let id_for_check = entry.id.clone();
                            let workshop_id_for_row = entry.workshop_id.clone();
                            let game_id_for_row_detail = game_id_for_rows.clone();
                            let source_label = mod_source_label(entry.source, lang);
                            let version = if entry.version.trim().is_empty()
                                || entry.version.trim() == "…"
                            {
                                "…".to_string()
                            } else {
                                format!("v{}", entry.version)
                            };
                            let supported = if entry.supported_version.trim().is_empty()
                                || entry.supported_version.trim() == "…"
                            {
                                pick(lang, "版本未知", "version unknown")
                            } else {
                                entry.supported_version.as_str()
                            };
                            let translated = translations_for_rows.get(&entry.name).cloned();
                            let display_name = ellipsize(&entry.name, name_budget);
                            let name_truncated = display_name != entry.name;
                            let name_for_tooltip = entry.name.clone();
                            let version_column = ellipsize(&version, version_budget);
                            let supported_column = ellipsize(supported, supported_budget);
                            let supported_mismatch =
                                mod_supported_mismatch(&entry.supported_version, &game_version_for_rows);
                            let supported_tooltip = supported_mismatch.then(|| {
                                format!(
                                    "{} {} · {} {}",
                                    pick(lang, "Mod 声明支持", "Mod targets"),
                                    supported,
                                    pick(lang, "当前游戏", "current game"),
                                    game_version_for_rows
                                )
                            });
                            let thumbnail = mod_thumbnail(
                                mod_thumbnail_source(&entry, &game_id_for_rows, &thumbnails_for_rows),
                                metrics.thumb,
                                metrics.thumb,
                                true,
                                mod_source_glyph(entry.source),
                                false,
                            );
                            let toggle_label = if entry.enabled {
                                pick(lang, "停用", "Disable")
                            } else {
                                pick(lang, "启用", "Enable")
                            };
                            let toggle_control: AnyElement = {
                                let id_for_switch = entry.id.clone();
                                let control = KitSwitch::new(("product-mod-toggle", index))
                                    .checked(entry.enabled)
                                    .with_size(KitSize::Small)
                                    .accessibility_label(format!(
                                        "{}: {}",
                                        entry.name, toggle_label
                                    ))
                                    .tooltip(toggle_label.to_string())
                                    .on_change(cx.listener(
                                        move |this, requested: &bool, window, cx| {
                                            // The switch owns this click: toggling
                                            // must not also change the previewed row.
                                            cx.stop_propagation();
                                            window.focus(&this.list_focus, cx);
                                            this.toggle_mod(id_for_switch.clone(), *requested, cx);
                                        },
                                    ));
                                if read_only || saving {
                                    control.disabled(true).into_any_element()
                                } else {
                                    control.into_any_element()
                                }
                            };
                            div()
                                .id(("product-mod-row", index))
                                .role(gpui_kit::accesskit::Role::Button)
                                .aria_label(format!(
                                    "{} · {} · {} · {} · {}",
                                    entry.name,
                                    source_label,
                                    version,
                                    supported,
                                    if entry.enabled {
                                        pick(lang, "已启用", "enabled")
                                    } else {
                                        pick(lang, "已停用", "disabled")
                                    }
                                ))
                                .accessibility_id(format!("modlib.row.{index}"))
                                .w_full()
                                .h(px(mod_row_height))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .bg(gpui::rgb(bg))
                                .border_b_1()
                                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                                .cursor_pointer()
                                .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
                                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                    this.selected_mod_id = Some(id_for_select.clone());
                                    window.focus(&this.list_focus, cx);
                                    // Double-click opens the real Workshop item
                                    // in the in-app Workshop page when the Mod
                                    // has a Workshop id; without one the row
                                    // stays a local preview.
                                    if event.click_count() >= 2 {
                                        if let (Some(app_id), Some(workshop_id)) =
                                            (workshop_app_id, workshop_id_for_row.as_deref())
                                        {
                                            let valid_workshop_id = workshop_id
                                                .trim()
                                                .parse::<u64>()
                                                .map(|id| id != 0)
                                                .unwrap_or(false);
                                            if valid_workshop_id {
                                                this.open_workshop_item_direct(
                                                    &game_id_for_row_detail,
                                                    app_id,
                                                    workshop_id,
                                                    Route::ModLibrary,
                                                    window,
                                                    cx,
                                                );
                                                return;
                                            }
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .w(px(2.0))
                                        .flex_shrink_0()
                                        .h(px(metrics.indicator))
                                        .rounded_full()
                                        .bg(gpui::rgb(if selected {
                                            theme::ACCENT()
                                        } else {
                                            theme::SURFACE()
                                        })),
                                )
                                .child(
                                    div()
                                        .w(px(metrics.check))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            KitCheckbox::new(("product-mod-check", index))
                                                .checked(checked)
                                                .accessibility_id(format!(
                                                    "modlib.check.{index}"
                                                ))
                                                .accessibility_label(format!(
                                                    "{}: {}",
                                                    entry.name,
                                                    pick(
                                                        lang,
                                                        "选择用于批量操作",
                                                        "select for batch actions"
                                                    )
                                                ))
                                                .on_click(cx.listener(
                                                    move |this, _checked: &bool, window, cx| {
                                                        if checked {
                                                            this.checked_mods.remove(&id_for_check);
                                                        } else {
                                                            this.checked_mods
                                                                .insert(id_for_check.clone());
                                                        }
                                                        window.focus(&this.list_focus, cx);
                                                        cx.stop_propagation();
                                                        cx.notify();
                                                    },
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(metrics.thumb))
                                        .flex_shrink_0()
                                        .child(thumbnail),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .gap_2()
                                                .items_center()
                                                .overflow_hidden()
                                                .id(("modlib-name", index))
                                                .when(name_truncated, |this| {
                                                    this.tooltip(move |window, cx| {
                                                        Tooltip::new(
                                                            name_for_tooltip.clone(),
                                                        )
                                                        .build(window, cx)
                                                    })
                                                })
                                                .child(
                                                    mod_typography_label(
                                                        display_name,
                                                        row_table_size,
                                                        &row_font,
                                                        theme::TEXT(),
                                                        false,
                                                    ),
                                                )
                                                .child(
                                                    div()
                                                        .id(("modlib-source", index))
                                                        .flex_shrink_0()
                                                        .tooltip(move |window, cx| {
                                                            Tooltip::new(source_label)
                                                                .build(window, cx)
                                                        })
                                                        .child(mod_typography_label(
                                                            mod_source_glyph(entry.source),
                                                            row_helper_size,
                                                            "Segoe MDL2 Assets",
                                                            theme::MUTED(),
                                                            false,
                                                        )),
                                                )
                                                .when(entry.warning.is_some(), |this| {
                                                    this.child(dot(theme::MUTED(), 5.0))
                                                }),
                                        )
                                        .when_some(translated.clone(), |this, text| {
                                            this.child(mod_typography_label(
                                                ellipsize(&text, name_budget),
                                                row_helper_size,
                                                &row_font,
                                                theme::MUTED(),
                                                false,
                                            ))
                                        })
                                        .when(compact_rows && !dense_rows, |this| {
                                            let compact_meta = ellipsize(
                                                &format!(
                                                    "{} · {} · {} {}{}",
                                                    if entry.enabled {
                                                        pick(lang, "已启用", "Enabled")
                                                    } else {
                                                        pick(lang, "已停用", "Disabled")
                                                    },
                                                    version,
                                                    pick(lang, "支持", "for"),
                                                    supported,
                                                    if supported_mismatch {
                                                        pick(lang, " · 版本不匹配", " · version mismatch")
                                                    } else {
                                                        ""
                                                    }
                                                ),
                                                64,
                                            );
                                            this.child(styled_text(
                                                compact_meta,
                                                TextKind::Tiny,
                                                theme::MUTED(),
                                                false,
                                            ))
                                        }),
                                )
                                .when(!compact_rows, |this| {
                                    this.child(
                                        div()
                                            .w(px(metrics.version))
                                            .flex_shrink_0()
                                            .overflow_hidden()
                                            .child(mod_typography_label(
                                                version_column,
                                                row_helper_size,
                                                &row_mono_font,
                                                theme::MUTED(),
                                                false,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id(("modlib-supported", index))
                                            .w(px(metrics.supported))
                                            .flex_shrink_0()
                                            .overflow_hidden()
                                            .when_some(supported_tooltip, |this, text| {
                                                this.tooltip(move |window, cx| {
                                                    Tooltip::new(text.clone()).build(window, cx)
                                                })
                                            })
                                            .when(!dense_rows, |this| {
                                                this.child(mod_typography_label(
                                                    supported_column,
                                                    row_helper_size,
                                                    &row_mono_font,
                                                    theme::MUTED(),
                                                    false,
                                                ))
                                            }),
                                    )
                                })
                                .child(
                                    div()
                                        .w(px(metrics.action))
                                        .flex_shrink_0()
                                        .flex()
                                        .justify_end()
                                        .child(toggle_control),
                                )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll_handle)
            .w_full()
            .h(px(list_height))
            .into_any_element()
        }
    }
}
