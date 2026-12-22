//! Plan B Mod library actions: local playset membership only.
//!
//! The game's load configuration is owned by the playsets page. This module
//! never calls `sync_active`, `apply_playset*`, `reconcile_active_mods` or
//! `start_load_active`, and it never writes a playset JSON directly.

use std::collections::{HashMap, HashSet};

use gpui_kit::*;

use crate::contracts::*;
use crate::ui::shared::*;
use crate::ui::shell::AppView;

use super::super::shared_page::*;
use super::plan::*;

impl AppView {
    fn modlib_game_sets(&self, game_id: &str) -> Vec<PlaySet> {
        self.playsets
            .iter()
            .filter(|set| set.game_id.eq_ignore_ascii_case(game_id))
            .cloned()
            .collect()
    }

    /// Keep the page state's copy of the local playsets in sync. Read-only:
    /// it never activates, enables or removes anything. Updates state in place
    /// so callers in `render()` do not trigger a redundant full-page repaint.
    pub(crate) fn modlib_sync_playsets(&mut self, game: &GameInstallation, _cx: &mut Context<Self>) {
        let sets = self.modlib_game_sets(&game.id);
        let sig = sets
            .iter()
            .map(|set| {
                format!(
                    "{}:{}:{}:{}:{}",
                    set.id,
                    set.name,
                    set.active,
                    set.mods.len(),
                    set.updated_at
                )
            })
            .collect::<Vec<_>>()
            .join("|");
        with_page_state(|state| {
            if state.last_sync_sig != sig {
                state.last_sync_sig = sig;
                state.playsets = sets;
            }
        });
    }

    pub(crate) fn modlib_playsets_for(&self, game: &GameInstallation) -> Vec<PlaySet> {
        let snap = page_state_snapshot();
        if snap.playsets.iter().any(|set| set.game_id.eq_ignore_ascii_case(&game.id))
            || snap.context_key.starts_with(&format!("{}|", game.id))
        {
            snap.playsets
        } else {
            let live = self.modlib_game_sets(&game.id);
            with_page_state(|state| state.playsets = live.clone());
            live
        }
    }

    pub(crate) fn modlib_set_target(&mut self, target: Option<String>, cx: &mut Context<Self>) {
        with_page_state(|state| {
            state.target_playset_id = target;
        });
        cx.notify();
    }

    pub(crate) fn modlib_workshop_id_set(&self) -> HashSet<String> {
        self.mods
            .iter()
            .filter_map(|entry| entry.workshop_id.clone())
            .collect()
    }

    fn modlib_derived_signature(&self, game: &GameInstallation) -> String {
        format!(
            "{}|{}|{}",
            game.id,
            game.version,
            self.mods
                .iter()
                .map(|entry| format!(
                    "{}:{}:{}:{}",
                    mod_stable_key(entry),
                    entry.version,
                    entry.supported_version,
                    entry
                        .path
                        .as_ref()
                        .map(|path| path.display().to_string())
                        .unwrap_or_default()
                ))
                .collect::<Vec<_>>()
                .join("|")
        )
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
            if state.derived_sig == signature || state.derived_pending_sig == signature {
                return false;
            }
            state.derived_pending_sig = signature.clone();
            true
        });
        if !should_start {
            return;
        }
        let game = game.clone();
        let mods = self.mods.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let (flags, dependencies) = executor
                .spawn(async move {
                    let duplicates = duplicate_ids(&mods);
                    let mut dependencies = HashMap::new();
                    let mut modified = HashMap::new();
                    for entry in &mods {
                        let key = mod_stable_key(entry);
                        let deps = crate::mods::dependencies_for(&game, entry);
                        if !deps.is_empty() {
                            dependencies.insert(key.clone(), deps);
                        }
                        let path = entry
                            .path
                            .as_ref()
                            .filter(|path| path.exists())
                            .or_else(|| entry.archive_path.as_ref().filter(|path| path.exists()));
                        if let Some(path) = path {
                            let seconds = std::fs::metadata(path)
                                .ok()
                                .and_then(|meta| meta.modified().ok())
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
                    )
                })
                .await;

            let applied = with_page_state(|state| {
                if state.derived_pending_sig != signature {
                    return false;
                }
                state.derived = flags;
                state.dependencies = dependencies;
                state.derived_sig = signature;
                state.derived_pending_sig.clear();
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
    pub(crate) fn modlib_derived_flags(&self, game: &GameInstallation) -> DerivedFlags {
        let signature = self.modlib_derived_signature(game);
        with_page_state(|state| {
            if state.derived_sig == signature {
                state.derived.clone()
            } else {
                DerivedFlags::default()
            }
        })
    }

    /// The rows the page currently shows (search + page filter + target).
    pub(crate) fn modlib_b_visible_rows(&self) -> Vec<ModEntry> {
        let Some(game) = self.active_game() else {
            return Vec::new();
        };
        let state = page_state_snapshot();
        let sets = self.modlib_playsets_for(&game);
        let target = state
            .target_playset_id
            .as_ref()
            .and_then(|id| sets.iter().find(|set| &set.id == id))
            .cloned();
        let flags = self.modlib_derived_flags(&game);
        filter_rows(
            &self.mod_library_rows(),
            state.filter,
            target.as_ref(),
            &flags,
            &game.version,
        )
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
        let target_id = target_id.or_else(|| page_state_snapshot().target_playset_id.clone());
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
                with_page_state(|state| state.last_sync_sig.clear());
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
