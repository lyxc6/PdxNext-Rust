//! Structured launch option controls and live command-line preview.

use super::helpers::*;
use super::model::*;
use super::prelude::*;
use crate::launch::args::{
    format_command_line_preview, network_option_support, compose_launch_args,
    LaunchArgsSelection, LaunchArgCategory, MUTEX_GROUPS, NETWORK_GROUP, RENDERER_GROUP,
    TOGGLE_ARGS, WINDOW_MODE_GROUP,
};
use crate::ui::shared::{kit_select, kit_select_state, kit_switch};

impl AppView {
    /// Build the settings groups for structured launch parameters, conflict
    /// notices and the live composed command-line preview.
    pub(super) fn launch_args_groups(
        &self,
        form_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let lang = self.lang;
        let zh = !self.settings.is_english();
        let locale = |zh_text: &'static str, en_text: &'static str| pick(lang, zh_text, en_text);
        let game = self.active_game();
        let game_id = game
            .as_ref()
            .map(|game| game.id.as_str())
            .unwrap_or("stellaris");
        let game_label = game
            .as_ref()
            .map(|game| game.display_name.clone())
            .unwrap_or_else(|| locale("未检测到游戏（预览按通用规则）", "No detected game (generic preview)").to_string());
        let exe_path = game
            .as_ref()
            .map(|game| {
                crate::settings::resolve_executable(&self.settings, &game.id, &game.exe_path)
                    .unwrap_or_else(|_| game.exe_path.clone())
            })
            .unwrap_or_default();
        let base_args: Vec<String> = game
            .as_ref()
            .map(|game| game.exe_args.clone())
            .unwrap_or_default();

        // Reflect unsaved-but-valid keystrokes in the args input immediately.
        let raw_extra_text = self.text_field_value(TextField::Args, cx);
        let raw_extra = crate::settings::parse_launch_arguments(&raw_extra_text)
            .unwrap_or_else(|_| self.settings.launch_extra_args.clone().split_whitespace().map(str::to_string).collect());

        let selection = &self.settings.launch_args_selection;
        let composed = compose_launch_args(game_id, &base_args, selection, &raw_extra, false);
        let preview_text = format_command_line_preview(&exe_path, &composed.args);

        // 1. Debug & common toggles group.
        let mut debug_group = group(locale("调试与常用开关", "Debug & common switches"));
        for spec in TOGGLE_ARGS.iter().filter(|spec| spec.category == LaunchArgCategory::Debug) {
            let id_str = spec.id;
            let label = if zh { spec.label_zh } else { spec.label_en };
            let desc = format!("{} · {}", if zh { spec.desc_zh } else { spec.desc_en }, spec.source.label(zh));
            let weak = cx.weak_entity();
            let control = kit_switch(
                format!("setting-launch-arg-{id_str}"),
                label,
                selection.is_toggle_enabled(id_str),
                move |checked, _, app| {
                    let on = *checked;
                    let _ = weak.update(app, |this: &mut AppView, cx| {
                        this.persist_with_notice(
                            move |settings| {
                                settings.launch_args_selection.set_toggle(id_str, on);
                            },
                            "启动参数已更新",
                            "Launch options updated",
                            cx,
                        );
                    });
                },
            );
            debug_group = debug_group.child(row(
                label,
                desc,
                control,
                form_narrow,
            ));
        }

        // 2. Network backend mutual-exclusion group.
        let current_network = selection.choice(NETWORK_GROUP).to_string();
        let network_support = network_option_support(game_id, &current_network);
        let mut network_desc = if zh {
            network_support.note_zh.to_string()
        } else {
            network_support.note_en.to_string()
        };
        network_desc.push_str(&format!(
            " [{}]",
            network_support.source.label(zh)
        ));
        let network_states = vec![
            (locale("默认", "Default").to_string(), current_network.is_empty()),
            ("Steam".to_string(), current_network == "steam"),
            ("Nakama".to_string(), current_network == "nakama"),
        ];
        let network_values = ["", "steam", "nakama"];
        let network_control = div()
            .w_full()
            .min_w_0()
            .child(segmented_choice(
                "setting-launch-network",
                network_states,
                true,
                cx,
                move |this, index, cx| {
                    let Some(value) = network_values.get(index).copied() else {
                        return;
                    };
                    let support = network_option_support(
                        &this.active_game().map(|game| game.id).unwrap_or_default(),
                        value,
                    );
                    if !support.supported {
                        this.notify_toast(
                            support.note_zh,
                            Tone::Gold,
                            cx,
                        );
                        return;
                    }
                    this.persist_with_notice(
                        move |settings| {
                            settings.launch_args_selection.set_choice(NETWORK_GROUP, value);
                        },
                        "联机后端已更新",
                        "Network backend updated",
                        cx,
                    );
                },
            ))
            .into_any_element();
        let network_group = group(locale("联机后端（互斥）", "Network backend (exclusive)")).child(row(
            locale("联机后端", "Backend"),
            network_desc,
            network_control,
            form_narrow,
        ));

        // 3. Renderer (dropdown, 5 options) and window mode (segmented, 4 options) + vsync.
        let render_group_spec = &MUTEX_GROUPS[1];
        let current_render = selection.choice(RENDERER_GROUP).to_string();
        let render_items: Vec<SelectOption> = render_group_spec
            .options
            .iter()
            .map(|option| {
                SelectOption::new(option.value, if zh { option.label_zh } else { option.label_en })
            })
            .collect();
        let render_control = kit_select(&kit_select_state(
            &self.selects,
            "setting-launch-renderer",
            render_items,
            Some(current_render.clone()),
            window,
            cx,
            move |value, this, _, cx| {
                this.persist_with_notice(
                    move |settings| {
                        settings.launch_args_selection.set_choice(RENDERER_GROUP, &value);
                    },
                    "渲染后端已更新",
                    "Render backend updated",
                    cx,
                );
            },
        ))
        .id("setting-launch-renderer")
        .w_full()
        .min_w_0()
        .accessibility_label(locale("渲染后端", "Render backend"))
        .into_any_element();

        let current_window = selection.choice(WINDOW_MODE_GROUP).to_string();
        let window_spec = MUTEX_GROUPS
            .iter()
            .find(|spec| spec.key == WINDOW_MODE_GROUP)
            .expect("window mode group");
        let window_states = window_spec
            .options
            .iter()
            .map(|option| (if zh { option.label_zh } else { option.label_en }.to_string(), option.value == current_window))
            .collect();
        let window_values: Vec<&'static str> = window_spec.options.iter().map(|option| option.value).collect();
        let window_control = div()
            .w_full()
            .min_w_0()
            .child(segmented_choice(
                "setting-launch-window-mode",
                window_states,
                true,
                cx,
                move |this, index, cx| {
                    if let Some(value) = window_values.get(index).copied() {
                        this.persist_with_notice(
                            move |settings| {
                                settings.launch_args_selection.set_choice(WINDOW_MODE_GROUP, value);
                            },
                            "窗口模式已更新",
                            "Window mode updated",
                            cx,
                        );
                    }
                },
            ))
            .into_any_element();

        let mut display_group = group(locale("显示与渲染", "Display & rendering"))
            .child(row(
                locale("渲染后端", "Render backend"),
                format!("{} [{}]", locale("互斥：默认 / DX11 / DX12 / Vulkan / OpenGL。", "Exclusive: default / DX11 / DX12 / Vulkan / OpenGL."), render_group_spec.source.label(zh)),
                render_control,
                form_narrow,
            ))
            .child(row(
                locale("窗口模式", "Window mode"),
                locale("互斥：默认 / 窗口化 / 无边框 / 全屏。", "Exclusive: default / windowed / borderless / fullscreen."),
                window_control,
                form_narrow,
            ));

        for spec in TOGGLE_ARGS.iter().filter(|spec| spec.category == LaunchArgCategory::Display) {
            let id_str = spec.id;
            let label = if zh { spec.label_zh } else { spec.label_en };
            let weak = cx.weak_entity();
            let control = kit_switch(
                format!("setting-launch-arg-{id_str}"),
                label,
                selection.is_toggle_enabled(id_str),
                move |checked, _, app| {
                    let on = *checked;
                    let _ = weak.update(app, |this: &mut AppView, cx| {
                        this.persist_with_notice(
                            move |settings| {
                                settings.launch_args_selection.set_toggle(id_str, on);
                            },
                            "启动参数已更新",
                            "Launch options updated",
                            cx,
                        );
                    });
                },
            );
            display_group = display_group.child(row(
                label,
                format!("{} [{}]", if zh { spec.desc_zh } else { spec.desc_en }, spec.source.label(zh)),
                control,
                form_narrow,
            ));
        }

        // 4. Live preview + conflict warnings.
        let mut preview_col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .px_4()
            .py_3()
            .rounded(px(8.0))
            .bg(gpui::rgb(theme::SURFACE()))
            .border_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(styled_text(locale("合成后命令行预览", "Composed command-line preview"), TextKind::Body, theme::TEXT(), true).id("launch-args-preview-title"))
                    .child(action_button(
                        "launch-args-reset-structured",
                        locale("清空勾选项", "Reset toggles"),
                        ButtonKind::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.persist_with_notice(
                                |settings| settings.launch_args_selection = LaunchArgsSelection::default(),
                                "已重置结构化启动参数",
                                "Structured launch options reset",
                                cx,
                            );
                        }),
                    )),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px_3()
                    .py_2()
                    .rounded(px(6.0))
                    .bg(gpui::rgb(theme::BG()))
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(
                        styled_text(preview_text, TextKind::Small, theme::TEXT(), false)
                            .id("launch-args-preview-value")
                            .font_family(theme::typography().mono().to_string()),
                    ),
            )
            .child(
                styled_text(
                    format!(
                        "{}：{game_label} · {}{}",
                        locale("作用范围", "Scope"),
                        locale("基础参数保留", "base args preserved"),
                        if base_args.is_empty() {
                            " —".to_string()
                        } else {
                            format!(" {}", base_args.join(" "))
                        }
                    ),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                )
                .id("launch-args-preview-note"),
            );

        for (index, warning) in composed.warnings.iter().enumerate() {
            preview_col = preview_col.child(
                styled_text(warning.clone(), TextKind::Small, theme::GOLD(), false)
                    .id(format!("launch-args-conflict-{index}")),
            );
        }
        for (index, note) in composed.notes.iter().enumerate() {
            preview_col = preview_col.child(
                styled_text(note.clone(), TextKind::Small, theme::MUTED(), false)
                    .id(format!("launch-args-note-{index}")),
            );
        }

        vec![
            debug_group.into_any_element(),
            network_group.into_any_element(),
            display_group.into_any_element(),
            preview_col.into_any_element(),
        ]
    }
}
