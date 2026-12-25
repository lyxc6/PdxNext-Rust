//! Shared product contracts for the full PdxNext rewrite.
//!
//! Owned by the integration lead. Every page and backend module exchanges
//! these serializable types; submodules must not introduce cross-module
//! dependencies on each other.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Path,
    InvalidData,
    Conflict,
    Unsupported,
    NotFound,
    Permission,
    Network,
    Io,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppError {
    pub kind: ErrorKind,
    pub message: String,
}

impl AppError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn io(context: impl AsRef<str>, error: impl fmt::Display) -> Self {
        Self::new(ErrorKind::Io, format!("{}: {error}", context.as_ref()))
    }

    pub fn path(path: impl AsRef<std::path::Path>, error: impl fmt::Display) -> Self {
        Self::new(
            ErrorKind::Path,
            format!("{}: {error}", path.as_ref().display()),
        )
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Unsupported, message)
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AppError {}

pub type AppResult<T> = Result<T, AppError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportLevel {
    Full,
    LaunchOnly,
    Unsupported,
}

impl SupportLevel {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Full => "完整支持",
            Self::LaunchOnly => "仅启动",
            Self::Unsupported => "未适配",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub launch: bool,
    pub playsets: bool,
    pub mod_library: bool,
    pub dlc: bool,
    pub saves: bool,
    pub achievements: bool,
    pub diagnostics: bool,
    pub workshop: bool,
    pub mod_studio: bool,
    pub patches: bool,
}

impl Capabilities {
    pub fn for_game(game_id: &str, support: SupportLevel) -> Self {
        let id = crate::steam::canonical_game_id(game_id);
        let full = support == SupportLevel::Full;
        // Cities: Skylines 1 gets its own native CGSF adapter below, without
        // promoting the game to Full support or enabling Paradox load files.
        let cities1 = crate::mods::cities1::is_supported_id(&id);
        let saves = matches!(
            id.as_str(),
            "ck3" | "victoria3" | "stellaris" | "eu5" | "cities_skylines_2"
        );
        let workshop = crate::workshop::known_workshop_app(&id).is_some();
        Self {
            launch: true,
            playsets: full || cities1,
            mod_library: full || cities1,
            dlc: full,
            saves,
            // Steam achievements are a property of the published Steam
            // listing, not of the local content management adapters, so they
            // are granted per game. Cities: Skylines publishes 135 Steam
            // achievements even though it is launch only for the launcher.
            achievements: matches!(
                id.as_str(),
                "ck3"
                    | "victoria3"
                    | "stellaris"
                    | "hoi4"
                    | "eu4"
                    | "eu5"
                    | "cities_skylines"
                    | "cities_skylines_2"
            ),
            diagnostics: true,
            workshop,
            mod_studio: full,
            patches: full,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameInstallation {
    pub id: String,
    pub raw_game_id: String,
    pub display_name: String,
    pub version: String,
    pub raw_version: String,
    pub install_root: PathBuf,
    pub launcher_settings_path: PathBuf,
    pub user_data_dir: PathBuf,
    pub exe_path: PathBuf,
    pub exe_args: Vec<String>,
    pub format_version: String,
    pub support: SupportLevel,
    pub capabilities: Capabilities,
    pub app_id: Option<u32>,
    pub theme_file: Option<PathBuf>,
    pub dlc_path: PathBuf,
    pub mod_path: PathBuf,
    pub discovery_source: String,
    pub missing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModSource {
    Local,
    Workshop,
    Registered,
    BuiltIn,
}

impl ModSource {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Local => "本地",
            Self::Workshop => "工坊",
            Self::Registered => "已注册",
            Self::BuiltIn => "内置",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModEntry {
    pub id: String,
    pub game_id: String,
    pub name: String,
    pub version: String,
    pub supported_version: String,
    pub path: Option<PathBuf>,
    pub archive_path: Option<PathBuf>,
    pub thumbnail_path: Option<PathBuf>,
    pub size_bytes: u64,
    pub workshop_id: Option<String>,
    pub source: ModSource,
    pub description: String,
    pub tags: Vec<String>,
    pub enabled: bool,
    pub in_playset: bool,
    pub unregistered: bool,
    pub warning: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaySetMod {
    pub mod_id: String,
    pub enabled: bool,
    pub position: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaySet {
    pub id: String,
    pub game_id: String,
    pub name: String,
    pub active: bool,
    pub mods: Vec<PlaySetMod>,
    pub disabled_dlcs: Vec<String>,
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadFilePreview {
    pub path: PathBuf,
    pub format: String,
    pub content: String,
    pub revision: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DlcEntry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    pub relative_path: String,
    pub thumbnail_path: Option<PathBuf>,
    pub steam_id: Option<String>,
    pub pops_id: String,
    pub owned: Option<bool>,
    pub content_state: String,
    pub enabled: bool,
    pub manageable: bool,
    pub third_party: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkshopItem {
    pub id: String,
    pub app_id: u32,
    pub title: String,
    pub creator: String,
    pub description: String,
    pub preview_url: String,
    pub preview_path: Option<PathBuf>,
    pub views: u64,
    pub subscriptions: u64,
    pub favorited: u64,
    pub vote_score: i64,
    pub created: u64,
    pub updated: u64,
    pub tags: Vec<String>,
    pub source: String,
    pub installed: bool,
    pub local_path: Option<PathBuf>,
    pub update_available: bool,
    pub dependency_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveEntry {
    pub id: String,
    pub game_id: String,
    pub path: PathBuf,
    pub file_name: String,
    pub size_bytes: u64,
    pub modified: String,
    pub in_game_date: String,
    pub version: String,
    pub player: String,
    pub country: String,
    pub is_backup: bool,
    pub backup_path: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AchievementEntry {
    pub api_name: String,
    pub name: String,
    pub description: String,
    pub unlocked: bool,
    pub unlock_time: Option<String>,
    pub global_percent: Option<f64>,
    pub icon_path: Option<PathBuf>,
    /// Remote icon of the achievement, used when no local file exists.
    pub icon_url: Option<String>,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticEntry {
    pub id: String,
    pub category: String,
    pub title: String,
    pub detail: String,
    pub severity: String,
    pub path: Option<PathBuf>,
    pub recommendation: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashFinding {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub severity: String,
    pub mod_id: Option<String>,
    pub mod_name: Option<String>,
    pub evidence_path: Option<PathBuf>,
    pub confidence: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModLocalization {
    pub language: String,
    pub title: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModDraft {
    pub game_id: String,
    pub folder_name: String,
    pub name: String,
    pub version: String,
    pub supported_version: String,
    pub tags: Vec<String>,
    pub description: String,
    pub path: PathBuf,
    pub picture: Option<String>,
    pub workshop_id: Option<String>,
    pub visibility: String,
    pub languages: Vec<ModLocalization>,
    pub attachments: Vec<PathBuf>,
    pub youtube_url: String,
    pub published: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishPreview {
    pub title: String,
    pub description: String,
    pub visibility: String,
    pub tags: Vec<String>,
    pub attachment_count: usize,
    pub asset_count: usize,
    pub payload_json: String,
    pub warnings: Vec<String>,
    pub can_publish: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchPlan {
    pub game_id: String,
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub working_dir: PathBuf,
    pub preflight: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchOutcome {
    pub pid: u32,
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub started_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpCallRecord {
    pub at: String,
    pub tool: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpStatus {
    pub running: bool,
    pub listen: String,
    pub key_configured: bool,
    pub read_write_enabled: bool,
    pub recent_calls: Vec<McpCallRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateChannel {
    pub channel: String,
    pub manifest_url: String,
    pub current_version: String,
    pub available_version: Option<String>,
    pub checked_at: Option<String>,
    pub notes: String,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
    pub portable_download_url: Option<String>,
    pub portable_sha256: Option<String>,
}

/// The page routes rendered by the product shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    Home,
    Library,
    Playsets,
    ModLibrary,
    Workshop,
    ModStudio,
    Dlc,
    Saves,
    Achievements,
    Crash,
    Diagnostics,
    Settings,
    Accounts,
    Mcp,
    Updates,
    Downloads,
    Multiplayer,
}

impl Route {
    pub const ALL: [Route; 17] = [
        Route::Home,
        Route::Library,
        Route::Playsets,
        Route::ModLibrary,
        Route::Workshop,
        Route::Downloads,
        Route::Multiplayer,
        Route::ModStudio,
        Route::Dlc,
        Route::Saves,
        Route::Achievements,
        Route::Crash,
        Route::Diagnostics,
        Route::Settings,
        Route::Accounts,
        Route::Mcp,
        Route::Updates,
    ];

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Home => "当前游戏",
            Self::Library => "游戏库",
            Self::Playsets => "播放集",
            Self::ModLibrary => "Mod 库",
            Self::Workshop => "创意工坊",
            Self::Downloads => "下载管理",
            Self::Multiplayer => "联机",
            Self::ModStudio => "Mod 创作",
            Self::Dlc => "DLC",
            Self::Saves => "存档",
            Self::Achievements => "成就",
            Self::Crash => "崩溃分析",
            Self::Diagnostics => "诊断",
            Self::Settings => "设置",
            Self::Accounts => "账号",
            Self::Mcp => "AI / MCP",
            Self::Updates => "安装与更新",
        }
    }
}
