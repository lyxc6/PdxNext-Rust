//! Update page entry and store attachment.

use super::prelude::*;
use super::state::*;
use super::download::*;
use super::lifecycle::*;
use super::widgets::*;
use super::status::*;
use super::sections::*;

/// Render with the unified Store supplied by the shell.
///
/// The shell only needs to call this once the shared `Store` handle exists;
/// the page never opens its own database.
pub(super) fn render_with_store(
    app: &mut AppView,
    repo: crate::store::UpdateRepo,
    cx: &mut Context<AppView>,
) -> AnyElement {
    attach_store(repo, cx);
    render(app, cx)
}

pub(crate) fn attach_store(repo: crate::store::UpdateRepo, cx: &mut Context<AppView>) {
    if cx.try_global::<UpdatesPage>().is_none() {
        cx.set_global(UpdatesPage::default());
    }
    cx.global_mut::<UpdatesPage>().repo = Some(repo);
}

/// A check/download started from the home menu uses the same shared Store as
/// the page. Adopt its verified package, and consume any install result left
/// by a helper, so the page never starts with stale memory state.
pub(crate) fn shell_check_finished(
    app: &mut AppView,
    cx: &mut Context<AppView>,
    channel: &UpdateChannel,
    ready: Option<PathBuf>,
) {
    let Some(repo) = app.app_data.as_ref().map(|data| data.repos().updates.clone()) else {
        return;
    };
    if cx.try_global::<UpdatesPage>().is_none() {
        cx.set_global(UpdatesPage::default());
    }
    let state = cx.global_mut::<UpdatesPage>();
    state.repo = Some(repo.clone());
    if !state.initial_load_started {
        // The first page render still owns initial load, installation mode
        // detection and result consumption.
        return;
    }
    if let Ok(Some(result)) = updates::consume_install_result(&repo) {
        state.last_result = Some(result);
    }
    if let Some(package) = ready {
        state.phase = Phase::Ready;
        state.package = Some(package);
        state.package_sha256 = channel.sha256.clone();
    } else {
        if let Some(previous) = state.package.take() {
            remove_download_async(previous, app.data_root.clone());
        }
        state.phase = Phase::Idle;
        state.package_sha256 = None;
    }
    state.error = None;
    state.local_failure = None;
}

pub(in crate::ui::pages) fn render(app: &mut AppView, cx: &mut Context<AppView>) -> AnyElement {
    ensure_state(app, cx);
    reconcile_package(app, cx);
    let lang = app.lang;
    let channel = app.update_channel.clone();
    let checking = app.update_checking;
    let state = cx.global::<UpdatesPage>();
    let phase = state.phase;
    let installation = state.installation.clone();
    let installation_loaded = state.installation_loaded;
    let error = state.error.clone();
    let notice = state.notice.clone();
    let last_result = state.last_result.clone();
    let local_failure = state.local_failure.clone();
    let cancelling = state
        .transfer
        .as_ref()
        .is_some_and(|transfer| transfer.cancelled.load(Ordering::Relaxed));
    let received = state
        .transfer
        .as_ref()
        .map(|transfer| transfer.received.load(Ordering::Relaxed))
        .unwrap_or(0);
    let total = state
        .transfer
        .as_ref()
        .map(|transfer| transfer.total.load(Ordering::Relaxed))
        .filter(|total| *total > 0);
    let busy = matches!(phase, Phase::Downloading | Phase::Verifying | Phase::Installing);
    let has_package = state.package.is_some() && phase == Phase::Ready;
    let has_update = channel.available_version.is_some();
    let can_download = has_update
        && channel.download_url.is_some()
        && channel.sha256.as_deref().is_some_and(updates::valid_sha256)
        && !busy;

    let status = if cancelling && matches!(phase, Phase::Downloading | Phase::Verifying) {
        pick(lang, "正在取消下载", "Cancelling download").to_string()
    } else {
        status_text(lang, &channel, phase, checking, has_package)
    };
    let status_note = if cancelling && matches!(phase, Phase::Downloading | Phase::Verifying) {
        pick(
            lang,
            "正在停止传输并清理临时安装包。",
            "Stopping the transfer and cleaning up the temporary package.",
        )
        .to_string()
    } else {
        status_note(lang, &channel, phase, received, total)
    };
    let retrying = error.is_some() || local_failure.is_some();
    let retry_check = retrying
        || last_result
            .as_ref()
            .is_some_and(|(ok, _)| !*ok);
    let primary = primary_action(
        lang,
        phase,
        checking,
        has_package,
        can_download,
        cancelling,
        retrying,
        retry_check,
        app.prefs.reduced_motion || cx.reduce_motion(),
        cx,
    );
    let status_key = MotionSlot::key(
        "updates-status",
        (
            status.as_str(),
            checking,
            cancelling,
            has_package,
            error.is_some(),
            channel.available_version.as_deref(),
            channel.checked_at.as_deref(),
        ),
    );
    let status_run = {
        let state = cx.global_mut::<UpdatesPage>();
        state
            .status_motion
            .get_or_insert_with(|| MotionSlot::new("updates-status"))
            .advance(status_key, 1.0)
    };
    let resolution = motion::resolution(
        &app.settings.ui_motion,
        app.prefs.reduced_motion || cx.reduce_motion(),
    );
    let slide = if resolution == MotionResolution::Animate {
        4.0
    } else {
        0.0
    };
    let status_row = row(status, Some(status_note), primary);
    let status_row = if (status_run.from() - status_run.target()).abs() < f32::EPSILON {
        status_row.into_any_element()
    } else {
        status_run.animate(
            MotionSpec::fade_slide(4.0),
            resolution,
            status_row,
            move |row, value| {
                row.relative()
                    .top(px((1.0 - value) * slide))
                    .opacity(value)
            },
        )
    };
    let mut update_group = group(pick(lang, "更新", "Updates")).child(status_row);
    if matches!(phase, Phase::Downloading | Phase::Verifying) {
        update_group = update_group.child(progress_row(lang, phase, received, total));
    }

    let mut content = div()
        .w_full()
        .flex()
        .flex_col()
        .gap_6()
        .child(update_group);

    if let Some((ok, detail)) = last_result {
        content = content.child(install_result_alert(app, ok, detail, cx));
    }
    if let Some(detail) = local_failure {
        content = content.child(
            Alert::warning("updates-install-failed", detail)
                .title(pick(lang, "本次更新未完成", "This update did not complete"))
                .w_full(),
        );
    }
    if let Some(error) = error {
        content = content.child(
            Alert::error("updates-error", error)
                .title(pick(lang, "更新未完成", "Update failed"))
                .w_full(),
        );
    }
    if let Some(notice) = notice {
        content = content.child(Alert::info("updates-notice", notice).w_full());
    }
    if channel.checked_at.is_some() {
        content = content.child(release_group(lang, &channel));
    }
    content = content.child(installation_group(
        app,
        lang,
        installation.as_ref(),
        installation_loaded,
    ));

    app.settings_section(SettingsSection::Updates, content.into_any_element(), cx)
}
