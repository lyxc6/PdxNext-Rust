use std::path::PathBuf;
use gpui_kit::*;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::dialog::Dialog;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _};
use crate::contracts::*;
use crate::mod_studio;
use crate::ui::shared::pick;
use crate::ui::shell::AppView;
use crate::ui::theme;
use super::super::*;

#[derive(Clone, Copy)]
enum OwnershipFollowUp {
    Preview,
    RequestPublish,
    ConfirmPublish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StudioPublishPlatform {
    Steam,
    Paradox,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StudioPublishChoice {
    platform: StudioPublishPlatform,
    available: bool,
    reason: Option<&'static str>,
}

fn studio_publish_choices(
    game_id: &str,
    update_blocked: bool,
    lang: Lang,
) -> Vec<StudioPublishChoice> {
    let mut choices = Vec::new();
    if crate::steam::known_app_id(game_id).is_some() {
        choices.push(StudioPublishChoice {
            platform: StudioPublishPlatform::Steam,
            available: !update_blocked,
            reason: update_blocked.then(|| {
                pick(
                    lang,
                    "此工坊条目绑定到其他账号或游戏，不能更新。",
                    "This Workshop item belongs to another account or game and cannot be updated.",
                )
            }),
        });
    }
    if crate::paradox_mods::catalog_game_id(game_id).is_some() {
        choices.push(StudioPublishChoice {
            platform: StudioPublishPlatform::Paradox,
            available: true,
            reason: None,
        });
    }
    choices
}

pub(super) fn studio_publish_platform_available(game_id: &str, update_blocked: bool) -> bool {
    crate::steam::known_app_id(game_id)
        .is_some_and(|_| !update_blocked)
        || crate::paradox_mods::catalog_game_id(game_id).is_some()
}

impl AppView {
    pub(super) fn publish_studio_draft(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.studio_ui.studio_publishing || self.studio_ui.paradox_publishing {
            return;
        }
        let candidate = match self.studio_candidate(cx) {
            Ok(value) => value,
            Err(message) => {
                self.studio_fail(message, cx);
                return;
            }
        };
        let update_blocked = candidate
            .workshop_id
            .as_deref()
            .is_some_and(|id| !id.trim().is_empty())
            && matches!(
                self.studio_ui.studio_ownership,
                Some(mod_studio::WorkshopOwnership::OtherAccount)
                    | Some(mod_studio::WorkshopOwnership::OtherApp)
            );
        let choices = studio_publish_choices(&candidate.game_id, update_blocked, self.lang);
        if choices.is_empty() {
            self.studio_fail(
                pick(
                    self.lang,
                    "当前游戏没有受支持的发布平台。",
                    "No publishing platform is supported for this game.",
                ),
                cx,
            );
            return;
        }
        self.open_studio_publish_platform_dialog(choices, window, cx);
    }

    fn start_studio_publish_platform(
        &mut self,
        platform: StudioPublishPlatform,
        cx: &mut Context<Self>,
    ) {
        self.studio_ui.detail_tab = super::state::StudioDetailTab::Publish;
        match platform {
            StudioPublishPlatform::Steam => self.request_studio_publish(cx),
            StudioPublishPlatform::Paradox => self.request_paradox_publish(cx),
        }
    }

    fn open_studio_publish_platform_dialog(
        &mut self,
        choices: Vec<StudioPublishChoice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        let view = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog: Dialog, _window, _cx| {
            let rows = choices.iter().map(|choice| {
                let label = match choice.platform {
                    StudioPublishPlatform::Steam => {
                        pick(lang, "Steam 创意工坊", "Steam Workshop")
                    }
                    StudioPublishPlatform::Paradox => "Paradox Mods",
                };
                let description = choice.reason.unwrap_or(match choice.platform {
                    StudioPublishPlatform::Steam => pick(
                        lang,
                        "预览并确认后上传到 Steam 创意工坊。",
                        "Preview and confirm before uploading to the Steam Workshop.",
                    ),
                    StudioPublishPlatform::Paradox => pick(
                        lang,
                        "预览并确认后发布或更新到 Paradox Mods。",
                        "Preview and confirm before publishing or updating on Paradox Mods.",
                    ),
                });
                let available = choice.available;
                let view_pick = view.clone();
                let platform = choice.platform;
                let button = crate::ui::shared::kit_button(
                    format!("studio-publish-platform-{:?}", platform),
                    crate::ui::shared::ButtonKind::Primary,
                )
                .disabled(!available)
                .tab_stop(true)
                .label(pick(lang, "继续", "Continue"));
                let button = button.on_click(move |_, window, cx| {
                    if !available {
                        return;
                    }
                    window.close_dialog(cx);
                    let _ = view_pick.update(cx, |this, cx| {
                        this.start_studio_publish_platform(platform, cx);
                    });
                });
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_md()
                    .border_1()
                    .border_color(_cx.theme().border)
                    .px_3()
                    .py_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().font_semibold().child(label))
                            .child(
                                div()
                                    .text_size(px(theme::typography().helper()))
                                    .text_color(_cx.theme().muted_foreground)
                                    .child(description),
                            ),
                    )
                    .child(button)
            });
            dialog
                .w(px(520.0))
                .title(pick(lang, "选择发布平台", "Choose a publishing platform"))
                .overlay(true)
                .overlay_closable(true)
                .child(div().w_full().flex().flex_col().gap_2().children(rows))
        });
    }

    pub(super) fn preview_studio_draft(&mut self, cx: &mut Context<Self>) {
        let candidate = match self.studio_candidate(cx) {
            Ok(value) => value,
            Err(message) => {
                self.studio_fail(message, cx);
                return;
            }
        };
        if candidate.workshop_id.as_deref().is_some_and(|id| !id.trim().is_empty()) {
            let verified = matches!(self.studio_ui.studio_ownership, Some(mod_studio::WorkshopOwnership::Owned));
            if !verified {
                self.confirm_studio_ownership_for_update(
                    candidate.clone(),
                    cx,
                    OwnershipFollowUp::Preview,
                );
                return;
            }
        }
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
        if candidate
            .workshop_id
            .as_deref()
            .is_some_and(|id| !id.trim().is_empty())
            && !matches!(
                self.studio_ui.studio_ownership,
                Some(mod_studio::WorkshopOwnership::Owned)
            )
        {
            self.confirm_studio_ownership_for_update(
                candidate,
                cx,
                OwnershipFollowUp::RequestPublish,
            );
            return;
        }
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
        if candidate.workshop_id.as_deref().is_some_and(|id| !id.trim().is_empty())
            && !matches!(self.studio_ui.studio_ownership, Some(mod_studio::WorkshopOwnership::Owned))
        {
            self.confirm_studio_ownership_for_update(
                candidate,
                cx,
                OwnershipFollowUp::ConfirmPublish,
            );
            return;
        }
        let saved = match mod_studio::save_draft(&game, &candidate) {
            Ok(saved) => saved,
            Err(error) => {
                self.studio_fail(error.to_string(), cx);
                return;
            }
        };
        self.studio_ui.studio_publish_pending = false;
        self.studio_ui.studio_publishing = true;
        let worker_game = game.clone();
        let notification_game = game.clone();
        let store_root = self.data_root.clone();
        self.studio_ui.studio_publish_task = Some(cx.spawn(async move |view, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    let store = crate::app_data::shared_store(&store_root)
                        .map_err(|error| AppError::new(ErrorKind::Io, error.to_string()))?;
                    super::workflow::run_real_publish(store, worker_game, &saved)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.studio_ui.studio_publishing = false;
                match result {
                    Ok(workflow) => {
                        this.studio_ui.studio_published_id = Some(workflow.workshop_id.clone());
                        this.reload_studio_drafts_for(&notification_game);
                        let mut message = format!(
                            "{} {}",
                            pick(
                                this.lang,
                                "已上传到 Steam 工坊：",
                                "Uploaded to the Steam Workshop:"
                            ),
                            workflow.workshop_id
                        );
                        match workflow.bound {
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
        let saved = match mod_studio::save_draft(&game, &candidate) {
            Ok(saved) => saved,
            Err(error) => {
                self.studio_fail(error.to_string(), cx);
                return;
            }
        };
        let lang = self.lang;
        let owner_game = game.clone();
        let folder = saved.folder_name.clone();
        let id = workshop_id.clone();
        self.studio_ui.studio_ownership_checking = true;
        self.studio_ui.studio_ownership = None;
        self.studio_ui.studio_ownership_task = Some(cx.spawn_in(window, async move |view, cx| {
            let owner_game_id = owner_game.id.clone();
            let workshop_id_for_check = id.clone();
            let check = cx
                .background_executor()
                .spawn(async move {
                    mod_studio::verify_workshop_ownership(&owner_game_id, &workshop_id_for_check)
                })
                .await;
            let result = match check {
                Ok((ownership, _item)) if ownership == mod_studio::WorkshopOwnership::Owned => {
                    mod_studio::bind_workshop_id(&owner_game, &folder, &id)
                        .map(|bound| (ownership, bound))
                        .map_err(|error| (ownership, error))
                }
                Ok((ownership, _item)) => Err((
                    ownership,
                    AppError::new(
                        ErrorKind::Permission,
                        match ownership {
                            mod_studio::WorkshopOwnership::OtherAccount => {
                                "该工坊条目属于其他 Steam 账号，未绑定。".to_string()
                            }
                            mod_studio::WorkshopOwnership::OtherApp => {
                                "该工坊条目属于其他游戏，未绑定。".to_string()
                            }
                            _ => "无法核验该工坊条目的归属，未绑定。".to_string(),
                        },
                    ),
                )),
                Err(error) => Err((mod_studio::WorkshopOwnership::Unverified, error)),
            };
            let _ = cx.update(|_window, app| {
                let _ = view.update(app, |this, cx| {
                    this.studio_ui.studio_ownership_checking = false;
                    this.studio_ui.studio_ownership_task = None;
                    match result {
                        Ok((ownership, bound)) => {
                            this.studio_ui.studio_ownership = Some(ownership);
                            this.studio_ui.studio_published_id = bound.workshop_id.clone();
                            if let Some(game) = this.active_game() {
                                this.reload_studio_drafts_for(&game);
                            }
                            this.studio_ui.studio_published_id = bound.workshop_id.clone();
                            this.notify_toast(
                                pick(lang, "工坊归属已核验并绑定：", "Workshop ownership verified and bound:"),
                                Tone::Green,
                                cx,
                            );
                        }
                        Err((ownership, error)) => {
                            this.studio_ui.studio_ownership = Some(ownership);
                            this.studio_fail(error.to_string(), cx);
                        }
                    }
                    cx.notify();
                });
            });
        }));
        cx.notify();
    }

    pub(super) fn refresh_studio_recovery(&mut self, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        let data_root = self.data_root.clone();
        let game_id = game.id.clone();
        self.studio_ui.studio_recovery_busy = true;
        self.studio_ui.studio_recovery_error = None;
        self.studio_ui.studio_recovery_task = Some(cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let store = crate::app_data::shared_store(&data_root)
                        .map_err(|error| AppError::new(ErrorKind::Io, error.to_string()))?;
                    let own_items = mod_studio::refresh_own_items(&store, None)?;
                    let recoveries = mod_studio::project_recoveries(&store, &game_id, "local")?;
                    let missing = mod_studio::detect_missing(&store)?;
                    Ok::<_, AppError>((recoveries, missing, own_items))
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.studio_ui.studio_recovery_busy = false;
                this.studio_ui.studio_recovery_task = None;
                match result {
                    Ok((recoveries, missing, own_items)) => {
                        this.studio_ui.studio_recoveries = recoveries;
                        this.studio_ui.studio_missing_snapshots = missing;
                        this.studio_ui.studio_own_items = own_items;
                        this.studio_ui.studio_recovery_error = None;
                        if let Some(target) = this.studio_ui.studio_restore_select_target.take() {
                            if let Some(folder) = this
                                .studio_ui
                                .studio_drafts
                                .iter()
                                .find(|draft| draft.path == target)
                                .map(|draft| draft.folder_name.clone())
                            {
                                this.studio_ui.studio_selected = Some(folder);
                            }
                        }
                    }
                    Err(error) => {
                        this.studio_ui.studio_recovery_error = Some(error.to_string());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn confirm_studio_restore(&mut self, project_id: String, cx: &mut Context<Self>) {
        self.studio_ui.studio_restore_pending = Some(project_id);
        cx.notify();
    }

    pub(super) fn cancel_studio_restore(&mut self, cx: &mut Context<Self>) {
        self.studio_ui.studio_restore_pending = None;
        cx.notify();
    }

    pub(super) fn restore_studio_snapshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project_id) = self.studio_ui.studio_restore_pending.clone() else {
            return;
        };
        let Some(game) = self.active_game() else {
            return;
        };
        let data_root = self.data_root.clone();
        self.studio_ui.studio_restore_pending = None;
        self.studio_ui.studio_restore_can_retry = false;
        self.studio_ui.studio_restore_task_state = Some("running".to_string());
        self.studio_ui.studio_recovery_error = None;
        self.studio_ui.studio_restore_last_project = Some(project_id.clone());
        self.studio_ui.studio_recovery_busy = true;
        self.studio_ui.studio_recovery_task = Some(cx.spawn_in(window, async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let store = crate::app_data::shared_store(&data_root)
                        .map_err(|error| AppError::new(ErrorKind::Io, error.to_string()))?;
                    let mut service =
                        super::workflow::RealStudioService::new(store, game.clone());
                    super::workflow::restore_from_confirmation(
                        &mut service,
                        &game.id,
                        &project_id,
                        "local",
                    )
                })
                .await;
            let _ = view.update_in(cx, |this, window, cx| {
                this.studio_ui.studio_recovery_busy = false;
                this.studio_ui.studio_recovery_task = None;
                match result {
                    Ok(done) => {
                        this.studio_ui.studio_recovery_error = None;
                        this.studio_ui.studio_restore_task_state = Some(done.state.clone());
                        let workshop_id = done.workshop_id.clone();
                        if let Some(workshop_id) = workshop_id {
                            this.studio_ui.studio_published_id = Some(workshop_id);
                        }
                        let bindings = super::workflow::restored_workshop_bindings(
                            &this.studio_ui.studio_drafts,
                            &done.target,
                            done.workshop_id.as_deref(),
                        );
                        if let Some(game) = this.active_game() {
                            this.reload_studio_drafts_for(&game);
                            for (folder, workshop_id) in &bindings {
                                if let Err(error) =
                                    mod_studio::bind_workshop_id(&game, folder, workshop_id)
                                {
                                    this.studio_fail(error.to_string(), cx);
                                    break;
                                }
                            }
                            if !bindings.is_empty() {
                                this.reload_studio_drafts_for(&game);
                            }
                        }
                        if let Some(folder) = super::workflow::selected_folder_for_restore(
                            &this.studio_ui.studio_drafts,
                            &done.target,
                        ) {
                            this.select_studio_draft_by_folder(&folder, window, cx);
                        }
                        this.studio_ui.studio_restore_select_target = None;
                        this.studio_ui.studio_recovery_loaded = true;
                        this.refresh_studio_recovery(cx);
                        this.notify_toast(
                            if done.state == "done" {
                                "快照已恢复并校验。"
                            } else {
                                "恢复任务已排队，请重试或稍后检查。"
                            },
                            if done.state == "done" { Tone::Green } else { Tone::Accent },
                            cx,
                        );
                    }
                    Err(error) => {
                        this.studio_ui.studio_recovery_error = Some(error.to_string());
                        this.studio_ui.studio_restore_can_retry = true;
                        this.notify_toast(error.to_string(), Tone::Red, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn confirm_studio_ownership_for_update(
        &mut self,
        candidate: ModDraft,
        cx: &mut Context<Self>,
        follow_up: OwnershipFollowUp,
    ) {
        let Some(workshop_id) = candidate.workshop_id.clone() else {
            match follow_up {
                OwnershipFollowUp::Preview | OwnershipFollowUp::RequestPublish => {
                    self.request_studio_publish(cx)
                }
                OwnershipFollowUp::ConfirmPublish => self.confirm_studio_publish(cx),
            }
            return;
        };
        let game_id = candidate.game_id.clone();
        self.studio_ui.studio_ownership_checking = true;
        let task = cx.spawn(async move |view, cx| {
            let check = cx
                .background_executor()
                .spawn(async move {
                    mod_studio::verify_workshop_ownership(&game_id, &workshop_id)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.studio_ui.studio_ownership_checking = false;
                this.studio_ui.studio_ownership_task = None;
                match check {
                    Ok((ownership, _)) => {
                        this.studio_ui.studio_ownership = Some(ownership);
                        if ownership.allows_update() {
                            this.studio_ui.studio_error = None;
                            match follow_up {
                                OwnershipFollowUp::Preview
                                | OwnershipFollowUp::RequestPublish => {
                                    this.request_studio_publish(cx)
                                }
                                OwnershipFollowUp::ConfirmPublish => this.confirm_studio_publish(cx),
                            }
                        } else {
                            this.studio_fail(
                                match follow_up {
                                    OwnershipFollowUp::Preview
                                    | OwnershipFollowUp::RequestPublish => pick(
                                        this.lang,
                                        "更新前必须核验已有工坊条目归属。",
                                        "Verify the existing Workshop item ownership before updating.",
                                    ),
                                    OwnershipFollowUp::ConfirmPublish => pick(
                                        this.lang,
                                        "更新前必须确认该条目归当前账号和当前游戏所有。",
                                        "Confirm ownership by the current account and game before updating.",
                                    ),
                                },
                                cx,
                            );
                        }
                    }
                    Err(_error) => {
                        this.studio_ui.studio_ownership = Some(mod_studio::WorkshopOwnership::Unverified);
                        this.studio_fail(
                            match follow_up {
                                OwnershipFollowUp::Preview
                                | OwnershipFollowUp::RequestPublish => pick(
                                    this.lang,
                                    "更新前必须核验已有工坊条目归属。",
                                    "Verify the existing Workshop item ownership before updating.",
                                ),
                                OwnershipFollowUp::ConfirmPublish => pick(
                                    this.lang,
                                    "更新前必须确认该条目归当前账号和当前游戏所有。",
                                    "Confirm ownership by the current account and game before updating.",
                                ),
                            },
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        });
        self.studio_ui.studio_ownership_task = Some(task);
        cx.notify();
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

pub(super) fn open_external_target(target: &str) -> std::io::Result<()> {
    if target.starts_with("https://")
        || target.starts_with("http://")
        || target.starts_with("steam://")
    {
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
