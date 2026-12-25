//! Product pages. Each page family owns its render and interaction code.

mod accounts;
pub(crate) mod home_page;
pub(crate) mod diagnostics;
pub(crate) mod crash;
pub(crate) mod settings;
pub(crate) mod workshop;
pub(crate) mod workshop_studio;
pub(crate) mod achievements;
pub(crate) mod mcp;
pub(crate) mod multiplayer;
pub(crate) mod dlc;
pub(crate) mod updates;
pub(crate) mod saves;


pub(crate) mod library;
pub(crate) mod mod_library;
pub(crate) mod playsets;
pub(crate) mod shared_page;

use gpui_kit::*;

use crate::contracts::*;

use super::shared::*;
use super::shell::AppView;

impl AppView {
    pub(crate) fn page_mod_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.page_mod_studio_real(window, cx)
    }

    pub(crate) fn page_dlc(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        dlc::render(self, window, cx)
    }

    pub(crate) fn page_saves(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        saves::render(self, window, cx)
    }

    pub(crate) fn page_achievements(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        achievements::render(self, window, cx)
    }
    pub(crate) fn page_crash(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.render_crash_page(cx)
    }
    pub(crate) fn page_settings(
        &mut self,
        _viewport: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ensure_theme_editor_loaded(cx);
        let game_id = self.active_game_id.as_deref();
        let section = self.settings_category;
        self.settings_fields.sync(
            game_id,
            section.index(),
            &self.settings,
            &self.settings_input,
            window,
            cx,
        );
        self.render_settings(window, cx)
    }

    pub(crate) fn page_accounts(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_accounts(window, cx)
    }

    pub(crate) fn page_mcp(
        &mut self,
        viewport: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        mcp::render(self, viewport, window, cx)
    }

    pub(crate) fn page_updates(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        updates::render(self, window, cx)
    }

    pub(crate) fn page_multiplayer(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        multiplayer::render(self, _window, cx)
    }
}

