//! Update download, install and confirmation actions.

use super::prelude::*;
use super::state::*;
use super::lifecycle::manifest_source;

pub(super) fn begin_download(app: &mut AppView, cx: &mut Context<AppView>) {
    if matches!(
        cx.global::<UpdatesPage>().phase,
        Phase::Downloading | Phase::Verifying | Phase::Installing
    ) {
        return;
    }
    let installation = cx.global::<UpdatesPage>().installation.clone()
        .or_else(Installation::current);
    let portable = installation.as_ref().is_some_and(|installation| installation.mode == InstallMode::Portable);
    if portable && app.update_channel.portable_download_url.is_none()
        && app.update_channel.available_version.is_some()
    {
        set_error(cx, pick(app.lang, "此版本没有提供便携更新包，请从发布页下载并解压新的 ZIP 以保留便携运行模式。", "This release has no portable ZIP. Download and extract the new ZIP to keep portable mode."));
        return;
    }
    let url = if portable { app.update_channel.portable_download_url.clone() }
        else { app.update_channel.download_url.clone() };
    let Some(url) = url else {
        set_error(cx, pick(app.lang, "更新清单缺少下载地址", "The manifest has no download URL"));
        return;
    };
    let sha256 = if portable { app.update_channel.portable_sha256.clone() }
        else { app.update_channel.sha256.clone() };
    let Some(sha256) = sha256 else {
        set_error(cx, pick(app.lang, "更新清单缺少 SHA-256", "The manifest has no SHA-256"));
        return;
    };
    if !updates::valid_sha256(&sha256) {
        set_error(
            cx,
            pick(app.lang, "更新清单的 SHA-256 格式无效", "The manifest SHA-256 is invalid"),
        );
        return;
    }
    let data_root = app.data_root.clone();
    let repo = cx.global::<UpdatesPage>().repo.clone();
    let manifest_url = manifest_source(app);
    let version = app.update_channel.available_version.clone();
    let package_dir = updates::package_directory(&data_root);
    let package_name = updates::package_file_name(&url);
    let target_path = package_dir.join(package_name);
    let temp_path = target_path.with_extension("part");
    let transfer_id = package_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("update")
        .to_string();
    let transfer = Arc::new(Transfer::default());
    let worker = transfer.clone();
    {
        let state = cx.global_mut::<UpdatesPage>();
        if let Some(previous) = state.package.take() {
            remove_download_async(previous, data_root.clone());
        }
        state.package_sha256 = Some(sha256.clone());
        state.phase = Phase::Downloading;
        state.error = None;
        state.notice = None;
        state.local_failure = None;
        state.transfer = Some(transfer.clone());
    }
    cx.notify();

    std::thread::spawn(move || {
        if let Some(repo) = &repo {
            if let Err(error) = repo.begin_transfer(
                &transfer_id,
                &manifest_url,
                &sha256,
                version.as_deref(),
                &temp_path.to_string_lossy(),
                &target_path.to_string_lossy(),
                None,
            ) {
                if let Ok(mut slot) = worker.result.lock() {
                    *slot = Some(Err(error));
                }
                worker.done.store(true, Ordering::Release);
                return;
            }
        }
        let mut last_write = Instant::now()
            .checked_sub(Duration::from_secs(2))
            .unwrap_or_else(Instant::now);
        let mut last_stage = String::new();
        let progress = worker.clone();
        let progress_repo = repo.clone();
        let progress_transfer_id = transfer_id.clone();
        let result = updates::prepare_staged(
            &url,
            &sha256,
            version.as_deref(),
            &manifest_url,
            repo.as_ref(),
            &data_root,
            &package_dir,
            move |event| {
                match event {
                    DownloadProgress::Downloading { bytes, total } => {
                        progress.received.store(bytes, Ordering::Relaxed);
                        progress.total.store(total.unwrap_or(0), Ordering::Relaxed);
                    }
                    DownloadProgress::Verifying => {
                        progress.verifying.store(true, Ordering::Relaxed);
                    }
                }
                if let Some(repo) = &progress_repo {
                    let stage = if progress.verifying.load(Ordering::Relaxed) {
                        "verify"
                    } else {
                        "download"
                    };
                    if stage != last_stage.as_str()
                        || last_write.elapsed() >= Duration::from_millis(700)
                    {
                        let received = progress.received.load(Ordering::Relaxed) as i64;
                        let total = progress.total.load(Ordering::Relaxed);
                        let total = (total > 0).then_some(total as i64);
                        let _ = repo.update_transfer(
                            &progress_transfer_id,
                            received,
                            total,
                            stage,
                        );
                        last_stage = stage.to_string();
                        last_write = Instant::now();
                    }
                }
                !progress.cancelled.load(Ordering::Relaxed)
            },
        );
        if let Err(error) = &result {
            if let Some(repo) = &repo {
                let stage = if worker.cancelled.load(Ordering::Relaxed) {
                    "cancelled"
                } else {
                    "failed"
                };
                let _ = repo.fail_transfer(&transfer_id, stage, &error.to_string());
            }
            updates::discard_package(&package_dir, &data_root);
        }
        if let Ok(mut slot) = worker.result.lock() {
            *slot = Some(result);
        }
        worker.done.store(true, Ordering::Release);
    });

    cx.spawn(async move |this, cx| loop {
        let finished = transfer.done.load(Ordering::Acquire);
        let received = transfer.received.load(Ordering::Relaxed);
        let cancelled = transfer.cancelled.load(Ordering::Relaxed);
        let _ = this.update(cx, |app, cx| {
            let state = cx.global_mut::<UpdatesPage>();
            state.phase = if finished {
                Phase::Idle
            } else if transfer.verifying.load(Ordering::Relaxed) {
                Phase::Verifying
            } else if received > 0 {
                Phase::Downloading
            } else {
                state.phase
            };
            if finished {
                let result = transfer
                    .result
                    .lock()
                    .ok()
                    .and_then(|mut result| result.take());
                match result {
                    Some(Ok(package)) => {
                        state.phase = Phase::Ready;
                        state.package = Some(package);
                        state.notice = None;
                    }
                    Some(Err(_)) if cancelled => {
                        state.notice = Some(
                            pick(app.lang, "下载已取消。", "Download cancelled.").to_string(),
                        );
                    }
                    Some(Err(error)) => {
                        state.error = Some(error.to_string());
                        state.package_sha256 = None;
                    }
                    None => {
                        state.error = Some(
                            pick(app.lang, "下载结果不可用", "The download result is unavailable")
                                .to_string(),
                        );
                    }
                }
            }
            notify_updates_if_visible(app, cx);
        });
        if finished {
            break;
        }
        cx.background_executor()
            .timer(Duration::from_millis(120))
            .await;
    })
    .detach();
}

/// Background work keeps updating page state, but only the visible page asks
/// for frames. Returning to the page renders the latest state immediately.
pub(super) fn notify_updates_if_visible(app: &AppView, cx: &mut Context<AppView>) {
    if app.route == Route::Updates {
        cx.notify();
    }
}

pub(super) fn cancel_download(_app: &mut AppView, cx: &mut Context<AppView>) {
    let state = cx.global_mut::<UpdatesPage>();
    if let Some(transfer) = state.transfer.as_ref() {
        transfer.cancelled.store(true, Ordering::Relaxed);
    }
    cx.notify();
}

pub(super) fn install(app: &mut AppView, cx: &mut Context<AppView>) {
    if matches!(cx.global::<UpdatesPage>().phase, Phase::Installing) {
        return;
    }
    let package = cx.global::<UpdatesPage>().package.clone();
    let Some(package) = package else {
        set_error(cx, pick(app.lang, "没有已校验的安装包", "No verified package is ready"));
        return;
    };
    let portable = Installation::current()
        .is_some_and(|installation| installation.mode == InstallMode::Portable);
    let sha256 = if portable { app.update_channel.portable_sha256.clone() }
        else { app.update_channel.sha256.clone() };
    let Some(sha256) = sha256 else {
        set_error(cx, pick(app.lang, "更新清单缺少 SHA-256", "The manifest has no SHA-256"));
        return;
    };
    let lang = app.lang;
    let data_root = app.data_root.clone();
    let repo = cx.global::<UpdatesPage>().repo.clone();
    {
        let state = cx.global_mut::<UpdatesPage>();
        state.phase = Phase::Installing;
        state.error = None;
        state.notice = None;
    }
    cx.notify();
    // Hashing the package and waiting for the helper to signal readiness can
    // take seconds. Keep it off the UI thread and only return to the UI for the
    // final state change.
    cx.spawn(async move |this, cx| {
        let result = cx
            .background_executor()
            .spawn(async move {
                let Some(installation) = Installation::current() else {
                    return Err((pick(
                        lang,
                        "无法定位当前程序",
                        "Could not locate the running application",
                    )
                    .to_string(), false));
                };
                if let Err(error) = updates::launch_installer(&package, &sha256, &installation, &data_root) {
                    return Err((error.to_string(), true));
                }
                if let Some(repo) = &repo {
                    let mode = match installation.mode {
                        InstallMode::Portable => "portable",
                        InstallMode::PerUser => "perUser",
                        InstallMode::PerMachine => "perMachine",
                    };
                    let _ = repo.record_handoff(&sha256, mode, true);
                }
                Ok(())
            })
            .await;
        let _ = this.update(cx, |app, cx| {
            let state = cx.global_mut::<UpdatesPage>();
            match result {
                Ok(()) => {
                    state.notice = Some(
                        pick(
                            app.lang,
                            "PdxNext 将退出，安装完成后自动重新启动。",
                            "PdxNext will exit and restart after installing.",
                        )
                        .to_string(),
                    );
                    cx.notify();
                    cx.quit();
                }
                Err((error, can_retry)) => {
                    if can_retry {
                        state.phase = Phase::Ready;
                        state.error = None;
                        let unchanged = pick(
                            app.lang,
                            "更新未开始，当前版本未改动。",
                            "The update did not start; the current version is unchanged.",
                        );
                        state.local_failure = Some(format!("{unchanged}\n{error}"));
                    } else {
                        state.phase = Phase::Idle;
                        state.error = Some(error);
                    }
                    cx.notify();
                }
            }
        });
    })
    .detach();
}

pub(super) fn confirm_install(app: &mut AppView, window: &mut Window, cx: &mut Context<AppView>) {
    let lang = app.lang;
    let entity = cx.entity().downgrade();
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let entity = entity.clone();
        dialog
            .confirm()
            .title(pick(lang, "安装更新", "Install update"))
            .description(pick(
                lang,
                "PdxNext 将退出，安装程序会在替换完成后重新启动应用。",
                "PdxNext will exit, install the update, and restart the app.",
            ))
            .ok_text(pick(lang, "安装并重启", "Install and restart"))
            .cancel_text(pick(lang, "取消", "Cancel"))
            .on_ok(move |_, _, cx| {
                let _ = entity.update(cx, |view, cx| install(view, cx));
                true
            })
    });
}

pub(super) fn set_error(cx: &mut Context<AppView>, message: &str) {
    let state = cx.global_mut::<UpdatesPage>();
    state.error = Some(message.to_string());
    cx.notify();
}

pub(super) fn remove_download(package: &Path, data_root: &Path) {
    let Some(directory) = package.parent() else {
        return;
    };
    let updates_root = data_root.join("updates");
    if directory.starts_with(&updates_root)
        && directory
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("package-"))
    {
        let _ = std::fs::remove_dir_all(directory);
    }
}

/// Directory cleanup can touch many files; never do it while painting.
pub(super) fn remove_download_async(package: PathBuf, data_root: PathBuf) {
    std::thread::spawn(move || remove_download(&package, &data_root));
}
