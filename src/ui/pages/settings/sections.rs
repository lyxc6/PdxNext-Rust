use super::prelude::*;
use gpui_kit::component::scroll::ScrollableElement as _;
use super::model::*;
use super::theme_model::*;
use super::helpers::*;


impl AppView {
    /// Provider, target language and credentials for content translation.
    pub(super) fn translation_group(
        &self,
        form_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let locale = |zh, en| pick(lang, zh, en);
        let settings = &self.settings;
        group(locale("内容翻译", "Content translation"))
            .child(row(
                locale("翻译服务", "Translation service"),
                locale(
                    "用于工坊、成就、Mod 与 DLC 的说明文本；关闭后保持原文。",
                    "Used for Workshop, achievement, mod and DLC descriptions; off keeps the original text.",
                ),
                self.settings_dropdown(
                    "setting-translation-engine",
                    Choice::TranslationEngine,
                    vec![
                        ChoiceOption::new(locale("Google（免密钥）", "Google (no key)"), "google_free"),
                        ChoiceOption::new(locale("MyMemory（免密钥）", "MyMemory (no key)"), "mymemory"),
                        ChoiceOption::new(locale("OpenAI 兼容", "OpenAI compatible"), "openai"),
                        ChoiceOption::new(locale("关闭", "Off"), "off"),
                    ],
                    window,
                    cx,
                ),
                form_narrow,
            ))
            .when(settings.translation_engine != "off", |section| {
                section
                    .child(row(
                        locale("目标语言", "Target language"),
                        locale("留空跟随界面语言。", "Empty follows the interface language."),
                        self.settings_dropdown(
                            "setting-translation-target",
                            Choice::TranslationTarget,
                            vec![
                                ChoiceOption::new(
                                    locale("跟随界面语言", "Follow interface language"),
                                    "",
                                ),
                                ChoiceOption::new("中文", "zh-CN"),
                                ChoiceOption::new("English", "en-US"),
                            ],
                            window,
                            cx,
                        ),
                        form_narrow,
                    ))
                    .child(row(
                        locale("显示方式", "Display"),
                        locale(
                            "默认双语对照；仅原文时不发起翻译请求。",
                            "Bilingual by default; original only sends no translation request.",
                        ),
                        self.settings_segmented(
                            "setting-translation-display",
                            Choice::TranslationDisplay,
                            vec![
                                ChoiceOption::new(locale("双语对照", "Bilingual"), "bilingual"),
                                ChoiceOption::new(locale("仅原文", "Original"), "original"),
                            ],
                            cx,
                        ),
                        form_narrow,
                    ))
            })
            .when(settings.translation_engine == "openai", |section| {
                section
                    .child(row(
                        locale("API 地址", "API base"),
                        locale("https://api.example.com/v1", "https://api.example.com/v1"),
                        Input::new(&self.settings_fields.translation_base)
                            .w_full()
                            .h(px(self.typography.control_height()))
                            .into_any_element(),
                        form_narrow,
                    ))
                    .child(row(
                        locale("API 密钥", "API key"),
                        locale(
                            "只保存在本机，不出现在日志或诊断导出中。",
                            "Stored locally only; never logged or exported.",
                        ),
                        Input::new(&self.settings_fields.translation_key)
                            .w_full()
                            .h(px(self.typography.control_height()))
                            .into_any_element(),
                        form_narrow,
                    ))
                    .child(row(
                        locale("模型", "Model"),
                        locale(
                            "必填，例如本地或第三方模型名。",
                            "Required, for example a local or third-party model name.",
                        ),
                        Input::new(&self.settings_fields.translation_model)
                            .w_full()
                            .h(px(self.typography.control_height()))
                            .into_any_element(),
                        form_narrow,
                    ))
            })
            .when(settings.translation_engine != "off", |section| {
                section.child(row(
                    locale("连通性测试", "Connection test"),
                    locale(
                        "发送一次示例翻译，确认提供方与目标语言可用。",
                        "Sends one sample translation to verify the provider and target language.",
                    ),
                    action_button(
                        "translation-test",
                        locale("测试", "Test"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.test_translation(cx)),
                    )
                    .into_any_element(),
                    form_narrow,
                ))
            })
            .into_any_element()
    }

    /// The single shared settings container.
    ///
    /// A vertical official Kit category navigation sits beside one
    /// independently scrolling form column. When the content is narrower than
    /// the navigation breakpoint the categories become a dropdown above the
    /// form. The shell owns the single page title; the container only lays out
    /// categories and content.
    pub(crate) fn settings_section(
        &self,
        section: SettingsSection,
        content: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let nav_compact = settings_nav_compact(self.content_width);
        let animated_content = self.settings_content_motion(section, content, cx);
        let form = div()
            .id("settings-content")
            .w_full()
            .max_w(px(860.0))
            .min_w_0()
            .flex_1()
            .h_full()
            .min_h_0()
            .pr_2()
            .flex()
            .flex_col()
            .overflow_y_scrollbar()
            .child(animated_content);
        let columns = if nav_compact {
            div()
                .w_full()
                .h_full()
                .min_h_0()
                .flex()
                .flex_col()
                .items_start()
                .gap_4()
                .child(
                    div()
                        .w_full()
                        .h(px(self.typography.control_height()))
                        .flex_none()
                        .child(settings_category_picker(
                            &self.selects,
                            section,
                            self.route,
                            lang,
                            window,
                            cx,
                        )),
                )
                .child(form)
        } else {
            div()
                .w_full()
                .h_full()
                .min_h_0()
                .flex()
                .flex_row()
                .items_start()
                .gap_5()
                .child(settings_category_nav(section, self.route, lang, cx))
                .child(form)
        };
        div()
            .w_full()
            .h_full()
            .min_h(px(SETTINGS_MIN_HEIGHT))
            .min_h_0()
            .flex()
            .flex_col()
            .pb_4()
            .child(columns)
            .into_any_element()
    }

    /// Switches the settings category, or follows the account, AI/MCP and
    /// update entries to the separate routes that own their content.
    pub(super) fn open_settings_section(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match section {
            SettingsSection::Accounts => self.goto(Route::Accounts, window, cx),
            SettingsSection::Mcp => self.goto(Route::Mcp, window, cx),
            SettingsSection::Updates => self.goto(Route::Updates, window, cx),
            local => {
                if self.route != Route::Settings {
                    self.goto(Route::Settings, window, cx);
                }
                self.settings_category = local;
                cx.notify();
            }
        }
    }

    /// The value a choice currently holds.
    pub(super) fn choice_value(&self, choice: Choice) -> String {
        match choice {
            Choice::Appearance => self.settings.ui_appearance.clone(),
            Choice::AccentMode => self.settings.accent_mode.clone(),
            Choice::Language => self.settings.language.clone(),
            Choice::PlaysetLayout => self.settings.playset_layout.clone(),
            Choice::BackgroundFit => self.settings.background_mode.clone(),
            Choice::ProxyMode => self.settings.proxy_mode.clone(),
            Choice::TranslationEngine => {
                match self.settings.translation_engine.as_str() {
                    "google" | "google_free" | "microsoft" | "auto" => "google_free".to_string(),
                    "mymemory" => "mymemory".to_string(),
                    "openai" => "openai".to_string(),
                    "off" => "off".to_string(),
                    other => other.to_string(),
                }
            }
            Choice::TranslationTarget => self.settings.translation_target_language.clone(),
            Choice::TranslationDisplay => self.settings.translation_display.clone(),
            Choice::Density => self.settings.ui_density.clone(),
            Choice::FontScale => self.settings.ui_font_scale.to_string(),
            Choice::Motion => MotionMode::parse(&self.settings.ui_motion).key().to_string(),
            Choice::ModBackupMissing => self.settings.mod_backup_missing.clone(),
            Choice::WorkshopHostMode => crate::settings::WorkshopHostMode::parse(
                &self.settings.workshop_host_mode,
            )
            .key()
            .to_string(),
            Choice::PerformancePreset => self.settings.performance.preset.clone(),
            Choice::PerformanceMemory => self.settings.performance.memory_mb.to_string(),
            Choice::PerformanceForegroundFps => self.settings.performance.foreground_fps.to_string(),
            Choice::PerformanceBackgroundFps => self.settings.performance.background_fps.to_string(),
            Choice::PerformanceDownloads => {
                self.settings.performance.download_concurrency.to_string()
            }
            Choice::PerformanceImageQuality => self.settings.performance.image_quality.clone(),
            Choice::PerformanceMinimizePause => {
                self.settings.performance.minimize_pause.to_string()
            }
            Choice::PerformanceIdlePause => self.settings.performance.idle_pause.to_string(),
            Choice::PerformanceGameEco => self.settings.performance.game_eco.to_string(),
            Choice::PerformanceMotionSpeed => self.settings.performance.motion_speed.to_string(),
            Choice::PerformanceSurface(surface) => {
                motion_surface_enabled(&self.settings.performance, surface)
                    .unwrap_or(false)
                    .to_string()
            }
            Choice::CompactLists => self.settings.compact_lists.to_string(),
            Choice::AlwaysOnTop => self.settings.window_always_on_top.to_string(),
            Choice::OnlineImages => self.settings.online_images_enabled.to_string(),
            Choice::StartupLogging => self.settings.startup_logging.to_string(),
        }
    }

    /// Writes a choice into the settings file.
    pub(super) fn apply_choice(&mut self, choice: Choice, value: &str, cx: &mut Context<Self>) {
        match choice {
            Choice::Language => {
                let next = if value.starts_with("en") {
                    Lang::En
                } else {
                    Lang::Zh
                };
                if self.lang != next {
                    self.set_language(next, cx);
                }
            }
            Choice::Appearance => {
                let value = value.to_owned();
                let appearance = PaletteAppearance::parse(&value);
                self.persist_with_notice(
                    move |settings| write_choice(settings, Choice::Appearance, &value),
                    "设置已保存",
                    "Preference saved",
                    cx,
                );
                palette::set_appearance(appearance);
                if appearance == PaletteAppearance::Custom {
                    self.ensure_theme_editor_loaded(cx);
                    if let Some(theme) = self.settings_fields.theme_draft.clone() {
                        palette::set_custom(Some(theme_to_palette(&theme)));
                    }
                } else {
                    palette::cancel_preview();
                }
            }
            Choice::Density | Choice::FontScale => {
                let value = value.to_owned();
                self.persist_typography(move |settings| write_choice(settings, choice, &value), cx);
            }
            Choice::PerformancePreset
            | Choice::PerformanceMemory
            | Choice::PerformanceForegroundFps
            | Choice::PerformanceBackgroundFps
            | Choice::PerformanceDownloads
            | Choice::PerformanceImageQuality
            | Choice::PerformanceMotionSpeed
            | Choice::PerformanceSurface(_)
            | Choice::Motion => {
                let value = value.to_owned();
                self.apply_performance_choice(move |settings| write_choice(settings, choice, &value), cx);
            }
            Choice::WorkshopHostMode => {
                let parsed = crate::settings::WorkshopHostMode::parse(value);
                let persisted = parsed.key().to_string();
                self.persist_with_notice(
                    move |settings| settings.workshop_host_mode = persisted,
                    "设置已保存",
                    "Preference saved",
                    cx,
                );
                if parsed == crate::settings::WorkshopHostMode::ShortLived {
                    self.stop_workshop_daemons(cx);
                }
            }
            _ => {
                let value = value.to_owned();
                self.persist_with_notice(
                    move |settings| write_choice(settings, choice, &value),
                    "设置已保存",
                    "Preference saved",
                    cx,
                );
            }
        }
    }

}
