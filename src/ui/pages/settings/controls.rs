use crate::ui::shared::kit_select;
use super::prelude::*;
use super::model::*;
use super::theme_model::*;
use super::helpers::*;


impl AppView {
    /// A dropdown for an enumeration of settings values, built on GPUI Kit `Select`.
    pub(super) fn settings_dropdown(
        &self,
        id: &'static str,
        choice: Choice,
        options: Vec<ChoiceOption>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.choice_value(choice);
        let items: Vec<SelectOption> = options
            .iter()
            .map(|option| SelectOption::new(option.value, option.label))
            .collect();
        let selected = options
            .iter()
            .find(|option| option.value == active)
            .map(|option| option.value.to_string());
        let values: Vec<&'static str> = options.iter().map(|option| option.value).collect();
        kit_select(&kit_select_state(&self.selects, id, items, selected, window, cx, move |value, this, _, cx| {
            if let Some(chosen) = values.iter().copied().find(|candidate| *candidate == value) {
                this.apply_choice(choice, chosen, cx);
            }
        })).id(id)
        .w_full()
        .min_w_0()
        .into_any_element()
    }

    /// A segmented control for a short, exclusive set of settings values.
    ///
    /// Delegates to the shared `segmented_choice` wrapper so settings, the
    /// library and diagnostics share one official Kit control, one accent
    /// selection colour and one control height.
    pub(super) fn settings_segmented(
        &self,
        id: &'static str,
        choice: Choice,
        options: Vec<ChoiceOption>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.choice_value(choice);
        let states = options
            .iter()
            .map(|option| (option.label.to_string(), option.value == active))
            .collect();
        let values: Vec<&'static str> = options.iter().map(|option| option.value).collect();
        div()
            .w_full()
            .min_w_0()
            .child(segmented_choice(id, states, true, cx, move |this, index, cx| {
                if let Some(value) = values.get(index).copied() {
                    this.apply_choice(choice, value, cx);
                }
            }))
            .into_any_element()
    }

    /// Rows of the custom theme editor, appended to the appearance group.
    pub(super) fn custom_theme_editor(
        &self,
        narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let lang = self.lang;
        let locale = |zh, en| pick(lang, zh, en);
        let mut children = Vec::new();
        if self.settings_fields.theme_busy {
            children.push(
                div()
                    .w_full()
                    .py_2()
                    .child(
                        styled_text(
                            locale("正在读取或保存主题…", "Loading or saving themes…"),
                            TextKind::Small,
                            theme::MUTED(),
                            false,
                        )
                        .id("settings-theme-busy"),
                    )
                    .into_any_element(),
            );
        }
        if let Some(error) = &self.settings_fields.theme_error {
            children.push(
                div()
                    .w_full()
                    .py_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        styled_text(
                            error.clone(),
                            TextKind::Small,
                            theme::RED(),
                            false,
                        )
                        .id("settings-theme-error"),
                    )
                    .child(action_button(
                        "theme-retry",
                        locale("重试", "Retry"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.retry_theme_load(cx)),
                    ))
                    .into_any_element(),
            );
        }
        children.push(
            row(
                locale("主题", "Theme"),
                locale("从已保存的主题中选择。", "Pick a saved theme."),
                self.theme_picker(window, cx),
                narrow,
            )
            .into_any_element(),
        );
        children.push(
            row(
                locale("名称", "Name"),
                "",
                Input::new(&self.settings_fields.theme_name)
                    .w_full()
                    .h(px(32.))
                    .into_any_element(),
                narrow,
            )
            .into_any_element(),
        );
        for token in ThemeToken::ALL {
            children.push(
                row(
                    token.label(lang),
                    "",
                    self.theme_color_control(token),
                    narrow,
                )
                .into_any_element(),
            );
        }
        children.push(
            div()
                .w_full()
                .py_2()
                .child(self.theme_preview())
                .into_any_element(),
        );
        if let Some(warnings) = self.theme_warnings() {
            children.push(warnings);
        }
        children.push(
            div()
                .w_full()
                .flex()
                .justify_end()
                .gap_2()
                .py_2()
                .child(action_button(
                    "theme-undo",
                    locale("撤销", "Undo"),
                    ButtonKind::Ghost,
                    cx.listener(|this, _, window, cx| this.undo_theme_draft(window, cx)),
                ))
                .child(action_button(
                    "theme-save",
                    locale("保存主题", "Save theme"),
                    ButtonKind::Primary,
                    cx.listener(|this, _, _, cx| this.save_theme_draft(cx)),
                ))
                .into_any_element(),
        );
        children
    }

    /// The saved-theme picker plus create, duplicate and delete actions.
    pub(super) fn theme_picker(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let items: Vec<SelectOption> = self
            .settings_fields
            .themes
            .iter()
            .map(|theme| SelectOption::new(theme.id.clone(), theme.name.clone()))
            .collect();
        let selected = self.settings_fields.selected_theme.clone();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                kit_select(&kit_select_state(
                    &self.selects,
                    "setting-custom-theme",
                    items,
                    selected,
                    window,
                    cx,
                    move |id, this, _, cx| {
                        this.select_theme(id, cx);
                    },
                )).id("setting-custom-theme")
                .w_full()
                .min_w_0()
                .placeholder(pick(lang, "未选择", "None"))
                .accessibility_label(pick(lang, "主题", "Theme")),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(action_button(
                        "theme-new",
                        pick(lang, "新建", "New"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.create_theme(false, cx)),
                    ))
                    .child(action_button(
                        "theme-duplicate",
                        pick(lang, "复制", "Duplicate"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.create_theme(true, cx)),
                    ))
                    .when(self.settings_fields.themes.len() > 1, |row| {
                        row.child(action_button(
                            "theme-delete",
                            pick(lang, "删除", "Delete"),
                            ButtonKind::Danger,
                            cx.listener(|this, _, _, cx| this.delete_theme(cx)),
                        ))
                    }),
            )
            .into_any_element()
    }

    /// One colour swatch plus its HEX field.
    pub(super) fn theme_color_control(&self, token: ThemeToken) -> AnyElement {
        ColorSelect::new(&self.settings_fields.theme_pickers[&token])
            .h(px(self.typography.control_height()))
            .w_full()
            .accessibility_label(token.label(self.lang))
            .into_any_element()
    }

    /// Colour control for the global accent colour.
    pub(super) fn accent_color_control(&self) -> AnyElement {
        ColorSelect::new(&self.settings_fields.accent_picker)
            .h(px(self.typography.control_height()))
            .w_full()
            .accessibility_label(pick(self.lang, "强调色", "Accent color"))
            .into_any_element()
    }

    /// A small mock of the shell painted with the draft colours.
    pub(super) fn theme_preview(&self) -> AnyElement {
        let Some(theme) = &self.settings_fields.theme_draft else {
            return div()
                .w_full()
                .child(
                    styled_text(
                        pick(
                            self.lang,
                            "新建或选择一个主题后显示预览。",
                            "Create or pick a theme to preview it.",
                        ),
                        TextKind::Small,
                        theme::MUTED(),
                        false,
                    )
                    .id("settings-theme-preview-empty"),
                )
                .into_any_element();
        };
        let color = |token: ThemeToken| parse_theme_color(token.color(theme)).unwrap_or(0);
        let background = color(ThemeToken::Background);
        let sidebar = color(ThemeToken::Sidebar);
        let card = color(ThemeToken::Card);
        let text = color(ThemeToken::Text);
        let muted = color(ThemeToken::SecondaryText);
        let accent = color(ThemeToken::Accent);
        let border = color(ThemeToken::Border);
        div()
            .w_full()
            .h(px(132.))
            .rounded_md()
            .border_1()
            .border_color(gpui::rgb(border))
            .bg(gpui::rgb(background))
            .overflow_hidden()
            .flex()
            .child(
                div()
                    .w(px(132.))
                    .h_full()
                    .flex_shrink_0()
                    .bg(gpui::rgb(sidebar))
                    .border_r_1()
                    .border_color(gpui::rgb(border))
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(Label::new("PdxNext").id("settings-theme-preview-brand").text_color(gpui::rgb(text)))
                    .child(
                        Label::new(pick(self.lang, "常规", "General"))
                            .id("settings-theme-preview-nav")
                            .text_color(gpui::rgb(muted)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        Label::new("Aa 中文 English 0123")
                            .id("settings-theme-preview-sample")
                            .text_color(gpui::rgb(text)),
                    )
                    .child(
                        Label::new(pick(
                            self.lang,
                            "次要说明文字",
                            "Secondary text",
                        ))
                        .id("settings-theme-preview-secondary")
                        .text_color(gpui::rgb(muted)),
                    )
                    .child(
                        div()
                            .h(px(26.))
                            .w(px(96.))
                            .rounded_md()
                            .bg(gpui::rgb(accent))
                            .child(
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(Label::new(pick(
                                        self.lang,
                                        "主操作",
                                        "Primary",
                                    ))
                                    .id("settings-theme-preview-primary")
                                    .text_color(gpui::rgb(text))),
                            ),
                    )
                    .child(
                        div()
                            .h(px(24.))
                            .w_full()
                            .rounded_sm()
                            .bg(gpui::rgb(card)),
                    ),
            )
            .into_any_element()
    }

    /// The low-contrast reminder under the preview.
    pub(super) fn theme_warnings(&self) -> Option<AnyElement> {
        let theme = self.settings_fields.theme_draft.as_ref()?;
        let warnings = theme_contrast_warnings(theme);
        if warnings.is_empty() {
            return None;
        }
        let lang = self.lang;
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .py_2()
                .child(
                    styled_text(
                        pick(lang, "对比度提醒", "Contrast check"),
                        TextKind::Small,
                        theme::TEXT(),
                        true,
                    )
                    .id("settings-theme-warnings-title"),
                )
                .children(warnings.into_iter().enumerate().map(move |(index, warning)| {
                    styled_text(
                        format!(
                            "{} · {:.1}:1 < {:.1}:1",
                            pick(lang, warning.pair.0, warning.pair.1),
                            warning.ratio,
                            warning.minimum
                        ),
                        TextKind::Small,
                        theme::RED(),
                        false,
                    )
                    .id(format!("settings-theme-warning-{index}"))
                }))
                .into_any_element(),
        )
    }
}
