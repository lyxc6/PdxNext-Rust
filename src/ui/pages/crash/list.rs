use super::prelude::*;

impl AppView {
    /// The shared diagnostics strip. Crash is a diagnostics sub-view, so this
    /// is the one control that moves between performance, logs and crash.
    pub(super) fn crash_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let weak = cx.weak_entity();
        crate::ui::shared::tab_bar(
            "crash-tabs",
            [
                pick(lang, "性能与缓存", "Performance").into(),
                pick(lang, "日志", "Logs").into(),
                pick(lang, "崩溃分析", "Crash analysis").into(),
            ],
            2,
            move |index: &usize, window, app| {
                let tab = match *index {
                    0 => Some(DiagnosticsTab::Performance),
                    1 => Some(DiagnosticsTab::Logs),
                    _ => None,
                };
                if let Some(tab) = tab {
                    let _ = weak.update(app, |this, cx| {
                        let to = if tab == DiagnosticsTab::Logs { 1 } else { 0 };
                        this.diagnostics_view.tab_swap.select(to, -1.0);
                        this.diagnostics_view.stop();
                        this.diagnostics_tab = tab;
                        this.goto(Route::Diagnostics, window, cx);
                    });
                }
            },
        )
    }
}
