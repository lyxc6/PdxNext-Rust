use super::super::super::*;
use super::super::state::*;
use super::browse::workshop_control_height;
use super::media::{workshop_description_images, workshop_media_overlay};
use super::shared::*;
use crate::ui::motion::{self, MotionResolution, MotionRun};
use crate::ui::theme;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

impl AppView {
    pub(super) fn render_workshop_detail(
        &self,
        detail: &ItemDetail,
        detail_run: MotionRun,
        subscription_run: MotionRun,
        motion_resolution: MotionResolution,
        _viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let fetched = detail.online.as_ref().map(|result| &result.value);
        let item = fetched.map_or(&detail.item, |online| &online.item);
        let showcase_images = showcase_media_urls(detail, item, fetched);
        let active_gallery_index =
            clamped_media_index(self.workshop_ui.media_index, showcase_images.len());
        let steam_url = crate::steam::workshop_item_url(item.app_id, &item.id);
        let account_operation = item
            .id
            .parse::<u64>()
            .ok()
            .and_then(|id| self.workshop_ui.account_ops.get(&(item.app_id, id)).copied());
        let account_busy = account_operation.is_some();
        let previous_label = if self.workshop_ui.detail_history.is_empty() {
            pick(lang, "返回", "Back")
        } else {
            pick(lang, "返回上一条", "Back")
        };
        let title_text = item_title(item);
        let title_translation = detail.segment_translations.get("title").cloned();
        let title_error = detail.segment_errors.get("title").cloned();

        // Pinned top header bar: Back / Title + Author / View on Steam.
        let header = self.render_workshop_detail_header(
            detail,
            item,
            fetched,
            previous_label,
            title_text,
            title_translation,
            title_error,
            steam_url,
            cx,
        );

        let item_alert = detail.detail_error.as_ref().or_else(|| {
            detail
                .online
                .as_ref()
                .and_then(|online| online.warning.as_ref())
        });

        let alert_banner = item_alert.map(|error| {
            let retry_item = detail.item.clone();
            let collection = detail.collection;
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(workshop_notice(
                    error,
                    if detail.detail_error.is_some() {
                        theme::RED()
                    } else {
                        theme::MUTED()
                    },
                )))
                .child(
                    kit_button("workshop-detail-retry", ButtonKind::Secondary)
                        .tab_stop(true)
                        .label(pick(lang, "重试详情", "Retry details"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_workshop_item(retry_item.clone(), collection, false, cx)
                        })),
                )
        });

        let overlay_images = match self.workshop_ui.media_source {
            MediaSource::Gallery => showcase_images.clone(),
            MediaSource::Description => workshop_description_images(detail),
        };
        let media_overlay = self.workshop_ui.media_open.then(|| {
            workshop_media_overlay(
                detail,
                &overlay_images,
                self.workshop_ui.media_index,
                self.workshop_ui.media_source,
                lang,
                cx,
            )
        });

        let tabs = [
            DetailTab::Description,
            DetailTab::Related,
            DetailTab::Comments,
            DetailTab::Updates,
        ];
        let tab_index = tabs.iter().position(|tab| *tab == detail.tab).unwrap_or(0);
        self.workshop_ui.detail_tab_swap.sync(tab_index);
        let detail_tabs = crate::ui::shared::tab_bar(
            "workshop-detail-tabs",
            tabs.iter().map(|tab| detail_tab_label(*tab, lang).into()),
            tab_index,
            cx.listener(move |this, index, _, cx| {
                if let Some(tab) = tabs.get(*index).copied() {
                    this.select_workshop_tab(tab, cx);
                }
            }),
        );
        let swap = self.workshop_ui.detail_tab_swap.clone();
        let tab_body = match detail.tab {
            DetailTab::Description => {
                let status = detail
                    .account
                    .map(|state| subscription_state_summary(state, lang))
                    .or_else(|| workshop_state_label(None, item, lang).map(str::to_string));
                let hero = self.render_workshop_overview_hero(
                    detail,
                    item,
                    fetched,
                    &showcase_images,
                    active_gallery_index,
                    account_operation,
                    account_busy,
                    status,
                    subscription_run,
                    motion_resolution,
                    cx,
                );
                let prose = self.workshop_description(detail, item, cx);
                div()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .when_some(hero, |col, hero| col.child(hero))
                    .child(prose)
                    .into_any_element()
            }
            DetailTab::Related => self.workshop_related(detail, cx).into_any_element(),
            DetailTab::Comments => self.workshop_comments(detail, cx).into_any_element(),
            DetailTab::Updates => self.workshop_updates(detail, cx).into_any_element(),
        };
        let tab_body = swap.render("workshop-detail-swap", motion_resolution, tab_body);

        let content = div()
            .w_full()
            .h_full()
            .min_h_0()
            .overflow_hidden()
            .py_3()
            .flex()
            .flex_col()
            .relative()
            .gap_3()
            .child(header)
            .when_some(alert_banner, |this, banner| this.child(banner))
            .child(detail_tabs)
            .child(
                div()
                    .id("workshop-detail-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.workshop_ui.detail_scroll)
                    .child(
                        div()
                            .w_full()
                            .max_w(px(1080.0))
                            .py_4()
                            .pr_3()
                            .child(tab_body),
                    ),
            )
            .when_some(media_overlay, |this, overlay| this.child(overlay))
            .when(self.workshop_ui.detail_closing, |this| {
                this.child(div().absolute().top_0().left_0().size_full().occlude())
            });
        detail_run.animate(
            motion::MotionSpec::preset(motion::MotionPreset::Quick)
                .easing(motion::Easing::EaseInOut)
                .offset((24.0, 0.0), (0.0, 0.0))
                .opacity(0.0, 1.0),
            motion_resolution,
            content,
            move |this, value| {
                let this = this.opacity(value);
                if motion_resolution == MotionResolution::Animate {
                    this.relative().left(px(24.0 * (1.0 - value)))
                } else {
                    this
                }
            },
        )
    }

    #[inline(never)]
    fn render_workshop_detail_header(
        &self,
        detail: &ItemDetail,
        item: &WorkshopItem,
        fetched: Option<&crate::workshop::online::WorkshopDetail>,
        previous_label: &'static str,
        title_text: String,
        title_translation: Option<String>,
        title_error: Option<String>,
        steam_url: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(
                        kit_button("workshop-detail-back", ButtonKind::Secondary)
                            .tab_stop(true)
                            .flex_shrink_0()
                            .icon(IconName::ArrowLeft)
                            .label(previous_label)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.back_from_workshop_item(window, cx)
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(theme::typography().title_size()))
                                    .font_semibold()
                                    .child(title_text.clone()),
                            )
                            .when_some(title_translation, |column, translated| {
                                column.child(
                                    div()
                                        .min_w_0()
                                        .pl_3()
                                        .border_l_2()
                                        .border_color(rgb(theme::BORDER_SOFT()))
                                        .text_size(px(theme::typography().body()))
                                        .text_color(rgb(theme::MUTED()))
                                        .child(translated),
                                )
                            })
                            .when_some(title_error, |column, error| {
                                column
                                    .child(workshop_notice(&error, theme::RED()))
                                    .child(
                                        crate::ui::shared::kit_button("workshop-translate-retry-title", crate::ui::shared::ButtonKind::Ghost)
                                            .tab_stop(true)
                                            .h(px(workshop_control_height()))
                                            .label(pick(lang, "重试翻译", "Retry translation"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.translate_workshop_segment(
                                                    "title".into(),
                                                    title_text.clone(),
                                                    cx,
                                                )
                                            })),
                                    )
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .text_color(rgb(theme::MUTED()))
                                    .when(detail.collection, |row| {
                                        row.child(
                                            div()
                                                .px_2()
                                                .py_0p5()
                                                .rounded_sm()
                                                .border_1()
                                                .border_color(rgb(theme::BORDER_SOFT()))
                                                .bg(rgb(theme::SURFACE()))
                                                .child(styled_text(
                                                    pick(lang, "合集", "Collection"),
                                                    TextKind::Tiny,
                                                    theme::MUTED(),
                                                    false,
                                                )),
                                        )
                                    })
                                    .when(!item.creator.is_empty(), |row| {
                                        if let Some(url) =
                                            fetched.and_then(|online| online.creator_url.as_ref())
                                        {
                                            let url = url.clone();
                                            row.child(
                                                div()
                                                    .id("workshop-item-creator")
                                                    .cursor_pointer()
                                                    .text_size(px(theme::typography().table()))
                                                    .text_color(rgb(theme::MUTED()))
                                                    .hover(|style| style.text_color(rgb(theme::TEXT())))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if is_web_url(&url) {
                                                            this.open_workshop_url(&url, cx);
                                                        }
                                                    }))
                                                    .child(item.creator.clone()),
                                            )
                                        } else {
                                            row.child(styled_text(
                                                item.creator.clone(),
                                                TextKind::Small,
                                                theme::MUTED(),
                                                false,
                                            ))
                                        }
                                    }),
                            ),
                    ),
            )
            .child(
                div().flex_shrink_0().child(
                    kit_button("workshop-item-steam", ButtonKind::Secondary)
                        .tab_stop(true)
                        .icon(IconName::ExternalLink)
                        .label(pick(lang, "在 Steam 查看", "View on Steam"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_workshop_url(&steam_url, cx)
                        })),
                ),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn render_workshop_overview_hero(
        &self,
        detail: &ItemDetail,
        item: &WorkshopItem,
        fetched: Option<&crate::workshop::online::WorkshopDetail>,
        showcase_images: &[String],
        active_index: usize,
        account_operation: Option<AccountOperation>,
        account_busy: bool,
        status: Option<String>,
        subscription_run: MotionRun,
        motion_resolution: MotionResolution,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let gallery = self.render_workshop_showcase(detail, showcase_images, active_index, cx);
        let sidebar = self.render_workshop_sidebar(
            detail,
            item,
            fetched,
            account_operation,
            account_busy,
            status,
            subscription_run,
            motion_resolution,
            cx,
        );
        if gallery.is_none() && sidebar.is_none() {
            return None;
        }
        Some(
            div()
                .w_full()
                .flex()
                .when(self.narrow, |row| row.flex_col())
                .when(!self.narrow, |row| row.items_start())
                .gap_4()
                .when_some(gallery, |row, gallery| {
                    row.child(div().flex_1().min_w_0().w_full().child(gallery))
                })
                .when_some(sidebar, |row, sidebar| row.child(sidebar))
                .into_any_element(),
        )
    }

    #[inline(never)]
    fn render_workshop_sidebar(
        &self,
        detail: &ItemDetail,
        item: &WorkshopItem,
        fetched: Option<&crate::workshop::online::WorkshopDetail>,
        account_operation: Option<AccountOperation>,
        account_busy: bool,
        status: Option<String>,
        subscription_run: MotionRun,
        motion_resolution: MotionResolution,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let lang = self.lang;
        let subscription = (!detail.collection).then(|| {
            if account_busy {
                let operation = account_operation.unwrap_or(AccountOperation::Status);
                return crate::ui::shared::kit_button("workshop-subscription-busy", crate::ui::shared::ButtonKind::Ghost)
                    .w_full()
                    .h(px(workshop_control_height()))
                    .loading(!self.prefs.reduced_motion)
                    .label(operation.label(lang))
                    .into_any_element();
            }
            let Some(state) = detail.account else {
                return crate::ui::shared::kit_button("workshop-subscription-subscribe", crate::ui::shared::ButtonKind::Primary)
                    .tab_stop(true)
                    .w_full()
                    .h(px(workshop_control_height()))
                    .label(pick(lang, "订阅", "Subscribe"))
                    .on_click(
                        cx.listener(|this, _, _, cx| this.workshop_subscription(Some(true), cx)),
                    )
                    .into_any_element();
            };
            crate::ui::shared::kit_button(
                "workshop-subscription",
                if state.subscribed {
                    crate::ui::shared::ButtonKind::Secondary
                } else {
                    crate::ui::shared::ButtonKind::Primary
                },
            )
                .tab_stop(true)
                .w_full()
                .h(px(workshop_control_height()))
                .label(if state.subscribed {
                    pick(lang, "取消订阅", "Unsubscribe")
                } else {
                    pick(lang, "订阅", "Subscribe")
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.workshop_subscription(Some(!state.subscribed), cx);
                }))
                .into_any_element()
        });

        let has_stats = item.subscriptions != 0 || item.views != 0 || item.favorited != 0;
        let related_count = fetched
            .map(|online| online.dependencies.len() + online.collection_items.len())
            .unwrap_or(detail.item.dependency_ids.len());
        let cover_path = resolve_detail_image(self, detail, &item.preview_url)
            .or_else(|| resolve_detail_image(self, detail, &detail.item.preview_url));

        if subscription.is_none()
            && !has_stats
            && item.tags.is_empty()
            && status.is_none()
            && detail.account_error.is_none()
            && related_count == 0
        {
            return None;
        }

        let card = div()
            .when(!self.narrow, |card| card.w(px(280.0)).flex_shrink_0())
            .when(self.narrow, |card| card.w_full())
            .rounded_lg()
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT()))
            .bg(rgb(theme::SURFACE()))
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .when_some(cover_path, |card, path| {
                card.child(
                    div()
                        .w_full()
                        .h(px(148.0))
                        .rounded_md()
                        .overflow_hidden()
                        .bg(gpui::rgba(crate::ui::theme::SCRIM_SOFT()))
                        .child(
                            img(path.clone())
                                .size_full()
                                .object_fit(ObjectFit::Contain)
                                .with_fallback(|| div().size_full().into_any_element())
                                .into_any_element(),
                        ),
                )
            })
            .when_some(subscription, |card, button| {
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(button)
                        .when_some(status.clone(), |col, label| {
                            col.child(subscription_run.animate(
                                motion::MotionSpec::preset(motion::MotionPreset::Quick),
                                motion_resolution,
                                styled_text(label, TextKind::Small, theme::MUTED(), false),
                                |label, value| label.opacity(value),
                            ))
                        })
                        .when_some(detail.account_error.as_ref(), |col, error| {
                            col.child(workshop_notice(error, theme::RED()))
                        }),
                )
            })
            .when(detail.collection && status.is_some(), |card| {
                card.child(styled_text(
                    status.clone().unwrap_or_default(),
                    TextKind::Small,
                    theme::MUTED(),
                    false,
                ))
            })
            .when(has_stats, |card| {
                card.child(
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(rgb(theme::BORDER_SOFT()))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_4()
                        .when(item.subscriptions != 0, |row| {
                            row.child(stat_chip(
                                compact_count(item.subscriptions),
                                pick(lang, "订阅", "Subscribers"),
                            ))
                        })
                        .when(item.favorited != 0, |row| {
                            row.child(stat_chip(
                                compact_count(item.favorited),
                                pick(lang, "收藏", "Favorites"),
                            ))
                        })
                        .when(item.views != 0, |row| {
                            row.child(stat_chip(
                                compact_count(item.views),
                                pick(lang, "浏览", "Visitors"),
                            ))
                        }),
                )
            })
            .when(!item.tags.is_empty(), |card| {
                card.child(
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(rgb(theme::BORDER_SOFT()))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(styled_text(
                            pick(lang, "标签", "Tags"),
                            TextKind::Tiny,
                            theme::MUTED(),
                            false,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .children(item.tags.iter().map(|tag| {
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_sm()
                                        .border_1()
                                        .border_color(rgb(theme::BORDER_SOFT()))
                                        .text_size(px(theme::typography().helper()))
                                        .text_color(rgb(theme::MUTED()))
                                        .child(tag.clone())
                                })),
                        ),
                )
            })
            .when(related_count > 0, |card| {
                card.child(
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(rgb(theme::BORDER_SOFT()))
                        .child(
                            kit_button("workshop-sidebar-related", ButtonKind::Secondary)
                                .w_full()
                                .tab_stop(true)
                                .label(format!(
                                    "{} ({related_count})",
                                    pick(lang, "依赖与合集", "Dependencies & collections")
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.select_workshop_tab(DetailTab::Related, cx);
                                })),
                        ),
                )
            });

        Some(card.into_any_element())
    }

    #[inline(never)]
    fn render_workshop_showcase(
        &self,
        detail: &ItemDetail,
        images: &[String],
        active_index: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let lang = self.lang;
        let hero_height = if self.narrow { 240.0 } else { 380.0 };

        if images.is_empty() {
            if detail.detail_loading {
                return Some(
                    div()
                        .w_full()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(theme::BORDER_SOFT()))
                        .bg(rgb(theme::SURFACE()))
                        .p_2()
                        .child(
                            div()
                                .w_full()
                                .h(px(hero_height))
                                .rounded_md()
                                .bg(gpui::rgba(crate::ui::theme::SCRIM_LIGHT()))
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap_2()
                                .when(!self.prefs.reduced_motion, |col| {
                                    col.child(Spinner::new().large())
                                })
                                .child(styled_text(
                                    pick(lang, "正在加载图集…", "Loading gallery…"),
                                    TextKind::Small,
                                    theme::MUTED(),
                                    false,
                                )),
                        )
                        .into_any_element(),
                );
            }
            return None;
        }

        let current_url = &images[active_index];
        let current_path = resolve_detail_image(self, detail, current_url);
        let current_backdrop = self.workshop_ui.backdrops.get(current_url);
        let current_failed = detail.gallery_failures.contains(current_url);
        let count = images.len();

        // Use a plain clickable `div` instead of `Button` so GPUI does not
        // clip or force an intrinsic aspect ratio over `ObjectFit::Contain`.
        let stage_inner: AnyElement = match current_path {
            Some(path) => div()
                .id("workshop-showcase-open")
                .relative()
                .w_full()
                .h(px(hero_height))
                .rounded_md()
                .overflow_hidden()
                .cursor_pointer()
                .bg(gpui::rgba(crate::ui::theme::SCRIM_MEDIUM()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.workshop_ui.media_source = MediaSource::Gallery;
                    this.workshop_ui.media_index = active_index;
                    this.workshop_ui.media_open = true;
                    cx.notify();
                }))
                .when_some(current_backdrop, |stage, backdrop| {
                    stage.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .opacity(0.35)
                            .child(
                                img(backdrop.clone())
                                    .size_full()
                                    .object_fit(ObjectFit::Fill)
                                    .into_any_element(),
                            ),
                    )
                })
                .child(
                    div().relative().size_full().child(
                        img(path.clone())
                            .size_full()
                            .object_fit(ObjectFit::Contain)
                            .with_fallback(|| div().size_full().into_any_element())
                            .into_any_element(),
                    ),
                )
                .when(count > 1, |stage| {
                    stage.child(
                        div()
                            .absolute()
                            .top_2()
                            .right_2()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(gpui::rgba(crate::ui::theme::SCRIM_HEAVY()))
                            .text_size(px(theme::typography().helper()))
                            .text_color(gpui::rgb(crate::ui::theme::ON_DARK()))
                            .child(format!("{} / {count}", active_index + 1)),
                    )
                })
                .into_any_element(),
            None if current_failed => {
                let retry_url = current_url.clone();
                div()
                    .w_full()
                    .h(px(hero_height))
                    .rounded_md()
                    .bg(gpui::rgba(crate::ui::theme::SCRIM_SOFT()))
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
                    .child(
                        kit_button("workshop-showcase-retry", ButtonKind::Secondary)
                            .tab_stop(true)
                            .label(pick(lang, "重试图片", "Retry image"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let epoch =
                                    this.workshop_ui.detail_epoch.load(Ordering::Relaxed);
                                this.load_workshop_gallery(vec![retry_url.clone()], epoch, cx);
                            })),
                    )
                    .into_any_element()
            }
            None => div()
                .w_full()
                .h(px(hero_height))
                .rounded_md()
                .overflow_hidden()
                .child(Skeleton::new().size_full())
                .into_any_element(),
        };

        let prev_index = if active_index == 0 {
            count.saturating_sub(1)
        } else {
            active_index - 1
        };
        let next_index = if active_index + 1 >= count {
            0
        } else {
            active_index + 1
        };

        let mut card = div()
            .w_full()
            .rounded_lg()
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT()))
            .bg(rgb(theme::SURFACE()))
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(stage_inner);

        if count > 1 || current_path.is_some() {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .when(count > 1, |row| {
                                row.child(
                                    kit_button("workshop-showcase-prev", ButtonKind::Secondary)
                                        .tab_stop(true)
                                        .icon(IconName::ChevronLeft)
                                        .label(pick(lang, "上一张", "Prev"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.workshop_ui.media_index = prev_index;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    kit_button("workshop-showcase-next", ButtonKind::Secondary)
                                        .tab_stop(true)
                                        .icon(IconName::ChevronRight)
                                        .label(pick(lang, "下一张", "Next"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.workshop_ui.media_index = next_index;
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    .when(current_path.is_some(), |row| {
                        row.child(
                            kit_button("workshop-detail-media", ButtonKind::Secondary)
                                .tab_stop(true)
                                .icon(IconName::Maximize)
                                .label(pick(lang, "查看大图", "Expand"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.workshop_ui.media_source = MediaSource::Gallery;
                                    this.workshop_ui.media_index = active_index;
                                    this.workshop_ui.media_open = true;
                                    cx.notify();
                                })),
                        )
                    }),
            );
        }

        if count > 1 {
            let strip = div()
                .id("workshop-showcase-strip")
                .w_full()
                .overflow_x_scroll()
                .flex()
                .items_center()
                .gap_2()
                .pb_1()
                .children(images.iter().enumerate().map(|(index, url)| {
                    let is_active = index == active_index;
                    let thumb_path = resolve_detail_image(self, detail, url);
                    let failed = detail.gallery_failures.contains(url);
                    div()
                        .id(("workshop-showcase-thumb", index))
                        .flex_shrink_0()
                        .w(px(116.0))
                        .h(px(68.0))
                        .rounded_md()
                        .border_2()
                        .border_color(if is_active {
                            rgb(theme::ACCENT())
                        } else {
                            rgb(theme::BORDER_SOFT())
                        })
                        .bg(gpui::rgba(crate::ui::theme::SCRIM_SOFT()))
                        .overflow_hidden()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.workshop_ui.media_index = index;
                            cx.notify();
                        }))
                        .child(match thumb_path {
                            Some(path) => img(path.clone())
                                .size_full()
                                .object_fit(ObjectFit::Contain)
                                .with_fallback(|| div().size_full().into_any_element())
                                .into_any_element(),
                            None if failed => div()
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
                                    .id(("workshop-thumb-failed", index)),
                                )
                                .into_any_element(),
                            None => Skeleton::new().size_full().into_any_element(),
                        })
                }));
            card = card.child(strip);
        }

        Some(card.into_any_element())
    }
}

#[track_caller]
fn stat_chip(value: String, label: &'static str) -> impl IntoElement {
    div()
        .id(label)
        .flex()
        .items_baseline()
        .gap_1()
        .child(
            styled_text(value, TextKind::Body, theme::TEXT(), true)
                .id(format!("workshop-stat-value-{label}")),
        )
        .child(
            styled_text(label, TextKind::Tiny, theme::MUTED(), false)
                .id(format!("workshop-stat-label-{label}")),
        )
}

pub(super) fn clamped_media_index(index: usize, len: usize) -> usize {
    if len == 0 {
        0
    } else {
        index.min(len - 1)
    }
}

/// Ordered showcase image URLs for the detail header carousel.
///
/// Uses the Steam screenshot gallery when present; otherwise falls back to the
/// item's preview image so single-cover mods still present a full preview.
pub(super) fn showcase_media_urls(
    detail: &ItemDetail,
    item: &WorkshopItem,
    fetched: Option<&crate::workshop::online::WorkshopDetail>,
) -> Vec<String> {
    if detail.detail_loading {
        return Vec::new();
    }
    if let Some(online) = fetched {
        if !online.images.is_empty() {
            return online.images.clone();
        }
    }
    if !item.preview_url.is_empty() {
        return vec![item.preview_url.clone()];
    }
    if !detail.item.preview_url.is_empty() {
        return vec![detail.item.preview_url.clone()];
    }
    Vec::new()
}

fn resolve_detail_image<'a>(
    view: &'a AppView,
    detail: &'a ItemDetail,
    url: &str,
) -> Option<&'a PathBuf> {
    if url == detail.item.preview_url {
        if let Some(path) = detail.item.preview_path.as_ref() {
            return Some(path);
        }
    }
    detail
        .gallery
        .get(url)
        .or_else(|| view.workshop_ui.covers.get(url))
}
