use super::super::super::*;
use super::super::state::*;
use super::super::state::Scope;
use super::render_shared::*;
use crate::ui::motion::{self, MotionResolution, MotionSlot};
use crate::ui::theme;
use std::ops::Range;
use std::sync::atomic::Ordering;
use gpui_kit::component::input::Input;
use crate::workshop::{self, WorkshopSort};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::component::button::{Button, ButtonVariants as _, Toggle, ToggleGroup};
use gpui_kit::component::spinner::Spinner;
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
                            "此游戏没有 Steam 创意工坊",
                            "Steam Workshop unavailable",
                        ),
                        game.display_name,
                        Some(
                            Button::new("workshop-open-library")
                                .secondary()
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
        let browse_run = self.workshop_ui.browse_motion.advance(browse_key, 1.0);
        let sort_present =
            self.workshop_ui.sort_open || self.workshop_ui.sort_motion.painted() > 0.01;
        let sort_run = self.workshop_ui.sort_motion.advance(
            MotionSlot::key("workshop-sort-panel", self.workshop_ui.sort_open),
            if self.workshop_ui.sort_open { 1.0 } else { 0.0 },
        );
        let filter_present =
            self.workshop_ui.filters_open || self.workshop_ui.filter_motion.painted() > 0.01;
        let filter_run = self.workshop_ui.filter_motion.advance(
            MotionSlot::key("workshop-filter-panel-motion", self.workshop_ui.filters_open),
            if self.workshop_ui.filters_open { 1.0 } else { 0.0 },
        );
        let ui = &self.workshop_ui;
        let page = ui.request.as_ref().map_or(1, |request| request.page);
        let sort = ui.sort;
        let scope = ui.scope;
        let view_mode = ui.view_mode;
        let days = ui.days;
        let search_empty = ui.search.read(cx).value().is_empty();
        let filters_open = ui.filters_open;
        let filter_loading = ui.filter_loading;
        let filter_error = ui.filter_error.clone();
        let filter_groups = ui.filter_groups.clone().unwrap_or_default();
        let selected_tags = ui.selected_tags.clone();
        let total_pages = ui.result.as_ref().map_or(1, |result| result.total_pages);
        let warning = ui.error.as_ref().or_else(|| {
            ui.result
                .as_ref()
                .and_then(|result| result.warning.as_ref())
        });
        // The filter row and the pagination row are fixed height; the
        // gallery takes whatever is left. The page title lives in the
        // window bar, so no heading row is reserved here.
        let toolbar_height = if viewport.width < px(1050.0) {
            167.0
        } else {
            131.0
        };
        let extra_height = if warning.is_some() { 30.0 } else { 0.0 };
        let gallery_height = (viewport.height - px(toolbar_height + extra_height)).max(px(176.0));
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
                let row_count = (f32::from(gallery_height) / row_height)
                    .ceil()
                    .clamp(1.0, 4.0) as usize;
                let reduced_motion = self.prefs.reduced_motion;
                div()
                    .h(gallery_height)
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
                    .h(gallery_height)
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
                        .when(ui.error.is_some(), |column| {
                            column.child(
                                Button::new("workshop-empty-retry")
                                    .secondary()
                                    .tab_stop(true)
                                    .h(px(workshop_control_height()))
                                    .label(pick(lang, "重试", "Retry"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.load_workshop_page(1, false, true, cx)
                                    })),
                            )
                        })
                        .into_any_element()
                    )
                    .into_any_element()
            }
        } else if view_mode == ViewMode::List {
            let row_height = 80.0;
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
                            workshop_list_row(item, image, backdrop, loading, state, scope, lang, cx)
                        }))
                    }).collect::<Vec<_>>()
                }),
            )
            .h(gallery_height)
            .w_full()
            .track_scroll(&ui.scroll)
            .into_any_element()
        } else {
            let typography = theme::typography();
            let row_height = cover_height + gallery_text_height(&typography) + GALLERY_GAP;
            let row_count = ui.rows.len().div_ceil(columns);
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
                                            workshop_tile(
                                                item,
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
            .h(gallery_height)
            .w_full()
            .track_scroll(&ui.scroll)
            .into_any_element()
        };
        let gallery = browse_run.animate(
            motion::MotionSpec::preset(motion::MotionPreset::Quick),
            motion_resolution,
            gallery,
            |gallery, value| div().opacity(value).child(gallery).into_any_element(),
        );

        let scopes = [
            Scope::Mods,
            Scope::Collections,
            Scope::Installed,
        ];
        let scope_buttons = ToggleGroup::new("workshop-scope")
            .single()
            .segmented()
            .children(scopes.iter().enumerate().map(|(index, option)| {
                Toggle::new(format!("workshop-scope-{index}"))
                    .label(scope_label(*option, lang))
                    .checked(*option == scope)
            }))
            .on_click(cx.listener(move |this, states: &Vec<bool>, _, cx| {
                let Some(index) = states.iter().position(|checked| *checked) else {
                    // A single ToggleGroup can clear its selection; the page
                    // keeps the current scope, so repaint the derived state.
                    cx.notify();
                    return;
                };
                let Some(option) = scopes.get(index).copied() else {
                    return;
                };
                this.workshop_ui.scope = option;
                this.load_workshop_page(1, false, false, cx);
            }));
        let view_buttons = ToggleGroup::new("workshop-view-mode")
            .single()
            .segmented()
            .children([
                Toggle::new("workshop-view-grid").label(pick(lang, "网格", "Grid")).checked(view_mode == ViewMode::Grid),
                Toggle::new("workshop-view-compact").label(pick(lang, "紧凑", "Compact")).checked(view_mode == ViewMode::Compact),
                Toggle::new("workshop-view-list").label(pick(lang, "列表", "List")).checked(view_mode == ViewMode::List),
            ])
            .on_click(cx.listener(|this, states: &Vec<bool>, _, cx| {
                let Some(index) = states.iter().position(|checked| *checked) else {
                    cx.notify();
                    return;
                };
                this.workshop_ui.view_mode = match index {
                    1 => ViewMode::Compact,
                    2 => ViewMode::List,
                    _ => ViewMode::Grid,
                };
                this.save_workshop_preferences(cx);
                cx.notify();
            }));
        let time_buttons = ToggleGroup::new("workshop-time-window")
            .single()
            .segmented()
            .children([
                Toggle::new("workshop-days-all").label(pick(lang, "不限时间", "Any time")).checked(days.is_none()),
                Toggle::new("workshop-days-7").label(pick(lang, "7 天", "7 days")).checked(days == Some(7)),
                Toggle::new("workshop-days-30").label(pick(lang, "30 天", "30 days")).checked(days == Some(30)),
                Toggle::new("workshop-days-90").label(pick(lang, "90 天", "90 days")).checked(days == Some(90)),
            ])
            .on_click(cx.listener(|this, states: &Vec<bool>, _, cx| {
                let Some(index) = states.iter().position(|checked| *checked) else {
                    cx.notify();
                    return;
                };
                this.workshop_ui.days = match index {
                    1 => Some(7),
                    2 => Some(30),
                    3 => Some(90),
                    _ => None,
                };
                this.save_workshop_preferences(cx);
                this.load_workshop_page(1, false, true, cx);
            }));
        let search_tools = div()
            .flex_1()
            .min_w(px(290.0))
            .flex()
            .items_center()
            .gap_2()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&ui.search)
                        .aria_label(pick(lang, "搜索创意工坊", "Search Workshop"))
                        .prefix(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Icon::new(IconName::Search)
                                        .size(px(theme::typography().icon())),
                                )
                                .when(search_empty, |prefix| {
                                    prefix.child(styled_text(
                                        pick(lang, "搜索创意工坊", "Search Workshop"),
                                        TextKind::Tiny,
                                        theme::MUTED(),
                                        false,
                                    ))
                                }),
                        )
                        .w_full()
                        .h(px(workshop_control_height())),
                ),
            )
            .when(!search_empty, |row| {
                row.child(
                    Button::new("workshop-search-clear")
                        .ghost()
                        .tab_stop(true)
                        .h(px(workshop_control_height()))
                        .label(pick(lang, "清除", "Clear"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.workshop_ui
                                .search
                                .update(cx, |state, cx| state.set_value("", window, cx));
                            this.load_workshop_page(1, false, true, cx);
                        })),
                )
            })
            .child(
                div().w(px(if self.narrow { 85.0 } else { 116.0 })).child(
                    Input::new(&ui.tags)
                        .aria_label(pick(lang, "标签（逗号分隔）", "Tags, comma-separated"))
                        .prefix(styled_text(
                            pick(lang, "标签", "Tags"),
                            TextKind::Tiny,
                            theme::MUTED(),
                            false,
                        ))
                        .w_full()
                        .h(px(workshop_control_height())),
                ),
            )
            .child(
                Button::new("workshop-sort")
                    .outline()
                    .tab_stop(true)
                    .h(px(workshop_control_height()))
                    .label(sort_label(sort, lang))
                    .dropdown_caret(true)
                    .accessibility_label(pick(lang, "工坊排序", "Workshop sort"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.workshop_ui.sort_open = !this.workshop_ui.sort_open;
                        cx.notify();
                    })),
            );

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

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .py_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .pb_1()
                    .child(scope_buttons)
                    .child(view_buttons)
                    .child(search_tools)
                    .child(
                        Button::new("workshop-refresh")
                            .ghost()
                            .tab_stop(true)
                            .h(px(workshop_control_height()))
                            .tooltip(pick(lang, "重新加载", "Reload"))
                            .label(pick(lang, "刷新", "Refresh"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.load_workshop_page(page, false, true, cx)
                            })),
                    ),
            )
            .when(matches!(sort, WorkshopSort::Trending | WorkshopSort::TopRated), |this| {
                this.child(div().flex().items_center().gap_2().child(time_buttons))
            })
            .when(sort_present, |this| {
                // Copy the flag into the 'static animator instead of
                // borrowing the local resolution.
                let slides = motion_resolution == MotionResolution::Animate;
                this.child(sort_run.animate(
                    motion::MotionSpec::preset(motion::MotionPreset::Quick),
                    motion_resolution,
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .p_1()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(theme::BORDER_SOFT()))
                        .children(WorkshopSort::ALL.iter().enumerate().map(
                            |(index, option)| {
                                let value = *option;
                                Button::new(format!("workshop-sort-option-{index}"))
                                    .ghost()
                                    .tab_stop(true)
                                    .h(px(workshop_control_height()))
                                    .when(value == sort, |button| button.secondary())
                                    .label(sort_label(value, lang))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.workshop_ui.sort = value;
                                        this.workshop_ui.sort_open = false;
                                        this.load_workshop_page(1, false, true, cx);
                                    }))
                            },
                        )),
                    move |panel, value| {
                        let panel = panel.opacity(value);
                        if slides {
                            panel.relative().top(px(6.0 * (1.0 - value)))
                        } else {
                            panel
                        }
                    },
                ))
            })
            .when(scope == Scope::Installed, |this| {
                let installed = ui.installed_filter;
                let updates = ui.result.as_ref().map_or(0, |result| result.update_count);
                let unknown = ui
                    .result
                    .as_ref()
                    .map_or(0, |result| result.unknown_update_count);
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            ToggleGroup::new("workshop-installed-filter".to_string())
                                .single()
                                .segmented()
                                .children([
                                    Toggle::new("workshop-installed-all".to_string())
                                        .label(pick(lang, "全部", "All"))
                                        .checked(installed == InstalledFilter::All),
                                    Toggle::new("workshop-installed-updates".to_string())
                                        .label(format!(
                                            "{} ({updates})",
                                            pick(lang, "有更新", "Updates")
                                        ))
                                        .checked(installed == InstalledFilter::Updates),
                                    Toggle::new("workshop-installed-unknown".to_string())
                                        .label(format!(
                                            "{} ({unknown})",
                                            pick(lang, "状态未知", "Unknown")
                                        ))
                                        .checked(installed == InstalledFilter::Unknown),
                                ])
                                .on_click(cx.listener(
                                    |this, states: &Vec<bool>, _, cx| {
                                        let Some(index) =
                                            states.iter().position(|checked| *checked)
                                        else {
                                            return;
                                        };
                                        this.workshop_ui.installed_filter = match index {
                                            1 => InstalledFilter::Updates,
                                            2 => InstalledFilter::Unknown,
                                            _ => InstalledFilter::All,
                                        };
                                        this.load_workshop_page(1, false, true, cx);
                                    },
                                )),
                        )
                        .when(installed != InstalledFilter::All, |this| {
                            this.child(styled_text(
                                match installed {
                                    InstalledFilter::Updates => pick(
                                        lang,
                                        "来自 Steam 清单的更新记录",
                                        "From the Steam manifest",
                                    ),
                                    InstalledFilter::Unknown => pick(
                                        lang,
                                        "缺少远端更新时间，无法判断",
                                        "No remote timestamp; update state unknown",
                                    ),
                                    InstalledFilter::All => "",
                                },
                                TextKind::Tiny,
                                theme::MUTED(),
                                false,
                            ))
                        }),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("workshop-filter-toggle")
                            .ghost()
                            .tab_stop(true)
                            .h(px(workshop_control_height()))
                            .label(if filters_open {
                                pick(lang, "收起筛选", "Hide filters")
                            } else {
                                pick(lang, "筛选", "Filters")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.workshop_ui.filters_open = !this.workshop_ui.filters_open;
                                cx.notify();
                            })),
                    )
                    .children(selected_tags.iter().enumerate().map(|(index, tag)| {
                        let value = tag.clone();
                        Button::new(format!("workshop-selected-tag-{index}"))
                            .ghost()
                            .tab_stop(true)
                            .h(px(workshop_control_height()))
                            .label(format!("{tag} ×"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.workshop_ui
                                    .selected_tags
                                    .retain(|item| item != &value);
                                this.load_workshop_page(1, false, true, cx);
                            }))
                    }))
                    .when(!selected_tags.is_empty(), |row| {
                        row.child(
                            Button::new("workshop-clear-selected-tags")
                                .ghost()
                                .tab_stop(true)
                                .h(px(workshop_control_height()))
                                .label(pick(lang, "清空", "Clear"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.workshop_ui.selected_tags.clear();
                                    this.load_workshop_page(1, false, true, cx);
                                })),
                        )
                    }),
            )
            .when(filter_present, |this| {
                // Same as the sort panel: the animator is 'static, so it
                // captures a copied flag rather than the local resolution.
                let slides = motion_resolution == MotionResolution::Animate;
                this.child(filter_run.animate(
                    motion::MotionSpec::preset(motion::MotionPreset::Quick),
                    motion_resolution,
                    div()
                        .id("workshop-filter-panel")
                        .w_full()
                        .max_h(px(220.0))
                        .overflow_y_scroll()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(theme::BORDER_SOFT()))
                        .p_2()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .when(filter_loading, |panel| {
                            panel.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(Spinner::new())
                                    .child(styled_text(
                                        pick(lang, "正在加载标签…", "Loading tags…"),
                                        TextKind::Tiny,
                                        theme::MUTED(),
                                        false,
                                    )),
                            )
                        })
                        .when_some(filter_error, |panel, error| {
                            panel.child(workshop_notice(&error, theme::RED()))
                        })
                        .children(filter_groups.iter().enumerate().map(
                            |(group_index, group)| {
                                let values: Vec<(String, Option<u32>)> = group
                                    .options
                                    .iter()
                                    .map(|option| (option.value.clone(), option.app_id))
                                    .collect();
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(styled_text(
                                        group.title.clone(),
                                        TextKind::Tiny,
                                        theme::MUTED(),
                                        false,
                                    ))
                                    .child(
                                        ToggleGroup::new(format!(
                                            "workshop-filter-group-{group_index}"
                                        ))
                                        .children(group.options.iter().enumerate().map(
                                            |(option_index, option)| {
                                                Toggle::new(format!(
                                                    "workshop-filter-option-{group_index}-{option_index}"
                                                ))
                                                .label(option.label.clone())
                                                .checked(option.app_id.map_or_else(|| selected_tags.contains(&option.value), |id| ui.required_app_ids.contains(&id)))
                                            },
                                        ))
                                        .on_click(cx.listener(
                                            move |this, states: &Vec<bool>, _, cx| {
                                                for (index, checked) in
                                                    states.iter().enumerate()
                                                {
                                                    let Some((value, app_id)) = values.get(index)
                                                    else {
                                                        continue;
                                                    };
                                                    if let Some(app_id) = app_id {
                                                        this.workshop_ui.required_app_ids.retain(|id| id != app_id);
                                                        if *checked {
                                                            this.workshop_ui.required_app_ids.push(*app_id);
                                                        }
                                                    } else {
                                                        this.workshop_ui.selected_tags.retain(|tag| tag != value);
                                                        if *checked {
                                                            this.workshop_ui.selected_tags.push(value.clone());
                                                        }
                                                    }
                                                }
                                                this.load_workshop_page(1, false, true, cx);
                                            },
                                        )),
                                    )
                            },
                        )),
                    move |panel, value| {
                        let panel = panel.opacity(value);
                        if slides {
                            panel.relative().top(px(6.0 * (1.0 - value)))
                        } else {
                            panel
                        }
                    },
                ))
            })
            .when(ui.loading && !ui.rows.is_empty(), |this| {
                this.child(
                    div()
                        .h(px(2.0))
                        .w_full()
                        .rounded_full()
                        .bg(rgb(theme::ACCENT())),
                )
            })
            .when_some(warning, |this, error| {
                let failed = ui.error.is_some();
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div().flex_1().min_w_0().child(workshop_notice(
                                error,
                                if failed { theme::RED() } else { theme::MUTED() },
                            )),
                        )
                        .when(failed, |row| {
                            row.child(
                                Button::new("workshop-refresh-retry")
                                    .ghost()
                                    .tab_stop(true)
                                    .h(px(workshop_control_height()))
                                    .label(pick(lang, "重试", "Retry"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.load_workshop_page(page, false, true, cx)
                                    })),
                            )
                        }),
                )
            })
            .child(gallery)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_t_1()
                    .border_color(rgb(theme::BORDER_SOFT()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(styled_text(status, TextKind::Tiny, theme::MUTED(), false)),
                    )
                    .children(page_controls(
                        "workshop-pages",
                        format!("{page} / {total_pages}"),
                        (page > 1 && !ui.loading).then_some(page.saturating_sub(1)),
                        (!ui.loading && page < total_pages).then_some(page + 1),
                        lang,
                        |this, target, cx| this.load_workshop_page(target, false, false, cx),
                        cx,
                    )),
            )
            .into_any_element()
    }
}
