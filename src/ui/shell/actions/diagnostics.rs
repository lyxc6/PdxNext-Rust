use super::super::AppView;
use super::super::prelude::*;

impl AppView {

    pub(crate) fn refresh_diagnostics(&mut self, cx: &mut Context<Self>) {
        if self.diagnostics_loading {
            return;
        }
        let game_dirs: Vec<PathBuf> = if let Some(options) = self.effective.as_ref() {
            vec![options.user_dir.clone()]
        } else {
            self.games
                .iter()
                .map(|game| game.user_data_dir.clone())
                .collect()
        };
        let settings = self.settings.clone();
        let data_root = self.data_root.clone();
        let game_count = if self.effective.is_some() {
            1
        } else {
            self.games.len()
        };
        let startup_ms = self.diagnostics_view.startup_ms;
        self.diagnostics_loading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::diagnostics::collect_diagnostics(
                        &settings, &data_root, &game_dirs, game_count, startup_ms,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.diagnostics_loading = false;
                this.diagnostics = Some(result);
                this.sync_diagnostic_log(cx);
                cx.notify();
            });
        })
        .detach();
    }


    pub(crate) fn export_diagnostics(&mut self, cx: &mut Context<Self>) {
        let game_dirs: Vec<PathBuf> = if let Some(options) = self.effective.as_ref() {
            vec![options.user_dir.clone()]
        } else {
            self.games
                .iter()
                .map(|game| game.user_data_dir.clone())
                .collect()
        };
        let settings = self.settings.clone();
        let data_root = self.data_root.clone();
        let game_count = if self.effective.is_some() {
            1
        } else {
            self.games.len()
        };
        let startup_ms = self.diagnostics_view.startup_ms;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::diagnostics::export_report(
                        &settings, &data_root, &game_dirs, game_count, startup_ms,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(path) => {
                    this.diagnostics_report_path = Some(path.clone());
                    this.toast = Some(ToastState {
                        message: match this.lang {
                            Lang::Zh => format!("诊断报告已导出：{}", path.display()),
                            Lang::En => format!("Diagnostics report exported: {}", path.display()),
                        },
                        tone: Tone::Green,
                    });
                    cx.notify();
                }
                Err(error) => {
                    this.toast = Some(ToastState {
                        message: error.to_string(),
                        tone: Tone::Red,
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
