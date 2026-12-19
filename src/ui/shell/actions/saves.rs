use super::super::AppView;
use super::super::state::*;
use super::super::shared::*;

impl AppView {

    pub(crate) fn toggle_mod(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(entry) = self.mods.iter().find(|entry| entry.id == id) else {
            return;
        };
        if entry.enabled == enabled {
            return;
        }
        if self.config_read_only() {
            self.action_error = Some(pick(
                self.lang,
                "当前配置缺失，工作区以只读方式加载；未写入任何文件。",
                "The load file is missing; this workspace is read-only and nothing was written.",
            )
            .to_string());
            self.show_toast(
                pick(
                    self.lang,
                    "只读模式，无法修改",
                    "Read-only; change not applied",
                ),
                Tone::Red,
                cx,
            );
            cx.notify();
            return;
        }
        if let Some(options) = self.effective.clone() {
            let Some(revision) = self.snapshot.as_ref().map(|snapshot| snapshot.revision) else {
                return;
            };
            self.epoch = self.epoch.wrapping_add(1);
            let epoch = self.epoch;
            let user_dir = options.user_dir.clone();
            self.saving = true;
            self.action_error = None;
            let id_for_job = id.clone();
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        game::set_enabled(&user_dir, &ModId::new(&id_for_job), enabled, revision)
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.epoch != epoch {
                        return;
                    }
                    this.saving = false;
                    this.apply_save(&id, enabled, result);
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        let Some(game) = self.active_game() else {
            return;
        };
        let mut mods_updated = self.mods.clone();
        for row in &mut mods_updated {
            if row.id == id {
                row.enabled = enabled;
                row.in_playset = enabled;
            }
        }
        let playset = data::current_playset(&game.id, &mods_updated);
        let expected_revision = self.product_revision.clone();
        let data_root = self.data_root.clone();
        let id_for_job = id.clone();
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;
        self.saving = true;
        self.action_error = None;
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
                        let changes = vec![(id_for_job.clone(), enabled)];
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
                this.apply_product_save(enabled, result);
                this.refresh_playsets(cx);
                cx.notify();
            });
        })
        .detach();
    }


    pub(super) fn apply_product_save(
        &mut self,
        enabled: bool,
        result: AppResult<(
            Vec<ModEntry>,
            crate::games::loadfile::LoadFileContent,
            crate::games::loadfile::LoadFileWriteReport,
        )>,
    ) {
        match result {
            Ok((mods, doc, report)) => {
                self.mods = mods;
                self.product_read_only = !doc.exists;
                self.product_revision = doc.revision;
                self.product_warnings = report.warnings;
                self.snapshot = None;
                self.loaded_once = true;
                self.load_state = LoadState::Ready;
                self.action_error = None;
                self.toast = Some(ToastState {
                    message: match (self.lang, enabled) {
                        (Lang::Zh, true) => "Mod 已启用并写入当前游戏加载配置",
                        (Lang::Zh, false) => "Mod 已停用并移出加载配置",
                        (Lang::En, true) => "Mod enabled and written to the game load file",
                        (Lang::En, false) => "Mod disabled and removed from the load file",
                    }
                    .to_string(),
                    tone: if enabled { Tone::Green } else { Tone::Neutral },
                });
            }
            Err(
                error @ AppError {
                    kind: ErrorKind::Conflict,
                    ..
                },
            ) => {
                self.action_error = Some(format!(
                    "{error}。{}",
                    pick(
                        self.lang,
                        "按“重新加载”读取磁盘最新状态。",
                        "Reload to read the latest state from disk."
                    )
                ));
                self.toast = Some(ToastState {
                    message: pick(self.lang, "检测到外部修改冲突", "External change conflict")
                        .to_string(),
                    tone: Tone::Red,
                });
            }
            Err(error) => {
                self.action_error = Some(error.to_string());
                self.toast = Some(ToastState {
                    message: error.to_string(),
                    tone: Tone::Red,
                });
            }
        }
    }


    pub(super) fn apply_save(&mut self, _id: &str, enabled: bool, result: Result<Snapshot, GameError>) {
        match result {
            Ok(snapshot) => {
                self.mods = snapshot.rows.iter().map(data::mod_entry_from_row).collect();
                self.snapshot = Some(snapshot);
                self.loaded_once = true;
                self.action_error = None;
                self.toast = Some(ToastState {
                    message: match (self.lang, enabled) {
                        (Lang::Zh, true) => "Mod 已启用并写入当前播放集",
                        (Lang::Zh, false) => "Mod 已停用并移除加载项",
                        (Lang::En, true) => "Mod enabled and added to the active playset",
                        (Lang::En, false) => "Mod disabled and removed from the load list",
                    }
                    .to_string(),
                    tone: if enabled { Tone::Green } else { Tone::Neutral },
                });
            }
            Err(error @ GameError::Conflict { .. }) => {
                self.action_error = Some(format!(
                    "{error}。{}",
                    pick(
                        self.lang,
                        "按“重新加载”读取磁盘最新状态。",
                        "Reload to read the latest state from disk."
                    )
                ));
                self.toast = Some(ToastState {
                    message: pick(self.lang, "检测到外部修改冲突", "External change conflict")
                        .to_string(),
                    tone: Tone::Red,
                });
            }
            Err(error) => {
                self.action_error = Some(error.to_string());
                self.toast = Some(ToastState {
                    message: error.to_string(),
                    tone: Tone::Red,
                });
            }
        }
    }
}
