use super::prelude::*;
use super::model::*;
use super::helpers::*;

impl AppView {
    /// One compact line per record: just the record name.
    pub(super) fn crash_record_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let row_height = typography.line_height() * typography.scale();
        let focus = self.crash_page.list_focus.clone();
        let mut list = div()
            .id("crash-records")
            .flex()
            .flex_col()
            .max_h(px(if self.narrow { 132.0 } else { 520.0 }))
            .overflow_y_scroll()
            .track_scroll(&self.crash_page.list_scroll)
            .when_some(focus, |panel, focus| panel.track_focus(&focus))
            // The list is the keyboard entry point for the records: Tab reaches
            // it, then the arrow keys move the selection.
            .tab_index(0)
            .rounded_md()
            .focus_visible(|style| {
                style
                    .border_2()
                    .border_color(gpui::rgb(theme::ACCENT_HOVER()))
            })
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let key = event.keystroke.key.as_str();
                match key {
                    "down" => {
                        this.move_crash_record_selection(1, cx);
                        cx.stop_propagation();
                    }
                    "up" => {
                        this.move_crash_record_selection(-1, cx);
                        cx.stop_propagation();
                    }
                    "home" => {
                        this.analyze_crash_record(0, cx);
                        cx.stop_propagation();
                    }
                    "end" => {
                        let last = this.crash_page.records.len().saturating_sub(1);
                        this.analyze_crash_record(last, cx);
                        cx.stop_propagation();
                    }
                    "enter" | "space" | " " => {
                        if let Some(index) = this.crash_page.selected {
                            this.analyze_crash_record(index, cx);
                        }
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }));
        for (index, record) in self.crash_page.records.iter().enumerate() {
            let active = self.crash_page.selected == Some(index);
            let full_name = crash_record_name(record, lang);
            let name = ellipsize(&full_name, LIST_NAME_CHARS);
            let hover_name = full_name.clone();
            list = list.child(
                ListItem::new(("crash-record", index))
                    .accessibility_label(full_name)
                    .selected(active)
                    .h(px(row_height))
                    .px_2()
                    .rounded_md()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.analyze_crash_record(index, cx);
                        if let Some(focus) = this.crash_page.list_focus.clone() {
                            focus.focus(window, cx);
                        }
                    }))
                    .tooltip(move |window, cx| Tooltip::new(hover_name.clone()).build(window, cx))
                    .child(styled_text(
                        name,
                        TextKind::Small,
                        if active { theme::TEXT() } else { theme::MUTED() },
                        active,
                    )),
            );
        }
        list.into_any_element()
    }

    pub(super) fn crash_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        // The same three tabs as the diagnostics page, with "Crash analysis"
        // selected. Crash is a diagnostics sub-view (the sidebar keeps
        // Diagnostics highlighted), so the shared strip is what lets the user
        // move between performance, logs and crash without a second control.
        TabBar::new("crash-tabs")
            .underline()
            .selected_index(2)
            .children([
                Tab::new().label(pick(lang, "性能与缓存", "Performance")),
                Tab::new().label(pick(lang, "日志", "Logs")),
                Tab::new().label(pick(lang, "崩溃分析", "Crash analysis")),
            ])
            .on_click(cx.listener(|this, index: &usize, window, cx| {
                let tab = match *index {
                    0 => Some(DiagnosticsTab::Performance),
                    1 => Some(DiagnosticsTab::Logs),
                    _ => None,
                };
                if let Some(tab) = tab {
                    this.diagnostics_view.stop();
                    this.diagnostics_tab = tab;
                    this.goto(Route::Diagnostics, window, cx);
                }
            }))
            .into_any_element()
    }
}
