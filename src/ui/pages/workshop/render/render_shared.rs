use super::super::super::*;
use super::super::state::*;
use super::super::state::Scope;
use crate::ui::theme;
use std::path::PathBuf;
use super::render_browse::{gallery_text_height, workshop_control_height};
use crate::workshop::online::RelatedItem;
use crate::workshop::subscription::SubscriptionState;
use crate::workshop::WorkshopSort;
use gpui_kit::base::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::base::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::spinner::Spinner;
pub(super) fn page_controls(
    id: &'static str,
    caption: String,
    prev: Option<u32>,
    next: Option<u32>,
    lang: Lang,
    select: fn(&mut AppView, u32, &mut Context<AppView>),
    cx: &mut Context<AppView>,
) -> [AnyElement; 3] {
    let button = |suffix: &str, label: &'static str, target: Option<u32>| {
        div()
            .flex_shrink_0()
            .child(
                Button::new(format!("{id}-{suffix}"))
                    .ghost()
                    .tab_stop(true)
                    .h(px(workshop_control_height()))
                    .label(label)
                    .disabled(target.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(target) = target {
                            select(this, target, cx);
                        }
                    })),
            )
            .into_any_element()
    };
    [
        button("previous", pick(lang, "上一页", "Previous"), prev),
        div()
            .flex_shrink_0()
            .child(styled_text(caption, TextKind::Tiny, theme::MUTED(), false))
            .into_any_element(),
        button("next", pick(lang, "下一页", "Next"), next),
    ]
}

pub(super) fn workshop_tile(
    item: &WorkshopItem,
    path: Option<&PathBuf>,
    backdrop: Option<&PathBuf>,
    cover_loading: bool,
    state: Option<SubscriptionState>,
    cover_height: f32,
    scope: Scope,
    lang: Lang,
    cx: &mut Context<AppView>,
) -> Button {
    let typography = theme::typography();
    let selected = item.clone();
    let title = item_title(item);
    let author = item.creator.trim();
    let author = (!author.is_empty() && !author.bytes().all(|value| value.is_ascii_digit()))
        .then(|| author.to_owned());
    let status = workshop_state_label(state, item, lang);
    // The tile carries one secondary metric: the Steam state when it is
    // known, otherwise the real subscriber count from the browse page.
    let meta = match status {
        Some(label) => label.to_string(),
        None if item.subscriptions > 0 => format!(
            "{} {}",
            compact_count(item.subscriptions),
            pick(lang, "订阅", "subs")
        ),
        None => String::new(),
    };
    Button::new(format!("workshop-item-{}", item.id))
        .ghost()
        .tab_stop(true)
        .p_0()
        .w_full()
        .h(px(cover_height + gallery_text_height(&typography)))
        .rounded_md()
        .accessibility_id(format!("workshop.row.{}", item.id))
        .accessibility_label(title.clone())
        .tooltip(title.clone())
        .on_click(cx.listener(move |this, _, _, cx| {
            this.show_workshop_item(selected.clone(), scope == Scope::Collections, false, cx);
        }))
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap_2()
                .child(
                    cover_frame_with_backdrop(path, backdrop, cover_height, ObjectFit::Contain, cover_loading).w_full(),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px_1()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_size(px(typography.body()))
                                .font_semibold()
                                .child(title),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(typography.helper()))
                                .text_color(rgb(theme::MUTED()))
                                .child(div().flex_1().min_w_0().truncate().children(author))
                                .when(!meta.is_empty(), |this| {
                                    this.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(rgb(theme::MUTED()))
                                            .child(meta),
                                    )
                                }),
                        ),
                ),
        )
}

pub(super) fn workshop_state_label(
    state: Option<SubscriptionState>,
    item: &WorkshopItem,
    lang: Lang,
) -> Option<&'static str> {
    if let Some(state) = state {
        if state.downloading || state.download_pending {
            return Some(pick(lang, "下载中", "Downloading"));
        }
        if state.disabled_locally {
            return Some(pick(lang, "Steam 中已停用", "Disabled in Steam"));
        }
        if state.needs_update {
            return Some(pick(lang, "有更新", "Update available"));
        }
        if state.subscribed {
            return Some(pick(lang, "已订阅", "Subscribed"));
        }
        return state.installed.then(|| pick(lang, "已安装", "Installed"));
    }
    if item.update_available {
        Some(pick(lang, "有更新", "Update available"))
    } else {
        item.installed.then(|| pick(lang, "已安装", "Installed"))
    }
}

/// Every real Steam flag of the open item, in a stable order.
///
/// The tile shows one short label, but the detail page can show the whole
/// readback so a download that is queued, running or waiting for an update
/// is not collapsed into one word.
pub(super) fn subscription_state_summary(state: SubscriptionState, lang: Lang) -> String {
    let mut parts: Vec<&'static str> = Vec::new();
    if state.subscribed {
        parts.push(pick(lang, "已订阅", "Subscribed"));
    }
    if state.installed {
        parts.push(pick(lang, "已安装", "Installed"));
    }
    if state.downloading {
        parts.push(pick(lang, "下载中", "Downloading"));
    }
    if state.download_pending {
        parts.push(pick(lang, "等待下载", "Download pending"));
    }
    if state.needs_update {
        parts.push(pick(lang, "需要更新", "Update needed"));
    }
    if state.disabled_locally {
        parts.push(pick(lang, "Steam 中已停用", "Disabled in Steam"));
    }
    if parts.is_empty() {
        return pick(lang, "未订阅", "Not subscribed").to_string();
    }
    parts.join(" · ")
}

pub(super) fn item_title(item: &WorkshopItem) -> String {
    if item.title.trim().is_empty() {
        item.id.clone()
    } else {
        item.title.clone()
    }
}

/// Shorten a counter for the tile meta line.
pub(super) fn compact_count(value: u64) -> String {
    if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 1_000 {
        format!("{:.1}k", value as f64 / 1_000.0)
    } else {
        value.to_string()
    }
}

pub(super) fn scope_label(scope: Scope, lang: Lang) -> &'static str {
    match scope {
        Scope::Mods => pick(lang, "模组", "Mods"),
        Scope::Collections => pick(lang, "合集", "Collections"),
        Scope::Installed => pick(lang, "已安装", "Installed"),
    }
}

pub(super) fn detail_tab_label(tab: DetailTab, lang: Lang) -> &'static str {
    match tab {
        DetailTab::Description => pick(lang, "简介", "Description"),
        DetailTab::Related => pick(lang, "依赖与合集", "Dependencies & collections"),
        DetailTab::Comments => pick(lang, "评论", "Comments"),
        DetailTab::Updates => pick(lang, "更新日志", "Changelog"),
    }
}

/// Steam lists ten change notes per page.
const CHANGELOG_PAGE_SIZE: usize = 10;

/// Previous and next changelog pages to offer.
///
/// A full page means Steam may have more, a short page is the last one.
pub(super) fn changelog_page_targets(
    page: u32,
    entries: usize,
    loading: bool,
) -> (Option<u32>, Option<u32>) {
    if loading {
        return (None, None);
    }
    let previous = (page > 1).then(|| page - 1);
    let next = (entries >= CHANGELOG_PAGE_SIZE).then(|| page + 1);
    (previous, next)
}

pub(super) fn sort_label(sort: WorkshopSort, lang: Lang) -> &'static str {
    match sort {
        WorkshopSort::Relevance => pick(lang, "相关", "Relevance"),
        WorkshopSort::Trending => pick(lang, "热门", "Trending"),
        WorkshopSort::TopRated => pick(lang, "好评", "Top rated"),
        WorkshopSort::Recent => pick(lang, "最新发布", "Recently published"),
        WorkshopSort::Updated => pick(lang, "最新更新", "Recently updated"),
        WorkshopSort::Subscribers => pick(lang, "订阅最多", "Most subscribed"),
    }
}

pub(super) fn cover(path: Option<&PathBuf>, width: f32, height: f32, fit: ObjectFit) -> Div {
    cover_frame(path, height, fit, false)
        .w(px(width))
        .flex_shrink_0()
}

pub(super) fn cover_frame(path: Option<&PathBuf>, height: f32, fit: ObjectFit, loading: bool) -> Div {
    cover_frame_with_backdrop(path, None, height, fit, loading)
}

pub(super) fn cover_frame_with_backdrop(
    path: Option<&PathBuf>,
    backdrop: Option<&PathBuf>,
    height: f32,
    fit: ObjectFit,
    loading: bool,
) -> Div {
    // A missing cover is a plain surface. The page keeps one icon set, and an
    // empty art well reads better than a second icon style.
    let placeholder = move || {
        if loading {
            Skeleton::new().size_full().into_any_element()
        } else {
            div().size_full().into_any_element()
        }
    };
    let mut stack = div()
        .h(px(height))
        .rounded_md()
        .overflow_hidden()
        .relative()
        .bg(gpui::rgb(theme::SURFACE()));
    if let Some(backdrop) = backdrop {
        stack = stack.child(
            div()
                .absolute()
                .size_full()
                .opacity(0.55)
                .child(
                    img(backdrop.clone())
                        .size_full()
                        .object_fit(ObjectFit::Fill)
                        .into_any_element(),
                ),
        );
    }
    stack.child(match path {
        Some(path) => div()
            .relative()
            .size_full()
            .child(
                img(path.clone())
                    .size_full()
                    .object_fit(fit)
                    .with_fallback(placeholder)
                    .into_any_element(),
            )
            .into_any_element(),
        None => placeholder(),
    })
}

pub(super) fn workshop_list_row(
    item: &WorkshopItem,
    path: Option<&PathBuf>,
    backdrop: Option<&PathBuf>,
    cover_loading: bool,
    state: Option<SubscriptionState>,
    scope: Scope,
    lang: Lang,
    cx: &mut Context<AppView>,
) -> Button {
    let title = item_title(item);
    let meta = workshop_state_label(state, item, lang)
        .map(str::to_owned)
        .or_else(|| {
            (item.subscriptions > 0).then(|| {
                format!(
                    "{} {}",
                    compact_count(item.subscriptions),
                    pick(lang, "订阅", "subs")
                )
            })
        })
        .unwrap_or_default();
    let selected = item.clone();
    Button::new(format!("workshop-list-{}", item.id))
        .ghost()
        .tab_stop(true)
        .p_2()
        .w_full()
        .h(px(72.0))
        .rounded_md()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.show_workshop_item(selected.clone(), scope == Scope::Collections, false, cx);
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .w_full()
                .min_w_0()
                .child(
                    cover_frame_with_backdrop(path, backdrop, 56.0, ObjectFit::Contain, cover_loading)
                        .w(px(56.0))
                        .flex_shrink_0(),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(theme::typography().body()))
                                .font_semibold()
                                .child(title),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(theme::typography().helper()))
                                .text_color(rgb(theme::MUTED()))
                                .child(if meta.is_empty() {
                                    item.creator.clone()
                                } else if item.creator.is_empty() {
                                    meta
                                } else {
                                    format!("{} · {}", item.creator, meta)
                                }),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(theme::typography().helper()))
                                .text_color(rgb(theme::MUTED()))
                                .child(item.description.clone()),
                        ),
                ),
        )
}

/// One skeleton line in the first-load grid.
///
/// The shape matches a real tile, and the pulse is the Kit skeleton's own
/// animation. Reduced motion renders a flat surface instead.
pub(super) fn loading_bone(height: f32, reduced_motion: bool) -> AnyElement {
    let bone = div()
        .h(px(height))
        .w_full()
        .rounded_md()
        .overflow_hidden();
    if reduced_motion {
        bone.bg(gpui::rgb(theme::SURFACE())).into_any_element()
    } else {
        bone.child(Skeleton::new().size_full()).into_any_element()
    }
}

pub(super) fn workshop_notice(message: &str, color: u32) -> Div {
    div()
        .min_w_0()
        .px_2()
        .py_1()
        .text_size(px(theme::typography().helper()))
        .text_color(gpui::rgb(color))
        .child(message.to_string())
}

/// Collapse runs of blank lines so Steam's block markup does not open large
/// gaps between paragraphs.
pub(super) fn tidy_paragraphs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0usize;
    for line in text.lines() {
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out.trim().to_string()
}

/// Loading row for a detail section.
///
/// The shared `loading_state` draws a static ring, so the detail uses the
/// official Kit spinner instead. It is the animated loading affordance and
/// stops under reduced motion.
pub(super) fn workshop_loading(label: &'static str, reduced_motion: bool) -> Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .py_4()
        .text_size(px(theme::typography().helper()))
        .text_color(rgb(theme::MUTED()))
        .when(!reduced_motion, |row| row.child(Spinner::new()))
        .child(label)
}

pub(super) fn is_web_url(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

pub(super) fn external_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    url: String,
    cx: &mut Context<AppView>,
) -> AnyElement {
    Button::new(id)
        .ghost()
        .tab_stop(true)
        .h(px(workshop_control_height()))
        .label(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            if is_web_url(&url) {
                this.open_workshop_url(&url, cx);
            }
        }))
        .into_any_element()
}

pub(super) fn related_workshop_item(app_id: u32, row: &RelatedItem) -> WorkshopItem {
    WorkshopItem {
        app_id,
        id: row.id.clone(),
        title: row.title.clone(),
        creator: String::new(),
        description: String::new(),
        preview_url: row.preview_url.clone().unwrap_or_default(),
        preview_path: None,
        views: 0,
        subscriptions: 0,
        favorited: 0,
        vote_score: 0,
        created: 0,
        updated: 0,
        tags: Vec::new(),
        source: String::new(),
        installed: false,
        local_path: None,
        update_available: false,
        dependency_ids: Vec::new(),
    }
}
