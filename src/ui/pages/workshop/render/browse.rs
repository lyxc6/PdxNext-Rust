use crate::ui::pages::shared_page::{segment_item, segmented_group};
use super::super::super::*;
use super::super::state::*;
use super::super::state::Scope;
use super::shared::*;
use super::super::service::SortSelection;
use crate::ui::motion::{self, MotionSlot};
use crate::ui::theme;
use std::ops::Range;
use std::sync::atomic::Ordering;
use gpui_kit::component::input::Input;
use crate::workshop::{self, WorkshopSort};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::base::Disableable as _;
use gpui_kit::component::button::{ButtonVariants as _, Toggle, ToggleGroup};
use gpui_kit::component::{Icon, IconName};
pub(super) const GALLERY_GAP: f32 = 12.0;

/// Compact control height from the shared typography.
pub(super) fn workshop_control_height() -> f32 {
    theme::typography().control_height()
}

/// The text block under a cover: one title line plus one meta line.
///
/// The cover keeps the Steam preview ratio, so only the text below it
/// follows the density preset.
pub(super) fn gallery_text_height(typography: &theme::Typography) -> f32 {
    typography.body() * 1.25 + 4.0 + typography.helper() * 1.25 + 8.0
}

/// Extra vertical room reserved under the original title when auto-translation
/// is active so translated titles appear on their own line without clipping or
/// shifting row heights as results arrive.
pub(super) fn gallery_translation_line_height(typography: &theme::Typography) -> f32 {
    typography.helper() * 1.25 + 4.0
}

/// Label shown on the view menu so the active layout is visible without
/// opening the dropdown.
pub(super) fn view_mode_label(mode: ViewMode, lang: Lang) -> &'static str {
    match mode {
        ViewMode::Grid => pick(lang, "网格", "Grid"),
        ViewMode::Compact => pick(lang, "紧凑", "Compact"),
        ViewMode::List => pick(lang, "详细列表", "Detailed list"),
    }
}

/// Skeleton rows needed to cover the gallery viewport on first load.
/// Header, toolbar and footer occupy a fixed band, so the first sheet uses
/// the same available height a loaded gallery gets.
pub(super) fn skeleton_row_count(viewport_height: f32, row_height: f32) -> usize {
    let available = (viewport_height - 180.0).max(176.0);
    let row_height = row_height.max(1.0);
    (available / row_height).ceil().clamp(1.0, 8.0) as usize
}

pub(super) fn gallery_layout(viewport: Pixels, sidebar_width: f32) -> (usize, f32) {
    // The page keeps 24 DIP margins on both sides plus a small trailing gap.
    let available = (f32::from(viewport) - sidebar_width - 52.0).max(160.0);
    // Wide cells keep the cover the dominant element of the tile, the way a
    // cover-first gallery reads.
    let columns = (((available + GALLERY_GAP) / 190.0).floor() as usize).clamp(1, 5);
    let cell = (available - GALLERY_GAP * (columns - 1) as f32) / columns as f32;
    (columns, cell)
}
impl AppView {
    pub(crate) fn page_workshop(
        &mut self,
        viewport: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let game = self.active_game();
        let paradox = self.paradox_workshop_active();
        let source_picker = game.as_ref().filter(|game| {
            workshop::workshop_app_id(game).is_some()
                && crate::paradox_mods::catalog_game_id(&game.id).is_some()
        }).map(|_| self.workshop_source_picker(paradox, cx));
        let page = if paradox {
            self.render_paradox_catalog(window, cx)
        } else {
            self.page_steam_workshop(viewport, window, cx)
        };
        div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .child(div().pb_2().flex().items_center().justify_between()
                .child(div().children(source_picker))
                .child(crate::ui::shared::kit_button("workshop-downloads", crate::ui::shared::ButtonKind::Ghost)
                    .label(pick(self.lang, "下载管理", "Downloads"))
                    .on_click(cx.listener(|this, _, window, cx| this.goto(Route::Downloads, window, cx)))))
            .child(div().flex_1().min_h_0().child(page))
            .into_any_element()
    }

    fn page_steam_workshop(
        &mut self,
        viewport: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let motion_resolution = motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        );
        let Some(game) = self.active_game() else {
            return self.page_shell(
                div()
                    .py_3()
                    .child(self.no_game_empty(cx))
                    .into_any_element(),
            );
        };
        if workshop::workshop_app_id(&game).is_none() {
            return self.page_shell(
                div()
                    .py_3()
                    .child(empty_state(
                        "\u{e774}",
                        pick(
                            lang,
                            "此游戏没有可用的创意工坊来源",
                            "No workshop source available for this game",
                        ),
                        game.display_name,
                        Some(
                            crate::ui::shared::kit_button("workshop-open-library", crate::ui::shared::ButtonKind::Secondary)
                                .tab_stop(true)
                                .h(px(workshop_control_height()))
                                .label(pick(lang, "打开游戏库", "Open game library"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.goto(Route::Library, window, cx);
                                }))
                                .into_any_element(),
                        ),
                    ))
                    .into_any_element(),
            );
        }

        if self.workshop_ui.detail.is_some() {
            let (detail_key, subscription_key) = {
                let ui = &self.workshop_ui;
                let detail = ui.detail.as_ref().expect("detail checked above");
                let item_id = detail.item.id.parse::<u64>().unwrap_or_default();
                (
                    MotionSlot::key(
                        "workshop-detail",
                        (
                            detail.item.id.as_str(),
                            ui.detail_epoch.load(Ordering::Relaxed),
                        ),
                    ),
                    MotionSlot::key(
                        "workshop-subscription",
                        (
                            detail.item.id.as_str(),
                            detail.account,
                            ui.account_ops.get(&(detail.item.app_id, item_id)).copied(),
                        ),
                    ),
                )
            };
            let ui = &mut self.workshop_ui;
            if ui.detail_motion_key != detail_key {
                ui.detail_motion = MotionSlot::new("workshop-detail");
                ui.detail_motion_key = detail_key;
            }
            if ui.subscription_motion_key != subscription_key {
                ui.subscription_motion = MotionSlot::new("workshop-subscription");
                ui.subscription_motion_key = subscription_key;
            }
            let detail_target = if ui.detail_closing { 0.0 } else { 1.0 };
            let detail_run = ui.detail_motion.advance(detail_key, detail_target);
            let subscription_run = ui.subscription_motion.advance(subscription_key, 1.0);
            let detail = self.workshop_ui.detail.as_ref().expect("detail checked above");
            return self.render_workshop_detail(
                detail,
                detail_run,
                subscription_run,
                motion_resolution,
                viewport,
                cx,
            );
        }

        let browse_key = {
            let ui = &self.workshop_ui;
            MotionSlot::key(
                "workshop-browse",
                (
                    ui.request.as_ref().map(|request| {
                        (
                            request.game_id.as_str(),
                            request.page,
                            request.query.as_str(),
                            request.tags.as_slice(),
                            request.sort,
                            request.scope,
                        )
                    }),
                    ui.loading,
                    ui.rows.len(),
                    ui.error.is_some(),
                    ui.result.as_ref().map(|result| result.total),
                ),
            )
        };
        if self.workshop_ui.browse_motion_key != browse_key {
            self.workshop_ui.browse_motion = MotionSlot::new("workshop-browse");
            self.workshop_ui.browse_motion_key = browse_key;
        }
        self.workshop_ui.browse_motion.advance(browse_key, 1.0);
        let mut translation_settings = self.settings.clone();
        let target_lang = match lang {
            Lang::Zh => "zh-CN",
            Lang::En => "en-US",
        };
        translation_settings.language = target_lang.to_string();
        if translation_settings.translation_target_language.trim().is_empty() {
            translation_settings.translation_target_language = target_lang.to_string();
        }
        let translation_enabled =
            crate::ui::pages::mod_library::translation_wanted(&translation_settings);
        let translations = std::sync::Arc::new(
            translation_enabled
                .then(crate::ui::pages::mod_library::translated_mod_names)
                .unwrap_or_default(),
        );
        if translation_enabled && !self.workshop_ui.rows.is_empty() {
            let names: Vec<String> = self
                .workshop_ui
                .rows
                .iter()
                .map(|item| item.title.trim().to_string())
                .filter(|name| !name.is_empty())
                .collect();
            crate::ui::pages::mod_library::ensure_mod_names_translated(
                translation_settings,
                self.data_root.clone(),
                names,
                cx,
            );
        }

        let ui = &self.workshop_ui;
        let filters_open = ui.filters_open;
        let page = ui.request.as_ref().map_or(1, |request| request.page);
        let sort = ui.sort;
        let scope = ui.scope;
        let view_mode = ui.view_mode;
        let search_empty = ui.search.read(cx).value().is_empty();
        let sidebar_width = if self.sidebar_collapsed { 56.0 } else { 200.0 };
        let (mut columns, mut cover_height) = gallery_layout(viewport.width, sidebar_width);
        if view_mode == ViewMode::Compact {
            let available = (f32::from(viewport.width) - sidebar_width - 52.0).max(160.0);
            columns = (((available + GALLERY_GAP) / 150.0).floor() as usize).clamp(1, 7);
            cover_height = (available - GALLERY_GAP * (columns - 1) as f32) / columns as f32;
        }
        let gallery = if ui.rows.is_empty() {
            let has_filters = ui.request.as_ref().is_some_and(|request| {
                !request.query.trim().is_empty() || !request.tags.is_empty()
            });
            let message = if ui.error.is_some() {
                pick(lang, "无法加载创意工坊", "Couldn't load Workshop")
            } else if has_filters {
                pick(
                    lang,
                    "没有匹配的条目，试试清除搜索或标签",
                    "No matching items. Try clearing the search or tags",
                )
            } else {
                pick(lang, "没有匹配的条目", "No matching items")
            };
            if ui.loading || ui.request.is_none() {
                let typography = theme::typography();
                let row_height = cover_height + gallery_text_height(&typography) + GALLERY_GAP;
                // Fill the gallery viewport; rows that do not fit are
                // clipped by overflow_hidden instead of leaving a blank tail.
                let row_count = skeleton_row_count(f32::from(viewport.height), row_height);
                let reduced_motion = self.prefs.reduced_motion;
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap(px(GALLERY_GAP))
                    .overflow_hidden()
                    .children((0..row_count).map(|_| {
                        div()
                            .flex()
                            .gap(px(GALLERY_GAP))
                            .children((0..columns).map(|_| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(loading_bone(cover_height, reduced_motion))
                                    .child(loading_bone(14.0, reduced_motion))
                                    .child(loading_bone(10.0, reduced_motion))
                            }))
                    }))
                    .into_any_element()
            } else {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .child(styled_text(message, TextKind::Body, theme::MUTED(), false))
                        .into_any_element()
                    )
                    .into_any_element()
            }
        } else if view_mode == ViewMode::List {
            let row_height = 80.0;
            let row_translations = translations.clone();
            uniform_list(
                "workshop-detailed-list",
                ui.rows.len(),
                cx.processor(move |this: &mut Self, range: Range<usize>, _, cx| {
                    let reduced_motion = this.prefs.reduced_motion;
                    let ui = &this.workshop_ui;
                    range.map(|row| {
                        div().w_full().h(px(row_height)).children(ui.rows.get(row).map(|item| {
                            let image = item.preview_path.as_ref().or_else(|| ui.covers.get(&item.preview_url));
                            let backdrop = ui.backdrops.get(&item.preview_url);
                            let state = item.id.parse::<u64>().ok().and_then(|id| ui.account_states.get(&(item.app_id, id))).copied();
                            let loading = image.is_none() && !item.preview_url.is_empty() && !ui.cover_failures.contains(&item.preview_url) && !reduced_motion;
                            let translated = row_translations.get(item.title.trim()).map(String::as_str);
                            workshop_list_row(item, translated, image, backdrop, loading, state, scope, lang, cx)
                        }))
                    }).collect::<Vec<_>>()
                }),
            )
            .h_full()
            .min_h_0()
            .w_full()
            .track_scroll(&ui.scroll)
            .into_any_element()
        } else {
            let typography = theme::typography();
            let row_height = cover_height
                + gallery_text_height(&typography)
                + if translation_enabled {
                    gallery_translation_line_height(&typography)
                } else {
                    0.0
                }
                + GALLERY_GAP;
            let row_count = ui.rows.len().div_ceil(columns);
            let grid_translations = translations.clone();
            let reserve_translation_line = translation_enabled;
            uniform_list(
                "workshop-gallery-grid",
                row_count,
                cx.processor(move |this: &mut Self, range: Range<usize>, _, cx| {
                    let reduced_motion = this.prefs.reduced_motion;
                    let ui = &this.workshop_ui;
                    range
                        .map(|row| {
                            div()
                                .w_full()
                                .h(px(row_height))
                                .flex()
                                .gap(px(GALLERY_GAP))
                                .pr_1()
                                .children((0..columns).map(|column| {
                                    div().min_w_0().flex_1().children(
                                        ui.rows.get(row * columns + column).map(|item| {
                                            let image = item
                                                .preview_path
                                                .as_ref()
                                                .or_else(|| ui.covers.get(&item.preview_url));
                                            let state = item
                                                .id
                                                .parse::<u64>()
                                                .ok()
                                                .and_then(|id| {
                                                    ui.account_states.get(&(item.app_id, id))
                                                })
                                                .copied();
                                            let cover_loading = image.is_none()
                                                && !item.preview_url.is_empty()
                                                && !ui.cover_failures.contains(&item.preview_url)
                                                && !reduced_motion;
                                            let translated = grid_translations
                                                .get(item.title.trim())
                                                .map(String::as_str);
                                            workshop_tile(
                                                item,
                                                translated,
                                                reserve_translation_line,
                                                image,
                                                ui.backdrops.get(&item.preview_url),
                                                cover_loading,
                                                state,
                                                cover_height,
                                                scope,
                                                lang,
                                                cx,
                                            )
                                        }),
                                    )
                                }))
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .h_full()
            .min_h_0()
            .w_full()
            .track_scroll(&ui.scroll)
            .into_any_element()
        };
        let scopes = [Scope::Mods, Scope::Collections, Scope::Installed];
        let scope_buttons = segmented_group("workshop-scope")
            .children(scopes.iter().enumerate().map(|(index, option)| {
                segment_item(format!("workshop-scope-{index}"), *option == scope)
                    .label(scope_label(*option, lang))
            }))
            .on_click(cx.listener(move |this, states: &Vec<bool>, _, cx| {
                let Some(index) = states.iter().position(|checked| *checked) else {
                    cx.notify();
                    return;
                };
                let Some(option) = scopes.get(index).copied() else { return };
                this.workshop_ui.scope = option;
                this.load_workshop_page(1, false, false, cx);
            }));
        let workshop_suggest_items: Vec<SuggestItem> = ui
            .rows
            .iter()
            .flat_map(|item| {
                let mut rows = vec![SuggestItem::new(
                    item.title.clone(),
                    pick(lang, "条目", "Item"),
                )];
                let creator = item.creator.trim();
                if !creator.is_empty() {
                    rows.push(SuggestItem::new(
                        creator,
                        pick(lang, "作者", "Author"),
                    ));
                }
                rows
            })
            .collect();
        let workshop_repo = self
            .app_data
            .as_ref()
            .map(|d| d.repos().search_history.clone());
        let workshop_search_entity = ui.search.clone();
        let weak_self = cx.weak_entity();
        let workshop_suggest = search_suggest_state(
            &self.search_suggests,
            "workshop",
            &workshop_search_entity,
            workshop_repo,
            workshop_suggest_items,
            lang,
            window,
            cx,
            Some(std::rc::Rc::new(move |_, _, cx| {
                let _ = weak_self.update(cx, |this, cx| {
                    this.load_workshop_page(1, false, false, cx);
                });
            })),
        );
        let ui = &self.workshop_ui;
        let search_tools = div()
            .flex_1()
            .min_w(px(180.0))
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().min_w_0().child(
                Input::new(&ui.search)
                    .list(&workshop_suggest)
                    .aria_label(pick(lang, "搜索创意工坊", "Search Workshop"))
                    .prefix(Icon::new(IconName::Search).size(px(theme::typography().icon())))
                    .w_full()
                    .h(px(workshop_control_height())),
            ))
            .when(!search_empty, |row| row.child(
                crate::ui::shared::kit_button("workshop-search-clear", crate::ui::shared::ButtonKind::Ghost)
                    .tab_stop(true)
                    .h(px(workshop_control_height()))
                    .label(pick(lang, "清除", "Clear"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.workshop_ui.search.update(cx, |state, cx| state.set_value("", window, cx));
                        this.load_workshop_page(1, false, true, cx);
                    })),
            ));

        let filter_count = crate::workshop::catalog::selected_option_count(&ui.selected_tags, &ui.required_app_ids);
        let filter_label = if filter_count == 0 {
            pick(lang, "筛选", "Filters").to_string()
        } else {
            format!("{} ({filter_count})", pick(lang, "筛选", "Filters"))
        };
        let content_width = if self.content_width > 0.0 {
            self.content_width
        } else {
            (f32::from(viewport.width) - sidebar_width).max(0.0)
        };
        let wide_toolbar = content_width >= 860.0;
        let filter_button = crate::ui::shared::kit_button("workshop-filter-toggle", crate::ui::shared::ButtonKind::Ghost)
            .tab_stop(true)
            .h(px(workshop_control_height()))
            .label(filter_label)
            .on_click(cx.listener(|this, _, _, cx| {
                let ui = &mut this.workshop_ui;
                ui.filters_open = !ui.filters_open;
                if ui.filters_open {
                    ui.filter_draft = crate::workshop::catalog::FilterDraft::from_committed(
                        &ui.selected_tags,
                        &ui.required_app_ids,
                        ui.days,
                    );
                }
                cx.notify();
            }));
        let sort_items: Vec<crate::ui::shared::SelectOption> = WorkshopSort::ALL
            .iter()
            .enumerate()
            .map(|(index, option)| {
                crate::ui::shared::SelectOption::new(index.to_string(), sort_label(*option, lang))
            })
            .collect();
        let sort_selected = WorkshopSort::ALL
            .iter()
            .position(|option| *option == sort)
            .map(|index| index.to_string());
        let sort_button = div()
            .flex_shrink_0()
            .w(px(124.0))
            .child(
                crate::ui::shared::kit_select(
                    &self.selects,
                    "workshop-sort",
                    sort_items,
                    sort_selected,
                    window,
                    cx,
                    move |value, this, _, cx| {
                        if let Ok(index) = value.parse::<usize>() {
                            if let Some(option) = WorkshopSort::ALL.get(index).copied() {
                                let selection = SortSelection::choose(option);
                                this.workshop_ui.sort = selection.sort;
                                this.load_workshop_page(selection.page, false, true, cx);
                            }
                        }
                    },
                )
                .menu_width(px(200.0))
                .accessibility_label(pick(lang, "工坊排序", "Workshop sort")),
            );

        let view_modes = [
            (ViewMode::Grid, pick(lang, "网格", "Grid")),
            (ViewMode::Compact, pick(lang, "紧凑", "Compact")),
            (ViewMode::List, pick(lang, "详细列表", "Detailed list")),
        ];
        let view_items: Vec<crate::ui::shared::SelectOption> = view_modes
            .into_iter()
            .enumerate()
            .map(|(index, (_, label))| {
                crate::ui::shared::SelectOption::new(index.to_string(), label)
            })
            .collect();
        let view_selected = view_modes
            .iter()
            .position(|(mode, _)| *mode == view_mode)
            .map(|index| index.to_string());
        let view_button = div()
            .flex_shrink_0()
            .w(px(136.0))
            .child(
                crate::ui::shared::kit_select(
                    &self.selects,
                    "workshop-view-menu",
                    view_items,
                    view_selected,
                    window,
                    cx,
                    move |value, this, _, cx| {
                        if let Ok(index) = value.parse::<usize>() {
                            if let Some((mode, _)) = view_modes.get(index).copied() {
                                this.workshop_ui.view_mode = mode;
                                this.save_workshop_preferences(cx);
                                cx.notify();
                            }
                        }
                    },
                )
                .title_prefix(format!("{} · ", pick(lang, "视图", "View")))
                .menu_width(px(180.0))
                .accessibility_label(pick(lang, "工坊视图", "Workshop view")),
            );
        let refresh_button = crate::ui::shared::kit_button("workshop-refresh", crate::ui::shared::ButtonKind::Secondary)
            .tab_stop(true)
            .tooltip(pick(lang, "重新加载", "Reload"))
            .label(pick(lang, "刷新", "Refresh"))
            .on_click(cx.listener(move |this, _, _, cx| this.load_workshop_page(page, false, true, cx)));

        let mut toolbar = div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .child(scope_buttons)
            .child(div().flex_1().min_w(px(180.0)).child(search_tools));
        if wide_toolbar {
            toolbar = toolbar.child(filter_button).child(sort_button).child(view_button);
        } else {
            let view = cx.entity().clone();
            let more_sort_state = crate::ui::shared::kit_select_state(
                &self.selects,
                "workshop-more-sort",
                WorkshopSort::ALL
                    .iter()
                    .enumerate()
                    .map(|(index, option)| {
                        crate::ui::shared::SelectOption::new(
                            index.to_string(),
                            sort_label(*option, lang),
                        )
                    })
                    .collect(),
                WorkshopSort::ALL
                    .iter()
                    .position(|option| *option == sort)
                    .map(|index| index.to_string()),
                window,
                cx,
                move |value, this, _, cx| {
                    if let Ok(index) = value.parse::<usize>() {
                        if let Some(option) = WorkshopSort::ALL.get(index).copied() {
                            let selection = SortSelection::choose(option);
                            this.workshop_ui.sort = selection.sort;
                            this.load_workshop_page(selection.page, false, true, cx);
                        }
                    }
                },
            );
            let more_view_state = crate::ui::shared::kit_select_state(
                &self.selects,
                "workshop-more-view",
                view_modes
                    .into_iter()
                    .enumerate()
                    .map(|(index, (_, label))| {
                        crate::ui::shared::SelectOption::new(index.to_string(), label)
                    })
                    .collect(),
                view_modes
                    .iter()
                    .position(|(mode, _)| *mode == view_mode)
                    .map(|index| index.to_string()),
                window,
                cx,
                move |value, this, _, cx| {
                    if let Ok(index) = value.parse::<usize>() {
                        if let Some((mode, _)) = view_modes.get(index).copied() {
                            this.workshop_ui.view_mode = mode;
                            this.save_workshop_preferences(cx);
                            cx.notify();
                        }
                    }
                },
            );
            toolbar = toolbar.child(
                gpui_kit::component::popover::Popover::new("workshop-more")
                    .anchor(gpui::Anchor::BottomRight)
                    .trigger(
                        crate::ui::shared::kit_button("workshop-more-trigger", crate::ui::shared::ButtonKind::Secondary)
                            .tab_stop(true)
                            .label(format!(
                                "{} \u{b7} {}",
                                pick(lang, "更多", "More"),
                                view_mode_label(view_mode, lang)
                            )),
                    )
                    .content(move |_, _, _| {
                        use gpui_kit::component::checkbox::Checkbox;
                        use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
                        use gpui_kit::component::select::Select;
                        use gpui_kit::component::Sizable as _;
                        let view_filter = view.clone();
                        GroupBox::new()
                            .outline()
                            .title(pick(lang, "浏览选项", "Browse options"))
                            .child(
                                div()
                                    .w(px(220.0))
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        Checkbox::new("workshop-more-filters")
                                            .label(pick(lang, "显示筛选面板", "Show filters"))
                                            .checked(filters_open)
                                            .on_click(move |_, _, cx| {
                                                let _ = view_filter.update(cx, |this, cx| {
                                                    this.workshop_ui.filters_open =
                                                        !this.workshop_ui.filters_open;
                                                    if this.workshop_ui.filters_open {
                                                        this.workshop_ui.filter_draft =
                                                            crate::workshop::catalog::FilterDraft::from_committed(
                                                                &this.workshop_ui.selected_tags,
                                                                &this.workshop_ui.required_app_ids,
                                                                this.workshop_ui.days,
                                                            );
                                                    }
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                    .child(styled_text(
                                        pick(lang, "排序", "Sort"),
                                        TextKind::Tiny,
                                        theme::MUTED(),
                                        false,
                                    ))
                                    .child(
                                        Select::new(&more_sort_state)
                                            .id("workshop-more-sort-select")
                                            .small()
                                            .w_full()
                                            .accessibility_label(pick(lang, "排序", "Sort")),
                                    )
                                    .child(styled_text(
                                        pick(lang, "视图", "View"),
                                        TextKind::Tiny,
                                        theme::MUTED(),
                                        false,
                                    ))
                                    .child(
                                        Select::new(&more_view_state)
                                            .id("workshop-more-view-select")
                                            .small()
                                            .w_full()
                                            .accessibility_label(pick(lang, "视图", "View")),
                                    ),
                            )
                    }),
            );
        }
        toolbar = toolbar.child(refresh_button);

        let status = if ui.loading && !ui.rows.is_empty() {
            pick(lang, "正在刷新…", "Refreshing…").to_string()
        } else if let Some(result) = ui.result.as_ref() {
            match result.source.as_str() {
                "cache" => format!("{} · {}", pick(lang, "缓存", "Cached"), result.total),
                "local" => format!("{} · {}", pick(lang, "本机", "Local"), result.total),
                _ => format!("{} {}", result.total, pick(lang, "项结果", "results")),
            }
        } else {
            String::new()
        };
        let paging = paging_state(
            ui.result.as_ref().map(|result| (result.page, result.total_pages)),
            ui.loading,
        );
        let pages = paging
            .total
            .map(|total| compact_page_numbers(paging.page, total, self.narrow))
            .unwrap_or_default();
        let caption_text = match paging.total {
            Some(total) => format!("{} / {}", paging.page, total),
            None => format!("{} / …", paging.page),
        };
        let page_prev = paging.prev;
        let page_next = paging.next;
        let page_size_items: Vec<crate::ui::shared::SelectOption> = PAGE_SIZE_OPTIONS
            .iter()
            .map(|size| crate::ui::shared::SelectOption::new(size.to_string(), format!("{size}")))
            .collect();
        let page_size_button = div()
            .flex_shrink_0()
            .w(px(112.0))
            .child(
                crate::ui::shared::kit_select(
                    &self.selects,
                    "workshop-page-size",
                    page_size_items,
                    Some(ui.per_page.to_string()),
                    window,
                    cx,
                    move |value, this, _, cx| {
                        if let Ok(size) = value.parse::<u32>() {
                            this.choose_workshop_page_size(size, cx);
                        }
                    },
                )
                .disabled(ui.loading)
                .title_prefix(format!("{} / ", pick(lang, "每页", "Per page")))
                .menu_width(px(120.0))
                .accessibility_label(pick(lang, "每页数量", "Items per page")),
            );

        let paging_controls = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .child(crate::ui::shared::kit_button("workshop-pages-previous", crate::ui::shared::ButtonKind::Secondary).tab_stop(true).label(pick(lang, "上一页", "Previous")).disabled(page_prev.is_none()).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(target) = page_prev { this.load_workshop_page(target, false, false, cx); }
            })))
            .when(!self.narrow, |row| row.children(pages.iter().map(|target| {
                let target = *target;
                crate::ui::shared::kit_button(format!("workshop-page-{target}"), crate::ui::shared::ButtonKind::Ghost).tab_stop(true).h(px(workshop_control_height())).label(format!("{target}")).disabled(ui.loading).when(target == paging.page, |button| button.secondary()).on_click(cx.listener(move |this, _, _, cx| {
                    this.load_workshop_page(target, false, false, cx);
                }))
            })))
            .child(div().flex_shrink_0().px_1().child(styled_text(caption_text, TextKind::Tiny, theme::MUTED(), false)))
            .child(crate::ui::shared::kit_button("workshop-pages-next", crate::ui::shared::ButtonKind::Secondary).tab_stop(true).label(pick(lang, "下一页", "Next")).disabled(page_next.is_none()).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(target) = page_next { this.load_workshop_page(target, false, false, cx); }
            })));

        let footer = div()
            .flex_shrink_0()
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .px_1()
            .pt_2()
            .border_t_1()
            .border_color(rgb(theme::BORDER_SOFT()))
            .child(div().flex_1().min_w_0().truncate().child(styled_text(status, TextKind::Tiny, theme::MUTED(), false)))
            .child(paging_controls)
            .child(page_size_button);

        let filter_panel = ui.filters_open.then(|| self.workshop_filter_panel(lang, cx));
        let mut root = div()
            .w_full()
            .h_full()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .gap_2()
            .py_3()
            .child(div().flex_shrink_0().w_full().child(toolbar));
        if scope == Scope::Installed {
            let installed = ui.installed_filter;
            let updates = ui.result.as_ref().map_or(0, |result| result.update_count);
            let unknown = ui.result.as_ref().map_or(0, |result| result.unknown_update_count);
            root = root.child(
                div().flex_shrink_0().flex().items_center().gap_2().child(
                    segmented_group("workshop-installed-filter").children([
                        segment_item("workshop-installed-all", installed == InstalledFilter::All).label(pick(lang, "全部", "All")),
                        segment_item("workshop-installed-updates", installed == InstalledFilter::Updates).label(format!("{} ({updates})", pick(lang, "有更新", "Updates"))),
                        segment_item("workshop-installed-unknown", installed == InstalledFilter::Unknown).label(format!("{} ({unknown})", pick(lang, "状态未知", "Unknown"))),
                    ]).on_click(cx.listener(|this, states: &Vec<bool>, _, cx| {
                        let Some(index) = states.iter().position(|checked| *checked) else { return };
                        this.workshop_ui.installed_filter = match index { 1 => InstalledFilter::Updates, 2 => InstalledFilter::Unknown, _ => InstalledFilter::All };
                        this.load_workshop_page(1, false, true, cx);
                    })),
                ),
            );
        }
        let refreshing_with_rows = ui.loading && !ui.rows.is_empty();
        let loading_badge_text = if ui.result.as_ref().is_some_and(|result| result.page != page) {
            match lang {
                Lang::Zh => format!("正在加载第 {page} 页…"),
                Lang::En => format!("Loading page {page}…"),
            }
        } else {
            pick(lang, "正在刷新…", "Refreshing…").to_string()
        };
        let reduced_motion = self.prefs.reduced_motion;
        if refreshing_with_rows {
            root = root.child(
                div()
                    .flex_shrink_0()
                    .h(px(2.0))
                    .w_full()
                    .rounded_full()
                    .bg(rgb(theme::ACCENT())),
            );
        }
        let warning = ui.error.as_ref().or_else(|| ui.result.as_ref().and_then(|result| result.warning.as_ref()));
        if let Some(error) = warning {
            let failed = ui.error.is_some();
            root = root.child(
                div().flex_shrink_0().flex().items_center().gap_2()
                    .child(div().flex_1().min_w_0().child(workshop_notice(error, if failed { theme::RED() } else { theme::MUTED() })))
                    .when(failed, |row| row.child(crate::ui::shared::kit_button("workshop-refresh-retry", crate::ui::shared::ButtonKind::Secondary).tab_stop(true).label(pick(lang, "重试", "Retry")).on_click(cx.listener(move |this, _, _, cx| this.load_workshop_page(page, false, true, cx))))),
            );
        }
        let gallery_area = div()
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .child(
                div()
                    .size_full()
                    .flex()
                    .when(refreshing_with_rows, |node| node.opacity(0.62))
                    .child(gallery),
            )
            .when(refreshing_with_rows, |node| {
                node.child(
                    div()
                        .absolute()
                        .top_3()
                        .left_0()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .py(px(6.0))
                                .rounded_full()
                                .bg(rgb(theme::SURFACE()))
                                .border_1()
                                .border_color(rgb(theme::BORDER()))
                                .shadow_md()
                                .when(!reduced_motion, |pill| {
                                    pill.child(gpui_kit::component::spinner::Spinner::new())
                                })
                                .child(styled_text(
                                    loading_badge_text,
                                    TextKind::Tiny,
                                    theme::TEXT(),
                                    false,
                                )),
                        ),
                )
            });
        root = root.child(gallery_area).child(footer);
        if let Some(panel) = filter_panel { root = root.child(panel); }
        root.into_any_element()
    }
    /// Page-size changes are real Steam query changes: reset to page one,
    /// persist the preference, and scroll the new result set to the top.
    pub(super) fn choose_workshop_page_size(&mut self, size: u32, cx: &mut Context<Self>) {
        let size = crate::workshop::online::normalized_page_size(size);
        if self.workshop_ui.per_page == size && self.workshop_ui.request.as_ref().is_some_and(|request| request.page == 1) {
            return;
        }
        self.workshop_ui.per_page = size;
        self.save_workshop_preferences(cx);
        self.load_workshop_page(1, false, true, cx);
    }

    /// Filter sheet: max 360 DIP high, internal scroll, multi-select draft,
    /// Clear only changes the draft, Apply commits once and resets page.
    pub(super) fn workshop_filter_panel(&self, lang: Lang, cx: &mut Context<Self>) -> AnyElement {
        let draft = self.workshop_ui.filter_draft.clone();
        let groups = self.workshop_ui.filter_groups.clone().unwrap_or_default();
        let selected_count = crate::workshop::catalog::selected_option_count(&draft.tags, &draft.required_app_ids);
        let header = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .child(styled_text(pick(lang, "筛选", "Filters"), TextKind::Body, theme::TEXT(), false))
            .when(selected_count > 0, |this| this.child(styled_text(format!("{selected_count}"), TextKind::Tiny, theme::MUTED(), false)))
            .child(div().flex_1())
            .child(crate::ui::shared::kit_button("workshop-filter-close", crate::ui::shared::ButtonKind::Ghost).tab_stop(true).h(px(workshop_control_height())).label(pick(lang, "关闭", "Close")).on_click(cx.listener(|this, _, _, cx| { this.workshop_ui.filters_open = false; cx.notify(); })));
        let mut body = div()
            .id("workshop-filter-scroll")
            .flex_1()
            .min_h_0()
            .max_h(px(360.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();
        if groups.is_empty() {
            body = body.child(styled_text(pick(lang, "此游戏没有已验证的 Steam 标签", "No verified Steam tags for this game"), TextKind::Small, theme::MUTED(), false));
        }
        for (group_index, group) in groups.iter().enumerate() {
            let options: Vec<(String, Option<u32>, String)> = group.options.iter().map(|option| (option.value.clone(), option.app_id, option.label.clone())).collect();
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        styled_text(group.title.clone(), TextKind::Tiny, theme::MUTED(), false)
                            .id(("workshop-filter-group-title", group_index)),
                    )
                    .child(
                    ToggleGroup::new(format!("workshop-filter-group-{group_index}"))
                        .flex_wrap()
                        .w_full()
                        .children(group.options.iter().enumerate().map(|(option_index, option)| {
                            let checked = option.app_id.map_or_else(|| draft.tags.iter().any(|tag| tag == &option.value), |id| draft.required_app_ids.contains(&id));
                            Toggle::new(format!("workshop-filter-option-{group_index}-{option_index}"))
                                .label(option.label.clone())
                                .tooltip(format!("{} \u{b7} {}", option.label, option.value))
                                .max_w(gpui::relative(1.))
                                .checked(checked)
                        })).on_click(cx.listener(move |this, states: &Vec<bool>, _, cx| {
                        for (index, checked) in states.iter().enumerate() {
                            if let Some((value, app_id, _)) = options.get(index) {
                                crate::workshop::catalog::toggle_draft_option(&mut this.workshop_ui.filter_draft, value, *app_id, *checked);
                            }
                        }
                        cx.notify();
                    })),
                ),
            );
        }
        let days = draft.days;
        let app_id = self.workshop_game().map(|(_, id)| id).unwrap_or(0);
        let windows = crate::workshop::catalog::time_windows(app_id);
        let show_time = !windows.is_empty()
            && matches!(self.workshop_ui.sort, WorkshopSort::Trending | WorkshopSort::TopRated);
        let time_values: Vec<Option<i32>> = std::iter::once(None)
            .chain(windows.iter().copied().map(Some))
            .collect();
        let time_row = show_time.then(|| {
            div().flex().flex_wrap().items_center().gap_2()
                .child(styled_text(pick(lang, "时间范围", "Time range"), TextKind::Tiny, theme::MUTED(), false))
                .child(
                    segmented_group("workshop-filter-days").children(
                        time_values.iter().enumerate().map(|(index, value)| {
                            let label = match value {
                                None => pick(lang, "不限", "Any").to_string(),
                                Some(days) => format!("{days} {}", pick(lang, "天", "days")),
                            };
                            segment_item(format!("workshop-filter-days-{index}"), days == *value)
                                .label(label)
                        }),
                    ).on_click(cx.listener(move |this, states: &Vec<bool>, _, cx| {
                        let index = states.iter().position(|checked| *checked).unwrap_or(0);
                        this.workshop_ui.filter_draft.days = time_values.get(index).copied().flatten();
                        cx.notify();
                    })),
                )
        });
        let footer = div().flex_shrink_0().flex().items_center().gap_2()
            .child(crate::ui::shared::kit_button("workshop-filter-clear", crate::ui::shared::ButtonKind::Ghost).tab_stop(true).h(px(workshop_control_height())).label(pick(lang, "清空", "Clear")).on_click(cx.listener(|this, _, _, cx| { this.workshop_ui.filter_draft.clear(); cx.notify(); })))
            .child(div().flex_1())
            .child(crate::ui::shared::kit_button("workshop-filter-apply", crate::ui::shared::ButtonKind::Primary).tab_stop(true).h(px(workshop_control_height())).label(pick(lang, "应用", "Apply")).on_click(cx.listener(|this, _, _, cx| { this.apply_workshop_filters(false, cx); })));
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .bg(gpui::rgba(crate::ui::theme::SCRIM_MEDIUM()))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("workshop-filter-sheet")
                    .w(px(560.0))
                    .max_w(gpui::relative(0.92))
                    .max_h(gpui::relative(0.88))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .bg(gpui::rgb(theme::SURFACE()))
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER()))
                    .child(header)
                    .when_some(time_row, |sheet, row| sheet.child(row))
                    .child(body)
                    .child(footer),
            )
            .into_any_element()
    }

}

/// Footer paging derived from the result that is actually on screen.
///
/// A pending request never changes the caption: pairing its page with the
/// previous result's total is what produced "2 / 1" while loading. Without a
/// result the total is unknown and rendered as "…"; it is never guessed from
/// the requested page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PagingState {
    pub(super) page: u32,
    pub(super) total: Option<u32>,
    pub(super) prev: Option<u32>,
    pub(super) next: Option<u32>,
}

pub(super) fn paging_state(result: Option<(u32, u32)>, loading: bool) -> PagingState {
    let Some((result_page, result_total)) = result else {
        return PagingState {
            page: 1,
            total: None,
            prev: None,
            next: None,
        };
    };
    // Steam can shrink the result set between requests, so a response can
    // carry a page past its own total. Clamp instead of painting "2 / 1".
    let total = result_total.max(1);
    let page = result_page.clamp(1, total);
    PagingState {
        page,
        total: Some(total),
        prev: (!loading && page > 1).then_some(page - 1),
        next: (!loading && page < total).then_some(page + 1),
    }
}

/// Steam offers concise page shortcuts in wide windows. Narrow windows keep
/// Previous/Next, the current caption, and page size, and only drop numbers.
pub(super) fn compact_page_numbers(page: u32, total: u32, narrow: bool) -> Vec<u32> {
    let total = total.max(1);
    // Never paint a shortcut outside the known range, even while a pending
    // request or a malformed response reports a different page.
    let page = page.clamp(1, total);
    if narrow || total <= 1 {
        return Vec::new();
    }
    let mut pages = vec![1, page, total];
    if page > 1 { pages.push(page - 1); }
    if page < total { pages.push(page + 1); }
    pages.sort_unstable();
    pages.dedup();
    pages
}
