use std::path::PathBuf;
use gpui_kit::*;
use crate::contracts::*;
use crate::mod_studio;
use crate::ui::shell::AppView;
use super::super::*;

impl AppView {
    pub(super) fn preview_studio_draft(&mut self, cx: &mut Context<Self>) {
        let candidate = match self.studio_candidate(cx) {
            Ok(value) => value,
            Err(message) => {
                self.studio_fail(message, cx);
                return;
            }
        };
        match mod_studio::preview_publish(&candidate) {
            Ok(preview) => {
                self.studio_ui.studio_preview = Some(preview);
                self.studio_ui.studio_error = None;
                cx.notify();
            }
            Err(error) => self.studio_fail(error.to_string(), cx),
        }
    }

    pub(super) fn package_studio_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        let candidate = match self.studio_candidate(cx) {
            Ok(value) => value,
            Err(message) => {
                self.studio_fail(message, cx);
                return;
            }
        };
        let result = (|| -> AppResult<(ModDraft, PathBuf)> {
            let saved = mod_studio::save_draft(&game, &candidate)?;
            let export_dir = self.data_root.join("exports");
            std::fs::create_dir_all(&export_dir).map_err(|error| {
                AppError::new(
                    ErrorKind::Io,
                    format!("create export directory {}: {error}", export_dir.display()),
                )
            })?;
            let output = export_dir.join(format!("{}.zip", saved.folder_name));
            let path = mod_studio::package_draft(&saved, &output)?;
            Ok((saved, path))
        })();
        match result {
            Ok((saved, path)) => {
                self.reload_studio_drafts_for(&game);
                self.select_studio_draft_by_folder(&saved.folder_name, window, cx);
                self.studio_ui.studio_package_path = Some(path.clone());
                self.studio_ok(
                    format!(
                        "{} {}",
                        pick(self.lang, "本地 ZIP 已导出：", "Local ZIP exported:"),
                        path.display()
                    ),
                    cx,
                );
            }
            Err(error) => self.studio_fail(error.to_string(), cx),
        }
    }

    /// Stage the upload: validate the payload and wait for the confirmation.
    ///
    /// The upload changes the signed-in Steam account, so it never starts
    /// from a single click.
    pub(super) fn request_studio_publish(&mut self, cx: &mut Context<Self>) {
        if self.studio_ui.studio_publishing {
            return;
        }
        // The handle of a finished upload is released here so the next
        // attempt starts from a clean state.
        let _finished = self.studio_ui.studio_publish_task.take();
        let candidate = match self.studio_candidate(cx) {
            Ok(value) => value,
            Err(message) => {
                self.studio_fail(message, cx);
                return;
            }
        };
        match mod_studio::preview_publish(&candidate) {
            Ok(preview) => {
                if !preview.can_publish {
                    let detail = preview
                        .warnings
                        .iter()
                        .filter(|warning| !warning.is_empty())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("；");
                    self.studio_fail(
                        format!(
                            "{} {}",
                            pick(
                                self.lang,
                                "上传前检查未通过：",
                                "The upload preflight failed:"
                            ),
                            detail
                        ),
                        cx,
                    );
                    return;
                }
                self.studio_ui.studio_preview = Some(preview);
                self.studio_ui.studio_publish_pending = true;
                self.studio_ui.studio_error = None;
                cx.notify();
            }
            Err(error) => self.studio_fail(error.to_string(), cx),
        }
    }

    pub(super) fn cancel_studio_publish(&mut self, cx: &mut Context<Self>) {
        self.studio_ui.studio_publish_pending = false;
        cx.notify();
    }

    /// Upload the staged draft to Steam and bind the returned Workshop id.
    pub(super) fn confirm_studio_publish(&mut self, cx: &mut Context<Self>) {
        if self.studio_ui.studio_publishing {
            return;
        }
        let Some(game) = self.active_game() else {
            return;
        };
        let candidate = match self.studio_candidate(cx) {
            Ok(value) => value,
            Err(message) => {
                self.studio_fail(message, cx);
                return;
            }
        };
        let saved = match mod_studio::save_draft(&game, &candidate) {
            Ok(saved) => saved,
            Err(error) => {
                self.studio_fail(error.to_string(), cx);
                return;
            }
        };
        self.studio_ui.studio_publish_pending = false;
        self.studio_ui.studio_publishing = true;
        let folder_name = saved.folder_name.clone();
        let worker_game = game.clone();
        let snapshot_root = self.data_root.join("mod-studio-snapshots");
        self.studio_ui.studio_publish_task = Some(cx.spawn(async move |view, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    // Keep the exact pre-upload tree. If this fails, nothing is
                    // sent to Steam.
                    mod_studio::snapshot_draft(&saved, &snapshot_root)?;
                    let outcome = mod_studio::publish_draft_to_steam(&saved)?;
                    let workshop_id = outcome.published_file_id.to_string();
                    // A failed local bind must not hide the fact that Steam
                    // already accepted the upload: report both separately.
                    let bound =
                        mod_studio::bind_workshop_id(&worker_game, &folder_name, &workshop_id);
                    Ok::<_, AppError>((outcome, bound))
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.studio_ui.studio_publishing = false;
                match result {
                    Ok((outcome, bound)) => {
                        this.studio_ui.studio_published_id =
                            Some(outcome.published_file_id.to_string());
                        this.reload_studio_drafts_for(&game);
                        let mut message = format!(
                            "{} {}",
                            pick(
                                this.lang,
                                "已上传到 Steam 工坊：",
                                "Uploaded to the Steam Workshop:"
                            ),
                            outcome.published_file_id
                        );
                        if !outcome.warnings.is_empty() {
                            message.push_str(&format!("（{}）", outcome.warnings.join("；")));
                        }
                        match bound {
                            Ok(_) => this.studio_ok(message, cx),
                            Err(error) => {
                                message.push_str(&format!(
                                    "（{} {}）",
                                    pick(
                                        this.lang,
                                        "已上传，但本地工坊 ID 绑定失败：",
                                        "Uploaded, but binding the local Workshop ID failed: "
                                    ),
                                    error
                                ));
                                this.studio_fail(message, cx);
                            }
                        }
                    }
                    Err(error) => this.studio_fail(error.to_string(), cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn bind_studio_workshop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        let workshop_id = self
            .studio_ui
            .workshop_id_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let candidate = match self.studio_candidate(cx) {
            Ok(value) => value,
            Err(message) => {
                self.studio_fail(message, cx);
                return;
            }
        };
        let result = mod_studio::save_draft(&game, &candidate).and_then(|saved| {
            mod_studio::bind_workshop_id(&game, &saved.folder_name, &workshop_id)
        });
        match result {
            Ok(bound) => {
                self.reload_studio_drafts_for(&game);
                self.select_studio_draft_by_folder(&bound.folder_name, window, cx);
                self.studio_ok(
                    format!(
                        "{} {}",
                        pick(self.lang, "已绑定本地工坊 ID：", "Bound local Workshop ID:"),
                        workshop_id
                    ),
                    cx,
                );
            }
            Err(error) => self.studio_fail(error.to_string(), cx),
        }
    }

    pub(super) fn open_studio_directory(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.studio_ui.studio_selected.as_deref() else {
            self.studio_fail(
                pick(self.lang, "请先选择草稿。", "Select a draft first."),
                cx,
            );
            return;
        };
        let Some(draft) = self
            .studio_ui
            .studio_drafts
            .iter()
            .find(|draft| draft.folder_name == folder)
        else {
            return;
        };
        let target = draft.path.to_string_lossy().to_string();
        match open_external_target(&target) {
            Ok(()) => {}
            Err(error) => self.studio_fail(error.to_string(), cx),
        }
    }
}

fn open_external_target(target: &str) -> std::io::Result<()> {
    if target.starts_with("https://") || target.starts_with("http://") {
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", target])
            .spawn()
            .map(|_| ())
    } else {
        std::process::Command::new("explorer.exe")
            .arg(target)
            .spawn()
            .map(|_| ())
    }
}
