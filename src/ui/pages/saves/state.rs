//! Saves page state.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use crate::ui::motion;
use crate::ui::shell::{AppView};
use crate::ui::shared::{pick, Lang};
use crate::contracts::{PlaySet, SaveEntry};
use crate::saves::{
    BackupRecord, BackupUsage, SaveAnalysis, SaveScanState, SteamCloudStatus,
};
use crate::steam::cloud::LiveCloudSnapshot;
use super::rows::*;


pub(super) const COLUMN_OWNER: f32 = 110.0;
/// Width of the game date column.
pub(super) const COLUMN_DATE: f32 = 118.0;
/// Width of the game version column.
pub(super) const COLUMN_VERSION: f32 = 100.0;
/// Width of the file size column.
pub(super) const COLUMN_SIZE: f32 = 100.0;
/// Width of the state column.
pub(super) const COLUMN_STATUS: f32 = 110.0;
/// Width of the inline action column.
pub(super) const COLUMN_ACTIONS: f32 = 150.0;
/// Width of the quota bar; the shared bar fills a 200 DIP track.
pub(super) const COLUMN_QUOTA: f32 = 200.0;
/// Maximum number of characters shown for a file name.
pub(super) const NAME_LIMIT: usize = 42;
/// Maximum number of characters shown for a file name in a narrow window.
pub(super) const NAME_LIMIT_NARROW: usize = 24;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Section {
    #[default]
    Local,
    Backups,
    Trash,
}

/// Order of the rows in the inventory. The scan itself stays newest-first;
/// this only reorders what is already in memory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui::pages) enum SortKey {
    #[default]
    ModifiedNewest,
    ModifiedOldest,
    NameAsc,
    NameDesc,
    SizeLargest,
    SizeSmallest,
    GameDateNewest,
}

impl SortKey {
    pub(super) fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::ModifiedNewest => pick(lang, "保存时间 ↓ 最新", "Saved ↓ newest"),
            Self::ModifiedOldest => pick(lang, "保存时间 ↑ 最早", "Saved ↑ oldest"),
            Self::NameAsc => pick(lang, "名称 ↑ A→Z", "Name ↑ A→Z"),
            Self::NameDesc => pick(lang, "名称 ↓ Z→A", "Name ↓ Z→A"),
            Self::SizeLargest => pick(lang, "大小 ↓ 最大", "Size ↓ largest"),
            Self::SizeSmallest => pick(lang, "大小 ↑ 最小", "Size ↑ smallest"),
            Self::GameDateNewest => pick(lang, "游戏日期 ↓ 最新", "Game date ↓ newest"),
        }
    }
}

/// Decides when an *automatic* save scan may run.
///
/// User-initiated work (backup, restore, trash, delete, the Refresh button)
/// never consults this gate. Only background refreshes are deferred while
/// the game is running or automatic scanning is off, and at most one
/// catch-up scan runs when the gate opens again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AutoScanGate {
    auto_scan: bool,
    game_running: bool,
    deferred: bool,
}

impl AutoScanGate {
    pub(crate) fn new() -> Self {
        Self {
            auto_scan: true,
            game_running: false,
            deferred: false,
        }
    }

    /// Whether an automatic scan may run right now.
    pub(crate) fn allows_scan(&self) -> bool {
        self.auto_scan && !self.game_running
    }

    /// Record an automatic scan request. Returns true when it may run now.
    /// A deferred request is remembered so the next opening runs one scan.
    pub(crate) fn request(&mut self) -> bool {
        if self.allows_scan() {
            self.deferred = false;
            true
        } else {
            self.deferred = true;
            false
        }
    }

    /// Update the automatic-scan preference. Returns true when a deferred
    /// request should now run.
    pub(crate) fn set_auto_scan(&mut self, enabled: bool) -> bool {
        self.auto_scan = enabled;
        if enabled && self.deferred && !self.game_running {
            self.deferred = false;
            true
        } else {
            false
        }
    }

    /// Update the game-running state. Returns true when leaving the running
    /// state should flush one merged catch-up scan.
    pub(crate) fn set_game_running(&mut self, running: bool) -> bool {
        self.game_running = running;
        if !running && self.deferred && self.auto_scan {
            self.deferred = false;
            true
        } else {
            false
        }
    }

    /// Whether a scan is waiting for the gate to open.
    pub(crate) fn deferred(&self) -> bool {
        self.deferred
    }
}

impl Default for AutoScanGate {
    fn default() -> Self {
        Self::new()
    }
}

/// Stops the save-directory watcher thread when the page drops it. The
/// thread polls its stop flag between short waits, so this never joins or
/// blocks the UI thread.
pub(super) struct SavesWatcher {
    pub(super) stop: Arc<AtomicBool>,
}

impl Drop for SavesWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// A write that the page asks the user to confirm first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    Backup(String),
    Restore(String),
    Trash(String),
    Delete(String),
    Cleanup,
}

/// Analysis read for the row whose preview is open.
#[derive(Clone, Debug)]
pub(super) struct SaveAnalysisState {
    pub(super) row_id: String,
    pub(super) analysis: SaveAnalysis,
}

impl Operation {
    pub(super) fn target_id(&self) -> Option<&str> {
        match self {
            Self::Backup(id) | Self::Restore(id) | Self::Trash(id) | Self::Delete(id) => Some(id),
            Self::Cleanup => None,
        }
    }

    pub(super) fn pending_label(&self, lang: Lang) -> String {
        match self {
            Self::Backup(_) => pick(lang, "正在备份…", "Backing up…"),
            Self::Restore(_) => pick(lang, "正在恢复…", "Restoring…"),
            Self::Trash(_) => pick(lang, "正在移入回收站…", "Moving to Trash…"),
            Self::Delete(_) => pick(lang, "正在删除…", "Deleting…"),
            Self::Cleanup => pick(lang, "正在清理…", "Cleaning up…"),
        }
        .to_string()
    }
}

/// Save page state. The shell owns the page instance so a scan survives
/// navigation, while every file write happens on a background executor.
pub(crate) struct SavesPage {
    pub(super) input: Entity<InputState>,
    pub(super) request: u64,
    pub(super) game_id: Option<String>,
    pub(super) section: Section,
    pub(super) sort: SortKey,
    pub(super) files: Vec<SaveEntry>,
    pub(super) scan_state: SaveScanState,
    /// Read-only Steam client metadata for the active game and signed-in
    /// account. This is local cache evidence, never a sync guarantee.
    pub(super) steam_cloud: Option<SteamCloudStatus>,
    pub(super) steam_cloud_live: Option<LiveCloudSnapshot>,
    pub(super) steam_cloud_live_loading: bool,
    pub(super) steam_cloud_live_error: Option<String>,
    /// Resolved save folder, computed off the UI thread during a refresh.
    pub(super) location: Option<PathBuf>,
    pub(super) backups: Vec<BackupRecord>,
    pub(super) usage: Option<BackupUsage>,
    pub(super) cleanup_candidates: usize,
    /// Product-owned playsets for the active game.
    pub(super) playsets: Vec<PlaySet>,
    /// Playset the next "Continue game" should activate; `None` keeps the
    /// current load configuration.
    pub(super) playset_choice: Option<String>,
    /// Whether the user picked a playset (including "auto") this session.
    pub(super) playset_choice_touched: bool,
    /// The row whose inline preview is open.
    pub(super) selected: Option<String>,
    /// Whether the detail pane is open. Kept separate from `selected` so the
    /// narrow drawer can animate out with its content still mounted.
    pub(super) detail_open: bool,
    /// Mount-until-exit tracker for the narrow detail drawer.
    pub(super) drawer: motion::Collapsible,
    /// Horizontal slide for the narrow detail drawer.
    pub(super) drawer_motion: motion::MotionSlot,
    /// Restart key folded into the preview's motion identity.
    pub(super) preview_epoch: u64,
    pub(super) preview_motion: motion::MotionSlot,
    pub(super) pending_motion: motion::MotionSlot,
    pub(super) analysis: Option<SaveAnalysisState>,
    pub(super) analysis_request: u64,
    pub(super) analysis_loading: bool,
    pub(super) analysis_error: Option<String>,
    pub(super) creating_playset: bool,
    /// The write that is currently running, used to show feedback on its row.
    pub(super) pending: Option<Operation>,
    pub(super) loading: bool,
    pub(super) metadata_loading: bool,
    pub(super) can_continue: bool,
    pub(super) busy: bool,
    pub(super) error: Option<String>,
    /// Whether background scans may run while the game is open.
    pub(super) auto_scan_gate: AutoScanGate,
    /// PID of the game this page launched, cleared when the process exits.
    pub(super) running_pid: Option<u32>,
    /// Game whose save folder is currently watched.
    pub(super) watch_game_id: Option<String>,
    pub(super) watcher: Option<SavesWatcher>,
    /// Keeps the selected row in view while the list re-sorts or refreshes.
    pub(super) list_scroll: ScrollHandle,
    /// Whether the all-empty state shows the full save path.
    pub(super) path_expanded: bool,
}

impl SavesPage {
    /// Whether the current game has saves that "Continue game" can resume.
    pub(crate) fn can_continue(&self) -> bool {
        self.can_continue
    }

    pub(crate) fn set_preview_loading(&mut self, loading: bool) {
        self.reset();
        self.loading = loading;
        self.metadata_loading = loading;
        self.error = None;
    }

    pub(crate) fn new(window: &mut Window, cx: &mut Context<AppView>, lang: Lang) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(search_placeholder(lang))
                .clean_on_escape()
        });
        cx.subscribe_in(&input, window, |_this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            input,
            request: 0,
            game_id: None,
            section: Section::Local,
            sort: SortKey::default(),
            files: Vec::new(),
            scan_state: SaveScanState::default(),
            steam_cloud: None,
            steam_cloud_live: None,
            steam_cloud_live_loading: false,
            steam_cloud_live_error: None,
            location: None,
            backups: Vec::new(),
            usage: None,
            cleanup_candidates: 0,
            playsets: Vec::new(),
            playset_choice: None,
            playset_choice_touched: false,
            selected: None,
            detail_open: false,
            drawer: motion::Collapsible::new("saves-detail-drawer"),
            drawer_motion: motion::MotionSlot::new("saves-detail-drawer"),
            preview_epoch: 0,
            preview_motion: motion::MotionSlot::new("saves-preview"),
            pending_motion: motion::MotionSlot::new("saves-pending"),
            analysis: None,
            analysis_request: 0,
            analysis_loading: false,
            analysis_error: None,
            creating_playset: false,
            pending: None,
            loading: false,
            metadata_loading: false,
            can_continue: false,
            busy: false,
            error: None,
            auto_scan_gate: AutoScanGate::new(),
            running_pid: None,
            watch_game_id: None,
            watcher: None,
            list_scroll: ScrollHandle::new(),
            path_expanded: false,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.request += 1;
        self.game_id = None;
        self.section = Section::Local;
        self.sort = SortKey::default();
        self.files.clear();
        self.scan_state = SaveScanState::default();
        self.steam_cloud = None;
        self.steam_cloud_live = None;
        self.steam_cloud_live_loading = false;
        self.steam_cloud_live_error = None;
        self.location = None;
        self.backups.clear();
        self.usage = None;
        self.cleanup_candidates = 0;
        self.playsets.clear();
        self.playset_choice = None;
        self.playset_choice_touched = false;
        self.selected = None;
        self.detail_open = false;
        self.drawer = motion::Collapsible::new("saves-detail-drawer");
        self.drawer_motion = motion::MotionSlot::new("saves-detail-drawer");
        // Keep the epoch monotonic across game switches so a later motion
        // integration never mistakes a new preview for an old one.
        self.preview_epoch = self.preview_epoch.wrapping_add(1);
        self.analysis = None;
        self.analysis_request = self.analysis_request.wrapping_add(1);
        self.analysis_loading = false;
        self.analysis_error = None;
        self.creating_playset = false;
        self.pending = None;
        self.loading = false;
        self.metadata_loading = false;
        self.can_continue = false;
        self.error = None;
        // The watcher thread stops on drop; the next scan starts a fresh one.
        self.watch_game_id = None;
        self.watcher = None;
        self.list_scroll = ScrollHandle::new();
        self.path_expanded = false;
    }
}
/// Structural presentation choices for the saves page. Kept separate from
/// the GPUI render function so empty-state transitions are covered by unit
/// tests instead of only by looking at the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SavesChrome {
    /// Whether the active section has rows after applying the search text.
    pub(crate) has_rows: bool,
    /// Whether the inventory holds no local save, backup or trash record.
    pub(crate) all_empty: bool,
    /// Whether the search box currently holds a non-blank query.
    pub(crate) has_query: bool,
    /// Whether the first scan and background metadata pass are finished.
    pub(crate) settled: bool,
    /// Whether a scan or write error is currently shown.
    pub(crate) has_error: bool,
}

impl SavesChrome {
    /// Derive the page's structural choices from its live state and the
    /// untrimmed search text.
    pub(crate) fn from_page(page: &SavesPage, query: &str) -> Self {
        let query = query.trim();
        let local_count = page.files.len();
        let backup_count = page.backups.iter().filter(|record| !record.in_trash).count();
        let trash_count = page.backups.iter().filter(|record| record.in_trash).count();
        let matches_local = page
            .files
            .iter()
            .map(Row::from)
            .filter(|row| row.matches(query))
            .count();
        let matches_backups = page
            .backups
            .iter()
            .filter(|record| !record.in_trash)
            .map(Row::from)
            .filter(|row| row.matches(query))
            .count();
        let matches_trash = page
            .backups
            .iter()
            .filter(|record| record.in_trash)
            .map(Row::from)
            .filter(|row| row.matches(query))
            .count();
        let has_rows = match page.section {
            Section::Local => matches_local > 0,
            Section::Backups => matches_backups > 0,
            Section::Trash => matches_trash > 0,
        };
        Self {
            has_rows,
            all_empty: local_count == 0 && backup_count == 0 && trash_count == 0,
            has_query: !query.is_empty(),
            settled: !page.loading && !page.metadata_loading,
            has_error: page.error.is_some(),
        }
    }

    /// True when the page collapses to one centered "nothing here yet" state.
    /// Errors, loading and any stored backup or trash item keep the normal
    /// chrome so the user can still switch tabs or act on the failure.
    pub(crate) fn collapsed_empty(&self) -> bool {
        self.all_empty && !self.has_query && self.settled && !self.has_error
    }

    /// True when the active section has no rows after filtering, and the
    /// collapsed state does not already replace the whole page.
    #[cfg(test)]
    pub(crate) fn section_empty(&self) -> bool {
        !self.has_rows && !self.collapsed_empty()
    }

    /// The sort control is only meaningful when the current section still
    /// has rows to reorder; an empty or filtered-empty list hides it.
    pub(crate) fn show_sort(&self) -> bool {
        self.has_rows
    }

    /// The wide layout shows a detail column only when there is a row in the
    /// active section to inspect. No placeholder is rendered for an empty
    /// list, a filtered-empty list, or the collapsed "no saves yet" page.
    pub(crate) fn show_detail_column(&self) -> bool {
        self.has_rows
    }

    /// Filtered-empty keeps a one-click way back to the full list.
    #[cfg(test)]
    pub(crate) fn show_clear_search(&self) -> bool {
        self.has_query && !self.has_rows && !self.collapsed_empty()
    }

    /// Directory missing and scan failure are different situations: only a
    /// missing folder is described as "not created yet".
    pub(crate) fn empty_state(&self, scan_state: SaveScanState) -> EmptyListState {
        if self.has_query {
            return EmptyListState::NoMatch;
        }
        match scan_state {
            SaveScanState::NoDirectory => EmptyListState::DirectoryMissing,
            SaveScanState::Failed => EmptyListState::ReadFailed,
            SaveScanState::Empty | SaveScanState::Ready | SaveScanState::Unsupported => {
                EmptyListState::NoSaves
            }
        }
    }
}

/// The explanation an empty list should show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EmptyListState {
    /// Search text matched nothing in the current section.
    NoMatch,
    /// The game has a known layout, but its folder has never been created.
    DirectoryMissing,
    /// A scan ran and the filesystem returned an error.
    ReadFailed,
    /// The folder exists and contains no saves yet.
    NoSaves,
}
