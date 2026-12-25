use super::super::AppView;
use super::super::prelude::*;

impl AppView {

    pub(crate) fn render_page(
        &mut self,
        viewport: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Warm the Home theme on every route: hero art on other pages
        // (achievements, saves) uses the same cached theme, and the render
        // path itself only reads memory. In-flight loads are deduplicated.
        if !self.is_unloaded_preview() {
            if let Some(game) = self.active_game() {
                self.request_home_theme(&game, cx);
            }
        }
        match self.route {
            Route::Home => self.page_home(window, cx),
            Route::Library => self.page_library(window, cx),
            Route::Playsets => self.page_playsets(window, cx),
            Route::ModLibrary => self.page_mod_library(window, cx),
            Route::Downloads => self.page_downloads(window, cx),
            Route::Workshop => self.page_workshop(viewport, window, cx),
            Route::ModStudio => self.page_mod_studio(window, cx),
            Route::Dlc => self.page_dlc(window, cx),
            Route::Saves => self.page_saves(window, cx),
            Route::Achievements => self.page_achievements(window, cx),
            Route::Crash => {
                self.crash_page.viewport_width = viewport.width.as_f32();
                self.page_crash(cx)
            }
            Route::Diagnostics => self.page_diagnostics(window, cx),
            Route::Settings => self.page_settings(viewport, window, cx),
            Route::Accounts => self.page_accounts(window, cx),
            Route::Mcp => self.page_mcp(viewport, window, cx),
            Route::Updates => self.page_updates(window, cx),
            Route::Multiplayer => self.page_multiplayer(window, cx),
        }
    }
}
