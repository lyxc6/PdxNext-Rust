use super::super::AppView;
use super::super::shared::*;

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
        self.update_checking = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::updates::check_for_update(&source) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.update_checking = false;
                match result {
                    Ok(channel) => {
                        let available = channel.available_version.clone();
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


    pub(crate) fn stage_update(&mut self, cx: &mut Context<Self>) {
        let Some(version) = self.update_channel.available_version.clone() else {
            self.notify_toast(
                pick(
                    self.lang,
                    "没有可下载的新版本",
                    "No newer version available",
                ),
                Tone::Gold,
                cx,
            );
            return;
        };
        let Some(url) = self.update_channel.download_url.clone() else {
            self.notify_toast(
                pick(
                    self.lang,
                    "更新清单缺少下载地址",
                    "Update manifest has no download URL",
                ),
                Tone::Red,
                cx,
            );
            return;
        };
        let Some(sha256) = self.update_channel.sha256.clone() else {
            self.notify_toast(
                pick(
                    self.lang,
                    "更新清单缺少 SHA-256",
                    "Update manifest has no SHA-256",
                ),
                Tone::Red,
                cx,
            );
            return;
        };
        let manifest = crate::updates::UpdateManifest {
            product: "pdxnext-rust".to_string(),
            version,
            notes: self.update_channel.notes.clone(),
            url,
            sha256,
            channel: self.update_channel.channel.clone(),
        };
        let data_root = self.data_root.clone();
        let lang = self.lang;
        self.notify_toast(
            pick(
                lang,
                "正在下载并校验更新包…",
                "Downloading and verifying update…",
            ),
            Tone::Blue,
            cx,
        );
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::updates::stage_update(&manifest, &data_root) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(_) => {
                        this.toast = Some(ToastState {
                            message: pick(
                                lang,
                                "更新包已校验并暂存，退出后安装",
                                "Update verified and staged; installs after exit",
                            )
                            .to_string(),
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
