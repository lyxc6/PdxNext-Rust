use crate::ui::shared::kit_select;
use super::super::*;
use super::context_menu::{append_translate, image_items, with_selection, web_items, MarkdownMenu};
use super::render::{
    compact_count, compact_page_numbers, cover_frame_with_backdrop, gallery_text_height,
    gallery_translation_line_height, paging_state, workshop_control_height, GALLERY_GAP,
};
use crate::paradox_mods::{catalog, catalog_game_id};
use crate::ui::shared::{
    card, key_value, kit_button, kit_select_state, muted, styled_text, SelectOption, TextKind,
};
use crate::ui::theme;
use crate::workshop::{self, WorkshopSort};
use gpui_kit::base::Disableable as _;
use gpui_kit::base::text::TextView;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::empty::{
    Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Icon, IconName};
use gpui_kit::base::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::Duration,
};

mod discussion;
mod translation;
mod versions;

pub(crate) struct ParadoxUi {
    selected_game: Option<String>,
    search: Entity<InputState>,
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
    detail_scroll: ScrollHandle,
    discussion: discussion::Discussion,
    versions: versions::Versions,
    translation: translation::DetailTranslation,
    images: HashMap<String, PathBuf>,
    backdrops: HashMap<String, PathBuf>,
    failed_images: HashSet<String>,
    pending_images: HashSet<String>,
    image_tasks: Vec<Task<()>>,
    scroll: ScrollHandle,
}

impl ParadoxUi {
    pub(super) fn new(search: Entity<InputState>, tags: Entity<InputState>) -> Self {
        Self {
            selected_game: None,
            search,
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
            detail_scroll: ScrollHandle::new(),
            discussion: discussion::Discussion::default(),
            versions: versions::Versions::default(),
            translation: translation::DetailTranslation::default(),
            images: HashMap::new(),
            backdrops: HashMap::new(),
            failed_images: HashSet::new(),
            pending_images: HashSet::new(),
            image_tasks: Vec::new(),
            scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn clear_translation(&mut self) {
        self.translation = translation::DetailTranslation::default();
    }

    pub(crate) fn current_page(&self) -> u32 {
        self.request.as_ref().map_or(1, |request| request.page)
    }

    pub(crate) fn focus_search(&self, window: &mut Window, cx: &mut Context<AppView>) {
        self.search.update(cx, |input, cx| input.focus(window, cx));
    }

    fn close_detail(&mut self) {
        self.detail = None;
        self.detail_epoch = self.detail_epoch.wrapping_add(1);
        self.detail_cache_ms = None;
        self.detail_image = 0;
        self.detail_image_expanded = false;
        self.detail_scroll = ScrollHandle::new();
        self.discussion = discussion::Discussion::default();
        self.versions = versions::Versions::default();
        self.clear_translation();
    }

    pub(super) fn invalidate_request(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.task = None;
        self.request = None;
        self.result = None;
        self.image_tasks.clear();
        self.images.clear();
        self.backdrops.clear();
        self.failed_images.clear();
        self.pending_images.clear();
        self.close_detail();
    }
}

impl AppView {
    pub(crate) fn paradox_workshop_active(&self) -> bool {
        self.active_game().is_some_and(|game| {
            catalog_game_id(&game.id).is_some()
                && (workshop::workshop_app_id(&game).is_none()
                    || self.workshop_ui.paradox.selected_game.as_deref() == Some(game.id.as_str()))
        })
    }

    pub(super) fn select_steam_workshop_for_direct_open(&mut self) {
        self.workshop_ui.paradox.selected_game = None;
        self.workshop_ui.paradox.close_detail();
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
        ui.paradox.close_detail();
        ui.close_detail();
        ui.detail_history.clear();
        ui.detail_return = None;
        self.ensure_workshop(cx);
        cx.notify();
    }

    pub(super) fn workshop_source_tabs(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let game = self.active_game()?;
        if workshop::workshop_app_id(&game).is_none() || catalog_game_id(&game.id).is_none() {
            return None;
        }
        Some(crate::ui::shared::tab_bar(
            "workshop-sources",
            [pick(self.lang, "Steam 创意工坊", "Steam Workshop").into(), "Paradox Mods".into()],
            usize::from(self.paradox_workshop_active()),
            cx.listener(|this, index: &usize, _, cx| this.switch_workshop_source(*index == 1, cx)),
        ))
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

    pub(crate) fn load_paradox_catalog(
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
            text: ui.search.read(cx).value().trim().to_string(),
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
                this.load_paradox_media(epoch, covers, true, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn paradox_request_current(&self, epoch: u64) -> bool {
        let ui = &self.workshop_ui.paradox;
        ui.epoch == epoch
            && self.active_game().is_some_and(|game| {
                ui.request
                    .as_ref()
                    .is_some_and(|request| request.game == game.id)
            })
    }

    fn open_paradox_detail(&mut self, item: catalog::Item, cx: &mut Context<Self>) {
        self.open_paradox_detail_version(item, None, cx);
    }

    fn open_paradox_detail_version(&mut self, item: catalog::Item, version: Option<catalog::Version>, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        let ui = &mut self.workshop_ui.paradox;
        ui.close_detail();
        let detail_epoch = ui.detail_epoch;
        let epoch = ui.epoch;
        let id = item.id.clone();
        ui.versions.selected = version.clone();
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
                .spawn(async move {
                    match version {
                        Some(version) => catalog::detail_version(&root, &game.id, &id, &version.id),
                        None => catalog::detail(&root, &game.id, &id),
                    }
                })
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
                        this.load_paradox_discussion(1, false, cx);
                    }
                    Err(_) => ui.detail_error = true,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn load_paradox_images(&mut self, epoch: u64, urls: Vec<String>, cx: &mut Context<Self>) {
        self.load_paradox_media(epoch, urls, false, cx);
    }

    fn load_paradox_media(
        &mut self,
        epoch: u64,
        mut urls: Vec<String>,
        with_backdrop: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.settings.online_images_enabled {
            return;
        }
        let ui = &mut self.workshop_ui.paradox;
        urls.retain(|url| {
            !url.is_empty()
                && (!ui.images.contains_key(url)
                    || (with_backdrop && !ui.backdrops.contains_key(url)))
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
                                let hosts = [
                                    "modscontent.paradox-interactive.com",
                                    "modscontent.paradoxplaza.com",
                                ];
                                if with_backdrop {
                                    workshop::load_remote_cover(
                                        &root,
                                        "paradox-images",
                                        "paradox-backdrops",
                                        &image_url,
                                        &hosts,
                                    )
                                } else {
                                    workshop::load_remote_image(
                                        &root,
                                        "paradox-images",
                                        &image_url,
                                        &hosts,
                                    )
                                    .map(|path| (path, None))
                                }
                            })
                            .await;
                        let current = view.update(cx, |this, cx| {
                            if !this.paradox_request_current(epoch) {
                                return false;
                            }
                            let ui = &mut this.workshop_ui.paradox;
                            ui.pending_images.remove(&url);
                            match result {
                                Ok((path, backdrop)) => {
                                    ui.failed_images.remove(&url);
                                    ui.images.insert(url.clone(), path);
                                    if let Some(backdrop) = backdrop {
                                        ui.backdrops.insert(url, backdrop);
                                    }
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
        let paging = paging_state(
            ui.result.as_ref().map(|result| (page, result.value.pages())),
            ui.task.is_some(),
        );
        let pages = paging
            .total
            .map(|total| compact_page_numbers(paging.page, total, self.narrow))
            .unwrap_or_default();
        let page_caption = match paging.total {
            Some(total) => format!("{} / {}", paging.page, total),
            None => format!("{} / …", paging.page),
        };
        let status_text = if ui.task.is_some() && ui.result.is_some() {
            pick(lang, "正在刷新…", "Refreshing…").to_string()
        } else if let Some(result) = ui.result.as_ref() {
            if result.offline {
                cache_caption(result.fetched_ms, lang)
            } else {
                format!(
                    "{} {}",
                    result.value.total,
                    pick(lang, "项结果", "results")
                )
            }
        } else {
            String::new()
        };
        let width = (self.content_width - 4.0).max(160.0);
        let columns = ((width + GALLERY_GAP) / 190.0).floor().clamp(1.0, 5.0);
        let card_width = (width - GALLERY_GAP * (columns - 1.0)) / columns;
        let typography = theme::typography();
        let items = ui.result.iter().flat_map(|result| &result.value.items);
        let (translation_enabled, translations) = self.workshop_catalog_translations(
            items.clone().map(|item| item.name.trim().to_owned()), cx,
        );
        let text_height = gallery_text_height(&typography) + if translation_enabled {
            gallery_translation_line_height(&typography)
        } else { 0.0 };
        let options = WorkshopSort::ALL
            .iter()
            .enumerate()
            .map(|(i, &sort)| SelectOption::new(i.to_string(), paradox_sort_label(sort, lang)))
            .collect();
        let current_sort = WorkshopSort::ALL
            .iter()
            .position(|sort| *sort == ui.sort)
            .map(|i| i.to_string());
        let toolbar =
            div()
                .flex_shrink_0()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    div().flex_1().min_w(px(180.)).flex().items_center().gap_2().child(
                        div().flex_1().min_w_0().child(
                        Input::new(&ui.search)
                            .aria_label(pick(lang, "搜索 Paradox Mods", "Search Paradox Mods"))
                            .prefix(Icon::new(IconName::Search).size(px(typography.icon())))
                            .min_h(px(workshop_control_height()))
                            .w_full()),
                    ).when(!ui.search.read(cx).value().is_empty(), |row| row.child(
                        kit_button("paradox-search-clear", ButtonKind::Ghost)
                            .tab_stop(true)
                            .h(px(workshop_control_height()))
                            .label(pick(lang, "清除", "Clear"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.workshop_ui.paradox.search.update(cx, |state, cx| state.set_value("", window, cx));
                                this.load_paradox_catalog(1, false, false, cx);
                            })),
                    )),
                )
                .child(
                    div()
                        .w(px(188.))
                        .child(Input::new(&ui.tags).w_full().min_h(px(workshop_control_height())).aria_label(pick(
                            lang,
                            "按标签筛选，逗号分隔",
                            "Filter by comma-separated tags",
                        ))),
                )
                .child(
                    div().w(px(136.)).child(
                        kit_select(&kit_select_state(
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
                        )).id("paradox-sort")
                        .accessibility_label(pick(
                            lang,
                            "工坊排序",
                            "Workshop sort",
                        )),
                    ),
                );
        let menu_view = cx.entity().downgrade();
        let content = div()
            .id("paradox-catalog-list")
            .flex_1()
            .min_h_0()
            .track_scroll(&ui.scroll)
            .overflow_y_scrollbar()
            .context_menu(move |menu, _, _| {
                let view = menu_view.clone();
                menu.item(
                    PopupMenuItem::new(pick(lang, "刷新", "Refresh")).on_click(move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.load_paradox_catalog(page, false, true, cx);
                        });
                    }),
                )
            })
            .child(
                div().flex().flex_wrap().gap(px(GALLERY_GAP)).children(
                    items.map(|item| {
                            let selected = item.clone();
                            let translated = translations.get(item.name.trim())
                                .map(String::as_str).map(str::trim)
                                .filter(|text| !text.is_empty() && *text != item.name.trim());
                            let label = translated.map_or_else(|| item.name.clone(), |text| format!("{} ({text})", item.name));
                            let subs_label = (item.subscriptions > 0).then(|| {
                                format!(
                                    "{} {}",
                                    compact_count(item.subscriptions),
                                    pick(lang, "订阅", "subs")
                                )
                            });
                            kit_button(format!("paradox-mod-{}", item.id), ButtonKind::Ghost)
                                .p_0()
                                .rounded_md()
                                .tab_stop(true)
                                .accessibility_label(label)
                                .accessibility_id(format!("paradox.catalog.{}", item.id))
                                .w(px(card_width))
                                .h(px(card_width + text_height))
                                .child(div().w_full().min_w_0().flex().flex_col().gap_2()
                                    .child(cover_frame_with_backdrop(
                                        ui.images.get(&item.cover),
                                        ui.backdrops.get(&item.cover),
                                        card_width,
                                        ObjectFit::Contain,
                                        ui.pending_images.contains(&item.cover),
                                        &self.image_cache,
                                        Some(card_width),
                                    ).w_full())
                                    .child(div().w_full().min_w_0().px_1().flex().flex_col().gap_1()
                                        .child(div().truncate().text_size(px(typography.body())).font_semibold().child(item.name.clone()))
                                        .when(translation_enabled, |col| col.child(div()
                                            .h(px(typography.helper() * 1.25))
                                            .line_height(px(typography.helper() * 1.25))
                                            .truncate()
                                            .text_size(px(typography.helper()))
                                            .text_color(rgb(theme::MUTED()))
                                            .children(translated.map(str::to_owned))))
                                        .child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .text_size(px(typography.helper()))
                                                .text_color(rgb(theme::MUTED()))
                                                .child(div().flex_1().min_w_0().truncate().child(item.author.clone()))
                                                .when_some(subs_label, |row, text| {
                                                    row.child(div().flex_shrink_0().child(text))
                                                }),
                                        ),
                                    ),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_paradox_detail(selected.clone(), cx)
                                }))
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
            .when(ui.error, |list| {
                list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .child(
                            div().flex_1().min_w_0().child(
                                Alert::error(
                                    "paradox-catalog-error",
                                    pick(lang, "请刷新重试。", "Refresh to retry."),
                                )
                                .title(pick(lang, "目录读取失败", "Catalog unavailable"))
                                .w_full(),
                            ),
                        )
                        .child(
                            kit_button("paradox-refresh", ButtonKind::Secondary)
                                .tab_stop(true)
                                .h(px(workshop_control_height()))
                                .label(pick(lang, "重试", "Retry"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.load_paradox_catalog(page, false, true, cx)
                                })),
                        ),
                )
            })
            .when(
                ui.task.is_none()
                    && ui
                        .result
                        .as_ref()
                        .is_some_and(|result| result.value.items.is_empty()),
                |list| {
                    list.child(
                        Empty::new()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(theme::BORDER_SOFT()))
                            .bg(rgb(theme::SURFACE()))
                            .header(
                                EmptyHeader::new()
                                    .media(
                                        EmptyMedia::new()
                                            .with_variant(EmptyMediaVariant::Icon)
                                            .child(Icon::new(IconName::Search)),
                                    )
                                    .title(EmptyTitle::new().child(pick(
                                        lang,
                                        "没有符合条件的 Mod",
                                        "No matching mods",
                                    )))
                                    .description(EmptyDescription::new().child(pick(
                                        lang,
                                        "修改搜索词或标签。",
                                        "Change the search or tags.",
                                    ))),
                            ),
                    )
                },
            );
        let page_prev = paging.prev;
        let page_next = paging.next;
        let loading = ui.task.is_some();
        let paging_controls = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .child(
                kit_button("paradox-page-previous", ButtonKind::Secondary)
                    .tab_stop(true)
                    .label(pick(lang, "上一页", "Previous"))
                    .disabled(page_prev.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(target) = page_prev {
                            this.load_paradox_catalog(target, false, false, cx);
                        }
                    })),
            )
            .when(!self.narrow, |row| {
                row.children(pages.iter().map(|target| {
                    let target = *target;
                    kit_button(format!("paradox-page-{target}"), ButtonKind::Ghost)
                        .tab_stop(true)
                        .h(px(workshop_control_height()))
                        .label(format!("{target}"))
                        .disabled(loading)
                        .when(target == paging.page, |button| button.secondary())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.load_paradox_catalog(target, false, false, cx);
                        }))
                }))
            })
            .child(
                div()
                    .flex_shrink_0()
                    .px_1()
                    .child(styled_text(page_caption, TextKind::Tiny, theme::MUTED(), false)),
            )
            .child(
                kit_button("paradox-page-next", ButtonKind::Secondary)
                    .tab_stop(true)
                    .label(pick(lang, "下一页", "Next"))
                    .disabled(page_next.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(target) = page_next {
                            this.load_paradox_catalog(target, false, false, cx);
                        }
                    })),
            );
        let pager = div()
            .flex_shrink_0()
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .px_1()
            .pt_2()
            .border_t_1()
            .border_color(rgb(theme::BORDER_SOFT()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(styled_text(status_text, TextKind::Tiny, theme::MUTED(), false)),
            )
            .child(paging_controls);
        let source_tabs = self.workshop_source_tabs(cx);
        self.page_shell(
            div()
                .size_full()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_2()
                .when(source_tabs.is_some(), |page| page.py_3())
                .children(source_tabs)
                .child(toolbar)
                .child(content)
                .child(pager)
                .into_any_element(),
        )
    }

    fn render_paradox_detail(&self, item: &catalog::Item, cx: &mut Context<Self>) -> AnyElement {
        let ui = &self.workshop_ui.paradox;
        let lang = self.lang;
        let back = kit_button("paradox-detail-back", ButtonKind::Secondary)
            .tab_stop(true)
            .flex_shrink_0()
            .icon(IconName::ArrowLeft)
            .disabled(ui.discussion.sending)
            .label(pick(lang, "返回", "Back"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.workshop_ui.paradox.close_detail();
                cx.notify();
            }));
        let detail_url = paradox_mod_url(item, ui.versions.selected.as_ref().map(|version| version.id.as_str()));
        let translating = ui.translation.busy();
        let detail_loading = ui.detail_loading;
        let more = kit_button("paradox-detail-more", ButtonKind::Ghost)
            .tab_stop(true)
            .icon(IconName::Ellipsis)
            .tooltip(pick(lang, "更多操作", "More actions"))
            .accessibility_label(pick(lang, "更多操作", "More actions"))
            .dropdown_menu_with_anchor(
                gpui::Anchor::TopRight,
                paradox_detail_menu(
                    cx.entity().downgrade(),
                    detail_url.clone(),
                    lang,
                    translating,
                    detail_loading,
                ),
            );
        let subscribe = (ui.versions.selected.is_none()
            && self.active_game().is_some_and(|game| game.id == "cities_skylines_2"))
        .then(|| crate::paradox_mods::downloads::ModKey::paradox(&item.id).ok())
        .flatten();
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
            .when(translating, |line| {
                line.child(muted(pick(lang, "正在翻译…", "Translating…")))
            })
            .children(
                ui.detail_cache_ms
                    .map(|stamp| muted(cache_caption(stamp, lang))),
            );
        let header = div()
            .flex()
            .flex_col()
            .gap_2()
            .pb_3()
            .border_b_1()
            .border_color(rgb(theme::BORDER_SOFT()))
            .child(styled_text(
                item.name.clone(),
                TextKind::Display,
                theme::TEXT(),
                true,
            ))
            .children(self.paradox_translation_line(&item.name))
            .child(status);

        let description = card()
            .child(paradox_section(pick(lang, "简介", "Description")))
            .child(if item.description.trim().is_empty() {
                muted(pick(lang, "作者未提供简介", "No description provided")).into_any_element()
            } else {
                let cached = ui.images.clone();
                let text = TextView::markdown("paradox-description", item.description.clone())
                    .markdown_raw_html(true)
                    .selectable(true)
                    .image_source(move |url| {
                        cached.get(url.as_ref()).cloned().map(gpui::ImageSource::from)
                            .unwrap_or_else(|| gpui::ImageSource::Custom(std::sync::Arc::new(|_, _| None)))
                    });
                div()
                    .text_size(px(theme::typography().body()))
                    .child(self.paradox_markdown_menu(
                        "paradox-description-menu".into(), text, detail_url.clone(), false, cx,
                    ))
                    .into_any_element()
            })
            .children(self.paradox_markdown_translation(&item.description));
        let description = (!item.description.trim().is_empty()
            || (!ui.detail_loading && !ui.detail_error))
            .then_some(description);
        let gallery = self.render_paradox_gallery(item, cx);
        let update_date = ui.versions.selected.as_ref().map_or(item.updated.as_str(), |version| version.created.as_str());
        let updated = update_date
            .split_once('T')
            .map_or(update_date, |(date, _)| date);
        let metadata = [
            (
                pick(lang, "Mod 版本", "Mod version"),
                if item.version.is_empty() { item.platform_version.as_str() } else { item.version.as_str() },
            ),
            (
                pick(lang, "适用游戏版本", "Game version"),
                item.required_version.as_str(),
            ),
            (if ui.versions.selected.is_some() { pick(lang, "版本日期", "Version date") } else { pick(lang, "更新于", "Updated") }, updated),
            (pick(lang, "创建于", "Created"), item.created.split('T').next().unwrap_or_default()),
        ];
        let size = ui.versions.selected.as_ref().map_or(item.size, |version| version.size);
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
                            .when(size > 0, |group| group.child(key_value(
                                pick(lang, "大小", "Size"), versions::format_size(size),
                            )))
                            .when(item.subscriptions > 0, |group| group.child(key_value(
                                pick(lang, "订阅者", "Subscribers"), item.subscriptions.to_string(),
                            )))
                            .when(item.ratings_total > 0, |group| group.child(key_value(
                                pick(lang, "评分数", "Ratings"), item.ratings_total.to_string(),
                            )))
                            .when(!item.tags.is_empty(), |group| {
                                group.child(div().flex().flex_wrap().gap_2().children(
                                    item.tags.iter().map(|tag| {
                                        Tag::secondary().small().child(tag.clone())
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
            })
            .when(!item.collaborators.is_empty(), |col| col.child(
                card().child(paradox_section(pick(lang, "协作者", "Collaborators")))
                    .children(item.collaborators.iter().map(|person| key_value(person.name.clone(), person.role.clone()))),
            ))
            .children(self.render_paradox_links(item, cx))
            .children(self.render_paradox_changelog(item, cx));
        let discussion = self.render_paradox_discussion(item, cx);
        let wide = self.content_width >= 820.0 && !ui.detail_image_expanded;
        let body = div().w_full().flex().gap_4();
        let body = if wide {
            body.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .children(gallery)
                    .children(description)
                    .children(discussion),
            )
            .child(info.w(px(280.)).flex_shrink_0())
        } else {
            body.flex_col()
                .children(gallery)
                .children(description)
                .child(info)
                .children(discussion)
        };
        let retry_item = item.clone();
        let detail = div()
            .id("paradox-detail")
            .flex_1()
            .min_h_0()
            .track_scroll(&ui.detail_scroll)
            .overflow_y_scrollbar()
            .context_menu(paradox_detail_menu(
                cx.entity().downgrade(),
                detail_url,
                lang,
                translating,
                detail_loading,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(header)
                    .when(ui.detail_error, |col| {
                        col.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    Alert::error(
                                        "paradox-detail-error",
                                        pick(
                                            lang,
                                            "可以重试，也可以继续查看目录中已有的信息。",
                                            "Retry or continue with the information from the catalog.",
                                        ),
                                    )
                                    .title(pick(lang, "详情读取失败", "Details unavailable"))
                                    .w_full(),
                                )
                                .child(div().child(
                                    kit_button("paradox-detail-retry", ButtonKind::Secondary)
                                        .tab_stop(true)
                                        .label(pick(lang, "重试", "Retry"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let selected = this.workshop_ui.paradox.versions.selected.clone();
                                            this.open_paradox_detail_version(retry_item.clone(), selected, cx)
                                        })),
                                )),
                        )
                    })
                    .when(!ui.versions.open, |col| col.child(body))
                    .children(self.render_paradox_versions(item, cx)),
            );
        self.page_shell(
            div()
                .size_full()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_3()
                .child(div().flex().flex_wrap().items_center().justify_between().gap_2()
                    .child(back)
                    .child(div().flex().flex_wrap().items_center().gap_2()
                        .child(self.paradox_versions_button(cx))
                        .when_some(subscribe, |actions, key| {
                            actions.child(
                                kit_button("paradox-detail-manage", ButtonKind::Primary)
                                    .tab_stop(true)
                                    .label(pick(lang, "订阅并下载", "Subscribe and download"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_paradox_subscription(key.clone(), window, cx);
                                    })),
                            )
                        })
                        .child(more)
                    ),
                )
                .children(self.paradox_translation_notice(cx))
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
            paradox_image(Some(path), height, &self.image_cache)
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
        let image_menu_url = url.to_owned();
        let image_weak = cx.entity().downgrade();
        let image_translating = ui.translation.busy();
        let image_loading = ui.detail_loading;
        let stage = div()
            .id("paradox-image-stage")
            .context_menu(move |menu, window, cx| {
                let translate = translation::paradox_translate_item(
                    image_weak.clone(),
                    lang,
                    image_translating,
                    image_loading,
                );
                let menu = with_selection(menu, window, cx, lang);
                let large_weak = image_weak.clone();
                let view_large = PopupMenuItem::new(pick(lang, "查看大图", "View full size"))
                    .disabled(expanded)
                    .on_click(move |_, _, cx| {
                        let _ = large_weak.update(cx, |this, cx| {
                            this.workshop_ui.paradox.detail_image_expanded = true;
                            cx.notify();
                        });
                    });
                append_translate(
                    image_items(menu.item(view_large), &image_menu_url, lang),
                    translate,
                )
            })
            .child(stage);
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

fn paradox_mod_url(item: &catalog::Item, version: Option<&str>) -> String {
    match version.filter(|version| !version.is_empty()) {
        Some(version) => format!(
            "https://mods.paradoxplaza.com/mods/{}/Windows?version={}",
            item.id, version
        ),
        None => format!("https://mods.paradoxplaza.com/mods/{}/Windows", item.id),
    }
}

fn paradox_detail_menu(
    weak: WeakEntity<AppView>,
    url: String,
    lang: Lang,
    translating: bool,
    loading: bool,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |menu, window, cx| {
        let translate =
            translation::paradox_translate_item(weak.clone(), lang, translating, loading);
        let menu = with_selection(menu, window, cx, lang);
        append_translate(
            web_items(
                menu,
                &url,
                pick(lang, "在官网查看", "Open on Paradox Mods"),
                pick(lang, "复制模组链接", "Copy mod link"),
            ),
            translate,
        )
    }
}

impl AppView {
    fn paradox_markdown_menu(
        &self,
        id: ElementId,
        text: TextView,
        fallback_url: String,
        is_version: bool,
        cx: &Context<Self>,
    ) -> MarkdownMenu {
        let ui = &self.workshop_ui.paradox;
        let lang = self.lang;
        let weak = cx.entity().downgrade();
        let translating = ui.translation.busy();
        let loading = ui.detail_loading;
        MarkdownMenu::new(id, text, move |menu, target, window, cx| {
            let (url, open_label, copy_label) = match target {
                Some(url) => (url, pick(lang, "打开链接", "Open link"), pick(lang, "复制链接", "Copy link")),
                None if is_version => (fallback_url.as_str(), pick(lang, "在官网查看该版本", "Open this version on Paradox Mods"), pick(lang, "复制版本链接", "Copy version link")),
                None => (fallback_url.as_str(), pick(lang, "在官网查看", "Open on Paradox Mods"), pick(lang, "复制模组链接", "Copy mod link")),
            };
            let menu = web_items(with_selection(menu, window, cx, lang), url, open_label, copy_label);
            let translate = translation::paradox_translate_item(weak.clone(), lang, translating, loading);
            append_translate(menu, translate)
        })
    }
}

fn paradox_gallery_urls(item: &catalog::Item) -> Vec<&str> {
    let mut seen = HashSet::new();
    std::iter::once(&item.cover)
        .chain(&item.images)
        .map(String::as_str)
        .filter(|url| !url.is_empty() && seen.insert(*url))
        .collect()
}

fn paradox_image(path: Option<&PathBuf>, height: f32, image_cache: &Entity<crate::ui::shared::BoundedImageCache>) -> AnyElement {
    cover_frame_with_backdrop(path, None, height, ObjectFit::Contain, false, image_cache, None)
        .w_full()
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
