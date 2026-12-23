use super::super::*;
use crate::paradox_mods::{catalog, catalog_game_id};
use crate::ui::shared::{
    card, key_value, kit_button, kit_select, muted, styled_text, SelectOption, TextKind,
};
use crate::ui::theme;
use crate::workshop::{self, WorkshopSort};
use gpui_kit::base::Disableable as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::Duration,
};

pub(super) struct ParadoxUi {
    selected_game: Option<String>,
    tags: Entity<InputState>,
    sort: WorkshopSort,
    request: Option<catalog::Query>,
    result: Option<catalog::Snapshot<catalog::Page>>,
    error: bool,
    epoch: u64,
    task: Option<Task<()>>,
    detail: Option<catalog::Item>,
    detail_cache_ms: Option<i64>,
    detail_loading: bool,
    detail_error: bool,
    detail_epoch: u64,
    detail_image: usize,
    detail_image_expanded: bool,
    images: HashMap<String, PathBuf>,
    failed_images: HashSet<String>,
    pending_images: HashSet<String>,
    image_tasks: Vec<Task<()>>,
    scroll: ScrollHandle,
}

impl ParadoxUi {
    pub(super) fn new(tags: Entity<InputState>) -> Self {
        Self {
            selected_game: None,
            tags,
            sort: WorkshopSort::Relevance,
            request: None,
            result: None,
            error: false,
            epoch: 0,
            task: None,
            detail: None,
            detail_cache_ms: None,
            detail_loading: false,
            detail_error: false,
            detail_epoch: 0,
            detail_image: 0,
            detail_image_expanded: false,
            images: HashMap::new(),
            failed_images: HashSet::new(),
            pending_images: HashSet::new(),
            image_tasks: Vec::new(),
            scroll: ScrollHandle::new(),
        }
    }

    fn close_detail(&mut self) {
        self.detail = None;
        self.detail_epoch = self.detail_epoch.wrapping_add(1);
        self.detail_cache_ms = None;
        self.detail_image = 0;
        self.detail_image_expanded = false;
    }

    fn invalidate_request(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.task = None;
        self.request = None;
        self.result = None;
        self.image_tasks.clear();
        self.images.clear();
        self.failed_images.clear();
        self.pending_images.clear();
        self.close_detail();
    }
}

impl AppView {
    pub(super) fn paradox_workshop_active(&self) -> bool {
        self.active_game().is_some_and(|game| {
            catalog_game_id(&game.id).is_some()
                && (workshop::workshop_app_id(&game).is_none()
                    || self.workshop_ui.paradox.selected_game.as_deref() == Some(game.id.as_str()))
        })
    }

    pub(super) fn select_steam_workshop_for_direct_open(&mut self) {
        self.workshop_ui.paradox.selected_game = None;
        self.workshop_ui.paradox.invalidate_request();
    }

    fn switch_workshop_source(&mut self, paradox: bool, cx: &mut Context<Self>) {
        let Some(game) = self.active_game().filter(|game| {
            workshop::workshop_app_id(game).is_some() && catalog_game_id(&game.id).is_some()
        }) else {
            return;
        };
        if self.paradox_workshop_active() == paradox {
            return;
        }
        let ui = &mut self.workshop_ui;
        ui.paradox.selected_game = paradox.then_some(game.id);
        ui.paradox.invalidate_request();
        super::service::begin_browse_request(&mut ui.browse_epoch);
        ui.browse_task = None;
        ui.request = None;
        ui.close_detail();
        ui.detail_history.clear();
        self.ensure_workshop(cx);
        cx.notify();
    }

    pub(super) fn workshop_secondary_actions(
        &self,
        cx: &Context<Self>,
    ) -> impl Fn() -> Div + use<> {
        let view = cx.entity();
        let lang = self.lang;
        let has_paradox = self
            .active_game()
            .is_some_and(|game| catalog_game_id(&game.id).is_some());
        move || {
            let downloads = view.clone();
            let source = view.clone();
            div()
                .flex()
                .flex_col()
                .gap_1()
                .when(has_paradox, |menu| {
                    menu.child(
                        kit_button("workshop-open-paradox", ButtonKind::Ghost)
                            .tab_stop(true)
                            .label(pick(lang, "打开 Paradox Mods", "Open Paradox Mods"))
                            .on_click(move |_, _, cx| {
                                source.update(cx, |this, cx| this.switch_workshop_source(true, cx))
                            }),
                    )
                })
                .child(
                    kit_button("workshop-downloads", ButtonKind::Ghost)
                        .tab_stop(true)
                        .label(pick(lang, "下载管理", "Downloads"))
                        .on_click(move |_, window, cx| {
                            downloads.update(cx, |this, cx| this.goto(Route::Downloads, window, cx))
                        }),
                )
        }
    }

    pub(super) fn ensure_paradox_catalog(&mut self, cx: &mut Context<Self>) {
        let game = self.active_game().map(|game| game.id);
        if self
            .workshop_ui
            .paradox
            .request
            .as_ref()
            .map(|request| &request.game)
            != game.as_ref()
        {
            self.load_paradox_catalog(1, false, false, cx);
        }
    }

    pub(super) fn load_paradox_catalog(
        &mut self,
        page: u32,
        debounce: bool,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(game) = self.active_game() else {
            return;
        };
        let ui = &mut self.workshop_ui.paradox;
        let query = catalog::Query {
            game: game.id,
            text: self.workshop_ui.search.read(cx).value().trim().to_string(),
            tags: ui
                .tags
                .read(cx)
                .value()
                .split(',')
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .map(str::to_owned)
                .collect(),
            sort: ui.sort,
            page: page.max(1),
        };
        if !force && ui.request.as_ref() == Some(&query) {
            return;
        }
        ui.invalidate_request();
        let epoch = ui.epoch;
        ui.request = Some(query.clone());
        ui.error = false;
        ui.scroll = ScrollHandle::new();
        let root = self.data_root.clone();
        ui.task = Some(cx.spawn(async move |view, cx| {
            if debounce {
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
            }
            let result = cx
                .background_executor()
                .spawn(async move { catalog::browse(&root, &query) })
                .await;
            let _ = view.update(cx, |this, cx| {
                if !this.paradox_request_current(epoch) {
                    return;
                }
                let ui = &mut this.workshop_ui.paradox;
                ui.task = None;
                ui.error = result.is_err();
                ui.result = result.ok();
                let covers = ui
                    .result
                    .iter()
                    .flat_map(|result| &result.value.items)
                    .map(|item| item.cover.clone())
                    .collect();
                this.load_paradox_images(epoch, covers, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn paradox_request_current(&self, epoch: u64) -> bool {
        let ui = &self.workshop_ui.paradox;
        self.paradox_workshop_active()
            && ui.epoch == epoch
            && self.active_game().is_some_and(|game| {
                ui.request
                    .as_ref()
                    .is_some_and(|request| request.game == game.id)
            })
    }

    fn open_paradox_detail(&mut self, item: catalog::Item, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        let ui = &mut self.workshop_ui.paradox;
        ui.close_detail();
        let detail_epoch = ui.detail_epoch;
        let epoch = ui.epoch;
        let id = item.id.clone();
        let images = paradox_gallery_urls(&item)
            .into_iter()
            .map(str::to_owned)
            .collect();
        ui.detail = Some(item);
        ui.detail_loading = true;
        ui.detail_error = false;
        self.load_paradox_images(epoch, images, cx);
        let root = self.data_root.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { catalog::detail(&root, &game.id, &id) })
                .await;
            let _ = view.update(cx, |this, cx| {
                if !this.paradox_request_current(epoch)
                    || this.workshop_ui.paradox.detail_epoch != detail_epoch
                {
                    return;
                }
                let ui = &mut this.workshop_ui.paradox;
                ui.detail_loading = false;
                match result {
                    Ok(mut result) => {
                        ui.detail_cache_ms = result.offline.then_some(result.fetched_ms);
                        if result.value.cover.is_empty() {
                            result.value.cover = ui
                                .detail
                                .as_ref()
                                .map(|item| item.cover.clone())
                                .unwrap_or_default();
                        }
                        let images = paradox_gallery_urls(&result.value)
                            .into_iter()
                            .map(str::to_owned)
                            .collect();
                        ui.detail = Some(result.value);
                        this.load_paradox_images(epoch, images, cx);
                    }
                    Err(_) => ui.detail_error = true,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn load_paradox_images(&mut self, epoch: u64, mut urls: Vec<String>, cx: &mut Context<Self>) {
        if !self.settings.online_images_enabled {
            return;
        }
        let ui = &mut self.workshop_ui.paradox;
        urls.retain(|url| {
            !url.is_empty()
                && !ui.images.contains_key(url)
                && !ui.failed_images.contains(url)
                && ui.pending_images.insert(url.clone())
        });
        for lane in 0..urls.len().min(4) {
            let urls: Vec<_> = urls.iter().skip(lane).step_by(4).cloned().collect();
            let root = self.data_root.clone();
            self.workshop_ui
                .paradox
                .image_tasks
                .push(cx.spawn(async move |view, cx| {
                    for url in urls {
                        let image_url = url.clone();
                        let root = root.clone();
                        let result = cx
                            .background_executor()
                            .spawn(async move {
                                workshop::load_remote_image(
                                    &root,
                                    "paradox-images",
                                    &image_url,
                                    &[
                                        "modscontent.paradox-interactive.com",
                                        "modscontent.paradoxplaza.com",
                                    ],
                                )
                            })
                            .await;
                        let current = view.update(cx, |this, cx| {
                            if !this.paradox_request_current(epoch) {
                                return false;
                            }
                            let ui = &mut this.workshop_ui.paradox;
                            ui.pending_images.remove(&url);
                            match result {
                                Ok(path) => {
                                    ui.failed_images.remove(&url);
                                    ui.images.insert(url, path);
                                }
                                Err(_) if !ui.images.contains_key(&url) => {
                                    ui.failed_images.insert(url);
                                }
                                Err(_) => {}
                            }
                            cx.notify();
                            true
                        });
                        if !matches!(current, Ok(true)) {
                            break;
                        }
                    }
                }));
        }
    }

    pub(super) fn render_paradox_catalog(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = &self.workshop_ui.paradox;
        let lang = self.lang;
        if let Some(item) = &ui.detail {
            return self.render_paradox_detail(item, cx);
        }
        let page = ui.request.as_ref().map_or(1, |request| request.page);
        let page_count = ui.result.as_ref().map(|result| result.value.pages());
        let page_caption = page_count.map_or_else(
            || format!("{page} / …"),
            |count| format!("{page} / {count}"),
        );
        let width = self.content_width.max(256.0);
        let columns = ((width + 12.0) / 200.0).floor().clamp(1.0, 5.0);
        let card_width = (width - 12.0 * (columns - 1.0)) / columns;
        let options = WorkshopSort::ALL
            .iter()
            .enumerate()
            .map(|(i, &sort)| SelectOption::new(i.to_string(), paradox_sort_label(sort, lang)))
            .collect();
        let current_sort = WorkshopSort::ALL
            .iter()
            .position(|sort| *sort == ui.sort)
            .map(|i| i.to_string());
        let retry = kit_button("paradox-refresh", ButtonKind::Ghost)
            .tab_stop(true)
            .label(pick(lang, "刷新", "Refresh"))
            .on_click(
                cx.listener(move |this, _, _, cx| this.load_paradox_catalog(page, false, true, cx)),
            );
        let toolbar =
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    div().flex_1().min_w(px(160.)).child(
                        Input::new(&self.workshop_ui.search)
                            .aria_label(pick(lang, "搜索 Paradox Mods", "Search Paradox Mods"))
                            .w_full(),
                    ),
                )
                .child(
                    div()
                        .w(px(176.))
                        .child(Input::new(&ui.tags).w_full().aria_label(pick(
                            lang,
                            "按标签筛选，逗号分隔",
                            "Filter by comma-separated tags",
                        ))),
                )
                .child(
                    div().w(px(136.)).child(
                        kit_select(
                            &self.selects,
                            "paradox-sort",
                            options,
                            current_sort,
                            window,
                            cx,
                            |value, this, _, cx| {
                                if let Some(sort) = value
                                    .parse::<usize>()
                                    .ok()
                                    .and_then(|i| WorkshopSort::ALL.get(i))
                                {
                                    this.workshop_ui.paradox.sort = *sort;
                                    this.load_paradox_catalog(1, false, false, cx);
                                }
                            },
                        )
                        .accessibility_label(pick(
                            lang,
                            "工坊排序",
                            "Workshop sort",
                        )),
                    ),
                )
                .child(retry)
                .when(
                    self.active_game()
                        .is_some_and(|game| workshop::workshop_app_id(&game).is_some()),
                    |bar| {
                        bar.child(
                            kit_button("workshop-return-steam", ButtonKind::Ghost)
                                .tab_stop(true)
                                .label(pick(lang, "返回 Steam", "Back to Steam"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.switch_workshop_source(false, cx)
                                })),
                        )
                    },
                )
                .child(
                    kit_button("paradox-catalog-downloads", ButtonKind::Ghost)
                        .tab_stop(true)
                        .label(pick(lang, "下载管理", "Downloads"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.goto(Route::Downloads, window, cx)
                        })),
                );
        let content = div()
            .id("paradox-catalog-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&ui.scroll)
            .child(
                div().flex().flex_wrap().gap_3().children(
                    ui.result
                        .iter()
                        .flat_map(|result| &result.value.items)
                        .map(|item| {
                            let selected = item.clone();
                            let keyboard_item = item.clone();
                            div()
                                .id(SharedString::from(format!("paradox-mod-{}", item.id)))
                                .role(gpui_kit::accesskit::Role::Button)
                                .aria_label(item.name.clone())
                                .accessibility_id(format!("paradox.catalog.{}", item.id))
                                .tab_index(0)
                                .focus_visible(|style| style.bg(rgb(theme::SURFACE_HI())))
                                .w(px(card_width))
                                .flex()
                                .flex_col()
                                .gap_2()
                                .cursor_pointer()
                                .child(paradox_image(ui.images.get(&item.cover), card_width * 0.56))
                                .child(div().truncate().child(item.name.clone()))
                                .child(
                                    div()
                                        .truncate()
                                        .text_color(rgb(theme::MUTED()))
                                        .child(item.author.clone()),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_paradox_detail(selected.clone(), cx)
                                }))
                                .on_key_down(cx.listener(
                                    move |this, event: &KeyDownEvent, _, cx| {
                                        if matches!(event.keystroke.key.as_str(), "enter" | "space")
                                        {
                                            cx.stop_propagation();
                                            this.open_paradox_detail(keyboard_item.clone(), cx);
                                        }
                                    },
                                ))
                        }),
                ),
            )
            .when(ui.task.is_some() && ui.result.is_none(), |list| {
                list.child(crate::ui::shared::loading_state(pick(
                    lang,
                    "正在读取 Paradox Mods…",
                    "Loading Paradox Mods…",
                )))
            })
            .when(ui.task.is_some() && ui.result.is_some(), |list| {
                list.child(muted(pick(lang, "正在刷新…", "Refreshing…")))
            })
            .when(ui.error, |list| {
                list.child(crate::ui::shared::error_state(
                    pick(lang, "目录读取失败", "Catalog unavailable"),
                    pick(lang, "请刷新重试。", "Refresh to retry."),
                    None,
                ))
            })
            .when(
                ui.task.is_none()
                    && ui
                        .result
                        .as_ref()
                        .is_some_and(|result| result.value.items.is_empty()),
                |list| {
                    list.child(crate::ui::shared::empty_state(
                        "⌕",
                        pick(lang, "没有符合条件的 Mod", "No matching mods"),
                        pick(lang, "修改搜索词或标签。", "Change the search or tags."),
                        None,
                    ))
                },
            );
        let pager = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                kit_button("paradox-previous-page", ButtonKind::Ghost)
                    .label(pick(lang, "上一页", "Previous"))
                    .disabled(page <= 1)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_paradox_catalog(page.saturating_sub(1), false, false, cx)
                    })),
            )
            .child(page_caption)
            .child(
                kit_button("paradox-next-page", ButtonKind::Ghost)
                    .label(pick(lang, "下一页", "Next"))
                    .disabled(page_count.is_none_or(|count| page >= count))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_paradox_catalog(page.saturating_add(1), false, false, cx)
                    })),
            );
        self.page_shell(
            div()
                .size_full()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_3()
                .child(toolbar)
                .children(
                    ui.result
                        .as_ref()
                        .filter(|result| result.offline)
                        .map(|result| cache_caption(result.fetched_ms, lang)),
                )
                .child(content)
                .child(pager)
                .into_any_element(),
        )
    }

    fn render_paradox_detail(&self, item: &catalog::Item, cx: &mut Context<Self>) -> AnyElement {
        let ui = &self.workshop_ui.paradox;
        let lang = self.lang;
        let back = kit_button("paradox-detail-back", ButtonKind::Ghost)
            .tab_stop(true)
            .label(pick(lang, "返回", "Back"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.workshop_ui.paradox.close_detail();
                cx.notify();
            }));
        let manage = self
            .selected_playset()
            .filter(|set| set.game_id == "cities_skylines_2")
            .and_then(|set| {
                crate::paradox_mods::downloads::ModKey::paradox(&item.id)
                    .ok()
                    .map(|key| (set.id.clone(), key))
            });
        let status = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(muted(format!("Paradox Mods · {}", item.id)))
            .when(!item.author.trim().is_empty(), |line| {
                line.child(muted(item.author.clone()))
            })
            .when(ui.detail_loading, |line| {
                line.child(muted(pick(lang, "正在读取详情…", "Loading details…")))
            })
            .children(
                ui.detail_cache_ms
                    .map(|stamp| muted(cache_caption(stamp, lang))),
            );
        let header = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(styled_text(
                item.name.clone(),
                TextKind::Display,
                theme::TEXT(),
                true,
            ))
            .child(status);

        let description = card()
            .child(paradox_section(pick(lang, "简介", "Description")))
            .child(if item.description.trim().is_empty() {
                muted(pick(lang, "作者未提供简介", "No description provided")).into_any_element()
            } else {
                let cached = ui.images.clone();
                div()
                    .text_size(px(theme::typography().body()))
                    .child(
                        gpui_kit::base::text::TextView::markdown(
                            "paradox-description",
                            item.description.clone(),
                        )
                        .markdown_raw_html(false)
                        .selectable(true)
                        .image_source(move |url| {
                            cached
                                .get(url.as_ref())
                                .cloned()
                                .map(gpui::ImageSource::from)
                                .unwrap_or_else(|| {
                                    gpui::ImageSource::Custom(std::sync::Arc::new(|_, _| None))
                                })
                        })
                        .on_link_click(|url, _, _, cx| {
                            if url.starts_with("https://") || url.starts_with("http://") {
                                cx.open_url(url);
                            }
                        }),
                    )
                    .into_any_element()
            });
        let description = (!item.description.trim().is_empty()
            || (!ui.detail_loading && !ui.detail_error))
            .then_some(description);
        let gallery = self.render_paradox_gallery(item, cx);
        let updated = item
            .updated
            .split_once('T')
            .map_or(item.updated.as_str(), |(date, _)| date);
        let metadata = [
            (pick(lang, "Mod 版本", "Mod version"), item.version.as_str()),
            (
                pick(lang, "适用游戏版本", "Game version"),
                item.required_version.as_str(),
            ),
            (pick(lang, "更新于", "Updated"), updated),
        ];
        let info = div()
            .flex()
            .flex_col()
            .gap_3()
            .when(
                metadata.iter().any(|(_, value)| !value.trim().is_empty()) || !item.tags.is_empty(),
                |col| {
                    col.child(
                        card()
                            .child(paradox_section(pick(lang, "Mod 信息", "Mod information")))
                            .children(
                                metadata
                                    .into_iter()
                                    .filter(|(_, value)| !value.trim().is_empty())
                                    .map(|(label, value)| key_value(label, value.to_owned())),
                            )
                            .when(!item.tags.is_empty(), |group| {
                                group.child(div().flex().flex_wrap().gap_2().children(
                                    item.tags.iter().map(|tag| {
                                        crate::ui::shared::badge(
                                            tag.clone(),
                                            crate::ui::shared::BadgeTone::Neutral,
                                        )
                                    }),
                                ))
                            }),
                    )
                },
            )
            .when(!item.dependencies.is_empty(), |col| {
                col.child(
                    card()
                        .child(paradox_section(pick(lang, "依赖 Mod", "Dependencies")))
                        .child(div().flex().flex_wrap().gap_2().children(
                            item.dependencies.iter().enumerate().map(|(index, id)| {
                                crate::ui::shared::mono_muted(id.clone())
                                    .id(("paradox-dependency", index))
                            }),
                        )),
                )
            });
        let wide = self.content_width >= 820.0 && !ui.detail_image_expanded;
        let body = div().w_full().flex().gap_3();
        let body = if wide {
            body.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(gallery)
                    .children(description),
            )
            .child(info.w(px(272.)).flex_shrink_0())
        } else {
            body.flex_col()
                .children(gallery)
                .child(info)
                .children(description)
        };
        let retry_item = item.clone();
        let detail = div()
            .id("paradox-detail")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(header)
                    .when(ui.detail_error, |col| {
                        col.child(crate::ui::shared::error_state(
                            pick(lang, "详情读取失败", "Details unavailable"),
                            pick(
                                lang,
                                "可以重试，也可以继续查看目录中已有的信息。",
                                "Retry or continue with the information from the catalog.",
                            ),
                            Some(
                                kit_button("paradox-detail-retry", ButtonKind::Secondary)
                                    .tab_stop(true)
                                    .label(pick(lang, "重试", "Retry"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_paradox_detail(retry_item.clone(), cx)
                                    }))
                                    .into_any_element(),
                            ),
                        ))
                    })
                    .child(body),
            );
        self.page_shell(
            div()
                .size_full()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_3()
                .child(div().flex().gap_2().child(back).when_some(
                    manage,
                    |actions, (set_id, key)| {
                        actions.child(
                            kit_button("paradox-detail-manage", ButtonKind::Secondary)
                                .tab_stop(true)
                                .label(pick(lang, "订阅与下载", "Subscriptions and downloads"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_paradox_controls(
                                        &set_id,
                                        Some(key.clone()),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                    },
                ))
                .child(detail)
                .into_any_element(),
        )
    }
    fn render_paradox_gallery(&self, item: &catalog::Item, cx: &mut Context<Self>) -> Option<Div> {
        let ui = &self.workshop_ui.paradox;
        let lang = self.lang;
        let urls = paradox_gallery_urls(item);
        let index = ui.detail_image.min(urls.len().saturating_sub(1));
        let url = *urls.get(index)?;
        let path = ui.images.get(url);
        let expanded = ui.detail_image_expanded;
        let failed = ui.failed_images.contains(url);
        let stage = if let Some(path) = path {
            let height = if expanded { 560.0 } else { 310.0 };
            paradox_image(Some(path), height)
        } else {
            let message = if !self.settings.online_images_enabled {
                pick(lang, "在线图片已关闭", "Online images are disabled")
            } else if failed {
                pick(lang, "图片加载失败", "Image failed to load")
            } else {
                pick(lang, "正在加载图片…", "Loading image…")
            };
            let retry_url = url.to_owned();
            div()
                .h(px(180.))
                .rounded_md()
                .bg(rgb(theme::SURFACE_HI()))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .child(muted(message))
                .when(
                    failed && self.settings.online_images_enabled,
                    |placeholder| {
                        placeholder.child(
                            kit_button("paradox-image-retry", ButtonKind::Secondary)
                                .tab_stop(true)
                                .label(pick(lang, "重试图片", "Retry image"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let ui = &mut this.workshop_ui.paradox;
                                    ui.failed_images.remove(&retry_url);
                                    let epoch = ui.epoch;
                                    this.load_paradox_images(epoch, vec![retry_url.clone()], cx);
                                    cx.notify();
                                })),
                        )
                    },
                )
                .into_any_element()
        };
        let count = urls.len();
        Some(
            card()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(paradox_section(pick(lang, "图集", "Gallery")))
                        .when(path.is_some() || expanded, |row| {
                            row.child(
                                kit_button("paradox-image-zoom", ButtonKind::Ghost)
                                    .tab_stop(true)
                                    .label(if expanded {
                                        pick(lang, "还原", "Reduce")
                                    } else {
                                        pick(lang, "放大", "Enlarge")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let ui = &mut this.workshop_ui.paradox;
                                        ui.detail_image_expanded = !ui.detail_image_expanded;
                                        cx.notify();
                                    })),
                            )
                        }),
                )
                .child(stage)
                .when(count > 1, |section| {
                    section.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                kit_button("paradox-image-previous", ButtonKind::Ghost)
                                    .tab_stop(true)
                                    .label(pick(lang, "上一张", "Previous image"))
                                    .disabled(index == 0)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.workshop_ui.paradox.detail_image =
                                            index.saturating_sub(1);
                                        cx.notify();
                                    })),
                            )
                            .child(muted(format!("{} / {count}", index + 1)))
                            .child(
                                kit_button("paradox-image-next", ButtonKind::Ghost)
                                    .tab_stop(true)
                                    .label(pick(lang, "下一张", "Next image"))
                                    .disabled(index + 1 == count)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.workshop_ui.paradox.detail_image =
                                            (index + 1).min(count - 1);
                                        cx.notify();
                                    })),
                            ),
                    )
                }),
        )
    }
}

#[track_caller]
fn paradox_section(title: &'static str) -> impl IntoElement {
    styled_text(title, TextKind::H3, theme::TEXT(), true)
}

fn paradox_gallery_urls(item: &catalog::Item) -> Vec<&str> {
    let mut seen = HashSet::new();
    std::iter::once(&item.cover)
        .chain(&item.images)
        .map(String::as_str)
        .filter(|url| !url.is_empty() && seen.insert(*url))
        .collect()
}

fn paradox_image(path: Option<&PathBuf>, height: f32) -> AnyElement {
    div()
        .h(px(height))
        .w_full()
        .overflow_hidden()
        .rounded_md()
        .bg(rgb(theme::SURFACE()))
        .children(path.map(|path| img(path.clone()).size_full().object_fit(ObjectFit::Contain)))
        .into_any_element()
}

fn cache_caption(stamp: i64, lang: Lang) -> String {
    let time = crate::games::fs_util::utc_iso(stamp.div_euclid(1_000));
    match lang {
        Lang::Zh => format!("离线缓存 · 获取时间 {time}"),
        Lang::En => format!("Offline cache · fetched {time}"),
    }
}

fn paradox_sort_label(sort: WorkshopSort, lang: Lang) -> &'static str {
    match sort {
        WorkshopSort::Relevance => pick(lang, "相关", "Relevance"),
        WorkshopSort::Trending => pick(lang, "热门", "Popular"),
        WorkshopSort::TopRated => pick(lang, "评分", "Rating"),
        WorkshopSort::Recent => pick(lang, "最近发布", "New releases"),
        WorkshopSort::Updated => pick(lang, "最近更新", "Recently updated"),
        WorkshopSort::Subscribers => pick(lang, "订阅最多", "Most subscribed"),
    }
}
