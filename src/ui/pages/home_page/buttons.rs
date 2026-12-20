use super::prelude::*;
use super::model::*;
use super::helpers::*;

impl AppView {
    /// The primary action. It nine-slices the game's own button texture when
    /// one exists, and otherwise uses the kit's near-white high-contrast
    /// surface. The kit Button under the texture keeps focus, Enter/Space and
    /// accessibility behaviour.
    pub(super) fn home_primary_button<F>(
        &self,
        id: &'static str,
        label: &'static str,
        width: f32,
        height: f32,
        app: &gpui::App,
        theme: &crate::ui::home::HomeTheme,
        ink: HomeInk,
        on_click: F,
    ) -> AnyElement
    where
        F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    {
        if use_native_button_art() {
            if let (Some(art), Some(image)) = (theme.button_art.clone(), theme.button_art_size) {
                let text_color = gpui::rgb(ink.action_fg);
                let mut button = KitButton::new(id)
                    .custom(
                        ButtonCustomVariant::new(app)
                            .foreground(text_color.into())
                            .hover(gpui::rgba(0xFFFFFF12).into())
                            .active(gpui::rgba(0xFFFFFF1E).into()),
                    )
                    .accessibility_id(id)
                    .icon(IconName::Play)
                    .accessibility_label(label)
                    .child(
                        div().min_w_0().truncate().child(
                            Label::new(label)
                                .text_color(gpui::rgb(ink.action_fg))
                                .font_family(self.typography.font_family.clone())
                                .text_size(px(self.typography.button()))
                                .font_bold()
                                .text_center(),
                        ),
                    )
                    .child(div().w(px(16.0)).flex_shrink_0())
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(width))
                    .h(px(height))
                    .rounded(px(8.0))
                    .on_click(on_click);
                if let Some(font) = theme.button_font.clone() {
                    button = button.font_family(font);
                }
                return div()
                    .id(format!("{id}-art"))
                    .relative()
                    .w(px(width))
                    .h(px(height))
                    .flex_shrink_0()
                    .rounded(px(8.0))
                    .overflow_hidden()
                    .children(button_art_slices(&art, image, width, height))
                    .child(button)
                    .into_any_element();
            }
        }
        // The play icon occupies the row before the label, so an equal
        // invisible spacer after it re-centres the text itself instead of the
        // icon+label pair (which reads ~12 DIP right of centre).
        KitButton::new(id)
            .custom(
                ButtonCustomVariant::new(app)
                    .foreground(gpui::rgb(ink.action_fg).into())
                    .hover(gpui::rgb(0xE7E9ED).into())
                    .active(gpui::rgb(0xD7DBE1).into())
                    .shadow(true),
            )
            .accessibility_id(id)
            .icon(IconName::Play)
            .accessibility_label(label)
            .child(div().w(px(16.0)).flex_shrink_0())
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(
                        Label::new(label)
                            .text_color(gpui::rgb(ink.action_fg))
                            .font_family(self.typography.font_family.clone())
                            .text_size(px(self.typography.button()))
                            .font_bold()
                            .text_center(),
                    ),
            )
            .h(px(height))
            .w(px(width))
            .min_w_0()
            .flex_shrink_1()
            .text_size(px(self.typography.button()))
            .rounded(px(8.0))
            .bg(gpui::rgb(0xF6F7F9))
            .text_color(gpui::rgb(ink.action_fg))
            .font_family(self.typography.font_family.clone())
            .on_click(on_click)
            .into_any_element()
    }

    /// Restrained secondary action for Continue: a translucent neutral glass
    /// with a hairline border, keeping the artwork visible.
    pub(super) fn home_secondary_button<F>(
        &self,
        id: &'static str,
        label: &'static str,
        enabled: bool,
        tooltip: &'static str,
        ink: HomeInk,
        width: f32,
        height: f32,
        app: &gpui::App,
        on_click: F,
    ) -> AnyElement
    where
        F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    {
        let mut button = KitButton::new(id)
            .custom(
                ButtonCustomVariant::new(app)
                    .foreground(gpui::rgb(ink.primary).into())
                    .hover(gpui::rgba(0x2A2D36E6).into())
                    .active(gpui::rgba(0x22242CE6).into()),
            )
            .accessibility_id(id)
            .accessibility_label(label)
            .child(
                div().min_w_0().truncate().child(
                    Label::new(label)
                        .text_color(gpui::rgb(ink.primary))
                        .font_family(self.typography.font_family.clone())
                        .text_size(px(self.typography.button()))
                        .font_semibold()
                        .text_center(),
                ),
            )
            .h(px(height))
            .w(px(width))
            .min_w_0()
            .flex_shrink_1()
            .rounded(px(8.0))
            .font_family(self.typography.font_family.clone())
            .text_size(px(self.typography.button()))
            .tooltip(tooltip)
            .disabled(!enabled);
        if enabled {
            button = button
                .bg(gpui::rgba(0x0E1014B8))
                .border_1()
                .border_color(gpui::rgba(0xFFFFFF2E))
                .on_click(on_click);
        } else {
            button = button.opacity(0.55);
        }
        button.into_any_element()
    }

    /// Compact ellipsis trigger with the overflow menu anchored below it.
    pub(super) fn home_more_button(
        &mut self,
        lang: Lang,
        game: &crate::contracts::GameInstallation,
        size: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .relative()
            .h(px(height))
            .flex()
            .items_center()
            .child(
                KitButton::new("home-more")
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .foreground(gpui::rgb(theme::MUTED()).into())
                            .hover(gpui::rgba(0xFFFFFF14).into())
                            .active(gpui::rgba(0xFFFFFF1F).into()),
                    )
                    .accessibility_id("home.more")
                    .icon(IconName::Ellipsis)
                    .tooltip(pick(lang, "更多操作", "More actions"))
                    .w(px(size))
                    .h(px(size))
                    .rounded(px(8.0))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.home_more_open = !this.home_more_open;
                        cx.notify();
                    })),
            )
            .when(self.home_more_open, |this| {
                this.child(self.home_more_menu(game, lang, cx))
            })
            .into_any_element()
    }
}
