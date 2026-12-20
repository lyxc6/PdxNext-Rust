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
use super::plan_b::*;

impl AppView {
    fn modlib_game_sets(&self, game_id: &str) -> Vec<PlaySet> {
        self.playsets
            .iter()
            .filter(|set| set.game_id.eq_ignore_ascii_case(game_id))
            .cloned()
            .collect()
    }

    /// Keep the page state's copy of the local playsets in sync. Read-only:
    /// it never activates, enables or removes anything.
    pub(crate) fn modlib_sync_playsets(&mut self, game: &GameInstallation, cx: &mut Context<Self>) {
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
        let mut changed = false;
        with_page_state(|state| {
            if state.last_sync_sig != sig {
                state.last_sync_sig = sig;
                state.playsets = sets;
                changed = true;
            }
        });
        if changed {
            cx.notify();
        }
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

    /// Evidence-backed flags for the derived filters. Missing data stays
    /// missing: no dependency metadata means no "missing dependency" flag and
    /// no modification time means no "recently updated" flag.
    pub(crate) fn modlib_derived_flags(&self, game: &GameInstallation) -> DerivedFlags {
        // Descriptor and metadata reads are I/O: compute once per inventory
        // signature and reuse the result for every frame and key press.
        let signature = format!(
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
        );
        let cached = page_state_snapshot();
        if cached.derived_sig == signature {
            return cached.derived;
        }
        let duplicates = duplicate_ids(&self.mods);
        let dependencies = self.modlib_dependencies(game);
        let missing_dependencies = missing_dependencies(&self.mods, &dependencies);
        let modified = self.modlib_modified_times();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let recently_updated = recently_updated(
            &self.mods,
            &modified,
            now,
            super::page_b::RECENT_UPDATE_WINDOW_SECS,
        );
        let flags = DerivedFlags {
            duplicates,
            missing_dependencies,
            recently_updated,
        };
        with_page_state(|state| {
            state.derived = flags.clone();
            state.derived_sig = signature;
        });
        flags
    }

    fn modlib_dependencies(&self, game: &GameInstallation) -> HashMap<String, Vec<String>> {
        let mut map = HashMap::new();
        for entry in &self.mods {
            let deps = crate::mods::dependencies_for(game, entry);
            if !deps.is_empty() {
                map.insert(mod_stable_key(entry), deps);
            }
        }
        map
    }

    fn modlib_modified_times(&self) -> HashMap<String, u64> {
        let mut map = HashMap::new();
        for entry in &self.mods {
            let path = entry
                .path
                .as_ref()
                .filter(|path| path.exists())
                .or_else(|| entry.archive_path.as_ref().filter(|path| path.exists()));
            let Some(path) = path else {
                continue;
            };
            let modified = std::fs::metadata(path)
                .ok()
                .and_then(|meta| meta.modified().ok())
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs());
            if let Some(seconds) = modified {
                map.insert(mod_stable_key(entry), seconds);
            }
        }
        map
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
