use super::prelude::*;
use super::model::*;
use super::helpers::*;

impl AppView {
    pub(crate) fn reset_crash_page(&mut self) {
        let generation = self.crash_page.generation.wrapping_add(1);
        let analysis_token = self.crash_page.analysis_token.wrapping_add(1);
        let list_focus = self.crash_page.list_focus.take();
        let list_scroll = self.crash_page.list_scroll.clone();
        let mut folds = self.crash_page.folds.clone();
        for fold in &mut folds {
            // A pending close timer may never run after the page is reset, so
            // the sections start from a clean state.
            fold.closing = false;
        }
        let viewport_width = self.crash_page.viewport_width;
        let store = self.crash_page.store.clone();
        self.crash_page = CrashPageState {
            generation,
            analysis_token,
            list_focus,
            list_scroll,
            folds,
            store,
            viewport_width,
            ..Default::default()
        };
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
                    // Opening the store and every store call stays off the UI
                    // thread. A missing or broken store only disables caching.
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
                        // A failed scan falls back to the last index instead of
                        // turning the page into an error.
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
                    // Drop analyses of records that no longer exist.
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
                            .and_then(|key| {
                                records.iter().position(|record| record.directory == key)
                            })
                            .unwrap_or(0);
                        this.crash_page.records = records;
                        this.analyze_crash_record(selection, cx);
                    }
                    Err(error) => this.crash_page.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Analyse one record on its own; results from a previous record are dropped.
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
        self.crash_page.preview = None;
        let store = self.crash_page.store.clone();
        let key = crash::analysis_cache_key(&game.id, &record);
        let fingerprint = crash::analysis_fingerprint(&record, &self.mods);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let analysis = cx
                .background_executor()
                .spawn(async move {
                    // Cache first, always off the UI thread. A missing store,
                    // unreadable document or stale fingerprint just re-runs
                    // the analysis.
                    let documents = store.as_ref().map(|store| store.repos().documents);
                    if let Some(documents) = &documents {
                        if let Ok(Some(json)) = documents.get(&key) {
                            if let Ok(cached) = serde_json::from_str::<crash::CachedAnalysis>(&json)
                            {
                                if cached.fingerprint == fingerprint {
                                    return cached.analysis;
                                }
                            }
                        }
                    }
                    let analysis = crash::analyze_record(&game, &record);
                    let cached = crash::CachedAnalysis {
                        fingerprint,
                        analysis: analysis.clone(),
                    };
                    if let (Some(documents), Ok(json)) =
                        (&documents, serde_json::to_string(&cached))
                    {
                        let _ = documents.put(&key, &json);
                    }
                    analysis
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.crash_page.analysis_token == token {
                    this.crash_page.analysis = Some(analysis);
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
                        .map(|text| tail_lines(&text, PREVIEW_LINES, PREVIEW_LINE_CHARS))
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
