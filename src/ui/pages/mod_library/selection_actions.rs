//! Plan B Mod library actions: local playset membership only.
//!
//! The game's load configuration is owned by the playsets page. This module
//! never calls `sync_active`, `apply_playset*`, `reconcile_active_mods` or
//! `start_load_active`, and it never writes a playset JSON directly.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::*;

use crate::contracts::*;
use crate::ui::shared::*;
use crate::ui::shell::AppView;

use super::super::shared_page::*;
use super::plan::*;

impl AppView {
    pub(crate) fn modlib_playsets_for(&self, game: &GameInstallation) -> Rc<Vec<Rc<IndexedPlayset>>> {
        let game_sets = || self.playsets.iter().filter(|set| set.game_id.eq_ignore_ascii_case(&game.id));
        with_page_state(|state| {
            // Compare content so enabled changes are visible even when the count
            // and storage timestamp happen to match.
            if !game_sets().eq(state.playsets.iter().map(|set| &set.set)) {
                state.playsets = Rc::new(game_sets().map(|set| {
                    Rc::new(IndexedPlayset::new(set.clone()))
                }).collect());
            }
            state.playsets.clone()
        })
    }

    pub(crate) fn modlib_set_target(&mut self, target: Option<String>, cx: &mut Context<Self>) {
        let changed = with_page_state(|state| {
            if state.target_playset_id == target {
                return false;
            }
            state.target_playset_id = target;
            true
        });
        if changed {
            cx.notify();
        }
    }

    fn modlib_derived_signature(&self, game: &GameInstallation) -> (u64, String, String) {
        (self.mod_inventory_revision, game.id.clone(), game.version.clone())
    }

    /// Precompute descriptor dependencies, file modification times and derived
    /// filter flags on the background executor so opening the Mod library
    /// never blocks the UI thread on per-mod disk I/O.
    pub(crate) fn modlib_warm_derived(&self, game: &GameInstallation, cx: &mut Context<Self>) {
        if self.mods.is_empty() {
            return;
        }
        let signature = self.modlib_derived_signature(game);
        let should_start = with_page_state(|state| {
            if state.derived_sig.as_ref() == Some(&signature) || state.derived_pending_sig.as_ref() == Some(&signature) {
                return false;
            }
            state.derived_pending_sig = Some(signature.clone());
            true
        });
        if !should_start {
            return;
        }
        let game = game.clone();
        let mods = self.mods.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let (flags, dependencies, files) = executor
                .spawn(async move {
                    let duplicates = duplicate_ids(&mods);
                    let mut dependencies = HashMap::new();
                    let mut modified = HashMap::new();
                    let mut files = HashMap::new();
                    for entry in &mods {
                        let key = mod_stable_key(entry);
                        let deps = crate::mods::dependencies_for(&game, entry);
                        if !deps.is_empty() {
                            dependencies.insert(key.clone(), deps);
                        }
                        let metadata = entry
                            .path
                            .as_ref()
                            .and_then(|path| std::fs::metadata(path).ok().map(|meta| (path, meta)))
                            .or_else(|| entry.archive_path.as_ref().and_then(|path| {
                                std::fs::metadata(path).ok().map(|meta| (path, meta))
                            }));
                        let has_directory = metadata.as_ref().is_some_and(|(path, meta)| {
                            meta.is_dir() || path.parent().is_some()
                        });
                        let thumbnail = entry.thumbnail_path.as_ref().filter(|path| path.is_file())
                            .cloned()
                            .or_else(|| super::helpers::mod_local_thumbnail(entry.path.as_deref()));
                        files.insert(entry.id.clone(), ModFiles { has_directory, thumbnail });
                        if let Some((_, metadata)) = metadata {
                            let seconds = metadata.modified().ok()
                                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                                .map(|duration| duration.as_secs());
                            if let Some(seconds) = seconds {
                                modified.insert(key, seconds);
                            }
                        }
                    }
                    let missing_dependencies = missing_dependencies(&mods, &dependencies);
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|duration| duration.as_secs())
                        .unwrap_or(0);
                    let recently_updated = recently_updated(
                        &mods,
                        &modified,
                        now,
                        super::page::RECENT_UPDATE_WINDOW_SECS,
                    );
                    (
                        DerivedFlags {
                            duplicates,
                            missing_dependencies,
                            recently_updated,
                        },
                        dependencies,
                        files,
                    )
                })
                .await;

            let applied = with_page_state(|state| {
                if state.derived_pending_sig.as_ref() != Some(&signature) {
                    return false;
                }
                state.derived = Rc::new(flags);
                state.dependencies = dependencies;
                state.files = Rc::new(files);
                state.derived_sig = Some(signature);
                state.derived_pending_sig = None;
                true
            });
            if applied {
                let _ = this.update(cx, |_this, cx| cx.notify());
            }
        })
        .detach();
    }

    /// Cached dependencies for one Mod (pure memory read; populated by
    /// `modlib_warm_derived`).
    pub(crate) fn modlib_dependencies_for(&self, entry: &ModEntry) -> Vec<String> {
        let key = mod_stable_key(entry);
        with_page_state(|state| state.dependencies.get(&key).cloned().unwrap_or_default())
    }

    /// Evidence-backed flags for the derived filters. Pure memory read: if the
    /// background scan has not finished yet, returns empty flags rather than
    /// stalling the render thread on disk I/O.
    pub(crate) fn modlib_derived_flags(&self, game: &GameInstallation) -> Rc<DerivedFlags> {
        let signature = self.modlib_derived_signature(game);
        with_page_state(|state| {
            if state.derived_sig.as_ref() == Some(&signature) {
                state.derived.clone()
            } else {
                Rc::default()
            }
        })
    }

    pub(super) fn modlib_files(&self, game: &GameInstallation) -> Option<Rc<HashMap<String, ModFiles>>> {
        let signature = self.modlib_derived_signature(game);
        with_page_state(|state| {
            (state.derived_sig.as_ref() == Some(&signature)).then(|| state.files.clone())
        })
    }

    /// The rows the page currently shows (search + page filter + target).
    fn modlib_b_visible_rows(&self) -> Rc<Vec<ModEntry>> {
        let Some(game) = self.active_game() else {
            return Rc::default();
        };
        let (target_id, filter) = with_page_state(|state| (state.target_playset_id.clone(), state.filter));
        let sets = self.modlib_playsets_for(&game);
        let target = target_id.as_ref().and_then(|id| sets.iter().find(|set| &set.set.id == id));
        self.modlib_rows(&game, filter, target, &self.modlib_derived_flags(&game))
    }

    /// Add one Mod to the given local playset. Never activates the set, never
    /// enables an existing disabled member and never writes the load file.
    pub(crate) fn modlib_add_mod_to_set(
        &mut self,
        mod_id: String,
        target_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.config_read_only() {
            self.notify_toast(
                pick(self.lang, "只读模式，未写入播放集", "Read-only; playset not changed"),
                Tone::Gold,
                cx,
            );
            return;
        }
        let Some(game) = self.active_game() else {
            return;
        };
        let target_id = target_id.or_else(|| with_page_state(|state| state.target_playset_id.clone()));
        let Some(target_id) = target_id else {
            self.notify_toast(
                pick(self.lang, "请先选择目标播放集", "Choose a target playset first"),
                Tone::Gold,
                cx,
            );
            return;
        };
        let result: AppResult<(String, usize)> = (|| {
            let service = crate::playsets::PlaySetService::new(&self.data_root);
            let target = service.get(&target_id)?;
            if !target.game_id.eq_ignore_ascii_case(&game.id) {
                return Err(AppError::new(
                    ErrorKind::InvalidData,
                    "目标播放集不属于当前游戏",
                ));
            }
            let plan = plan_add(&target, std::slice::from_ref(&mod_id));
            if !plan.add.is_empty() {
                service.add_mods(&target_id, &plan.add)?;
            }
            Ok((target.name, plan.add.len()))
        })();
        match result {
            Ok((name, added)) => {
                let _ = self.reload_playsets_sync();
                let message = if added > 0 {
                    format!(
                        "{}「{}」",
                        pick(self.lang, "已加入播放集", "Added to playset "),
                        ellipsize(&name, 24)
                    )
                } else {
                    format!(
                        "{}「{}」",
                        pick(self.lang, "已在播放集中", "Already in playset "),
                        ellipsize(&name, 24)
                    )
                };
                self.notify_toast(message, Tone::Green, cx);
            }
            Err(error) => {
                self.action_error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    /// Arrow-key selection inside the filtered Mod inventory. It walks the
    /// same rows the list renders, so a hidden row can never be selected.
    pub(crate) fn modlib_b_move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let rows = self.modlib_b_visible_rows();
        if rows.is_empty() {
            return;
        }
        let current = self
            .selected_mod_id
            .as_ref()
            .and_then(|id| rows.iter().position(|row| &row.id == id))
            .unwrap_or(0);
        let next = if delta > 0 {
            (current + 1).min(rows.len() - 1)
        } else if current == 0 {
            rows.len() - 1
        } else {
            current - 1
        };
        self.selected_mod_id = Some(rows[next].id.clone());
        self.scroll_handle
            .scroll_to_item(next, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Enter/Tab/arrow keys from the search box: step onto the filtered list
    /// and give it keyboard focus.
    pub(crate) fn modlib_b_focus_from_search(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.modlib_b_visible_rows();
        if rows.is_empty() {
            return;
        }
        let current = self
            .selected_mod_id
            .as_ref()
            .and_then(|id| rows.iter().position(|row| &row.id == id));
        let next = match current {
            Some(index) if delta > 0 => (index + 1).min(rows.len() - 1),
            Some(index) if delta < 0 => index.saturating_sub(1),
            Some(index) => index,
            None if delta < 0 => rows.len() - 1,
            None => 0,
        };
        self.selected_mod_id = Some(rows[next].id.clone());
        self.scroll_handle
            .scroll_to_item(next, ScrollStrategy::Nearest);
        self.list_focus.focus(window, cx);
        cx.notify();    }
}
