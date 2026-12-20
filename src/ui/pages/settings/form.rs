use super::prelude::*;
use super::model::*;
use super::helpers::*;


impl AppView {
    /// A switch bound to a settings value.
    pub(super) fn settings_switch(
        &self,
        id: &'static str,
        label: &'static str,
        on: bool,
        choice: Choice,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let weak = cx.weak_entity();
        Switch::new(id)
            .accessibility_label(label)
            .checked(on)
            .color(gpui::rgb(theme::ACCENT()))
            .on_change(move |checked, _, app| {
                let on = *checked;
                let _ = weak.update(app, |this, cx| {
                    if choice == Choice::AlwaysOnTop {
                        this.set_always_on_top(on, cx);
                        return;
                    }
                    if choice.is_performance() {
                        this.apply_performance_toggle(choice, on, cx);
                        return;
                    }
                    this.persist_with_notice(
                        move |settings| write_toggle(settings, choice, on),
                        "设置已保存",
                        "Preference saved",
                        cx,
                    );
                });
            })
            .into_any_element()
    }

    /// The body font size: a stepper that follows the density when empty.
    pub(super) fn font_size_control(&self, cx: &mut Context<Self>) -> AnyElement {
        NumberInput::new(&self.settings_fields.font_size)
            .stepper(true)
            .placeholder(pick(self.lang, "跟随密度", "Follow density"))
            .accessibility_label(pick(self.lang, "正文字号", "Body font size"))
        .w_full()
            .into_any_element()
    }

    /// The file picker and the read-only path of the custom background.
    pub(super) fn background_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let path = self
            .settings
            .background_image
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let shown = if path.is_empty() {
            pick(self.lang, "使用游戏自带美术", "Uses the game's own artwork")
        } else {
            path.as_str()
        };
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(action_button(
                "background-browse",
                pick(self.lang, "选择图片…", "Choose image…"),
                ButtonKind::Secondary,
                cx.listener(|this, _, window, cx| this.pick_background_image(window, cx)),
            ))
            .when(!path.is_empty(), |area| {
                area.child(action_button(
                    "background-clear",
                    pick(self.lang, "清除", "Clear"),
                    ButtonKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.persist_with_notice(
                            |settings| settings.background_image = None,
                            "自定义背景已清除",
                            "Custom background cleared",
                            cx,
                        );
                    }),
                ))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(styled_text(
                        middle_ellipsis(shown, PATH_PREVIEW_CHARS),
                        TextKind::Small,
                        theme::MUTED(),
                        false,
                    )),
            )
            .into_any_element()
    }

    /// The backup directory picker and its read-only path.
    pub(super) fn mod_backup_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let path = self
            .settings
            .mod_backup_dir
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let shown = if path.is_empty() {
            pick(
                self.lang,
                "使用应用默认目录",
                "Uses the app default directory",
            )
        } else {
            path.as_str()
        };
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(action_button(
                "mod-backup-browse",
                pick(self.lang, "选择目录…", "Choose folder…"),
                ButtonKind::Secondary,
                cx.listener(|this, _, window, cx| this.pick_mod_backup_dir(window, cx)),
            ))
            .when(!path.is_empty(), |area| {
                area.child(action_button(
                    "mod-backup-clear",
                    pick(self.lang, "清除", "Clear"),
                    ButtonKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.persist_with_notice(
                            |settings| settings.mod_backup_dir = None,
                            "已恢复默认备份目录",
                            "Default backup directory restored",
                            cx,
                        );
                    }),
                ))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(styled_text(
                        middle_ellipsis(shown, PATH_PREVIEW_CHARS),
                        TextKind::Small,
                        theme::MUTED(),
                        false,
                    )),
            )
            .into_any_element()
    }

    /// One searchable font selector. Its list starts with the system
    /// default, so no separate reset button is needed.
    pub(super) fn font_control(&self, target: FontTarget) -> AnyElement {
        let lang = self.lang;
        let (state, label) = match target {
            FontTarget::Interface => (
                &self.settings_fields.font_interface,
                pick(lang, "界面字体", "Interface font"),
            ),
            FontTarget::Monospace => (
                &self.settings_fields.font_mono,
                pick(lang, "等宽字体", "Monospace font"),
            ),
        };
        Select::new(state)
            .w_full()
            .min_w_0()
            .placeholder(label)
            .search_placeholder(pick(lang, "搜索字体…", "Search fonts…"))
            .menu_width(px(280.))
            .accessibility_label(label)
            .into_any_element()
    }

    /// A live sample of the current typography.
    pub(super) fn typography_preview(&self) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let names = &self.settings_fields.font_names;
        let family = resolve_family(&self.settings.ui_font_family, names);
        let mono_resolved = resolve_mono_family(&self.settings.ui_mono_font_family, names);
        let mono = if mono_resolved.is_empty() {
            theme::FONT_MONO.to_string()
        } else {
            mono_resolved
        };
        let loaded = self.settings_fields.font_names_loaded;
        let interface_family = self.settings.ui_font_family.trim();
        let missing_interface = loaded
            && !interface_family.is_empty()
            && interface_family != theme::FONT_UI
            && !family_installed(interface_family, names);
        let missing_mono = loaded
            && !self.settings.ui_mono_font_family.trim().is_empty()
            && !family_installed(&self.settings.ui_mono_font_family, names);
        let missing = missing_interface || missing_mono;
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .pt_3()
            .border_t_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .child(preview_line(
                "中文正文 English body 0123456789",
                &family,
                typography.body(),
                theme::TEXT(),
                false,
            ))
            .child(preview_line(
                "0123456789 ABCDEF | C:\\Games\\ck3\\ck3.exe",
                &mono,
                typography.table(),
                theme::MUTED(),
                false,
            ))
            .when(missing, |preview| {
                preview.child(styled_text(
                    pick(
                        lang,
                        "所选字体未安装，已回退。",
                        "The chosen font is not installed; fell back.",
                    ),
                    TextKind::Small,
                    theme::MUTED(),
                    false,
                ))
            })
            .into_any_element()
    }
}
