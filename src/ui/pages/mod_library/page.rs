//! Mod library page rendering.
//!
//! Plan B: the library is inventory + local playset membership. It never
//! writes the game's load configuration; the page implementation lives in
//! `page_b`, and this entry only keeps the shell's existing call site.

use gpui_kit::*;

use crate::ui::shell::AppView;

impl AppView {
    pub(crate) fn page_mod_library(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.page_mod_library_b(window, cx)
    }
}
