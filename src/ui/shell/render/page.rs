use super::super::AppView;
use super::super::shared::*;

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
        if let Some(game) = self.active_game() {
            self.request_home_theme(&game, cx);
        }
        match self.route {
            Route::Home => self.page_home(cx),
            Route::Library => self.page_library(cx),
            Route::Playsets => self.page_playsets(cx),
            Route::ModLibrary => self.page_mod_library(cx),
            Route::Workshop => self.page_workshop(viewport, cx),
            Route::ModStudio => self.page_mod_studio(cx),
            Route::Dlc => self.page_dlc(cx),
            Route::Saves => self.page_saves(cx),
            Route::Achievements => self.page_achievements(cx),
            Route::Crash => {
                self.crash_page.viewport_width = viewport.width.as_f32();
                self.page_crash(cx)
            }
            Route::Diagnostics => self.page_diagnostics(window, cx),
            Route::Settings => self.page_settings(viewport, window, cx),
            Route::Accounts => self.page_accounts(cx),
            Route::Mcp => self.page_mcp(viewport, cx),
            Route::Updates => self.page_updates(cx),
        }
    }
}
