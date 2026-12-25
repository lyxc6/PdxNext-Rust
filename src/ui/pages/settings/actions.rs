use super::prelude::*;
use super::model::*;
use super::helpers::*;


impl AppView {
    /// Ask for a backup directory with the system folder picker.
    pub(super) fn pick_mod_backup_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                pick(
                    self.lang,
                    "选择 Mod 创作备份目录",
                    "Choose a Mod creation backup folder",
                )
                .into(),
            ),
        };
        let receiver = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |view, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let candidate = path.clone();
            let valid = cx
                .background_executor()
                .spawn(async move { validate_backup_directory(&candidate) })
                .await;
            if !valid {
                let _ = cx.update(|_window, app| {
                    let _ = view.update(app, |this, cx| {
                        this.settings_error(
                            "请选择存在的文件夹。",
                            "Choose an existing folder.",
                            cx,
                        );
                    });
                });
                return;
            }
            let _ = cx.update(|_window, app| {
                let _ = view.update(app, |this, cx| {
                    this.persist_with_notice(
                        move |settings| settings.mod_backup_dir = Some(path),
                        "备份目录已保存",
                        "Backup directory saved",
                        cx,
                    );
                });
            });
        })
        .detach();
    }

    /// Restores the product defaults for typography.
    pub(super) fn reset_typography(&mut self, cx: &mut Context<Self>) {
        if self.persist_typography(
            |settings| {
                settings.ui_density = "standard".to_string();
                settings.ui_font_size = 0;
                settings.ui_font_scale = 100;
                settings.ui_font_family = theme::FONT_UI.to_string();
                settings.ui_mono_font_family = String::new();
            },
            cx,
        ) {
            self.notify_toast(
                pick(self.lang, "已恢复默认排版", "Typography reset to defaults"),
                Tone::Green,
                cx,
            );
        }
    }

    /// Persists a typography change and refreshes the window typography.
    pub(super) fn persist_typography(
        &mut self,
        mutator: impl FnOnce(&mut AppSettings),
        cx: &mut Context<Self>,
    ) -> bool {
        match self.settings_store.update(mutator) {
            Ok(settings) => {
                self.settings = settings;
                self.typography = theme::Typography::resolve_with_mono(
                    &self.settings.ui_density,
                    self.settings.ui_font_size,
                    self.settings.ui_font_scale,
                    &self.settings.ui_font_family,
                    &self.settings.ui_mono_font_family,
                );
                theme::set_typography(self.typography.clone());
                cx.notify();
                true
            }
            Err(error) => {
                self.notify_toast(error.to_string(), Tone::Red, cx);
                false
            }
        }
    }

    /// Persists a setting without a toast; invalid values are reported when
    /// the field loses the focus.
    pub(super) fn persist_quiet(&mut self, mutator: impl FnOnce(&mut AppSettings), cx: &mut Context<Self>) {
        match self.settings_store.update(mutator) {
            Ok(settings) => {
                self.settings = settings;
                cx.notify();
            }
            Err(error) => {
                self.notify_toast(error.to_string(), Tone::Red, cx);
            }
        }
    }

    /// Persist a setting and start the shared toast countdown.
    ///
    /// `persist_settings` writes the success notice without arming it, so the
    /// page arms the one generation-based timer the shell already owns.
    /// Consecutive saves extend the same two-second window instead of
    /// stacking timers, and a failure notice is left on screen for retry.
    pub(super) fn persist_with_notice(
        &mut self,
        mutator: impl FnOnce(&mut AppSettings),
        success_zh: &'static str,
        success_en: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.persist_settings(mutator, success_zh, success_en, cx);
        if self
            .toast
            .as_ref()
            .is_some_and(|toast| toast.tone == Tone::Green)
        {
            self.arm_toast(cx);
        }
    }

    /// The current value of a text field.
    pub(super) fn text_field_value(&self, field: TextField, cx: &mut Context<Self>) -> String {
        let Some(input) = self.settings_fields.text_input(field) else {
            return String::new();
        };
        input.read(cx).value().trim().to_owned()
    }

    /// Writes a text field to the settings when it holds a valid value.
    pub(super) fn apply_text_field(&mut self, field: TextField, cx: &mut Context<Self>) {
        let value = self.text_field_value(field, cx);
        match field {
            TextField::Proxy => {
                if !value.is_empty() && !validate_proxy(&value) {
                    return;
                }
                let non_empty = !value.is_empty();
                self.persist_quiet(
                    move |settings| {
                        settings.proxy_url = value;
                        if non_empty {
                            settings.proxy_mode = "manual".into();
                        }
                    },
                    cx,
                );
            }
            TextField::TranslationBase => {
                if !value.is_empty() && !valid_translation_base(&value) {
                    return;
                }
                self.persist_quiet(move |settings| settings.translation_api_base = value, cx);
            }
            TextField::TranslationKey => {
                self.persist_quiet(move |settings| settings.translation_api_key = value, cx);
            }
            TextField::TranslationModel => {
                self.persist_quiet(move |settings| settings.translation_model = value, cx);
            }
            TextField::Retention => {
                let Ok(days @ 1..=3650) = value.parse::<u32>() else {
                    return;
                };
                self.persist_quiet(move |settings| settings.thumbnail_cache_days = days, cx);
            }
            TextField::Args => {
                if crate::settings::parse_launch_arguments(&value).is_err() {
                    return;
                }
                self.persist_quiet(move |settings| settings.launch_extra_args = value, cx);
            }
            TextField::Executable => {
                let path = PathBuf::from(&value);
                if !value.is_empty() && !is_executable_file(&path) {
                    return;
                }
                let Some(id) = self.settings_fields.game_id.clone() else {
                    return;
                };
                self.persist_quiet(
                    move |settings| {
                        if value.is_empty() {
                            settings.game_executables.remove(&id);
                        } else {
                            settings.game_executables.insert(id, path);
                        }
                    },
                    cx,
                );
            }
            TextField::FontSize => {
                let size = if value.is_empty() {
                    0
                } else {
                    match value.parse::<u32>() {
                        Ok(size) if (11..=22).contains(&size) => size,
                        _ => return,
                    }
                };
                self.persist_typography(move |settings| settings.ui_font_size = size, cx);
            }
        }
    }

    /// Reports a text field that still holds an invalid value.
    pub(super) fn report_text_field(&mut self, field: TextField, cx: &mut Context<Self>) {
        let value = self.text_field_value(field, cx);
        match field {
            TextField::Proxy => {
                if !value.is_empty() && !validate_proxy(&value) {
                    self.settings_error(
                        "请输入有效的代理地址和端口。",
                        "Enter a valid proxy address and port.",
                        cx,
                    );
                }
            }
            TextField::TranslationBase => {
                if !value.is_empty() && !valid_translation_base(&value) {
                    self.settings_error(
                        "翻译 API 地址必须使用 https（本机回环可用 http）。",
                        "The translation API base must use https (http is allowed on loopback).",
                        cx,
                    );
                }
            }
            TextField::TranslationKey => {}
            TextField::Retention => {
                if value.parse::<u32>().map(|days| (1..=3650).contains(&days)) != Ok(true) {
                    self.settings_error("请输入 1–3650 天。", "Enter a retention of 1–3650 days.", cx);
                }
            }
            TextField::Args => {
                if crate::settings::parse_launch_arguments(&value).is_err() {
                    self.settings_error(
                        "启动参数过长，或含有未闭合的双引号。",
                        "Check for an unclosed quote or an excessively long command line.",
                        cx,
                    );
                }
            }
            TextField::Executable => {
                let path = PathBuf::from(&value);
                if !value.is_empty() && !is_executable_file(&path) {
                    self.settings_error(
                        "请选择存在的 .exe 文件，并填写完整路径。",
                        "Enter the full path to an existing .exe file.",
                        cx,
                    );
                }
            }
            TextField::FontSize => {
                if !value.is_empty()
                    && value.parse::<u32>().map(|size| (11..=22).contains(&size)) != Ok(true)
                {
                    self.settings_error(
                        "字号请填写 11–22 之间的数字。",
                        "Enter a font size between 11 and 22.",
                        cx,
                    );
                }
            }
            TextField::TranslationModel => {}
        }
    }

    /// Opens the system file picker and stores the chosen background image.
    pub(super) fn pick_background_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(pick(self.lang, "选择背景图片", "Choose a background image").into()),
        };
        let receiver = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |view, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let candidate = path.clone();
            let valid = cx
                .background_executor()
                .spawn(async move { validate_background_image(&candidate) })
                .await;
            if !valid {
                let _ = cx.update(|_window, app| {
                    let _ = view.update(app, |this, cx| {
                        this.settings_error(
                            "请选择存在的 PNG、JPG 或 WebP 图片。",
                            "Choose an existing PNG, JPG or WebP image.",
                            cx,
                        );
                    });
                });
                return;
            }
            let _ = cx.update(|_window, app| {
                let _ = view.update(app, |this, cx| {
                    this.persist_with_notice(
                        move |settings| settings.background_image = Some(path),
                        "自定义背景已保存",
                        "Custom background saved",
                        cx,
                    );
                });
            });
        })
        .detach();
    }

    pub(super) fn settings_error(&mut self, zh: &'static str, en: &'static str, cx: &mut Context<Self>) {
        self.notify_toast(pick(self.lang, zh, en), Tone::Red, cx);
    }

    /// One line under the motion selector describing the chosen mode.
    pub(super) fn motion_description(&self) -> String {
        let lang = self.lang;
        let base = match MotionMode::parse(&self.settings.ui_motion) {
            MotionMode::Full => pick(lang, "始终播放完整动效。", "Always play the full motion."),
            MotionMode::Reduced => pick(
                lang,
                "保留必要的淡入淡出，移除位移与弹性。",
                "Keep essential fades; drop movement and springs.",
            ),
            MotionMode::Off => pick(
                lang,
                "所有过渡立即完成，不做动画。",
                "Complete every transition immediately.",
            ),
            MotionMode::FollowWindows => pick(
                lang,
                "跟随 Windows 的动画设置。",
                "Follow the Windows animation setting.",
            ),
        };
        match self.motion_note() {
            Some(note) => format!("{base} {note}"),
            None => base.to_string(),
        }
    }

    /// A conditional note that expands only for modes that need explaining.
    ///
    /// `full` is the plain default and gets no extra row.
    pub(super) fn motion_note(&self) -> Option<&'static str> {
        let lang = self.lang;
        match MotionMode::parse(&self.settings.ui_motion) {
            MotionMode::FollowWindows => Some(pick(
                lang,
                "Windows 关闭动画时自动减少；该设置变化后下次绘制生效。",
                "Reduced automatically when Windows turns animations off; the change applies on the next paint.",
            )),
            MotionMode::Reduced => Some(pick(
                lang,
                "悬停、焦点与选中反馈仍然可见，只是不再位移。",
                "Hover, focus and selection feedback stay visible, without movement.",
            )),
            MotionMode::Off => Some(pick(
                lang,
                "切换、展开与页面过渡立即到位；仅保留静态的状态颜色。",
                "Switches, expansions and page transitions land at once; only static state colors remain.",
            )),
            MotionMode::Full => None,
        }
    }

    pub(super) fn set_always_on_top(&mut self, next: bool, cx: &mut Context<Self>) {
        let previous = self.settings.window_always_on_top;
        if next == previous && self.window_topmost_applied == Some(next) {
            return;
        }
        if !apply_always_on_top(next) {
            self.settings_error(
                "无法调整窗口置顶，设置未保存。",
                "Could not change window layering; the setting was not saved.",
                cx,
            );
            return;
        }
        match self
            .settings_store
            .update(|settings| settings.window_always_on_top = next)
        {
            Ok(settings) => {
                self.settings = settings;
                self.window_topmost_applied = Some(next);
                let message = pick(
                    self.lang,
                    if next { "窗口置顶已开启" } else { "窗口置顶已关闭" },
                    if next { "Always on top enabled" } else { "Always on top disabled" },
                );
                self.notify_toast(message, Tone::Green, cx);
            }
            Err(error) => {
                apply_always_on_top(previous);
                self.window_topmost_applied = Some(previous);
                self.notify_toast(error.to_string(), Tone::Red, cx);
            }
        }
    }

    pub(super) fn clear_all_caches(&mut self, cx: &mut Context<Self>) {
        let root = self.data_root.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let bytes = clear_workshop_cache(&root)?;
                    let translations =
                        match crate::settings::TranslationCache::open(&root)? {
                            Some(cache) => cache.clear()?,
                            None => 0,
                        };
                    Ok::<(u64, usize), crate::contracts::AppError>((bytes, translations))
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok((bytes, translations)) => {
                    let message = format!(
                        "{} {} · {} {}",
                        pick(this.lang, "缓存已清理", "Caches cleared"),
                        format_cache_size(bytes),
                        translations,
                        pick(this.lang, "条译文", "translations"),
                    );
                    this.notify_toast(message, Tone::Green, cx);
                }
                Err(error) => this.notify_toast(error.to_string(), Tone::Red, cx),
            });
        })
        .detach();
    }

    pub(super) fn test_translation(&mut self, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::settings::test_translation(&settings) })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(translated) => {
                    let message = format!(
                        "{} {translated}",
                        pick(this.lang, "翻译测试成功", "Translation test succeeded")
                    );
                    this.notify_toast(message, Tone::Green, cx);
                }
                Err(error) => this.notify_toast(error.to_string(), Tone::Red, cx),
            });
        })
        .detach();
    }

    pub(super) fn clear_expired_covers(&mut self, cx: &mut Context<Self>) {
        let root = self.data_root.clone();
        let days = self.settings.thumbnail_cache_days;
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move {
                expired_workshop_images(&root, days)
            }).await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(count) => {
                    let message = format!("{} {count}", pick(this.lang, "已清理封面数", "Expired covers cleared"));
                    this.notify_toast(message, Tone::Green, cx);
                }
                Err(error) => this.notify_toast(error.to_string(), Tone::Red, cx),
            });
        }).detach();
    }
}
