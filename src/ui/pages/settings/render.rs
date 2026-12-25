use super::prelude::*;
use super::model::*;
use super::helpers::*;


impl AppView {
    pub(crate) fn render_settings(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let locale = |zh, en| pick(lang, zh, en);
        let settings = &self.settings;
        let nav_compact = settings_nav_compact(self.content_width);
        let form_narrow = settings_form_narrow(self.content_width, nav_compact);
        let section = self.settings_category;

        let body = match section {
            SettingsSection::General => {
                let game = self.active_game();
                let game_label = game
                    .as_ref()
                    .map(|game| game.display_name.clone())
                    .unwrap_or_default();
                let game_executable_label = game
                    .as_ref()
                    .map(|game| game.exe_path.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let launch = group(locale("游戏启动", "Game launch"))
                    .when_some(game.map(|game| game.id), |section, _game_id| {
                        section.child(row(
                            locale("替代可执行文件", "Alternate executable"),
                            format!(
                                "{} · {}",
                                game_label,
                                locale("留空使用默认路径", "Blank uses the default")
                            ),
                            Input::new(&self.settings_fields.executable)
                                .w_full()
                                .h(px(self.typography.control_height()))
                                .into_any_element(),
                            form_narrow,
                        ))
                    })
                    .child(path_info_row(
                        locale("当前可执行文件", "Current executable"),
                        game_executable_label,
                    ))
                    .child(row(
                        locale("附加启动参数", "Additional arguments"),
                        locale("应用于所有游戏。含空格的参数请加双引号。", "Applies to all games. Quote arguments that contain spaces."),
                        Input::new(&self.settings_fields.args)
                            .w_full()
                            .h(px(self.typography.control_height()))
                            .into_any_element(),
                        form_narrow,
                    ));
                let mut general = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(launch);
                for extra_group in self.launch_args_groups(form_narrow, window, cx) {
                    general = general.child(extra_group);
                }
                general.into_any_element()
            }
            SettingsSection::Storage => {
                let (image_used, image_limit) = self.image_cache.read(cx).memory_usage();
                let (translation_used, translation_limit) =
                    crate::settings::translation_cache_memory_usage();
                let (page_used, page_limit) =
                    self.workshop_ui.page_cache_memory_usage(&settings.performance);
                let used = (image_used as u64 + translation_used + page_used) as f64 / 1_048_576.0;
                let limit = (image_limit as u64 + translation_limit + page_limit) / 1_048_576;
                let cache_usage = format!(
                    "{} {used:.1} / {limit} MiB. {}",
                    locale("受管缓存", "Managed caches"),
                    locale("降档会回收可淘汰的内容。", "Lower tiers evict unused content."),
                );
                let memory_cache = group(locale("内存缓存", "Memory cache")).child(row(
                    locale("缓存预算", "Cache budget"),
                    cache_usage,
                    self.settings_dropdown(
                        "setting-performance-memory",
                        Choice::PerformanceMemory,
                        vec![
                            ChoiceOption::new("128 MB", "128"),
                            ChoiceOption::new("256 MB", "256"),
                            ChoiceOption::new("512 MB", "512"),
                        ],
                        window,
                        cx,
                    ),
                    form_narrow,
                ));
                let cover_cache = group(locale("工坊封面缓存", "Workshop cover cache"))
                    .child(row(
                        locale("下载在线封面", "Download online covers"),
                        "",
                        self.settings_switch(
                            "setting-online-images",
                            locale("下载在线封面", "Download online covers"),
                            settings.online_images_enabled,
                            Choice::OnlineImages,
                            cx,
                        ),
                        form_narrow,
                    ))
                    .child(row(
                        locale("保留天数", "Retention in days"),
                        locale("工坊封面 · 1–3650 天", "Workshop covers · 1–3650 days"),
                        Input::new(&self.settings_fields.retention)
                            .w_full()
                            .h(px(self.typography.control_height()))
                            .into_any_element(),
                        form_narrow,
                    ))
                    .child(row(
                        locale("过期封面", "Expired covers"),
                        locale(
                            "仅清理超过保留天数的已下载封面。",
                            "Clear downloaded covers older than the retention period.",
                        ),
                        action_button(
                            "cache-remove-expired",
                            locale("清理过期封面", "Clear expired"),
                            ButtonKind::Ghost,
                            cx.listener(|this, _, _, cx| this.clear_expired_covers(cx)),
                        )
                        .into_any_element(),
                        form_narrow,
                    ))
                    .child(row(
                        locale("全部缓存", "All cached files"),
                        locale(
                            "工坊封面、翻译与在线元数据。",
                            "Workshop covers, translations and online metadata.",
                        ),
                        action_button(
                            "cache-clear-all",
                            locale("清理全部", "Clear all"),
                            ButtonKind::Ghost,
                            cx.listener(|this, _, _, cx| this.clear_all_caches(cx)),
                        )
                        .into_any_element(),
                        form_narrow,
                    ));
                let backup_desc = self
                    .settings
                    .mod_backup_dir
                    .as_ref()
                    .map(|path| middle_ellipsis(&path.to_string_lossy(), PATH_PREVIEW_CHARS + 16))
                    .unwrap_or_else(|| {
                        locale(
                            "留空使用应用默认目录。",
                            "Empty uses the app default directory.",
                        )
                        .to_string()
                    });
                let backup = group(locale("Mod 创作备份", "Mod creation backup"))
                    .child(row(
                        locale("备份目录", "Backup directory"),
                        backup_desc,
                        self.mod_backup_control(cx),
                        form_narrow,
                    ))
                    .child(row(
                        locale("备份缺失时", "When the backup is missing"),
                        locale(
                            "提示（默认）或自动恢复；远端只能恢复已上传的内容。",
                            "Prompt by default or restore automatically; remote can only restore uploaded content.",
                        ),
                        self.settings_segmented(
                            "setting-mod-backup-missing",
                            Choice::ModBackupMissing,
                            vec![
                                ChoiceOption::new(locale("提示", "Prompt"), "prompt"),
                                ChoiceOption::new(locale("自动恢复", "Restore"), "restore"),
                            ],
                            cx,
                        ),
                        form_narrow,
                    ));
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(memory_cache)
                    .child(cover_cache)
                    .child(backup)
                    .into_any_element()
            }
            SettingsSection::Appearance => {
                let mut appearance = group(locale("外观", "Appearance")).child(row(
                    locale("配色", "Colour scheme"),
                    locale(
                        "跟随 Windows 时随系统切换；也可以固定浅色、深色或自定义主题。",
                        "Follow Windows, or pin light, dark or a custom theme.",
                    ),
                    self.settings_dropdown(
                        "setting-appearance",
                        Choice::Appearance,
                        vec![
                            ChoiceOption::new(locale("系统", "System"), "system"),
                            ChoiceOption::new(locale("浅色", "Light"), "light"),
                            ChoiceOption::new(locale("深色", "Dark"), "dark"),
                            ChoiceOption::new(locale("自定义", "Custom"), "custom"),
                        ],
                        window,
                        cx,
                    ),
                    form_narrow,
                ));
                if settings.ui_appearance == "custom" {
                    for child in self.custom_theme_editor(form_narrow, window, cx) {
                        appearance = appearance.child(child);
                    }
                }
                let bg_desc = self
                    .settings
                    .background_image
                    .as_ref()
                    .map(|path| middle_ellipsis(&path.to_string_lossy(), PATH_PREVIEW_CHARS + 16))
                    .unwrap_or_else(|| {
                        locale(
                            "留空则使用游戏自带美术。",
                            "Leave empty to use the game's own artwork.",
                        )
                        .to_string()
                    });
                appearance = appearance
                    .child(row(
                        locale("自定义背景", "Custom background"),
                        bg_desc,
                        self.background_control(cx),
                        form_narrow,
                    ))
                    .child(row(
                        locale("背景填充", "Background fit"),
                        locale("自定义背景的显示方式。", "How the custom background fills the window."),
                        self.settings_dropdown(
                            "setting-background-fit",
                            Choice::BackgroundFit,
                            vec![
                                ChoiceOption::new(locale("覆盖", "Cover"), "cover"),
                                ChoiceOption::new(locale("拉伸", "Fill"), "fill"),
                                ChoiceOption::new(locale("居中", "Center"), "center"),
                                ChoiceOption::new(locale("纯色", "Solid"), "solid"),
                            ],
                            window,
                            cx,
                        ),
                        form_narrow,
                    ));
                let window_group = group(locale("窗口", "Window")).child(row(
                    locale("窗口置顶", "Always on top"),
                    locale("在其他窗口上方显示 PdxNext。", "Keep PdxNext above other windows."),
                    self.settings_switch(
                        "setting-already-on-top",
                        locale("窗口置顶", "Always on top"),
                        settings.window_always_on_top,
                        Choice::AlwaysOnTop,
                        cx,
                    ),
                    form_narrow,
                ));
                let accent_custom = settings.accent_mode == "custom";
                let accent_group = group(locale("强调色", "Accent color"))
                    .child(row(
                        locale("颜色来源", "Color source"),
                        locale(
                            "跟随当前游戏；自定义主题保留主题强调色，选择自定义后可覆盖全局强调色。",
                            "Follow the current game, or use a custom colour. Custom themes keep their own accent unless Custom is selected here.",
                        ),
                        self.settings_segmented(
                            "setting-accent-mode",
                            Choice::AccentMode,
                            vec![
                                ChoiceOption::new(locale("跟随游戏", "Follow game"), "follow_game"),
                                ChoiceOption::new(locale("自定义", "Custom"), "custom"),
                            ],
                            cx,
                        ),
                        form_narrow,
                    ))
                    .when(accent_custom, |group| {
                        group.child(row(
                            locale("强调色", "Accent color"),
                            locale(
                                "用于侧栏高亮、按钮与焦点等全局强调色，选择后立即生效。",
                                "Used for sidebar highlight, buttons and focus accents. Applies immediately.",
                            ),
                            self.accent_color_control(),
                            form_narrow,
                        ))
                    });
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(appearance)
                    .child(accent_group)
                    .child(window_group)
                    .into_any_element()
            }
            SettingsSection::Typography => {
                let typography = group(locale("文字排版", "Text typography"))
                    .child(row(
                        locale("界面密度", "Interface density"),
                        "",
                        self.settings_segmented(
                            "setting-density",
                            Choice::Density,
                            vec![
                                ChoiceOption::new(locale("紧凑", "Compact"), "compact"),
                                ChoiceOption::new(locale("标准", "Standard"), "standard"),
                                ChoiceOption::new(locale("宽松", "Loose"), "loose"),
                            ],
                            cx,
                        ),
                        form_narrow,
                    ))
                    .child(row(
                        locale("正文字号", "Body font size"),
                        locale("留空则跟随界面密度。", "Leave empty to follow the interface density."),
                        self.font_size_control(cx),
                        form_narrow,
                    ))
                    .child(row(
                        locale("界面缩放", "Interface scale"),
                        "",
                        self.settings_dropdown(
                            "setting-font-scale",
                            Choice::FontScale,
                            vec![
                                ChoiceOption::new("75%", "75"),
                                ChoiceOption::new("90%", "90"),
                                ChoiceOption::new("100%", "100"),
                                ChoiceOption::new("110%", "110"),
                                ChoiceOption::new("125%", "125"),
                                ChoiceOption::new("150%", "150"),
                                ChoiceOption::new("175%", "175"),
                                ChoiceOption::new("200%", "200"),
                            ],
                            window,
                            cx,
                        ),
                        form_narrow,
                    ))
                    .child(row(
                        locale("界面字体", "Interface font"),
                        locale("从本机已安装的字体中选择。", "Pick from the fonts installed on this machine."),
                        self.font_control(FontTarget::Interface),
                        form_narrow,
                    ))
                    .child(row(
                        locale("等宽字体", "Monospace font"),
                        locale("用于日志、路径与原始数值。", "Used for logs, paths and raw values."),
                        self.font_control(FontTarget::Monospace),
                        form_narrow,
                    ))
                    .child(row(
                        locale("恢复默认排版", "Reset typography"),
                        locale(
                            "密度、字号、缩放与字体回到初始设置。",
                            "Density, size, scale and family go back to the defaults.",
                        ),
                        action_button(
                            "typography-reset",
                            locale("恢复默认", "Reset"),
                            ButtonKind::Secondary,
                            cx.listener(|this, _, _, cx| this.reset_typography(cx)),
                        )
                        .into_any_element(),
                        form_narrow,
                    ));
                let preview_group = group(locale("字体预览", "Font preview"))
                    .child(self.typography_preview());
                let list_layout = group(locale("列表布局", "List layout"))
                    .child(row(
                        locale("播放集布局", "Playset layout"),
                        locale("窄窗口自动使用单列。", "Narrow windows use a single column."),
                        self.settings_segmented(
                            "setting-playset-layout",
                            Choice::PlaysetLayout,
                            vec![
                                ChoiceOption::new(locale("单列", "Single column"), "single"),
                                ChoiceOption::new(locale("双列", "Two columns"), "two_column"),
                            ],
                            cx,
                        ),
                        form_narrow,
                    ))
                    .child(row(
                        locale("紧凑列表", "Compact lists"),
                        locale("缩小 Mod 库的行高，同屏显示更多条目。", "Use shorter rows in Mod Library to show more items."),
                        self.settings_switch(
                            "setting-compact",
                            locale("紧凑列表", "Compact lists"),
                            settings.compact_lists,
                            Choice::CompactLists,
                            cx,
                        ),
                        form_narrow,
                    ));
                let typography = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(typography)
                    .child(preview_group)
                    .child(list_layout);
                typography.into_any_element()
            }
            SettingsSection::Performance => {
                let performance = group(locale("性能预设与刷新", "Performance preset & refresh"))
                    .child(row(
                        locale("性能预设", "Performance preset"),
                        locale(
                            "组合动画帧率、缓存预算与下载并发。",
                            "Combines foreground/background frame rate, memory and download concurrency.",
                        ),
                        self.settings_dropdown(
                            "setting-performance-preset",
                            Choice::PerformancePreset,
                            vec![
                                ChoiceOption::new(locale("节能", "Saver"), "saver"),
                                ChoiceOption::new(locale("均衡", "Balanced"), "balanced"),
                                ChoiceOption::new(locale("高性能", "High"), "high"),
                                ChoiceOption::new(locale("自定义", "Custom"), "custom"),
                            ],
                            window,
                            cx,
                        ),
                        form_narrow,
                    ))
                    .child(row(
                        locale("恢复默认", "Restore defaults"),
                        locale("回到均衡预设。", "Return to the balanced preset."),
                        action_button(
                            "performance-reset",
                            locale("恢复默认", "Reset"),
                            ButtonKind::Secondary,
                            cx.listener(|this, _, _, cx| {
                                this.apply_performance_choice(
                                    |settings| {
                                        settings
                                            .performance
                                            .apply_preset(PerformancePreset::Balanced)
                                    },
                                    cx,
                                );
                            }),
                        )
                        .into_any_element(),
                        form_narrow,
                    ));
                let performance =
                    self.render_performance_controls(performance, form_narrow, window, cx);
                performance.into_any_element()
            }
            SettingsSection::Network => {
                let network = group(locale("网络与代理", "Network & proxy"))
                    .child(row(
                        locale("代理模式", "Proxy mode"),
                        locale("用于工坊和支持代理的在线请求。", "Applies to Workshop and other requests that support a proxy."),
                        self.settings_segmented(
                            "setting-proxy-mode",
                            Choice::ProxyMode,
                            vec![
                                ChoiceOption::new(locale("直连", "Direct"), "direct"),
                                ChoiceOption::new(locale("系统", "System"), "system"),
                                ChoiceOption::new(locale("手动", "Manual"), "manual"),
                            ],
                            cx,
                        ),
                        form_narrow,
                    ))
                    .when(settings.proxy_mode == "manual", |section| {
                        section.child(row(
                            locale("代理地址", "Proxy address"),
                            locale("例如 http://127.0.0.1:7890", "For example, http://127.0.0.1:7890"),
                            Input::new(&self.settings_input)
                                .w_full()
                                .h(px(self.typography.control_height()))
                                .into_any_element(),
                            form_narrow,
                        ))
                    })
                    .child(row(
                        locale("当前生效", "In effect"),
                        "",
                        styled_text(
                            proxy_status(settings, lang),
                            TextKind::Small,
                            theme::MUTED(),
                            false,
                        )
                        .id("setting-proxy-status")
                        .into_any_element(),
                        form_narrow,
                    ));
                let workshop_mode =
                    crate::settings::WorkshopHostMode::parse(&settings.workshop_host_mode);
                let daemon_apps = self.active_workshop_daemon_apps();
                let workshop_desc = match workshop_mode {
                    crate::settings::WorkshopHostMode::ShortLived => locale(
                        "仅在订阅/取消订阅时短暂调用 Steam，不增加游戏时长、不修改在线状态；下载进度通过本地目录估算，排队或校验阶段可能无精确百分比。",
                        "Calls Steam briefly only when subscribing or unsubscribing. No playtime or status changes. Progress is estimated from local folders.",
                    ),
                    crate::settings::WorkshopHostMode::Persistent => locale(
                        "可获取 Steam 原生实时字节数与精确进度。已知问题：Steam 会将对应游戏显示为「正在运行」并持续累计游玩时长，好友可见；在 Steam 中点「停止游戏」会关闭该后台进程（不影响启动器）。",
                        "Gets live Steam download bytes. Known issues: Steam marks the game as running and accumulates playtime (visible to friends); clicking Stop in Steam terminates the helper process (not the launcher).",
                    ),
                };
                let mut workshop = group(locale("Steam 创意工坊", "Steam Workshop")).child(row(
                    locale("Steam 进程模式", "Steam host mode"),
                    workshop_desc,
                    self.settings_segmented(
                        "setting-workshop-host-mode",
                        Choice::WorkshopHostMode,
                        vec![
                            ChoiceOption::new(
                                locale("短寿命（推荐）", "Short-lived (recommended)"),
                                "short_lived",
                            ),
                            ChoiceOption::new(
                                locale("常驻进程", "Persistent"),
                                "persistent",
                            ),
                        ],
                        cx,
                    ),
                    form_narrow,
                ));
                if workshop_mode == crate::settings::WorkshopHostMode::Persistent
                    || !daemon_apps.is_empty()
                {
                    let status_text = if daemon_apps.is_empty() {
                        locale(
                            "当前没有运行中的常驻进程（发起订阅或查询时按需启动）。",
                            "No persistent helper is currently running (started on demand).",
                        )
                        .to_string()
                    } else {
                        let list = daemon_apps
                            .iter()
                            .map(|id| id.to_string())
                            .collect::<Vec<_>>()
                            .join(", ");
                        format!(
                            "{}: {list}",
                            locale("运行中的常驻进程 AppID", "Running persistent helper AppIDs")
                        )
                    };
                    workshop = workshop.child(row(
                        locale("常驻进程状态", "Persistent helper status"),
                        status_text,
                        action_button(
                            "setting-workshop-daemon-stop",
                            locale("停止常驻进程", "Stop helper processes"),
                            ButtonKind::Secondary,
                            cx.listener(|this, _, _, cx| {
                                this.stop_workshop_daemons(cx);
                                this.notify_toast(
                                    pick(
                                        this.lang,
                                        "已停止 Steam Workshop 常驻进程",
                                        "Stopped persistent Steam Workshop helpers",
                                    ),
                                    Tone::Neutral,
                                    cx,
                                );
                            }),
                        )
                        .into_any_element(),
                        form_narrow,
                    ));
                }
                let downloads = group(locale("下载设置", "Downloads")).child(row(
                    locale("下载并发", "Download concurrency"),
                    locale(
                        "同时进行的工坊与在线图片传输数量（最多 16）。",
                        "Concurrent Workshop and online image transfers, up to 16.",
                    ),
                    self.settings_dropdown(
                        "setting-performance-downloads",
                        Choice::PerformanceDownloads,
                        vec![
                            ChoiceOption::new("3", "3"),
                            ChoiceOption::new("6", "6"),
                            ChoiceOption::new("10", "10"),
                            ChoiceOption::new("16", "16"),
                        ],
                        window,
                        cx,
                    ),
                    form_narrow,
                ));
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(network)
                    .child(workshop)
                    .child(downloads)
                    .into_any_element()
            }
            SettingsSection::Language => {
                let language = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(
                        group(locale("界面语言", "Interface language")).child(row(
                            locale("显示语言", "Display language"),
                            locale(
                                "切换后立即生效并保存。",
                                "Takes effect at once and is saved.",
                            ),
                            self.settings_dropdown(
                                "setting-language",
                                Choice::Language,
                                vec![
                                    ChoiceOption::new("中文", "zh-CN"),
                                    ChoiceOption::new("English", "en-US"),
                                ],
                                window,
                                cx,
                            ),
                            form_narrow,
                        )),
                    )
                    .child(self.translation_group(form_narrow, window, cx));
                language.into_any_element()
            }
            SettingsSection::Shortcuts => self.shortcuts_page(form_narrow, cx),
            SettingsSection::Accounts | SettingsSection::Mcp | SettingsSection::Updates => {
                div().into_any_element()
            }
        };
        self.settings_section(section, body, window, cx)
    }
}
