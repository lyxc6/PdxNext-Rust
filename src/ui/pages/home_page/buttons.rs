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
        enabled: bool,
        tooltip: &'static str,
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
                let text_color = gpui::rgb(home_painted(ink.action_fg));
                let mut button = KitButton::new(id)
                    .custom(
                        ButtonCustomVariant::new(app)
                            .foreground(text_color.into())
                            .hover(gpui::rgba(crate::ui::theme::OVERLAY_HOVER()).into())
                            .active(gpui::rgba(crate::ui::theme::OVERLAY_ACTIVE()).into()),
                    )
                    .accessibility_id(id)
                    .accessibility_label(label)
                    .child(
                        div().min_w_0().truncate().child(
                            Label::new(label)
                                .text_color(gpui::rgb(home_painted(ink.action_fg)))
                                .font_family(self.typography.font_family.clone())
                                .text_size(px(self.typography.button()))
                                .font_bold()
                                .text_center(),
                        ),
                    )
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(width))
                    .h(px(height))
                    .rounded(px(8.0))
                    .tooltip(tooltip)
                    .disabled(!enabled);
                if enabled {
                    button = button.on_click(on_click);
                } else {
                    button = button.opacity(0.72);
                }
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
        // The official Kit button centres the label itself; no decorative icon or
        // fake spacer may shift the text axis.
        let mut button = KitButton::new(id)
            .custom(
                ButtonCustomVariant::new(app)
                    .foreground(gpui::rgb(home_painted(ink.action_fg)).into())
                    .hover(gpui::rgb(crate::ui::theme::HOME_PRIMARY_HOVER()).into())
                    .active(gpui::rgb(crate::ui::theme::HOME_PRIMARY_ACTIVE()).into())
                    .shadow(true),
            )
            .accessibility_id(id)
            .accessibility_label(label)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(
                        Label::new(label)
                            .text_color(gpui::rgb(home_painted(ink.action_fg)))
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
            .bg(gpui::rgb(crate::ui::theme::HOME_PRIMARY_BG()))
            .text_color(gpui::rgb(home_painted(ink.action_fg)))
            .font_family(self.typography.font_family.clone())
            .tooltip(tooltip)
            .disabled(!enabled);
        if enabled {
            button = button.on_click(on_click);
        } else {
            button = button.opacity(0.72);
        }
        button.into_any_element()
    }

    /// Restrained secondary action for Continue: a translucent dark glass
    /// surface with a hairline border and fixed light ink so the label stays
    /// readable over both bright and dark artwork.
    pub(super) fn home_secondary_button<F>(
        &self,
        id: &'static str,
        label: &'static str,
        enabled: bool,
        tooltip: &'static str,
        width: f32,
        height: f32,
        app: &gpui::App,
        on_click: F,
    ) -> AnyElement
    where
        F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    {
        let text_color = if enabled {
            HOME_SECONDARY_FG
        } else {
            HOME_SECONDARY_FG_DISABLED
        };
        let mut button = KitButton::new(id)
            .custom(
                ButtonCustomVariant::new(app)
                    .foreground(gpui::rgb(home_painted(text_color)).into())
                    .hover(gpui::rgba(HOME_SECONDARY_HOVER).into())
                    .active(gpui::rgba(HOME_SECONDARY_ACTIVE).into()),
            )
            .accessibility_id(id)
            .accessibility_label(label)
            .child(
                div().min_w_0().truncate().child(
                    Label::new(label)
                        .text_color(gpui::rgb(home_painted(text_color)))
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
            .border_1()
            .tooltip(tooltip)
            .disabled(!enabled);
        if enabled {
            button = button
                .bg(gpui::rgba(HOME_SECONDARY_BG))
                .border_color(gpui::rgba(HOME_SECONDARY_BORDER))
                .on_click(on_click);
        } else {
            button = button
                .bg(gpui::rgba(HOME_SECONDARY_BG_DISABLED))
                .border_color(gpui::rgba(HOME_SECONDARY_BORDER_DISABLED))
                .opacity(0.75);
        }
        button.into_any_element()
    }

}
