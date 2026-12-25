use super::super::super::*;
use super::super::context_menu::{steam_image_menu, steam_link_menu};
use super::super::state::*;
use super::browse::workshop_control_height;
use super::detail::clamped_media_index;
use super::shared::*;
use crate::ui::pages::shared_page::ellipsize;
use crate::ui::theme;
use crate::workshop::online::{parse_workshop_file_id, DescriptionKind, RelatedItem};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use std::sync::atomic::Ordering;

pub(super) fn workshop_description_images(detail: &ItemDetail) -> Vec<String> {
    detail
        .online
        .as_ref()
        .map(|result| {
            result
                .value
                .blocks
                .iter()
                .filter(|block| block.kind == DescriptionKind::Image)
                .map(|block| {
                    block
                        .url
                        .clone()
                        .unwrap_or_else(|| block.text.clone())
                })
                .collect()
        })
        .unwrap_or_default()
}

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
        if blocks.is_empty() && !fallback.is_empty() {
            column = column.child(render_translation_pair(
                detail,
                "description".into(),
                fallback.clone(),
                lang,
                cx,
            ));
        }
        let mut description_image_index = 0usize;
        let inline_max_width = if self.narrow { 560.0 } else { 960.0 };
        let inline_max_height = if self.narrow { 420.0 } else { 620.0 };
        for (index, block) in blocks.iter().enumerate() {
            let key = format!("block:{index}");
            if block.kind == DescriptionKind::Image {
                let image_url = block.url.as_deref().unwrap_or(block.text.as_str());
                let current_image_index = description_image_index;
                description_image_index += 1;
                let image = match detail.gallery.get(image_url) {
                    Some(path) => {
                        let (width, height) =
                            inline_image_size(path, inline_max_width, inline_max_height);
                        div()
                            .id(("workshop-inline-image", index))
                            .w(px(width))
                            .h(px(height))
                            .rounded_md()
                            .overflow_hidden()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.workshop_ui.media_source = MediaSource::Description;
                                this.workshop_ui.media_index = current_image_index;
                                this.workshop_ui.media_open = true;
                                cx.notify();
                            }))
                            .child(
                                img(path.clone())
                                    .size_full()
                                    .object_fit(ObjectFit::Contain)
                                    .with_fallback(|| div().size_full().into_any_element())
                                    .into_any_element(),
                            )
                            .into_any_element()
                    }
                    None if detail.gallery_failures.contains_key(image_url) => {
                        let reason = detail
                            .gallery_failures
                            .get(image_url)
                            .cloned()
                            .unwrap_or_default();
                        let retry = image_url.to_owned();
                        let open_url = image_url.to_owned();
                        div()
                            .id(("workshop-inline-image-failed", index))
                            .w_full()
                            .max_w(px(inline_max_width))
                            .py_3()
                            .px_3()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(theme::BORDER_SOFT()))
                            .bg(rgb(theme::SURFACE()))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(styled_text(
                                        pick(lang, "图片加载失败", "Image failed to load"),
                                        TextKind::Small,
                                        theme::MUTED(),
                                        false,
                                    ))
                                    .when(!reason.is_empty(), |col| {
                                        col.child(styled_text(
                                            ellipsize(&reason, 120),
                                            TextKind::Tiny,
                                            theme::MUTED(),
                                            false,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .when(is_web_url(&open_url), |row| {
                                        row.child(external_button(
                                            ("workshop-inline-image-open", index),
                                            pick(lang, "浏览器打开", "Open in browser"),
                                            open_url.clone(),
                                            cx,
                                        ))
                                    })
                                    .child(
                                        crate::ui::shared::kit_button(("workshop-inline-image-retry", index), crate::ui::shared::ButtonKind::Secondary)
                                            .tab_stop(true)
                                            .h(px(workshop_control_height()))
                                            .label(pick(lang, "图片重试", "Retry image"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let epoch = this
                                                    .workshop_ui
                                                    .detail_epoch
                                                    .load(Ordering::Relaxed);
                                                this.load_workshop_gallery_targets(
                                                    vec![(retry.clone(), true)],
                                                    epoch,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .into_any_element()
                    }
                    None => div()
                        .w_full()
                        .max_w(px(inline_max_width.min(640.0)))
                        .h(px(200.0))
                        .rounded_md()
                        .overflow_hidden()
                        .border_1()
                        .border_color(rgb(theme::BORDER_SOFT()))
                        .child(Skeleton::new().size_full())
                        .into_any_element(),
                };
                column = column.child(
                    div().w_full().flex().child(
                        div()
                            .id(("workshop-inline-image-menu", index))
                            .child(image)
                            .context_menu(steam_image_menu(
                                detail,
                                image_url.to_owned(),
                                detail.gallery.contains_key(image_url).then_some((MediaSource::Description, current_image_index)),
                                lang,
                                cx,
                            )),
                    ),
                );
                continue;
            }
            if block.kind == DescriptionKind::Divider {
                column = column.child(
                    div()
                        .w_full()
                        .h(px(1.0))
                        .my_2()
                        .bg(rgb(theme::BORDER_SOFT())),
                );
                continue;
            }
            if block.kind == DescriptionKind::Link {
                let url = block.url.clone().unwrap_or_else(|| block.text.clone());
                let app_id = detail.item.app_id;
                let link_row: AnyElement = if let Some(target_id) = parse_workshop_file_id(&url) {
                    let placeholder = related_workshop_item(
                        app_id,
                        &RelatedItem {
                            id: target_id.clone(),
                            title: if block.text == url {
                                format!("Workshop #{target_id}")
                            } else {
                                block.text.clone()
                            },
                            preview_url: None,
                        },
                    );
                    let open_url = url.clone();
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            crate::ui::shared::kit_button(
                                ("workshop-inline-mod", index),
                                crate::ui::shared::ButtonKind::Secondary,
                            )
                            .tab_stop(true)
                            .h(px(workshop_control_height()))
                            .label(ellipsize(&item_title(&placeholder), 64))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.show_workshop_item(placeholder.clone(), false, true, cx)
                            })),
                        )
                        .when(is_web_url(&open_url), |row| {
                            row.child(external_button(
                                ("workshop-inline-mod-browser", index),
                                pick(lang, "浏览器打开", "Open in browser"),
                                open_url,
                                cx,
                            ))
                        })
                        .into_any_element()
                } else if is_web_url(&url) {
                    div()
                        .flex()
                        .child(external_button(
                            ("workshop-inline-link", index),
                            ellipsize(&block.text, 80),
                            url.clone(),
                            cx,
                        ))
                        .into_any_element()
                } else {
                    styled_text(block.text.clone(), TextKind::Body, theme::TEXT(), false)
                        .into_any_element()
                };
                column = column.child(
                    div()
                        .id(("workshop-inline-link-menu", index))
                        .when(is_web_url(&url), |row| row.self_start())
                        .child(link_row)
                        .context_menu(steam_link_menu(detail, url, lang, cx)),
                );
                continue;
            }
            let mut body = match block.kind {
                DescriptionKind::Heading => div()
                    .mt_2()
                    .pb_1()
                    .min_w_0()
                    .border_b_1()
                    .border_color(rgb(theme::BORDER_SOFT()))
                    .text_size(px(theme::typography().body() + 3.0))
                    .font_semibold()
                    .child(block.text.clone()),
                DescriptionKind::ListItem => div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap_2()
                    .pl_2()
                    .min_w_0()
                    .text_size(px(theme::typography().body()))
                    .child(div().flex_shrink_0().child("•"))
                    .child(div().flex_1().min_w_0().child(block.text.clone())),
                DescriptionKind::Quote => div()
                    .w_full()
                    .min_w_0()
                    .pl_3()
                    .pr_3()
                    .py_2()
                    .rounded_sm()
                    .border_l_2()
                    .border_color(rgb(theme::ACCENT()))
                    .bg(rgb(theme::SURFACE()))
                    .text_size(px(theme::typography().body()))
                    .text_color(rgb(theme::MUTED()))
                    .child(block.text.clone()),
                DescriptionKind::Code => div()
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(theme::BORDER_SOFT()))
                    .bg(rgb(theme::SURFACE()))
                    .font_family(theme::typography().mono_family)
                    .text_size(px((theme::typography().body() - 1.0).max(11.0)))
                    .child(block.text.clone()),
                DescriptionKind::Paragraph
                | DescriptionKind::Image
                | DescriptionKind::Link
                | DescriptionKind::Divider => div()
                    .min_w_0()
                    .text_size(px(theme::typography().body()))
                    .child(block.text.clone()),
            };
            if let Some(url) = block
                .url
                .as_ref()
                .filter(|url| *url != &block.text && is_web_url(url))
            {
                if let Some(target_id) = parse_workshop_file_id(url) {
                    let placeholder = related_workshop_item(
                        detail.item.app_id,
                        &RelatedItem {
                            id: target_id.clone(),
                            title: format!("Workshop #{target_id}"),
                            preview_url: None,
                        },
                    );
                    let open_url = url.clone();
                    body = body.child(
                        div()
                            .id(("workshop-inline-reference-menu", index))
                            .self_start()
                            .mt_1()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                crate::ui::shared::kit_button(
                                    ("workshop-inline-mod-ref", index),
                                    crate::ui::shared::ButtonKind::Secondary,
                                )
                                .tab_stop(true)
                                .h(px(workshop_control_height()))
                                .label(ellipsize(&item_title(&placeholder), 48))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.show_workshop_item(placeholder.clone(), false, true, cx)
                                })),
                            )
                            .child(external_button(
                                ("workshop-inline-link", index),
                                pick(lang, "浏览器打开", "Open in browser"),
                                open_url,
                                cx,
                            ))
                            .context_menu(steam_link_menu(detail, url.clone(), lang, cx)),
                    );
                } else {
                    body = body.child(
                        div()
                            .id(("workshop-inline-reference-menu", index))
                            .self_start()
                            .mt_1()
                            .flex()
                            .child(external_button(("workshop-inline-link", index), url.clone(), url.clone(), cx))
                            .context_menu(steam_link_menu(detail, url.clone(), lang, cx)),
                    );
                }
            }
            column = column.child(render_translation_node(
                detail,
                key,
                block.text.clone(),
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
            panel = panel.child(
                div()
                    .id(format!("workshop-related-{group}"))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        styled_text(label, TextKind::H3, theme::TEXT(), true)
                            .id(format!("workshop-related-heading-{group}")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(rows.iter().map(|row| {
                                let placeholder = related_workshop_item(app_id, row);
                                crate::ui::shared::kit_button(format!("workshop-{group}-{}", row.id), crate::ui::shared::ButtonKind::Secondary)
                                    .tab_stop(true)
                                    .h(px(workshop_control_height()))
                                    .label(ellipsize(&item_title(&placeholder), 42))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.show_workshop_item(placeholder.clone(), false, true, cx)
                                    }))
                            })),
                    ),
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

fn inline_image_size(path: &std::path::Path, max_width: f32, max_height: f32) -> (f32, f32) {
    let Ok((w, h)) = image::image_dimensions(path) else {
        return (max_width.min(640.0), 360.0_f32.min(max_height));
    };
    if w == 0 || h == 0 {
        return (max_width.min(640.0), 360.0_f32.min(max_height));
    }
    let scale = (max_width / w as f32).min(max_height / h as f32).min(1.0);
    ((w as f32 * scale).round().max(1.0), (h as f32 * scale).round().max(1.0))
}

fn render_translation_pair(
    detail: &ItemDetail,
    key: String,
    text: String,
    lang: Lang,
    cx: &mut Context<AppView>,
) -> Stateful<Div> {
    render_translation_node(
        detail,
        key,
        text.clone(),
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
    lang: Lang,
    original: AnyElement,
    cx: &mut Context<AppView>,
) -> Stateful<Div> {
    let translated = detail.segment_translations.get(&key).cloned();
    let error = detail.segment_errors.get(&key).cloned();
    let mut node = div()
        .id(format!("workshop-block-{key}"))
        .flex()
        .flex_col()
        .gap_1()
        .min_w_0()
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
                crate::ui::shared::kit_button(format!("workshop-translate-retry-{}", key), crate::ui::shared::ButtonKind::Ghost)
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

/// Full-screen in-app lightbox viewer for the showcase gallery or description
/// inline images. Supports prev/next navigation, thumbnail strip, retry on
/// failure, and opening the original URL in a browser when desired.
pub(super) fn workshop_media_overlay(
    detail: &ItemDetail,
    images: &[String],
    selected_index: usize,
    source: MediaSource,
    lang: Lang,
    cx: &mut Context<AppView>,
) -> AnyElement {
    if images.is_empty() {
        return div().into_any_element();
    }
    let count = images.len();
    let active_index = clamped_media_index(selected_index, count);
    let current_url = images[active_index].clone();
    let current_path = detail.gallery.get(&current_url);
    let current_failed = detail.gallery_failures.contains_key(&current_url);
    let heading = match source {
        MediaSource::Gallery => pick(lang, "图集", "Gallery"),
        MediaSource::Description => pick(lang, "简介配图", "Description images"),
    };
    let prev_index = if active_index == 0 {
        count - 1
    } else {
        active_index - 1
    };
    let next_index = if active_index + 1 >= count {
        0
    } else {
        active_index + 1
    };

    let stage: AnyElement = match current_path {
        Some(path) => img(path.clone())
            .size_full()
            .object_fit(ObjectFit::Contain)
            .with_fallback(|| div().size_full().into_any_element())
            .into_any_element(),
        None if current_failed => {
            let reason = detail
                .gallery_failures
                .get(&current_url)
                .cloned()
                .unwrap_or_default();
            let retry_url = current_url.clone();
            let is_description = source == MediaSource::Description;
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .child(styled_text(
                    pick(lang, "图片加载失败", "Image failed to load"),
                    TextKind::Small,
                    theme::MUTED(),
                    false,
                ))
                .when(!reason.is_empty(), |col| {
                    col.child(styled_text(
                        ellipsize(&reason, 120),
                        TextKind::Tiny,
                        theme::MUTED(),
                        false,
                    ))
                })
                .child(
                    crate::ui::shared::kit_button("workshop-media-retry", crate::ui::shared::ButtonKind::Secondary)
                        .tab_stop(true)
                        .h(px(workshop_control_height()))
                        .label(pick(lang, "重试图片", "Retry image"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let epoch = this
                                .workshop_ui
                                .detail_epoch
                                .load(Ordering::Relaxed);
                            this.load_workshop_gallery_targets(
                                vec![(retry_url.clone(), is_description)],
                                epoch,
                                cx,
                            );
                        })),
                )
                .into_any_element()
        }
        None => Skeleton::new().size_full().into_any_element(),
    };

    let open_url = current_url.clone();
    let panel = div()
        .id("workshop-media-panel")
        .w_full()
        .h_full()
        .max_w(px(1120.0))
        .max_h(px(760.0))
        .rounded_lg()
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT()))
        .bg(rgb(theme::SURFACE()))
        .p_4()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(styled_text(
                    format!("{heading} · {} / {count}", active_index + 1),
                    TextKind::H3,
                    theme::TEXT(),
                    true,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when(is_web_url(&open_url), |row| {
                            row.child(
                                crate::ui::shared::kit_button("workshop-media-open-external", crate::ui::shared::ButtonKind::Ghost)
                                    .tab_stop(true)
                                    .h(px(workshop_control_height()))
                                    .label(pick(lang, "打开原图", "Open original"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_workshop_url(&open_url, cx)
                                    })),
                            )
                        })
                        .child(
                            crate::ui::shared::kit_button("workshop-media-close", crate::ui::shared::ButtonKind::Secondary)
                                .tab_stop(true)
                                .h(px(workshop_control_height()))
                                .label(pick(lang, "关闭", "Close"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.workshop_ui.media_open = false;
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .when(count > 1, |row| {
                    row.child(
                        crate::ui::shared::kit_button("workshop-media-prev", crate::ui::shared::ButtonKind::Ghost)
                            .tab_stop(true)
                            .flex_shrink_0()
                            .h(px(40.0))
                            .icon(IconName::ChevronLeft)
                            .accessibility_label(pick(lang, "上一张", "Previous image"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.workshop_ui.media_index = prev_index;
                                cx.notify();
                            })),
                    )
                })
                .child(
                    div()
                        .id("workshop-media-image-menu")
                        .flex_1()
                        .h_full()
                        .min_w_0()
                        .min_h_0()
                        .rounded_md()
                        .overflow_hidden()
                        .bg(gpui::rgba(crate::ui::theme::SCRIM_STRONG()))
                        .child(stage)
                        .context_menu(steam_image_menu(detail, current_url, None, lang, cx)),
                )
                .when(count > 1, |row| {
                    row.child(
                        crate::ui::shared::kit_button("workshop-media-next", crate::ui::shared::ButtonKind::Ghost)
                            .tab_stop(true)
                            .flex_shrink_0()
                            .h(px(40.0))
                            .icon(IconName::ChevronRight)
                            .accessibility_label(pick(lang, "下一张", "Next image"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.workshop_ui.media_index = next_index;
                                cx.notify();
                            })),
                    )
                }),
        )
        .when(count > 1, |container| {
            container.child(
                div()
                    .id("workshop-media-strip")
                    .w_full()
                    .overflow_x_scroll()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pb_1()
                    .children(images.iter().enumerate().map(|(index, url)| {
                        let is_active = index == active_index;
                        let image = detail.gallery.get(url);
                        crate::ui::shared::kit_button(("workshop-media-image", index), crate::ui::shared::ButtonKind::Ghost)
                            .p_0()
                            .flex_shrink_0()
                            .w(px(112.0))
                            .h(px(64.0))
                            .rounded_md()
                            .border_2()
                            .border_color(if is_active {
                                rgb(theme::ACCENT())
                            } else {
                                rgb(theme::BORDER_SOFT())
                            })
                            .overflow_hidden()
                            .tab_stop(true)
                            .accessibility_label(format!(
                                "{heading} {}",
                                index + 1
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.workshop_ui.media_index = index;
                                cx.notify();
                            }))
                            .child(match image {
                                Some(path) => img(path.clone())
                                    .size_full()
                                    .object_fit(ObjectFit::Contain)
                                    .with_fallback(|| div().size_full().into_any_element())
                                    .into_any_element(),
                                None if detail.gallery_failures.contains_key(url) => div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        styled_text(
                                            pick(lang, "失败", "Failed"),
                                            TextKind::Tiny,
                                            theme::MUTED(),
                                            false,
                                        )
                                        .id(("workshop-media-failed", index)),
                                    )
                                    .into_any_element(),
                                None => Skeleton::new().size_full().into_any_element(),
                            })
                    })),
            )
        });

    div()
        .id("workshop-media-overlay")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .p_6()
        .occlude()
        .bg(gpui::rgba(crate::ui::theme::SCRIM_OPAQUE()))
        .flex()
        .items_center()
        .justify_center()
        .child(panel)
        .into_any_element()
}
