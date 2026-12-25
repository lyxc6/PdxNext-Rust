use super::prelude::*;
use super::helpers::*;

impl AppView {
    /// Environment, proxy, network state and the redacted settings preview.
    pub(super) fn render_environment(
        &self,
        diag: &crate::diagnostics::SystemDiagnostics,
        lang: Lang,
        report_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = &self.diagnostics_view;
        let probe = match (ui.network_probing, ui.network_probe) {
            (true, _) => (
                theme::ACCENT(),
                pick(lang, "正在连接 Steam 社区…", "Connecting to Steam Community…").to_string(),
            ),
            (_, Some(NetworkProbe::Http { status, elapsed_ms })) => (
                theme::GREEN(),
                format!(
                    "{} · HTTP {status} · {elapsed_ms} ms",
                    pick(lang, "网络可达", "Network reachable")
                ),
            ),
            (_, Some(NetworkProbe::Failed(code))) => (
                theme::RED(),
                code.map(|code| {
                    format!(
                        "{} · curl {code}",
                        pick(lang, "网络不可达", "Network unreachable")
                    )
                })
                .unwrap_or_else(|| {
                    pick(
                        lang,
                        "网络不可达 · curl 不可用",
                        "Network unreachable · curl unavailable",
                    )
                    .to_string()
                }),
            ),
            (false, None) => (
                theme::MUTED(),
                pick(lang, "尚未主动探测", "Not probed yet").to_string(),
            ),
        };
        let mut notices = div().w_full().flex().flex_col();
        for (index, entry) in diag.warnings.iter().enumerate() {
            let color = if entry.severity == "warning" {
                theme::GOLD()
            } else {
                theme::ACCENT()
            };
            notices = notices.child(
                div()
                    .id(("diagnostic-entry-warning", index))
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_2()
                    .py_1()
                    .child(div().mt_1().child(dot(color, 6.0)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(styled_text(
                                entry.title.clone(),
                                TextKind::Small,
                                color,
                                false,
                            ))
                            .child(styled_text(
                                entry.detail.clone(),
                                TextKind::Tiny,
                                theme::MUTED(),
                                false,
                            )),
                    ),
            );
        }
        for (index, warning) in self.warning_list().into_iter().enumerate() {
            notices = notices.child(
                div()
                    .id(("diagnostic-warning", index))
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_2()
                    .py_1()
                    .child(div().mt_1().child(dot(theme::GOLD(), 6.0)))
                    .child(
                        styled_text(warning, TextKind::Tiny, theme::GOLD(), false)
                            .flex_1()
                            .min_w_0(),
                    ),
            );
        }

        let mut panel = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(section_head(
                pick(lang, "环境与网络", "Environment & network"),
                Some(action_button(
                    "diagnostics-network-probe",
                    if ui.network_probing {
                        pick(lang, "探测中…", "Probing…")
                    } else {
                        pick(lang, "检测网络", "Test network")
                    },
                    ButtonKind::Secondary,
                    cx.listener(|this, _, _, cx| this.probe_diagnostics_network(cx)),
                )),
            ))
            .child(env_row(
                pick(lang, "代理", "Proxy"),
                diag.proxy_summary.clone(),
                false,
            ))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_3()
                    .py_1()
                    .border_b_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(
                        styled_text(
                            pick(lang, "网络", "Network"),
                            TextKind::Small,
                            theme::MUTED(),
                            false,
                        )
                        .w(px(96.0))
                        .flex_shrink_0(),
                    )
                    .child(div().mt_1().child(dot(probe.0, 6.0)))
                    .child(
                        styled_text(probe.1, TextKind::Small, theme::TEXT(), false)
                            .flex_1()
                            .min_w_0(),
                    ),
            )
            .child(env_row(
                pick(lang, "系统", "System"),
                format!(
                    "{} / {} · {} {} · v{}",
                    diag.system.os,
                    diag.system.arch,
                    diag.system.cpu_threads,
                    pick(lang, "线程", "threads"),
                    diag.system.app_version
                ),
                true,
            ))
            .child(env_row(
                pick(lang, "游戏上下文", "Game context"),
                format!("{} {}", diag.game_count, pick(lang, "个已扫描", "scanned")),
                true,
            ));
        if let Some(path) = report_path {
            let shown = path.display().to_string();
            panel = panel.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .py_1()
                    .border_b_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(
                        styled_text(
                            pick(lang, "最近导出", "Last export"),
                            TextKind::Small,
                            theme::MUTED(),
                            false,
                        )
                        .w(px(96.0))
                        .flex_shrink_0(),
                    )
                    .child(
                        mono_muted(shown.clone())
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .whitespace_nowrap(),
                    )
                    .child(
                        Clipboard::new("diagnostics-copy-report-path")
                            .value(shown)
                            .tooltip(pick(lang, "复制报告路径", "Copy report path"))
                            .accessibility_label(pick(
                                lang,
                                "复制报告路径",
                                "Copy report path",
                            ))
                            .xsmall(),
                    ),
            );
        }
        if !diag.warnings.is_empty() || !self.warning_list().is_empty() {
            panel = panel.child(notices);
        }
        panel = panel.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .pt_1()
                .child(action_button(
                    "diagnostics-toggle-settings",
                    if ui.show_redacted {
                        pick(lang, "收起脱敏配置", "Hide redacted settings")
                    } else {
                        pick(lang, "查看脱敏配置", "Show redacted settings")
                    },
                    ButtonKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.diagnostics_view.show_redacted = !this.diagnostics_view.show_redacted;
                        cx.notify();
                    }),
                ))
                .child(styled_text(
                    pick(
                        lang,
                        "报告会移除本机路径、代理地址、API 密钥和 MCP 访问信息。",
                        "Reports omit local paths, proxy addresses, API keys and MCP access details.",
                    ),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                )),
        );
        if ui.show_redacted {
            panel = panel.child(
                div()
                    .id("diag-settings-redacted")
                    .w_full()
                    .min_w(px(0.0))
                    .max_h(px(220.0))
                    .overflow_x_scroll()
                    .overflow_y_scrollbar()
                    .p_3()
                    .rounded_md()
                    .bg(gpui::rgb(theme::BG()))
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .font_family(theme::typography().mono())
                    .text_size(px(theme::typography().helper()))
                    .text_color(gpui::rgb(theme::MUTED()))
                    .child(diag.settings_redacted_json.clone()),
            );
        }
        panel.into_any_element()
    }
}
