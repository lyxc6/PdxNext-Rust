//! DLC page actions.

use crate::ui::pages::*;
use crate::dlc::{self, catalog, ownership};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::ButtonVariant;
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
        if page.patch_busy {
            return;
        }
        if !changed && (page.loading || page.checking_account || page.saving) {
            return;
        }
        page.generation += 1;
        let generation = page.generation;
        page.game = active.clone();
        page.language = self.lang;
        page.error = None;
        page.account_verified = false;
        page.ownership_stale = false;
        page.ownership_offline = false;
        page.saving = false;
        if changed {
            page.patch_message = None;
            page.confirmed = None;
            page.confirmed_account = None;
        }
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
                    local_steam,
                )
            }).await;
            let (entries, patch, can_write, cache, local_steam) = local;
            let scan_ok = entries.is_ok();
            let requested_ids = entries
                .as_ref()
                .ok()
                .map(|(entries, _, _, _)| {
                    entries
                        .iter()
                        .filter_map(ownership::entry_app_id)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let local_account = local_steam.as_ref().map(|steam| steam.account).filter(|id| *id != 0);
            if !this.update(cx, |this, cx| {
                let page = &mut this.dlc_page;
                if page.generation != generation { return false; }
                page.loading = false;
                page.patch = Some(patch);
                page.can_write = can_write;
                if let Some(account) = local_account {
                    if page.confirmed_account.is_none_or(|confirmed| confirmed != account) {
                        page.confirmed = None;
                        page.confirmed_account = None;
                    }
                } else if page.confirmed_account.is_some_and(|account| {
                    crate::achievements::steamworks::active_account_id().is_some_and(|current| {
                        crate::achievements::steamworks::account_id_of(account) != current
                    })
                }) {
                    page.confirmed = None;
                    page.confirmed_account = None;
                }
                page.checking_account = scan_ok;
                page.account_verified = scan_ok && page.confirmed.is_some();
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
                        ownership::merge_owned(
                            &mut page.entries,
                            local_steam.as_ref(),
                            page.confirmed_account.zip(page.confirmed.as_ref()),
                        );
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

            if !requested_ids.is_empty() {
                let live_game = game.clone();
                let live_requested = requested_ids.clone();
                let (result, registry_account) = cx
                    .background_executor()
                    .spawn(async move {
                        (
                            ownership::live_query(&live_game, &live_requested),
                            crate::achievements::steamworks::active_account_id(),
                        )
                    })
                    .await;
                if !this.update(cx, |this, cx| {
                    let page = &mut this.dlc_page;
                    if page.generation != generation {
                        return false;
                    }
                    page.checking_account = false;
                    match result {
                        Ok(snapshot) => {
                            let account_matches =
                                ownership::account_matches(snapshot.account, registry_account);
                            let same_local_account = match local_account {
                                Some(account) => account == snapshot.account,
                                None => true,
                            };
                            if account_matches && same_local_account {
                                page.confirmed_account = Some(snapshot.account);
                                page.confirmed = Some(snapshot);
                                page.account_verified = true;
                                page.ownership_stale = false;
                                page.ownership_offline = false;
                            } else {
                                page.confirmed = None;
                                page.confirmed_account = None;
                                page.account_verified = false;
                                page.ownership_stale = true;
                            }
                        }
                        Err(ownership::CheckError::AccountChanged) => {
                            page.confirmed = None;
                            page.confirmed_account = None;
                            page.account_verified = false;
                            page.ownership_stale = true;
                        }
                        Err(error) => {
                            page.account_verified = page.confirmed.is_some();
                            page.ownership_stale = true;
                            page.ownership_offline = error.is_offline();
                        }
                    }
                    ownership::merge_owned(
                        &mut page.entries,
                        local_steam.as_ref(),
                        page.confirmed_account.zip(page.confirmed.as_ref()),
                    );
                    cx.notify();
                    true
                }).unwrap_or(false) { return; }
            } else {
                let _ = this.update(cx, |this, cx| {
                    this.dlc_page.checking_account = false;
                    cx.notify();
                });
            }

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

    /// Ask before writing to a game installation, and ask a second time when
    /// the original Steam API is not in the known-version table.
    pub(super) fn confirm_apply_patch(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(game) = self.active_game() else { return; };
        let Some(status) = self.dlc_page.patch.clone() else { return; };
        if self.dlc_page.patch_busy || !status.supported || !status.can_apply {
            return;
        }
        if status.state == crate::dlc::DlcPatchState::Patched {
            self.notify_toast(
                pick(self.lang, "补丁已应用。", "The patch is already applied."),
                Tone::Neutral,
                cx,
            );
            return;
        }
        let lang = self.lang;
        let unverified = status.state == crate::dlc::DlcPatchState::UnverifiedVersion;
        let weak = cx.weak_entity();
        let title = if unverified {
            pick(lang, "原版版本未验证", "Unverified original version")
        } else {
            pick(lang, "应用本地补丁", "Apply local patch")
        };
        let description = if unverified {
            pick(
                lang,
                "这个 Steam API 文件不在已知原版登记表中。继续前请确认它是该游戏的原始文件；应用后会备份当前 DLL 并写入代理加载器和配置。该功能只影响本地 DLC 授权读取，不提供 DLC 内容。",
                "This Steam API file is not in the known-version table. Confirm it is the game's original before continuing. PdxNext will back up the current DLL and write a proxy loader and config. This affects local DLC authorization only and does not provide DLC content.",
            )
        } else {
            pick(
                lang,
                "将备份当前游戏的 Steam API DLL 并写入兼容加载器和配置。不会下载或修改 DLC 内容，也不会触碰其他游戏文件。",
                "PdxNext will back up this game's Steam API DLL and write a compatible loader and config. It does not download or modify DLC content or touch other games.",
            )
        };
        let ok = if unverified {
            pick(lang, "我已确认，继续", "I confirmed, continue")
        } else {
            pick(lang, "应用补丁", "Apply patch")
        };
        window.open_alert_dialog(cx, move |alert, _, _| {
            let weak = weak.clone();
            let game = game.clone();
            alert
                .confirm()
                .title(title)
                .description(description)
                .ok_text(ok)
                .ok_variant(ButtonVariant::Danger)
                .cancel_text(pick(lang, "取消", "Cancel"))
                .on_ok(move |_, _, app| {
                    let game = game.clone();
                    let _ = weak.update(app, |this, cx| {
                        this.run_patch_action(game.clone(), true, cx)
                    });
                    true
                })
        });
    }

    pub(super) fn confirm_restore_patch(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(game) = self.active_game() else { return; };
        let Some(status) = self.dlc_page.patch.clone() else { return; };
        if self.dlc_page.patch_busy || !status.can_revert {
            return;
        }
        let lang = self.lang;
        let weak = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let weak = weak.clone();
            let game = game.clone();
            alert
                .confirm()
                .title(pick(lang, "移除本地补丁", "Remove local patch"))
                .description(pick(
                    lang,
                    "将还原游戏自己的 Steam API DLL，并且只删除由 PdxNext 生成的 cream_api.ini。不会修改 DLC 内容文件。",
                    "PdxNext will restore the game's own Steam API DLL and remove only the cream_api.ini generated by PdxNext. DLC content files stay untouched.",
                ))
                .ok_text(pick(lang, "移除补丁", "Remove patch"))
                .ok_variant(ButtonVariant::Danger)
                .cancel_text(pick(lang, "取消", "Cancel"))
                .on_ok(move |_, _, app| {
                    let game = game.clone();
                    let _ = weak.update(app, |this, cx| {
                        this.run_patch_action(game.clone(), false, cx)
                    });
                    true
                })
        });
    }

    fn run_patch_action(
        &mut self,
        game: GameInstallation,
        apply: bool,
        cx: &mut Context<Self>,
    ) {
        let page = &mut self.dlc_page;
        if page.patch_busy || page.game.as_ref() != Some(&game) {
            return;
        }
        if apply && !page.patch.as_ref().is_some_and(|status| status.supported && status.can_apply) {
            return;
        }
        if !apply && !page.patch.as_ref().is_some_and(|status| status.can_revert) {
            return;
        }
        page.patch_busy = true;
        page.error = None;
        page.patch_message = None;
        let generation = page.generation;
        let game_for_err = game.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if apply {
                        dlc::apply_patch_confirmed(&game)
                    } else {
                        dlc::restore_patch(&game)
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let page = &mut this.dlc_page;
                if page.generation != generation {
                    return;
                }
                page.patch_busy = false;
                match result {
                    Ok(status) => {
                        let message = if apply {
                            pick(this.lang, "本地补丁已应用。", "The local patch was applied.")
                        } else {
                            pick(this.lang, "已恢复原始 Steam API 文件。", "The original Steam API files were restored.")
                        };
                        page.patch = Some(status);
                        page.patch_message = Some((message.to_string(), Tone::Green));
                        this.notify_toast(message, Tone::Green, cx);
                    }
                    Err(error) => {
                        page.patch = Some(dlc::patch_status(&game_for_err));
                        page.patch_message = Some((error.to_string(), Tone::Red));
                        this.notify_toast(error.to_string(), Tone::Red, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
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
