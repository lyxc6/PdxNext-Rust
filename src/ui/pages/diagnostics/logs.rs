use super::prelude::*;
use gpui_kit::component::alert::Alert;
use super::helpers::*;
use super::model::*;

impl AppView {
    pub(super) fn render_logs(
        &mut self,
        diag: &crate::diagnostics::SystemDiagnostics,
        lang: Lang,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.diagnostics_view.selected_log;
        let typography = theme::typography();
        let type_scale = typography.scale();
        let row_height = log_row_height(&typography);
        let mut file_rows = div()
            .w_full()
            .flex()
            .flex_col();
        if diag.logs.is_empty() {
            file_rows = file_rows.child(
                div().px_4().py_6().child(muted(pick(
                    lang,
                    "未在游戏或应用目录发现 .log 文件。",
                    "No .log files found in game or app folders.",
                ))),
            );
        }
        for (index, log) in diag.logs.iter().enumerate() {
            let is_selected = selected == Some(index);
            let file_name = log
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| log.path.display().to_string());
            let (marker, count_text) = if log.summary.errors > 0 {
                (
                    theme::RED(),
                    format!("{} E · {} W", log.summary.errors, log.summary.warnings),
                )
            } else if log.summary.warnings > 0 {
                (theme::GOLD(), format!("{} W", log.summary.warnings))
            } else {
                (theme::GREEN(), pick(lang, "正常", "Clean").to_string())
            };
            file_rows = file_rows.child(
                div()
                    .id(("diagnostics-log-file", index))
                    .role(gpui_kit::accesskit::Role::Button)
                    .aria_label(file_name.clone())
                    .accessibility_id(format!("diagnostics.log.{index}"))
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_1()
                    .min_h(px(row_height))
                    .border_b_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .when(is_selected, |this| this.bg(gpui::rgb(theme::SELECTED())))
                    .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
                    .cursor_pointer()
                    .tab_index(0)
                    .focus_visible(|style| style.border_color(gpui::rgb(theme::ACCENT_HOVER())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_diagnostic_log(index, cx)
                    }))
                    .child(div().w(px(3.0)).h(px(24.0)).rounded_full().bg(gpui::rgb(marker)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                styled_text(file_name, TextKind::Small, theme::TEXT(), true)
                                    .min_w_0()
                                    .text_ellipsis()
                                    .whitespace_nowrap(),
                            )
                            .child(styled_text(
                                if log.source == "application" {
                                    pick(lang, "应用", "App")
                                } else {
                                    pick(lang, "游戏", "Game")
                                },
                                TextKind::Tiny,
                                theme::MUTED(),
                                false,
                            )),
                    )
                    .child(page_mono(
                        format!("{} · {}", format_size(log.size_bytes), count_text),
                        TextKind::Tiny,
                        theme::MUTED(),
                        false,
                    ))
                    .child(styled_text(
                        if log.truncated {
                            pick(lang, "尾部", "Tail")
                        } else {
                            pick(lang, "完整", "Full")
                        },
                        TextKind::Tiny,
                        theme::MUTED(),
                        false,
                    )),
            );
        }
        file_rows = file_rows.child(
            div().px_3().py_2().child(styled_text(
                format!(
                    "{} {}",
                    diag.logs.len(),
                    pick(lang, "个日志文件", "log files")
                ),
                TextKind::Tiny,
                theme::MUTED(),
                false,
            )),
        );

        let preview = self.render_log_preview(diag, lang, cx);
        if narrow {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_3()
                .child(file_rows.max_h(px(232.0)).overflow_y_scrollbar())
                .child(preview)
                .into_any_element()
        } else {
            let (file_column, preview_column) = log_column_widths(type_scale);
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_start()
                .gap_3()
                .child(div().w(px(file_column)).flex_shrink_0().child(file_rows))
                .child(div().flex_1().min_w(px(preview_column)).child(preview))
                .into_any_element()
        }
    }

    pub(super) fn render_log_preview(
        &mut self,
        diag: &crate::diagnostics::SystemDiagnostics,
        lang: Lang,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.sync_typography();
        let Some(index) = self.diagnostics_view.selected_log else {
            return div()
                .w_full()
                .rounded_md()
                .border_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .bg(gpui::rgb(theme::SURFACE()))
                .p_6()
                .child(muted(pick(
                    lang,
                    "选择日志文件以查看脱敏尾部。",
                    "Pick a log file to inspect its redacted tail.",
                )))
                .into_any_element();
        };
        let Some(info) = diag.logs.get(index) else {
            return div().into_any_element();
        };
        let name = info
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| info.path.display().to_string());
        let filter = self.diagnostics_view.log_filter;
        let follow = self.diagnostics_view.follow;
        let wrap = self.diagnostics_view.wrap;
        let loading = self.diagnostics_view.tail_loading;
        let tail_error = self.diagnostics_view.tail_error.clone();
        let (lines_count, errors, warnings, other, truncated) = match self.diagnostics_view.tail.as_ref() {
            Some(tail) => (
                tail.lines.len(),
                tail.errors,
                tail.warnings,
                tail.other,
                tail.truncated,
            ),
            None => (
                info.summary.lines,
                info.summary.errors,
                info.summary.warnings,
                0,
                true,
            ),
        };
        let count_for = |kind: LogFilter| match kind {
            LogFilter::All => lines_count,
            LogFilter::Error => errors,
            LogFilter::Warning => warnings,
            LogFilter::Other => other,
        };

        let rows = self.diagnostics_view.rows.clone();
        let tail_for_rows = self.diagnostics_view.tail.clone();
        let list_state = self.diagnostics_view.log_list.clone();
        let typography = theme::typography();
        let line_height = log_row_height(&typography);
        let body_size = typography.body();
        let mono_family: SharedString = typography.mono().into();
        let viewport_height = if self.narrow { 380.0 } else { 520.0 };
        let line_number_width = log_line_number_width(typography.scale());
        let body: AnyElement = if let Some(state) = list_state.filter(|_| !rows.is_empty()) {
            list(state, move |index, _, _| {
                let Some(line_index) = rows.get(index).copied() else {
                    return div().into_any_element();
                };
                let Some(tail) = tail_for_rows.as_ref() else {
                    return div().into_any_element();
                };
                let Some(line) = tail.lines.get(line_index) else {
                    return div().into_any_element();
                };
                let number = line_index + 1;
                let color = match line.level {
                    LogFilter::Error => theme::RED(),
                    LogFilter::Warning => theme::GOLD(),
                    _ => theme::TEXT(),
                };
                div()
                    .id(("diagnostics-log-line", number))
                    .w_full()
                    .min_w_0()
                    .min_h(px(line_height))
                    .flex()
                    .flex_row()
                    .when(wrap, |this| this.items_start())
                    .when(!wrap, |this| this.items_center())
                    .gap_2()
                    .px_3()
                    .py_1()
                    .border_b_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .font_family(mono_family.clone())
                    .text_size(px(body_size))
                    .text_color(gpui::rgb(color))
                    .child(
                        div()
                            .w(px(line_number_width))
                            .flex_shrink_0()
                            .text_right()
                            .text_color(gpui::rgb(theme::MUTED()))
                            .child(number.to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(wrap, |this| this.whitespace_normal())
                            .when(!wrap, |this| this.whitespace_nowrap().text_ellipsis())
                            .child(line.text.clone()),
                    )
                    .into_any_element()
            })
            .w_full()
            .h(px(viewport_height))
            .into_any_element()
        } else if loading && self.diagnostics_view.tail.is_none() {
            div()
                .w_full()
                .h(px(viewport_height))
                .flex()
                .items_center()
                .justify_center()
                .child(muted(pick(lang, "正在读取日志尾部…", "Reading log tail…")))
                .into_any_element()
        } else {
            div()
                .w_full()
                .h(px(viewport_height))
                .flex()
                .items_center()
                .justify_center()
            .child(muted(if let Some(error) = tail_error.clone() {
                format!("{} · {error}", pick(lang, "读取日志失败", "Log read failed"))
                } else if self.diagnostics_view.tail.is_some() {
                    pick(lang, "当前筛选没有匹配行", "No lines match this filter").to_string()
                } else {
                    pick(lang, "日志为空或尚未加载", "Log is empty or not loaded yet").to_string()
                }))
                .into_any_element()
        };

        let filter_chip_row = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(segmented_choice(
                "diagnostics-log-filter",
                vec![
                    (
                        format!("{} {}", pick(lang, "全部", "All"), count_for(LogFilter::All)),
                        filter == LogFilter::All,
                    ),
                    (
                        format!(
                            "{} {}",
                            pick(lang, "错误", "Errors"),
                            count_for(LogFilter::Error)
                        ),
                        filter == LogFilter::Error,
                    ),
                    (
                        format!(
                            "{} {}",
                            pick(lang, "警告", "Warnings"),
                            count_for(LogFilter::Warning)
                        ),
                        filter == LogFilter::Warning,
                    ),
                    (
                        format!(
                            "{} {}",
                            pick(lang, "其他", "Other"),
                            count_for(LogFilter::Other)
                        ),
                        filter == LogFilter::Other,
                    ),
                ],
                |this, index, cx| {
                    let filter = match index {
                        1 => LogFilter::Error,
                        2 => LogFilter::Warning,
                        3 => LogFilter::Other,
                        _ => LogFilter::All,
                    };
                    this.set_log_filter(filter, cx);
                },
                cx,
            ))
            .child(
                Toggle::new("diagnostics-log-wrap")
                    .label(pick(lang, "换行", "Wrap"))
                    .checked(wrap)
                    .xsmall()
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.diagnostics_view.wrap = *checked;
                        this.diagnostics_view.rebuild_rows();
                        cx.notify();
                    })),
            )
            .child(
                Toggle::new("diagnostics-log-follow")
                    .label(pick(lang, "跟随尾部", "Follow tail"))
                    .checked(follow)
                    .xsmall()
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        if *checked != this.diagnostics_view.follow {
                            this.toggle_log_follow(cx);
                        }
                    })),
            )
            .child(action_button(
                "diagnostics-log-refresh",
                pick(lang, "重新读取", "Reload tail"),
                ButtonKind::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.reload_diagnostic_log(cx)
                }),
            ));

        let mut panel = div()
            .w_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(styled_text(name, TextKind::Small, theme::TEXT(), true))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        mono_muted(info.path.display().to_string())
                                            .min_w_0()
                                            .text_ellipsis()
                                            .whitespace_nowrap(),
                                    )
                                    .child(
                                        Clipboard::new("diagnostics-copy-log-path")
                                            .value(info.path.display().to_string())
                                            .tooltip(pick(lang, "复制路径", "Copy path"))
                                            .accessibility_label(pick(
                                                lang,
                                                "复制日志路径",
                                                "Copy log path",
                                            ))
                                            .xsmall(),
                                    ),
                            ),
                    )
                    .child(styled_text(
                        if truncated {
                            pick(lang, "尾部片段", "Tail slice")
                        } else {
                            pick(lang, "完整内容", "Complete")
                        },
                        TextKind::Tiny,
                        theme::MUTED(),
                        false,
                    )),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(filter_chip_row),
            );
        if let Some(error) = tail_error.clone() {
            panel = panel.child(div().px_4().pt_2().child(
                Alert::error(
                    "diagnostics-log-tail-error",
                    format!("{} · {error}", pick(lang, "读取日志失败", "Log read failed")),
                )
                .w_full(),
            ));
        }
        if let Some(last_error) = info.summary.last_error.clone() {
            panel = panel.child(
                div().px_4().pt_2().child(styled_text(
                    format!("{} · {}", pick(lang, "最后错误", "Last error"), last_error),
                    TextKind::Tiny,
                    theme::RED(),
                    false,
                )),
            );
        }
        panel
            .child(div().w_full().overflow_hidden().child(body))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .border_t_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(styled_text(
                        pick(
                            lang,
                            "尾部最多读取 256 KiB，自动脱敏代理凭据、Bearer 令牌与 MCP 密钥。",
                            "Reads up to 256 KiB of tail; redacts proxy credentials, bearer tokens and MCP keys.",
                        ),
                        TextKind::Tiny,
                        theme::MUTED(),
                        false,
                    ))
                    .when(loading && self.diagnostics_view.tail.is_some(), |this| {
                        this.child(styled_text(
                            pick(lang, "更新中…", "Updating…"),
                            TextKind::Tiny,
                            theme::ACCENT(),
                            false,
                        ))
                    }),
            )
            .into_any_element()
    }
}
