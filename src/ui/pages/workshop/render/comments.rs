use super::super::super::*;
use super::super::context_menu::{append_translate, copy_item, steam_translate_item, with_selection};
use super::super::state::*;
use super::shared::*;
use super::browse::workshop_control_height;
use crate::ui::theme;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};

impl AppView {
    pub(super) fn workshop_comments(&self, detail: &ItemDetail, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let mut body = div().flex().flex_col().gap_3();
        let start = detail.comments_start;
        if let Some(error) = detail.comments_error.as_ref() {
            body = body
                .child(workshop_notice(error, theme::RED()))
                .child(div().flex().child(
                    crate::ui::shared::kit_button("workshop-comments-retry", crate::ui::shared::ButtonKind::Secondary)
                        .tab_stop(true)
                        .h(px(workshop_control_height()))
                        .label(pick(lang, "重试评论", "Retry comments"))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.load_workshop_comments(start, cx)),
                        ),
                ));
        } else if detail.comments_loading || detail.detail_loading {
            body = body.child(workshop_loading(
                pick(lang, "正在加载评论…", "Loading comments…"),
                self.prefs.reduced_motion,
            ));
        }
        let Some(result) = detail.comments.as_ref() else {
            if !detail.comments_loading && !detail.detail_loading && detail.comments_error.is_none()
            {
                body = body.child(styled_text(
                    pick(lang, "Steam 未提供评论", "Comments unavailable"),
                    TextKind::Body,
                    theme::MUTED(),
                    false,
                ));
            }
            return body;
        };
        let comments = &result.value;
        let next = comments.start.saturating_add(COMMENTS_PAGE_SIZE);
        body.when_some(result.warning.as_ref(), |this, warning| {
            this.child(workshop_notice(warning, theme::MUTED()))
        })
        .when(comments.items.is_empty(), |this| {
            this.child(styled_text(
                pick(lang, "暂无评论", "No comments"),
                TextKind::Body,
                theme::MUTED(),
                false,
            ))
        })
        .children(comments.items.iter().enumerate().map(|(index, comment)| {
            let avatar_path = comment
                .author_avatar_url
                .as_deref()
                .and_then(|url| detail.gallery.get(url).cloned());
            let frame_path = comment
                .author_avatar_frame_url
                .as_deref()
                .and_then(|url| detail.gallery.get(url).cloned());
            let status_label = persona_status_label(comment.author_status, lang);
            let key = format!("comment:{}:{index}", comments.start);
            let menu = segment_menu(detail, key.clone(), comment.text.clone(), SegmentKind::Comment, lang, cx);
            div()
                .id(SharedString::from(format!("workshop-{key}")))
                .pb_2()
                .flex()
                .flex_col()
                .gap_1()
                .border_b_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .pl_1()
                        .py_1()
                        .gap_3()
                        .child(persona_avatar(
                            avatar_path,
                            frame_path,
                            comment.author_status,
                            28.0,
                        ))
                        .child(
                            if let Some(url) =
                                comment.author_url.as_ref().filter(|url| is_web_url(url))
                            {
                                external_button(
                                    ("workshop-comment-author", index),
                                    comment.author.clone(),
                                    url.clone(),
                                    cx,
                                )
                            } else {
                                styled_text(
                                    comment.author.clone(),
                                    TextKind::Small,
                                    theme::TEXT(),
                                    true,
                                )
                                .id(("workshop-comment-author-text", index))
                                .into_any_element()
                            },
                        )
                        .when_some(status_label, |row, label| {
                            row.child(styled_text(
                                label,
                                TextKind::Tiny,
                                persona_status_color(comment.author_status),
                                false,
                            ))
                        })
                        .child(
                            styled_text(
                                comment.date.clone(),
                                TextKind::Tiny,
                                theme::MUTED(),
                                false,
                            )
                            .id(("workshop-comment-date", index)),
                        ),
                )
                .child(render_translated_body(
                    detail,
                    key,
                    comment.text.clone(),
                    lang,
                    cx,
                ))
                .context_menu(menu)
        }))
        .when(comments.total > u64::from(COMMENTS_PAGE_SIZE), |this| {
            this.child(
                div().flex().items_center().gap_2().children(page_controls(
                    "workshop-comment-pages",
                    format!(
                        "{} / {}",
                        comments.start / COMMENTS_PAGE_SIZE + 1,
                        comments.total.div_ceil(u64::from(COMMENTS_PAGE_SIZE))
                    ),
                    (!detail.comments_loading && comments.start != 0)
                        .then_some(comments.start.saturating_sub(COMMENTS_PAGE_SIZE)),
                    (!detail.comments_loading && u64::from(next) < comments.total).then_some(next),
                    lang,
                    |this, page, cx| this.load_workshop_comments(page, cx),
                    cx,
                )),
            )
        })
    }

    pub(super) fn workshop_updates(&self, detail: &ItemDetail, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        div()
            .flex()
            .flex_col()
            .gap_3()
            .when(detail.changelog_loading, |this| {
                this.child(workshop_loading(
                    pick(lang, "正在加载更新日志…", "Loading changelog…"),
                    self.prefs.reduced_motion,
                ))
            })
            .when_some(detail.changelog_error.as_ref(), |this, error| {
                this.child(workshop_notice(error, theme::RED()))
                    .child(div().flex().child(
                        crate::ui::shared::kit_button("workshop-changelog-retry", crate::ui::shared::ButtonKind::Secondary)
                            .tab_stop(true)
                            .h(px(workshop_control_height()))
                            .label(pick(lang, "重试更新日志", "Retry changelog"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let page = this
                                    .workshop_ui
                                    .detail
                                    .as_ref()
                                    .map_or(1, |detail| detail.changelog_page);
                                this.load_workshop_changelog(page, cx);
                            })),
                    ))
            })
            .when_some(detail.changelog.as_ref(), |this, result| {
                this.when_some(result.warning.as_ref(), |this, warning| {
                    this.child(workshop_notice(warning, theme::MUTED()))
                })
                .when(result.value.is_empty(), |this| {
                    this.child(styled_text(
                        pick(lang, "暂无更新日志", "No changelog entries"),
                        TextKind::Body,
                        theme::MUTED(),
                        false,
                    ))
                })
                .children(result.value.iter().enumerate().map(|(index, change)| {
                    let key = format!("change:{}:{index}", detail.changelog_result_page);
                    let menu = segment_menu(detail, key.clone(), change.text.clone(), SegmentKind::Changelog, lang, cx);
                    div()
                        .id(SharedString::from(format!("workshop-{key}")))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .pb_2()
                        .border_b_1()
                        .border_color(gpui::rgb(theme::BORDER_SOFT()))
                        .child(
                            styled_text(
                                change.date.clone(),
                                TextKind::Small,
                                theme::TEXT(),
                                true,
                            )
                            .id(("workshop-change-date", index)),
                        )
                        .child(render_translated_body(
                            detail,
                            key,
                            change.text.clone(),
                            lang,
                            cx,
                        ))
                        .context_menu(menu)
                }))
                .when(detail.changelog_page > 1 || !result.value.is_empty(), |this| {
                    let page = detail.changelog_page;
                    let (previous, next) = changelog_page_targets(
                        page,
                        result.value.len(),
                        detail.changelog_loading,
                    );
                    this.child(
                        div().flex().items_center().gap_2().children(page_controls(
                            "workshop-changelog-pages",
                            format!("{page}"),
                            previous,
                            next,
                            lang,
                            |this, page, cx| this.load_workshop_changelog(page, cx),
                            cx,
                        )),
                    )
                })
            })
    }
}

enum SegmentKind {
    Comment,
    Changelog,
}

fn segment_menu(
    detail: &ItemDetail,
    key: String,
    text: String,
    kind: SegmentKind,
    lang: Lang,
    cx: &Context<AppView>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    let (translate_label, copy_label, log_url) = match kind {
        SegmentKind::Comment => (
            pick(lang, "翻译这条评论", "Translate this comment"),
            pick(lang, "复制评论文本", "Copy comment text"),
            None,
        ),
        SegmentKind::Changelog => (
            pick(lang, "翻译这条日志", "Translate this entry"),
            pick(lang, "复制日志文本", "Copy changelog text"),
            detail.item.id.parse::<u64>().ok().filter(|id| *id != 0).map(|id| {
                format!("https://steamcommunity.com/sharedfiles/filedetails/changelog/{id}?p={}", detail.changelog_result_page)
            }),
        ),
    };
    let segment_busy = detail.translating_segments.contains(&key);
    let busy = detail.translation_busy || segment_busy;
    let translate_page = steam_translate_item(detail, lang, cx);
    let view = cx.entity().downgrade();
    move |menu, window, cx| {
        let mut menu = with_selection(menu, window, cx, lang);
        if !text.trim().is_empty() {
            let view = view.clone();
            let source = text.clone();
            let key = key.clone();
            let label = if segment_busy {
                pick(lang, "正在翻译…", "Translating…")
            } else {
                translate_label
            };
            menu = menu
                .item(PopupMenuItem::new(label).disabled(busy).on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.translate_workshop_segment(key.clone(), source.clone(), cx);
                    });
                }))
                .item(copy_item(copy_label, text.clone()));
        }
        if let Some(url) = &log_url {
            menu = menu.link(pick(lang, "在 Steam 网页查看更新日志", "Open changelog on Steam"), url.clone());
        }
        append_translate(menu, translate_page())
    }
}

fn render_translated_body(
    detail: &ItemDetail,
    key: String,
    text: String,
    lang: Lang,
    cx: &mut Context<AppView>,
) -> Div {
    let translated = detail.segment_translations.get(&key).cloned();
    let error = detail.segment_errors.get(&key).cloned();
    let mut body = div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_size(px(theme::typography().body()))
                .child(text.clone()),
        );
    if let Some(translated) = translated {
        body = body.child(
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
        body = body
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
    body
}
