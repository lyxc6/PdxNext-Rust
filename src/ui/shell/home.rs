use super::state::*;
use super::prelude::*;

/// Paint one Home artwork frame with the same cover crop the stage uses.
fn home_backdrop_image(frame: &HomeBackdropFrame) -> AnyElement {
    let object_fit = crate::ui::pages::settings::background_object_fit(frame.fit);
    let mut image = img(frame.image.clone()).object_fit(object_fit);
    if let (Some((width, height)), Some((left, top))) = (frame.size, frame.offset) {
        image = image
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height));
    } else {
        image = image.absolute().top_0().left_0().size_full();
    }
    image.into_any_element()
}


fn is_settings_shell_route(route: Route) -> bool {
    matches!(
        route,
        Route::Settings | Route::Accounts | Route::Mcp | Route::Updates
    )
}

impl AppView {
    pub(super) fn home_ink(&self) -> (u32, u32) {
        (theme::TEXT(), theme::MUTED())
    }


    /// Shared content transition for every route change.
    ///
    /// The incoming page fades in over 160 ms while rising 5 DIP. The epoch is
    /// keyed by route, so re-rendering the same page never replays it, and a
    /// fast second navigation starts a new generation instead of queueing.
    /// Reduced motion keeps an 80 ms opacity-only fade; motion off snaps.
    pub(super) fn animate_page_change(
        &mut self,
        page: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let route = self.route;
        let settings_internal = is_settings_shell_route(self.page_transition_route)
            && is_settings_shell_route(route);
        if self.page_transition_route != route {
            self.page_transition_route = route;
            if !settings_internal {
                self.page_transition_epoch = self.page_transition_epoch.wrapping_add(1);
            }
        }
        let (resolved_mode, duration) = crate::settings::surface_motion(
            &self.settings,
            crate::settings::MotionSurface::Page,
            self.prefs.reduced_motion || cx.reduce_motion(),
            160,
        );
        if (route == Route::Home && self.page_transition_epoch == 0) || resolved_mode == crate::ui::motion::MotionResolution::Snap {
            return page;
        }
        let slides = matches!(
            resolved_mode,
            crate::ui::motion::MotionResolution::Animate
        );
        div()
            .when(
                matches!(
                    route,
                    Route::Playsets
                        | Route::ModLibrary
                        | Route::Workshop
                        | Route::ModStudio
                        | Route::Saves
                        | Route::Achievements
                        | Route::Settings
                        | Route::Accounts
                        | Route::Mcp
                        | Route::Updates
                ) || (route == Route::Library && !self.narrow),
                |this| this.h_full().min_h_0().flex().flex_col(),
            )
            .child(page)
            .with_animation(
                ("page-content", self.page_transition_epoch as usize),
                crate::ui::motion::timed_animation(duration, true).with_easing(gpui::ease_in_out),
                move |this, delta| {
                    let this = this.opacity(delta);
                    if slides {
                        this.mt(px(5.0 * (1.0 - delta)))
                    } else {
                        this
                    }
                },
            )
            .into_any_element()
    }


    /// Schedule background resolution of the active game's Home theme.
    ///
    /// [`crate::ui::home::home_theme`] is a pure in-memory read; disk IO and image
    /// probing run on the background executor and notify the shell when the
    /// cache changes. In-flight and backoff state live in `home`, so calling
    /// this on every frame is cheap.
    pub(super) fn request_home_theme(&mut self, game: &GameInstallation, cx: &mut Context<Self>) {
        let Some(load) = crate::ui::home::request_home_theme_load(game) else {
            return;
        };
        let game = game.clone();
        cx.spawn(async move |this, cx| {
            // Publish the disk hit before the metadata request can block.
            let preview_game = game.clone();
            let preview = cx
                .background_executor()
                .spawn(async move {
                    crate::ui::home::cached_home_background(&preview_game)
                        .unwrap_or_else(|| crate::ui::home::local_default_theme(&preview_game))
                })
                .await;
            if load.publish_preview(preview) {
                let _ = this.update(cx, |_, cx| cx.notify());
            }
            let theme = cx
                .background_executor()
                .spawn(async move { crate::ui::home::resolve_home_theme_blocking(&game) })
                .await;
            crate::ui::home::finish_home_theme_load(load, theme);
            // A rapid A → B → A switch can invalidate A while still in flight.
            // Repaint once so the active game can retry after that task exits.
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }


    /// Home artwork stage sized and clipped to the content container below the
    /// opaque title row and right of the sidebar. The stage never paints under
    /// either shell surface.
    pub(super) fn render_home_backdrop(
        &mut self,
        container_width: f32,
        container_height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(game) = self.home_display_game() else {
            self.reset_artwork(window, cx);
            return placeholder().into_any_element();
        };
        let owner = (game.id.clone(), game.install_root.clone());
        if self.home_owner.as_ref() != Some(&owner) {
            self.reset_artwork(window, cx);
            self.home_owner = Some(owner);
        }
        if !self.home_restoring {
            self.request_home_theme(&game, cx);
        }
        let mut theme = crate::ui::home::home_theme(&game);
        if let Some(path) = &theme.logo {
            use gpui::ImageCache as _;
            let ready = self.image_cache.update(cx, |cache, cx| {
                cache.load(&gpui::Resource::Path(std::sync::Arc::from(path.as_path())), window, cx)
            });
            if let Some(Ok(image)) = ready {
                self.home_preview_logo = Some(image);
            }
        }
        if self.home_backdrop_key.is_empty() {
            if let Some(frame) = &self.home_backdrop_current {
                let size = frame.image.size(0);
                theme.image_size = Some((size.width.0 as u32, size.height.0 as u32));
            }
        }
        let custom_background = crate::ui::pages::settings::background_layer(&self.settings);
        let background = match custom_background.as_ref() {
            Some((path, fit)) => match fit {
                crate::settings::BackgroundFit::Solid => None,
                _ => Some(path.clone()),
            },
            None => theme.background.clone(),
        };
        let cropped = if (background.is_some() || self.home_backdrop_current.is_some()) && custom_background.is_none() {
            crate::ui::home::home_stage_image(&theme, container_width, container_height)
        } else {
            (None, None)
        };
        let (offset, size) = cropped;
        let mut stage = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .overflow_hidden()
            .bg(gpui::rgb(theme::BG()));
        let fit = match custom_background.as_ref() {
            Some((_, fit)) => *fit,
            None => crate::settings::BackgroundFit::Cover,
        };
        if fit == crate::settings::BackgroundFit::Solid {
            self.retire_frames(window, cx);
            self.home_fade_start = None;
            self.home_backdrop_key.clear();
            return stage.into_any_element();
        }
        let animate = self.settings.performance.image_motion
            && !self.prefs.reduced_motion && !cx.reduce_motion()
            && crate::settings::surface_motion(&self.settings,
                crate::settings::MotionSurface::Page, false, 400).0
                != crate::ui::motion::MotionResolution::Snap;
        let now = std::time::Instant::now();
        let alpha = self.home_fade_start.map_or(1.0, |start| {
            fade_alpha(now.duration_since(start), animate)
        });
        if alpha >= 1.0 {
            if let Some(old) = self.home_backdrop_prev.take() {
                self.image_cache.update(cx, |cache, cx| cache.retire_backdrop(old.image, window, cx));
            }
            self.home_fade_start = None;
        }
        // While a fade is running, only the latest requested path matters.
        if self.home_backdrop_key.is_empty() {
            if let Some(preview) = self.home_backdrop_current.as_mut() {
                preview.offset = offset;
                preview.size = size;
            }
        }
        if let Some(path) = background.as_ref().filter(|_| !self.home_restoring && self.home_fade_start.is_none()) {
            let revision = if custom_background.is_some() {
                gpui::hash(&path.metadata().ok().map(|m| (m.len(), m.modified().ok())))
            } else { 0 };
            let key = format!("{path:?}/{revision}/{fit:?}");
            let ready = self.image_cache.update(cx, |cache, cx| {
                cache.backdrop(path, revision, container_width.max(container_height), window, cx)
            });
            if let Some(image) = ready {
                let pixels = image.clone();
                if self.home_backdrop_key != key {
                    let next = HomeBackdropFrame { image, fit, offset, size };
                    let old = self.home_backdrop_current.replace(next);
                    if animate && old.as_ref().is_none_or(|frame| !std::sync::Arc::ptr_eq(&frame.image, &pixels)) {
                        self.home_backdrop_prev = Some(old.unwrap_or_else(|| HomeBackdropFrame {
                            image: placeholder_pixels(),
                            fit: crate::settings::BackgroundFit::Cover,
                            offset: None,
                            size: None,
                        }));
                        self.home_fade_start = Some(now);
                    } else if let Some(old) = old {
                        if !std::sync::Arc::ptr_eq(&old.image, &pixels) {
                            self.image_cache.update(cx, |cache, cx| cache.retire_backdrop(old.image, window, cx));
                        }
                    }
                    self.home_backdrop_key = key;
                } else if let Some(current) = self.home_backdrop_current.as_mut() {
                    current.offset = offset;
                    current.size = size;
                    if !std::sync::Arc::ptr_eq(&current.image, &image) {
                        let old = std::mem::replace(&mut current.image, image);
                        self.image_cache.update(cx, |cache, cx| cache.retire_backdrop(old, window, cx));
                    }
                }
                let playset = self.playsets.iter().find(|set| set.game_id == game.id && set.active)
                    .map(|set| set.name.clone());
                let news = &self.home_news.feed.items;
                let save_key = format!("{:?}/{:?}/{:?}/{}/{}", self.home_owner, game.version, theme.logo.as_ref().filter(|_| self.home_preview_logo.is_some()),
                    self.home_backdrop_key, gpui::hash(&(&playset, news)));
                if self.effective.is_none() && !self.home_playset_pending && self.home_saved != save_key && self.home_write.is_none() {
                    let display = super::home_preview::DisplayData {
                        playset, news: news.clone(), key: save_key.clone(),
                    };
                    let root = self.data_root.clone();
                    let logo = self.home_preview_logo.clone();
                    let custom = custom_background.map(|(p, _)| p);
                    self.home_saved = save_key;
                    self.home_write = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().spawn(async move {
                            super::home_preview::save_display(&root, &game, &pixels, logo.as_deref(), custom.as_deref(), display);
                        }).await;
                        let _ = this.update(cx, |this, cx| {
                            this.home_write = None;
                            cx.notify();
                        });
                    }));
                }
            }
        }
        if let Some(previous) = &self.home_backdrop_prev {
            stage = stage.child(home_backdrop_image(previous));
        }
        if let Some(current) = &self.home_backdrop_current {
            let mut layer = div().absolute().top_0().left_0().size_full();
            if let Some(start) = self.home_fade_start {
                layer = layer.opacity(fade_alpha(now.duration_since(start), animate));
                window.request_animation_frame();
            }
            stage = stage.child(layer.child(home_backdrop_image(current)));
        } else {
            stage = stage.child(placeholder());
        }
        stage.into_any_element()
    }

    pub(crate) fn home_owner_matches(&self, game: &GameInstallation) -> bool {
        self.home_owner.as_ref().is_some_and(|(id, root)| id == &game.id && root == &game.install_root)
    }

    fn retire_frames(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for frame in [self.home_backdrop_prev.take(), self.home_backdrop_current.take()].into_iter().flatten() {
            self.image_cache.update(cx, |cache, cx| cache.retire_backdrop(frame.image, window, cx));
        }
    }

    fn reset_artwork(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.retire_frames(window, cx);
        self.home_backdrop_key.clear();
        self.home_owner = None;
        self.home_preview_logo = None;
        self.home_playset_name = None;
        self.home_fade_start = None;
    }

    pub(super) fn restore_home_preview(&mut self, (record, image, logo): super::home_preview::Preview) {
        let game = record.game;
        if self.settings.selected_game_id.as_ref().is_some_and(|id| id != &game.id)
            || self.settings.background_image != record.custom_background {
            return;
        }
        self.home_owner = Some((game.id.clone(), game.install_root.clone()));
        self.home_playset_pending = game.capabilities.playsets;
        self.home_playset_name = record.display.playset;
        self.home_saved = record.display.key;
        self.home_news.feed.items = record.display.news;
        self.home_preview_game = Some(game);
        self.home_preview_logo = logo;
        self.home_restoring = true;
        let fit = crate::ui::pages::settings::background_layer(&self.settings)
            .map_or(crate::settings::BackgroundFit::Cover, |(_, fit)| fit);
        self.home_backdrop_current = Some(HomeBackdropFrame { image, fit, offset: None, size: None });
    }
}

fn fade_alpha(elapsed: Duration, animate: bool) -> f32 {
    if !animate { return 1.0; }
    let t = (elapsed.as_secs_f32() / 0.4).min(1.0);
    t * t * (3.0 - 2.0 * t)
}

fn placeholder() -> impl IntoElement {
    img(placeholder_pixels()).absolute().top_0().left_0().size_full().object_fit(gpui::ObjectFit::Cover)
}

fn placeholder_pixels() -> std::sync::Arc<gpui::RenderImage> {
    // Already decoded, even when the installation has no usable artwork.
    static ART: std::sync::OnceLock<std::sync::Arc<gpui::RenderImage>> = std::sync::OnceLock::new();
    let image = ART.get_or_init(|| {
        let pixels = image::RgbaImage::from_fn(320, 180, |x, y| {
            let light = ((320 - x) * (180 - y) / 1500) as u8;
            image::Rgba([36 + light, 28 + light, 22 + light / 2, 255])
        });
        std::sync::Arc::new(gpui::RenderImage::new([image::Frame::new(pixels)]))
    });
    image.clone()
}

#[cfg(test)]
mod tests {
    use super::{fade_alpha, Duration};

    #[test]
    fn home_fade_keeps_opaque_base_and_finishes() {
        assert_eq!(fade_alpha(Duration::ZERO, true), 0.0);
        assert_eq!(fade_alpha(Duration::from_millis(200), true), 0.5);
        assert_eq!(fade_alpha(Duration::from_millis(400), true), 1.0);
        assert_eq!(fade_alpha(Duration::from_secs(2), true), 1.0);
        assert_eq!(fade_alpha(Duration::ZERO, false), 1.0);
    }
}
