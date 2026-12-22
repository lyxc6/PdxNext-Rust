use super::prelude::*;
use super::model::*;

impl AppView {
    pub(super) fn home_news_row(
        &mut self,
        lang: Lang,
        version_label: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let visible: Vec<home_news::NewsSlot> = NEWS_SLOTS
            .into_iter()
            .filter(|slot| !self.home_news.feed.for_slot(*slot).is_empty())
            .collect();
        if visible.is_empty() {
            return div().into_any_element();
        }
        let narrow = home_is_narrow(self.home_news.viewport_width, self.narrow);
        let horizontal_pad = if narrow { 16.0 } else { 32.0 };
        let available = (self.home_news.viewport_width - horizontal_pad * 2.0).max(1.0);
        // Three cards need 967 DIP; drop to two or one instead of
        // overflowing the content area when the sidebar is expanded.
        let max_slots = if narrow || available < 720.0 {
            1
        } else if available < 967.0 {
            2
        } else {
            3
        };
        let visible: Vec<home_news::NewsSlot> = visible.into_iter().take(max_slots).collect();

        self.start_home_carousel(cx);
        let motion_resolution = motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        );
        let body_size = self.typography.body();
        let gap = if narrow { 8.0 } else { 12.0 };
        let card_widths: Vec<f32> = visible
            .iter()
            .map(|slot| news_card_width(*slot, narrow).min(available.max(1.0)))
            .collect();
        let row_width = card_widths.iter().sum::<f32>()
            + gap * (card_widths.len().saturating_sub(1) as f32);
        let mut row = div()
            .id("home-news-row")
            .w_full()
            .max_w(px(if narrow { 620.0 } else { 986.0 }))
            .flex()
            .flex_row()
            .items_start()
            .justify_center()
            .gap(px(gap));

        for (slot, card_width) in visible.into_iter().zip(card_widths.into_iter()) {
            let index = news_slot_index(slot);
            let cards = self.home_news.feed.for_slot(slot);
            let card_index = self.home_news.indices[index].min(cards.len() - 1);
            self.home_news.indices[index] = card_index;
            let hovered = self.home_news.hovered[index];
            let card = cards[card_index].clone();

            let mut card_div = div()
                .id(format!("home-news-card-{index}-{card_index}"))
                .relative()
                .w(px(card_width))
                .h(px(NEWS_CARD_HEIGHT))
                .flex_shrink_0()
                .bg(gpui::rgba(crate::ui::theme::GLASS_SURFACE()))
                .overflow_hidden()
                .rounded(px(6.0))
                .border_1()
                .border_color(gpui::transparent_black())
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if this.home_news.hovered[index] != *hovered {
                        this.home_news.hovered[index] = *hovered;
                        cx.notify();
                    }
                }));

            let has_text = !card.title.trim().is_empty() || !card.body.trim().is_empty();
            let has_dots = cards.len() > 1;
            if let Some(path) = card.image_path.clone() {
                // The real Braze art stays un-dimmed; add a bottom scrim only
                // when overlay copy or carousel dots need contrast.
                card_div = card_div.child(
                    img(path)
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                );
                if has_text || has_dots {
                    let scrim_height = if has_text { 88.0 } else { 32.0 };
                    let scrim_color = if has_text {
                        crate::ui::theme::SCRIM_HEAVY()
                    } else {
                        crate::ui::theme::SCRIM_MEDIUM()
                    };
                    card_div = card_div.child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(px(scrim_height))
                            .bg(gpui::linear_gradient(
                                180.0,
                                gpui::linear_color_stop(gpui::transparent_black(), 0.0),
                                gpui::linear_color_stop(gpui::rgba(scrim_color), 1.0),
                            )),
                    );
                }
            }
            let ink = home_ink_for(false);
            if !card.title.trim().is_empty() || !card.body.trim().is_empty() {
                // Official cards can carry a pure-blue theme colour; keep the
                // overlay copy on the neutral, contrast-safe Home ink pair.
                let mut text_block = div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .px_3()
                    .pb(px(if cards.len() > 1 { 26.0 } else { 12.0 }))
                    .flex()
                    .flex_col()
                    .gap_1();
                if !card.title.trim().is_empty() {
                    text_block = text_block.child(
                        Label::new(card.title.clone())
                            .id(format!("home-news-title-{index}-{card_index}"))
                            .font_family(self.typography.font_family.clone())
                            .text_color(gpui::rgb(home_painted(ink.primary)))
                            .text_size(px(body_size))
                            .font_semibold()
                            .whitespace_nowrap()
                            .text_ellipsis(),
                    );
                }
                if !card.body.trim().is_empty() {
                    text_block = text_block.child(
                        Label::new(card.body.clone())
                            .id(format!("home-news-body-{index}-{card_index}"))
                            .font_family(self.typography.font_family.clone())
                            .text_color(gpui::rgb(home_painted(ink.secondary)))
                            .text_size(px(self.typography.helper()))
                            .whitespace_nowrap()
                            .text_ellipsis(),
                    );
                }
                card_div = card_div.child(text_block);
            }
            if cards.len() > 1 {
                card_div = card_div.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(20.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(4.0))
                        .child(
                            Label::new(
                                (0..cards.len())
                                    .map(|i| if i == card_index { "●" } else { "○" })
                                    .collect::<String>(),
                            )
                            .id(format!("home-news-dots-{index}-{card_index}"))
                            .text_color(gpui::rgb(home_painted(ink.secondary)))
                            .text_size(px(10.0)),
                        ),
                );
            }
            let clickable = card.can_open() && is_http_url(card.link.as_deref().unwrap_or_default());
            let open_url = card.link.clone().unwrap_or_default();
            card_div = card_div
                .aria_label(if clickable {
                    pick(lang, "打开公告", "Open announcement")
                } else {
                    pick(lang, "公告", "Announcement")
                });
            if clickable {
                card_div = card_div
                    .role(gpui_kit::accesskit::Role::Button)
                    .cursor_pointer()
                    .tab_index(0)
                    .focus_visible(|style| style.border_color(gpui::rgb(theme::ACCENT_HOVER())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(error) = open_news_link(&open_url) {
                            this.notify_toast(error.to_string(), Tone::Red, cx);
                        }
                    }));
            } else {
                card_div = card_div.role(gpui_kit::accesskit::Role::Label);
            }
            let mut slot_div = card_div;
            if cards.len() > 1 {
                let previous_index = index;
                slot_div = slot_div.child(
                    div()
                        .id(format!("home-news-prev-{index}"))
                        .role(gpui_kit::accesskit::Role::Button)
                        .aria_label(pick(lang, "上一条公告", "Previous announcement"))
                        .tab_index(0)
                        .absolute()
                        .left(px(8.0))
                        .top(px((NEWS_CARD_HEIGHT - 40.0) / 2.0))
                        .h(px(40.0))
                        .w(px(36.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .opacity(if hovered { 1.0 } else { 0.0 })
                        .cursor_pointer()
                        .focus_visible(|style| {
                            style
                                .opacity(1.0)
                                .border_color(gpui::rgb(theme::ACCENT_HOVER()))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let count = this.home_news.feed.for_slot(NEWS_SLOTS[previous_index]).len();
                            if count > 0 {
                                this.home_news.indices[previous_index] =
                                    (this.home_news.indices[previous_index] + count - 1) % count;
                                cx.notify();
                            }
                        }))
                        .child(
                            Label::new("‹")
                                .id(format!("home-news-prev-label-{index}"))
                                .text_color(gpui::rgb(home_painted(ink.primary)))
                                .text_size(px(18.0)),
                        ),
                );
                let next_index = index;
                slot_div = slot_div.child(
                    div()
                        .id(format!("home-news-next-{index}"))
                        .role(gpui_kit::accesskit::Role::Button)
                        .aria_label(pick(lang, "下一条公告", "Next announcement"))
                        .tab_index(0)
                        .absolute()
                        .right(px(8.0))
                        .top(px((NEWS_CARD_HEIGHT - 40.0) / 2.0))
                        .h(px(40.0))
                        .w(px(36.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .opacity(if hovered { 1.0 } else { 0.0 })
                        .cursor_pointer()
                        .focus_visible(|style| {
                            style
                                .opacity(1.0)
                                .border_color(gpui::rgb(theme::ACCENT_HOVER()))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let count = this.home_news.feed.for_slot(NEWS_SLOTS[next_index]).len();
                            if count > 0 {
                                this.home_news.indices[next_index] =
                                    (this.home_news.indices[next_index] + 1) % count;
                                cx.notify();
                            }
                        }))
                        .child(
                            Label::new("›")
                                .id(format!("home-news-next-label-{index}"))
                                .text_color(gpui::rgb(home_painted(ink.primary)))
                                .text_size(px(18.0)),
                        ),
                );
            }
            let news_motion = motion::MotionSpec::preset(motion::MotionPreset::Quick)
                .resolve(motion_resolution);
            if news_motion.is_static() || !self.settings.performance.skeleton_motion {
                row = row.child(slot_div);
            } else {
                row = row.child(slot_div.with_animation(
                    format!(
                        "home-news-in-{index}-{card_index}-{}",
                        self.home_news.generation
                    ),
                    motion::timed_animation(news_motion.total(), true),
                    move |this, raw| this.opacity(news_motion.opacity(raw)),
                ));
            }
        }
        let version_ink = home_ink_for(false);
        div()
            .w_full()
            .pb(px(48.0))
            .flex()
            .flex_col()
            .items_center()
            .when_some(version_label, |this, text| {
                this.child(
                    div()
                        .w(px(row_width))
                        .mb(px(8.0))
                        .flex()
                        .justify_end()
                        .child(
                            div()
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(gpui::rgba(crate::ui::theme::SCRIM_MEDIUM()))
                                .child(
                                    Label::new(text.to_string())
                                        .id("home-news-version")
                                        .font_family(self.typography.font_family.clone())
                                        .text_color(gpui::rgb(home_painted(version_ink.primary)))
                                        .text_size(px(self.typography.helper()))
                                        .font_semibold(),
                                ),
                        ),
                )
            })
            .child(row)
            .into_any_element()
    }
}
