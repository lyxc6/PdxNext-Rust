use super::super::*;
use super::state::*;
use super::service::{browse, split_workshop_tags, workshop_error_message};
use crate::workshop;
use std::sync::Arc;
use std::time::Duration;
impl AppView {
    pub(super) fn workshop_game(&self) -> Option<(GameInstallation, u32)> {
        let game = self.active_game()?;
        let app_id = workshop::workshop_app_id(&game)?;
        Some((game, app_id))
    }

    pub(crate) fn ensure_workshop(&mut self, cx: &mut Context<Self>) {
        let Some((game, app_id)) = self.workshop_game() else {
            let ui = &mut self.workshop_ui;
            ui.browse_epoch = ui.browse_epoch.wrapping_add(1);
            ui.browse_task = None;
            ui.request = None;
            ui.cover_tasks.clear();
            ui.close_detail();
            ui.detail_history.clear();
            return;
        };
        if !self.workshop_ui.prefs_loaded {
            self.load_workshop_preferences(cx);
            self.workshop_ui.prefs_loaded = true;
        }
        if self
            .workshop_ui
            .request
            .as_ref()
            .is_none_or(|request| request.game_id != game.id || request.app_id != app_id)
        {
            self.load_workshop_page(1, false, false, cx);
        }
        if self.workshop_ui.filter_game_id.as_deref() != Some(game.id.as_str()) {
            self.workshop_ui.filter_game_id = Some(game.id.clone());
            self.workshop_ui.filter_groups = None;
            self.workshop_ui.selected_tags.clear();
            self.load_workshop_filters(app_id, cx);
        }
    }

    pub(super) fn load_workshop_page(
        &mut self,
        page: u32,
        debounce: bool,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((game, app_id)) = self.workshop_game() else {
            return;
        };
        let lang = self.lang;
        let ui = &mut self.workshop_ui;
        let mut tags = split_workshop_tags(ui.tags.read(cx).value().as_ref());
        for tag in &ui.selected_tags {
            if !tags.iter().any(|existing| existing.eq_ignore_ascii_case(tag)) {
                tags.push(tag.clone());
            }
        }
        let excluded_tags = ui.excluded_tags.clone();
        let included_app_ids = ui.included_app_ids.clone();
        let excluded_app_ids = ui.excluded_app_ids.clone();
        let show_incompatible = false;
        let days = ui.days;
        let request = BrowseRequest {
            game_id: game.id.clone(),
            app_id,
            query: ui.search.read(cx).value().trim().to_string(),
            tags,
            excluded_tags,
            included_app_ids,
            excluded_app_ids,
            show_incompatible,
            days,
            sort: ui.sort,
            scope: ui.scope,
            installed_filter: ui.installed_filter,
            page,
        };
        let same_request = ui.request.as_ref() == Some(&request);
        if !force && same_request {
            return;
        }
        let cached_page = ui.pages.get(&request).cloned();

        ui.browse_epoch = ui.browse_epoch.wrapping_add(1);
        let epoch = ui.browse_epoch;
        ui.cover_tasks.clear();
        ui.loading = true;
        ui.error = None;
        ui.request = Some(request.clone());
        if !same_request {
            ui.close_detail();
            ui.detail_history.clear();
            ui.detail_return = None;
            ui.scroll = UniformListScrollHandle::new();
            match cached_page {
                Some(page) => {
                    ui.result = Some(page.clone());
                    ui.rows = Arc::new(page.items);
                }
                None => {
                    ui.covers.clear();
                    ui.cover_failures.clear();
                    ui.backdrops.clear();
                    ui.backdrop_failures.clear();
                    ui.result = None;
                    ui.rows = Arc::default();
                }
            }
        }
        let cache = self.data_root.join("workshop-cache");
        let worker_request = request.clone();
        ui.browse_task = Some(cx.spawn(async move |view, cx| {
            let executor = cx.background_executor().clone();
            if debounce {
                executor.timer(Duration::from_millis(320)).await;
            }
            let fetch_cache = cache.clone();
            let result = executor
                .spawn(async move { browse(&game, &worker_request, &fetch_cache) })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.workshop_ui.browse_epoch != epoch
                    || !this.is_current_workshop(&request.game_id, request.app_id)
                {
                    return;
                }
                let ui = &mut this.workshop_ui;
                ui.loading = false;
                match result {
                    Ok(mut page) => {
                        if page.page > page.total_pages {
                            this.load_workshop_page(page.total_pages, false, false, cx);
                            return;
                        }
                        ui.pages.insert(request.clone(), page.clone());
                        if ui.pages.len() > 8 {
                            if let Some(stale) = ui.pages.keys().next().cloned() {
                                ui.pages.remove(&stale);
                            }
                        }
                        let rows = Arc::new(std::mem::take(&mut page.items));
                        ui.rows = rows.clone();
                        ui.result = Some(page);
                        this.load_workshop_covers(rows, epoch, cx);
                    }
                    Err(error) => ui.error = Some(workshop_error_message(&error, lang)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn load_workshop_preferences(&mut self, cx: &mut Context<Self>) {
        let cache = self.data_root.join("workshop-cache");
        let view = self.workshop_ui.view_mode;
        self.workshop_ui.view_mode = view;
        let result = crate::workshop::load_workshop_preferences(&cache);
        if let Ok(preferences) = result {
            self.workshop_ui.view_mode = match preferences.view_mode.as_str() {
                "list" => ViewMode::List,
                "compact" => ViewMode::Compact,
                _ => ViewMode::Grid,
            };
            self.workshop_ui.days = preferences.days;
            cx.notify();
        }
    }

    pub(super) fn save_workshop_preferences(&mut self, cx: &mut Context<Self>) {
        let cache = self.data_root.join("workshop-cache");
        let preferences = crate::workshop::WorkshopPreferences {
            view_mode: match self.workshop_ui.view_mode {
                ViewMode::Grid => "grid".into(),
                ViewMode::Compact => "compact".into(),
                ViewMode::List => "list".into(),
            },
            days: self.workshop_ui.days,
            show_incompatible: false,
        };
        cx.background_executor()
            .spawn(async move { crate::workshop::save_workshop_preferences(&cache, &preferences) })
            .detach();
    }

    pub(super) fn is_current_workshop(&self, game_id: &str, app_id: u32) -> bool {
        self.workshop_game()
            .is_some_and(|(game, current_app)| game.id == game_id && current_app == app_id)
    }
}
