use super::prelude::*;
use super::model::*;
use super::helpers::*;

impl AppView {
    /// The motion resolution for the crash page: the persisted interface
    /// motion setting together with the platform reduced-motion flag.
    pub(super) fn motion_resolution(&self, cx: &Context<Self>) -> motion::MotionResolution {
        motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        )
    }

    pub(in crate::ui::pages) fn render_crash_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let game = self.active_game();
        let head = page_heading(
            "",
            pick(lang, "诊断", "Diagnostics"),
            pick(
                lang,
                "崩溃包与当前日志，按证据定位疑似 Mod。",
                "Crash bundles and live logs, with mods located from the evidence.",
            ),
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .when(game.is_some(), |head| {
                    head.child(action_button(
                        "crash-refresh",
                        pick(lang, "刷新记录", "Refresh records"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.refresh_crash(cx)),
                    ))
                }),
        );
        let body = if game.is_none() {
            self.no_game_empty(cx)
        } else if self.crash_page.scanning {
            loading_state(pick(lang, "正在查找崩溃记录…", "Finding crash records…"))
                .into_any_element()
        } else if let Some(error) = &self.crash_page.error {
            error_state(
                pick(lang, "无法读取崩溃记录", "Could not read crash records"),
                error.clone(),
                Some(action_button(
                    "crash-retry",
                    pick(lang, "重试", "Retry"),
                    ButtonKind::Primary,
                    cx.listener(|this, _, _, cx| this.refresh_crash(cx)),
                )),
            )
            .into_any_element()
        } else if self.crash_page.records.is_empty() {
            empty_state(
                "◌",
                pick(lang, "没有崩溃记录", "No crash records"),
                pick(
                    lang,
                    "游戏还没有写出崩溃包或日志。游戏崩溃后再次打开此页面即可看到记录。",
                    "The game has not written a crash bundle or logs yet. Reopen this page after the game crashes.",
                ),
                None,
            )
            .into_any_element()
        } else {
            self.crash_body(cx)
        };
        self.page_shell(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_3()
                .child(head)
                .child(self.crash_tabs(cx))
                .child(body)
                .into_any_element(),
        )
    }

    /// Compact record bar, first-screen summary, section tabs and one panel.
    pub(super) fn crash_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(index) = self.crash_page.selected else {
            return div().into_any_element();
        };
        let Some(record) = self.crash_page.records.get(index) else {
            return div().into_any_element();
        };
        let mut body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.crash_record_bar(record, cx));
        if let Some(preview) = &self.crash_page.preview {
            body = body.child(self.crash_preview(preview, cx));
        }
        match &self.crash_page.analysis {
            Some(report) => body
                .child(self.crash_summary(report, record, cx))
                .child(self.crash_panel_nav(cx))
                .child(self.crash_panel_transition(self.crash_panel(report, record, cx), cx))
                .into_any_element(),
            None => body
                .child(
                    loading_state(pick(self.lang, "正在分析此记录…", "Analyzing this record…"))
                        .into_any_element(),
                )
                .into_any_element(),
        }
    }

    fn crash_record_bar(&self, record: &CrashRecord, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let directory = record.directory.clone().or_else(|| {
            record
                .logs
                .first()
                .and_then(|log| log.path.parent())
                .map(Path::to_path_buf)
        });
        let selected = self.crash_page.selected.unwrap_or(0);
        let weak = cx.weak_entity();
        let records = self.crash_page.records.clone();
        let picker_label = format!(
            "{} · {}",
            crash_record_name(record, lang),
            short_time(&record.modified)
        );
        let picker = crate::ui::shared::kit_button("crash-record-picker", crate::ui::shared::ButtonKind::Secondary)
            .compact()
            .tab_stop(true)
            .icon(IconName::ChevronDown)
            .label(ellipsize(&picker_label, 48))
            .tooltip(picker_label)
            .accessibility_label(pick(lang, "选择崩溃记录", "Choose crash record"))
            .dropdown_menu_with_anchor(gpui::Anchor::BottomLeft, move |menu, _, _| {
                let mut menu = menu;
                for (index, item) in records.iter().enumerate() {
                    let name = crash_record_name(item, lang);
                    let stamp = short_time(&item.modified);
                    let label = if stamp.is_empty() {
                        name
                    } else {
                        format!("{name} · {stamp}")
                    };
                    let prefix = if index == selected { "• " } else { "" };
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(format!("{prefix}{label}")).on_click(
                            move |_, _, app| {
                                let _ = weak.update(app, |this, cx| {
                                    this.analyze_crash_record(index, cx)
                                });
                            },
                        ),
                    );
                }
                menu
            });
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(picker)
                    .when_some(directory.clone(), |row, dir| {
                        let text = dir.to_string_lossy().replace('\\', "/");
                        let full = text.clone();
                        row.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .id("crash-record-path")
                                        .min_w_0()
                                        .flex_1()
                                        .overflow_hidden()
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(short_hint(full.clone())).build(window, cx)
                                        })
                                        .child(
                                            mono_muted(ellipsize(&text, PATH_CHARS))
                                                .min_w_0()
                                                .whitespace_nowrap()
                                                .text_ellipsis(),
                                        ),
                                )
                                .child(action_button(
                                    "crash-copy-path",
                                    pick(lang, "复制路径", "Copy path"),
                                    ButtonKind::Ghost,
                                    cx.listener(move |this, _, _, cx| {
                                        this.copy_crash_text(
                                            text.clone(),
                                            pick(this.lang, "路径已复制", "Path copied"),
                                            cx,
                                        )
                                    }),
                                )),
                        )
                    })
                    .when_some(directory, |row, dir| {
                        row.child(action_button(
                            "crash-record-folder",
                            pick(lang, "打开记录目录", "Open record folder"),
                            ButtonKind::Ghost,
                            cx.listener(move |this, _, _, cx| this.open_crash_folder(&dir, cx)),
                        ))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(tiny(match record.kind {
                        RecordKind::CrashBundle => {
                            pick(lang, "崩溃包记录", "Crash bundle record")
                        }
                        RecordKind::CurrentLogs => {
                            pick(lang, "当前日志记录", "Current logs record")
                        }
                    }))
                    .child(tiny(format!(
                        "{} {}",
                        record.logs.len(),
                        pick(lang, "个文件", "files")
                    ))),
            )
            .into_any_element()
    }

    /// The first screen: a compact, evidence-only conclusion. It never claims
    /// the absence of a crash and marks unobservable facts as unknown.
    fn crash_summary(
        &self,
        report: &RecordAnalysis,
        record: &CrashRecord,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let runtime = self.crash_page.runtime.as_ref();
        let verdict = crash_conclusion(report, record, runtime, lang);
        let suspects = collect_suspects(report);
        let direct = report
            .evidence
            .iter()
            .filter(|item| item.strength == EvidenceStrength::Direct)
            .count();
        let corroborated = report
            .evidence
            .iter()
            .filter(|item| item.strength == EvidenceStrength::Corroborated)
            .count();
        let suspect_names = if suspects.is_empty() {
            pick(lang, "未知（未匹配到 Mod）", "Unknown (no matching mod)").to_string()
        } else {
            suspects
                .iter()
                .take(3)
                .map(|suspect| suspect.entry.name.clone())
                .collect::<Vec<_>>()
                .join("、")
        };
        let basis = crash_evidence(report)
            .first()
            .map(|item| {
                if item.summary.trim().is_empty() {
                    item.excerpt.clone()
                } else {
                    item.summary.clone()
                }
            })
            .or_else(|| report.evidence.first().map(|item| item.summary.clone()))
            .filter(|text| !text.trim().is_empty())
            .unwrap_or_else(|| {
                pick(
                    lang,
                    "没有可引用的证据行；未知项保持未知。",
                    "No evidence line to cite; unknowns remain unknown.",
                )
                .to_string()
            });
        let badge_tone = match report.verdict {
            AnalysisVerdict::CrashDetected => BadgeTone::Red,
            AnalysisVerdict::CrashArtifactWithoutDirectEvidence
            | AnalysisVerdict::AnomaliesWithoutCrash => BadgeTone::Gold,
            AnalysisVerdict::HintsOnly | AnalysisVerdict::NoEvidence => BadgeTone::Neutral,
        };
        let chip = |label: String| {
            div()
                .px_2()
                .py_1()
                .rounded_md()
                .bg(gpui::rgb(theme::SURFACE_HI()))
                .child(tiny(label))
        };
        card()
            .w_full()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(badge(verdict_label(report.verdict, lang), badge_tone))
                    .child(styled_text(
                        verdict.headline.clone(),
                        TextKind::H3,
                        theme::TEXT(),
                        true,
                    )),
            )
            .child(muted(verdict.reason.clone()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(chip(format!(
                        "{} {}",
                        pick(lang, "证据", "Evidence"),
                        report.evidence.len()
                    )))
                    .child(chip(format!(
                        "{} {direct}",
                        pick(lang, "直接", "Direct")
                    )))
                    .child(chip(format!(
                        "{} {corroborated}",
                        pick(lang, "多源", "Corroborated")
                    )))
                    .child(chip(format!(
                        "{} {}",
                        pick(lang, "疑似 Mod", "Suspect mods"),
                        suspects.len()
                    )))
                    .when(!report.unreadable.is_empty(), |row| {
                        row.child(chip(format!(
                            "{} {}",
                            pick(lang, "读取失败", "Unreadable"),
                            report.unreadable.len()
                        )))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(tiny(pick(lang, "疑似 Mod", "Suspect mods")))
                    .child(clipped_line(suspect_names, theme::MUTED(), false, false))
                    .when(!suspects.is_empty(), |row| {
                        row.child(action_button(
                            "crash-summary-mods",
                            pick(lang, "查看", "View"),
                            ButtonKind::Ghost,
                            cx.listener(|this, _, _, cx| {
                                this.select_crash_panel(CrashPanel::Mods, cx)
                            }),
                        ))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_2()
                    .min_w_0()
                    .child(tiny(pick(lang, "依据", "Basis")))
                    .child(clipped_line(basis, theme::MUTED(), false, false)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .bg(gpui::rgb(theme::SURFACE_HI()))
                    .border_l_2()
                    .border_color(gpui::rgb(theme::ACCENT()))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(styled_text(
                                pick(lang, "下一步", "Next step"),
                                TextKind::Tiny,
                                theme::ACCENT(),
                                true,
                            ))
                            .when(verdict.next_done, |row| {
                                row.child(badge(
                                    pick(lang, "无自动操作", "No automatic action"),
                                    BadgeTone::Neutral,
                                ))
                            }),
                    )
                    .child(muted(verdict.next_step.clone()))
                    .when(!verdict.next_done, |panel| {
                        panel.child(action_button(
                            "crash-next-step",
                            pick(lang, "查看依据", "View evidence"),
                            ButtonKind::SoftAccent,
                            cx.listener(|this, _, _, cx| {
                                this.select_crash_panel(CrashPanel::Results, cx)
                            }),
                        ))
                    }),
            )
            .into_any_element()
    }

    fn crash_panel_nav(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let weak = cx.weak_entity();
        crate::ui::shared::tab_bar(
            "crash-panels",
            CrashPanel::ALL.map(|panel| panel.label(lang).into()),
            self.crash_page.panel.index(),
            move |index: &usize, _, app| {
                if let Some(panel) = CrashPanel::ALL.get(*index).copied() {
                    let _ = weak.update(app, |this, cx| {
                        this.select_crash_panel(panel, cx);
                    });
                }
            },
        )
    }

    /// Fade plus 8 DIP horizontal travel, continuing from the value already
    /// painted when the user reverses direction mid-flight.
    fn crash_panel_transition(
        &self,
        content: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let motion = self.crash_page.panel_motion.clone();
        let resolution = self.motion_resolution(cx);
        let resolved = panel_spec().resolve(resolution);
        if motion.generation == 0 || resolved.is_static() {
            motion.painted.set(1.0);
            return content;
        }
        let moving = resolution == motion::MotionResolution::Animate;
        let from = motion.from;
        let offset = if moving { motion.offset } else { 0.0 };
        let painted = motion.painted;
        content
            .with_animation(
                ("crash-panel-motion", motion.generation),
                gpui::Animation::new(resolved.total()).with_easing(|t| t),
                move |element, raw| {
                    let t = resolved.progress(raw);
                    let value = from + (1.0 - from) * t;
                    painted.set(value);
                    div()
                        .relative()
                        .left(px(offset * (1.0 - t)))
                        .opacity(value.max(0.05))
                        .child(element)
                        .into_any_element()
                },
            )
            .into_any_element()
    }
    pub(super) fn crash_preview(
        &self,
        preview: &LogPreview,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let name = file_name(&preview.path);
        let copy_text = match &preview.result {
            Some(Ok(text)) if !text.trim().is_empty() => Some(text.clone()),
            Some(Err(error)) => Some(error.clone()),
            _ => None,
        };
        let body = match &preview.result {
            None => loading_state(pick(lang, "正在读取日志尾部…", "Reading log tail…"))
                .into_any_element(),
            Some(Err(error)) => div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_md()
                .bg(gpui::rgb(theme::RED_SOFT()))
                .border_1()
                .border_color(gpui::rgb(theme::RED()))
                .child(styled_text(
                    pick(lang, "无法读取日志", "Could not read log"),
                    TextKind::Small,
                    theme::RED(),
                    true,
                ))
                .child(
                    div()
                        .id("crash-preview-error")
                        .w_full()
                        .max_h(px(160.0))
                        .overflow_y_scroll()
                        .overflow_x_scroll()
                        .child(mono_text(error.clone()).whitespace_nowrap()),
                )
                .into_any_element(),
            Some(Ok(text)) if text.trim().is_empty() => muted(pick(
                lang,
                "尾部读取范围内没有完整文本行",
                "No complete text lines in the preview range",
            ))
            .into_any_element(),
            Some(Ok(text)) => div()
                .id("crash-preview-text")
                .w_full()
                .min_w_0()
                .max_h(px(240.0))
                .overflow_y_scroll()
                .overflow_x_scroll()
                .p_3()
                .rounded_md()
                .bg(gpui::rgb(theme::BG()))
                .border_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .child(mono_text(text.clone()).whitespace_nowrap())
                .into_any_element(),
        };
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                tiny(format!(
                                    "{name} · {}",
                                    pick(lang, "尾部最后 240 行", "Last 240 lines")
                                ))
                                .whitespace_nowrap()
                                .text_ellipsis(),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .flex_shrink_0()
                            .when_some(copy_text, |actions, text| {
                                actions.child(action_button(
                                    "crash-copy-preview",
                                    pick(lang, "复制全部", "Copy all"),
                                    ButtonKind::Ghost,
                                    cx.listener(move |this, _, _, cx| {
                                        this.copy_crash_text(
                                            text.clone(),
                                            pick(this.lang, "预览内容已复制", "Preview copied"),
                                            cx,
                                        )
                                    }),
                                ))
                            })
                            .child(action_button(
                                "crash-close-preview",
                                pick(lang, "关闭预览", "Close preview"),
                                ButtonKind::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.crash_page.preview = None;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(body)
            .into_any_element()
    }
}
