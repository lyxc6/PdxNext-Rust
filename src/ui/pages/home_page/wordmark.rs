use super::prelude::*;
use super::model::*;
use super::helpers::*;

impl AppView {
    /// The official wordmark, or the game name when the game ships none.
    pub(super) fn home_wordmark(
        &self,
        game: &crate::contracts::GameInstallation,
        display_font: &str,
        logo: &HomeLogoGeometry,
    ) -> AnyElement {
        let theme = crate::ui::home::home_theme(game);
        let display_font = display_font.to_string();
        // The wordmark sits on game artwork, not on a themed surface. A
        // custom palette can set `text` to a pure blue token, so use the
        // neutral Home ink chosen for the actual backdrop instead.
        let ink = home_ink_for(self.home_backdrop_light(theme.light_backdrop));
        let text_color = home_painted(ink.wordmark);
        if self.home_owner_matches(game) {
            if let Some(image) = &self.home_preview_logo {
                if theme.logo.is_none() {
                    return img(image.clone()).size_full().object_fit(ObjectFit::Contain).into_any_element();
                }
                return div().relative().w(px(logo.width)).h(px(logo.height)).overflow_hidden()
                    .child(img(image.clone()).absolute()
                        .left(px(logo.image_left)).top(px(logo.image_top))
                        .w(px(logo.image_width)).h(px(logo.image_height))
                        .object_fit(ObjectFit::Fill)).into_any_element();
            }
        }
        let Some(path) = theme.logo.clone() else {
            return div()
                .w(px(logo.width))
                .flex()
                .justify_center()
                .child(
                    Label::new(game.display_name.clone())
                        .font_family(display_font.clone())
                        .text_color(gpui::rgb(text_color))
                        .text_size(px(home_text_logo_size(logo.width)))
                        .font_semibold(),
                )
                .into_any_element();
        };
        let fallback_name = game.display_name.clone();
        let fallback_font = display_font;
        let fallback_width = logo.width;
        div()
            .relative()
            .w(px(logo.width))
            .h(px(logo.height))
            .overflow_hidden()
            .child(
                img(path)
                    .absolute()
                    .left(px(logo.image_left))
                    .top(px(logo.image_top))
                    .w(px(logo.image_width))
                    .h(px(logo.image_height))
                    .object_fit(ObjectFit::Fill)
                    .with_fallback(move || {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Label::new(fallback_name.clone())
                                    .id("home-wordmark-fallback")
                                    .font_family(fallback_font.clone())
                                    .text_color(gpui::rgb(text_color))
                                    .text_size(px(home_text_logo_size(fallback_width)))
                                    .font_semibold(),
                            )
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

}
