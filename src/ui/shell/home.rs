use super::state::*;
use super::prelude::*;

/// Paint one Home artwork frame with the same cover crop the stage uses.
fn home_backdrop_image(frame: &HomeBackdropFrame) -> AnyElement {
    let Some(path) = frame.path.as_ref() else {
        return div().into_any_element();
    };
    let object_fit = crate::ui::pages::settings::background_object_fit(frame.fit);
    let mut image = img(path.clone()).object_fit(object_fit);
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
        if resolved_mode == crate::ui::motion::MotionResolution::Snap {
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
                .spawn(async move { crate::ui::home::cached_home_background(&preview_game) })
                .await;
            if let Some(preview) = preview {
                if load.publish_preview(preview) {
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
            }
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


    /// Home artwork stage sized and clipped to the content container below the
    /// opaque title row and right of the sidebar. The stage never paints under
    /// either shell surface.
    pub(super) fn render_home_backdrop(
        &mut self,
        container_width: f32,
        container_height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(game) = self.active_game() else {
            return div().into_any_element();
        };
        self.request_home_theme(&game, cx);
        let theme = crate::ui::home::home_theme(&game);
        let custom_background = crate::ui::pages::settings::background_layer(&self.settings);
        let background = match custom_background.as_ref() {
            Some((path, fit)) => match fit {
                crate::settings::BackgroundFit::Solid => None,
                _ => Some(path.clone()),
            },
            None => theme.background.clone(),
        };
        let cropped = if background.is_some() && custom_background.is_none() {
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
        let frame = HomeBackdropFrame {
            path: background,
            fit,
            offset,
            size,
        };
        // Bind the painted artwork to the active game, not only to a path.
        // A switch must release the outgoing game's frame immediately; the
        // old request may still be running or finish late and must never
        // leave its picture behind under the new game's name and controls.
        let identity = format!("{}|{:?}|{:?}", game.id, frame.path, frame.fit);
        if self.home_backdrop_key != identity {
            self.home_backdrop_key = identity;
            self.home_backdrop_epoch = self.home_backdrop_epoch.wrapping_add(1);
            self.home_backdrop_prev = None;
            self.home_backdrop_current = Some(frame);
        } else if let Some(current) = self.home_backdrop_current.as_mut() {
            current.offset = offset;
            current.size = size;
        }
        if let Some(current) = self.home_backdrop_current.clone() {
            if current.path.is_some() {
                let image = home_backdrop_image(&current);
                stage = stage.child(image);
            }
        }
        stage.into_any_element()
    }
}
