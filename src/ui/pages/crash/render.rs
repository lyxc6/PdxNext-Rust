use super::prelude::*;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::empty::{
    Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{Icon, IconName, Sizable as _};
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
        let copy_report = self
            .crash_page
            .report
            .as_ref()
            .filter(|rendered| !rendered.markdown.trim().is_empty())
            .map(|rendered| rendered.markdown.clone());
        let actions = (game.is_some()).then(|| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .child(action_button(
                    "crash-refresh",
                    pick(lang, "刷新记录", "Refresh records"),
                    ButtonKind::Secondary,
                    cx.listener(|this, _, _, cx| this.refresh_crash(cx)),
                ))
                .when_some(copy_report, |row, markdown| {
                    row.child(action_button(
                        "crash-header-copy-report",
                        pick(lang, "复制报告", "Copy report"),
                        ButtonKind::Primary,
                        cx.listener(move |this, _, _, cx| {
                            this.copy_crash_text(
                                markdown.clone(),
                                pick(this.lang, "技术报告已复制", "Report copied"),
                                cx,
                            )
                        }),
                    ))
                })
        });
        let header = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .child(div().flex_1().min_w_0().child(self.crash_tabs(cx)))
            .when_some(actions, |row, controls| row.child(controls));
        let resolution = crate::ui::motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        );
        let centered_body = game.is_none()
            || self.crash_page.scanning
            || self.crash_page.error.is_some()
            || self.crash_page.records.is_empty();
        let body = if game.is_none() {
            self.no_game_empty(cx)
        } else if self.crash_page.scanning {
            loading_state(pick(lang, "正在查找崩溃记录…", "Finding crash records…"))
                .into_any_element()
        } else if let Some(error) = &self.crash_page.error {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    Alert::error("crash-read-error", error.clone())
                        .title(pick(lang, "无法读取崩溃记录", "Could not read crash records"))
                        .w_full(),
                )
                .child(div().child(action_button(
                    "crash-retry",
                    pick(lang, "重试", "Retry"),
                    ButtonKind::Primary,
                    cx.listener(|this, _, _, cx| this.refresh_crash(cx)),
                )))
                .into_any_element()
        } else if self.crash_page.records.is_empty() {
            Empty::new()
                .rounded_md()
                .border_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .bg(gpui::rgb(theme::SURFACE()))
                .header(
                    EmptyHeader::new()
                        .media(
                            EmptyMedia::new()
                                .with_variant(EmptyMediaVariant::Icon)
                                .child(Icon::new(IconName::FileText)),
                        )
                        .title(EmptyTitle::new().child(pick(
                            lang,
                            "没有崩溃记录",
                            "No crash records",
                        )))
                        .description(EmptyDescription::new().child(pick(
                            lang,
                            "游戏还没有写出崩溃包或日志。游戏崩溃后再次打开此页面即可看到记录。",
                            "The game has not written a crash bundle or logs yet. Reopen this page after the game crashes.",
                        ))),
                )
                .into_any_element()
        } else {
            self.crash_body(cx)
        };
        let body = self
            .diagnostics_view
            .tab_swap
            .render("diagnostics-swap", resolution, body);
        self.page_shell(
            div()
                .w_full()
                .when(centered_body, |this| {
                    this.min_h(px(self.content_height.max(200.0)))
                })
                .flex()
                .flex_col()
                .gap_3()
                .child(header)
                .child(
                    div()
                        .w_full()
                        .when(centered_body, |this| this.flex_1().min_h_0().flex().flex_col())
                        .child(body),
                )
                .into_any_element(),
        )
    }

    /// Wide screens use a two-pane workspace mirroring the Logs tab: records
    /// and files on the left, compact summary strip and section panel on the
    /// right. Narrow windows fall back to a single column with a record picker.
    pub(super) fn crash_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(index) = self.crash_page.selected else {
            return div().into_any_element();
        };
        let Some(record) = self.crash_page.records.get(index) else {
            return div().into_any_element();
        };
        let wide = self.crash_page.viewport_width == 0.0
            || self.crash_page.viewport_width >= 900.0;
        let mut main = div().w_full().min_w_0().flex().flex_col().gap_3();
        if !wide {
            main = main.child(self.crash_record_bar(record, cx));
        }
        if let Some(preview) = &self.crash_page.preview {
            main = main.child(self.crash_preview(preview, cx));
        }
        main = match &self.crash_page.analysis {
            Some(report) => main
                .child(self.crash_summary(report, record, cx))
                .child(self.crash_panel_nav(cx))
                .child(self.crash_panel_transition(
                    self.crash_panel(report, record, !wide, cx),
                    cx,
                )),
            None => main.child(
                loading_state(pick(self.lang, "正在分析此记录…", "Analyzing this record…"))
                    .into_any_element(),
            ),
        };
        if !wide {
            return main.into_any_element();
        }
        let sidebar = self.crash_sidebar(record, index, cx);
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_start()
            .gap_4()
            .child(sidebar)
            .child(main.flex_1())
            .into_any_element()
    }

    /// Left rail for wide screens: selectable crash records above, files of
    /// the active record below.
    fn crash_sidebar(
        &self,
        active_record: &CrashRecord,
        selected: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let mut records_list = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_1()
                    .child(styled_text(
                        pick(lang, "崩溃记录", "Records"),
                        TextKind::Tiny,
                        theme::MUTED(),
                        true,
                    ))
                    .child(tiny(format!("{}", self.crash_page.records.len()))),
            );
        for (index, item) in self.crash_page.records.iter().enumerate() {
            let is_selected = index == selected;
            let name = crash_record_name(item, lang);
            let stamp = short_time(&item.modified);
            let stripe = if is_selected {
                match self.crash_page.analysis.as_ref().map(|a| a.verdict) {
                    Some(AnalysisVerdict::CrashDetected) => theme::RED(),
                    Some(AnalysisVerdict::CrashArtifactWithoutDirectEvidence)
                    | Some(AnalysisVerdict::AnomaliesWithoutCrash) => theme::GOLD(),
                    _ => theme::ACCENT(),
                }
            } else if item.kind == RecordKind::CrashBundle {
                theme::GOLD()
            } else {
                theme::BORDER_SOFT()
            };
            let meta = if stamp.is_empty() {
                format!("{} {}", item.logs.len(), pick(lang, "个文件", "files"))
            } else {
                format!(
                    "{stamp} · {} {}",
                    item.logs.len(),
                    pick(lang, "个文件", "files")
                )
            };
            let bg = if is_selected {
                theme::SURFACE_HI()
            } else {
                theme::SURFACE()
            };
            records_list = records_list.child(
                div()
                    .id(("crash-sidebar-record", index))
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .gap_2()
                    .px_2()
                    .py_2()
                    .rounded_md()
                    .bg(gpui::rgb(bg))
                    .border_1()
                    .border_color(gpui::rgb(if is_selected {
                        theme::BORDER()
                    } else {
                        theme::BORDER_SOFT()
                    }))
                    .cursor_pointer()
                    .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.analyze_crash_record(index, cx);
                    }))
                    .child(
                        div()
                            .w(px(3.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(gpui::rgb(stripe)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                styled_text(
                                    name,
                                    TextKind::Small,
                                    theme::TEXT(),
                                    is_selected,
                                )
                                .min_w_0()
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis(),
                            )
                            .child(
                                tiny(meta)
                                    .min_w_0()
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis(),
                            ),
                    ),
            );
        }

        let mut rail = div()
            .w(px(276.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(records_list);

        if !active_record.logs.is_empty() {
            let paths = active_record
                .logs
                .iter()
                .map(|log| log.path.to_string_lossy().replace('\\', "/"))
                .collect::<Vec<_>>();
            let active_preview = self
                .crash_page
                .preview
                .as_ref()
                .map(|preview| preview.path.clone());
            let mut files_list = div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .pt_2()
                .border_t_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .px_1()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(styled_text(
                                    pick(lang, "记录文件", "Files"),
                                    TextKind::Tiny,
                                    theme::MUTED(),
                                    true,
                                ))
                                .child(tiny(format!("{}", active_record.logs.len()))),
                        )
                        .child(action_button(
                            "crash-sidebar-copy-paths",
                            pick(lang, "复制路径", "Copy"),
                            ButtonKind::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                this.copy_crash_text(
                                    paths.join("\n"),
                                    pick(this.lang, "路径已复制", "Paths copied"),
                                    cx,
                                )
                            }),
                        )),
                );
            for (index, log) in active_record.logs.iter().enumerate() {
                let path = log.path.clone();
                let is_previewing = active_preview.as_ref() == Some(&path);
                let display_name = file_name(&log.path);
                let full = log.path.to_string_lossy().replace('\\', "/");
                files_list = files_list.child(
                    div()
                        .id(("crash-sidebar-file", index))
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(gpui::rgb(if is_previewing {
                            theme::SURFACE_HI()
                        } else {
                            theme::SURFACE()
                        }))
                        .cursor_pointer()
                        .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
                        .tooltip(move |window, cx| {
                            Tooltip::new(short_hint(full.clone())).build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.preview_crash_log(path.clone(), cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    mono_text(ellipsize(&display_name, 26))
                                        .text_size(px(theme::typography().helper()))
                                        .min_w_0()
                                        .flex_1()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis(),
                                ),
                        )
                        .child(
                            tiny(format_size(log.size_bytes))
                                .flex_shrink_0()
                                .whitespace_nowrap(),
                        ),
                );
            }
            rail = rail.child(files_list);
        }

        rail.into_any_element()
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
            .tab_stop(true)
            .icon(IconName::ChevronDown)
            .label(ellipsize(&picker_label, 48))
            .tooltip(picker_label)
            .accessibility_label(pick(lang, "选择崩溃记录", "Choose crash record"))
            .dropdown_menu_with_anchor(gpui::Anchor::TopLeft, move |menu, _, _| {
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

    /// Compact, evidence-only conclusion strip at the top of the right pane.
    /// Keeps verdict, scope metrics, path actions and the next step visible
    /// without wasting half the viewport or repeating them inside the tab.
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
        let directory = record.directory.clone().or_else(|| {
            record
                .logs
                .first()
                .and_then(|log| log.path.parent())
                .map(Path::to_path_buf)
        });
        let badge_tone = match report.verdict {
            AnalysisVerdict::CrashDetected => BadgeTone::Red,
            AnalysisVerdict::CrashArtifactWithoutDirectEvidence
            | AnalysisVerdict::AnomaliesWithoutCrash => BadgeTone::Gold,
            AnalysisVerdict::HintsOnly | AnalysisVerdict::NoEvidence => BadgeTone::Neutral,
        };
        let mut metrics = vec![
            format!("{} {}", pick(lang, "证据", "Evidence"), report.evidence.len()),
            format!("{} {direct}", pick(lang, "直接", "Direct")),
            format!("{} {corroborated}", pick(lang, "多源", "Corroborated")),
            format!("{} {}", pick(lang, "疑似 Mod", "Suspects"), suspects.len()),
            format!(
                "{} {} / {} {}",
                pick(lang, "发现", "found"),
                report.scope.files_discovered,
                pick(lang, "扫描", "scanned"),
                report.scope.files_scanned
            ),
        ];
        if report.scope.files_skipped > 0 {
            metrics.push(format!(
                "{} {}",
                pick(lang, "跳过", "skipped"),
                report.scope.files_skipped
            ));
        }
        if !report.unreadable.is_empty() {
            metrics.push(format!(
                "{} {}",
                pick(lang, "读取失败", "unreadable"),
                report.unreadable.len()
            ));
        }
        let mut card = card()
            .w_full()
            .gap_2()
            .p_3()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                match badge_tone {
                                    BadgeTone::Green => Tag::success(),
                                    BadgeTone::Gold => Tag::warning(),
                                    BadgeTone::Red => Tag::danger(),
                                    BadgeTone::Blue => Tag::info(),
                                    BadgeTone::Accent => Tag::primary(),
                                    BadgeTone::Neutral | BadgeTone::Purple => Tag::secondary(),
                                }
                                .small()
                                .child(verdict_label(report.verdict, lang)),
                            )
                            .child(styled_text(
                                verdict.headline.clone(),
                                TextKind::H3,
                                theme::TEXT(),
                                true,
                            )),
                    )
                    .when_some(directory.clone(), |row, dir| {
                        let copy_path = dir.to_string_lossy().replace('\\', "/");
                        row.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .flex_shrink_0()
                                .child(action_button(
                                    "crash-summary-copy-path",
                                    pick(lang, "复制路径", "Copy path"),
                                    ButtonKind::Ghost,
                                    cx.listener(move |this, _, _, cx| {
                                        this.copy_crash_text(
                                            copy_path.clone(),
                                            pick(this.lang, "路径已复制", "Path copied"),
                                            cx,
                                        )
                                    }),
                                ))
                                .child(action_button(
                                    "crash-summary-folder",
                                    pick(lang, "打开目录", "Open folder"),
                                    ButtonKind::Ghost,
                                    cx.listener(move |this, _, _, cx| {
                                        this.open_crash_folder(&dir, cx)
                                    }),
                                )),
                        )
                    }),
            );
        if let Some(dir) = directory {
            let text = dir.to_string_lossy().replace('\\', "/");
            let full = text.clone();
            let kind_label = match record.kind {
                RecordKind::CrashBundle => pick(lang, "崩溃包", "Crash bundle"),
                RecordKind::CurrentLogs => pick(lang, "当前日志", "Current logs"),
            };
            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(tiny(kind_label))
                    .child(
                        div()
                            .id("crash-summary-path")
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .tooltip(move |window, cx| {
                                Tooltip::new(short_hint(full.clone())).build(window, cx)
                            })
                            .child(
                                mono_muted(ellipsize(&text, PATH_CHARS))
                                    .text_size(px(theme::typography().helper()))
                                    .min_w_0()
                                    .whitespace_nowrap()
                                    .text_ellipsis(),
                            ),
                    ),
            );
        }
        card = card.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(tiny(metrics.join(" · ")))
                .when(!suspects.is_empty(), |row| {
                    let names = suspects
                        .iter()
                        .take(3)
                        .map(|suspect| suspect.entry.name.clone())
                        .collect::<Vec<_>>()
                        .join("、");
                    row.child(tiny(format!("· {}: {names}", pick(lang, "疑似", "Suspects"))))
                        .child(action_button(
                            "crash-summary-mods",
                            pick(lang, "查看 Mod", "View mods"),
                            ButtonKind::Ghost,
                            cx.listener(|this, _, _, cx| {
                                this.select_crash_panel(CrashPanel::Mods, cx)
                            }),
                        ))
                }),
        );
        card = card.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(gpui::rgb(theme::SURFACE_HI()))
                .border_l_2()
                .border_color(gpui::rgb(theme::ACCENT()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(styled_text(
                            pick(lang, "下一步", "Next"),
                            TextKind::Tiny,
                            theme::ACCENT(),
                            true,
                        ))
                        .child(
                            muted(verdict.next_step.clone())
                                .min_w_0()
                                .flex_1(),
                        ),
                )
                .when(!verdict.next_done, |row| {
                    row.child(
                        div().flex_shrink_0().child(action_button(
                            "crash-next-step",
                            pick(lang, "查看依据", "View evidence"),
                            ButtonKind::SoftAccent,
                            cx.listener(|this, _, _, cx| {
                                this.select_crash_panel(CrashPanel::Results, cx)
                            }),
                        )),
                    )
                })
                .when(verdict.next_done, |row| {
                    row.child(div().flex_shrink_0().child(
                        Tag::secondary()
                            .small()
                            .child(pick(lang, "无自动操作", "No automatic action")),
                    ))
                }),
        );
        card.into_any_element()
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
                        .overflow_x_scroll()
                        .overflow_y_scrollbar()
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
                .overflow_x_scroll()
                .overflow_y_scrollbar()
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
