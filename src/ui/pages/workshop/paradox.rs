use super::super::*;
use crate::paradox_mods::{catalog, catalog_game_id};
use crate::ui::shared::{kit_button, kit_select, segment_item, segmented_group, SelectOption};
use crate::ui::theme;
use crate::workshop::{self, WorkshopSort};
use gpui_kit::base::Disableable as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use std::{collections::HashMap, path::PathBuf, time::Duration};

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
    images: HashMap<String, PathBuf>,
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
            images: HashMap::new(),
            image_tasks: Vec::new(),
            scroll: ScrollHandle::new(),
        }
    }

    fn close_detail(&mut self) {
        self.detail = None;
        self.detail_epoch = self.detail_epoch.wrapping_add(1);
        self.detail_cache_ms = None;
    }

    fn invalidate_request(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.task = None;
        self.request = None;
        self.result = None;
        self.image_tasks.clear();
        self.images.clear();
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

    pub(super) fn workshop_source_picker(
        &self,
        paradox: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        segmented_group("workshop-source")
            .child(segment_item("workshop-source-steam", !paradox).label("Steam"))
            .child(segment_item("workshop-source-paradox", paradox).label("Paradox Mods"))
            .on_click(cx.listener(|this, selection: &Vec<bool>, _, cx| {
                let Some(index) = selection.iter().position(|selected| *selected) else {
                    cx.notify();
                    return;
                };
                if this.paradox_workshop_active() == (index == 1) {
                    return;
                }
                let game = this.active_game();
                let ui = &mut this.workshop_ui;
                ui.paradox.selected_game = game.filter(|_| index == 1).map(|game| game.id);
                ui.paradox.invalidate_request();
                super::service::begin_browse_request(&mut ui.browse_epoch);
                ui.browse_task = None;
                ui.request = None;
                ui.close_detail();
                ui.detail_history.clear();
                this.ensure_workshop(cx);
                cx.notify();
            }))
            .into_any_element()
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
        ui.detail = Some(item);
        ui.detail_loading = true;
        ui.detail_error = false;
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
                        let mut images = result.value.images.clone();
                        images.push(result.value.cover.clone());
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
        urls.retain(|url| !url.is_empty() && !self.workshop_ui.paradox.images.contains_key(url));
        urls.sort_unstable();
        urls.dedup();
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
                            if let Ok(path) = result {
                                this.workshop_ui.paradox.images.insert(url, path);
                                cx.notify();
                            }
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
            .label(pick(lang, "刷新", "Refresh"))
            .on_click(
                cx.listener(move |this, _, _, cx| this.load_paradox_catalog(page, false, true, cx)),
            );
        let toolbar = div()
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
            .child(retry);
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
                            div()
                                .id(SharedString::from(format!("paradox-mod-{}", item.id)))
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
                        }),
                ),
            )
            .when(ui.task.is_some(), |list| {
                list.child(pick(
                    lang,
                    "正在读取 Paradox Mods…",
                    "Loading Paradox Mods…",
                ))
            })
            .when(ui.error, |list| {
                list.child(pick(
                    lang,
                    "目录读取失败，请刷新重试。",
                    "Catalog unavailable. Refresh to retry.",
                ))
            })
            .when(
                ui.result
                    .as_ref()
                    .is_some_and(|result| result.value.items.is_empty()),
                |list| list.child(pick(lang, "没有符合条件的 Mod", "No matching mods")),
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
        let mut detail = div()
            .id("paradox-detail")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_xl().child(item.name.clone()))
                    .child(item.author.clone())
                    .child(format!("Paradox Mods · {}", item.id))
                    .when(!item.version.is_empty(), |body| {
                        body.child(format!(
                            "{} {}",
                            pick(lang, "Mod 版本", "Mod version"),
                            item.version
                        ))
                    })
                    .when(!item.required_version.is_empty(), |body| {
                        body.child(format!(
                            "{} {}",
                            pick(lang, "适用游戏版本", "Game version"),
                            item.required_version
                        ))
                    })
                    .when(!item.updated.is_empty(), |body| {
                        body.child(format!(
                            "{} {}",
                            pick(lang, "更新于", "Updated"),
                            item.updated
                        ))
                    })
                    .when(!item.tags.is_empty(), |body| {
                        body.child(item.tags.join(" · "))
                    })
                    .when_some(ui.images.get(&item.cover), |body, path| {
                        body.child(div().max_w(px(520.)).child(paradox_image(Some(path), 260.)))
                    })
                    .child(item.description.clone())
                    .when(!item.dependencies.is_empty(), |body| {
                        body.child(format!(
                            "{} {}",
                            pick(lang, "依赖 Mod", "Dependencies"),
                            item.dependencies.join(", ")
                        ))
                    })
                    .children(
                        item.images
                            .iter()
                            .filter_map(|url| ui.images.get(url))
                            .map(|path| paradox_image(Some(path), 260.)),
                    ),
            );
        if ui.detail_loading {
            detail = detail.child(pick(lang, "正在读取详情…", "Loading details…"));
        }
        if ui.detail_error {
            let retry = item.clone();
            detail = detail.child(
                kit_button("paradox-detail-retry", ButtonKind::Secondary)
                    .label(pick(
                        lang,
                        "详情读取失败，重试",
                        "Details unavailable. Retry",
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_paradox_detail(retry.clone(), cx)
                    })),
            );
        }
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
                .children(ui.detail_cache_ms.map(|stamp| cache_caption(stamp, lang)))
                .child(detail)
                .into_any_element(),
        )
    }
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
