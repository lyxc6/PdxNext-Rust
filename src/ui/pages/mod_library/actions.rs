//! Mod library actions: batch toggles, directory/workshop opens and path repair.

//! Mod library actions and helper functions.


use gpui_kit::*;

use crate::contracts::*;
use crate::game;
use crate::model::{GameError, ModId};

use crate::ui::data;
use crate::ui::shared::*;
use crate::ui::shell::{AppView, LoadState};

use super::super::shared_page::*;
use super::helpers::*;


impl AppView {

    pub(crate) fn set_checked_mods_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        if self.config_read_only() {
            self.action_error = Some(
                pick(
                    self.lang,
                    "当前加载配置缺失，工作区为只读；未写入任何文件。",
                    "The load configuration is missing; this workspace is read-only and nothing was written.",
                )
                .to_string(),
            );
            self.notify_toast(
                pick(
                    self.lang,
                    "只读模式，无法修改",
                    "Read-only; change not applied",
                ),
                Tone::Red,
                cx,
            );
            return;
        }
        let updates: Vec<(String, bool)> = self
            .checked_mods
            .iter()
            .filter_map(|id| {
                self.mods
                    .iter()
                    .find(|entry| entry.id == *id && entry.enabled != enabled)
                    .map(|entry| (entry.id.clone(), enabled))
            })
            .collect();
        if updates.is_empty() {
            self.notify_toast(
                pick(
                    self.lang,
                    "所选 Mod 已是目标状态",
                    "Selected mods already have that state",
                ),
                Tone::Neutral,
                cx,
            );
            return;
        }
        let Some(game) = self.active_game() else {
            return;
        };
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;
        self.saving = true;
        self.action_error = None;
        if let Some(options) = self.effective.clone() {
            let user_dir = options.user_dir.clone();
            let changes = updates.clone();
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let mut snapshot = game::load(&user_dir)?;
                        for (id, target) in changes {
                            snapshot = game::set_enabled(
                                &user_dir,
                                &ModId::new(&id),
                                target,
                                snapshot.revision,
                            )?;
                        }
                        Ok::<_, GameError>(snapshot)
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.epoch != epoch {
                        return;
                    }
                    this.saving = false;
                    match result {
                        Ok(snapshot) => {
                            this.mods =
                                snapshot.rows.iter().map(data::mod_entry_from_row).collect();
                            this.snapshot = Some(snapshot);
                            this.loaded_once = true;
                            this.load_state = LoadState::Ready;
                            this.action_error = None;
                            this.checked_mods.clear();
                            this.notify_toast(
                                pick(this.lang, "所选 Mod 状态已更新", "Selected mods updated"),
                                if enabled { Tone::Green } else { Tone::Neutral },
                                cx,
                            );
                        }
                        Err(error) => {
                            this.action_error = Some(error.to_string());
                            this.notify_toast(error.to_string(), Tone::Red, cx);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        let mut mods_updated = self.mods.clone();
        for row in &mut mods_updated {
            if updates.iter().any(|(id, _)| id == &row.id) {
                row.enabled = enabled;
                row.in_playset = enabled;
            }
        }
        let playset = data::current_playset(&game.id, &mods_updated);
        let expected_revision = self.product_revision.clone();
        let data_root = self.data_root.clone();
        let changes = updates.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let path = crate::games::loadfile::load_file_path(&game);
                    if let Some(expected) = expected_revision {
                        let current =
                            crate::games::loadfile::file_revision(&path).map_err(|error| {
                                AppError::new(ErrorKind::Conflict, error.to_string())
                            })?;
                        if current != expected {
                            return Err(AppError::new(
                                ErrorKind::Conflict,
                                "配置已被其他程序修改，请重新加载".to_string(),
                            ));
                        }
                    }
                    let service = crate::playsets::PlaySetService::new(data_root);
                    let previous_active = service.get_active_for_game(&game.id)?;
                    let playset = if let Some(active) = previous_active.as_ref() {
                        service
                            .reconcile_active_mods(&game.id, &changes)?
                            .unwrap_or_else(|| active.clone())
                    } else {
                        playset
                    };
                    let report = match crate::games::loadfile::apply_playset_with_report(
                        &game,
                        &playset,
                        &mods_updated,
                    ) {
                        Ok(report) => report,
                        Err(error) => {
                            if let Some(previous) = previous_active.as_ref() {
                                let _ = service.restore_active_set(previous);
                            }
                            return Err(error);
                        }
                    };
                    let mut mods = crate::mods::scan_mods(&game, &[])?;
                    let _ = service.annotate_mods(&game.id, &mut mods);
                    let doc = crate::games::loadfile::read_load_file(&path)?;
                    Ok::<_, AppError>((mods, doc, report))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                this.saving = false;
                match result {
                    Ok((mods, doc, report)) => {
                        this.mods = mods;
                        this.product_read_only = !doc.exists;
                        this.product_revision = doc.revision;
                        this.product_warnings = report.warnings;
                        this.snapshot = None;
                        this.loaded_once = true;
                        this.load_state = LoadState::Ready;
                        this.action_error = None;
                        this.checked_mods.clear();
                        this.refresh_playsets(cx);
                        this.notify_toast(
                            pick(this.lang, "所选 Mod 状态已写入", "Selected mods written"),
                            if enabled { Tone::Green } else { Tone::Neutral },
                            cx,
                        );
                    }
                    Err(error) => {
                        this.action_error = Some(error.to_string());
                        this.notify_toast(error.to_string(), Tone::Red, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn add_mod_to_target_playset(&mut self, mod_id: String, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            self.notify_toast(
                pick(self.lang, "当前没有活动游戏", "No active game"),
                Tone::Gold,
                cx,
            );
            return;
        };
        if !game.capabilities.playsets {
            self.notify_toast(
                pick(
                    self.lang,
                    "当前游戏仅支持启动，不提供播放集",
                    "This game is launch-only and has no playsets",
                ),
                Tone::Gold,
                cx,
            );
            return;
        }
        let service = crate::playsets::PlaySetService::new(&self.data_root);
        let result = (|| -> AppResult<(String, bool)> {
            let sets = service.list_for_game(&game.id)?;
            let target = match sets.iter().find(|set| set.active).or_else(|| sets.first()) {
                Some(set) => set.clone(),
                None => {
                    service.create(&game.id, pick(self.lang, "默认播放集", "Default playset"))?
                }
            };
            service.add_mod(&target.id, &mod_id)?;
            if target.active {
                service.sync_active(&game, &self.mods)?;
            }
            Ok((target.name, target.active))
        })();
        match result {
            Ok((name, active)) => {
                let _ = self.reload_playsets_sync();
                if active {
                    self.start_load_active(cx);
                }
                let message = if active {
                    format!("已加入「{}」，并同步写入当前加载配置", ellipsize(&name, 24))
                } else {
                    format!("已加入「{}」；可在播放集中激活", ellipsize(&name, 24))
                };
                self.notify_toast(message, Tone::Green, cx);
            }
            Err(error) => self.notify_toast(error.to_string(), Tone::Red, cx),
        }
    }

    pub(crate) fn open_mod_directory(&mut self, entry: &ModEntry, cx: &mut Context<Self>) {
        let Some(directory) = mod_working_directory(entry) else {
            self.notify_toast(
                pick(
                    self.lang,
                    "本地目录不存在",
                    "Local directory is unavailable",
                ),
                Tone::Gold,
                cx,
            );
            return;
        };
        match open_external_target(&directory.display().to_string()) {
            Ok(()) => self.notify_toast(
                pick(self.lang, "已在资源管理器中打开", "Opened in File Explorer"),
                Tone::Neutral,
                cx,
            ),
            Err(error) => self.notify_toast(
                format!(
                    "{}: {error}",
                    pick(self.lang, "无法打开目录", "Could not open directory")
                ),
                Tone::Red,
                cx,
            ),
        }
    }

    pub(crate) fn open_mod_workshop(
        &mut self,
        entry: &ModEntry,
        game: &GameInstallation,
        cx: &mut Context<Self>,
    ) {
        let url = mod_workshop_url(entry, game);
        let Some(url) = url else {
            self.notify_toast(
                pick(
                    self.lang,
                    "此条目没有可用的工坊地址",
                    "No Workshop address is available for this item",
                ),
                Tone::Gold,
                cx,
            );
            return;
        };
        match open_external_target(&url) {
            Ok(()) => self.notify_toast(
                pick(self.lang, "已打开工坊页面", "Opened Workshop page"),
                Tone::Neutral,
                cx,
            ),
            Err(error) => self.notify_toast(
                format!(
                    "{}: {error}",
                    pick(self.lang, "无法打开工坊", "Could not open Workshop")
                ),
                Tone::Red,
                cx,
            ),
        }
    }


    /// Repair the selected Mod's descriptor path.
    ///
    /// The probe reads registry hives and VDF files, so it must never run on the
    /// render path; it runs on the background executor and only the result is
    /// applied on the main thread.
    pub(crate) fn repair_selected_mod_path(&mut self, cx: &mut Context<Self>) {
        let lang = self.lang;
        let Some(game) = self.active_game() else {
            return;
        };
        let Some(entry) = self.selected_mod().cloned() else {
            return;
        };
        if self.saving {
            return;
        }
        self.saving = true;
        self.action_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                        let repairs = crate::mods::repair::repair_mod_paths(
                            &game,
                            std::slice::from_ref(&entry),
                        );
                        if repairs.is_empty() {
                            return ModPathRepairOutcome::NoCandidate;
                        }
                        let mut rows = vec![entry];
                        match crate::mods::repair::apply_path_repairs(&game, &mut rows, &repairs) {
                            Ok(applied) if applied > 0 => {
                                let mut updated = rows.remove(0);
                                if !updated
                                    .thumbnail_path
                                    .as_ref()
                                    .is_some_and(|path| path.is_file())
                                {
                                    updated.thumbnail_path =
                                        mod_local_thumbnail(updated.path.as_deref());
                                }
                                ModPathRepairOutcome::Applied {
                                    applied,
                                    updated: Box::new(updated),
                                }
                            }
                            Ok(_) => ModPathRepairOutcome::NotWritable,
                            Err(error) => ModPathRepairOutcome::Failed(error.to_string()),
                        }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match outcome {
                    ModPathRepairOutcome::NoCandidate => {
                        this.action_error = Some(
                            pick(
                                lang,
                                "未找到可用的 Mod 内容目录，描述符未修改。",
                                "No usable mod content folder was found; the descriptor was not changed.",
                            )
                            .to_string(),
                        );
                    }
                    ModPathRepairOutcome::Applied { applied, updated } => {
                        if let Some(row) =
                            this.mods.iter_mut().find(|row| row.id == updated.id)
                        {
                            *row = (*updated).clone();
                        }
                        this.action_error = None;
                        this.notify_toast(
                            format!(
                                "{} {applied} {}",
                                pick(lang, "已修复", "Repaired"),
                                pick(
                                    lang,
                                    "个 Mod 路径，内容未移动。",
                                    "mod paths; content was not moved."
                                )
                            ),
                            Tone::Green,
                            cx,
                        );
                    }
                    ModPathRepairOutcome::NotWritable => {
                        this.action_error = Some(
                            pick(
                                lang,
                                "候选目录不可写或已变化，未完成路径修复。",
                                "The candidate folder is no longer writable or has changed; repair was not applied.",
                            )
                            .to_string(),
                        );
                    }
                    ModPathRepairOutcome::Failed(error) => {
                        this.action_error = Some(format!(
                            "{} {error}",
                            pick(lang, "路径修复失败，", "Path repair failed:")
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

}
