//! Update discovery, reconciliation and download lifecycle.

use super::prelude::*;
use super::state::*;
use super::download::*;

pub(super) fn ensure_state(app: &AppView, cx: &mut Context<AppView>) {
    if cx.try_global::<UpdatesPage>().is_none() {
        cx.set_global(UpdatesPage::default());
    }
    if let Some(repo) = app.app_data.as_ref().map(|data| data.repos().updates.clone()) {
        let state = cx.global_mut::<UpdatesPage>();
        if state.repo.is_none() {
            state.repo = Some(repo);
        }
    }
    if cx.global::<UpdatesPage>().initial_load_started {
        return;
    }
    cx.global_mut::<UpdatesPage>().initial_load_started = true;
    let repo = cx.global::<UpdatesPage>().repo.clone();
    let data_root = app.data_root.clone();
    let manifest_url = manifest_source(app);
    cx.spawn(async move |this, cx| {
        let (result, installation, restored, ready, ready_sha, restored_error) = cx
            .background_executor()
            .spawn(async move {
                let result = match &repo {
                    Some(repo) => updates::consume_install_result(repo).ok().flatten(),
                    // The shared store imports `last-install.txt` in one
                    // committed transaction; once the database exists the
                    // legacy file must be left to that import.
                    None if data_root.join("pdxnext.sqlite").is_file() => None,
                    // Read-only preview: the migration still needs the file.
                    None => updates::read_install_result(&data_root),
                };
                let installation = Installation::current();
                let mut restored = None;
                let mut restored_error = None;
                let mut ready = None;
                let mut ready_sha = None;
                if let Some(repo) = &repo {
                    if let Ok(Some(updates::TransferRecovery::Ready(path))) =
                        updates::recover_transfer(repo, &data_root)
                    {
                        ready = Some(path);
                    }
                    if let Some(saved) =
                        updates::load_check_state(repo, &manifest_url).ok().flatten()
                    {
                        if saved.status == "failed" {
                            restored_error = saved.last_error;
                        }
                        restored = Some(saved.channel);
                    }
                    if ready.is_none() {
                        if let Some(channel) = &restored {
                            ready = updates::recover_ready_package(repo, channel, &data_root)
                                .ok()
                                .flatten();
                        }
                    }
                }
                if let Some(path) = &ready {
                    ready_sha = updates::sha256_file(path).ok();
                }
                (result, installation, restored, ready, ready_sha, restored_error)
            })
            .await;
        let _ = this.update(cx, |app, cx| {
            if let Some(channel) = restored {
                app.update_channel = channel;
            }
            let sha256 = ready_sha
                .clone()
                .or_else(|| app.update_channel.sha256.clone());
            if ready.is_some() || app.update_channel.sha256.is_none() {
                app.update_channel.sha256 = sha256.clone();
            }
            let state = cx.global_mut::<UpdatesPage>();
            state.last_result = result;
            state.local_failure = None;
            state.installation = installation;
            state.installation_loaded = true;
            if let Some(package) = ready {
                state.package_sha256 = sha256;
                state.package = Some(package);
                state.phase = Phase::Ready;
                state.error = None;
            } else if state.error.is_none() {
                state.error = restored_error;
            }
            notify_updates_if_visible(app, cx);
        });
    })
    .detach();
}

pub(super) fn manifest_source(app: &AppView) -> String {
    let value = app.settings.update_manifest_url.trim();
    if value.is_empty() {
        updates::DEFAULT_MANIFEST_URL.to_string()
    } else {
        value.to_string()
    }
}

/// A check started outside this page (the home menu) can replace the update
/// channel while a verified package is still staged. Installing that package
/// would verify it against the new manifest hash and always fail, so drop it
/// as soon as the channel no longer matches the package it came from.
pub(super) fn reconcile_package(app: &AppView, cx: &mut Context<AppView>) {
    let current = app.update_channel.sha256.clone();
    let data_root = app.data_root.clone();
    let stale = {
        let state = cx.global::<UpdatesPage>();
        if state.phase != Phase::Ready {
            return;
        }
        match state.package.as_ref() {
            Some(package) => {
                let same = match (state.package_sha256.as_deref(), current.as_deref()) {
                    (Some(left), Some(right)) => left.trim().eq_ignore_ascii_case(right.trim()),
                    _ => false,
                };
                (!same).then(|| package.clone())
            }
            None => None,
        }
    };
    let Some(package) = stale else {
        return;
    };
    remove_download_async(package, data_root);
    let state = cx.global_mut::<UpdatesPage>();
    state.phase = Phase::Idle;
    state.package = None;
    state.package_sha256 = None;
    state.error = None;
    state.notice = Some(
        pick(
            app.lang,
                "更新源已变化，请重新检查并下载。",
            "The update source changed. Check and download again.",
        )
        .to_string(),
    );
}

pub(super) fn check(app: &mut AppView, cx: &mut Context<AppView>) {
    if app.update_checking {
        return;
    }
    if matches!(
        cx.global::<UpdatesPage>().phase,
        Phase::Downloading | Phase::Verifying | Phase::Installing
    ) {
        return;
    }
    let source = manifest_source(app);
    let repo = cx.global::<UpdatesPage>().repo.clone();
    let data_root = app.data_root.clone();
    app.update_checking = true;
    {
        let state = cx.global_mut::<UpdatesPage>();
        state.error = None;
        state.notice = None;
        state.local_failure = None;
    }
    cx.notify();
    cx.spawn(async move |this, cx| {
        let repo_for_store = repo.clone();
        let repo_for_task = repo_for_store.clone();
        let result = cx
            .background_executor()
            .spawn(async move {
                updates::check_and_record(&source, repo_for_task.as_ref())
            })
            .await;
        let _ = this.update(cx, |app, cx| {
            app.update_checking = false;
            let state = cx.global_mut::<UpdatesPage>();
            match result {
                Ok(channel) => {
                    let unchanged = channel.sha256.as_deref().is_some_and(|next| {
                        state.package_sha256.as_deref().is_some_and(|previous| {
                            next.trim().eq_ignore_ascii_case(previous.trim())
                        })
                    });
                    let recovered = if unchanged {
                        state.package.clone()
                    } else {
                        if let Some(previous) = state.package.take() {
                            remove_download_async(previous, data_root.clone());
                        }
                        repo_for_store.as_ref().and_then(|repo| {
                            updates::recover_ready_package(repo, &channel, &data_root)
                                .ok()
                                .flatten()
                        })
                    };
                    let ready = recovered.is_some();
                    app.update_channel = channel;
                    state.phase = if ready { Phase::Ready } else { Phase::Idle };
                    state.package = recovered;
                    state.package_sha256 = if ready {
                        app.update_channel.sha256.clone()
                    } else {
                        None
                    };
                    state.transfer = None;
                    state.error = None;
                    state.notice = None;
                    state.local_failure = None;
                }
                Err(error) => {
                    state.error = Some(error.to_string());
                }
            }
            notify_updates_if_visible(app, cx);
        });
    })
    .detach();
}
