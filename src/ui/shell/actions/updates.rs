use super::super::AppView;
use super::super::prelude::*;

impl AppView {

    pub(crate) fn check_updates(&mut self, cx: &mut Context<Self>) {
        if self.update_checking {
            return;
        }
        let source = if self.settings.update_manifest_url.trim().is_empty() {
            crate::updates::DEFAULT_MANIFEST_URL.to_string()
        } else {
            self.settings.update_manifest_url.trim().to_string()
        };
        let lang = self.lang;
        let repo = self.app_data.as_ref().map(|data| data.repos().updates.clone());
        self.update_checking = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::updates::check_and_record(&source, repo.as_ref()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.update_checking = false;
                match result {
                    Ok(channel) => {
                        let available = channel.available_version.clone();
                        let ready = this.app_data.as_ref().and_then(|data| {
                            crate::updates::recover_ready_package(
                                &data.repos().updates,
                                &channel,
                                &this.data_root,
                            )
                            .ok()
                            .flatten()
                        });
                        if this.app_data.is_some() {
                            crate::ui::pages::updates::shell_check_finished(
                                this, cx, &channel, ready,
                            );
                        }
                        this.update_channel = channel;
                        this.toast = Some(ToastState {
                            message: match (lang, available) {
                                (Lang::Zh, Some(version)) => format!("发现新版本 v{version}"),
                                (Lang::Zh, None) => "当前已是最新版本".to_string(),
                                (Lang::En, Some(version)) => {
                                    format!("New version available: v{version}")
                                }
                                (Lang::En, None) => "You are up to date".to_string(),
                            },
                            tone: Tone::Green,
                        });
                    }
                    Err(error) => {
                        this.toast = Some(ToastState {
                            message: error.to_string(),
                            tone: Tone::Red,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }


}
