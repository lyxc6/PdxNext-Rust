use super::*;
use super::preferences::default_icon_prewarm;
use super::preferences::default_refresh_minutes;


/// Which of the two achievement views is open.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub(super) enum AchievementView {
    #[default]
    List,
    Wall,
}

/// What the collection wall shows.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub(super) enum WallScope {
    #[default]
    Unlocked,
    All,
}

/// When the achievements for the active game are refreshed automatically.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RefreshPolicy {
    Off,
    /// Once the game process started from the launcher exits.
    #[default]
    AfterExit,
    /// Every `refresh_minutes` while the achievements page is open.
    Interval,
}

/// One on-demand translation of an achievement description.
#[derive(Clone, Debug, Default)]
pub(super) struct TranslationState {
    pub(super) api_name: String,
    pub(super) text: Option<BilingualText>,
    pub(super) error: Option<String>,
    pub(super) loading: bool,
}

/// Page state that survives navigation. It lives in a GPUI global, the same
/// shape the accounts and updates pages use, so the shell needs no new fields
/// for sorting, view mode or the detail panel.
pub(super) struct AchievementsPage {
    pub(super) view: AchievementView,
    pub(super) wall_scope: WallScope,
    pub(super) sort: AchievementSort,
    pub(super) rarity: RarityFilter,
    pub(super) detail_open: bool,
    /// Still rendered while the exit motion runs after `detail_open` is off.
    pub(super) detail_shown: bool,
    /// Hidden achievements the user explicitly revealed this session.
    pub(super) revealed: HashSet<String>,
    /// Achievements the user pinned for the tracked filter.
    pub(super) tracked: HashSet<String>,
    /// Secondary list filters kept beside the main state filter.
    pub(super) only_tracked: bool,
    pub(super) only_hidden: bool,
    /// Whether the detail panel shows the original achievement script.
    pub(super) raw_open: bool,
    /// Achievement the technical fold belongs to, so switching rows closes it.
    pub(super) detail_api: Option<String>,
    /// The hidden achievement waiting for the reveal confirmation.
    pub(super) pending_reveal: Option<String>,
    pub(super) translation: Option<TranslationState>,
    pub(super) translation_epoch: u64,
    pub(super) prefs_path: Option<PathBuf>,
    /// Data root the store-backed preferences belong to.
    pub(super) data_root: Option<PathBuf>,
    /// Keeps the collection wall's scroll position across view switches.
    pub(super) wall_scroll: ScrollHandle,
    /// The game the transient state below belongs to.
    pub(super) game_id: Option<String>,
    /// Whether the detail was rendered in overlay-drawer mode last frame.
    /// Crossing the 1040 DIP boundary either way restarts the detail motion
    /// so a horizontal offset can never stick to a wide panel.
    pub(super) detail_drawer_mode: Option<bool>,
    pub(super) view_motion: motion::MotionSlot,
    pub(super) view_motion_key: u64,
    pub(super) detail_motion: motion::MotionSlot,
    pub(super) detail_motion_key: u64,
    /// Cancels a pending post-exit unmount when the panel reopens or the game
    /// changes before the exit motion has finished.
    pub(super) detail_epoch: u64,
    /// Warm every icon of the active game by default.
    pub(super) icon_prewarm: bool,
    pub(super) refresh_policy: RefreshPolicy,
    pub(super) refresh_minutes: u32,
    /// Cancels icon downloads started under an older prewarm choice.
    pub(super) icon_warm_epoch: u64,
}

impl Default for AchievementsPage {
    fn default() -> Self {
        Self {
            view: AchievementView::List,
            wall_scope: WallScope::Unlocked,
            sort: AchievementSort::Default,
            rarity: RarityFilter::All,
            detail_open: false,
            detail_shown: false,
            revealed: HashSet::new(),
            tracked: HashSet::new(),
            only_tracked: false,
            only_hidden: false,
            raw_open: false,
            detail_api: None,
            pending_reveal: None,
            translation: None,
            translation_epoch: 0,
            prefs_path: None,
            data_root: None,
            wall_scroll: ScrollHandle::new(),
            game_id: None,
            detail_drawer_mode: None,
            view_motion: motion::MotionSlot::new("achievement-view"),
            view_motion_key: 0,
            detail_motion: motion::MotionSlot::new("achievement-detail"),
            detail_motion_key: 0,
            detail_epoch: 0,
            icon_prewarm: true,
            refresh_policy: RefreshPolicy::AfterExit,
            refresh_minutes: 30,
            icon_warm_epoch: 0,
        }
    }
}

impl Global for AchievementsPage {}

/// The small subset of page state that is written to disk.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct PagePreferences {
    pub(super) view: AchievementView,
    pub(super) wall_scope: WallScope,
    pub(super) sort: AchievementSort,
    pub(super) rarity: RarityFilter,
    pub(super) filter: Option<crate::achievements::AchievementFilter>,
    #[serde(default)]
    pub(super) tracked: Vec<String>,
    #[serde(default)]
    pub(super) only_tracked: bool,
    #[serde(default)]
    pub(super) only_hidden: bool,
    #[serde(default = "default_icon_prewarm")]
    pub(super) icon_prewarm: bool,
    #[serde(default)]
    pub(super) refresh_policy: RefreshPolicy,
    #[serde(default = "default_refresh_minutes")]
    pub(super) refresh_minutes: u32,
}

/// The list geometry.
pub(super) struct Metrics {
    pub(super) icon: f32,
    pub(super) time: f32,
    pub(super) global: f32,
    pub(super) height: f32,
    pub(super) mark: f32,
}

pub(crate) fn ensure_page_state(app: &mut AppView, cx: &mut Context<AppView>) {
    if cx.try_global::<AchievementsPage>().is_some() {
        return;
    }
    let data_root = app.data_root.clone();
    let legacy_path = data_root
        .join("achievement-cache")
        .join("page-preferences.json");
    cx.set_global(AchievementsPage {
        data_root: Some(data_root.clone()),
        prefs_path: Some(legacy_path.clone()),
        ..AchievementsPage::default()
    });
    // Opening the store, importing the legacy document and reading it all run
    // on the background executor, so the UI thread never touches the disk.
    cx.spawn(async move |view, cx| {
        let preferences = cx
            .background_executor()
            .spawn(async move {
                let documents = crate::app_data::shared_repos(&data_root)?.documents;
                if let Some(text) = documents.get(PREFERENCES_DOCUMENT_KEY)? {
                    return Ok::<_, crate::contracts::AppError>(
                        serde_json::from_str::<PagePreferences>(&text).ok(),
                    );
                }
                // The legacy JSON stays a read-only import source until the
                // store owns the value. It is never written again.
                Ok(std::fs::read_to_string(&legacy_path)
                    .ok()
                    .and_then(|text| serde_json::from_str::<PagePreferences>(&text).ok()))
            })
            .await;
        let Ok(Some(preferences)) = preferences else {
            return;
        };
        let _ = view.update(cx, |this, cx| {
            if let Some(filter) = preferences.filter {
                this.achievement_filter = sanitized_filter(filter);
            }
            let prewarm = {
                let state = cx.global_mut::<AchievementsPage>();
                state.view = preferences.view;
                state.wall_scope = preferences.wall_scope;
                state.sort = preferences.sort;
                state.rarity = preferences.rarity;
                state.tracked = preferences.tracked.into_iter().collect();
                state.only_tracked = preferences.only_tracked;
                state.only_hidden = preferences.only_hidden;
                state.icon_prewarm = preferences.icon_prewarm;
                state.refresh_policy = preferences.refresh_policy;
                state.refresh_minutes = preferences.refresh_minutes.clamp(1, 1440);
                if !state.icon_prewarm {
                    state.icon_warm_epoch = state.icon_warm_epoch.wrapping_add(1);
                }
                state.icon_prewarm
            };
            if prewarm {
                this.load_achievement_icons(cx);
            }
            this.restart_achievement_refresh_schedule(cx);
            cx.notify();
        });
    })
    .detach();
}

/// The two internal hidden/visible filters have no toolbar control, so a
/// persisted value from an older build opens on All.
fn sanitized_filter(
    filter: crate::achievements::AchievementFilter,
) -> crate::achievements::AchievementFilter {
    use crate::achievements::AchievementFilter;
    match filter {
        AchievementFilter::Hidden | AchievementFilter::Visible => AchievementFilter::All,
        other => other,
    }
}
