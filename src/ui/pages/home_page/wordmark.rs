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
        let ink = home_ink_for(theme.light_backdrop);
        let text_color = home_painted(ink.wordmark);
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

    /// Secondary actions of the current game.
    pub(super) fn home_more_items(
        &self,
        game: &crate::contracts::GameInstallation,
        lang: Lang,
    ) -> Vec<HomeMenuEntry> {
        let mut items = Vec::new();
        if game.capabilities.playsets {
            items.push(HomeMenuEntry::Route(
                Route::Playsets,
                pick(lang, "播放集", "Playsets"),
            ));
        }
        if game.capabilities.saves {
            items.push(HomeMenuEntry::Route(
                Route::Saves,
                pick(lang, "存档", "Saves"),
            ));
        }
        if game.capabilities.achievements {
            items.push(HomeMenuEntry::Route(
                Route::Achievements,
                pick(lang, "成就", "Achievements"),
            ));
        }
        if game.capabilities.workshop {
            items.push(HomeMenuEntry::Route(
                Route::Workshop,
                pick(lang, "创意工坊", "Workshop"),
            ));
        }
        items.push(HomeMenuEntry::Route(
            Route::Library,
            pick(lang, "切换游戏", "Switch Game"),
        ));
        items.push(HomeMenuEntry::Folder(pick(
            lang,
            "打开安装目录",
            "Open Install Folder",
        )));
        items.push(HomeMenuEntry::Updates(pick(
            lang,
            "检查更新",
            "Check for Updates",
        )));
        items.push(HomeMenuEntry::Route(
            Route::Settings,
            pick(lang, "启动参数…", "Launch Arguments…"),
        ));
        items.push(HomeMenuEntry::Route(
            Route::Settings,
            pick(lang, "设置", "Settings"),
        ));
        items
    }

    /// The `更多` menu itself.
    pub(super) fn home_more_menu(
        &mut self,
        game: &crate::contracts::GameInstallation,
        lang: Lang,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let font = self.typography.font_family.clone();
        let font_size = self.typography.button();
        let items = self.home_more_items(game, lang);
        let mut menu = div()
            .id("home-more-menu")
            .absolute()
            .top(relative(1.0))
            .mt_2()
            .right_0()
            .min_w(px(176.0))
            .flex()
            .flex_col()
            .py_1()
            .rounded_md()
            .bg(gpui::rgb(theme::SURFACE()))
            .border_1()
            .border_color(gpui::rgb(theme::BORDER()))
            .occlude()
            .child(
                div().px_3().pb_2().child(
                    Label::new(pick(lang, "更多操作", "More actions"))
                        .font_family(font.clone())
                        .text_color(gpui::rgb(theme::MUTED()))
                        .text_size(px(self.typography.helper())),
                ),
            );
        for (position, entry) in items.into_iter().enumerate() {
            let label = entry.label();
            menu = menu.child(
                div()
                    .id(("home-more-item", position))
                    .role(gpui_kit::accesskit::Role::Button)
                    .aria_label(label)
                    .accessibility_id(format!("home.more.{position}"))
                    .h(px(36.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .rounded_sm()
                    .cursor_pointer()
                    .tab_index(0)
                    .focus_visible(|style| style.bg(gpui::rgb(theme::SURFACE_ACTIVE())))
                    .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.home_more_open = false;
                        match entry {
                            HomeMenuEntry::Route(route, _) => this.goto(route, window, cx),
                            HomeMenuEntry::Folder(_) => {
                                let root = this
                                    .active_game()
                                    .map(|game| game.install_root)
                                    .unwrap_or_default();
                                if root.as_os_str().is_empty() {
                                    this.notify_toast(
                                        pick(
                                            this.lang,
                                            "安装目录不可用",
                                            "Install folder is unavailable",
                                        ),
                                        Tone::Red,
                                        cx,
                                    );
                                } else if let Err(error) = open_install_folder(&root) {
                                    this.notify_toast(error.to_string(), Tone::Red, cx);
                                }
                            }
                            HomeMenuEntry::Updates(_) => {
                                this.goto(Route::Updates, window, cx);
                                this.check_updates(cx);
                            }
                        }
                    }))
                    .child(
                        Label::new(label)
                            .font_family(font.clone())
                            .text_color(gpui::rgb(theme::TEXT()))
                            .text_size(px(font_size)),
                    ),
            );
        }
        menu.into_any_element()
    }
}
