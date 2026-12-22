use super::super::AppView;
use super::super::state::*;
use super::super::prelude::*;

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
        if self.route == Route::Diagnostics && route != Route::Diagnostics {
            self.diagnostics_view.stop();
        }
        self.route = route;
        self.confirm = None;
        self.pending_confirm_action = None;
        if let Some(key) = super::super::routes::route_key(route) {
            if self.settings.last_route != key {
                let owned = key.to_string();
                self.settings.last_route = owned.clone();
                let _ = self.settings_store.update(move |settings| {
                    settings.last_route = owned;
                });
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
