//! Playsets page: compact single column, add-mods subpage, history and
//! independently scrolling two-column workflow.

use std::path::PathBuf;
use std::ops::Range;

use gpui_kit::component::alert::Alert;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::empty::{
    Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::checkbox::Checkbox as KitCheckbox;
use gpui_kit::component::Icon;
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch as KitSwitch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, Size as KitSize, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::contracts::*;
use crate::ui::shared::*;
use crate::ui::shell::{AppView, LoadState};
use crate::ui::theme;

use super::super::mod_library;
use super::super::shared_page::*;
use super::data::*;
use super::interaction::model::CandidateRow;
use super::layout::*;

impl AppView {
    pub(crate) fn page_playsets(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let ui_font = typography.font_family.clone();
        self.sync_playset_page_settings();
        self.sync_playset_interaction();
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
                            .child(playset_text_button(
                                "playsets-switch-unsupported",
                                pick(lang, "去游戏库选择游戏", "Choose a game in the library"),
                                pick(lang, "去游戏库选择游戏", "Choose a game in the library"),
                                PlaysetButtonTone::Primary,
                                cx.listener(|this, _, window, cx| {
                                    this.goto(Route::Library, window, cx);
                                }),
                            )),
                    )
                    .child(
                        card()
                            .p_5()
                            .gap_2()
                            .child(playset_typography_label(
                                pick(lang, "此游戏仅支持启动", "This game is launch-only"),
                                typography.table(),
                                &ui_font,
                                theme::TEXT(),
                                true,
                            ))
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
        if !self.has_data() {
            let body = match &self.load_state {
                LoadState::Loading => loading_state(pick(
                    lang,
                    "正在读取当前游戏内容…",
                    "Loading current game content…",
                ))
                .into_any_element(),
                LoadState::Error(error) => div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        Alert::error("playsets-load-error", error.clone())
                            .title(pick(lang, "加载失败", "Load failed"))
                            .w_full(),
                    )
                    .child(div().child(playset_text_button(
                        "playsets-retry",
                        pick(lang, "重新加载", "Reload"),
                        pick(lang, "重新加载", "Reload"),
                        PlaysetButtonTone::Secondary,
                        cx.listener(|this, _, _, cx| this.reload(cx)),
                    )))
                    .into_any_element(),
                LoadState::Ready => self.no_game_empty(cx),
            };
            return self.page_shell(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_5()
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
        let layout = effective_layout(
            self.narrow,
            self.content_width,
            self.playset_page.layout_pref,
        );
        let toolbar =
            self.playset_toolbar_inner(&game, &playsets, selected.as_ref(), layout, window, cx);
        let header = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(toolbar);
        let mut stack = div()
            .w_full()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(header);
        if let Some(form) = self.playset_inline_form(&game, cx) {
            stack = stack.child(form);
        }
        if let Some(error) = self.playsets_error.clone() {
            stack = stack.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        Alert::error("playsets-read-error", error)
                            .title(pick(lang, "无法读取播放集", "Could not read playsets"))
                            .w_full(),
                    )
                    .child(div().child(playset_text_button(
                        "playsets-error-retry",
                        pick(lang, "重新读取", "Reload"),
                        pick(lang, "重新读取", "Reload"),
                        PlaysetButtonTone::Secondary,
                        cx.listener(|this, _, _, cx| this.refresh_playsets(cx)),
                    ))),
            );
        }
        if matches!(self.load_state, LoadState::Loading) {
            stack = stack.child(
                div().id("playsets-loading-notice").child(
                    Alert::info(
                        "playsets-loading-alert",
                        pick(
                            lang,
                            "正在读取当前游戏与播放集…",
                            "Loading the current game and playsets…",
                        ),
                    )
                    .w_full(),
                ),
            );
        }
        if crate::mods::cities1::is_cities1(&game) {
            let locked = self.config_read_only();
            let text = if locked {
                pick(lang, "插件状态冲突或 userGameState.cgs 无法读取，请检查 Mod 库中的警告。", "Plugin conflicts or unreadable userGameState.cgs. Check Mod Library warnings.")
            } else {
                pick(lang, "一代只切换集内插件，未列出的插件保持原状，必需前置保持启用。资产和加载顺序由游戏管理。", "Only listed plugins change. Required plugins stay on. The game controls assets and load order.")
            };
            let alert = if locked {
                Alert::warning("playsets-cities1-notice", text)
            } else {
                Alert::info("playsets-cities1-notice", text)
            }
            .w_full();
            stack = stack.child(alert);
        } else if self.config_read_only() {
            stack = stack.child(
                Alert::warning(
                    "playsets-config-readonly",
                    pick(
                        lang,
                        "当前游戏加载配置缺失；激活播放集前请确认游戏加载文件可初始化。",
                        "The game load file is missing; confirm initialization before activating a playset.",
                    ),
                )
                .w_full(),
            );
        }
        let content = match self.playset_page.view {
            PlaysetView::AddMods => self.playset_add_mods_view(selected.as_ref(), cx),
            PlaysetView::History => self.playset_history_view(selected.as_ref(), cx),
            PlaysetView::LoadOrder => match selected.as_ref() {
                Some(set) if layout.is_two_column() => self.playset_two_column_view(set, window, cx),
                Some(set) => self.playset_single_column_view(set, cx),
                None => card()
                    .p_5()
                    .gap_2()
                    .child(playset_typography_label(
                        pick(lang, "还没有播放集", "No playsets yet"),
                        typography.section_size(),
                        &ui_font,
                        theme::TEXT(),
                        true,
                    ))
                    .child(muted(if crate::mods::cities1::is_cities1(&game) {
                        pick(lang, "从“更多”新建、导入播放集，或保存当前插件状态。", "Use More to create, import or save current plugin states.")
                    } else { pick(
                        lang,
                        "使用上方“更多”中的新建、导入或保存当前加载配置创建第一个播放集。",
                        "Create your first playset from More: New, Import, or Save current load.",
                    ) }))
                    .into_any_element(),
            },
        };
        stack
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(content),
            )
            .into_any_element()
    }

    fn playset_single_column_view(
        &mut self,
        set: &PlaySet,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _lang = self.lang;
        let _typography = theme::typography();
        let translations = mod_library::translated_mod_names();
        self.ensure_playsets_translated(cx);
        self.playset_interaction
            .set_left_query(self.playset_candidate_query.clone());
        self.playset_interaction
            .set_right_query(self.playset_search_query.clone());
        let rows = playset_mod_rows(&self.mods, set);
        let visible_rows: Vec<(PlaySetMod, Option<ModEntry>)> =
            filter_playset_rows(&rows, &self.playset_search_query, &translations)
                .into_iter()
                .map(|(item, entry)| (item.clone(), entry.cloned()))
                .collect();
        let mut panel = card()
            .w_full()
            .h_full()
            .min_h_0()
            .p_3()
            .gap_2()
            .flex()
            .flex_col();
        let has_preview = decode_playset_sort_preview(&self.playset_draft)
            .is_some_and(|preview| preview.set_id == set.id);
        let inline_sections = has_preview as u8 as f32;
        let preview_cap = section_cap_for(
            self.content_height,
            PLAYSET_PAGE_CHROME_HEIGHT,
            PlaysetSectionKind::Preview,
            inline_sections,
        );
        panel = panel.child(
            div().w_full().flex_shrink_0().child(self.playset_detail_strip(set, cx)),
        );
        if let Some(preview) = decode_playset_sort_preview(&self.playset_draft)
            .filter(|preview| preview.set_id == set.id)
        {
            panel = panel.child(
                div()
                    .id("playset-preview-scroll")
                    .w_full()
                    .flex_shrink_0()
                    .max_h(px(preview_cap))
                    .overflow_y_scrollbar()
                    .child(self.playset_sort_preview_panel(&preview, cx)),
            );
        }
        panel
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .rounded_lg()
                    .overflow_hidden()
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(self.playset_order_list(
                        "playset-single-list",
                        set,
                        visible_rows,
                        translations,
                        self.playset_page.list_scroll.clone(),
                        false,
                        cx,
                    )),
            )
            .into_any_element()
    }

    fn playset_two_column_view(
        &mut self,
        set: &PlaySet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let translations = mod_library::translated_mod_names();
        self.ensure_playsets_translated(cx);
        let rows = playset_mod_rows(&self.mods, set);
        let visible_right: Vec<(PlaySetMod, Option<ModEntry>)> =
            filter_playset_rows(&rows, &self.playset_search_query, &translations)
                .into_iter()
                .map(|(item, entry)| (item.clone(), entry.cloned()))
                .collect();
        let game_version = self
            .active_game()
            .map(|game| game.version)
            .unwrap_or_default();
        let active_filter = self.playset_page.candidate_filter;
        let candidates = filter_candidates(
            &self.mods,
            set,
            &self.playset_candidate_query,
            &translations,
        )
        .into_iter()
        .filter(|entry| {
            // Two-column left pane has no checkboxes, so treat Selected as All.
            let filter = if active_filter == CandidateFilter::Selected {
                CandidateFilter::All
            } else {
                active_filter
            };
            filter.matches_entry(entry, &game_version, false)
        })
        .cloned()
        .collect::<Vec<ModEntry>>();
        let two_filters = [
            CandidateFilter::All,
            CandidateFilter::Local,
            CandidateFilter::Workshop,
            CandidateFilter::Compatible,
        ];
        let mut left_filter_bar = segmented_group("playset-left-filter");
        let two_active = if active_filter == CandidateFilter::Selected {
            CandidateFilter::All
        } else {
            active_filter
        };
        for opt in two_filters {
            left_filter_bar = left_filter_bar.child(
                segment_item(format!("playset-left-filter-{}", opt.key()), two_active == opt)
                    .label(opt.label(lang)),
            );
        }
        let left_filter_bar = left_filter_bar.on_click(cx.listener(
            move |this, checked: &Vec<bool>, _, cx| {
                if let Some(index) = checked.iter().position(|on| *on) {
                    if let Some(opt) = two_filters.get(index).copied() {
                        this.playset_page.candidate_filter = opt;
                        this.playset_page
                            .left_scroll
                            .scroll_to_item(0, ScrollStrategy::Top);
                        cx.notify();
                    }
                }
            },
        ));
        let (left_width, _) =
            split_pane_widths(self.content_width.max(600.0), self.playset_page.split_ratio);
        let left_panel = div()
            .w(px(left_width))
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(gpui::rgb(theme::SURFACE()))
            .border_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .overflow_hidden()
            .child(self.playset_pane_header(
                pick(lang, "未添加", "Not added"),
                candidates.len(),
                partition_library(&self.mods, set).0.into_iter().filter(|entry| can_add(entry)).count(),
            ))
            .child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child({
                        let cand_suggest_items: Vec<SuggestItem> = self
                            .mods
                            .iter()
                            .flat_map(|m| {
                                let mut rows = vec![SuggestItem::new(
                                    m.name.clone(),
                                    pick(lang, "模组", "Mod"),
                                )];
                                for tag in &m.tags {
                                    let tag = tag.trim();
                                    if !tag.is_empty() {
                                        rows.push(SuggestItem::new(tag, pick(lang, "标签", "Tag")));
                                    }
                                }
                                rows
                            })
                            .collect();
                        let repo = self
                            .app_data
                            .as_ref()
                            .map(|d| d.repos().search_history.clone());
                        let suggest = search_suggest_state(
                            &self.search_suggests,
                            "playsets_candidates",
                            &self.playset_candidate_input,
                            repo,
                            cand_suggest_items,
                            lang,
                            window,
                            cx,
                            None,
                        );
                        Input::new(&self.playset_candidate_input)
                            .list(&suggest)
                            .w_full()
                            .h(px(typography.control_height()))
                    })
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(left_filter_bar),
                    ),
            )
            .child(self.playset_candidates_list(candidates, cx));
        let has_preview = decode_playset_sort_preview(&self.playset_draft)
            .is_some_and(|preview| preview.set_id == set.id);
        let inline_sections = has_preview as u8 as f32;
        let preview_cap = section_cap_for(
            self.content_height,
            PLAYSET_PAGE_CHROME_HEIGHT,
            PlaysetSectionKind::Preview,
            inline_sections,
        );
        let mut right_panel = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(gpui::rgb(theme::SURFACE()))
            .border_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .overflow_hidden()
            .child(self.playset_pane_header(
                pick(lang, "已添加", "Added"),
                visible_right.len(),
                set.mods.len(),
            ))
            .child(
                div().w_full().px_3().py_2().child({
                    let added_suggest_items: Vec<SuggestItem> = self
                        .mods
                        .iter()
                        .filter(|m| set.mods.iter().any(|entry| entry.mod_id == m.id))
                        .flat_map(|m| {
                            let mut rows = vec![SuggestItem::new(
                                m.name.clone(),
                                pick(lang, "模组", "Mod"),
                            )];
                            for tag in &m.tags {
                                let tag = tag.trim();
                                if !tag.is_empty() {
                                    rows.push(SuggestItem::new(tag, pick(lang, "标签", "Tag")));
                                }
                            }
                            rows
                        })
                        .collect();
                    let repo = self
                        .app_data
                        .as_ref()
                        .map(|d| d.repos().search_history.clone());
                    let suggest = search_suggest_state(
                        &self.search_suggests,
                        "playsets_added",
                        &self.playset_search_input,
                        repo,
                        added_suggest_items,
                        lang,
                        window,
                        cx,
                        None,
                    );
                    Input::new(&self.playset_search_input)
                        .list(&suggest)
                        .w_full()
                        .h(px(typography.control_height()))
                }),
            );
        if let Some(preview) = decode_playset_sort_preview(&self.playset_draft)
            .filter(|preview| preview.set_id == set.id)
        {
            right_panel = right_panel.child(
                div()
                    .id("playset-two-preview-scroll")
                    .w_full()
                    .flex_shrink_0()
                    .max_h(px(preview_cap))
                    .overflow_y_scrollbar()
                    .px_3()
                    .pb_2()
                    .child(self.playset_sort_preview_panel(&preview, cx)),
            );
        }
        right_panel = right_panel.child(self.playset_order_list(
            "playset-right-list",
            set,
            visible_right,
            translations.clone(),
            self.playset_page.right_scroll.clone(),
            true,
            cx,
        ));
        div()
            .id("playset-two-column-split")
            .w_full()
            .h_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .gap_0p5()
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<PlaysetSplitDrag>, _, cx| {
                    if !this.playset_page.split_dragging {
                        return;
                    }
                    let total = this.playset_page.split_drag_total_width;
                    let delta =
                        event.event.position.x.as_f32() - this.playset_page.split_drag_origin_x;
                    let ratio = split_ratio_after_drag(
                        this.playset_page.split_drag_start_ratio,
                        delta,
                        total,
                    );
                    this.playset_page.set_split_ratio(ratio);
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|this, _: &PlaysetSplitDrag, _, cx| {
                this.finish_playset_split_drag(cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_playset_split_drag(cx);
                }),
            )
            .child(left_panel)
            .child(self.playset_divider(left_width, cx))
            .child(right_panel)
            .into_any_element()
    }

    fn playset_pane_header(&self, title: &'static str, shown: usize, total: usize) -> Div {
        let typography = theme::typography();
        div()
            .w_full()
            .h(px(32.0))
            .flex_shrink_0()
            .px_3()
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .child(
                playset_typography_label(
                    title,
                    typography.helper(),
                    &typography.font_family,
                    theme::MUTED(),
                    true,
                )
                .id(format!("playset-pane-title-{title}")),
            )
            .child(
                playset_typography_label(
                    format!("{shown} / {total}"),
                    typography.helper(),
                    &typography.mono_family,
                    theme::MUTED(),
                    false,
                )
                .id(format!("playset-pane-count-{title}")),
            )
    }

    fn playset_divider(&self, _left_width: f32, cx: &mut Context<Self>) -> AnyElement {
        let split_total = self.content_width.max(600.0);
        let dragging = self.playset_page.split_dragging;
        div()
            .id("playset-split-divider")
            .group("playset-split-divider")
            .aria_label(pick(self.lang, "拖动调整两列宽度", "Drag to resize columns"))
            .w(px(10.0))
            .h_full()
            .py_3()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_col_resize()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if event.click_count >= 2 {
                        this.playset_page.split_dragging = false;
                        this.playset_page.set_split_ratio(SPLIT_DEFAULT_RATIO);
                        this.persist_playset_split_ratio(cx);
                        cx.notify();
                        return;
                    }
                    this.playset_page.split_dragging = true;
                    this.playset_page.split_drag_origin_x = event.position.x.as_f32();
                    this.playset_page.split_drag_start_ratio = this.playset_page.split_ratio;
                    this.playset_page.split_drag_total_width = split_total;
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_playset_split_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_playset_split_drag(cx);
                }),
            )
            .on_drag(
                PlaysetSplitDrag {
                },
                |_: &PlaysetSplitDrag, _, _, cx| cx.new(|_| Empty),
            )
            .child(
                div()
                    .w(px(if dragging { 4.0 } else { 3.0 }))
                    .h(px(if dragging { 64.0 } else { 36.0 }))
                    .rounded_full()
                    .bg(gpui::rgb(if dragging {
                        theme::ACCENT()
                    } else {
                        theme::BORDER()
                    }))
                    .group_hover("playset-split-divider", |style| {
                        style
                            .h(px(if dragging { 64.0 } else { 48.0 }))
                            .bg(gpui::rgb(theme::ACCENT()))
                    }),
            )
            .into_any_element()
    }
    fn playset_candidates_list(
        &self,
        candidates: Vec<ModEntry>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let row_height = PLAYSET_CANDIDATE_ROW_HEIGHT;
        let count = candidates.len();
        if count == 0 {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .child(muted(pick(
                    lang,
                    "没有可添加的模组",
                    "No mods available to add",
                )))
                .into_any_element();
        }
        let ps_id = self.selected_playset_id.clone().unwrap_or_default();
        let translations = mod_library::translated_mod_names();
        let scroll = self.playset_page.left_scroll.clone();
        let rows = candidates;
        let font = typography.font_family.clone();
        let _mono = typography.mono_family.clone();
        let table_size = typography.table();
        let helper_size = typography.helper();
        let game_id = self.active_game().map(|game| game.id).unwrap_or_default();
        let thumbnails = self
            .active_game()
            .and_then(|game| game.app_id)
            .map(|app_id| mod_library::load_cached_workshop_thumbnails(&self.data_root, app_id))
            .unwrap_or_default();
        uniform_list(
            "playset-two-column-left",
            count,
            cx.processor(move |_this, range: Range<usize>, _window, cx| {
                range
                    .filter_map(|index| rows.get(index).map(|entry| (index, entry.clone())))
                    .map(|(index, entry)| {
                        let ps_id = ps_id.clone();
                        let mod_id = entry.id.clone();
                        let name = displaymod_name(&entry, &translations, lang);
                        let meta = if crate::mods::cities1::is_supported_id(&game_id) {
                            cities_meta(&entry, lang)
                        } else { format!(
                            "{} · {} {} · {}",
                            source_label_for(entry.source, &entry.id, lang),
                            pick(lang, "支持", "for"),
                            row_supported_version(Some(&entry), lang),
                            row_size(Some(&entry))
                        ) };
                        let cover =
                            mod_library::mod_thumbnail_cache(&entry, &game_id, &thumbnails);
                        let glyph = mod_library::mod_source_glyph(entry.source);
                        div()
                            .id(("playset-left-row", index))
                            .w_full()
                            .h(px(row_height))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .border_b_1()
                            .border_color(gpui::rgb(theme::BORDER_SOFT()))
                            .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
                            .child(mod_library::mod_thumbnail(
                                cover, 32.0, 32.0, true, glyph, false,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .overflow_hidden()
                                    .child(
                                        playset_typography_label(
                                            ellipsize(&name, 34),
                                            table_size,
                                            &font,
                                            theme::TEXT(),
                                            true,
                                        )
                                        .id(("playset-two-name", index)),
                                    )
                                    .child(
                                        playset_typography_label(
                                            ellipsize(&meta, 46),
                                            helper_size,
                                            &font,
                                            theme::MUTED(),
                                            false,
                                        )
                                        .id(("playset-two-meta", index)),
                                    ),
                            )
                            .child(
                                playset_kit_button(
                                    ("playset-two-add", index),
                                    pick(lang, "添加", "Add"),
                                    PlaysetButtonTone::Secondary,
                                )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let id = ps_id.clone();
                                        let mod_id = mod_id.clone();
                                        this.apply_playset_op(
                                            cx,
                                            move |service, _, _| {
                                                service.add_mod(&id, &mod_id)?;
                                                Ok(String::new())
                                            },
                                            "已添加到播放集",
                                            "Added to playset",
                                        );
                                        cx.notify();
                                    })),
                            )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&scroll)
        .w_full()
        .flex_1()
        .min_h_0()
        .into_any_element()
    }

    fn playset_order_list(
        &self,
        list_id: &'static str,
        set: &PlaySet,
        rows: Vec<(PlaySetMod, Option<ModEntry>)>,
        translations: std::collections::HashMap<String, String>,
        scroll: UniformListScrollHandle,
        two_column: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let count = rows.len();
        if count == 0 {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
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
                                        .child(Icon::new(IconName::Inbox)),
                                )
                                .title(EmptyTitle::new().child(pick(
                                    lang,
                                    "此播放集还没有 Mod",
                                    "This playset has no mods yet",
                                )))
                                .description(EmptyDescription::new().child(
                                    playset_empty_hint(two_column, lang),
                                )),
                        ),
                )
                .into_any_element();
        }
        let workshop_thumbnails = self
            .active_game()
            .and_then(|game| game.app_id)
            .map(|app_id| mod_library::load_cached_workshop_thumbnails(&self.data_root, app_id))
            .unwrap_or_default();
        let set_id = set.id.clone();
        let game_id = set.game_id.clone();
        let total_count = set.mods.len();
        let filtered = !self.playset_search_query.trim().is_empty();
        let drag_hover = self.playset_page.drag_hover_target;
        let order_edit_mod_id = self.playset_page.order_edit_mod_id.clone();
        let order_edit_input = self.playset_page.order_edit_input.clone();
        let font = typography.font_family.clone();
        let mono = typography.mono_family.clone();
        let table_size = typography.table();
        let helper_size = typography.helper();
        let paradox_names = self.playset_page.paradox_names.clone();
        uniform_list(
            list_id,
            count,
            cx.processor(move |_this, range: Range<usize>, _window, cx| {
                range
                    .filter_map(|index| {
                        rows.get(index)
                            .map(|(item, entry)| (index, item.clone(), entry.clone()))
                    })
                    .map(|(index, item, entry)| {
                        let entry_ref = entry.as_ref();
                        let name = cached_paradox_name(entry_ref, &item.mod_id, &paradox_names)
                            .map(str::to_owned)
                            .unwrap_or_else(|| row_display_name(entry_ref, &item.mod_id, &translations, lang));
                        let supported = row_supported_version(entry_ref, lang);
                        let size = row_size(entry_ref);
                        let source = entry_ref
                            .map(|entry| source_label_for(entry.source, &entry.id, lang))
                            .unwrap_or_else(|| {
                                if pdx_source_id(&item.mod_id).is_some() {
                                    "Paradox Mods"
                                } else {
                                    pick(lang, "缺失", "Missing")
                                }
                            });
                        let missing = entry_ref.is_none_or(crate::mods::content_missing);
                        let source_tone = if missing {
                            BadgeTone::Gold
                        } else if entry_ref.is_some_and(|entry| {
                            entry.source == ModSource::Workshop && pdx_source_id(&entry.id).is_none()
                        }) {
                            BadgeTone::Blue
                        } else {
                            BadgeTone::Neutral
                        };
                        let ps_id = set_id.clone();
                        let _mod_id_toggle = item.mod_id.clone();
                        let _mod_id_up = item.mod_id.clone();
                        let _mod_id_down = item.mod_id.clone();
                        let mod_id_remove = item.mod_id.clone();
                        let mod_id_detail = item.mod_id.clone();
                        let cities = crate::mods::cities1::is_supported_id(&game_id);
                        let required = cities && entry_ref.is_some_and(cities_required);
                        let skipped = cities && !entry_ref.is_some_and(cities_plugin);
                        let row_enabled = required || (!skipped && item.enabled);
                        let show_state_label = skipped || required || missing || !row_enabled;
                        let state_label = if skipped {
                            pick(lang, "不写入", "Skipped")
                        } else if required {
                            pick(lang, "必需前置", "Required")
                        } else if missing {
                            pick(lang, "缺失", "Missing")
                        } else if row_enabled {
                            pick(lang, "已启用", "Enabled")
                        } else {
                            pick(lang, "已停用", "Disabled")
                        };
                        let cover = entry_ref.and_then(|entry| {
                            mod_library::mod_thumbnail_cache(entry, &game_id, &workshop_thumbnails)
                        });
                        let cover_glyph = entry_ref
                            .map(|entry| mod_library::mod_source_glyph(entry.source))
                            .unwrap_or("\u{e783}");
                        let tooltip_name = name.clone();
                        let ps_id_row = ps_id.clone();
                        let set_id_up = set_id.clone();
                        let set_id_down = set_id.clone();
                        let set_id_remove = set_id.clone();
                        let set_id_toggle = set_id.clone();
                        let set_id_detail = set_id.clone();
                        let set_id_sheet = set_id.clone();
                        let set_id_drag_move = set_id.clone();
                        let mod_id_row_drag = item.mod_id.clone();
                        let _mod_id_row_drop = item.mod_id.clone();
                        let mod_id_toggle_row = item.mod_id.clone();
                        let mod_id_up_row = item.mod_id.clone();
                        let mod_id_down_row = item.mod_id.clone();
                        let mod_id_remove_row = item.mod_id.clone();
                        let actual_pos = item.position;
                        let row_key = stable_row_key(&item.mod_id);
                        let can_reorder = !cities && !filtered;
                        let hover_before = drag_hover == Some((actual_pos, false));
                        let hover_after = drag_hover == Some((actual_pos, true));
                        let row = div()
                            .id(("playset-mod-row", row_key))
                            .w_full()
                            .min_h(px(PLAYSET_ROW_HEIGHT))
                            .flex()
                            .flex_col()
                            .border_b_1()
                            .border_color(gpui::rgb(theme::BORDER_SOFT()))
                            .when(hover_before, |this| {
                                this.border_t_2().border_color(gpui::rgb(theme::ACCENT()))
                            })
                            .when(hover_after, |this| {
                                this.border_b_2().border_color(gpui::rgb(theme::ACCENT()))
                            })
                            .when(row_enabled, |this| this.bg(gpui::rgb(theme::SURFACE())))
                            .when(!row_enabled, |this| this.bg(gpui::rgb(theme::BG())))
                            .child(
                                div()
                                    .id(("playset-row-drag", row_key))
                                    .w_full()
                                    .h(px(PLAYSET_ROW_HEIGHT))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .px_3()
                                    .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
                                    .when(can_reorder, |row| row
                                    .drag_over::<PlaySetModDrag>(move |style, drag, _, _| {
                                        if drag.set_id == ps_id_row {
                                            style.bg(gpui::rgb(theme::SURFACE_HI()))
                                        } else {
                                            style
                                        }
                                    })
                                    .on_drag_move(cx.listener(
                                        move |this, event: &DragMoveEvent<PlaySetModDrag>, _, cx| {
                                            if event.drag(cx).set_id != set_id_drag_move {
                                                return;
                                            }
                                            let bounds = event.bounds;
                                            if !bounds.contains(&event.event.position) {
                                                return;
                                            }
                                            let insert_after =
                                                event.event.position.y >= bounds.center().y;
                                            let next = Some((actual_pos, insert_after));
                                            if this.playset_page.drag_hover_target != next {
                                                this.playset_page.drag_hover_target = next;
                                                cx.notify();
                                            }
                                        },
                                    ))
                                    .on_drop(cx.listener(
                                        move |this, drag: &PlaySetModDrag, _, cx| {
                                            if drag.set_id != set_id_detail {
                                                return;
                                            }
                                            let insert_after = this
                                                .playset_page
                                                .drag_hover_target
                                                .filter(|(pos, _)| *pos == actual_pos)
                                                .map(|(_, after)| after)
                                                .unwrap_or(false);
                                            let source_pos = this
                                                .playsets
                                                .iter()
                                                .find(|set| set.id == drag.set_id)
                                                .and_then(|set| {
                                                    set.mods.iter().position(|item| {
                                                        item.mod_id
                                                            .eq_ignore_ascii_case(&drag.mod_id)
                                                    })
                                                })
                                                .unwrap_or(actual_pos);
                                            let target = compute_reorder_target(
                                                source_pos,
                                                actual_pos,
                                                insert_after,
                                                total_count,
                                            );
                                            this.reorder_playset_mod_optimistic(
                                                drag.set_id.clone(),
                                                drag.mod_id.clone(),
                                                target,
                                                cx,
                                            );
                                        },
                                    ))
                                    .child(
                                        div()
                                            .id(("playset-row-handle", row_key))
                                            .w(px(20.0))
                                            .h(px(32.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_sm()
                                            .cursor_grab()
                                            .text_color(gpui::rgb(theme::MUTED()))
                                            .hover(|style| {
                                                style
                                                    .bg(gpui::rgb(theme::SURFACE_ACTIVE()))
                                                    .text_color(gpui::rgb(theme::TEXT()))
                                            })
                                            .on_drag(
                                                PlaySetModDrag {
                                                    set_id: ps_id.clone(),
                                                    mod_id: mod_id_row_drag,
                                                    label: name.clone(),
                                                },
                                                |drag: &PlaySetModDrag, position, _, cx| {
                                                    cx.new(|_| PlaysetDragGhost {
                                                        label: drag.label.clone(),
                                                        position,
                                                    })
                                                },
                                            )
                                            .child(IconName::EllipsisVertical),
                                    )
                                    )
                                    .child(if can_reorder && order_edit_mod_id.as_deref() == Some(item.mod_id.as_str()) {
                                        match order_edit_input.as_ref() {
                                            Some(input) => div()
                                                .w(px(44.0))
                                                .flex_shrink_0()
                                                .child(
                                                    Input::new(input)
                                                        .w_full()
                                                        .h(px(24.0)),
                                                )
                                                .into_any_element(),
                                            None => playset_typography_label(
                                                format!("{:02}", actual_pos + 1),
                                                helper_size,
                                                &mono,
                                                theme::MUTED(),
                                                false,
                                            )
                                            .id(("playset-row-idx", row_key))
                                            .into_any_element(),
                                        }
                                    } else if can_reorder {
                                        let mod_id_edit = item.mod_id.clone();
                                        div()
                                            .id(("playset-row-idx-btn", row_key))
                                            .min_w(px(28.0))
                                            .h(px(24.0))
                                            .px_1()
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_sm()
                                            .cursor_text()
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(pick(
                                                    lang,
                                                    "点击直接输入序号（回车跳转）",
                                                    "Click to type position (Enter to move)",
                                                ))
                                                .build(window, cx)
                                            })
                                            .hover(|style| {
                                                style
                                                    .bg(gpui::rgb(theme::SURFACE_ACTIVE()))
                                                    .text_color(gpui::rgb(theme::TEXT()))
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.begin_playset_order_edit(
                                                    mod_id_edit.clone(),
                                                    actual_pos,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(playset_typography_label(
                                                format!("{:02}", actual_pos + 1),
                                                helper_size,
                                                &mono,
                                                theme::MUTED(),
                                                false,
                                            ))
                                            .into_any_element()
                                    } else {
                                        playset_typography_label(
                                            format!("{:02}", actual_pos + 1),
                                            helper_size,
                                            &mono,
                                            theme::MUTED(),
                                            false,
                                        )
                                        .id(("playset-row-idx", row_key))
                                        .into_any_element()
                                    })
                                    .child(mod_library::mod_thumbnail(
                                        cover,
                                        36.0,
                                        36.0,
                                        true,
                                        cover_glyph,
                                        false,
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .overflow_hidden()
                                                            .id(("playset-mod-name", index))
                                                            .tooltip(move |window, cx| {
                                                                Tooltip::new(tooltip_name.clone())
                                                                    .build(window, cx)
                                                            })
                                                            .child(
                                                                playset_typography_label(
                                                                    ellipsize(&name, 96),
                                                                    table_size,
                                                                    &font,
                                                                    if missing {
                                                                        theme::GOLD()
                                                                    } else {
                                                                        theme::TEXT()
                                                                    },
                                                                    true,
                                                                )
                                                                .id(("playset-row-name", index)),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        playset_typography_label(
                                                            if cities {
                                                                entry_ref.map(|entry| cities_meta(entry, lang)).unwrap_or_else(|| item.mod_id.clone())
                                                            } else {
                                                                format!("{} {} · {}", pick(lang, "支持", "for"), ellipsize(&supported, 16), size)
                                                            },
                                                            helper_size,
                                                            &font,
                                                            theme::MUTED(),
                                                            false,
                                                        )
                                                        .id(("playset-row-meta", index)),
                                                    )
                                                    .when(show_state_label, |this| {
                                                        this.child(
                                                            playset_typography_label(
                                                                if missing {
                                                                    pdx_source_id(&item.mod_id)
                                                                        .and_then(|id| _this.paradox_mod_download_label(&game_id, id))
                                                                        .unwrap_or(state_label)
                                                                } else { state_label },
                                                                helper_size,
                                                                &font,
                                                                if missing {
                                                                    theme::GOLD()
                                                                } else if required {
                                                                    theme::ACCENT()
                                                                } else {
                                                                    theme::MUTED()
                                                                },
                                                                false,
                                                            )
                                                            .id(("playset-row-state", index)),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .child(
                                        match source_tone {
                                            BadgeTone::Green => Tag::success(),
                                            BadgeTone::Gold => Tag::warning(),
                                            BadgeTone::Red => Tag::danger(),
                                            BadgeTone::Blue => Tag::info(),
                                            BadgeTone::Accent => Tag::primary(),
                                            BadgeTone::Neutral | BadgeTone::Purple => Tag::secondary(),
                                        }
                                        .small()
                                        .flex_shrink_0()
                                        .child(source),
                                    )
                                    .child(
                                        KitSwitch::new(("playset-mod-switch", row_key))
                                            .checked(row_enabled)
                                            .disabled(required || skipped)
                                            .with_size(KitSize::Small)
                                            .accessibility_label(format!("{name}: {state_label}"))
                                            .tooltip(if required || skipped { state_label } else if row_enabled {
                                                pick(lang, "停用", "Disable")
                                            } else {
                                                pick(lang, "启用", "Enable")
                                            })
                                            .on_change(cx.listener(
                                                move |this, requested: &bool, _, cx| {
                                                    cx.stop_propagation();
                                                    let set_id = set_id_toggle.clone();
                                                    let mod_id = mod_id_toggle_row.clone();
                                                    let enabled = *requested;
                                                    this.apply_playset_op(
                                                        cx,
                                                        move |service, _, _| {
                                                            service.set_mod_enabled(
                                                                &set_id, &mod_id, enabled,
                                                            )?;
                                                            Ok(String::new())
                                                        },
                                                        "播放集启用状态已更新",
                                                        "Playset toggle saved",
                                                    );
                                                    cx.notify();
                                                },
                                            )),
                                    )
                                    .when(!cities, |row| row
                                    .child(
                                        playset_icon_button(
                                            ("playset-mod-up", row_key),
                                            IconName::ArrowUp,
                                            pick(lang, "上移（Shift 置顶）", "Move up (Shift: top)"),
                                            PlaysetButtonTone::Ghost,
                                        )
                                            .disabled(filtered || actual_pos == 0)
                                            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                                cx.stop_propagation();
                                                let target = if event.modifiers().shift {
                                                    0
                                                } else {
                                                    actual_pos.saturating_sub(1)
                                                };
                                                this.reorder_playset_mod_optimistic(
                                                    set_id_up.clone(),
                                                    mod_id_up_row.clone(),
                                                    target,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        playset_icon_button(
                                            ("playset-mod-down", row_key),
                                            IconName::ArrowDown,
                                            pick(lang, "下移（Shift 置底）", "Move down (Shift: bottom)"),
                                            PlaysetButtonTone::Ghost,
                                        )
                                            .disabled(filtered || actual_pos + 1 >= total_count)
                                            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                                cx.stop_propagation();
                                                let max_pos = total_count.saturating_sub(1);
                                                let target = if event.modifiers().shift {
                                                    max_pos
                                                } else {
                                                    (actual_pos + 1).min(max_pos)
                                                };
                                                this.reorder_playset_mod_optimistic(
                                                    set_id_down.clone(),
                                                    mod_id_down_row.clone(),
                                                    target,
                                                    cx,
                                                );
                                            })),
                                    )
                                    )
                                    .child(
                                        playset_icon_button(
                                            ("playset-mod-remove", row_key),
                                            IconName::Delete,
                                            pick(lang, "从播放集移除", "Remove from playset"),
                                            PlaysetButtonTone::Ghost,
                                        )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                let set_id = set_id_remove.clone();
                                                let mod_id = mod_id_remove_row.clone();
                                                this.apply_playset_op(
                                                    cx,
                                                    move |service, _, _| {
                                                        service.remove_mod(&set_id, &mod_id)?;
                                                        Ok(String::new())
                                                    },
                                                    "已从播放集移除",
                                                    "Removed from playset",
                                                );
                                                if this.playset_page.row_detail.as_deref()
                                                    == Some(mod_id_remove.as_str())
                                                {
                                                    this.playset_page.row_detail = None;
                                                    window.close_sheet(cx);
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        playset_icon_button(
                                            ("playset-mod-details", row_key),
                                            IconName::Info,
                                            pick(lang, "详情", "Details"),
                                            PlaysetButtonTone::Ghost,
                                        )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.open_playset_detail_sheet(
                                                    set_id_sheet.clone(),
                                                    mod_id_detail.clone(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            );
                        let _ = (entry_ref, supported, size, source);
                        row
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&scroll)
        .w_full()
        .flex_1()
        .min_h_0()
        .into_any_element()
    }

    fn playset_add_mods_view(
        &mut self,
        set: Option<&PlaySet>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let translations = mod_library::translated_mod_names();
        self.ensure_playsets_translated(cx);
        let Some(_set) = set else {
            return Empty::new()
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
                        .title(EmptyTitle::new().child(pick(
                            lang,
                            "先选择一个播放集",
                            "Choose a playset first",
                        )))
                        .description(EmptyDescription::new().child(pick(
                            lang,
                            "添加模组需要当前播放集。",
                            "Adding mods requires a selected playset.",
                        ))),
                )
                .into_any_element();
        };
        self.playset_interaction
            .set_picker_query(self.playset_candidate_query.clone());
        let game_version = self
            .active_game()
            .map(|game| game.version)
            .unwrap_or_default();
        let active_filter = self.playset_page.candidate_filter;
        let picker_rows: Vec<CandidateRow> = self
            .playset_interaction
            .picker_rows()
            .into_iter()
            .filter(|row| {
                self.mods
                    .get(row.local_index)
                    .is_some_and(|entry| {
                        active_filter.matches_entry(entry, &game_version, row.checked)
                    })
            })
            .collect();
        let pending_count = self.playset_interaction.picker_selected_count();
        let dependency_hints = self.playset_interaction.picker_dependency_hints();
        let scroll = self.playset_page.add_scroll.clone();
        let game_id = self.active_game().map(|game| game.id).unwrap_or_default();
        let thumbnails = self
            .active_game()
            .and_then(|game| game.app_id)
            .map(|app_id| mod_library::load_cached_workshop_thumbnails(&self.data_root, app_id))
            .unwrap_or_default();
        let visuals: Vec<PickerVisual> = picker_rows
            .into_iter()
            .map(|row| {
                let entry = self.mods.get(row.local_index);
                PickerVisual {
                    name: translations
                        .get(&row.name)
                        .map(|translated| format!("{} · {}", row.name, translated))
                        .unwrap_or_else(|| row.name.clone()),
                    meta: if crate::mods::cities1::is_supported_id(&game_id) {
                        entry.map(|entry| cities_meta(entry, lang)).unwrap_or_default()
                    } else { format!(
                        "{} · v{} · {} {} · {}",
                        source_label_for(row.source, &row.mod_id, lang),
                        if row.version.trim().is_empty() {
                            "…"
                        } else {
                            row.version.trim()
                        },
                        pick(lang, "支持", "for"),
                        if row.supported_version.trim().is_empty() {
                            "…"
                        } else {
                            row.supported_version.trim()
                        },
                        entry
                            .map(|entry| row_size(Some(entry)))
                            .unwrap_or_else(|| "—".to_string())
                    ) },
                    cover: entry.and_then(|entry| {
                        mod_library::mod_thumbnail_cache(entry, &game_id, &thumbnails)
                    }),
                    glyph: entry
                        .map(|entry| mod_library::mod_source_glyph(entry.source))
                        .unwrap_or("\u{e783}"),
                    row,
                }
            })
            .collect();
        let available_count = visuals.len();
        let list: AnyElement = if visuals.is_empty() {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .child(muted(pick(
                    lang,
                    "没有匹配的可添加 Mod",
                    "No matching candidate mods",
                )))
                .into_any_element()
        } else {
            let count = visuals.len();
            let rows = visuals;
            let font = typography.font_family.clone();
            let table_size = typography.table();
            let helper_size = typography.helper();
            let _game_id = self.active_game().map(|game| game.id).unwrap_or_default();
            let _thumbnails = self
                .active_game()
                .and_then(|game| game.app_id)
                .map(|app_id| {
                    mod_library::load_cached_workshop_thumbnails(&self.data_root, app_id)
                })
                .unwrap_or_default();
            uniform_list(
                "playset-add-list",
                count,
                cx.processor(move |_this, range: Range<usize>, _window, cx| {
                    range
                        .filter_map(|index| rows.get(index).map(|visual| (index, visual)))
                        .map(|(index, visual)| {
                            let mod_id = visual.row.mod_id.clone();
                            let staged = visual.row.checked;
                            let name = visual.name.clone();
                            let meta = visual.meta.clone();
                            let cover = visual.cover.clone();
                            let glyph = visual.glyph;
                            div()
                                .id(("playset-add-row", index))
                                .w_full()
                                .h(px(PLAYSET_ROW_HEIGHT))
                                .flex()
                                .items_center()
                                .gap_3()
                                .px_3()
                                .border_b_1()
                                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                                .when(staged, |this| this.bg(gpui::rgb(theme::SELECTED())))
                                .child(mod_library::mod_thumbnail(
                                    cover, 36.0, 36.0, true, glyph, false,
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .overflow_hidden()
                                        .child(
                                            playset_typography_label(
                                                ellipsize(&name, 56),
                                                table_size,
                                                &font,
                                                theme::TEXT(),
                                                true,
                                            )
                                            .id(("playset-add-name", index)),
                                        )
                                        .child(
                                            playset_typography_label(
                                                ellipsize(&meta, 72),
                                                helper_size,
                                                &font,
                                                theme::MUTED(),
                                                false,
                                            )
                                            .id(("playset-add-meta", index)),
                                        ),
                                )
                                .child(
                                    KitCheckbox::new(("playset-add-check", index))
                                        .checked(staged)
                                        .label(if staged {
                                            pick(lang, "已选择", "Selected")
                                        } else {
                                            pick(lang, "选择", "Select")
                                        })
                                        .on_change(cx.listener(
                                            move |this, checked: &bool, _, cx| {
                                                let _ = this
                                                    .playset_interaction
                                                    .set_picker_checked(&mod_id, *checked);
                                                cx.notify();
                                            },
                                        )),
                                )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&scroll)
            .w_full()
            .flex_1()
            .min_h_0()
            .into_any_element()
        };
        let footer = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div().flex_1().min_w_0().child(playset_typography_label(
                    format!(
                        "{} {} · {} {}",
                        pick(lang, "已选择", "Selected"),
                        pending_count,
                        pick(lang, "可选", "available"),
                        available_count
                    ),
                    typography.helper(),
                    &typography.font_family,
                    theme::MUTED(),
                    false,
                )),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .child(playset_text_button(
                        "playset-add-cancel",
                        pick(lang, "取消", "Cancel"),
                        pick(lang, "取消", "Cancel"),
                        PlaysetButtonTone::Ghost,
                        cx.listener(|this, _, window, cx| this.playset_leave_subpage(window, cx)),
                    ))
                    .child(if pending_count == 0 {
                        playset_kit_button(
                            "playset-add-confirm",
                            pick(lang, "确认添加", "Confirm"),
                            PlaysetButtonTone::Primary,
                        )
                        .disabled(true)
                        .into_any_element()
                    } else {
                        playset_text_button(
                            "playset-add-confirm",
                            format!("{} ({})", pick(lang, "确认添加", "Confirm"), pending_count),
                            pick(lang, "确认添加", "Confirm"),
                            PlaysetButtonTone::Primary,
                            cx.listener(|this, _, window, cx| {
                                this.confirm_add_mods_subpage(window, cx);
                            }),
                        )
                    }),
            );
        let add_filters = [
            CandidateFilter::All,
            CandidateFilter::Local,
            CandidateFilter::Workshop,
            CandidateFilter::Compatible,
            CandidateFilter::Selected,
        ];
        let mut filter_group = segmented_group("playset-add-filter");
        for opt in add_filters {
            let label = if opt == CandidateFilter::Selected && pending_count > 0 {
                format!("{} ({})", opt.label(lang), pending_count)
            } else {
                opt.label(lang).to_string()
            };
            filter_group = filter_group.child(
                segment_item(format!("playset-add-filter-{}", opt.key()), active_filter == opt)
                    .label(label),
            );
        }
        let filter_group = filter_group.on_click(cx.listener(
            move |this, checked: &Vec<bool>, _, cx| {
                if let Some(index) = checked.iter().position(|on| *on) {
                    if let Some(opt) = add_filters.get(index).copied() {
                        this.playset_page.candidate_filter = opt;
                        this.playset_page
                            .add_scroll
                            .scroll_to_item(0, ScrollStrategy::Top);
                        cx.notify();
                    }
                }
            },
        ));
        let filter_bar = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(filter_group)
            .when(active_filter != CandidateFilter::All, |bar| {
                bar.child(playset_text_button(
                    "playset-add-filter-reset",
                    pick(lang, "清除筛选", "Clear filter"),
                    pick(lang, "清除筛选", "Clear filter"),
                    PlaysetButtonTone::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.playset_page.candidate_filter = CandidateFilter::All;
                        cx.notify();
                    }),
                ))
            });
        card()
            .w_full()
            .flex_1()
            .h_full()
            .min_h_0()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(playset_typography_label(
                        pick(
                            lang,
                            "勾选要加入当前播放集的模组，再确认添加。",
                            "Select mods to add to this playset, then confirm.",
                        ),
                        typography.helper(),
                        &typography.font_family,
                        theme::MUTED(),
                        false,
                    ))
                    .when(!dependency_hints.is_empty(), |this| {
                        this.child(playset_typography_label(
                            format!(
                                "{} {}",
                                pick(lang, "依赖提示：", "Dependency hints:"),
                                dependency_hints.len()
                            ),
                            typography.helper(),
                            &typography.font_family,
                            theme::GOLD(),
                            false,
                        ))
                    }),
            )
            .child(filter_bar)
            .child(list)
            .child(footer)
            .into_any_element()
    }

    fn playset_history_view(
        &self,
        set: Option<&PlaySet>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let Some(set) = set else {
            return Empty::new()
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
                        .title(EmptyTitle::new().child(pick(
                            lang,
                            "没有播放集历史",
                            "No playset history",
                        )))
                        .description(EmptyDescription::new().child(pick(
                            lang,
                            "先选择一个播放集。",
                            "Choose a playset first.",
                        ))),
                )
                .into_any_element();
        };
        let entries: Vec<&crate::store::PlaySetHistoryEntry> = self
            .playset_page
            .history
            .iter()
            .filter(|entry| entry.playset_id.as_deref() == Some(set.id.as_str()))
            .collect();
        let mut list = div()
            .id("playset-history-list")
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap_1();
        if let Some(error) = &self.playset_page.history_error {
            list = list.child(Alert::error("playsets-history-error", error.clone()).w_full());
        }
        if self.playset_page.history_loading {
            list = list.child(muted(pick(lang, "正在读取历史…", "Loading history…")));
        } else if entries.is_empty() {
            list = list.child(muted(pick(
                lang,
                "这个播放集还没有可显示的操作记录。",
                "No recorded actions for this playset yet.",
            )));
        }
        for (index, entry) in entries.into_iter().enumerate() {
            let action = history_action_label(&entry.action, lang);
            let detail = entry
                .detail
                .clone()
                .filter(|detail| !detail.trim().is_empty())
                .unwrap_or_default();
            list = list.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(gpui::rgb(theme::SURFACE()))
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(
                        playset_typography_label(
                            action,
                            typography.table(),
                            &typography.font_family,
                            theme::TEXT(),
                            true,
                        )
                        .id(("playset-history-action", index)),
                    )
                    .child(
                        playset_typography_label(
                            ellipsize(&detail, 64),
                            typography.helper(),
                            &typography.font_family,
                            theme::MUTED(),
                            false,
                        )
                        .id(("playset-history-detail", index)),
                    ),
            );
        }
        card()
            .w_full()
            .flex_1()
            .h_full()
            .min_h_0()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(list)
            .child(
                div().w_full().flex().flex_shrink_0().justify_end().child(playset_text_button(
                    "playset-history-back",
                    pick(lang, "返回", "Back"),
                    pick(lang, "返回", "Back"),
                    PlaysetButtonTone::Secondary,
                    cx.listener(|this, _, window, cx| this.playset_leave_subpage(window, cx)),
                )),
            )
            .into_any_element()
    }
}

struct PickerVisual {
    row: CandidateRow,
    name: String,
    meta: String,
    cover: Option<PathBuf>,
    glyph: &'static str,
}

fn displaymod_name(
    entry: &ModEntry,
    translations: &std::collections::HashMap<String, String>,
    lang: Lang,
) -> String {
    row_display_name(Some(entry), &entry.id, translations, lang)
}


fn row_display_name(
    entry: Option<&ModEntry>,
    fallback_id: &str,
    translations: &std::collections::HashMap<String, String>,
    lang: Lang,
) -> String {
    let name = safe_row_name(entry, fallback_id, lang);
    if let Some(entry) = entry {
        if let Some(translated) = translations.get(&entry.name) {
            if lang == Lang::Zh
                && !translated.trim().is_empty()
                && !translated.eq_ignore_ascii_case(&name)
            {
                return format!("{} · {}", name, translated);
            }
        }
    }
    name
}

fn history_action_label(action: &str, lang: Lang) -> String {
    match action {
        "create" => pick(lang, "创建播放集", "Created playset").to_string(),
        "rename" => pick(lang, "重命名播放集", "Renamed playset").to_string(),
        "delete" => pick(lang, "删除播放集", "Deleted playset").to_string(),
        "activate" => pick(lang, "激活播放集", "Activated playset").to_string(),
        "import" => pick(lang, "导入播放集", "Imported playset").to_string(),
        "add" | "add_mod" => pick(lang, "添加 Mod", "Added mod").to_string(),
        "remove" | "remove_mod" => pick(lang, "移除 Mod", "Removed mod").to_string(),
        "enable" | "disable" | "toggle" => {
            pick(lang, "更改启用状态", "Changed enabled state").to_string()
        }
        "reorder" | "move" => pick(lang, "调整加载顺序", "Reordered mods").to_string(),
        "sort" => pick(lang, "自动排序", "Auto-sorted mods").to_string(),
        other => other.replace('_', " "),
    }
}
