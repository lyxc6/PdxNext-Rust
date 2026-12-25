//! Dedicated preview mode for inspecting every route in unloaded/loading/empty states.
//!
//! Activated only by `--preview-unloaded` or `examples/unloaded_preview.rs`.
//! Normal product runs leave `AppView::unloaded_preview` as `None` and never render the bar.

use std::path::PathBuf;

use crate::ui::shared::{action_button, ButtonKind};
use super::prelude::*;
use super::state::LoadState;
use super::AppView;

pub(crate) const PREVIEW_BAR_HEIGHT: f32 = 36.0;

pub(crate) const ALL_PREVIEW_ROUTES: [Route; 17] = [
    Route::Home,
    Route::Library,
    Route::Playsets,
    Route::ModLibrary,
    Route::Workshop,
    Route::Downloads,
    Route::Multiplayer,
    Route::ModStudio,
    Route::Dlc,
    Route::Saves,
    Route::Achievements,
    Route::Crash,
    Route::Diagnostics,
    Route::Settings,
    Route::Accounts,
    Route::Mcp,
    Route::Updates,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnloadedPreviewState {
    /// Initial startup before game discovery returns anything.
    Discovering,
    /// A game is selected, but page data is still loading.
    #[default]
    Loading,
    /// Discovery finished with zero installed games.
    Empty,
}

impl UnloadedPreviewState {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "discovering" | "discover" | "startup" => Some(Self::Discovering),
            "loading" | "load" | "pending" => Some(Self::Loading),
            "empty" | "none" | "nogame" | "no_game" | "no-game" => Some(Self::Empty),
            _ => None,
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::Discovering, Lang::Zh) => "发现中",
            (Self::Loading, Lang::Zh) => "加载中",
            (Self::Empty, Lang::Zh) => "无游戏",
            (Self::Discovering, Lang::En) => "Discovering",
            (Self::Loading, Lang::En) => "Loading",
            (Self::Empty, Lang::En) => "No game",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnloadedPreviewConfig {
    pub state: UnloadedPreviewState,
    pub initial_route: Route,
}

impl Default for UnloadedPreviewConfig {
    fn default() -> Self {
        Self {
            state: UnloadedPreviewState::Loading,
            initial_route: Route::Home,
        }
    }
}

pub(crate) fn preview_route_index(route: Route) -> usize {
    ALL_PREVIEW_ROUTES
        .iter()
        .position(|candidate| *candidate == route)
        .unwrap_or(0)
}

pub(crate) fn step_preview_route(route: Route, delta: isize) -> Route {
    let len = ALL_PREVIEW_ROUTES.len() as isize;
    let index = preview_route_index(route) as isize;
    let next = (index + delta).rem_euclid(len) as usize;
    ALL_PREVIEW_ROUTES[next]
}

fn preview_placeholder_game() -> GameInstallation {
    let root = PathBuf::from("unloaded-preview");
    GameInstallation {
        id: "ck3".to_string(),
        raw_game_id: "ck3".to_string(),
        display_name: "Crusader Kings III (Preview)".to_string(),
        version: String::new(),
        raw_version: String::new(),
        install_root: root.clone(),
        launcher_settings_path: root.join("launcher-settings.json"),
        user_data_dir: root.join("user-data"),
        exe_path: root.join("ck3.exe"),
        exe_args: Vec::new(),
        format_version: String::new(),
        support: SupportLevel::Full,
        capabilities: Capabilities::for_game("ck3", SupportLevel::Full),
        app_id: Some(1158310),
        theme_file: None,
        dlc_path: root.join("dlc"),
        mod_path: root.join("mod"),
        discovery_source: "unloaded-preview".to_string(),
        missing: false,
    }
}

impl AppView {
    pub(crate) fn is_unloaded_preview(&self) -> bool {
        self.unloaded_preview.is_some()
    }

    pub(crate) fn apply_unloaded_preview_state(&mut self, state: UnloadedPreviewState) {
        self.mods.clear();
        self.mod_inventory_changed();
        self.snapshot = None;
        self.playsets.clear();
        self.playsets_error = None;
        self.selected_playset_id = None;
        self.selected_mod_id = None;
        self.checked_mods.clear();
        self.diagnostics = None;
        self.diagnostics_report_path = None;
        self.achievements_state = None;
        self.achievements_game_id = None;
        self.achievements_error = None;
        self.achievement_selected = None;
        self.home_preview_game = None;
        self.home_preview_logo = None;
        self.home_playset_name = None;
        self.home_restoring = false;
        self.loaded_once = false;
        self.action_error = None;
        self.crash_page.records.clear();
        self.crash_page.selected = None;
        self.crash_page.analysis = None;
        self.crash_page.runtime = None;
        self.crash_page.report = None;
        self.crash_page.error = None;

        match state {
            UnloadedPreviewState::Discovering => {
                self.load_state = LoadState::Loading;
                self.games.clear();
                self.active_game_id = None;
                self.library_selected_id = None;
                self.home_playset_pending = false;
                self.diagnostics_loading = true;
                self.achievements_loading = true;
                self.crash_page.scanning = true;
                self.crash_page.runtime_loading = true;
                self.dlc_page.set_preview_loading(true, None);
                self.saves_page.set_preview_loading(true);
                self.workshop_ui.set_preview_loading(true);
            }
            UnloadedPreviewState::Loading => {
                let game = preview_placeholder_game();
                let game_id = game.id.clone();
                self.load_state = LoadState::Loading;
                self.games = vec![game.clone()];
                self.active_game_id = Some(game_id.clone());
                self.library_selected_id = Some(game_id);
                self.home_playset_pending = true;
                self.diagnostics_loading = true;
                self.achievements_loading = true;
                self.crash_page.scanning = true;
                self.crash_page.runtime_loading = true;
                self.dlc_page.set_preview_loading(true, Some(game));
                self.saves_page.set_preview_loading(true);
                self.workshop_ui.set_preview_loading(true);
            }
            UnloadedPreviewState::Empty => {
                self.load_state = LoadState::Ready;
                self.games.clear();
                self.active_game_id = None;
                self.library_selected_id = None;
                self.home_playset_pending = false;
                self.diagnostics_loading = false;
                self.achievements_loading = false;
                self.crash_page.scanning = false;
                self.crash_page.runtime_loading = false;
                self.dlc_page.set_preview_loading(false, None);
                self.saves_page.set_preview_loading(false);
                self.workshop_ui.set_preview_loading(false);
            }
        }
    }

    pub(crate) fn set_unloaded_preview_state(
        &mut self,
        state: UnloadedPreviewState,
        cx: &mut Context<Self>,
    ) {
        if let Some(config) = self.unloaded_preview.as_mut() {
            config.state = state;
        }
        self.apply_unloaded_preview_state(state);
        cx.notify();
    }

    pub(super) fn render_unloaded_preview_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let config = self.unloaded_preview?;
        let lang = self.lang;
        let current_index = preview_route_index(self.route) + 1;
        let total = ALL_PREVIEW_ROUTES.len();
        let route_name = super::routes::route_label(self.route, lang);
        let prev_route = step_preview_route(self.route, -1);
        let next_route = step_preview_route(self.route, 1);

        let state_buttons = [
            UnloadedPreviewState::Discovering,
            UnloadedPreviewState::Loading,
            UnloadedPreviewState::Empty,
        ]
        .into_iter()
        .map(|state| {
            let active = config.state == state;
            let id = match state {
                UnloadedPreviewState::Discovering => "preview-state-discovering",
                UnloadedPreviewState::Loading => "preview-state-loading",
                UnloadedPreviewState::Empty => "preview-state-empty",
            };
            action_button(
                id,
                state.label(lang),
                if active {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Ghost
                },
                cx.listener(move |this, _, _, cx| this.set_unloaded_preview_state(state, cx)),
            )
        });

        let bar = div()
            .id("unloaded-preview-bar")
            .h(px(PREVIEW_BAR_HEIGHT))
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .bg(gpui::rgb(theme::SURFACE()))
            .border_b_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        Label::new(pick(lang, "未加载预览", "Unloaded Preview"))
                            .text_size(px(12.0))
                            .font_semibold()
                            .text_color(gpui::rgb(theme::ACCENT())),
                    )
                    .children(state_buttons),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(action_button(
                        "preview-route-prev",
                        pick(lang, "上一页", "Prev"),
                        ButtonKind::Ghost,
                        cx.listener(move |this, _, window, cx| this.goto(prev_route, window, cx)),
                    ))
                    .child(
                        Label::new(format!("{route_name}  ({current_index}/{total})"))
                            .text_size(px(12.0))
                            .text_color(gpui::rgb(theme::MUTED())),
                    )
                    .child(action_button(
                        "preview-route-next",
                        pick(lang, "下一页", "Next"),
                        ButtonKind::Ghost,
                        cx.listener(move |this, _, window, cx| this.goto(next_route, window, cx)),
                    )),
            )
            .into_any_element();

        Some(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[::core::prelude::v1::test]
    fn preview_state_parses_aliases() {
        assert_eq!(
            UnloadedPreviewState::parse("discovering"),
            Some(UnloadedPreviewState::Discovering)
        );
        assert_eq!(
            UnloadedPreviewState::parse("loading"),
            Some(UnloadedPreviewState::Loading)
        );
        assert_eq!(
            UnloadedPreviewState::parse("empty"),
            Some(UnloadedPreviewState::Empty)
        );
        assert_eq!(
            UnloadedPreviewState::parse("no-game"),
            Some(UnloadedPreviewState::Empty)
        );
        assert_eq!(UnloadedPreviewState::parse("unknown"), None);
    }

    #[::core::prelude::v1::test]
    fn preview_routes_cover_all_unique_routes() {
        let unique: HashSet<Route> = ALL_PREVIEW_ROUTES.into_iter().collect();
        assert_eq!(unique.len(), ALL_PREVIEW_ROUTES.len());
        assert_eq!(ALL_PREVIEW_ROUTES.len(), 17);
    }

    #[::core::prelude::v1::test]
    fn preview_route_stepping_wraps_both_ways() {
        assert_eq!(step_preview_route(Route::Home, -1), Route::Updates);
        assert_eq!(step_preview_route(Route::Updates, 1), Route::Home);
        assert_eq!(step_preview_route(Route::Home, 1), Route::Library);
    }
}
