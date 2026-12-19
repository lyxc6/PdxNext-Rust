use super::prelude::*;
use super::model::*;
use super::helpers::*;

impl AppView {
    /// One row of the log table: kind, location, log line, candidates, actions.
    pub(super) fn crash_log_row(
        &self,
        item: &RecordEvidence,
        columns: &CrashColumns,
        cx: &mut Context<Self>,
    ) -> TableRow {
        let lang = self.lang;
        let path = item.path.clone();
        TableRow::new()
            .child(TableCell::new().w(px(columns.kind)).child(badge(
                evidence_label(item.kind, lang),
                evidence_tone(item.kind),
            )))
            .child(
                TableCell::new()
                    .w(px(columns.location))
                    .child(self.crash_location_cell(item, None, cx)),
            )
            .child(
                TableCell::new().w(px(columns.content)).child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(tiny(file_name(&item.path)))
                        .child(excerpt_line(item)),
                ),
            )
            .child(
                TableCell::new()
                    .w(px(columns.mods))
                    .child(candidates_line(item, lang, 14)),
            )
            .child(TableCell::new().w(px(columns.actions)).child(action_button(
                format!("crash-preview-evidence:{}", item.id),
                pick(lang, "预览", "Preview"),
                ButtonKind::Ghost,
                cx.listener(move |this, _, _, cx| this.preview_crash_log(path.clone(), cx)),
            )))
    }

    /// The same row, stacked for a narrow window.
    pub(super) fn crash_log_row_stacked(&self, item: &RecordEvidence, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let path = item.path.clone();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(badge(
                        evidence_label(item.kind, lang),
                        evidence_tone(item.kind),
                    ))
                    .child(tiny(file_name(&item.path))),
            )
            .child(self.crash_location_cell(item, None, cx))
            .child(excerpt_line(item))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(candidates_line(item, lang, 40))
                    .child(action_button(
                        format!("crash-preview-evidence:{}", item.id),
                        pick(lang, "预览", "Preview"),
                        ButtonKind::Ghost,
                        cx.listener(move |this, _, _, cx| this.preview_crash_log(path.clone(), cx)),
                    )),
            )
            .into_any_element()
    }

    /// The location that identifies the failing script, with a copy action.
    pub(super) fn crash_location_cell(
        &self,
        item: &RecordEvidence,
        width: Option<f32>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let Some(location) = item.sources.first().cloned() else {
            return div()
                .when_some(width, |cell, width| cell.w(px(width)).flex_shrink_0())
                .child(tiny("…"))
                .into_any_element();
        };
        let copy = location.clone();
        div()
            .when_some(width, |cell, width| cell.w(px(width)).flex_shrink_0())
            .min_w_0()
            .child(mono_text(location.clone()).text_color(gpui::rgb(theme::ACCENT())))
            .child(action_button(
                format!("crash-copy-location:{}", item.id),
                pick(lang, "复制", "Copy"),
                ButtonKind::Ghost,
                cx.listener(move |this, _, _, cx| {
                    this.copy_crash_text(
                        copy.clone(),
                        pick(this.lang, "定位已复制", "Location copied"),
                        cx,
                    )
                }),
            ))
            .into_any_element()
    }

    /// The files this record is built from.
    pub(super) fn crash_files(&self, record: &CrashRecord, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let paths = record
            .logs
            .iter()
            .map(|log| log.path.to_string_lossy().replace('\\', "/"))
            .collect::<Vec<_>>();
        let copy_all = action_button(
            "crash-copy-all-paths",
            pick(lang, "复制全部路径", "Copy all paths"),
            ButtonKind::Ghost,
            cx.listener(move |this, _, _, cx| {
                let text = paths.join("\n");
                this.copy_crash_text(text, pick(this.lang, "路径已复制", "Paths copied"), cx)
            }),
        );
        self.crash_fold(
            CrashSection::Files,
            record.logs.len(),
            Some(copy_all),
            cx,
            |this, cx| this.crash_files_body(record, cx),
        )
    }

    pub(super) fn crash_files_body(&self, record: &CrashRecord, cx: &mut Context<Self>) -> AnyElement {
        let typography = theme::typography();
        let row_height = typography.line_height() * typography.scale();
        let mut list = div().flex().flex_col();
        for (index, log) in record.logs.iter().enumerate() {
            let path = log.path.clone();
            list = list.child(
                ListItem::new(("crash-source-file", index))
                    .h(px(row_height))
                    .px_2()
                    .rounded_md()
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.preview_crash_log(path.clone(), cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(mono_text(ellipsize(&log.name, 56)))
                            .child(tiny(format_size(log.size_bytes))),
                    )
                    .child(tiny("…")),
            );
        }
        list.into_any_element()
    }
}
