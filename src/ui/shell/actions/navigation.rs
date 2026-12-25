use super::super::AppView;
use super::super::state::*;
use super::super::prelude::*;

impl RoutePersistence {
    pub(in crate::ui::shell) fn flush(&self, path: &std::path::Path) {
        let _writer = self.writer.lock().unwrap_or_else(|error| error.into_inner());
        let pending = self.pending.lock().unwrap_or_else(|error| error.into_inner()).take();
        if let Some(route) = pending {
            if let Err(error) = crate::settings::atomic_write(path, route.as_bytes()) {
                let mut pending = self.pending.lock().unwrap_or_else(|error| error.into_inner());
                pending.get_or_insert(route);
                eprintln!("Could not save last route: {error}");
            }
        }
    }
}

impl AppView {

    pub(crate) fn open_confirm_action(
        &mut self,
        state: ConfirmState,
        action: PendingConfirmAction,
        cx: &mut Context<Self>,
    ) {
        self.pending_confirm_action = Some(action);
        self.confirm = Some(state);
        cx.notify();
    }


    pub(crate) fn goto(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        if self.route == Route::Mcp && route != Route::Mcp {
            self.mcp_page.clear_key_preview();
        }
        if self.route == Route::Multiplayer && route != Route::Multiplayer {
            self.multiplayer.stop();
        }
        if self.route == Route::Diagnostics && route != Route::Diagnostics {
            self.diagnostics_view.stop();
        }
        if self.route == Route::ModLibrary && route != Route::ModLibrary {
            self.release_mod_library_view_cache();
        }
        if self.route == Route::Library && route != Route::Library {
            self.library_home_pending = None;
            self.library_home_prepare = None;
            if route != Route::Home {
                self.image_cache.update(cx, |cache, _| cache.cancel_backdrop());
            }
        }
        self.route = route;
        self.confirm = None;
        self.pending_confirm_action = None;
        if let Some(config) = self.unloaded_preview {
            if route == Route::Settings {
                self.settings_category = crate::ui::pages::settings::SettingsSection::General;
            }
            self.apply_unloaded_preview_state(config.state);
            self.root_focus.focus(window, cx);
            cx.notify();
            return;
        }
        if let Some(key) = super::super::routes::route_key(route) {
            if self.last_restorable_route != route {
                self.last_restorable_route = route;
                let persistence = self.route_persistence.clone();
                *persistence.pending.lock().unwrap_or_else(|error| error.into_inner()) = Some(key);
                let path = self.data_root.join("last-route");
                cx.background_executor().spawn(async move { persistence.flush(&path) }).detach();
            }
        }

        if route == Route::Settings {
            self.settings_category = crate::ui::pages::settings::SettingsSection::General;
        }
        if route == Route::Diagnostics && self.diagnostics.is_none() && !self.diagnostics_loading {
            self.refresh_diagnostics(cx);
        }
        if route == Route::Playsets {
            self.refresh_playsets(cx);
        }
        if route == Route::Dlc {
            self.refresh_dlc_page(cx);
        }
        if route == Route::Workshop {
            self.ensure_workshop(cx);
        }
        if matches!(route, Route::Home | Route::Saves) {
            self.refresh_saves_auto(cx);
        }
        if route == Route::Multiplayer {
            self.multiplayer_refresh_saves(cx);
        }
        if route == Route::Achievements {
            self.refresh_achievements(cx);
            self.restart_achievement_refresh_schedule(cx);
        } else {
            // Stop the timed refresh loop as soon as the page is left.
            self.achievement_refresh_epoch = self.achievement_refresh_epoch.wrapping_add(1);
        }
        if route == Route::Crash {
            self.refresh_crash(cx);
        }
        if route == Route::Library {
            self.warm_library_art(cx);
        }
        if route == Route::ModLibrary && self.effective.is_some() {
            self.search.update(cx, |state, cx| state.focus(window, cx));
        } else if route == Route::ModLibrary {
            self.search.update(cx, |state, cx| state.focus(window, cx));
        } else if route == Route::Library {
            self.library_input
                .update(cx, |state, cx| state.focus(window, cx));
        } else {
            self.root_focus.focus(window, cx);
        }
        cx.notify();
    }
}
