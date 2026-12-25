//! Plan B Mod library panels: the inventory table (left) and the detail
//! column for the selected Mod (right).
//!
//! The right column describes the selected inventory item only. It never
//! lists the members of the target playset, never offers enable/disable and
//! never writes the game's load configuration.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Icon, IconName};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::contracts::*;
use crate::ui::shared::*;
use crate::ui::shell::AppView;
use crate::ui::theme;

use super::super::shared_page::*;
use super::helpers::*;
use super::layout::*;
use super::plan::*;

fn is_plugin(entry: &ModEntry) -> bool {
    entry.tags.iter().any(|tag| tag == "plugin")
}

fn package_label(entry: &ModEntry, lang: Lang) -> &'static str {
    match (is_plugin(entry), entry.tags.iter().any(|tag| tag == "asset")) {
        (true, true) => pick(lang, "插件与资产", "Mixed"),
        (true, false) => pick(lang, "代码插件", "Plugin"),
        (false, true) => pick(lang, "资产", "Asset"),
        _ => pick(lang, "未识别", "Unrecognized"),
    }
}

impl AppView {
    pub(super) fn modlib_b_list_panel(
        &self,
        cx: &mut Context<Self>,
        game: &GameInstallation,
        rows: Rc<Vec<ModEntry>>,
        total: usize,
        query_empty: bool,
        filter: ModLibraryFilter,
        metrics: ModListMetrics,
        translations: &Rc<HashMap<String, String>>,
        selected_id: &Option<String>,
        workshop_app_id: Option<u32>,
        thumbnails: &WorkshopThumbnails,
        files: Option<Rc<HashMap<String, ModFiles>>>,
        target: &Option<Rc<IndexedPlayset>>,
        flags: &Rc<DerivedFlags>,
        list_width: f32,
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
                                        .child(Icon::new(IconName::Search)),
                                )
                                .title(EmptyTitle::new().child(title))
                                .description(EmptyDescription::new().child(body)),
                        )
                        .when_some(action, |this, action| {
                            this.content(EmptyContent::new().child(action))
                        }),
                )
                .into_any_element();
        }

        let cities = crate::mods::cities1::is_cities1(game);
        let has_version = self.mods.iter().any(|entry| known_version(&entry.supported_version));
        let has_mod_version = self.mods.iter().any(|entry| known_version(&entry.version));
        let scale = typography.scale().max(1.0);
        let compact = list_width < 500.0 * scale;
        let row_height = metrics.row_height;
        let mut columns = mod_row_columns(&metrics, false);
        columns.size *= scale;
        columns.action *= scale;
        columns.supported = if compact || !(cities || has_version || has_mod_version) {
            0.0
        } else {
            96.0 * scale
        };
        let show_action = target.is_some() && (!cities || self.mods.iter().any(is_plugin));
        let heading = if cities {
            pick(lang, "类型", "Type")
        } else if has_version {
            pick(lang, "支持游戏版本", "Game version")
        } else {
            pick(lang, "Mod 版本", "Mod version")
        };
        let label = |id: &'static str, text: &'static str| {
            mod_typography_label(text, helper_size, &ui_font, theme::MUTED(), true).id(id)
        };
        let scrollbar_gutter = 14.0 * scale;
        let header = div()
            .w_full().flex_shrink_0().flex().items_center()
            .h(px(metrics.header_height)).gap(px(columns.gap)).pl(px(columns.pad)).pr(px(columns.pad + scrollbar_gutter))
            .border_b_1().border_color(gpui::rgb(theme::BORDER()))
            .child(div().w(px(columns.thumb)).flex_shrink_0())
            .child(div().flex_1().min_w_0().child(label("modlib-header-name", pick(lang, "名称", "Name"))))
            .when(columns.supported > 0.0, |row| row.child(div().w(px(columns.supported)).flex_shrink_0().child(label("modlib-header-version", heading))))
            .child(div().w(px(columns.size)).flex_shrink_0().flex().justify_end().child(label("modlib-header-size", pick(lang, "大小", "Size"))))
            .when(show_action, |row| row.child(div().w(px(columns.action)).flex_shrink_0().flex().justify_end().child(label("modlib-header-target", pick(lang, "播放集", "Playset")))));
        let thumb = columns.thumb;
        let supported_w = columns.supported;
        let size_w = columns.size;
        let action_w = columns.action;
        let rows_for_list = rows;
        let translations_for_rows = translations.clone();
        let thumbnails_for_rows = thumbnails.clone();
        let selected_for_rows = selected_id.clone();
        let game_id = game.id.clone();
        let game_version = game.version.clone();
        let target_for_rows = target.clone();
        let font = ui_font.clone();
        let scale = typography.scale().max(0.75);
        let supported_budget = ((12.0 / scale).floor() as usize).max(6);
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
                        let membership = target_for_rows.as_ref()
                            .and_then(|set| set.member_enabled(&entry));
                        let joined = membership.is_some();
                        let member_disabled = membership == Some(false);
                        let bg = if selected {
                            theme::ACCENT_SOFT()
                        } else {
                            theme::SURFACE()
                        };
                        let id_select = entry.id.clone();
                        let id_add = entry.id.clone();
                        let workshop_id = entry.workshop_id.clone();
                        let game_id_row = game_id.clone();
                        let source_label = mod_source_label(entry.source, lang);
                        let version = if has_version { &entry.supported_version } else { &entry.version };
                        let supported = if cities {
                            package_label(&entry, lang)
                        } else if known_version(version) {
                            version.trim()
                        } else {
                            "—"
                        };
                        let mismatch =
                            mod_supported_mismatch(&entry.supported_version, &game_version);
                        let translated = translations_for_rows.get(&entry.name).cloned();
                        let name_full = entry.name.clone();
                        let supported_col = ellipsize(supported, supported_budget);
                        let size_text = format_size(entry.size_bytes);
                        let mismatch_tip = format!(
                            "{} {} · {} {}",
                            pick(lang, "声明支持", "Targets"),
                            supported,
                            pick(lang, "当前游戏", "current"),
                            game_version
                        );

                        let thumbnail = mod_thumbnail(
                            mod_thumbnail_source(&entry, files.as_deref(), &thumbnails_for_rows),
                            thumb,
                            thumb,
                            true,
                            mod_source_glyph(entry.source),
                            false,
                        );
                        let add_button: AnyElement = if !show_action {
                            div().into_any_element()
                        } else if joined {
                            kit_button(("modlib-row-joined", index), ButtonKind::Ghost)
                                .disabled(true)
                                .label(pick(lang, "✓ 已加入", "✓ Joined"))
                                .into_any_element()
                        } else if cities && !is_plugin(&entry) {
                            mod_typography_label(pick(lang, "仅查看", "View only"), helper, &font, theme::MUTED(), false).into_any_element()
                        } else if read_only || saving {
                            kit_button(("modlib-row-readonly", index), ButtonKind::Ghost)
                                .disabled(true)
                                .label(pick(lang, "＋ 加入", "＋ Add"))
                                .into_any_element()
                        } else {
                            kit_button(("modlib-row-add", index), ButtonKind::Secondary)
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
                            .pl(px(columns.pad))
                            .pr(px(columns.pad + scrollbar_gutter))
                            .relative()
                            .bg(gpui::rgb(bg))
                            .border_b_1()
                            .border_color(gpui::rgb(theme::BORDER_SOFT()))
                            .cursor_pointer()
                            .when(!selected, |row| {
                                row.hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
                            })
                            .when(selected, |row| {
                                row.child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top_0()
                                        .bottom_0()
                                        .w(px(2.0))
                                        .bg(gpui::rgb(theme::ACCENT())),
                                )
                            })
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
                            .child(div().id(("modlib-source", index)).w(px(thumb)).flex_shrink_0().tooltip(move |window, cx| Tooltip::new(source_label).build(window, cx)).child(thumbnail))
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
                                            .min_w_0()
                                            .overflow_hidden()
                                            .id(("modlib-name", index))
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(name_full.clone())
                                                    .build(window, cx)
                                            })
                                            .child(
                                                mod_typography_label(
                                                    entry.name.clone(),
                                                    table,
                                                    &font,
                                                    theme::TEXT(),
                                                    false,
                                                )
                                                .min_w_0()
                                                .truncate(),
                                            )
                                            .when(mismatch, |this| {
                                                this.child(
                                                    div()
                                                        .id(("modlib-mismatch", index))
                                                        .flex_shrink_0()
                                                        .flex()
                                                        .items_center()
                                                        .tooltip(move |window, cx| {
                                                            Tooltip::new(mismatch_tip.clone())
                                                                .build(window, cx)
                                                        })
                                                        .child(
                                                            Icon::new(IconName::TriangleAlert)
                                                                .size(px(14.0))
                                                                .text_color(gpui::rgb(theme::GOLD())),
                                                        ),
                                                )
                                            })
                                            .when(
                                                flags.duplicates.contains(&mod_stable_key(&entry)),
                                                |this| {
                                                    this.child(
                                                        div()
                                                            .id(("modlib-dup", index))
                                                            .flex_shrink_0()
                                                            .tooltip(move |window, cx| {
                                                                Tooltip::new(pick(
                                                                    lang,
                                                                    "检测到重复安装",
                                                                    "Duplicate installation detected",
                                                                ))
                                                                .build(window, cx)
                                                            })
                                                            .child(mod_typography_label(
                                                                pick(lang, "重复", "Dup"),
                                                                helper,
                                                                &font,
                                                                theme::GOLD(),
                                                                false,
                                                            )),
                                                    )
                                                },
                                            )
                                            .when(
                                                flags
                                                    .missing_dependencies
                                                    .contains(&mod_stable_key(&entry)),
                                                |this| {
                                                    this.child(
                                                        div()
                                                            .id(("modlib-missing-dep", index))
                                                            .flex_shrink_0()
                                                            .tooltip(move |window, cx| {
                                                                Tooltip::new(pick(
                                                                    lang,
                                                                    "缺少前置 Mod",
                                                                    "Missing prerequisite mod",
                                                                ))
                                                                .build(window, cx)
                                                            })
                                                            .child(mod_typography_label(
                                                                pick(lang, "缺前置", "Missing dep"),
                                                                helper,
                                                                &font,
                                                                theme::GOLD(),
                                                                false,
                                                            )),
                                                    )
                                                },
                                            )
                                            .when(member_disabled, |this| {
                                                this.child(
                                                    mod_typography_label(
                                                        pick(lang, "已停用成员", "disabled member"),
                                                        helper,
                                                        &font,
                                                        theme::MUTED(),
                                                        false,
                                                    )
                                                    .flex_shrink_0(),
                                                )
                                            }),
                                    )
                                    .when_some(translated, |this, text| {
                                        let text_full = text.clone();
                                        this.child(
                                            div()
                                                .id(("modlib-translated", index))
                                                .w_full()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(text_full.clone())
                                                        .build(window, cx)
                                                })
                                                .child(
                                                    mod_typography_label(
                                                        text,
                                                        helper,
                                                        &font,
                                                        theme::MUTED(),
                                                        false,
                                                    )
                                                    .w_full()
                                                    .min_w_0()
                                                    .truncate(),
                                                ),
                                        )
                                    }),
                            )
                            .when(supported_w > 0.0, |this| {
                                this.child(
                                    div()
                                        .w(px(supported_w))
                                        .flex_shrink_0()
                                        .overflow_hidden()
                                        .child(mod_typography_label(
                                                supported_col,
                                                helper,
                                                &font,
                                                if mismatch {
                                                    theme::GOLD()
                                                } else {
                                                    theme::MUTED()
                                                },
                                                false,
                                        )),
                                )
                            })
                            .child(
                                    div().w(px(size_w)).flex_shrink_0().flex().justify_end().whitespace_nowrap().child(
                                        mod_typography_label(
                                            size_text,
                                            helper,
                                            &font,
                                            theme::MUTED(),
                                            false,
                                        ),
                                    ),
                                )
                            .when(show_action, |row| row.child(
                                div().w(px(action_w)).flex_shrink_0().flex().justify_end().child(add_button)
                            ))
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

        let list_with_scrollbar = div()
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(list)
            .child(Scrollbar::vertical(&self.scroll_handle));

        div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(list_with_scrollbar)
            .into_any_element()
    }
}
