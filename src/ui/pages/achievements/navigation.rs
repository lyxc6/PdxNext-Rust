use super::*;
use super::state::AchievementsPage;


/// Show the detail for one achievement. The exit motion is the reverse of
/// this, driven by [`close_achievement_detail`].
pub(super) fn open_achievement_detail(api_name: &str, cx: &mut Context<AppView>) {
    cx.update_global::<AchievementsPage, _>(|state, _| {
        state.detail_open = true;
        state.detail_shown = true;
        // Any pending unmount from a previous exit belongs to an older
        // generation and must not remove the reopened panel.
        state.detail_epoch = state.detail_epoch.wrapping_add(1);
        state.detail_api = Some(api_name.to_string());
        state.raw_open = false;
    });
}

/// Start closing the detail. The panel stays in the tree until its shared
/// motion reaches zero, so the exit animates and a reopen can interrupt it.
pub(super) fn close_achievement_detail(cx: &mut Context<AppView>) {
    let Some(epoch) = cx.update_global::<AchievementsPage, _>(|state, _| {
        if !state.detail_open {
            return None;
        }
        state.detail_open = false;
        state.pending_reveal = None;
        state.detail_epoch = state.detail_epoch.wrapping_add(1);
        Some(state.detail_epoch)
    }) else {
        return;
    };
    // The exit itself is element-driven by the shared motion slot. This
    // one-shot task only drops the invisible panel after that motion has
    // painted its last frame, so its controls leave the focus order even
    // though the page does not re-render on every animation frame.
    let delay = DETAIL_MOTION.duration() + std::time::Duration::from_millis(32);
    cx.spawn(async move |view, cx| {
        cx.background_executor().timer(delay).await;
        let _ = view.update(cx, |_, cx| {
            let stale = cx.update_global::<AchievementsPage, _>(|state, _| {
                if state.detail_epoch != epoch || state.detail_open {
                    return true;
                }
                state.detail_shown = false;
                false
            });
            if !stale {
                cx.notify();
            }
        });
    })
    .detach();
}
