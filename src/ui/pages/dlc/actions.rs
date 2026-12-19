//! DLC page actions.

use crate::ui::pages::*;
use crate::dlc::{self, catalog, ownership};
use gpui_kit::*;
use std::collections::HashMap;

use crate::ui::motion;
use crate::ui::shell::AppView;

use super::state::*;

impl AppView {
    pub(crate) fn refresh_dlc_page(&mut self, cx: &mut Context<Self>) {
        let active = self.active_game().filter(|game| game.capabilities.dlc);
        if self.dlc_page.store.is_none() && !self.dlc_page.store_unavailable {
            if self.dlc_page.opening_store {
                return;
            }
            self.dlc_page.opening_store = true;
            let data_root = self.data_root.clone();
            cx.spawn(async move |this, cx| {
                // Opening the Store touches the disk, so it stays off the UI
                // thread. Until it answers the page keeps its loading state.
                let opened = cx
                    .background_executor()
                    .spawn(async move { crate::app_data::shared_store(&data_root) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.dlc_page.opening_store = false;
                    match opened {
                        Ok(store) => this.dlc_page.store = Some(store),
                        Err(_) => this.dlc_page.store_unavailable = true,
                    }
                    this.refresh_dlc_page(cx);
                });
            })
            .detach();
            return;
        }
        let page = &mut self.dlc_page;
        let changed = page.game != active;
        if !changed && (page.loading || page.checking_account || page.saving) {
            return;
        }
        page.generation += 1;
        let generation = page.generation;
        page.game = active.clone();
        page.language = self.lang;
        page.error = None;
        page.account_verified = false;
        page.saving = false;
        for entry in &mut page.entries {
            entry.owned = None;
        }
        if changed {
            page.entries.clear();
            page.filter = Filter::All;
            page.selected = None;
            page.patch = None;
            page.show_patch = false;
            page.cover_motions.clear();
            page.details_motion = motion::MotionSlot::new("dlc-details");
            page.details_motion_key = 0;
            page.details_shown = None;
            page.details_epoch = page.details_epoch.wrapping_add(1);
            page.clear_translation_state();
        }
        page.loading = active.is_some();
        page.checking_account = active.is_some();
        cx.notify();
        let Some(game) = active else { return; };
        let store = self.dlc_page.store.clone();
        let data_root = self.data_root.clone();
        let lang = self.lang;
        cx.spawn(async move |this, cx| {
            let local_game = game.clone();
            let local_root = data_root.clone();
            let local_store = store;
            let local = cx.background_executor().spawn(async move {
                let cache = catalog::CacheStore::new(local_store);
                let patch = dlc::patch_status(&local_game);
                let media = catalog::MediaContext::load(&local_root, lang == Lang::Zh, cache.clone());
                let official_names =
                    dlc::localization::official_names(&local_game, localization_code(lang));
                let local_steam = ownership::local_query(&local_game);
                let entries = dlc::scan_dlc(&local_game).map(|mut entries| {
                    catalog::add_steam_listing(
                        &local_game,
                        &local_root,
                        &mut entries,
                        local_steam.as_ref(),
                        &cache,
                    );
                    catalog::apply_ownership(&mut entries, local_steam.as_ref());
                    let mut localized_names = HashMap::new();
                    let mut localized_descriptions = HashMap::new();
                    let entries = entries
                        .into_iter()
                        .map(|entry| {
                            let catalog::MediaText {
                                entry,
                                localized_name,
                                localized_description,
                            } = catalog::with_media(entry, &media, false);
                            if let Some(name) = localized_name {
                                localized_names.insert(entry.id.clone(), name);
                            }
                            if let Some(description) = localized_description {
                                localized_descriptions.insert(entry.id.clone(), description);
                            }
                            entry
                        })
                        .collect::<Vec<_>>();
                    (
                        entries,
                        localized_names,
                        localized_descriptions,
                        official_names,
                    )
                });
                let path = crate::games::loadfile::load_file_path(&local_game);
                let can_write = std::fs::metadata(&path).is_ok_and(|meta| meta.is_file() && !meta.permissions().readonly())
                    || (!path.exists() && path.parent().is_some_and(|parent| parent.is_dir()));
                (
                    entries,
                    patch,
                    can_write,
                    cache,
                    local_steam.as_ref().is_some_and(|steam| !steam.owned.is_empty()),
                )
            }).await;
            let (entries, patch, can_write, cache, local_verified) = local;
            let scan_ok = entries.is_ok();
            if !this.update(cx, |this, cx| {
                let page = &mut this.dlc_page;
                if page.generation != generation { return false; }
                page.loading = false;
                page.patch = Some(patch);
                page.can_write = can_write;
                page.checking_account = false;
                page.account_verified = scan_ok && local_verified;
                match &entries {
                    Ok((
                        entries,
                        localized_names,
                        localized_descriptions,
                        official_names,
                    )) => {
                        page.entries.clone_from(entries);
                        page.localized_names.clone_from(localized_names);
                        page.localized_descriptions.clone_from(localized_descriptions);
                        page.official_names.clone_from(official_names);
                    }
                    Err(error) => {
                        page.error = Some(error.to_string());
                        page.entries.clear();
                    }
                }
                cx.notify();
                scan_ok
            }).unwrap_or(false) { return; }
            let Ok((entries, _, _, _)) = entries else { return; };

            let media = {
                let root = data_root.clone();
                let cache = cache.clone();
                let chinese = lang == Lang::Zh;
                cx.background_executor().spawn(async move {
                    catalog::MediaContext::load(&root, chinese, cache)
                }).await
            };
            // Cover warm-up is on by default after the list is shown. Small
            // batches keep it bounded until the shared policy can cap it.
            for batch in entries.chunks(4) {
                // A game switch bumps the generation. Stop starting warm-up
                // work for the old catalogue even if its batch is still
                // finishing.
                let still_current = this
                    .update(cx, |this, _| this.dlc_page.generation == generation)
                    .unwrap_or(false);
                if !still_current {
                    return;
                }
                let tasks: Vec<_> = batch.iter().cloned().map(|entry| {
                    let media = media.clone();
                    cx.background_executor().spawn(async move {
                        catalog::with_media(entry, &media, true)
                    })
                }).collect();
                let mut updated = Vec::new();
                for task in tasks {
                    updated.push(task.await);
                }
                if !this.update(cx, |this, cx| {
                    let page = &mut this.dlc_page;
                    if page.generation != generation { return false; }
                    for media in updated {
                        let catalog::MediaText {
                            entry,
                            localized_name,
                            localized_description,
                        } = media;
                        let id = entry.id.clone();
                        if let Some(target) = page.entries.iter_mut().find(|candidate| candidate.id == id) {
                            target.name = entry.name;
                            target.description = entry.description;
                            target.thumbnail_path = entry.thumbnail_path;
                        }
                        if let Some(name) = localized_name {
                            page.localized_names.insert(id.clone(), name);
                        }
                        if let Some(description) = localized_description {
                            page.localized_descriptions.insert(id, description);
                        }
                    }
                    cx.notify();
                    true
                }).unwrap_or(false) { return; }
            }
        }).detach();
    }

    pub(super) fn toggle_owned_dlc(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else { return; };
        let page = &mut self.dlc_page;
        if page.game.as_ref() != Some(&game) || page.saving || page.loading || !page.can_write {
            return;
        }
        let Some(entry) = page
            .entries
            .iter()
            .find(|entry| entry.id == id && entry.manageable && entry.owned != Some(false))
            .cloned()
        else {
            return;
        };
        page.saving = true;
        page.error = None;
        let generation = page.generation;
        let target_id = entry.id.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move {
                let owned = entry.owned;
                let result = dlc::set_dlc_enabled(&game, &id, enabled).map(|entries| entries
                    .into_iter().find(|candidate| candidate.id == id).map(|candidate| candidate.enabled));
                (owned, result)
            }).await;
            let _ = this.update(cx, |this, cx| {
                let page = &mut this.dlc_page;
                if page.generation != generation { return; }
                page.saving = false;
                match result {
                    (Some(false), _) => {
                        if let Some(target) = page.entries.iter_mut().find(|candidate| candidate.id == target_id) {
                            target.owned = Some(false);
                        }
                        page.error = Some(
                            pick(this.lang, "当前账号不拥有这项 DLC。", "This DLC is not owned by the current account.")
                                .into(),
                        );
                    }
                    (verified, Ok(Some(saved))) => {
                        if let Some(target) = page.entries.iter_mut().find(|candidate| candidate.id == target_id) {
                            target.enabled = saved;
                            if let Some(verified) = verified {
                                target.owned = Some(verified);
                            }
                        }
                    }
                    (verified, Err(error)) => {
                        page.error = Some(error.to_string());
                        if verified.is_none() {
                            page.account_verified = false;
                        }
                    }
                    (_, Ok(None)) => {}
                }
                cx.notify();
            });
        }).detach();
    }

    /// Change the selected DLC and drive the details enter/exit motion.
    pub(super) fn select_dlc(&mut self, next: Option<String>, cx: &mut Context<Self>) {
        if self.dlc_page.selected == next {
            return;
        }
        let epoch = self.dlc_page.details_epoch.wrapping_add(1);
        self.dlc_page.details_epoch = epoch;
        self.dlc_page.selected = next.clone();
        self.dlc_page.cancel_translation();
        match next {
            Some(id) => {
                let key = self
                    .dlc_page
                    .entries
                    .iter()
                    .find(|entry| entry.id == id)
                    .map(details_motion_key);
                let page = &mut self.dlc_page;
                if let Some(key) = key {
                    // A different entry starts a fresh generation so the old
                    // panel's painted value cannot leak into the new one.
                    if page.details_motion_key != key {
                        page.details_motion = motion::MotionSlot::new("dlc-details");
                        page.details_motion_key = key;
                    }
                }
                page.details_shown = Some(id);
                cx.notify();
            }
            None => {
                let Some(shown) = self.dlc_page.details_shown.clone() else {
                    cx.notify();
                    return;
                };
                let spec = motion::MotionSpec::fade_slide(6.0);
                let resolution = motion::resolution(
                    &self.settings.ui_motion,
                    self.prefs.reduced_motion || cx.reduce_motion(),
                );
                let resolved = spec.resolve(resolution);
                if resolved.is_static() {
                    let page = &mut self.dlc_page;
                    page.details_shown = None;
                    page.details_motion_key = 0;
                    page.details_motion = motion::MotionSlot::new("dlc-details");
                    cx.notify();
                    return;
                }
                cx.notify();
                // Keep the panel mounted until its fade-out has finished.
                let wait = resolved.total();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |this, cx| {
                        let page = &mut this.dlc_page;
                        if page.details_epoch == epoch
                            && page.selected.is_none()
                            && page.details_shown.as_deref() == Some(shown.as_str())
                        {
                            page.details_shown = None;
                            page.details_motion_key = 0;
                            page.details_motion = motion::MotionSlot::new("dlc-details");
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
    }

    /// Move the cover-grid selection with the arrow keys.
    pub(super) fn move_dlc_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let query = self.dlc_page.search.read(cx).value().trim().to_lowercase();
        let ids: Vec<String> = self
            .dlc_page
            .entries
            .iter()
            .filter(|entry| self.dlc_page.matches_query(entry, &query))
            .map(|entry| entry.id.clone())
            .collect();
        if ids.is_empty() {
            self.select_dlc(None, cx);
            return;
        }
        let current = self
            .dlc_page
            .selected
            .as_ref()
            .and_then(|selected| ids.iter().position(|id| id == selected));
        let next = next_selection(current, delta, ids.len()).map(|index| ids[index].clone());
        self.select_dlc(next, cx);
    }

    /// Translate one description through the shared bilingual projection and
    /// its SQLite cache.
    pub(super) fn translate_dlc_description(&mut self, id: String, text: String, cx: &mut Context<Self>) {
        let data_root = self.data_root.clone();
        let source = text.clone();
        self.dlc_page.translation_loading = Some(id.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let settings = crate::settings::SettingsStore::new(data_root.clone()).load();
                    let cache = crate::settings::TranslationCache::open(&data_root)
                        .ok()
                        .flatten();
                    crate::settings::translate_bilingual(&settings, &text, cache.as_ref())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.dlc_page.translation_loading.as_deref() != Some(id.as_str()) {
                    return;
                }
                this.dlc_page.translation_loading = None;
                this.dlc_page.translations.insert(id, (source, result));
                cx.notify();
            });
        }).detach();
    }
}
