use super::prelude::*;
use super::model::*;
use super::helpers::*;

impl AppView {
    pub(super) fn crash_record_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.crash_page;
        let lang = self.lang;
        let Some(index) = state.selected else {
            return div().into_any_element();
        };
        let Some(record) = state.records.get(index) else {
            return div().into_any_element();
        };
        let directory = record.directory.clone().or_else(|| {
            record
                .logs
                .first()
                .and_then(|log| log.path.parent())
                .map(Path::to_path_buf)
        });
        let mut detail = div().flex_1().min_w_0().flex().flex_col().gap_4().child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .min_w_0()
                        .flex_1()
                        .child(styled_text(
                            crash_record_name(record, lang),
                            TextKind::H3,
                            theme::TEXT(),
                            true,
                        ))
                        .when_some(directory.clone(), |head, dir| {
                            let text = dir.to_string_lossy().replace('\\', "/");
                            let full_path = text.clone();
                            let stamp = short_time(&record.modified);
                            head.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .when(!stamp.is_empty(), |row| row.child(tiny(stamp)))
                                    .child(
                                        div()
                                            .id("crash-record-path")
                                            .min_w_0()
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(full_path.clone()).build(window, cx)
                                            })
                                            .child(mono_muted(ellipsize(&text, PATH_CHARS))),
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
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(action_button(
                            "crash-analyze",
                            pick(lang, "重新分析", "Re-analyze"),
                            ButtonKind::Secondary,
                            cx.listener(move |this, _, _, cx| this.analyze_crash_record(index, cx)),
                        ))
                        .when_some(directory, |actions, dir| {
                            actions.child(action_button(
                                "crash-record-folder",
                                pick(lang, "打开记录目录", "Open record folder"),
                                ButtonKind::Ghost,
                                cx.listener(move |this, _, _, cx| this.open_crash_folder(&dir, cx)),
                            ))
                        }),
                ),
        );
        if let Some(preview) = &state.preview {
            detail = detail.child(self.crash_preview(preview, cx));
        }
        match &state.analysis {
            Some(report) => {
                detail = detail.child(self.crash_evidence(report, cx));
                detail = detail.child(self.crash_suspects(report, cx));
                detail = detail.child(self.crash_files(record, cx));
            }
            None => {
                detail = detail.child(
                    loading_state(pick(lang, "正在分析此记录…", "Analyzing this record…"))
                        .into_any_element(),
                );
            }
        }
        detail.into_any_element()
    }

    pub(super) fn crash_preview(&self, preview: &LogPreview, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let name = file_name(&preview.path);
        let body = match &preview.result {
            None => loading_state(pick(lang, "正在读取日志尾部…", "Reading log tail…"))
                .into_any_element(),
            Some(Err(error)) => error_state(
                pick(lang, "无法读取日志", "Could not read log"),
                error.clone(),
                None,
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
                .max_h(px(220.0))
                .overflow_y_scroll()
                .p_3()
                .rounded_md()
                .bg(gpui::rgb(theme::BG()))
                .border_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .child(mono_text(text.clone()))
                .into_any_element(),
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(tiny(format!(
                        "{name} · {}",
                        pick(lang, "尾部最后 240 行", "Last 240 lines")
                    )))
                    .child(action_button(
                        "crash-close-preview",
                        pick(lang, "关闭预览", "Close preview"),
                        ButtonKind::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.crash_page.preview = None;
                            cx.notify();
                        }),
                    )),
            )
            .child(body)
            .into_any_element()
    }

    /// Facts read straight out of the log files.
    pub(super) fn crash_evidence(&self, report: &RecordAnalysis, cx: &mut Context<Self>) -> AnyElement {
        self.crash_fold(
            CrashSection::Evidence,
            report.evidence.len(),
            None,
            cx,
            |this, cx| this.crash_evidence_body(report, cx),
        )
    }

    pub(super) fn crash_evidence_body(&self, report: &RecordAnalysis, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let mut list = div().flex().flex_col();
        if report.truncated_logs > 0 || report.skipped_logs > 0 {
            list = list.child(tiny(match lang {
                Lang::Zh => format!(
                    "{} 个大文件仅分析尾部 2 MiB，另有 {} 个文件未扫描。",
                    report.truncated_logs, report.skipped_logs
                ),
                Lang::En => format!(
                    "Analyzed the last 2 MiB of {} large files. Skipped {} files.",
                    report.truncated_logs, report.skipped_logs
                ),
            }));
        }
        for (path, error) in &report.unreadable {
            list = list.child(styled_text(
                format!(
                    "{} · {} · {error}",
                    pick(lang, "读取失败", "Read failed"),
                    file_name(path)
                ),
                TextKind::Small,
                theme::RED(),
                false,
            ));
        }
        if report.evidence.is_empty() {
            let text = match self
                .crash_page
                .selected
                .and_then(|index| self.crash_page.records.get(index))
            {
                Some(record) if record.logs.iter().all(|log| log.kind == "minidump") => pick(
                    lang,
                    "此记录只有 minidump，没有可分析的文本日志",
                    "This record only has a minidump, there is no text log to read",
                ),
                _ if !report.unreadable.is_empty() => pick(
                    lang,
                    "已读取的文件中未找到错误证据",
                    "No error evidence in the readable files",
                ),
                _ => pick(
                    lang,
                    "本次扫描未找到错误证据",
                    "No error evidence in this scan",
                ),
            };
            return list.child(muted(text)).into_any_element();
        }
        let columns = self.crash_table_columns();
        let Some(columns) = columns else {
            return list
                .child(
                    div().flex().flex_col().children(
                        report
                            .evidence
                            .iter()
                            .map(|item| self.crash_log_row_stacked(item, cx)),
                    ),
                )
                .into_any_element();
        };
        let header = TableHeader::new().child(
            TableRow::new()
                .child(table_head(columns.kind, pick(lang, "类型", "Kind")))
                .child(table_head(columns.location, pick(lang, "定位", "Location")))
                .child(table_head(
                    columns.content,
                    pick(lang, "日志内容", "Log line"),
                ))
                .child(table_head(
                    columns.mods,
                    pick(lang, "候选Mod", "Candidate mods"),
                ))
                .child(table_head(columns.actions, pick(lang, "操作", "Actions"))),
        );
        let rows = report
            .evidence
            .iter()
            .map(|item| self.crash_log_row(item, &columns, cx));
        list.child(
            Table::new()
                .accessibility_label(pick(
                    lang,
                    "崩溃日志与候选Mod",
                    "Crash log and candidate mods",
                ))
                .bg(gpui::rgb(theme::BG()))
                .text_size(px(theme::typography().table()))
                .child(header)
                .child(TableBody::new().children(rows)),
        )
        .into_any_element()
    }
}
