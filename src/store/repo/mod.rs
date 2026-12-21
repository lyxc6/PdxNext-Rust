//! Typed repositories over [`crate::store::Store`].

mod achievements;
mod crash_index;
mod crash_troubleshoot;
pub(crate) mod documents;
mod images;
mod mcp;
mod mods;
mod official;
mod playsets;
mod scan;
mod search_history;
mod studio;
mod themes;
mod updates;
mod workshop;

pub use achievements::{
    AchievementProgress, AchievementRepo, AchievementScope, ParseCacheKey, SaveSelection,
};
pub use crash_index::{
    CrashIndexFileLocation, CrashIndexRepo, CrashIndexStats, CRASH_INDEX_SCHEMA_SQL,
};
pub use crash_troubleshoot::{CrashTroubleshootRepo, StoredTroubleshootSession};
pub use documents::{DocumentRepo, SettingsRepo};
pub use images::{ImageReconcile, ImageRecord, ImageRepo};
pub use mcp::{CallRecord, McpKeyRecord, McpRepo};
pub use mods::ModRepo;
pub use official::{OfficialSnapshotRepo, StoredOfficialSnapshot};
pub use playsets::{
    LaunchSession, OfficialImport, OfficialImportOutcome, PlaySetHistoryEntry, PlaySetRepo,
};
pub use scan::{ScanRepo, ScanState};
pub use search_history::{SearchHistoryRepo, MAX_HISTORY_PER_SCOPE, SEARCH_HISTORY_SCHEMA_SQL};
pub use studio::{
    FileFingerprint, RestoreTask, StudioImport, StudioImportOutcome, StudioPreferences,
    StudioProject, StudioPublication, StudioRepo, StudioSnapshot, RESTORE_MAX_ATTEMPTS,
    STUDIO_PREFERENCES_KEY, STUDIO_SIDECAR,
};
pub use themes::{normalize_color, normalize_token, CustomTheme, ThemeMode, ThemeRepo};
pub use updates::{UpdateCheck, UpdatePackage, UpdateRepo, UpdateTransfer};
pub use workshop::{WorkshopItemRow, WorkshopRepo};

use crate::store::Store;

/// All repositories bound to one store.
#[derive(Clone)]
pub struct StoreRepos {
    pub achievements: AchievementRepo,
    pub documents: DocumentRepo,
    pub settings: SettingsRepo,
    pub mods: ModRepo,
    pub playsets: PlaySetRepo,
    pub official_snapshots: OfficialSnapshotRepo,
    pub workshop: WorkshopRepo,
    pub mcp: McpRepo,
    pub images: ImageRepo,
    pub scan: ScanRepo,
    pub search_history: SearchHistoryRepo,
    pub studio: StudioRepo,
    pub themes: ThemeRepo,
    pub crash_index: CrashIndexRepo,
    pub updates: UpdateRepo,
}

impl StoreRepos {
    pub(crate) fn new(store: Store) -> Self {
        Self {
            achievements: AchievementRepo::new(store.clone()),
            documents: DocumentRepo::new(store.clone()),
            settings: SettingsRepo::new(store.clone()),
            mods: ModRepo::new(store.clone()),
            playsets: PlaySetRepo::new(store.clone()),
            official_snapshots: OfficialSnapshotRepo::new(store.clone()),
            workshop: WorkshopRepo::new(store.clone()),
            mcp: McpRepo::new(store.clone()),
            images: ImageRepo::new(store.clone()),
            scan: ScanRepo::new(store.clone()),
            search_history: SearchHistoryRepo::new(store.clone()),
            studio: StudioRepo::new(store.clone()),
            themes: ThemeRepo::new(store.clone()),
            crash_index: CrashIndexRepo::new(store.clone()),
            updates: UpdateRepo::new(store),
        }
    }
}

