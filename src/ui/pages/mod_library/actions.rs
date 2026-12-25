//! Mod library actions: directory/Workshop opens and path repair.

use gpui_kit::*;

use crate::contracts::*;
use crate::ui::shared::*;
use crate::ui::shell::AppView;

use super::super::shared_page::*;
use super::helpers::*;

impl AppView {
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
                            this.mod_inventory_changed();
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
