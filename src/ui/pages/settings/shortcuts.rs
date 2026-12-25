//! Settings -> Shortcuts page: record, clear, reset and conflict-check global keybindings.

use super::helpers::*;
use super::prelude::*;
use crate::settings::{format_keybinding_label, keybinding_from_keystroke, ShortcutAction};

pub(crate) fn shortcut_title(action: ShortcutAction, lang: Lang) -> &'static str {
    match action {
        ShortcutAction::Refresh => pick(lang, "刷新当前页面", "Refresh current page"),
        ShortcutAction::FocusSearch => pick(lang, "聚焦搜索框", "Focus search box"),
        ShortcutAction::ToggleSidebar => pick(lang, "收起 / 展开侧栏", "Toggle sidebar"),
        ShortcutAction::OpenSettings => pick(lang, "打开设置", "Open settings"),
        ShortcutAction::GoHome => pick(lang, "切换至「当前游戏」", "Go to Current game"),
        ShortcutAction::GoLibrary => pick(lang, "切换至「游戏库」", "Go to Library"),
        ShortcutAction::GoPlaysets => pick(lang, "切换至「播放集」", "Go to Playsets"),
        ShortcutAction::GoModLibrary => pick(lang, "切换至「Mod 库」", "Go to Mod library"),
        ShortcutAction::GoWorkshop => pick(lang, "切换至「创意工坊」", "Go to Workshop"),
        ShortcutAction::GoDownloads => pick(lang, "切换至「下载管理」", "Go to Downloads"),
    }
}

fn shortcut_description(action: ShortcutAction, lang: Lang) -> &'static str {
    match action {
        ShortcutAction::Refresh => pick(
            lang,
            "Mod 库重新扫描本地与工坊 Mod（不影响播放集）；创意工坊 / Paradox Mods 刷新当前页。",
            "Rescan local and Workshop mods in Mod Library (playsets unchanged); reload the current page in Workshop / Paradox Mods.",
        ),
        ShortcutAction::FocusSearch => pick(
            lang,
            "将焦点移到当前页的搜索输入框（Mod 库、创意工坊、Paradox Mods）。",
            "Focus the search box on the active page (Mod Library, Workshop, Paradox Mods).",
        ),
        ShortcutAction::ToggleSidebar => pick(
            lang,
            "切换左侧导航栏的展开或收起状态。",
            "Collapse or expand the left navigation sidebar.",
        ),
        ShortcutAction::OpenSettings => pick(
            lang,
            "跳转到设置页。",
            "Jump to Settings.",
        ),
        ShortcutAction::GoHome => pick(lang, "跳转到首页 / 当前游戏。", "Jump to Home / Current game."),
        ShortcutAction::GoLibrary => pick(lang, "跳转到游戏库。", "Jump to Library."),
        ShortcutAction::GoPlaysets => pick(lang, "跳转到播放集。", "Jump to Playsets."),
        ShortcutAction::GoModLibrary => pick(lang, "跳转到 Mod 库。", "Jump to Mod Library."),
        ShortcutAction::GoWorkshop => pick(lang, "跳转到创意工坊。", "Jump to Workshop."),
        ShortcutAction::GoDownloads => pick(lang, "跳转到下载管理。", "Jump to Downloads."),
    }
}

impl AppView {
    pub(super) fn shortcuts_page(&self, form_narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let locale = |zh, en| pick(lang, zh, en);
        let recording = self.recording_shortcut;

        let mut general = group(locale("通用", "General"));
        let mut navigation = group(locale("页面跳转", "Navigation"));
        for action in ShortcutAction::ALL {
            let row_el = self.shortcut_row(action, recording == Some(action), form_narrow, cx);
            if action.is_navigation() {
                navigation = navigation.child(row_el);
            } else {
                general = general.child(row_el);
            }
        }

        let reserved = group(locale("系统保留", "System reserved")).child(row(
            locale("关闭弹窗 / 收起侧栏", "Close overlay / collapse sidebar"),
            locale(
                "关闭当前确认框或通知；没有浮层时收起侧栏。系统保留，不可修改。",
                "Close the active dialog or toast, or collapse the sidebar when none is open. Reserved.",
            ),
            styled_text("Esc", TextKind::Body, theme::MUTED(), true).into_any_element(),
            form_narrow,
        ));

        let header = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(styled_text(
                locale(
                    "点击键位按钮后直接按下组合键即可修改；按 Esc 取消录制。",
                    "Click a binding button and press the desired keys to change it; press Esc to cancel.",
                ),
                TextKind::Small,
                theme::MUTED(),
                false,
            ))
            .child(action_button(
                "shortcuts-reset-all",
                locale("全部恢复默认", "Reset all"),
                ButtonKind::Secondary,
                cx.listener(|this, _, _, cx| {
                    this.persist_quiet(|settings| {
                        settings.keybindings = crate::settings::KeybindingsSettings::default();
                    }, cx);
                    this.recording_shortcut = None;
                    this.shortcut_error = None;
                    cx.notify();
                }),
            ));

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_6()
            .child(header)
            .when_some(self.shortcut_error.as_ref(), |col, err| {
                col.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(theme::SURFACE()))
                        .border_1()
                        .border_color(rgb(theme::RED()))
                        .child(styled_text(err.clone(), TextKind::Small, theme::RED(), false)),
                )
            })
            .child(general)
            .child(navigation)
            .child(reserved)
            .into_any_element()
    }

    fn shortcut_row(
        &self,
        action: ShortcutAction,
        is_recording: bool,
        form_narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let current = self.settings.keybindings.get(action);
        let formatted = format_keybinding_label(current);
        let label = if is_recording {
            pick(lang, "请按键…", "Press keys…").to_string()
        } else if formatted.is_empty() {
            pick(lang, "未设置", "Unbound").to_string()
        } else {
            formatted
        };
        let is_default = current == action.default_binding();
        let controls = div()
            .flex()
            .items_center()
            .gap_2()
            .child(action_button(
                format!("shortcut-bind-{}", action.id()),
                label,
                if is_recording {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Secondary
                },
                cx.listener(move |this, _, window, cx| {
                    this.shortcut_error = None;
                    this.recording_shortcut = if this.recording_shortcut == Some(action) {
                        None
                    } else {
                        Some(action)
                    };
                    this.root_focus.focus(window, cx);
                    cx.notify();
                }),
            ))
            .when(!current.is_empty(), |box_el| {
                box_el.child(action_button(
                    format!("shortcut-clear-{}", action.id()),
                    pick(lang, "清除", "Clear"),
                    ButtonKind::Ghost,
                    cx.listener(move |this, _, _, cx| {
                        this.persist_quiet(|settings| {
                            settings.keybindings.set(action, String::new());
                        }, cx);
                        this.recording_shortcut = None;
                        this.shortcut_error = None;
                        cx.notify();
                    }),
                ))
            })
            .when(!is_default, |box_el| {
                box_el.child(action_button(
                    format!("shortcut-reset-{}", action.id()),
                    pick(lang, "重置", "Reset"),
                    ButtonKind::Ghost,
                    cx.listener(move |this, _, _, cx| {
                        this.persist_quiet(|settings| {
                            settings.keybindings.reset_action(action);
                        }, cx);
                        this.recording_shortcut = None;
                        this.shortcut_error = None;
                        cx.notify();
                    }),
                ))
            })
            .into_any_element();

        row(
            shortcut_title(action, lang),
            shortcut_description(action, lang),
            controls,
            form_narrow,
        )
        .into_any_element()
    }

    pub(crate) fn handle_shortcut_recording(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(action) = self.recording_shortcut else {
            return false;
        };
        let key = event.keystroke.key.as_str();
        if key.eq_ignore_ascii_case("escape") {
            self.recording_shortcut = None;
            self.shortcut_error = None;
            cx.notify();
            return true;
        }
        let mods = &event.keystroke.modifiers;
        let Some(normalized) =
            keybinding_from_keystroke(key, mods.control, mods.alt, mods.shift, mods.platform)
        else {
            return true;
        };
        if let Some(conflict) = self.settings.keybindings.find_conflict(action, &normalized) {
            let formatted = format_keybinding_label(&normalized);
            let name = shortcut_title(conflict, self.lang);
            self.shortcut_error = Some(match self.lang {
                Lang::Zh => format!("「{formatted}」已被「{name}」占用，请换一个按键。"),
                Lang::En => format!("{formatted} is already bound to {name}. Choose another key."),
            });
            cx.notify();
            return true;
        }
        self.persist_quiet(|settings| {
            settings.keybindings.set(action, normalized);
        }, cx);
        self.recording_shortcut = None;
        self.shortcut_error = None;
        cx.notify();
        true
    }
}
