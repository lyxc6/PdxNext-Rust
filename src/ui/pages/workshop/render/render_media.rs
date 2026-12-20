use super::super::super::*;
use super::super::state::*;
use super::render_shared::*;
use super::render_browse::workshop_control_height;
use crate::ui::theme;
use crate::workshop::online::{DescriptionKind, RelatedItem};
use crate::ui::pages::shared_page::ellipsize;
use gpui_kit::base::StyledExt as _;
use gpui_kit::base::Disableable as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::skeleton::Skeleton;

impl AppView {
    pub(super) fn workshop_description(
        &self,
        detail: &ItemDetail,
        item: &WorkshopItem,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.lang;
        let blocks = detail
            .online
            .as_ref()
            .map(|result| result.value.blocks.clone())
            .unwrap_or_default();
        let fallback = if item.description.trim().is_empty() {
            &detail.item.description
        } else {
            &item.description
        };
        let fallback = tidy_paragraphs(fallback);
        let mut column = div().flex().flex_col().gap_3();
        if detail.detail_loading {
            column = column.child(workshop_loading(
                pick(lang, "正在加载详情…", "Loading details…"),
                self.prefs.reduced_motion,
            ));
        }
        if !detail.detail_loading {
            let label = if detail.translation_busy {
                pick(lang, "正在翻译…", "Translating…")
            } else {
                pick(lang, "翻译本页", "Translate this page")
            };
            column = column.child(
                div().flex().child(
                    Button::new("workshop-translate-detail")
                        .secondary()
                        .tab_stop(true)
                        .disabled(detail.translation_busy)
                        .h(px(workshop_control_height()))
                        .label(label)
                        .on_click(cx.listener(|this, _, _, cx| this.translate_workshop_detail(cx))),
                ),
            );
        }
        if blocks.is_empty() && !fallback.is_empty() {
            column = column.child(render_translation_pair(
                detail,
                "description".into(),
                fallback.clone(),
                pick(lang, "段落", "Paragraph"),
                lang,
                cx,
            ));
        }
        for (index, block) in blocks.iter().enumerate() {
            let key = format!("block:{index}");
            let is_image = block
                .url
                .as_deref()
                .is_some_and(|url| url == block.text.as_str());
            if is_image {
                let target = block.text.clone();
                let image = match detail.gallery.get(&block.text) {
                    Some(path) => Button::new(("workshop-inline-image", index))
                        .ghost()
                        .p_0()
                        .tab_stop(true)
                        .accessibility_label(pick(lang, "打开原图", "Open full image"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_workshop_url(&target, cx)
                        }))
                        .child(cover(Some(path), 360.0, 220.0, ObjectFit::Contain))
                        .into_any_element(),
                    None if detail.gallery_failures.contains(&block.text) => {
                        let retry = block.text.clone();
                        Button::new(("workshop-inline-image-retry", index))
                            .ghost()
                            .tab_stop(true)
                            .label(pick(lang, "图片重试", "Retry image"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let epoch = this
                                    .workshop_ui
                                    .detail_epoch
                                    .load(std::sync::atomic::Ordering::Relaxed);
                                this.load_workshop_gallery(vec![retry.clone()], epoch, cx);
                            }))
                            .into_any_element()
                    }
                    None => div()
                        .w(px(360.0))
                        .h(px(220.0))
                        .rounded_md()
                        .overflow_hidden()
                        .child(Skeleton::new().size_full())
                        .into_any_element(),
                };
                column = column.child(div().flex().child(image));
                continue;
            }
            let (label, mut body) = match block.kind {
                DescriptionKind::Heading => (
                    pick(lang, "标题", "Heading"),
                    div()
                        .min_w_0()
                        .text_size(px(theme::typography().body() + 2.0))
                        .font_semibold()
                        .child(block.text.clone()),
                ),
                DescriptionKind::ListItem => (
                    pick(lang, "列表项", "List item"),
                    div()
                        .flex()
                        .gap_2()
                        .min_w_0()
                        .text_size(px(theme::typography().body()))
                        .child("•")
                        .child(div().min_w_0().child(block.text.clone())),
                ),
                DescriptionKind::Paragraph => (
                    pick(lang, "段落", "Paragraph"),
                    div()
                        .min_w_0()
                        .text_size(px(theme::typography().body()))
                        .child(block.text.clone()),
                ),
            };
            if let Some(url) = block
                .url
                .as_ref()
                .filter(|url| *url != &block.text && is_web_url(url))
            {
                body = body.child(div().mt_1().flex().child(external_button(
                    ("workshop-inline-link", index),
                    url.clone(),
                    url.clone(),
                    cx,
                )));
            }
            column = column.child(render_translation_node(
                detail,
                key,
                block.text.clone(),
                label,
                lang,
                body.into_any_element(),
                cx,
            ));
        }
        if !detail.detail_loading && blocks.is_empty() && fallback.is_empty() {
            column = column.child(styled_text(
                pick(lang, "暂无简介", "No description"),
                TextKind::Body,
                theme::MUTED(),
                false,
            ));
        }
        column
    }

    pub(super) fn workshop_related(&self, detail: &ItemDetail, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let app_id = detail.item.app_id;
        let online = detail.online.as_ref().map(|result| &result.value);
        let local_dependencies: Vec<_> = detail
            .item
            .dependency_ids
            .iter()
            .filter(|id| id.parse::<u64>().is_ok())
            .map(|id| RelatedItem {
                id: id.clone(),
                title: String::new(),
                preview_url: None,
            })
            .collect();
        let dependencies = online
            .map(|data| data.dependencies.as_slice())
            .filter(|rows| !rows.is_empty())
            .unwrap_or(&local_dependencies);
        let collection_items = online.map_or(&[][..], |data| data.collection_items.as_slice());
        let links = online.into_iter().flat_map(|item| {
            [
                pick(
                    lang,
                    "查看包含此条目的合集",
                    "Collections containing this item",
                ),
                pick(lang, "查看依赖此条目的作品", "Items that depend on this"),
            ]
            .into_iter()
            .zip([item.collections_url.as_ref(), item.dependents_url.as_ref()])
        });
        let mut panel = div().flex().flex_col().gap_3();
        for (group, label, rows) in [
            (
                "dependencies",
                pick(lang, "依赖", "Dependencies"),
                dependencies,
            ),
            (
                "collection",
                pick(lang, "合集内容", "Collection items"),
                collection_items,
            ),
        ] {
            if rows.is_empty() {
                continue;
            }
            panel = panel
                .child(styled_text(label, TextKind::H3, theme::TEXT(), true))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(rows.iter().map(|row| {
                            let placeholder = related_workshop_item(app_id, row);
                            Button::new(format!("workshop-{group}-{}", row.id))
                                .secondary()
                                .tab_stop(true)
                                .h(px(workshop_control_height()))
                                .label(ellipsize(&item_title(&placeholder), 42))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.show_workshop_item(placeholder.clone(), false, true, cx)
                                }))
                        })),
                );
        }
        if dependencies.is_empty() && collection_items.is_empty() {
            panel = panel.child(styled_text(
                if detail.detail_loading {
                    pick(lang, "正在加载关联条目…", "Loading related items…")
                } else {
                    pick(
                        lang,
                        "未列出依赖或合集条目",
                        "No dependencies or collection items listed",
                    )
                },
                TextKind::Body,
                theme::MUTED(),
                false,
            ));
        }
        panel.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(links.enumerate().filter_map(|(index, (label, url))| {
                    Some(external_button(
                        ("workshop-related-link", index),
                        label,
                        url?.clone(),
                        cx,
                    ))
                })),
        )
    }

}

fn render_translation_pair(
    detail: &ItemDetail,
    key: String,
    text: String,
    label: &'static str,
    lang: Lang,
    cx: &mut Context<AppView>,
) -> Div {
    render_translation_node(
        detail,
        key,
        text.clone(),
        label,
        lang,
        div()
            .min_w_0()
            .text_size(px(theme::typography().body()))
            .child(text)
            .into_any_element(),
        cx,
    )
}

fn render_translation_node(
    detail: &ItemDetail,
    key: String,
    text: String,
    label: &'static str,
    lang: Lang,
    original: AnyElement,
    cx: &mut Context<AppView>,
) -> Div {
    let translated = detail.segment_translations.get(&key).cloned();
    let error = detail.segment_errors.get(&key).cloned();
    let mut node = div()
        .flex()
        .flex_col()
        .gap_1()
        .min_w_0()
        .child(styled_text(label, TextKind::Tiny, theme::MUTED(), false))
        .child(original);
    if let Some(translated) = translated {
        node = node.child(
            div()
                .min_w_0()
                .pl_3()
                .border_l_2()
                .border_color(rgb(theme::BORDER_SOFT()))
                .text_size(px(theme::typography().body()))
                .text_color(rgb(theme::MUTED()))
                .child(translated),
        );
    } else if let Some(error) = error {
        node = node
            .child(workshop_notice(&error, theme::RED()))
            .child(
                Button::new(format!("workshop-translate-retry-{}", key))
                    .ghost()
                    .tab_stop(true)
                    .h(px(workshop_control_height()))
                    .label(pick(lang, "重试翻译", "Retry translation"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.translate_workshop_segment(key.clone(), text.clone(), cx);
                    })),
            );
    }
    node
}


/// A full-screen in-app gallery for the real Steam media strip. It is only
/// built when `images` is non-empty; closing returns to the same detail tab
/// and scroll state without opening an external browser.
pub(super) fn workshop_media_overlay(
    detail: &ItemDetail,
    images: &[String],
    lang: Lang,
    cx: &mut Context<AppView>,
) -> AnyElement {
    if images.is_empty() {
        return div().into_any_element();
    }
    let grid = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(styled_text(
                    format!("{} · {}", pick(lang, "相册", "Gallery"), images.len()),
                    TextKind::H3,
                    theme::TEXT(),
                    true,
                ))
                .child(
                    Button::new("workshop-media-close")
                        .ghost()
                        .tab_stop(true)
                        .h(px(workshop_control_height()))
                        .label(pick(lang, "关闭", "Close"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.workshop_ui.media_open = false;
                            cx.notify();
                        })),
                ),
        )
        .child(
            div().flex().flex_wrap().gap_2().children(images.iter().enumerate().map(
                |(index, url)| {
                    let target = url.clone();
                    let image = detail.gallery.get(url);
                    div().w(px(280.0)).flex().flex_col().gap_1().child(
                        Button::new(("workshop-media-image", index))
                            .ghost()
                            .p_0()
                            .w_full()
                            .tab_stop(true)
                            .accessibility_label(pick(lang, "打开原图", "Open full image"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_workshop_url(&target, cx);
                            }))
                            .child(match image {
                                Some(path) => {
                                    cover(Some(path), 280.0, 158.0, ObjectFit::Contain)
                                        .into_any_element()
                                }
                                None if detail.gallery_failures.contains(url) => div()
                                    .w_full()
                                    .h(px(158.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(styled_text(
                                        pick(lang, "图片加载失败", "Image failed to load"),
                                        TextKind::Tiny,
                                        theme::MUTED(),
                                        false,
                                    ))
                                    .into_any_element(),
                                None => div()
                                    .w_full()
                                    .h(px(158.0))
                                    .rounded_md()
                                    .overflow_hidden()
                                    .child(Skeleton::new().size_full())
                                    .into_any_element(),
                            }),
                    )
                },
            )),
        );
    div()
        .id("workshop-media-overlay")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .occlude()
        .bg(gpui::rgba(0x000000C0))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .id("workshop-media-panel")
                .w_full()
                .max_w(px(920.0))
                .max_h(px(620.0))
                .overflow_y_scroll()
                .rounded_lg()
                .border_1()
                .border_color(rgb(theme::BORDER_SOFT()))
                .bg(rgb(theme::SURFACE()))
                .p_4()
                .child(grid),
        )
        .into_any_element()
}
