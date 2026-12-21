use super::super::AppView;
use super::super::prelude::*;

impl AppView {


    pub(crate) fn refresh_achievements(&mut self, cx: &mut Context<Self>) {
        // Loads the page preferences (prewarm and refresh policy) once.
        crate::ui::pages::achievements::ensure_page_state(self, cx);
        let Some(game) = self.active_game() else {
            self.achievements_state = None;
            self.achievements_request += 1;
            self.achievements_game_id = None;
            self.achievements_error =
                Some(pick(self.lang, "未选择游戏", "No game selected").to_string());
            cx.notify();
            return;
        };
        let game_id = game.id.clone();
        let data_root = self.data_root.clone();
        // Every request carries its own number so that a slow answer for an
        // older selection is discarded instead of overwriting the current
        // game's data.
        self.achievements_request += 1;
        let request = self.achievements_request;
        self.achievements_loading = true;
        self.achievements_error = None;
        self.achievements_game_id = Some(game_id.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let preview_game = game.clone();
            let preview_root = data_root.clone();
            let preview = cx
                .background_executor()
                .spawn(async move {
                    crate::achievements::load_achievements_cached_preview(
                        &preview_game,
                        &preview_root,
                    )
                })
                .await;
            if let Some(preview) = preview {
                let _ = this.update(cx, |this, cx| {
                    if this.achievements_request != request
                        || this.achievements_game_id.as_deref() != Some(game_id.as_str())
                    {
                        return;
                    }
                    if this.achievements_state.is_none() {
                        this.achievement_selected =
                            preview.entries.first().map(|entry| entry.api_name.clone());
                        this.achievements_state = Some(preview);
                        this.load_achievement_icons(cx);
                        cx.notify();
                    }
                });
            }
            let result = cx
                .background_executor()
                .spawn(
                    async move { crate::achievements::load_achievements_state(&game, &data_root) },
                )
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.achievements_request != request
                    || this.achievements_game_id.as_deref() != Some(game_id.as_str())
                {
                    return;
                }
                this.achievements_loading = false;
                match result {
                    Ok(state) => {
                        let keep = this.achievement_selected.as_ref().is_some_and(|id| {
                            state.entries.iter().any(|entry| &entry.api_name == id)
                        });
                        if !keep {
                            this.achievement_selected =
                                state.entries.first().map(|entry| entry.api_name.clone());
                        }
                        this.achievements_state = Some(state);
                        this.achievements_error = None;
                        this.load_achievement_icons(cx);
                    }
                    Err(error) => {
                        this.achievements_state = None;
                        this.achievements_error = Some(error.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }


    /// Fetch the achievement icons in the background.
    ///
    /// The icons are downloaded to the local cache and the list falls back to
    /// the placeholder until they arrive.
    pub(crate) fn load_achievement_icons(&mut self, cx: &mut Context<Self>) {
        // The page decides whether warming is on; it is on by default.
        if !crate::ui::pages::achievements::icon_prewarm_enabled(cx) {
            return;
        }
        if !self.settings.online_images_enabled {
            return;
        }
        let mut seen = HashSet::new();
        let candidates: Vec<String> = self
            .achievements_state
            .as_ref()
            .map(|state| {
                state
                    .entries
                    .iter()
                    .filter_map(|entry| entry.icon_url.clone())
                    .filter(|url| !url.trim().is_empty())
                    .filter(|url| seen.insert(url.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let request = self.achievements_request;
        let warm_epoch = crate::ui::pages::achievements::icon_warm_epoch(cx);
        // Entries from an older request or prewarm choice can no longer be
        // completed by their lane, so they must not block this load.
        self.achievement_icons_in_flight
            .retain(|_, (queued_request, queued_epoch)| {
                *queued_request == request && *queued_epoch == warm_epoch
            });
        let urls: Vec<String> = candidates
            .into_iter()
            .filter(|url| {
                if self.achievement_icons.contains_key(url)
                    || self.achievement_icons_in_flight.contains_key(url)
                {
                    return false;
                }
                self.achievement_icons_in_flight
                    .insert(url.clone(), (request, warm_epoch));
                true
            })
            .collect();
        if urls.is_empty() {
            return;
        }
        let game_id = self.achievements_game_id.clone();
        // The shared workshop image service owns the disk cache, the SQLite
        // image index, deduplication and the bounded hot layer.
        let cache = self.data_root.clone();
        // Two lanes and a short gap between items keep a full prewarm from
        // saturating the disk, the network or the CPU.
        const LANES: usize = 2;
        const GAP: Duration = Duration::from_millis(60);
        for lane in 0..LANES {
            let urls: Vec<String> = urls.iter().skip(lane).step_by(LANES).cloned().collect();
            if urls.is_empty() {
                continue;
            }
            let cache = cache.clone();
            let game_id = game_id.clone();
            cx.spawn(async move |view, cx| {
                let executor = cx.background_executor().clone();
                let count = urls.len();
                for (index, url) in urls.into_iter().enumerate() {
                    let url_for_fetch = url.clone();
                    let cache_for_fetch = cache.clone();
                    let result = executor
                        .spawn(async move {
                            crate::workshop::load_workshop_image(&cache_for_fetch, &url_for_fetch)
                        })
                        .await;
                    let Ok(current) = view.update(cx, |this, cx| {
                        // Only clear the queue entry this lane owns; a newer
                        // load may already have re-queued the same url.
                        if this.achievement_icons_in_flight.get(&url)
                            == Some(&(request, warm_epoch))
                        {
                            this.achievement_icons_in_flight.remove(&url);
                        }
                        // A game switch, a newer refresh or turning prewarm
                        // off makes this download stale; never mix its icons
                        // into the new context.
                        if this.achievements_game_id != game_id
                            || this.achievements_request != request
                            || crate::ui::pages::achievements::icon_warm_epoch(cx) != warm_epoch
                        {
                            return false;
                        }
                        if let Ok(path) = result {
                            this.achievement_icons.insert(url.clone(), path);
                            cx.notify();
                        }
                        true
                    }) else {
                        break;
                    };
                    if !current {
                        break;
                    }
                    if index + 1 < count {
                        executor.timer(GAP).await;
                    }
                }
            })
            .detach();
        }
    }


    /// (Re)start the timed achievement refresh.
    ///
    /// The loop sleeps the full interval between ticks and only exists while
    /// the achievements page is open and the policy asks for an interval, so
    /// a closed page costs no timer or polling work.
    pub(crate) fn restart_achievement_refresh_schedule(&mut self, cx: &mut Context<Self>) {
        self.achievement_refresh_epoch = self.achievement_refresh_epoch.wrapping_add(1);
        let epoch = self.achievement_refresh_epoch;
        if self.route != Route::Achievements {
            return;
        }
        let Some(minutes) = crate::ui::pages::achievements::refresh_interval_minutes(cx) else {
            return;
        };
        let interval = Duration::from_secs(u64::from(minutes) * 60);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let keep = this.update(cx, |this, cx| {
                    if this.achievement_refresh_epoch != epoch
                        || this.route != Route::Achievements
                    {
                        return false;
                    }
                    if this.active_game().is_some() {
                        this.refresh_achievements(cx);
                    }
                    true
                });
                if !keep.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }


    /// Refresh the achievements once a launched game exits, when the policy
    /// asks for it.
    ///
    /// The wait is one process check every ten seconds, not a busy loop, and
    /// it stops as soon as the process is gone.
    pub(crate) fn watch_achievement_refresh_after_exit(
        &mut self,
        game_id: String,
        pid: u32,
        cx: &mut Context<Self>,
    ) {
        crate::ui::pages::achievements::ensure_page_state(self, cx);
        if !crate::ui::pages::achievements::refresh_after_exit(cx) {
            return;
        }
        cx.spawn(async move |this, cx| {
            // Cap the wait at twelve hours so a recycled pid cannot keep the
            // task alive forever.
            let mut exited = false;
            for _ in 0..(12 * 360) {
                cx.background_executor().timer(Duration::from_secs(10)).await;
                if !crate::launch::session::process_alive(pid) {
                    exited = true;
                    break;
                }
            }
            if !exited {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                if !crate::ui::pages::achievements::refresh_after_exit(cx) {
                    return;
                }
                if this.active_game().map(|game| game.id).as_deref()
                    != Some(game_id.as_str())
                {
                    return;
                }
                this.refresh_achievements(cx);
            });
        })
        .detach();
    }


    /// Apply an achievement filter and start the list from the top.
    pub(crate) fn set_achievement_filter(
        &mut self,
        filter: crate::achievements::AchievementFilter,
        cx: &mut Context<Self>,
    ) {
        self.achievement_filter = filter;
        self.achievement_selected = None;
        self.reset_achievement_scroll();
        cx.notify();
    }


    /// Scroll the achievement list back to the first row.
    pub(crate) fn reset_achievement_scroll(&mut self) {
        self.achievement_scroll.scroll_to_item(0, ScrollStrategy::Top);
    }


    /// Move the focus from the search field into the achievement list.
    pub(crate) fn focus_achievement_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.achievement_list_focus.focus(window, cx);
        cx.notify();
    }
}
