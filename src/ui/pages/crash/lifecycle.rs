use super::prelude::*;
use super::model::*;
use super::helpers::*;

impl AppView {
    pub(crate) fn reset_crash_page(&mut self) {
        let generation = self.crash_page.generation.wrapping_add(1);
        let analysis_token = self.crash_page.analysis_token.wrapping_add(1);
        let request_token = analysis_token;
        let list_focus = self.crash_page.list_focus.take();
        let list_scroll = self.crash_page.list_scroll.clone();
        let panel = self.crash_page.panel;
        let panel_motion = std::mem::take(&mut self.crash_page.panel_motion);
        let store = self.crash_page.store.clone();
        let viewport_width = self.crash_page.viewport_width;
        self.crash_page = CrashPageState {
            generation,
            analysis_token,
            list_focus,
            list_scroll,
            panel,
            panel_motion,
            store,
            viewport_width,
            ..Default::default()
        };
        let _ = request_token;
    }

    /// Move to one of the five in-page sections. The movement direction matches
    /// the target's position, and reversing mid-flight continues from the
    /// opacity already painted instead of jumping.
    pub(super) fn select_crash_panel(&mut self, panel: CrashPanel, cx: &mut Context<Self>) {
        if self.crash_page.panel == panel {
            return;
        }
        let state = &mut self.crash_page;
        let direction = if panel.index() > state.panel.index() { 1.0 } else { -1.0 };
        let current_from = state.panel_motion.from;
        let current_offset = state.panel_motion.offset;
        let painted = state.panel_motion.painted.get();
        let (from, offset) = section_motion_seed(painted, current_from, current_offset, direction);
        state.panel = panel;
        state.panel_motion = PanelMotion {
            panel,
            from,
            offset,
            generation: state.panel_motion.generation.wrapping_add(1),
            painted: state.panel_motion.painted.clone(),
        };
        cx.notify();
    }

    /// Fold or unfold one repeated-evidence group.
    pub(super) fn toggle_crash_evidence(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.crash_page.expanded_evidence.remove(&key) {
            self.crash_page.expanded_evidence.insert(key);
        }
        cx.notify();
    }

    pub(crate) fn refresh_crash(&mut self, cx: &mut Context<Self>) {
        let previous = self
            .crash_page
            .selected
            .and_then(|index| self.crash_page.records.get(index))
            .map(|record| record.directory.clone());
        self.reset_crash_page();
        let Some(game) = self.active_game() else {
            cx.notify();
            return;
        };
        if self.crash_page.list_focus.is_none() {
            self.crash_page.list_focus = Some(cx.focus_handle());
        }
        let generation = self.crash_page.generation;
        let store = self.crash_page.store.clone();
        let data_root = self.data_root.clone();
        self.crash_page.scanning = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (records, store) = cx
                .background_executor()
                .spawn(async move {
                    let store = match store {
                        Some(store) => Some(store),
                        None => Store::open(&data_root).ok(),
                    };
                    let documents = store.as_ref().map(|store| store.repos().documents);
                    let game_id = game.id.clone();
                    let listed = crash::list_records(&game);
                    let records_key = crash::records_cache_key(&game_id);
                    let records = match listed {
                        Ok(records) => {
                            if let (Some(documents), Ok(json)) =
                                (&documents, serde_json::to_string(&records))
                            {
                                let _ = documents.put(&records_key, &json);
                            }
                            Ok(records)
                        }
                        Err(error) => {
                            let cached = documents
                                .as_ref()
                                .and_then(|documents| documents.get(&records_key).ok().flatten())
                                .and_then(|json| {
                                    serde_json::from_str::<Vec<CrashRecord>>(&json).ok()
                                });
                            match cached {
                                Some(cached) => Ok(cached),
                                None => Err(error),
                            }
                        }
                    };
                    if let (Some(documents), Ok(records)) = (&documents, &records) {
                        let prefix = format!("crash/{game_id}/analysis/");
                        let live = records
                            .iter()
                            .map(|record| crash::analysis_cache_key(&game_id, record))
                            .collect::<HashSet<_>>();
                        if let Ok(keys) = documents.list(&prefix) {
                            for key in keys {
                                if !live.contains(&key) {
                                    let _ = documents.delete(&key);
                                }
                            }
                        }
                    }
                    (records, store)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.crash_page.generation != generation {
                    return;
                }
                this.crash_page.store = store;
                this.crash_page.scanning = false;
                match records {
                    Ok(records) => {
                        let selection = previous
                            .and_then(|key| records.iter().position(|record| record.directory == key))
                            .unwrap_or(0);
                        this.crash_page.records = records;
                        if this.crash_page.records.is_empty() {
                            cx.notify();
                        } else {
                            this.analyze_crash_record(selection, cx);
                        }
                    }
                    Err(error) => this.crash_page.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Analyse one record on its own; results from a previous record are
    /// dropped. Runtime facts and the redacted report are refreshed alongside
    /// the analysis, never pieced from another game's data.
    pub(super) fn analyze_crash_record(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(record) = self.crash_page.records.get(index).cloned() else {
            return;
        };
        let Some(game) = self.active_game() else {
            return;
        };
        let token = self.crash_page.analysis_token.wrapping_add(1);
        self.crash_page.analysis_token = token;
        self.crash_page.selected = Some(index);
        self.crash_page.list_scroll.scroll_to_item(index);
        self.crash_page.analysis = None;
        self.crash_page.report = None;
        self.crash_page.preview = None;
        self.crash_page.runtime = None;
        self.crash_page.runtime_loading = true;
        let store = self.crash_page.store.clone();
        let data_root = self.data_root.clone();
        let mods = self.mods.clone();
        let key = crash::analysis_cache_key(&game.id, &record);
        let fingerprint = crash::analysis_fingerprint(&record, &mods);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (analysis, report, runtime) = cx
                .background_executor()
                .spawn(async move {
                    let documents = store.as_ref().map(|store| store.repos().documents);
                    let mut analysis = None;
                    if let Some(documents) = &documents {
                        if let Ok(Some(json)) = documents.get(&key) {
                            if let Ok(cached) = serde_json::from_str::<crash::CachedAnalysis>(&json) {
                                if cached.fingerprint == fingerprint {
                                    analysis = Some(cached.analysis);
                                }
                            }
                        }
                    }
                    let analysis = match analysis {
                        Some(cached) => cached,
                        None => {
                            let fresh = crash::analyze_record(&game, &record);
                            let cached = crash::CachedAnalysis {
                                fingerprint,
                                analysis: fresh.clone(),
                            };
                            if let (Some(documents), Ok(json)) =
                                (&documents, serde_json::to_string(&cached))
                            {
                                let _ = documents.put(&key, &json);
                            }
                            fresh
                        }
                    };
                    let runtime = Some(crash_runtime(&game, &mods, &data_root));
                    let markdown = crash::render_redacted_report(&game, &record, &analysis);
                    (analysis, CrashReport { markdown }, runtime)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.crash_page.analysis_token == token {
                    this.crash_page.analysis = Some(analysis);
                    this.crash_page.report = Some(report);
                    this.crash_page.runtime = runtime;
                    this.crash_page.runtime_loading = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn preview_crash_log(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let token = self.crash_page.analysis_token;
        let ticket = self.crash_page.preview_ticket.wrapping_add(1);
        self.crash_page.preview_ticket = ticket;
        self.crash_page.preview = Some(LogPreview {
            path: path.clone(),
            result: None,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crash::tail_log(&path, crash::DEFAULT_LOG_TAIL_BYTES)
                        .map(|text| tail_lines(&text, PREVIEW_LINES))
                        .map_err(|error| error.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let state = &mut this.crash_page;
                if state.analysis_token == token && state.preview_ticket == ticket {
                    if let Some(preview) = state.preview.as_mut() {
                        preview.result = Some(result);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Move the record selection by `delta`, wrapping around both ends.
    pub(super) fn move_crash_record_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let total = self.crash_page.records.len();
        if total == 0 {
            return;
        }
        let current = self.crash_page.selected.unwrap_or(0);
        let next = if delta > 0 {
            (current + 1) % total
        } else if delta < 0 {
            (current + total - 1) % total
        } else {
            current
        };
        self.analyze_crash_record(next, cx);
    }
}

fn perf_background() {}

/// Capture only facts the local services can actually read. An absent store or
/// failed lookup remains an explicit unknown, never a clean result.
fn crash_runtime(
    game: &crate::contracts::GameInstallation,
    mods: &[ModEntry],
    data_root: &Path,
) -> CrashRuntime {
    let mut runtime = CrashRuntime::default();
    if !game.capabilities.playsets {
        return runtime;
    }
    runtime.available = true;
    let store = Store::open(data_root).ok();
    let documents = store.as_ref().map(|store| store.repos().documents);
    let service = match store.clone() {
        Some(store) => crate::playsets::PlaySetService::from_store(data_root, store),
        None => crate::playsets::PlaySetService::new(data_root),
    };
    match service.list_for_game(&game.id) {
        Ok(sets) => {
            if let Some(active) = sets.into_iter().find(|set| set.active) {
                runtime.active_playset = Some(active.name.clone());
                runtime.active_enabled = active.mods.iter().filter(|item| item.enabled).count();
                let mut ids: Vec<String> = active.mods.iter().map(|item| item.mod_id.clone()).collect();
                ids.sort();
                ids.dedup();
                runtime.active_mod_ids = ids;
                let load_path = crate::games::loadfile::load_file_path(game);
                let actual = crate::games::loadfile::read_load_file(&load_path)
                    .ok()
                    .map(|doc| {
                        doc.enabled_mods
                            .into_iter()
                            .chain(doc.enabled_ugc)
                            .collect::<Vec<_>>()
                    });
                match crate::crash::troubleshoot::dependency_model(game, &active, mods) {
                    Ok(model) => runtime.dependency = Some(model),
                    Err(error) => runtime.dependency_error = Some(error.to_string()),
                }
                runtime.diff = Some(crate::playsets::diff_playset(
                    mods,
                    &active,
                    &crate::playsets::ModDiffOptions {
                        actual_load_order: actual,
                        ..Default::default()
                    },
                ));
            }
        }
        Err(error) => runtime.error = Some(error.to_string()),
    }
    if let Some(documents) = documents {
        match crate::launch::session::pending(&documents, &game.id) {
            Ok(session) => runtime.session = session,
            Err(error) => {
                runtime.error.get_or_insert(error.to_string());
            }
        }
    } else {
        runtime.error.get_or_insert_with(|| "本地数据库不可用，运行快照未知".to_string());
    }
    if let Some(store) = store.clone() {
        let repo = crate::store::repo::CrashTroubleshootRepo::new(store);
        match repo.list_sessions(&game.id, 5) {
            Ok(sessions) => {
                runtime.troubleshoot_sessions =
                    sessions.into_iter().map(|stored| stored.session).collect()
            }
            Err(error) => runtime.troubleshoot_error = Some(error.to_string()),
        }
        match repo.list_runs(&game.id, 20) {
            Ok(runs) => runtime.run_history = runs,
            Err(error) => runtime.run_history_error = Some(error.to_string()),
        }
    }
    let load_path = crate::games::loadfile::load_file_path(game);
    runtime.load_revision = crate::games::fs_util::file_revision(&load_path).ok();
    runtime
}