use gpui_kit::*;

use crate::contracts::*;
use crate::mod_studio;
use crate::mod_studio::paradox_publish::{self, ParadoxDependency, ParadoxPublishProgress};
use crate::ui::shell::AppView;
use crate::ui::shared::{pick, Lang};
use crate::paradox_mods::catalog_game_id;

impl AppView {
    pub(super) fn add_paradox_mod_dependency(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self
            .studio_ui
            .dependency_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        match ParadoxDependency::mod_id(value) {
            Ok(dependency) => {
                if self
                    .studio_ui
                    .paradox_settings
                    .dependencies
                    .iter()
                    .any(|item| item.id == dependency.id && item.kind == dependency.kind)
                {
                    self.studio_fail(pick(self.lang, "该依赖已添加。", "That dependency is already listed."), cx);
                    return;
                }
                if self.studio_ui.paradox_settings.dependencies.len() >= paradox_publish::MAX_DEPENDENCIES {
                    self.studio_fail(pick(self.lang, "依赖数量已达上限。", "The dependency limit was reached."), cx);
                    return;
                }
                self.studio_ui.paradox_settings.dependencies.push(dependency);
                self.studio_ui.dependency_input.update(cx, |state, cx| {
                    state.set_value("", window, cx);
                });
                self.studio_ui.studio_dirty = true;
                self.invalidate_studio_preview(cx);
            }
            Err(error) => self.studio_fail(error.to_string(), cx),
        }
    }

    pub(super) fn add_paradox_dlc_dependency(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self
            .studio_ui
            .dlc_dependency_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        match ParadoxDependency::dlc(value) {
            Ok(dependency) => {
                self.studio_ui.paradox_settings.dependencies.push(dependency);
                self.studio_ui.dlc_dependency_input.update(cx, |state, cx| {
                    state.set_value("", window, cx);
                });
                self.studio_ui.studio_dirty = true;
                self.invalidate_studio_preview(cx);
            }
            Err(error) => self.studio_fail(error.to_string(), cx),
        }
    }

    pub(super) fn remove_paradox_dependency(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.studio_ui.paradox_settings.dependencies.len() {
            self.studio_ui.paradox_settings.dependencies.remove(index);
            self.studio_ui.studio_dirty = true;
            self.invalidate_studio_preview(cx);
        }
    }

    pub(super) fn set_paradox_screenshots(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self
            .studio_ui
            .screenshot_input
            .read(cx)
            .value()
            .to_string();
        self.studio_ui.paradox_settings.screenshot_files = raw
            .split([',', '，', ';', '；', '\n', '\r'])
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect();
        self.studio_ui.screenshot_input.update(cx, |state, cx| {
            state.set_value(raw, window, cx);
        });
        self.studio_ui.studio_dirty = true;
        self.invalidate_studio_preview(cx);
    }

    pub(super) fn preview_paradox_publish(&mut self, cx: &mut Context<Self>) {
        let candidate = match self.studio_candidate(cx) {
            Ok(value) => value,
            Err(message) => {
                self.studio_fail(message, cx);
                return;
            }
        };
        let settings = self.paradox_settings_from_inputs(cx);
        match paradox_publish::preflight(&candidate, &settings) {
            Ok(preview) => {
                self.studio_ui.paradox_preview = Some(preview);
                self.studio_ui.paradox_publish_pending = false;
                self.studio_ui.studio_error = None;
                cx.notify();
            }
            Err(error) => self.studio_fail(error.to_string(), cx),
        }
    }

    pub(super) fn request_paradox_publish(&mut self, cx: &mut Context<Self>) {
        if self.studio_ui.paradox_publishing {
            return;
        }
        let candidate = match self.studio_candidate(cx) {
            Ok(value) => value,
            Err(message) => {
                self.studio_fail(message, cx);
                return;
            }
        };
        let settings = self.paradox_settings_from_inputs(cx);
        match paradox_publish::preflight(&candidate, &settings) {
            Ok(preview) => {
                if !preview.can_publish {
                    let detail = preview
                        .warnings
                        .iter()
                        .filter(|item| !item.is_empty())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("；");
                    self.studio_fail(
                        format!(
                            "{} {detail}",
                            pick(self.lang, "Paradox 上传前检查未通过：", "The Paradox upload preflight failed:"),
                        ),
                        cx,
                    );
                    return;
                }
                self.studio_ui.paradox_preview = Some(preview);
                self.studio_ui.paradox_publish_pending = true;
                self.studio_ui.studio_error = None;
                cx.notify();
            }
            Err(error) => self.studio_fail(error.to_string(), cx),
        }
    }

    pub(super) fn cancel_paradox_publish(&mut self, cx: &mut Context<Self>) {
        self.studio_ui.paradox_publish_pending = false;
        cx.notify();
    }

    pub(super) fn confirm_paradox_publish(&mut self, cx: &mut Context<Self>) {
        if self.studio_ui.paradox_publishing {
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
        let mut settings = self.paradox_settings_from_inputs(cx);
        let preview = self.studio_ui.paradox_preview.clone();
        let Some(preview) = preview.filter(|preview| preview.can_publish) else {
            self.studio_fail(pick(self.lang, "请先完成 Paradox 发布前检查。", "Run the Paradox publish preflight first."), cx);
            return;
        };
        let saved = match mod_studio::save_draft(&game, &candidate) {
            Ok(saved) => saved,
            Err(error) => {
                self.studio_fail(error.to_string(), cx);
                return;
            }
        };
        settings.mod_id = preview.mod_id.map(|value| value.to_string());
        if let Err(error) = settings.save(&saved.path) {
            self.studio_fail(error.to_string(), cx);
            return;
        }
        self.studio_ui.paradox_settings = settings.clone();
        self.studio_ui.paradox_publish_pending = false;
        self.studio_ui.paradox_publishing = true;
        self.studio_ui.paradox_progress = Some(ParadoxPublishProgress {
            stage: "preparing".to_string(),
            fraction: 1,
            processed_bytes: None,
            total_bytes: None,
        });
        let data_root = self.data_root.clone();
        let account = self.paradox_account(cx);
        let preview_game = preview.game.clone();
        let folder = saved.folder_name.clone();
        let notification_game = game.clone();
        self.studio_ui.paradox_publish_task = Some(cx.spawn(async move |view, cx| {
            let (progress_sender, progress_receiver) = std::sync::mpsc::sync_channel(16);
            let (result_sender, result_receiver) = std::sync::mpsc::sync_channel(1);
            cx.background_executor().spawn(async move {
                let lease = match account.lease() {
                    Ok(lease) => lease,
                    Err(error) => {
                        let _ = result_sender.send(Err(AppError::new(
                            ErrorKind::Permission,
                            error.to_string(),
                        )));
                        return;
                    }
                };
                let result = account.with_authorized(&lease, |snapshot| {
                        if !snapshot.namespace.as_deref().is_some_and(|namespace| {
                            namespace.eq_ignore_ascii_case(&preview_game)
                                || catalog_game_id(namespace)
                                    == catalog_game_id(&preview_game)
                        }) && snapshot.namespace.is_some()
                        {
                            return Err(AppError::new(ErrorKind::Permission, "Paradox 账号会话不适用于当前游戏"));
                        }
                        let root = paradox_publish::publish_root(&data_root, &snapshot.user_id, &preview_game)?;
                        let receipts = paradox_publish::persisted_receipts(
                            &data_root,
                            &snapshot.user_id,
                            &preview_game,
                        )?;
                        let sdk = crate::paradox_mods::sdk::Sdk {
                            data_root: &data_root,
                            game_id: &preview_game,
                            account_id: &snapshot.user_id,
                            session_token: &snapshot.session_token,
                        };
                        if !sdk.legal_documents(None)?.is_empty() {
                            return Err(AppError::new(
                                ErrorKind::Conflict,
                                crate::paradox_mods::sdk::LEGAL_PENDING,
                            ));
                        }
                        let request = paradox_publish::prepare_transport_request(
                            &preview,
                            &root,
                            &snapshot.user_id,
                            &snapshot.session_token,
                            receipts,
                        )?;
                        let mut observer = |progress: ParadoxPublishProgress| {
                            let _ = progress_sender.try_send(progress);
                        };
                        paradox_publish::run_host(&request, &preview_game, &root, &mut observer)
                    }).and_then(|value| value);
                let _ = result_sender.send(result);
            }).detach();
            let mut last_progress = None;
            let result = loop {
                let progress: Vec<_> = progress_receiver.try_iter().collect();
                if let Some(progress) = progress.last() {
                    let progress = progress.clone();
                    last_progress = Some(progress.clone());
                    let _ = view.update(cx, |this, cx| {
                        this.studio_ui.paradox_progress = Some(progress);
                        cx.notify();
                    });
                }
                match result_receiver.try_recv() {
                    Ok(result) => break result,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        break Err(AppError::new(ErrorKind::Io, "Paradox 发布线程意外退出"));
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(80))
                            .await;
                    }
                }
            };
            let _ = view.update(cx, |this, cx| {
                if let Some(progress) = last_progress {
                    this.studio_ui.paradox_progress = Some(progress);
                }
                this.studio_ui.paradox_publishing = false;
                match result {
                    Ok(outcome) => {
                        if let Some(preview) = this.studio_ui.paradox_preview.as_mut() {
                            if preview.mod_id.is_none() {
                                preview.mod_id = outcome.mod_id.parse().ok();
                                preview.update = true;
                            }
                        }
                        this.studio_ui.paradox_settings.mod_id = Some(outcome.mod_id.clone());
                        this.studio_ui.paradox_outcome = Some(outcome.clone());
                        if let Some(draft) = this
                            .studio_ui
                            .studio_drafts
                            .iter()
                            .find(|draft| draft.folder_name == folder)
                        {
                            let _ = this.studio_ui.paradox_settings.save(&draft.path);
                        }
                        this.reload_studio_drafts_for(&notification_game);
                        this.studio_ok(
                            format!(
                                "{} {} {}",
                                pick(this.lang, "Paradox Mods 已确认：", "Paradox Mods confirmed:"),
                                outcome.mod_id,
                                outcome.user_mod_version,
                            ),
                            cx,
                        );
                    }
                    Err(error) => this.studio_fail(error.to_string(), cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn paradox_settings_from_inputs(&self, cx: &gpui_kit::App) -> paradox_publish::ParadoxPublishSettings {
        let mut settings = self.studio_ui.paradox_settings.clone();
        let mod_id = self
            .studio_ui
            .paradox_mod_id_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        settings.mod_id = (!mod_id.is_empty()).then_some(mod_id);
        settings.changelog = self
            .studio_ui
            .changelog_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        settings
    }
}

pub(super) fn paradox_outcome_label(
    outcome: &paradox_publish::ParadoxPublishOutcome,
    lang: Lang,
) -> String {
    if outcome.created {
        format!(
            "{} #{} · {}",
            pick(lang, "首次发布已确认", "First publish confirmed"),
            outcome.mod_id,
            outcome.user_mod_version
        )
    } else {
        format!(
            "{} #{} · {}",
            pick(lang, "新版本已确认", "New version confirmed"),
            outcome.mod_id,
            outcome.user_mod_version
        )
    }
}

