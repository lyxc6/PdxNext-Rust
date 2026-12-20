//! AppView integration helpers for the playset page state and the interaction
//! state machine that owns the two-column / add-picker workflow.

use crate::contracts::PlaySet;
use crate::ui::pages::mod_library;
use crate::ui::shared::*;
use crate::ui::shell::AppView;
use crate::ui::shell::PlaysetAction;
use gpui_kit::*;

use super::interaction::state::{
    BatchSource, InteractionResult, PlaysetChange, PlaysetInteraction,
};
use super::layout::*;

impl AppView {
    pub(crate) fn selected_playset(&self) -> Option<&PlaySet> {
        let id = self.selected_playset_id.as_deref()?;
        self.playsets.iter().find(|set| set.id == id)
    }

    /// Keep the interaction state machine aligned with the selected playset,
    /// the loaded library and the current name translations. Cheap to call on
    /// every render: it only rebuilds when the identity or library size
    /// actually changed.
    pub(crate) fn sync_playset_interaction(&mut self) {
        let selected = self.selected_playset().cloned();
        let Some(set) = selected else {
            self.playset_interaction.clear();
            return;
        };
        let set_changed = self
            .playset_interaction
            .saved_set()
            .map(|saved| !saved.id.eq_ignore_ascii_case(&set.id))
            .unwrap_or(true);
        if set_changed {
            self.playset_interaction.select_set(&set);
        }
        if self.playset_interaction.library().len() != self.mods.len() {
            self.playset_interaction
                .load_library(self.mods.clone(), |_| Vec::new());
        }
        self.playset_interaction
            .set_translations(mod_library::translated_mod_names());
    }

    pub(crate) fn sync_playset_page_settings(&mut self) {
        let layout = self.settings.playset_layout.clone();
        let split = Some(self.settings.playset_split_percent as f32 / 100.0);
        if self.playset_page.layout_pref.setting_value() != layout
            || split.is_some_and(|ratio| (ratio - self.playset_page.split_ratio).abs() > 0.001)
        {
            self.playset_page.sync_settings(&layout, split);
        }
    }

    pub(crate) fn select_playset(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_playset_id.as_deref() == Some(id.as_str()) {
            return;
        }
        self.selected_playset_id = Some(id);
        self.playset_action = PlaysetAction::Create;
        self.playset_draft.clear();
        self.playset_candidate_query.clear();
        self.playset_search_query.clear();
        self.playset_candidate_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.playset_search_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.playset_page.reset_for_playset();
        self.playset_interaction.clear();
        self.close_playset_sort_preview();
        self.sync_playset_interaction();
        cx.notify();
    }

    pub(crate) fn set_playset_layout(&mut self, layout: PlaysetLayoutMode, cx: &mut Context<Self>) {
        self.playset_page.layout_pref = layout;
        self.persist_settings(
            move |settings| settings.playset_layout = layout.setting_value().to_string(),
            "播放集布局已保存",
            "Playset layout saved",
            cx,
        );
        self.arm_toast(cx);
    }

    pub(crate) fn persist_playset_split_ratio(&mut self, cx: &mut Context<Self>) {
        let percent = (self.playset_page.split_ratio.clamp(SPLIT_MIN_RATIO, SPLIT_MAX_RATIO) * 100.0)
            .round() as u16;
        match self
            .settings_store
            .update(move |settings| settings.playset_split_percent = percent)
        {
            Ok(settings) => {
                self.settings = settings;
                cx.notify();
            }
            Err(error) => self.notify_toast(error.to_string(), Tone::Red, cx),
        }
    }

    pub(crate) fn finish_playset_split_drag(&mut self, cx: &mut Context<Self>) {
        if self.playset_page.split_dragging {
            self.playset_page.split_dragging = false;
            self.playset_page.split_drag_origin_x = 0.0;
            self.playset_page.split_drag_total_width = 0.0;
            self.persist_playset_split_ratio(cx);
            cx.notify();
        }
    }
    /// Run one interaction mutation, persist its `PlaysetChange` through the
    /// adapter, then refresh the shell's playset list and load snapshot.
    pub(crate) fn commit_playset_interaction<F>(
        &mut self,
        cx: &mut Context<Self>,
        mutate: F,
        success_zh: &'static str,
        success_en: &'static str,
    ) where
        F: FnOnce(&mut PlaysetInteraction) -> InteractionResult<Option<PlaysetChange>>,
    {
        let outcome = match mutate(&mut self.playset_interaction) {
            Ok(outcome) => outcome,
            Err(error) => {
                self.notify_toast(error.to_string(), Tone::Red, cx);
                return;
            }
        };
        let Some(change) = outcome else {
            cx.notify();
            return;
        };
        let service = crate::playsets::PlaySetService::new(&self.data_root);
        match super::interaction::adapter::commit_interaction(
            &service,
            &mut self.playset_interaction,
            &change,
        ) {
            Ok(_) => {
                if let Some(game) = self.active_game() {
                    if service
                        .get_active_for_game(&game.id)
                        .ok()
                        .flatten()
                        .is_some()
                    {
                        let _ = service.sync_active(&game, &self.mods);
                    }
                }
                let _ = self.reload_playsets_sync();
                self.start_load_active(cx);
                self.sync_playset_interaction();
                self.notify_toast(
                    pick(self.lang, success_zh, success_en),
                    Tone::Green,
                    cx,
                );
            }
            Err(error) => self.notify_toast(error.to_string(), Tone::Red, cx),
        }
        cx.notify();
    }

    pub(crate) fn enter_add_mods_subpage(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_playset_id.is_none() {
            self.notify_toast(
                pick(self.lang, "先选择一个播放集", "Choose a playset first"),
                Tone::Gold,
                cx,
            );
            return;
        }
        self.playset_candidate_query.clear();
        self.playset_candidate_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.sync_playset_interaction();
        match self.playset_interaction.open_add_picker() {
            Ok(()) => {
                self.playset_page.enter_add_mods();
                cx.notify();
            }
            Err(error) => self.notify_toast(error.to_string(), Tone::Red, cx),
        }
    }

    pub(crate) fn confirm_add_mods_subpage(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_open = self.playset_interaction.add_picker().is_some();
        self.commit_playset_interaction(
            cx,
            |state| {
                if state.batch_prompt().is_none() {
                    let _ = state.request_batch_add(BatchSource::AddPicker)?;
                }
                state.confirm_batch_add()
            },
            "已添加到播放集",
            "Added to playset",
        );
        if was_open && self.playset_interaction.add_picker().is_none() {
            self.playset_page.back_to_load_order();
            self.playset_candidate_query.clear();
            self.playset_candidate_input
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        cx.notify();
    }

    pub(crate) fn playset_leave_subpage(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.playset_interaction.back_from_picker();
        self.playset_page.back_to_load_order();
        self.playset_candidate_query.clear();
        self.playset_search_query.clear();
        self.playset_candidate_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.playset_search_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }

    pub(crate) fn clear_playset_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.playset_search_query.clear();
        self.playset_search_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }

    pub(crate) fn open_playset_history(&mut self, game_id: String, cx: &mut Context<Self>) {
        self.playset_page.enter_history();
        self.playset_page.history_loading = true;
        self.playset_page.history_error = None;
        let repo = self
            .app_data
            .as_ref()
            .map(|data| data.repos().playsets.clone());
        cx.spawn(async move |this, cx| {
            let result = match repo {
                Some(repo) => cx
                    .background_executor()
                    .spawn(async move { repo.history(&game_id, 60) })
                    .await,
                None => Ok(Vec::new()),
            };
            let _ = this.update(cx, |this, cx| {
                this.playset_page.history_loading = false;
                match result {
                    Ok(history) => {
                        this.playset_page.history = history;
                        this.playset_page.history_error = None;
                    }
                    Err(error) => {
                        this.playset_page.history_error = Some(error.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn ensure_playsets_translated(&self, cx: &mut Context<Self>) {
        if !mod_library::translation_wanted(&self.settings) {
            return;
        }
        let names: Vec<String> = self.mods.iter().map(|entry| entry.name.clone()).collect();
        mod_library::ensure_mod_names_translated(
            self.settings.clone(),
            self.data_root.clone(),
            names,
            cx,
        );
    }
}
