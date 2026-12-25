use super::super::AppView;
use super::super::state::*;
use super::super::prelude::*;

impl AppView {

    pub(crate) fn is_demo(&self) -> bool {
        matches!(
            self.options.as_ref().map(|options| options.mode),
            Some(LaunchMode::Demo)
        )
    }


    pub(crate) fn home_display_game(&self) -> Option<GameInstallation> {
        self.active_game().or_else(|| self.home_preview_game.clone())
    }

    pub(crate) fn active_game(&self) -> Option<GameInstallation> {
        if let Some(options) = self.effective.as_ref() {
            return Some(data::game_installation(options, self.snapshot.as_ref()));
        }
        let id = self.active_game_id.as_ref()?;
        self.games.iter().find(|game| &game.id == id).cloned()
    }

    pub(crate) fn config_read_only(&self) -> bool {
        if self.effective.is_some() {
            self.snapshot
                .as_ref()
                .map(|snapshot| snapshot.read_only)
                .unwrap_or(false)
        } else if self.active_game().is_some_and(|game| crate::mods::cities1::is_cities1(&game)) {
            self.mods.iter().any(|entry| {
                entry
                    .tags
                    .iter()
                    .any(|tag| tag == "state-error" || tag == "state-conflict")
            })
        } else {
            self.product_read_only
        }
    }


    pub(crate) fn warning_list(&self) -> Vec<String> {
        if self.effective.is_some() {
            self.snapshot
                .as_ref()
                .map(|snapshot| snapshot.warnings.clone())
                .unwrap_or_default()
        } else {
            self.product_warnings.clone()
        }
    }


    pub(crate) fn has_data(&self) -> bool {
        if self.effective.is_some() {
            self.snapshot.is_some()
        } else {
            self.loaded_once
        }
    }


    pub(crate) fn start_discovery(&mut self, cx: &mut Context<Self>) {
        self.load_state = LoadState::Loading;
        self.action_error = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::games::discover_games() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.home_restoring = false;
                this.home_preview_game = None;
                match result {
                    Ok(games) => {
                        if this.settings.startup_logging && this.diagnostics_view.startup_ms.is_none() {
                            this.diagnostics_view.startup_ms = crate::diagnostics::startup_elapsed_ms(&this.data_root);
                        }
                        this.games = games;
                        let preferred = this
                            .settings
                            .selected_game_id
                            .clone()
                            .filter(|id| this.games.iter().any(|game| &game.id == id));
                        let active = preferred
                            .or_else(|| this.active_game_id.clone())
                            .filter(|id| this.games.iter().any(|game| &game.id == id))
                            .or_else(|| this.games.first().map(|game| game.id.clone()));
                        this.active_game_id = active;
                        this.home_playset_pending = this.active_game().is_some_and(|game| game.capabilities.playsets);
                        this.sync_global_accent();
                        if this
                            .library_selected_id
                            .as_ref()
                            .is_none_or(|id| !this.games.iter().any(|game| &game.id == id))
                        {
                            this.library_selected_id = this.active_game_id.clone();
                        }
                        if this.active_game_id.is_some() {
                            this.start_load_active(cx);
                            this.warm_library_art(cx);
                            match this.route {
                                Route::Home | Route::Saves => this.refresh_saves_auto(cx),
                                Route::Achievements => this.refresh_achievements(cx),
                                Route::Crash => this.refresh_crash(cx),
                                Route::Workshop => this.ensure_workshop(cx),
                                Route::Multiplayer => this.multiplayer_refresh_saves(cx),
                                _ => {}
                            }
                        } else {
                            this.loaded_once = false;
                            this.load_state = LoadState::Ready;
                        }
                    }
                    Err(error) => {
                        this.home_playset_pending = false;
                        this.games.clear();
                        this.active_game_id = None;
                        this.sync_global_accent();
                        this.loaded_once = false;
                        this.load_state = LoadState::Error(error.to_string());
                    }
                }
                cx.notify();
            });
            _ = cx;
        })
        .detach();
    }


    pub(crate) fn set_active_game(&mut self, game_id: String, cx: &mut Context<Self>) {
        if self.active_game_id.as_deref() == Some(game_id.as_str()) {
            return;
        }
        self.active_game_id = Some(game_id.clone());
        self.home_playset_pending = false;
        self.home_playset_name = None;
        self.sync_global_accent();
        self.library_selected_id = self.active_game_id.clone();
        match self
            .settings_store
            .update(|settings| settings.selected_game_id = Some(game_id.clone()))
        {
            Ok(saved) => self.settings = saved,
            Err(error) => {
                self.action_error = Some(error.to_string());
            }
        }
        self.mods.clear();
        self.mod_inventory_changed();
        self.snapshot = None;
        self.loaded_once = false;
        self.selected_mod_id = None;
        self.checked_mods.clear();
        self.mod_query.clear();
        self.mod_filter = ModFilter::All;
        self.mod_sort = ModSort::NameAsc;
        self.playsets_error = None;
        self.playsets.clear();
        self.selected_playset_id = None;
        self.playset_page.reset_for_playset();
        self.playset_page.paradox_names.clear();
        self.playset_interaction.clear();
        self.playset_draft.clear();
        self.saves_page.reset();
        self.achievements_state = None;
        self.achievements_game_id = None;
        self.achievements_request += 1;
        self.achievements_error = None;
        self.achievement_selected = None;
        self.achievement_icons.clear();
        self.reset_crash_page();
        self.reset_workshop_for_game_change();
        self.start_load_active(cx);
        match self.route {
            Route::Home | Route::Saves => self.refresh_saves_auto(cx),
            Route::Achievements => self.refresh_achievements(cx),
            Route::Crash => self.refresh_crash(cx),
            Route::Workshop => self.ensure_workshop(cx),
            Route::Multiplayer => self.multiplayer_refresh_saves(cx),
            _ => {}
        }
        cx.notify();
    }


    pub(crate) fn start_load_active(&mut self, cx: &mut Context<Self>) {
        if self.effective.is_some() {
            self.start_load(cx);
        } else {
            self.start_product_load(cx);
        }
    }


    pub(crate) fn start_load(&mut self, cx: &mut Context<Self>) {
        let Some(options) = self.effective.clone() else {
            self.load_state = LoadState::Ready;
            return;
        };
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;
        let user_dir: PathBuf = options.user_dir.clone();
        self.load_state = LoadState::Loading;
        self.action_error = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { game::load(&user_dir) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                this.apply_load(result);
                this.refresh_playsets(cx);
                if let Some(game) = this.active_game() {
                    if let Some(app_id) = game.app_id.or_else(|| crate::games::known_steam_app_id(&game.id)) {
                        crate::ui::pages::mod_library::ensure_workshop_thumbnails_warm(
                            this.data_root.clone(),
                            app_id,
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }


    pub(super) fn apply_load(&mut self, result: Result<Snapshot, GameError>) {
        match result {
            Ok(snapshot) => {
                self.mods = snapshot.rows.iter().map(data::mod_entry_from_row).collect();
                self.mod_inventory_changed();
                if self
                    .selected_mod_id
                    .as_ref()
                    .is_some_and(|selected| !self.mods.iter().any(|entry| &entry.id == selected))
                {
                    self.selected_mod_id = None;
                }
                if self.selected_mod_id.is_none() {
                    self.selected_mod_id = self.mods.first().map(|entry| entry.id.clone());
                }
                self.checked_mods
                    .retain(|id| self.mods.iter().any(|entry| &entry.id == id));
                self.snapshot = Some(snapshot);
                self.loaded_once = true;
                self.load_state = LoadState::Ready;
                self.action_error = None;
                self.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
                if let Some(prev_count) = self.modlib_refresh_feedback_count.take() {
                    let count = self.mods.len();
                    let delta = count as isize - prev_count as isize;
                    let message = match (self.lang, delta) {
                        (Lang::Zh, 0) => format!("已重新扫描 Mod（共 {count} 项）"),
                        (Lang::Zh, d) if d > 0 => format!("已重新扫描 Mod（共 {count} 项，+{d}）"),
                        (Lang::Zh, d) => format!("已重新扫描 Mod（共 {count} 项，{d}）"),
                        (Lang::En, 0) => format!("Rescanned mods ({count} total)"),
                        (Lang::En, d) if d > 0 => format!("Rescanned mods ({count} total, +{d})"),
                        (Lang::En, d) => format!("Rescanned mods ({count} total, {d})"),
                    };
                    self.toast = Some(ToastState {
                        message,
                        tone: Tone::Green,
                    });
                }
            }
            Err(error) => {
                let message = error.to_string();
                self.load_state = LoadState::Error(message.clone());
                if self.modlib_refresh_feedback_count.take().is_some() {
                    self.toast = Some(ToastState {
                        message: format!(
                            "{} {message}",
                            pick(self.lang, "重新扫描 Mod 失败：", "Mod rescan failed: ")
                        ),
                        tone: Tone::Red,
                    });
                }
            }
        }
    }


    pub(super) fn start_product_load(&mut self, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            self.load_state = LoadState::Ready;
            return;
        };
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;
        let game_for_job = game.clone();
        let data_root = self.data_root.clone();
        self.load_state = LoadState::Loading;
        self.action_error = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut mods = crate::mods::scan_mods(&game_for_job, &[])?;
                    let service = crate::playsets::PlaySetService::new(data_root);
                    let _ = service.annotate_mods(&game_for_job.id, &mut mods);
                    let doc = crate::games::loadfile::state_preview(&game_for_job)?
                        .ok_or_else(|| AppError::new(ErrorKind::Unsupported, "当前游戏没有可读取的 Mod 配置"))?;
                    Ok::<_, AppError>((mods, doc))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                this.apply_product_load(result);
                this.refresh_playsets(cx);
                if let Some(game) = this.active_game() {
                    if let Some(app_id) = game.app_id.or_else(|| crate::games::known_steam_app_id(&game.id)) {
                        crate::ui::pages::mod_library::ensure_workshop_thumbnails_warm(
                            this.data_root.clone(),
                            app_id,
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }


    pub(super) fn apply_product_load(
        &mut self,
        result: AppResult<(Vec<ModEntry>, crate::contracts::LoadFilePreview)>,
    ) {
        match result {
            Ok((mods, doc)) => {
                self.mods = mods;
                self.mod_inventory_changed();
                if self
                    .selected_mod_id
                    .as_ref()
                    .is_some_and(|selected| !self.mods.iter().any(|entry| &entry.id == selected))
                {
                    self.selected_mod_id = None;
                }
                if self.selected_mod_id.is_none() {
                    self.selected_mod_id = self.mods.first().map(|entry| entry.id.clone());
                }
                self.checked_mods
                    .retain(|id| self.mods.iter().any(|entry| &entry.id == id));
                self.product_read_only = doc
                    .revision
                    .as_deref()
                    .is_none_or(|revision| revision == "missing");
                self.product_revision = doc.revision;
                self.product_warnings.clear();
                self.snapshot = None;
                self.loaded_once = true;
                self.load_state = LoadState::Ready;
                self.action_error = None;
                self.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
                if let Some(prev_count) = self.modlib_refresh_feedback_count.take() {
                    let count = self.mods.len();
                    let delta = count as isize - prev_count as isize;
                    let message = match (self.lang, delta) {
                        (Lang::Zh, 0) => format!("已重新扫描 Mod（共 {count} 项）"),
                        (Lang::Zh, d) if d > 0 => format!("已重新扫描 Mod（共 {count} 项，+{d}）"),
                        (Lang::Zh, d) => format!("已重新扫描 Mod（共 {count} 项，{d}）"),
                        (Lang::En, 0) => format!("Rescanned mods ({count} total)"),
                        (Lang::En, d) if d > 0 => format!("Rescanned mods ({count} total, +{d})"),
                        (Lang::En, d) => format!("Rescanned mods ({count} total, {d})"),
                    };
                    self.toast = Some(ToastState {
                        message,
                        tone: Tone::Green,
                    });
                }
            }
            Err(error) => {
                let message = error.to_string();
                self.load_state = LoadState::Error(message.clone());
                if self.modlib_refresh_feedback_count.take().is_some() {
                    self.toast = Some(ToastState {
                        message: format!(
                            "{} {message}",
                            pick(self.lang, "重新扫描 Mod 失败：", "Mod rescan failed: ")
                        ),
                        tone: Tone::Red,
                    });
                }
            }
        }
    }


    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        if self.effective.is_some() {
            self.start_load(cx);
        } else {
            self.start_discovery(cx);
        }
        cx.notify();
    }

    /// Manually rescan the active game's local and Workshop mods and report
    /// the resulting count via toast once loading finishes.
    pub(crate) fn reload_mod_library_with_feedback(&mut self, cx: &mut Context<Self>) {
        self.modlib_refresh_feedback_count = Some(self.mods.len());
        self.reload(cx);
    }

    /// Refresh whichever active page defines a meaningful reload action.
    pub(crate) fn refresh_current_page(&mut self, cx: &mut Context<Self>) {
        match self.route {
            Route::ModLibrary => self.reload_mod_library_with_feedback(cx),
            Route::Saves => self.refresh_saves_manually(cx),
            Route::Workshop if self.paradox_workshop_active() => {
                let page = self.workshop_ui.paradox.current_page();
                self.load_paradox_catalog(page, false, true, cx);
            }
            Route::Workshop => {
                let page = self.workshop_ui.current_page();
                self.load_workshop_page(page, false, true, cx);
            }
            _ => {}
        }
    }

    /// Focus the active page's primary search input when one exists.
    pub(crate) fn focus_current_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.route {
            Route::ModLibrary => {
                self.search.update(cx, |input, cx| input.focus(window, cx));
            }
            Route::Workshop if self.paradox_workshop_active() => {
                self.workshop_ui
                    .paradox
                    .focus_search(window, cx);
            }
            Route::Workshop => {
                self.workshop_ui
                    .search
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            Route::Playsets => {
                self.playset_search_input
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            _ => {}
        }
    }

    /// Match a global configurable shortcut and execute its action.
    pub(crate) fn dispatch_global_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use crate::settings::{keybinding_matches, ShortcutAction};
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let matched = ShortcutAction::ALL.into_iter().find(|&action| {
            keybinding_matches(
                self.settings.keybindings.get(action),
                key,
                mods.control,
                mods.alt,
                mods.shift,
                mods.platform,
            )
        });
        let Some(action) = matched else {
            return false;
        };
        match action {
            ShortcutAction::Refresh => self.refresh_current_page(cx),
            ShortcutAction::FocusSearch => self.focus_current_search(window, cx),
            ShortcutAction::ToggleSidebar => self.set_sidebar_collapsed(!self.sidebar_collapsed, cx),
            ShortcutAction::OpenSettings => self.goto(Route::Settings, window, cx),
            ShortcutAction::GoHome => self.goto(Route::Home, window, cx),
            ShortcutAction::GoLibrary => self.goto(Route::Library, window, cx),
            ShortcutAction::GoPlaysets => self.goto(Route::Playsets, window, cx),
            ShortcutAction::GoModLibrary => self.goto(Route::ModLibrary, window, cx),
            ShortcutAction::GoWorkshop => self.goto(Route::Workshop, window, cx),
            ShortcutAction::GoDownloads => self.goto(Route::Downloads, window, cx),
        }
        true
    }
}
