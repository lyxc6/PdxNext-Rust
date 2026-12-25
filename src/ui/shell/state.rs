//! Shell-owned state types.

use super::prelude::*;

#[derive(Default)]
pub(super) struct RoutePersistence {
    pub(super) pending: std::sync::Mutex<Option<&'static str>>,
    pub(super) writer: std::sync::Mutex<()>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadState {
    Loading,
    Ready,
    Error(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModFilter {
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModSort {
    NameAsc,
    EnabledFirst,
    SizeDesc,
}

impl ModSort {
    pub fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::NameAsc, Lang::Zh) => "名称 A–Z",
            (Self::EnabledFirst, Lang::Zh) => "已启用优先",
            (Self::SizeDesc, Lang::Zh) => "占用大小",
            (Self::NameAsc, Lang::En) => "Name A–Z",
            (Self::EnabledFirst, Lang::En) => "Enabled first",
            (Self::SizeDesc, Lang::En) => "Size",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlaysetAction {
    Create,
    Rename(String),
    Import,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingConfirmAction {
    Launch(Box<crate::launch::checked::Review>, bool),
    DeletePlayset(String),
    Save(crate::ui::pages::saves::Operation),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryFilter {
    All,
    Full,
    LaunchOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticsTab {
    Performance,
    Logs,
}

#[derive(Clone, Debug)]
pub struct UiPrefs {
    pub auto_scan: bool,
    pub reduced_motion: bool,
}

/// Retain decoded pixels until the successor for the same game is drawable.
#[derive(Clone, Debug)]
pub(crate) struct HomeBackdropFrame {
    pub(super) light_backdrop: Option<bool>,
    pub(super) image: std::sync::Arc<gpui::RenderImage>,
    pub(super) fit: crate::settings::BackgroundFit,
    pub(super) offset: Option<(f32, f32)>,
    pub(super) size: Option<(f32, f32)>,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            auto_scan: true,
            reduced_motion: false,
        }
    }
}

pub struct AppView {
    pub(crate) route: Route,
    pub(crate) lang: Lang,
    pub(crate) narrow: bool,
    /// Route whose content was last rendered. The shared page transition
    /// only replays when this differs, never for plain re-renders.
    pub(crate) page_transition_route: Route,
    pub(crate) page_transition_epoch: u64,
    /// Actual page content area in DIP for this frame: window minus the
    /// painted sidebar width, the 36 DIP title row and the page margins.
    /// Pages use it to size charts and popovers to what is really visible
    /// instead of the whole window.
    pub(crate) content_width: f32,
    pub(crate) content_height: f32,
    /// Resolved typography for the window: density, size, scale and family.
    pub(crate) typography: crate::ui::theme::Typography,
    pub(crate) options: Option<LaunchOptions>,
    pub(crate) effective: Option<LaunchOptions>,
    pub(crate) unloaded_preview: Option<super::unloaded_preview::UnloadedPreviewConfig>,
    pub(crate) load_state: LoadState,
    pub(crate) snapshot: Option<Snapshot>,
    pub(crate) mods: Vec<ModEntry>,
    pub(crate) mod_inventory_revision: u64,
    pub(crate) mod_library_cache: std::cell::RefCell<crate::ui::pages::mod_library::ModLibraryCache>,
    pub(crate) action_error: Option<String>,
    pub(crate) saving: bool,
    pub(crate) search: Entity<InputState>,
    pub(crate) mod_query: String,
    pub(crate) mod_filter: ModFilter,
    pub(crate) mod_sort: ModSort,
    pub(crate) selected_mod_id: Option<String>,
    pub(crate) checked_mods: HashSet<String>,
    pub(crate) list_focus: FocusHandle,
    pub(crate) root_focus: FocusHandle,
    pub(crate) scroll_handle: UniformListScrollHandle,
    pub(crate) epoch: u64,
    pub(crate) launch_busy: bool,
    pub(crate) confirm: Option<ConfirmState>,
    pub(crate) pending_confirm_action: Option<PendingConfirmAction>,
    pub(crate) toast: Option<ToastState>,
    /// Bumped for every toast push or pause; a timer may only close the toast
    /// when its own generation is still current.
    pub(crate) toast_generation: u64,
    /// Hovering (or focusing) the toast pauses its countdown.
    pub(crate) toast_paused: bool,
    /// Message the running toast timer was armed for (fallback detection for
    /// direct `toast` assignments).
    pub(crate) toast_armed: Option<String>,
    pub(crate) prefs: UiPrefs,
    pub(crate) games: Vec<GameInstallation>,
    pub(crate) active_game_id: Option<String>,
    pub(crate) loaded_once: bool,
    pub(crate) product_read_only: bool,
    pub(crate) product_revision: Option<String>,
    pub(crate) product_warnings: Vec<String>,
    pub(crate) settings_store: SettingsStore,
    pub(super) last_restorable_route: Route,
    pub(super) route_persistence: std::sync::Arc<RoutePersistence>,
    pub(crate) settings: AppSettings,
    pub(crate) window_topmost_applied: Option<bool>,
    pub(crate) window_topmost_attempts: u32,
    pub(crate) data_root: PathBuf,
    /// Shared SQLite handle for this data root (same database as the MCP
    /// helper). Opened once per process; `None` only when the store cannot be
    /// opened, in which case pages keep their legacy fallbacks.
    pub(crate) app_data: Option<crate::app_data::AppData>,
    pub(crate) update_channel: UpdateChannel,
    pub(crate) update_checking: bool,
    pub(crate) settings_input: Entity<InputState>,
    pub(crate) settings_fields: crate::ui::pages::settings::SettingsInputs,
    pub(crate) proxy_draft: String,
    pub(crate) mcp_page: crate::ui::pages::mcp::McpPageState,
    pub(crate) diagnostics: Option<crate::diagnostics::SystemDiagnostics>,
    pub(crate) diagnostics_loading: bool,
    pub(crate) diagnostics_view: crate::ui::pages::diagnostics::DiagnosticsView,
    pub(crate) diagnostics_report_path: Option<PathBuf>,
    pub(crate) saves_page: crate::ui::pages::saves::SavesPage,
    /// Current-game home news state, owned by the home page module.
    pub(crate) home_news: crate::ui::pages::home_page::HomeNewsState,
    pub(crate) achievements_state: Option<crate::achievements::AchievementLoad>,
    pub(crate) achievements_game_id: Option<String>,
    /// Monotonic counter that identifies the newest achievement request.
    pub(crate) achievements_request: u64,
    pub(crate) achievements_loading: bool,
    pub(crate) achievements_error: Option<String>,
    pub(crate) achievement_query: String,
    pub(crate) achievement_filter: crate::achievements::AchievementFilter,
    pub(crate) achievement_selected: Option<String>,
    pub(crate) achievement_input: Entity<InputState>,
    /// Focus handle of the achievement list.
    pub(crate) achievement_list_focus: FocusHandle,
    /// Scroll handle of the achievement list.
    pub(crate) achievement_scroll: UniformListScrollHandle,
    /// Local copies of the achievement icons, keyed by their url.
    pub(crate) achievement_icons: HashMap<String, PathBuf>,
    /// Downloads already queued, keyed by url, with the request and prewarm
    /// generation that queued them so stale lanes cannot block a new load.
    pub(super) achievement_icons_in_flight: HashMap<String, (u64, u64)>,
    /// Generation of the timed achievement refresh loop.
    pub(super) achievement_refresh_epoch: u64,
    pub(crate) crash_page: crate::ui::pages::crash::CrashPageState,
    pub(crate) playsets: Vec<PlaySet>,
    pub(crate) playsets_error: Option<String>,
    pub(crate) selected_playset_id: Option<String>,
    pub(crate) playset_page: crate::ui::pages::playsets::PlaysetPageState,
    /// Interaction state machine for the two-column and add-picker playset
    /// workflow. Persistence always goes through its adapter.
    pub(crate) playset_interaction: crate::ui::pages::playsets::PlaysetInteraction,
    pub(crate) playset_action: PlaysetAction,
    pub(crate) playset_input: Entity<InputState>,
    pub(crate) playset_draft: String,
    pub(crate) playset_candidate_query: String,
    pub(crate) playset_candidate_input: Entity<InputState>,
    pub(crate) playset_search_query: String,
    pub(crate) playset_search_input: Entity<InputState>,
    pub(crate) dlc_page: crate::ui::pages::dlc::DlcPage,
    pub(crate) workshop_ui: crate::ui::pages::workshop::WorkshopUi,
    pub(crate) library_input: Entity<InputState>,
    pub(crate) library_draft: String,
    pub(crate) library_filter: LibraryFilter,
    pub(crate) library_selected_id: Option<String>,
    pub(crate) library_home_pending: Option<String>,
    pub(super) library_home_prepare: Option<(String, bool, gpui::Task<()>)>,
    pub(crate) library_list_focus: FocusHandle,
    pub(crate) library_scroll: UniformListScrollHandle,
    pub(crate) library_art: crate::ui::pages::library::GameArtCache,

    /// Whether the navigation sidebar is currently collapsed (56 DIP).
    pub(crate) sidebar_collapsed: bool,
    /// Monotonic id so each manual toggle restarts the 160 ms width animation.
    pub(crate) sidebar_anim_epoch: u64,
    /// Width the current sidebar animation started from (mid-flight safe).
    pub(crate) sidebar_anim_from: f32,
    /// Target width of the running sidebar animation.
    pub(crate) sidebar_anim_target: f32,
    /// Last painted sidebar width, shared with the animation closure.
    pub(crate) sidebar_anim_width: Rc<Cell<f32>>,
    /// Route the sliding selection indicator is currently animating to.
    pub(super) sidebar_indicator_route: Option<Route>,
    /// Top edge the indicator animation started from (mid-flight safe).
    pub(super) sidebar_indicator_from: f32,
    /// Target top edge of the running indicator animation.
    pub(super) sidebar_indicator_target: f32,
    /// Monotonic id so each route change restarts the 180 ms slide.
    pub(super) sidebar_indicator_epoch: u64,
    /// Last painted indicator top, shared with the animation closure.
    pub(super) sidebar_indicator_y: Rc<Cell<f32>>,
    /// Hovered navigation row and the generation of its one-shot icon bounce.
    pub(super) sidebar_hover: Option<Route>,
    pub(super) sidebar_hover_epoch: u64,
    /// Palette generation already pushed into the Kit component theme.
    pub(super) kit_palette_generation: u64,
    /// Keeps the Windows appearance observer alive for the window's lifetime.
    pub(super) appearance_subscription: Option<Subscription>,




    /// Identity of the artwork currently fading in.
    pub(super) home_backdrop_key: String,
    pub(super) home_fade_start: Option<std::time::Instant>,
    pub(super) home_owner: Option<(String, PathBuf)>,
    pub(super) home_saved: String,
    pub(super) home_write: Option<gpui::Task<()>>,
    pub(crate) home_restoring: bool,
    pub(crate) home_playset_pending: bool,
    pub(crate) home_playset_name: Option<String>,
    pub(crate) home_preview_game: Option<GameInstallation>,
    pub(crate) home_preview_logo: Option<std::sync::Arc<gpui::RenderImage>>,
    /// Artwork that is fading out.
    pub(super) home_backdrop_prev: Option<HomeBackdropFrame>,
    /// Artwork that is fading in (or already shown).
    pub(super) home_backdrop_current: Option<HomeBackdropFrame>,
    pub(crate) settings_category: crate::ui::pages::settings::SettingsSection,
    pub(crate) recording_shortcut: Option<crate::settings::ShortcutAction>,
    pub(crate) shortcut_error: Option<String>,
    pub(crate) modlib_refresh_feedback_count: Option<usize>,
    pub(crate) diagnostics_tab: DiagnosticsTab,
    pub(crate) studio_ui: crate::ui::pages::workshop_studio::StudioUi,
    pub(crate) selects: crate::ui::shared::SelectRegistry,
    pub(crate) search_suggests: crate::ui::shared::SearchSuggestRegistry,
    pub(super) downloads: super::downloads::DownloadsPage,
    pub(crate) multiplayer: crate::ui::pages::multiplayer::MultiplayerPage,
    pub(crate) workshop_downloads: super::workshop_downloads::WorkshopDownloadsState,
    pub(crate) image_cache: Entity<crate::ui::shared::BoundedImageCache>,
}

