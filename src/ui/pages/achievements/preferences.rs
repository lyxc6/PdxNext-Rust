use super::*;
use super::state::RefreshPolicy;
use super::state::AchievementsPage;
use super::state::PagePreferences;


pub(super) fn default_icon_prewarm() -> bool {
    true
}

pub(super) fn default_refresh_minutes() -> u32 {
    30
}

/// Whether the active game's achievement icons should be warmed in the
/// background. Defaults to on before the page preferences have loaded.
pub(crate) fn icon_prewarm_enabled(cx: &App) -> bool {
    cx.try_global::<AchievementsPage>()
        .map(|state| state.icon_prewarm)
        .unwrap_or(true)
}

/// Generation of the current prewarm choice. Downloads started under an
/// older generation stop instead of filling the cache after the user turned
/// prewarming off or switched games.
pub(crate) fn icon_warm_epoch(cx: &App) -> u64 {
    cx.try_global::<AchievementsPage>()
        .map(|state| state.icon_warm_epoch)
        .unwrap_or(0)
}

/// Whether a finished game process should refresh the achievements.
pub(crate) fn refresh_after_exit(cx: &App) -> bool {
    cx.try_global::<AchievementsPage>()
        .map(|state| state.refresh_policy == RefreshPolicy::AfterExit)
        .unwrap_or(true)
}

/// The interval in minutes when timed refresh is selected.
pub(crate) fn refresh_interval_minutes(cx: &App) -> Option<u32> {
    let state = cx.try_global::<AchievementsPage>()?;
    (state.refresh_policy == RefreshPolicy::Interval)
        .then(|| state.refresh_minutes.clamp(1, 1440))
}

pub(super) fn toggle_icon_prewarm(app: &mut AppView, cx: &mut Context<AppView>) {
    let enabled = cx.update_global::<AchievementsPage, _>(|state, _| {
        state.icon_prewarm = !state.icon_prewarm;
        if !state.icon_prewarm {
            state.icon_warm_epoch = state.icon_warm_epoch.wrapping_add(1);
        }
        state.icon_prewarm
    });
    let filter = app.achievement_filter.clone();
    queue_page_preferences(cx, &filter);
    if enabled {
        app.load_achievement_icons(cx);
    }
    cx.notify();
}

pub(super) fn choose_refresh_policy(
    app: &mut AppView,
    policy: RefreshPolicy,
    minutes: u32,
    cx: &mut Context<AppView>,
) {
    cx.update_global::<AchievementsPage, _>(|state, _| {
        state.refresh_policy = policy;
        state.refresh_minutes = minutes.clamp(1, 1440);
    });
    let filter = app.achievement_filter.clone();
    queue_page_preferences(cx, &filter);
    app.restart_achievement_refresh_schedule(cx);
    cx.notify();
}

/// Queue the preference write on the background executor.
pub(super) fn queue_page_preferences(
    cx: &mut Context<AppView>,
    filter: &crate::achievements::AchievementFilter,
) {
    let (data_root, text) = {
        let state = cx.global::<AchievementsPage>();
        let Some(data_root) = state.data_root.clone() else {
            return;
        };
        let mut tracked: Vec<String> = state.tracked.iter().cloned().collect();
        tracked.sort();
        let preferences = PagePreferences {
            view: state.view,
            wall_scope: state.wall_scope,
            sort: state.sort,
            rarity: state.rarity,
            filter: Some(filter.clone()),
            tracked,
            only_tracked: state.only_tracked,
            only_hidden: state.only_hidden,
            icon_prewarm: state.icon_prewarm,
            refresh_policy: state.refresh_policy,
            refresh_minutes: state.refresh_minutes,
        };
        let Ok(text) = serde_json::to_string(&preferences) else {
            return;
        };
        (data_root, text)
    };
    cx.background_executor()
        .spawn(async move {
            if let Ok(repos) = crate::app_data::shared_repos(&data_root) {
                let _ = repos.documents.put(PREFERENCES_DOCUMENT_KEY, &text);
            }
        })
        .detach();
}

/// Drop transient detail, reveal and translation state when the active game
/// changes, so results from the previous game can never appear in the new
/// one.
pub(super) fn sync_game_context(cx: &mut Context<AppView>, game_id: &str) {
    let changed = cx
        .global::<AchievementsPage>()
        .game_id
        .as_deref()
        != Some(game_id);
    if !changed {
        return;
    }
    cx.update_global::<AchievementsPage, _>(|page, _| {
        page.game_id = Some(game_id.to_string());
        page.detail_open = false;
        page.detail_shown = false;
        page.detail_epoch = page.detail_epoch.wrapping_add(1);
        page.detail_drawer_mode = None;
        page.pending_reveal = None;
        page.raw_open = false;
        page.detail_api = None;
        page.translation = None;
        page.translation_epoch = page.translation_epoch.wrapping_add(1);
        page.revealed.clear();
    });
}
