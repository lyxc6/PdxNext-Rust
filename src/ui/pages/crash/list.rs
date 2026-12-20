use super::prelude::*;

impl AppView {
    /// The shared diagnostics strip. Crash is a diagnostics sub-view, so this
    /// is the one control that moves between performance, logs and crash.
    pub(super) fn crash_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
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
