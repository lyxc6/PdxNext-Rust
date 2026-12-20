use super::prelude::*;
use super::model::*;
use super::helpers::*;

impl AppView {
    pub(crate) fn page_home(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let Some(game) = self.active_game() else {
            return if matches!(self.load_state, LoadState::Loading) {
                div()
                    .w_full()
                    .min_h(px(640.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(
                        Label::new(pick(
                            lang,
                            "正在发现已安装游戏…",
                            "Discovering installed games…",
                        ))
                        .text_color(gpui::rgb(theme::MUTED()))
                        .text_sm(),
                    )
                    .into_any_element()
            } else {
                div()
                    .w_full()
                    .min_h(px(640.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .child(
                        Label::new(pick(
                            lang,
                            "尚未发现已安装游戏",
                            "No installed games detected",
                        ))
                        .text_color(gpui::rgb(theme::TEXT()))
                        .text_xl()
                        .font_semibold(),
                    )
                    .child(action_button(
                        "home-go-library",
                        pick(lang, "打开游戏库", "Open Game Library"),
                        ButtonKind::Primary,
                        cx.listener(|this, _, window, cx| this.goto(Route::Library, window, cx)),
                    ))
                    .into_any_element()
            };
        };

        self.refresh_home_news_if_needed(&game, cx);
        self.load_home_theme(&game, cx);

        let theme = crate::ui::home::home_theme(&game);
        let content_width = self.home_news.viewport_width;
        let narrow = home_is_narrow(content_width, self.narrow);
        let page_inset = if narrow { 16.0 } else { 32.0 };
        let action_layout =
            home_action_layout(content_width - page_inset * 2.0, self.typography.scale_percent);
        let display_font = crate::ui::home::home_display_font(&game);
        let logo = home_logo_geometry(&game, &theme, content_width, narrow);
        let action_font = self.typography.font_family.clone();
        let ink = home_ink_for(theme.light_backdrop);
        let action_height = ((if narrow { 42.0 } else { 44.0 }) * action_layout.more_size / 36.0)
            .max(action_layout.more_size);
        let has_continue = game.capabilities.saves && self.saves_page.can_continue();
        let has_saves = game.capabilities.saves;
        let show_continue = has_saves || has_continue;

        let continue_tip = if has_continue {
            pick(lang, "继续最近的存档", "Continue the latest save")
        } else {
            pick(lang, "暂无可继续的存档", "No save available to continue")
        };
        let continue_listener = cx.listener(|this, _, _, cx| this.launch_active_with(true, cx));
        let continue_button = show_continue.then(|| {
            self.home_secondary_button(
                "home-continue",
                pick(lang, "继续游戏", "Continue Game"),
                has_continue,
                continue_tip,
                ink,
                action_layout.button_width,
                action_height,
                cx,
                continue_listener,
            )
        });
        let launch_listener = cx.listener(|this, _, _, cx| this.launch_active(cx));
        let launch_button = self.home_primary_button(
            "home-launch",
            pick(lang, "开始游戏", "Start Game"),
            action_layout.button_width,
            action_height,
            cx,
            &theme,
            ink,
            launch_listener,
        );
        let more_button = self.home_more_button(lang, &game, action_layout.more_size, action_height, cx);

        // The launch group is the only thing on the wordmark axis. Keep the
        // action row and the nearby ellipsis in normal flow so they share the
        // measured content width and cannot collide with the playset control
        // or the news row when the window is short.
        // The launch actions keep the wordmark axis. The ellipsis sits in a
        // symmetric slot only when the row is wide enough; in narrow/wrapped
        // layouts it moves to its own row so it never shifts the primary pair.
        let launch_row = div()
            .w_full()
            .relative()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(action_layout.gap))
            .when_some(continue_button, |this, button| this.child(button))
            .child(launch_button);
        let launch_row = if action_layout.wrap {
            launch_row.flex_col()
        } else {
            launch_row.flex_row().px(px(action_layout.more_size + action_layout.gap))
        };
        let launch_group = if action_layout.wrap {
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .child(launch_row)
                .child(more_button)
        } else {
            div().w_full().relative().child(launch_row).child(
                div()
                    .absolute()
                    .right(px(0.0))
                    .top_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(more_button),
            )
        };

        let version_text = crate::ui::home::home_version_line(lang, &game);
        let app_version = env!("CARGO_PKG_VERSION");
        let version_corner = if narrow {
            format!("PdxNext {app_version}")
        } else {
            format!("PdxNext {app_version} · {} {}", game.display_name, version_text)
        };

        let hero = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .w(px(logo.width))
                    .h(px(logo.height))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(self.home_wordmark(&game, display_font, &logo)),
            )
            .child(div().w_full().mt(px(40.0)).child(launch_group))
            .when(game.capabilities.playsets, |this| {
                this.child(self.home_playset_switcher(lang, &game, cx))
            });
        let motion_resolution = motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        );
        // Match the shell's background crossfade (Standard, 160 ms,
        // ease-in-out) with opacity only: a slide on top of the backdrop fade
        // would stack two motions on the same switch. Reduced/off motion is
        // resolved once through the shared motion module.
        let hero_motion = motion::MotionSpec::preset(motion::MotionPreset::Standard)
            .easing(motion::Easing::EaseInOut)
            .resolve(motion_resolution);
        let hero: AnyElement = if hero_motion.is_static() {
            hero.into_any_element()
        } else {
            hero.with_animation(
                format!("home-hero-in-{}", game.id),
                gpui::Animation::new(hero_motion.total()),
                move |this, raw| {
                    this.opacity(hero_motion.opacity(raw))
                        .mt(px(hero_motion.offset_y(raw)))
                },
            )
            .into_any_element()
        };

        let has_news = self.home_news.feed.for_slot(home_news::NewsSlot::Main).len()
            + self.home_news.feed.for_slot(home_news::NewsSlot::Secondary1).len()
            + self.home_news.feed.for_slot(home_news::NewsSlot::Secondary2).len()
            > 0;

        // The shell reports the real window size, so the stage fills the area
        // under the title row instead of collapsing to its minimum height.
        // No news keeps the whole area for the centred hero. With news, the
        // hero centres in the remaining space and the row takes only the
        // height its real cards need.
        let viewport_height = self.home_news.viewport_height;
        let stage_height = if viewport_height > 200.0 {
            (viewport_height - 36.0).max(320.0)
        } else if narrow {
            480.0
        } else {
            560.0
        };
        div()
            .id("home-stage")
            .relative()
            .w_full()
            .min_h(px(stage_height))
            .pb(px(48.0))
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    // The shell already places this page inside the content
                    // container right of the sidebar; only the page inset is
                    // applied here.
                    .pl(px(page_inset))
                    .pr(px(page_inset))
                    .child(hero),
            )
            .when(has_news, |this| {
                this.child(
                    div()
                        .w_full()
                        .pl(px(page_inset))
                        .pr(px(page_inset))
                        .flex()
                        .justify_center()
                        .child(self.home_news_row(lang, cx)),
                )
            })
            .child(
                div()
                    .absolute()
                    .bottom(px(16.0))
                    .right(px(16.0))
                    .child(
                        Label::new(version_corner)
                            .font_family(action_font)
                            .text_color(gpui::rgb(home_painted(ink.secondary)))
                            .text_size(px(self.typography.helper()))
                            .font_semibold(),
                    ),
            )
            .into_any_element()
    }

    /// Open the anchored playset menu at `anchor_y`.
    pub(super) fn open_playset_menu(&mut self, cx: &mut Context<Self>) {
        self.home_news.open_playset_menu_state();
        cx.notify();
    }

    /// Close the anchored playset menu.
    ///
    /// The menu stays mounted until its exit animation finishes; reopening in
    /// that window reverses from the painted value and cancels the unmount.
    pub(crate) fn close_playset_menu(&mut self, cx: &mut Context<Self>) {
        let Some(generation) = self.home_news.begin_close_playset_menu() else {
            return;
        };
        let resolution = motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        );
        let duration = motion::MotionSpec::preset(motion::MotionPreset::Quick)
            .resolve(resolution)
            .total();
        if duration.is_zero() {
            if self.home_news.finish_close_playset_menu(generation) {
                cx.notify();
            }
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(duration).await;
            let _ = this.update(cx, |this, cx| {
                if this.home_news.finish_close_playset_menu(generation) {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Resolve the active game's theme on the background executor.
    ///
    /// The render path only reads the cache, and the shell backdrop and glass
    /// read the same cache, so one request per game is enough. Requests are
    /// coalesced, a game switch discards the older write-back and failures
    /// back off instead of being retried every frame.
    pub(crate) fn load_home_theme(
        &mut self,
        game: &crate::contracts::GameInstallation,
        cx: &mut Context<Self>,
    ) {
        let Some(load) = crate::ui::home::request_home_theme_load(game) else {
            return;
        };
        let game = game.clone();
        cx.spawn(async move |this, cx| {
            let theme = cx
                .background_executor()
                .spawn(async move { crate::ui::home::resolve_home_theme_blocking(&game) })
                .await;
            let refreshed = crate::ui::home::finish_home_theme_load(load, theme);
            if refreshed {
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    /// Start one bounded background load when the active game changes. The
    /// render path only reads the stored feed; curl and disk IO never run on
    /// the UI thread.
    pub(super) fn refresh_home_news_if_needed(
        &mut self,
        game: &crate::contracts::GameInstallation,
        cx: &mut Context<Self>,
    ) {
        let game_id = game.id.clone();
        if self.home_news.game_id.as_deref() == Some(game_id.as_str()) {
            return;
        }
        self.home_news.game_id = Some(game_id.clone());
        self.home_news.feed = home_news::HomeNewsFeed::default();
        self.home_news.indices = [0; 3];
        self.home_news.hovered = [false; 3];

        self.home_news.generation = self.home_news.generation.wrapping_add(1);
        let generation = self.home_news.generation;
        let allow_online = self.settings.online_images_enabled;
        let game_for_worker = game.clone();
        let cached_game = game.clone();
        cx.spawn(async move |this, cx| {
            let cached = cx
                .background_executor()
                .spawn(async move { home_news::cached_news(&cached_game) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.home_news.generation != generation
                    || this.home_news.game_id.as_deref() != Some(game_id.as_str())
                {
                    return;
                }
                if this.home_news.feed.is_empty() && !cached.is_empty() {
                    this.home_news.feed = cached;
                    cx.notify();
                }
            });

            let feed = cx
                .background_executor()
                .spawn(async move { home_news::load_news(&game_for_worker, allow_online, false) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.home_news.generation != generation
                    || this.home_news.game_id.as_deref() != Some(game_id.as_str())
                {
                    return;
                }
                if !feed.is_empty() || this.home_news.feed.is_empty() {
                    this.home_news.feed = feed;
                }
                this.home_news.indices = [0; 3];
                cx.notify();
            });
        })
        .detach();
    }


    /// Advance the carousel every two seconds while Home is visible. A single
    /// task owns the timer, and it exits as soon as the feed has no multi-card
    /// slot or the route leaves Home, so nothing keeps ticking off-screen.
    pub(super) fn start_home_carousel(&mut self, cx: &mut Context<Self>) {
        if self.home_news.ticking {
            return;
        }
        let has_rotation = NEWS_SLOTS
            .iter()
            .any(|slot| self.home_news.feed.for_slot(*slot).len() > 1);
        if !has_rotation {
            return;
        }
        self.home_news.ticking = true;
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            loop {
                executor.timer(std::time::Duration::from_secs(2)).await;
                let keep_going = this.update(cx, |this, cx| {
                    if this.route != Route::Home {
                        this.home_news.ticking = false;
                        return false;
                    }
                    let mut advanced = false;
                    for slot in NEWS_SLOTS {
                        let index = news_slot_index(slot);
                        let count = this.home_news.feed.for_slot(slot).len();
                        if count > 1 && !this.home_news.hovered[index] {
                            this.home_news.indices[index] =
                                (this.home_news.indices[index] + 1) % count;
                            advanced = true;
                        }
                    }
                    if advanced {
                        cx.notify();
                    }
                    let has_rotation = NEWS_SLOTS
                        .iter()
                        .any(|slot| this.home_news.feed.for_slot(*slot).len() > 1);
                    if !has_rotation {
                        this.home_news.ticking = false;
                    }
                    has_rotation
                })
                .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }
}
