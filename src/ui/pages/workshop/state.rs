//! Steam Workshop browse state and background requests.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::path::PathBuf;

use gpui_kit::component::input::{InputEvent, InputState};

use crate::workshop::catalog::FilterDraft;
use crate::workshop::online::{FilterGroup, OnlineResult, WorkshopChange, WorkshopComments, WorkshopDetail};
use crate::workshop::subscription::SubscriptionState;
use crate::workshop::{WorkshopPage, WorkshopSort};
use crate::settings::PerformanceSettings;
use crate::store::BoundedCache;
use crate::ui::motion::MotionSlot;

use super::super::*;


pub(super) const REQUEST_TIMEOUT: u64 = 12;
pub(super) const PAGE_SIZE_OPTIONS: [u32; 3] = crate::workshop::online::STEAM_PAGE_SIZES;
pub(super) const DEFAULT_PAGE_SIZE: u32 = crate::workshop::online::STEAM_PAGE_SIZE_DEFAULT;
pub(super) const COMMENTS_PAGE_SIZE: u32 = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Scope {
    #[default]
    Mods,
    Collections,
    Installed,
}

impl Scope {
    pub(super) fn local(self) -> bool {
        matches!(self, Self::Installed)
    }
}

/// Extra filter inside the installed list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum ViewMode {
    #[default]
    Grid,
    Compact,
    List,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum InstalledFilter {
    #[default]
    All,
    Updates,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct BrowseRequest {
    pub(super) game_id: String,
    pub(super) app_id: u32,
    pub(super) query: String,
    pub(super) tags: Vec<String>,
    pub(super) excluded_tags: Vec<String>,
    pub(super) included_app_ids: Vec<u32>,
    pub(super) excluded_app_ids: Vec<u32>,
    pub(super) required_app_ids: Vec<u32>,
    pub(super) show_incompatible: bool,
    pub(super) days: Option<i32>,
    pub(super) sort: WorkshopSort,
    pub(super) scope: Scope,
    pub(super) installed_filter: InstalledFilter,
    pub(super) page: u32,
    pub(super) per_page: u32,
}

impl BrowseRequest {
    /// True when two requests share the exact same query conditions and only
    /// differ in page number.
    pub(super) fn same_query_except_page(&self, other: &Self) -> bool {
        self.game_id == other.game_id
            && self.app_id == other.app_id
            && self.query == other.query
            && self.tags == other.tags
            && self.excluded_tags == other.excluded_tags
            && self.included_app_ids == other.included_app_ids
            && self.excluded_app_ids == other.excluded_app_ids
            && self.required_app_ids == other.required_app_ids
            && self.show_incompatible == other.show_incompatible
            && self.days == other.days
            && self.sort == other.sort
            && self.scope == other.scope
            && self.installed_filter == other.installed_filter
            && self.per_page == other.per_page
    }
}

impl WorkshopUi {
    pub(crate) fn current_page(&self) -> u32 {
        self.request.as_ref().map_or(1, |request| request.page)
    }

    pub(crate) fn resize_page_cache(&self, profile: &PerformanceSettings) {
        let (pages, bytes) = page_cache_limits(profile);
        self.pages.resize(pages, bytes);
    }

    pub(crate) fn page_cache_memory_usage(&self, profile: &PerformanceSettings) -> (u64, u64) {
        (self.pages.weight(), page_cache_limits(profile).1)
    }
}

fn page_cache_limits(profile: &PerformanceSettings) -> (usize, u64) {
    match profile.memory_mb {
        0..=128 => (2, 4 * 1024 * 1024),
        129..=256 => (4, 8 * 1024 * 1024),
        _ => (8, 16 * 1024 * 1024),
    }
}

#[derive(Clone)]
pub(super) struct CachedBrowsePage {
    pub(super) summary: WorkshopPage,
    pub(super) rows: Arc<Vec<WorkshopItem>>,
}

impl CachedBrowsePage {
    pub(super) fn memory_weight(&self) -> u64 {
        let mut bytes = self.rows.capacity() * std::mem::size_of::<WorkshopItem>();
        bytes += self.summary.source.capacity();
        bytes += self.summary.warning.as_ref().map_or(0, String::capacity);
        for row in self.rows.iter() {
            bytes += row.id.capacity() + row.title.capacity() + row.creator.capacity()
                + row.description.capacity() + row.preview_url.capacity() + row.source.capacity();
            bytes += row.preview_path.as_ref().map_or(0, PathBuf::capacity);
            bytes += row.local_path.as_ref().map_or(0, PathBuf::capacity);
            for values in [&row.tags, &row.dependency_ids] {
                bytes += values.capacity() * std::mem::size_of::<String>();
                bytes += values.iter().map(String::capacity).sum::<usize>();
            }
        }
        bytes as u64
    }
}

pub(crate) struct WorkshopUi {
    pub(crate) paradox: super::paradox::ParadoxUi,
    pub(crate) search: Entity<InputState>,
    pub(super) collection: super::collection::CollectionImportUi,
    pub(super) scope: Scope,
    pub(super) installed_filter: InstalledFilter,
    pub(super) per_page: u32,
    pub(super) sort: WorkshopSort,
    pub(super) filters_open: bool,
    pub(super) filter_game_id: Option<String>,
    pub(super) filter_zh: bool,
    pub(super) filter_groups: Option<Vec<FilterGroup>>,
    pub(super) filter_loading: bool,
    pub(super) filter_error: Option<String>,
    pub(super) filter_epoch: u64,
    pub(super) selected_tags: Vec<String>,
    /// Pending edits inside the filter panel; Apply commits them.
    pub(super) filter_draft: FilterDraft,
    pub(super) excluded_tags: Vec<String>,
    pub(super) included_app_ids: Vec<u32>,
    pub(super) excluded_app_ids: Vec<u32>,
    pub(super) required_app_ids: Vec<u32>,
    pub(super) show_incompatible: bool,
    pub(super) days: Option<i32>,
    pub(super) view_mode: ViewMode,
    pub(super) prefs_loaded: bool,
    pub(super) request: Option<BrowseRequest>,
    /// Last successful page per query so going back shows content at once.
    pub(super) pages: BoundedCache<BrowseRequest, CachedBrowsePage>,
    pub(super) browse_epoch: u64,
    pub(super) browse_task: Option<Task<()>>,
    pub(super) browse_motion: MotionSlot,
    pub(super) browse_motion_key: u64,
    pub(super) loading: bool,
    pub(super) error: Option<String>,
    pub(super) result: Option<WorkshopPage>,
    pub(super) rows: Arc<Vec<WorkshopItem>>,
    pub(super) scroll: UniformListScrollHandle,
    pub(super) covers: HashMap<String, PathBuf>,
    pub(super) cover_failures: HashSet<String>,
    pub(super) backdrops: HashMap<String, PathBuf>,
    pub(super) backdrop_failures: HashSet<String>,
    pub(super) cover_tasks: Vec<Task<()>>,
    pub(super) detail: Option<ItemDetail>,
    pub(super) detail_history: Vec<(WorkshopItem, bool)>,
    /// The detail is fading out and is removed when the shared motion ends.
    pub(super) detail_closing: bool,
    /// Route to return to when a detail was opened from outside the Workshop.
    pub(super) detail_return: Option<crate::contracts::Route>,
    pub(super) media_open: bool,
    pub(super) media_index: usize,
    pub(super) media_source: MediaSource,
    pub(super) detail_epoch: Arc<AtomicU64>,
    pub(super) translation_epoch: Arc<AtomicU64>,
    pub(super) detail_scroll: ScrollHandle,
    pub(super) detail_tab_swap: crate::ui::shared::TabSwap,
    pub(super) detail_motion: MotionSlot,
    pub(super) detail_motion_key: u64,
    pub(super) subscription_motion: MotionSlot,
    pub(super) subscription_motion_key: u64,
    pub(super) account_ops: HashMap<(u32, u64), AccountOperation>,
    pub(super) account_states: HashMap<(u32, u64), SubscriptionState>,
}

pub(super) struct ItemDetail {
    pub(super) item: WorkshopItem,
    pub(super) collection: bool,
    pub(super) tab: DetailTab,
    pub(super) online: Option<OnlineResult<WorkshopDetail>>,
    pub(super) detail_loading: bool,
    pub(super) detail_error: Option<String>,
    pub(super) account: Option<SubscriptionState>,
    pub(super) account_error: Option<String>,
    pub(super) segment_translations: HashMap<String, String>,
    pub(super) segment_errors: HashMap<String, String>,
    pub(super) translating_segments: HashSet<String>,
    pub(super) translation_busy: bool,
    pub(super) comments: Option<OnlineResult<WorkshopComments>>,
    pub(super) comments_start: u32,
    pub(super) comments_loading: bool,
    pub(super) comments_error: Option<String>,
    pub(super) changelog: Option<OnlineResult<Vec<WorkshopChange>>>,
    pub(super) changelog_page: u32,
    pub(super) changelog_result_page: u32,
    pub(super) changelog_loading: bool,
    pub(super) changelog_error: Option<String>,
    pub(super) gallery: HashMap<String, PathBuf>,
    pub(super) gallery_failures: HashMap<String, String>,
}

/// The Steam request currently running for the open item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum AccountOperation {
    Status,
    Subscribe,
    Unsubscribe,
}

impl AccountOperation {
    pub(super) fn from_intent(subscribe: Option<bool>) -> Self {
        match subscribe {
            Some(true) => Self::Subscribe,
            Some(false) => Self::Unsubscribe,
            None => Self::Status,
        }
    }

    pub(super) fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::Status => pick(lang, "正在检查 Steam…", "Checking Steam…"),
            Self::Subscribe => pick(lang, "正在订阅…", "Subscribing…"),
            Self::Unsubscribe => pick(lang, "正在取消订阅…", "Unsubscribing…"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum MediaSource {
    #[default]
    Gallery,
    Description,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum DetailTab {
    #[default]
    Description,
    Related,
    Comments,
    Updates,
}

impl DetailTab {
    pub(super) fn index(self) -> usize {
        match self {
            Self::Description => 0,
            Self::Related => 1,
            Self::Comments => 2,
            Self::Updates => 3,
        }
    }
}

impl WorkshopUi {
    pub(crate) fn new(lang: Lang, window: &mut Window, cx: &mut Context<AppView>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(pick(lang, "搜索创意工坊", "Search Workshop"))
                .clean_on_escape()
        });
        let paradox_search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(pick(lang, "搜索 Paradox Mods", "Search Paradox Mods"))
                .clean_on_escape()
        });
        let tags = cx.new(|cx| InputState::new(window, cx)
            .placeholder(pick(lang, "标签（逗号分隔）", "Comma-separated tags"))
            .clean_on_escape());
        let collection_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(pick(
                    lang,
                    "粘贴 Steam 合集链接或 ID",
                    "Paste a Steam collection URL or ID",
                ))
                .clean_on_escape()
        });
        let collection_name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(pick(
                    lang,
                    "本地播放集名称（可选，默认使用合集名）",
                    "Local playset name (optional, defaults to collection title)",
                ))
                .clean_on_escape()
        });
        cx.subscribe_in(&search, window, |this, state, event, _, cx| {
            if this.paradox_workshop_active() {
                return;
            }
            match event {
                InputEvent::Change => this.load_workshop_page(1, true, false, cx),
                InputEvent::PressEnter { .. } => {
                    let query = state.read(cx).value().to_string();
                    let repo = this.app_data.as_ref().map(|d| d.repos().search_history.clone());
                    this.search_suggests.record(repo, "workshop", &query);
                    this.load_workshop_page(1, false, true, cx);
                }
                _ => {}
            }
        })
        .detach();
        for input in [&paradox_search, &tags] {
            cx.subscribe_in(input, window, |this, _, event, _, cx| {
                if !this.paradox_workshop_active() {
                    return;
                }
                match event {
                    InputEvent::Change => this.load_paradox_catalog(1, true, false, cx),
                    InputEvent::PressEnter { .. } => this.load_paradox_catalog(1, false, true, cx),
                    _ => {}
                }
            })
            .detach();
        }
        cx.subscribe_in(&collection_input, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && this.collection_target_game().is_some() {
                this.workshop_collection_load(cx);
            }
        })
        .detach();
        Self {
            paradox: super::paradox::ParadoxUi::new(paradox_search, tags),
            search,
            collection: super::collection::CollectionImportUi::new(collection_input, collection_name),
            scope: Scope::default(),
            installed_filter: InstalledFilter::default(),
            per_page: DEFAULT_PAGE_SIZE,
            sort: WorkshopSort::Trending,
            filters_open: false,
            filter_game_id: None,
            filter_zh: false,
            filter_groups: None,
            filter_loading: false,
            filter_error: None,
            filter_epoch: 0,
            selected_tags: Vec::new(),
            filter_draft: FilterDraft::default(),
            excluded_tags: Vec::new(),
            included_app_ids: Vec::new(),
            excluded_app_ids: Vec::new(),
            required_app_ids: Vec::new(),
            show_incompatible: false,
            days: None,
            view_mode: ViewMode::default(),
            prefs_loaded: false,
            request: None,
            pages: {
                let (pages, bytes) = page_cache_limits(&crate::settings::current_performance());
                BoundedCache::new(pages, bytes)
            },
            browse_epoch: 0,
            browse_task: None,
            browse_motion: MotionSlot::new("workshop-browse"),
            browse_motion_key: 0,
            loading: false,
            error: None,
            result: None,
            rows: Arc::default(),
            scroll: UniformListScrollHandle::new(),
            covers: HashMap::new(),
            cover_failures: HashSet::new(),
            backdrops: HashMap::new(),
            backdrop_failures: HashSet::new(),
            cover_tasks: Vec::new(),
            detail: None,
            detail_history: Vec::new(),
            detail_closing: false,
            detail_return: None,
            media_open: false,
            media_index: 0,
            media_source: MediaSource::Gallery,
            detail_epoch: Arc::new(AtomicU64::new(0)),
            translation_epoch: Arc::new(AtomicU64::new(0)),
            detail_scroll: ScrollHandle::new(),
            detail_tab_swap: crate::ui::shared::TabSwap::new(),
            detail_motion: MotionSlot::new("workshop-detail"),
            detail_motion_key: 0,
            subscription_motion: MotionSlot::new("workshop-subscription"),
            subscription_motion_key: 0,
            account_ops: HashMap::new(),
            account_states: HashMap::new(),
        }
    }

    pub(super) fn close_detail(&mut self) {
        self.detail_epoch.fetch_add(1, Ordering::Relaxed);
        self.detail = None;
        self.detail_closing = false;
    }

    pub(crate) fn apply_account_state(
        &mut self,
        app_id: u32,
        item_id: u64,
        state: SubscriptionState,
    ) {
        self.account_states.insert((app_id, item_id), state);
        if let Some(detail) = self.detail.as_mut() {
            if detail.item.app_id == app_id && detail.item.id == item_id.to_string() {
                detail.account = Some(state);
            }
        }
    }

    pub(crate) fn set_preview_loading(&mut self, loading: bool) {
        self.loading = loading;
        self.error = None;
        self.result = None;
        self.rows = Arc::new(Vec::new());
        self.detail = None;
        self.detail_closing = false;
    }
}
