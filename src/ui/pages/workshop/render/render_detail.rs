use super::super::super::*;
use super::super::state::*;
use super::render_shared::*;
use super::render_media::workshop_media_overlay;
use super::render_browse::workshop_control_height;
use crate::ui::motion::{self, MotionResolution, MotionRun};
use crate::ui::theme;
use gpui_kit::base::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{IconName};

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
        // Only a real Steam media strip fills the gallery. The preview is
        // still shown in the summary, but item details remain reachable when
        // Steam returned no separate gallery media.
        let media = fetched.map(|online| online.images.as_slice()).unwrap_or(&[]);
        let cover_path = detail
            .item
            .preview_path
            .as_ref()
            .or_else(|| detail.gallery.get(&item.preview_url))
            .or_else(|| self.workshop_ui.covers.get(&detail.item.preview_url));
        let steam_url = crate::steam::workshop_item_url(item.app_id, &item.id);
        let account_operation = item
            .id
            .parse::<u64>()
            .ok()
            .and_then(|id| self.workshop_ui.account_ops.get(&(item.app_id, id)).copied());
        let account_busy = account_operation.is_some();
        let previous_label = if self.workshop_ui.detail_history.is_empty() {
            pick(lang, "返回结果", "Back to results")
        } else {
            pick(lang, "返回上一条", "Back")
        };
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                Button::new("workshop-detail-back")
                    .ghost()
                    .tab_stop(true)
                    .h(px(workshop_control_height()))
                    .icon(IconName::ArrowLeft)
                    .label(previous_label)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.back_from_workshop_item(window, cx)),
                    ),
            )
            .child(
                Button::new("workshop-item-steam")
                    .ghost()
                    .tab_stop(true)
                    .h(px(workshop_control_height()))
                    .label(pick(lang, "在 Steam 查看", "View on Steam"))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.open_workshop_url(&steam_url, cx)),
                    ),
            );
        let subscription = (!detail.collection).then(|| {
            if account_busy {
                let operation = account_operation.unwrap_or(AccountOperation::Status);
                return Button::new("workshop-subscription-busy")
                    .ghost()
                    .h(px(workshop_control_height()))
                    .loading(!self.prefs.reduced_motion)
                    .label(operation.label(lang))
                    .into_any_element();
            }
            let Some(state) = detail.account else {
                return Button::new("workshop-subscription-subscribe")
                    .primary()
                    .tab_stop(true)
                    .h(px(workshop_control_height()))
                    .label(pick(lang, "订阅", "Subscribe"))
                    .on_click(
                        cx.listener(|this, _, _, cx| this.workshop_subscription(Some(true), cx)),
                    )
                    .into_any_element();
            };
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    Button::new("workshop-subscription")
                        .tab_stop(true)
                        .h(px(workshop_control_height()))
                        .when(state.subscribed, |button| button.secondary())
                        .when(!state.subscribed, |button| button.primary())
                        .label(if state.subscribed {
                            pick(lang, "取消订阅", "Unsubscribe")
                        } else {
                            pick(lang, "订阅", "Subscribe")
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.workshop_subscription(Some(!state.subscribed), cx);
                        })),
                )
                .into_any_element()
        });
        let status = detail
            .account
            .map(|state| subscription_state_summary(state, lang))
            .or_else(|| workshop_state_label(None, item, lang).map(str::to_string));

        let title_text = item_title(item);
        let title_translation = detail.segment_translations.get("title").cloned();
        let title_error = detail.segment_errors.get("title").cloned();
        let item_summary = div()
            .flex()
            .items_center()
            .gap_4()
            .py_1()
            .child(cover(
                cover_path,
                if self.narrow { 100.0 } else { 140.0 },
                if self.narrow { 100.0 } else { 140.0 },
                ObjectFit::Contain,
            ))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .w_full()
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
                                        Button::new("workshop-translate-retry-title")
                                            .ghost()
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
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .text_color(rgb(theme::MUTED()))
                            .when(!item.creator.is_empty(), |this| {
                                if let Some(url) =
                                    fetched.and_then(|online| online.creator_url.as_ref())
                                {
                                    this.child(external_button(
                                        "workshop-item-creator",
                                        item.creator.clone(),
                                        url.clone(),
                                        cx,
                                    ))
                                } else {
                                    this.child(styled_text(
                                        item.creator.clone(),
                                        TextKind::Small,
                                        theme::MUTED(),
                                        false,
                                    ))
                                }
                            })
                            .when(item.subscriptions != 0, |this| {
                                this.child(styled_text(
                                    format!(
                                        "{} {}",
                                        item.subscriptions,
                                        pick(lang, "订阅", "subscribers")
                                    ),
                                    TextKind::Small,
                                    theme::MUTED(),
                                    false,
                                ))
                            }),
                    )
                    .when(!item.tags.is_empty(), |this| {
                        this.child(
                            div()
                                .truncate()
                                .text_size(px(theme::typography().helper()))
                                .text_color(rgb(theme::MUTED()))
                                .child(item.tags.join(" · ")),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .children(subscription)
                            .when_some(status, |this, label| {
                                this.child(subscription_run.animate(
                                    motion::MotionSpec::preset(motion::MotionPreset::Quick),
                                    motion_resolution,
                                    styled_text(label, TextKind::Small, theme::MUTED(), false),
                                    |label, value| label.opacity(value),
                                ))
                            }),
                    ),
            );
        let media_button = (!media.is_empty()).then(|| {
            Button::new("workshop-detail-media")
                .ghost()
                .tab_stop(true)
                .h(px(workshop_control_height()))
                .label(format!(
                    "{} {}",
                    pick(lang, "相册", "Gallery"),
                    media.len()
                ))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.workshop_ui.media_open = true;
                    cx.notify();
                }))
        });
        let item_alert = detail.detail_error.as_ref().or_else(|| {
            detail
                .online
                .as_ref()
                .and_then(|online| online.warning.as_ref())
        });
        let media_overlay = self.workshop_ui.media_open.then(|| workshop_media_overlay(detail, media, lang, cx));
        let tabs = [
            DetailTab::Description,
            DetailTab::Related,
            DetailTab::Comments,
            DetailTab::Updates,
        ];
        let tab_index = tabs
            .iter()
            .position(|tab| *tab == detail.tab)
            .unwrap_or(0);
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
        let body = match detail.tab {
            DetailTab::Description => self.workshop_description(detail, item, cx).into_any_element(),
            DetailTab::Related => self.workshop_related(detail, cx).into_any_element(),
            DetailTab::Comments => self.workshop_comments(detail, cx).into_any_element(),
            DetailTab::Updates => self.workshop_updates(detail, cx).into_any_element(),
        };
        let body = swap.render("workshop-detail-swap", motion_resolution, body);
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
            .child(item_summary)
            .when_some(detail.account_error.as_ref(), |this, error| {
                this.child(workshop_notice(error, theme::RED()))
            })
            .when_some(item_alert, |this, error| {
                let retry_item = detail.item.clone();
                let collection = detail.collection;
                this.child(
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
                            Button::new("workshop-detail-retry")
                                .secondary()
                                .tab_stop(true)
                                .h(px(workshop_control_height()))
                                .label(pick(lang, "重试详情", "Retry details"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.show_workshop_item(
                                        retry_item.clone(),
                                        collection,
                                        false,
                                        cx,
                                    )
                                })),
                        ),
                )
            })
            .child(detail_tabs)
            .when_some(media_button, |this, button| this.child(div().flex().child(button)))
            .child(
                // The summary above is content-sized; the tab body takes the
                // remaining height and scrolls on its own, so a short window
                // never cuts the last rows off behind a guessed fixed height.
                div()
                    .id("workshop-detail-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.workshop_ui.detail_scroll)
                    .border_t_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(div().max_w(px(920.0)).py_3().pr_3().child(body)),
            )
            .when_some(media_overlay, |this, overlay| this.child(overlay))
            .when(self.workshop_ui.detail_closing, |this| {
                // The old detail is still painted while it slides out; the
                // overlay keeps its controls from receiving clicks.
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude(),
                )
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
                    // Enter from the right, leave to the right on back.
                    this.relative().left(px(24.0 * (1.0 - value)))
                } else {
                    this
                }
            },
        )
    }

}
