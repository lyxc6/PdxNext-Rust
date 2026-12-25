//! Saves page actions.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use gpui_kit::*;

use crate::ui::motion;
use crate::ui::shell::{AppView, PendingConfirmAction};
use crate::ui::shared::{pick, ConfirmState, Lang, ToastState, Tone};
use crate::contracts::{AppResult, ErrorKind};
use crate::saves::{SaveScanState};

use super::rows::*;
use super::state::*;
use super::util::*;

impl AppView {
    /// Automatic refresh used by navigation and the directory watcher.
    ///
    /// While the game is running (or automatic scanning is off) the request
    /// is remembered instead of touching the disk. Once the gate opens, one
    /// merged scan replaces any number of deferred requests.
    pub(crate) fn refresh_saves_auto(&mut self, cx: &mut Context<Self>) {
        let running = self
            .saves_page
            .running_pid
            .is_some_and(crate::launch::session::process_alive);
        if !running {
            self.saves_page.running_pid = None;
        }
        self.saves_page
            .auto_scan_gate
            .set_auto_scan(self.prefs.auto_scan);
        if !self.prefs.auto_scan {
            self.saves_page.watch_game_id = None;
            self.saves_page.watcher = None;
        }
        // `game_eco` is the shared setting for reducing work while a game is
        // running; with it off the page keeps scanning normally.
        self.saves_page
            .auto_scan_gate
            .set_game_running(running && self.settings.performance.game_eco);
        if self.saves_page.auto_scan_gate.request() {
            self.refresh_saves(cx);
        } else {
            cx.notify();
        }
    }

    /// Re-read the shared performance profile after it changes. Returns to a
    /// normal scan when `game_eco` is switched off mid-game.
    pub(crate) fn apply_save_performance(&mut self, cx: &mut Context<Self>) {
        let running = self
            .saves_page
            .running_pid
            .is_some_and(crate::launch::session::process_alive);
        if !running {
            self.saves_page.running_pid = None;
        }
        let resume = self
            .saves_page
            .auto_scan_gate
            .set_game_running(running && self.settings.performance.game_eco);
        if resume {
            self.refresh_saves(cx);
        } else {
            cx.notify();
        }
    }

    /// Record a launched game process. Automatic scans pause until it exits,
    /// then one catch-up scan runs for the active game.
    pub(crate) fn mark_game_launched(&mut self, pid: u32, cx: &mut Context<Self>) {
        self.saves_page.running_pid = Some(pid);
        self.saves_page
            .auto_scan_gate
            .set_game_running(self.settings.performance.game_eco);
        self.saves_page.watch_game_id = None;
        self.saves_page.watcher = None;
        let game_id = self.active_game().map(|game| game.id).unwrap_or_default();
        cx.notify();
        cx.spawn(async move |this, cx| {
            // The same twelve-hour cap as the achievement watcher keeps a
            // recycled pid from keeping this task alive forever.
            for _ in 0..(12 * 360) {
                cx.background_executor().timer(Duration::from_secs(10)).await;
                if !crate::launch::session::process_alive(pid) {
                    break;
                }
            }
            let _ = this.update(cx, |app, cx| {
                if app.saves_page.running_pid != Some(pid) {
                    return;
                }
                app.saves_page.running_pid = None;
                let resume = app.saves_page.auto_scan_gate.set_game_running(false);
                if app.active_game().map(|game| game.id).as_deref() == Some(game_id.as_str())
                    && resume
                {
                    app.refresh_saves(cx);
                } else {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Watch the active game's save folders and request a merged scan after
    /// a burst of file changes. The watcher only exists while automatic scans
    /// are allowed; the blocking wait runs on a worker thread.
    pub(super) fn ensure_saves_watch(&mut self, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        if !self.prefs.auto_scan || !self.saves_page.auto_scan_gate.allows_scan() {
            return;
        }
        if self.saves_page.watch_game_id.as_deref() == Some(game.id.as_str())
            && self.saves_page.watcher.is_some()
        {
            return;
        }
        self.saves_page.watch_game_id = None;
        self.saves_page.watcher = None;
        let Ok(roots) = crate::saves::save_dirs(&game) else {
            return;
        };
        if roots.is_empty() {
            return;
        }
        let Ok(watcher) = crate::store::watch::DirectoryWatcher::watch(&roots) else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let (sender, receiver) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("pdxnext-saves-watch".into())
            .spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    if let Some(signal) = watcher.recv_timeout(Duration::from_millis(400)) {
                        if sender.send(signal).is_err() {
                            break;
                        }
                    }
                }
            });
        if spawned.is_err() {
            return;
        }
        self.saves_page.watcher = Some(SavesWatcher { stop });
        self.saves_page.watch_game_id = Some(game.id.clone());
        let receiver = Arc::new(StdMutex::new(receiver));
        cx.spawn(async move |this, cx| loop {
            let receiver = Arc::clone(&receiver);
            let signal = cx
                .background_executor()
                .spawn(async move {
                    let guard = receiver.lock().ok()?;
                    guard.recv().ok()
                })
                .await;
            if signal.is_none() {
                break;
            }
            let keep_going = this
                .update(cx, |app, cx| {
                    app.refresh_saves_auto(cx);
                    true
                })
                .unwrap_or(false);
            if !keep_going {
                break;
            }
        })
        .detach();
    }

    pub(crate) fn refresh_saves_manually(&mut self, cx: &mut Context<Self>) {
        if !self.saves_page.busy
            && !self.saves_page.loading
            && self
                .active_game()
                .is_some_and(|game| crate::saves::supports_local_saves(&game))
        {
            self.refresh_saves(cx);
        }
    }

    /// Run the explicit read-only Steamworks check on a worker. The passive
    /// client-cache status stays visible beside the live result.
    pub(crate) fn check_steam_cloud(&mut self, cx: &mut Context<Self>) {
        if self.saves_page.steam_cloud_live_loading || self.saves_page.loading {
            return;
        }
        let Some(game) = self.active_game() else { return };
        let request = self.saves_page.request;
        self.saves_page.steam_cloud_live_loading = true;
        self.saves_page.steam_cloud_live_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (result, status) = cx
                .background_executor()
                .spawn(async move {
                    let result = crate::steam::cloud::live_status(&game);
                    let status = crate::saves::local_cloud_status(&game);
                    (result, status)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.saves_page.request != request {
                    return;
                }
                app.saves_page.steam_cloud = Some(status);
                app.saves_page.steam_cloud_live_loading = false;
                match result {
                    Ok(snapshot) => {
                        app.saves_page.steam_cloud_live = Some(snapshot);
                        app.saves_page.steam_cloud_live_error = None;
                    }
                    Err(error) => {
                        app.saves_page.steam_cloud_live_error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Two staged scan: file rows appear first, metadata is filled in later.
    pub(crate) fn refresh_saves(&mut self, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            self.saves_page.reset();
            cx.notify();
            return;
        };
        if self.saves_page.game_id.as_deref() != Some(game.id.as_str()) {
            self.saves_page.reset();
            self.saves_page.game_id = Some(game.id.clone());
        }
        self.ensure_saves_watch(cx);
        self.saves_page.request += 1;
        self.saves_page.steam_cloud_live = None;
        self.saves_page.steam_cloud_live_loading = false;
        self.saves_page.steam_cloud_live_error = None;
        let request = self.saves_page.request;
        self.saves_page.loading = true;
        self.saves_page.metadata_loading = false;
        self.saves_page.error = None;
        let data_root = self.data_root.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (files, location, backups, usage, cleanup, playsets, can_continue, steam_cloud) =
                cx.background_executor().spawn(async move {
                    let files = crate::saves::scan_save_files_with_state(&game, &data_root);
                    let location = crate::saves::save_location_description(&game);
                    let game_id = crate::games::canonical_game_id(&game.id);
                    let backups = crate::saves::list_backup_records(&data_root).map(|mut records| {
                        records.retain(|record| record.game_id.eq_ignore_ascii_case(&game_id));
                        records
                    });
                    let usage = crate::saves::backup_usage(&data_root);
                    let cleanup = crate::saves::cleanup_candidate_count(
                        &data_root,
                        crate::saves::DEFAULT_CLEANUP_KEEP,
                    );
                    let playsets = crate::playsets::PlaySetService::new(data_root.clone())
                        .list_for_game(&game.id);
                    let steam_cloud = crate::saves::local_cloud_status(&game);
                    (
                        files,
                        location,
                        backups,
                        usage,
                        cleanup,
                        playsets,
                        crate::saves::has_continue_marker(&game),
                        steam_cloud,
                    )
                }).await;
            let mut staged = Vec::new();
            let keep_going = this.update(cx, |app, cx| {
                let state = &mut app.saves_page;
                if state.request != request {
                    return false;
                }
                let mut errors = Vec::new();
                match files {
                    Ok((files, scan_state)) => {
                        staged = files.clone();
                        state.files = files;
                        state.scan_state = scan_state;
                    }
                    Err(error) => {
                        // Never keep rows from a previous scan next to a
                        // failure: the file may already be gone.
                        state.files.clear();
                        state.scan_state = SaveScanState::Failed;
                        errors.push(error.to_string());
                    }
                }
                state.location = location;
                match backups {
                    Ok(records) => state.backups = records,
                    Err(error) => errors.push(error.to_string()),
                }
                match usage {
                    Ok(usage) => state.usage = Some(usage),
                    Err(error) => errors.push(error.to_string()),
                }
                match cleanup {
                    Ok(count) => state.cleanup_candidates = count,
                    Err(error) => errors.push(error.to_string()),
                }
                match playsets {
                    Ok(list) => {
                        state.playsets = list;
                        let still_valid = match state.playset_choice.as_ref() {
                            Some(id) => state
                                .playsets
                                .iter()
                                .any(|playset| playset.id.eq_ignore_ascii_case(id)),
                            // "Auto" is a real choice once the user picked it;
                            // do not snap it back to the active set on refresh.
                            None => state.playset_choice_touched,
                        };
                        if !still_valid {
                            state.playset_choice = state
                                .playsets
                                .iter()
                                .find(|playset| playset.active)
                                .map(|playset| playset.id.clone());
                            state.playset_choice_touched = false;
                        }
                    }
                    Err(error) => errors.push(error.to_string()),
                }
                state.can_continue = can_continue;
                state.steam_cloud = Some(steam_cloud);
                state.loading = false;
                state.metadata_loading = !staged.is_empty();
                state.error = (!errors.is_empty()).then(|| errors.join(" · "));
                cx.notify();
                state.metadata_loading
            }).unwrap_or(false);
            if !keep_going {
                return;
            }
            let enriched = cx.background_executor().spawn(async move {
                crate::saves::enrich_save_files(&mut staged);
                staged
            }).await;
            let _ = this.update(cx, |app, cx| {
                if app.saves_page.request == request {
                    app.saves_page.files = enriched;
                    app.saves_page.metadata_loading = false;
                    cx.notify();
                }
            });
        }).detach();
    }

    /// Run one write operation off the UI thread and refresh afterwards.
    pub(crate) fn perform_save_operation(&mut self, operation: Operation, cx: &mut Context<Self>) {
        if self.saves_page.busy || self.saves_page.loading {
            return;
        }
        let Some(game) = self.active_game() else { return };
        let game_id = game.id.clone();
        let root = self.data_root.clone();
        let lang = self.lang;
        let target_name = match &operation {
            Operation::Backup(id) | Operation::Trash(id) => self
                .saves_page
                .files
                .iter()
                .find(|entry| &entry.id == id)
                .map(|entry| entry.file_name.clone()),
            Operation::Restore(id) | Operation::Delete(id) => self
                .saves_page
                .backups
                .iter()
                .find(|record| &record.id == id)
                .map(|record| record.original_file_name.clone()),
            Operation::Cleanup => None,
        }
        .unwrap_or_default();
        self.saves_page.busy = true;
        if self.saves_page.pending.is_none() {
            self.saves_page.pending_motion = motion::MotionSlot::new("saves-pending");
        }
        self.saves_page.pending = Some(operation.clone());
        self.saves_page.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result: AppResult<String> = cx.background_executor().spawn(async move {
                let message = match operation {
                    Operation::Backup(id) => {
                        crate::saves::backup_save(&game, &id, &root)?;
                        feedback_with_name(pick(lang, "已备份", "Backed up"), &target_name)
                    }
                    Operation::Restore(id) => {
                        let restored = crate::saves::restore_backup(&id, &root)?;
                        format!(
                            "{} {}",
                            pick(lang, "已恢复为副本", "Restored a copy:"),
                            restored.file_name
                        )
                    }
                    Operation::Trash(id) => {
                        crate::saves::trash_save(&game, &id, &root)?;
                        feedback_with_name(
                            pick(lang, "已移入回收站", "Moved to Trash"),
                            &target_name,
                        )
                    }
                    Operation::Delete(id) => {
                        crate::saves::backup::delete_backup(&id, &root)?;
                        feedback_with_name(
                            pick(lang, "已永久删除", "Permanently deleted"),
                            &target_name,
                        )
                    }
                    Operation::Cleanup => {
                        let count = crate::saves::cleanup_backups(
                            &root,
                            crate::saves::DEFAULT_CLEANUP_KEEP,
                        )?.len();
                        match lang {
                            Lang::Zh => format!("已清理 {count} 个文件"),
                            Lang::En => format!("Removed {count} files"),
                        }
                    }
                };
                Ok(message)
            }).await;
            let _ = this.update(cx, |app, cx| {
                app.saves_page.busy = false;
                app.saves_page.pending = None;
                if app.active_game().as_ref().map(|game| &game.id) == Some(&game_id) {
                    match result {
                        Ok(message) => {
                            app.refresh_saves(cx);
                            app.toast = Some(ToastState { message, tone: Tone::Green });
                        }
                        Err(error) => {
                            // A row can point at a file another program has
                            // already moved. Rescan so the stale row disappears
                            // instead of failing again on every click.
                            let rescan =
                                matches!(error.kind, ErrorKind::NotFound | ErrorKind::Conflict);
                            let message = error.to_string();
                            if rescan {
                                app.refresh_saves(cx);
                            }
                            app.toast = Some(ToastState {
                                message: message.clone(),
                                tone: Tone::Red,
                            });
                            app.saves_page.error = Some(message);
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    /// The rows the inventory shows for the active section and search text.
    pub(super) fn save_rows(&self, cx: &mut Context<AppView>) -> Vec<Row> {
        let page = &self.saves_page;
        let query = page.input.read(cx).value().to_string();
        let mut rows: Vec<Row> = match page.section {
            Section::Local => page.files.iter().map(Row::from).collect(),
            Section::Backups => page
                .backups
                .iter()
                .filter(|record| !record.in_trash)
                .map(Row::from)
                .collect(),
            Section::Trash => page
                .backups
                .iter()
                .filter(|record| record.in_trash)
                .map(Row::from)
                .collect(),
        };
        rows.retain(|row| row.matches(&query));
        Self::sort_rows(&mut rows, page.sort);
        rows
    }

    /// Reorder already-filtered rows. Kept free of GPUI state so the ordering
    /// rules (unknown dates last, case-insensitive names) stay testable.
    pub(super) fn sort_rows(rows: &mut [Row], sort: SortKey) {
        // Every key is total: ties fall back to the row id so re-sorting a
        // refreshed inventory never swaps equal-looking rows between frames.
        rows.sort_by(|left, right| {
            let order = match sort {
                SortKey::ModifiedNewest => right.time.cmp(&left.time),
                SortKey::ModifiedOldest => left.time.cmp(&right.time),
                SortKey::NameAsc => left
                    .name
                    .to_lowercase()
                    .cmp(&right.name.to_lowercase()),
                SortKey::NameDesc => right
                    .name
                    .to_lowercase()
                    .cmp(&left.name.to_lowercase()),
                SortKey::SizeLargest => right.size.cmp(&left.size),
                SortKey::SizeSmallest => left.size.cmp(&right.size),
                SortKey::GameDateNewest => {
                    // Dates compare by their numeric components, so 867 sorts
                    // before 1066. Unknown dates sort last instead of looking
                    // like the oldest, in both positions of the comparison.
                    match (
                        game_date_order(&left.date),
                        game_date_order(&right.date),
                    ) {
                        (None, None) => std::cmp::Ordering::Equal,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (Some(left_key), Some(right_key)) => right_key.cmp(&left_key),
                    }
                }
            };
            order.then_with(|| left.id.cmp(&right.id))
        });
    }

    /// Open the preview for a row, or close it when the same row is chosen
    /// again. The epoch lets the shared motion layer restart a transition
    /// when the selection changes quickly.
    pub(super) fn toggle_save_preview(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.saves_page.selected.as_deref() == Some(id) && self.saves_page.detail_open {
            self.close_save_preview(cx);
            return;
        }
        if self.saves_page.selected.is_none() {
            // The panel was unmounted, so a fresh slot makes the next open
            // animate in from zero instead of resuming at its end state.
            self.saves_page.preview_motion = motion::MotionSlot::new("saves-preview");
            self.saves_page.drawer_motion = motion::MotionSlot::new("saves-detail-drawer");
        }
        // Switching rows while the detail is open keeps the same slot so the
        // transition interrupts from the painted value.
        self.saves_page.selected = Some(id.to_string());
        self.saves_page.detail_open = true;
        if let Some(index) = self.save_rows(cx).iter().position(|row| row.id == id) {
            self.saves_page.list_scroll.scroll_to_item(index);
        }
        self.load_save_analysis(cx);
        self.saves_page.preview_epoch = self.saves_page.preview_epoch.wrapping_add(1);
        cx.notify();
    }

    pub(super) fn close_save_preview(&mut self, cx: &mut Context<Self>) {
        // Keep `selected` until the exit motion finishes; the drawer needs
        // its content while it slides out.
        self.saves_page.detail_open = false;
        self.clear_save_analysis();
        self.saves_page.preview_epoch = self.saves_page.preview_epoch.wrapping_add(1);
        cx.notify();
    }

    pub(super) fn clear_save_analysis(&mut self) {
        self.saves_page.analysis_request = self.saves_page.analysis_request.wrapping_add(1);
        self.saves_page.analysis = None;
        self.saves_page.analysis_loading = false;
        self.saves_page.analysis_error = None;
    }

    /// Read the selected save's analysis snapshot off the UI thread. The
    /// request id makes a late result from the previous row harmless.
    pub(super) fn load_save_analysis(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.saves_page.selected.clone() else {
            self.clear_save_analysis();
            return;
        };
        let Some(row) = self.save_rows(cx).into_iter().find(|row| row.id == id) else {
            self.clear_save_analysis();
            return;
        };
        let (path, hint) = if self.saves_page.section == Section::Local {
            (row.path.clone(), None)
        } else {
            (
                row.backup_path.clone().unwrap_or_else(|| row.path.clone()),
                Some(crate::saves::container::container_for_path(
                    std::path::Path::new(&row.name),
                )),
            )
        };
        let game_id = self.saves_page.game_id.clone().unwrap_or_default();
        self.saves_page.analysis_request = self.saves_page.analysis_request.wrapping_add(1);
        let request = self.saves_page.analysis_request;
        self.saves_page.analysis = None;
        self.saves_page.analysis_loading = true;
        self.saves_page.analysis_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::saves::analyze_save(&path, &game_id, hint) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.saves_page.analysis_request != request {
                    return;
                }
                app.saves_page.analysis_loading = false;
                match result {
                    Ok(analysis) => {
                        app.saves_page.analysis = Some(SaveAnalysisState { row_id: id, analysis });
                    }
                    Err(error) => {
                        app.saves_page.analysis_error = Some(error.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Create a local playset from the selected save's mod list.
    pub(super) fn create_playset_from_selected_save(&mut self, cx: &mut Context<Self>) {
        if self.saves_page.creating_playset {
            return;
        }
        let Some(state) = self.saves_page.analysis.clone() else {
            return;
        };
        let Some(game) = self.active_game() else {
            return;
        };
        let library = self.mods.clone();
        let data_root = self.data_root.clone();
        let save_name = self
            .save_rows(cx)
            .into_iter()
            .find(|row| row.id == state.row_id)
            .map(|row| row.name)
            .unwrap_or_else(|| "存档".to_string());
        self.saves_page.creating_playset = true;
        self.saves_page.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let service = crate::playsets::PlaySetService::new(data_root);
                    crate::saves::playset::create_playset_from_save(
                        &service,
                        &game,
                        &save_name,
                        &library,
                        &state.analysis.mods,
                    )
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.saves_page.creating_playset = false;
                app.saves_page.busy = false;
                match result {
                    Ok(created) => {
                        app.saves_page.playset_choice = Some(created.playset.id.clone());
                        app.saves_page.playset_choice_touched = true;
                        let mut message = match app.lang {
                            Lang::Zh => format!(
                                "已创建播放集「{}」· {} 个 Mod",
                                created.playset.name, created.added
                            ),
                            Lang::En => format!(
                                "Created playset {} · {} mods",
                                created.playset.name, created.added
                            ),
                        };
                        if !created.unresolved.is_empty() {
                            message.push_str(&match app.lang {
                                Lang::Zh => {
                                    format!("，{} 个未匹配", created.unresolved.len())
                                }
                                Lang::En => {
                                    format!(", {} unmatched", created.unresolved.len())
                                }
                            });
                        }
                        app.toast = Some(ToastState {
                            message,
                            tone: if created.unresolved.is_empty() {
                                Tone::Green
                            } else {
                                Tone::Gold
                            },
                        });
                        app.refresh_saves(cx);
                    }
                    Err(error) => {
                        let message = error.to_string();
                        app.saves_page.error = Some(message.clone());
                        app.toast = Some(ToastState {
                            message,
                            tone: Tone::Red,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Activate the chosen playset, then launch through the shared launcher.
    pub(super) fn continue_game_with_selected_playset(&mut self, cx: &mut Context<Self>) {
        let Some(playset_id) = self.saves_page.playset_choice.clone() else {
            self.launch_active_with(true, cx);
            return;
        };
        if self.saves_page.busy {
            return;
        }
        let Some(game) = self.active_game() else {
            self.launch_active_with(true, cx);
            return;
        };
        if !game.capabilities.playsets {
            self.launch_active_with(true, cx);
            return;
        }
        let library = self.mods.clone();
        let data_root = self.data_root.clone();
        self.saves_page.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let service = crate::playsets::PlaySetService::new(data_root);
                    service.activate(&playset_id, &game, &library)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.saves_page.busy = false;
                match result {
                    Ok(playset) => {
                        app.toast = Some(ToastState {
                            message: match app.lang {
                                Lang::Zh => {
                                    format!("已切换到播放集「{}」，正在启动…", playset.name)
                                }
                                Lang::En => {
                                    format!("Switched to {} · launching…", playset.name)
                                }
                            },
                            tone: Tone::Green,
                        });
                        app.launch_active_with(true, cx);
                    }
                    Err(error) => {
                        let message = error.to_string();
                        app.saves_page.error = Some(message.clone());
                        app.toast = Some(ToastState {
                            message,
                            tone: Tone::Red,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Ask before a local save leaves the game folder for the trash.
    pub(super) fn confirm_trash_save(
        &mut self,
        id: String,
        name: String,
        folder: String,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        let zh = format!(
            "「{name}」会从 {folder} 移出。副本留在应用数据目录，可以随时恢复为副本；游戏目录不再保留这个文件。"
        );
        let en = format!(
            "{name} is removed from {folder}. A copy stays in the app data folder and can be restored as a copy at any time; the game folder keeps no file there."
        );
        self.open_confirm_action(
            ConfirmState {
                title: pick(lang, "移入回收站？", "Move to Trash?").to_string(),
                body: match lang { Lang::Zh => zh, Lang::En => en },
                confirm_label: pick(lang, "移入回收站", "Move to Trash").to_string(),
                success_toast: String::new(),
            },
            PendingConfirmAction::Save(Operation::Trash(id)),
            cx,
        );
    }

    /// Ask before a backup and its sidecar are deleted for good.
    pub(super) fn confirm_delete_backup(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let lang = self.lang;
        let zh = format!(
            "「{name}」的备份文件与侧写会从应用数据目录删除，无法撤销。游戏目录里的原始存档不受影响。"
        );
        let en = format!(
            "The backup file and its sidecar for {name} are removed from the app data folder. This cannot be undone; the original save in the game folder is not changed."
        );
        self.open_confirm_action(
            ConfirmState {
                title: pick(lang, "永久删除备份？", "Delete this backup?").to_string(),
                body: match lang { Lang::Zh => zh, Lang::En => en },
                confirm_label: pick(lang, "永久删除", "Delete permanently").to_string(),
                success_toast: String::new(),
            },
            PendingConfirmAction::Save(Operation::Delete(id)),
            cx,
        );
    }
}
