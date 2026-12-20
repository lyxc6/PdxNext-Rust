//! Plan B Mod library panels: the inventory table (left) and the detail
//! column for the selected Mod (right).
//!
//! The right column describes the selected inventory item only. It never
//! lists the members of the target playset, never offers enable/disable and
//! never writes the game's load configuration.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;

use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::contracts::*;
use crate::ui::shared::*;
use crate::ui::shell::AppView;
use crate::ui::theme;

use super::super::shared_page::*;
use super::helpers::*;
use super::layout_b::*;
use super::plan_b::*;

impl AppView {
    pub(crate) fn modlib_b_list_panel(
        &self,
        cx: &mut Context<Self>,
        game: &GameInstallation,
        rows: Vec<ModEntry>,
        total: usize,
        query_empty: bool,
        filter: ModLibraryFilter,
        metrics: ModListMetrics,
        translations: &HashMap<String, String>,
        selected_id: &Option<String>,
        workshop_app_id: Option<u32>,
        thumbnails: &[(String, PathBuf)],
        target: &Option<PlaySet>,
        flags: &DerivedFlags,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let ui_font = typography.font_family.clone();
        let helper_size = typography.helper();
        let table_size = typography.table();
        let read_only = self.config_read_only();
        let saving = self.saving;
        let row_count = rows.len();
        if row_count == 0 {
            let (title, body) = if total == 0 {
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
                        "Try another query or clear search and filter to see every item.",
                    ),
                )
            } else {
                (
                    pick(lang, "该筛选下没有 Mod", "No mods in this filter"),
                    pick(
                        lang,
                        "当前筛选没有结果，可清除筛选查看全部库存。",
                        "Nothing matches this filter; clear it to see the full inventory.",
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
            } else if !query_empty || filter != ModLibraryFilter::All {
                Some(action_button(
                    "modlib-clear-filter",
                    pick(lang, "清除搜索与筛选", "Clear search & filter"),
                    ButtonKind::Secondary,
                    cx.listener(|this, _, window, cx| {
                        this.mod_query.clear();
                        with_page_state(|state| state.filter = ModLibraryFilter::All);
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
            // The empty state is the only child left in the card. It is a
            // plain block with a floor (not flex_1, whose 0% basis would
            // collapse inside the card's zero-basis column): the row layout
            // still stretches it to the card height, and a short window keeps
            // at least enough room for the message and its action.
            return div()
                .w_full()
                .min_h(px(if self.narrow { 200.0 } else { 240.0 }))
                .flex()
                .flex_col()
                .justify_center()
                .child(empty_state("⌕", title, body, action))
                .into_any_element();
        }

        let compact = self.narrow;
        let row_height = metrics.row_height;
        let dense = metrics.dense;
        // One geometry for every cell: the table has no header of its own,
        // so the row is the single place these widths are painted.
        let columns = mod_row_columns(&metrics, compact);
        let thumb = columns.thumb;
        let supported_w = columns.supported;
        let size_w = columns.size;
        let action_w = columns.action;
        let rows_for_list = rows;
        let translations_for_rows = translations.clone();
        let thumbnails_for_rows = thumbnails.to_vec();
        let selected_for_rows = selected_id.clone();
        let game_id = game.id.clone();
        let game_version = game.version.clone();
        let target_for_rows = target.clone();
        let font = ui_font.clone();
        let scale = typography.scale().max(0.75);
        let name_budget = (((if compact { 26.0 } else { 38.0 }) / scale).floor() as usize).max(10);
        let supported_budget = ((12.0 / scale).floor() as usize).max(6);
        let size_budget = 8usize;
        let table = table_size;
        let helper = helper_size;

        let flags = flags.clone();
        let list = uniform_list(
            "product-mod-rows",
            row_count,
            cx.processor(move |_this: &mut Self, range: Range<usize>, _window, cx| {
                range
                    .filter_map(|index| rows_for_list.get(index).map(|row| (index, row.clone())))
                    .map(|(index, entry)| {
                        let selected = selected_for_rows.as_deref() == Some(entry.id.as_str());
                        let joined = target_for_rows
                            .as_ref()
                            .is_some_and(|set| member_of(set, &entry));
                        let member_disabled = target_for_rows
                            .as_ref()
                            .and_then(|set| member_enabled(set, &entry))
                            == Some(false);
                        let bg = if selected {
                            theme::SURFACE_ACTIVE()
                        } else {
                            theme::SURFACE()
                        };
                        let id_select = entry.id.clone();
                        let id_add = entry.id.clone();
                        let workshop_id = entry.workshop_id.clone();
                        let game_id_row = game_id.clone();
                        let source_label = mod_source_label(entry.source, lang);
                        let supported = if entry.supported_version.trim().is_empty()
                            || entry.supported_version.trim() == "…"
                        {
                            pick(lang, "版本未知", "version unknown")
                        } else {
                            entry.supported_version.as_str()
                        };
                        let mismatch =
                            mod_supported_mismatch(&entry.supported_version, &game_version);
                        let translated = translations_for_rows.get(&entry.name).cloned();
                        let display_name = ellipsize(&entry.name, name_budget);
                        let name_truncated = display_name != entry.name;
                        let name_full = entry.name.clone();
                        let supported_col = ellipsize(supported, supported_budget);
                        let size_text = format_size(entry.size_bytes);
                        let size_col = ellipsize(&size_text, size_budget);
                        let thumbnail = mod_thumbnail(
                            mod_thumbnail_source(&entry, &game_id_row, &thumbnails_for_rows),
                            thumb,
                            thumb,
                            true,
                            mod_source_glyph(entry.source),
                            false,
                        );
                        let add_button: AnyElement = if joined {
                            KitButton::new(("modlib-row-joined", index))
                                .small()
                                .ghost()
                                .disabled(true)
                                .label(pick(lang, "✓ 已加入", "✓ Joined"))
                                .into_any_element()
                        } else if target_for_rows.is_none() {
                            KitButton::new(("modlib-row-notarget", index))
                                .small()
                                .ghost()
                                .disabled(true)
                                .label(pick(lang, "需要目标", "Needs target"))
                                .into_any_element()
                        } else if read_only || saving {
                            KitButton::new(("modlib-row-readonly", index))
                                .small()
                                .ghost()
                                .disabled(true)
                                .label(pick(lang, "＋ 加入", "＋ Add"))
                                .into_any_element()
                        } else {
                            KitButton::new(("modlib-row-add", index))
                                .small()
                                .secondary()
                                .label(pick(lang, "＋ 加入", "＋ Add"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.modlib_add_mod_to_set(id_add.clone(), None, cx);
                                }))
                                .into_any_element()
                        };
                        div()
                            .id(("product-mod-row", index))
                            .role(gpui_kit::accesskit::Role::Button)
                            .aria_label(format!(
                                "{}{} · {} · {} · {}",
                                entry.name,
                                if member_disabled {
                                    pick(lang, "（已停用成员）", " (disabled member)")
                                } else {
                                    ""
                                },
                                source_label,
                                supported,
                                size_text
                            ))
                            .accessibility_id(format!("modlib.row.{index}"))
                            .w_full()
                            .h(px(row_height))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(columns.gap))
                            .px(px(columns.pad))
                            .bg(gpui::rgb(bg))
                            .border_b_1()
                            .border_color(gpui::rgb(theme::BORDER_SOFT()))
                            .cursor_pointer()
                            .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                this.selected_mod_id = Some(id_select.clone());
                                window.focus(&this.list_focus, cx);
                                if event.click_count() >= 2 {
                                    if let Some((app_id, workshop_id)) =
                                        mod_library_workshop_target(
                                            workshop_id.as_deref(),
                                            workshop_app_id,
                                        )
                                    {
                                        this.open_workshop_item_direct(
                                            &game_id_row,
                                            app_id,
                                            &workshop_id.to_string(),
                                            Route::ModLibrary,
                                            window,
                                            cx,
                                        );
                                        return;
                                    }
                                }
                                cx.notify();
                            }))
                            .child(div().w(px(thumb)).flex_shrink_0().child(thumbnail))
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
                                                    Tooltip::new(name_full.clone())
                                                        .build(window, cx)
                                                })
                                            })
                                            .child(mod_typography_label(
                                                display_name,
                                                table,
                                                &font,
                                                theme::TEXT(),
                                                false,
                                            ))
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
                                                        helper,
                                                        "Segoe MDL2 Assets",
                                                        theme::MUTED(),
                                                        false,
                                                    )),
                                            )
                                            .when(mismatch, |this| {
                                                this.child(mod_typography_label(
                                                    "!",
                                                    helper,
                                                    &font,
                                                    theme::GOLD(),
                                                    true,
                                                ))
                                            })
                                            .when(
                                                flags.duplicates.contains(&mod_stable_key(&entry)),
                                                |this| {
                                                    this.child(mod_typography_label(
                                                        pick(lang, "重复", "Dup"),
                                                        helper,
                                                        &font,
                                                        theme::GOLD(),
                                                        false,
                                                    ))
                                                },
                                            )
                                            .when(
                                                flags
                                                    .missing_dependencies
                                                    .contains(&mod_stable_key(&entry)),
                                                |this| {
                                                    this.child(mod_typography_label(
                                                        pick(lang, "缺前置", "Missing dep"),
                                                        helper,
                                                        &font,
                                                        theme::GOLD(),
                                                        false,
                                                    ))
                                                },
                                            )
                                            .when(member_disabled, |this| {
                                                this.child(mod_typography_label(
                                                    pick(lang, "已停用成员", "disabled member"),
                                                    helper,
                                                    &font,
                                                    theme::MUTED(),
                                                    false,
                                                ))
                                            }),
                                    )
                                    .when_some(translated, |this, text| {
                                        this.child(mod_typography_label(
                                            ellipsize(&text, name_budget),
                                            helper,
                                            &font,
                                            theme::MUTED(),
                                            false,
                                        ))
                                    })
                                    .when(compact, |this| {
                                        this.child(mod_typography_label(
                                            format!("{} · {}", source_label, size_text),
                                            helper,
                                            &font,
                                            theme::MUTED(),
                                            false,
                                        ))
                                    }),
                            )
                            .when(!compact, |this| {
                                this.child(
                                    div()
                                        .w(px(supported_w))
                                        .flex_shrink_0()
                                        .overflow_hidden()
                                        .when(!dense || mismatch, |this| {
                                            this.child(mod_typography_label(
                                                supported_col,
                                                helper,
                                                &font,
                                                if mismatch {
                                                    theme::GOLD()
                                                } else {
                                                    theme::MUTED()
                                                },
                                                false,
                                            ))
                                        }),
                                )
                                .child(
                                    div().w(px(size_w)).flex_shrink_0().overflow_hidden().child(
                                        mod_typography_label(
                                            size_col,
                                            helper,
                                            &font,
                                            theme::MUTED(),
                                            false,
                                        ),
                                    ),
                                )
                            })
                            .child(
                                div()
                                    .w(px(action_w))
                                    .flex_shrink_0()
                                    .flex()
                                    .justify_end()
                                    .child(add_button),
                            )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll_handle)
        .w_full()
        // The virtual list takes whatever height the card has left after the
        // page chrome, instead of a row count guessed from the viewport.
        .flex_1()
        .min_h_0()
        .into_any_element();

        div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(list)
            .into_any_element()
    }
}
