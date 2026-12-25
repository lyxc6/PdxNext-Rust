use super::super::AppView;
use super::super::prelude::*;

impl AppView {

    /// Resolve the global accent colour from the active game or the user's
    /// custom colour and push it into the runtime palette. Returns whether the
    /// palette changed.
    pub(crate) fn sync_global_accent(&self) -> bool {
        let game_id = self
            .active_game_id
            .as_deref()
            .or(self.settings.selected_game_id.as_deref());
        let accent = crate::ui::palette::resolve_accent_override(
            &self.settings,
            game_id,
            crate::ui::palette::appearance(),
        );
        crate::ui::palette::set_accent_override(accent)
    }

    pub(crate) fn persist_settings(
        &mut self,
        mutator: impl FnOnce(&mut AppSettings),
        success_zh: &'static str,
        success_en: &'static str,
        cx: &mut Context<Self>,
    ) {
        use crate::settings::TranslationPreferences;

        let lang = self.lang;
        match self.settings_store.update(mutator) {
            Ok(settings) => {
                if TranslationPreferences::from_settings(&self.settings).target
                    != TranslationPreferences::from_settings(&settings).target
                {
                    self.clear_workshop_translations();
                }
                self.settings = settings;
                self.typography = crate::ui::theme::Typography::resolve_with_mono(
                    &self.settings.ui_density,
                    self.settings.ui_font_size,
                    self.settings.ui_font_scale,
                    &self.settings.ui_font_family,
                    &self.settings.ui_mono_font_family,
                );
                crate::ui::theme::set_typography(self.typography.clone());
                self.update_channel.manifest_url = self.settings.update_manifest_url.clone();
                self.toast = Some(ToastState {
                    message: pick(lang, success_zh, success_en).to_string(),
                    tone: Tone::Green,
                });
            }
            Err(error) => {
                self.toast = Some(ToastState {
                    message: error.to_string(),
                    tone: Tone::Red,
                });
            }
        }
        cx.notify();
    }


    pub(crate) fn set_language(&mut self, lang: Lang, cx: &mut Context<Self>) {
        let code = match lang {
            Lang::Zh => "zh-CN",
            Lang::En => "en-US",
        };
        self.persist_settings(
            move |settings| settings.language = code.to_string(),
            "界面语言已切换并保存",
            "Language switched and saved",
            cx,
        );
        self.lang = if self.settings.is_english() { Lang::En } else { Lang::Zh };
    }


    pub(crate) fn launch_active_with(&mut self, continue_save: bool, cx: &mut Context<Self>) {
        self.launch_checked(continue_save, None, cx);
    }

    pub(crate) fn launch_checked(
        &mut self,
        continue_save: bool,
        accepted: Option<crate::launch::checked::Review>,
        cx: &mut Context<Self>,
    ) {
        use crate::launch::checked::{self, ResultState};
        use super::super::state::PendingConfirmAction;
        if self.launch_busy {
            return;
        }
        if self.home_restoring || self.home_playset_pending {
            self.notify_toast(
                pick(
                    self.lang,
                    "正在校验当前游戏，请稍候再启动",
                    "Verifying the current game. Please wait before launching",
                ),
                Tone::Gold,
                cx,
            );
            return;
        }
        let Some(mut game) = self.active_game() else {
            self.notify_toast(
                pick(
                    self.lang,
                    "未发现可启动的游戏",
                    "No launchable game detected",
                ),
                Tone::Red,
                cx,
            );
            return;
        };
        game.exe_path = match crate::settings::resolve_executable(
            &self.settings,
            &game.id,
            &game.exe_path,
        ) {
            Ok(path) => path,
            Err(error) => {
                self.notify_toast(error.to_string(), Tone::Red, cx);
                return;
            }
        };
        let extra = match crate::settings::parse_launch_arguments(&self.settings.launch_extra_args) {
            Ok(args) => args,
            Err(error) => {
                self.notify_toast(error.to_string(), Tone::Red, cx);
                return;
            }
        };
        if accepted.as_ref().is_some_and(|r| r.playset.game_id != game.id) {
            self.notify_toast("游戏已切换，请重新启动", Tone::Red, cx);
            return;
        }
        self.launch_busy = true;
        let data_root = self.data_root.clone();
        let lang = self.lang;
        let launched_game_id = game.id.clone();
        self.notify_toast(
            pick(lang, "正在准备启动计划…", "Preparing launch plan…"),
            Tone::Blue,
            cx,
        );
        let selection = self.settings.launch_args_selection.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let store = crate::app_data::shared_store(&data_root)?;
                    let service = crate::playsets::PlaySetService::from_store(data_root, store);
                    checked::run_with_selection(&game, &service, &selection, &extra, continue_save, accepted.as_ref())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.launch_busy = false;
                match result {
                    Ok(ResultState::Review(review)) => {
                        this.toast = None;
                        let n = review.available.len();
                        let total = n + review.missing.len();
                        let name = &review.playset.name;
                        let missing = review.missing.join("\n");
                        let (title, body, confirm_label) = match lang {
                            Lang::Zh => (
                                "部分 MOD 无法加载",
                                format!("「{name}」可用 {n}/{total}。继续可能影响存档兼容性。\n{missing}"),
                                if n == 0 { "本次不加载 MOD 启动".to_string() } else { format!("仅本次加载 {n} 个 MOD 启动") },
                            ),
                            Lang::En => (
                                "Unavailable mods",
                                format!("{name} · {n}/{total} available. Continuing may affect saves.\n{missing}"),
                                format!("Launch once with {n} mods"),
                            ),
                        };
                        this.open_confirm_action(ConfirmState {
                            title: title.to_string(), body, confirm_label, success_toast: String::new(),
                        }, PendingConfirmAction::Launch(Box::new(review), continue_save), cx);
                    }
                    Ok(ResultState::Started(outcome, summary)) => {
                        this.watch_achievement_refresh_after_exit(
                            launched_game_id.clone(),
                            outcome.pid,
                            cx,
                        );
                        this.mark_game_launched(outcome.pid, cx);
                        this.toast = Some(ToastState {
                            message: format!("{} · {}", pick(lang, "游戏已启动", "Game launched"),
                                summary.map(|(name, n)| format!("{name} · {n} MOD"))
                                    .unwrap_or_else(|| format!("PID {}", outcome.pid))),
                            tone: Tone::Green,
                        });
                    }
                    Err(error) => {
                        this.toast = Some(ToastState {
                            message: error.to_string(),
                            tone: Tone::Red,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }


    pub(crate) fn launch_active(&mut self, cx: &mut Context<Self>) {
        self.launch_active_with(false, cx);
    }
}
