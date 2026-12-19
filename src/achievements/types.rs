use super::*;


#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AchievementAvailability {
    Available,
    Cached,
    LocalDefinitionsOnly,
    SteamUnavailable,
    NotSupported,
    Empty,
}

impl AchievementAvailability {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Available => "可用",
            Self::Cached => "本地缓存",
            Self::LocalDefinitionsOnly => "仅本地定义",
            Self::SteamUnavailable => "Steam 不可用",
            Self::NotSupported => "不支持",
            Self::Empty => "无成就",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AchievementFilter {
    All,
    Unlocked,
    Locked,
    Unknown,
    Hidden,
    Visible,
}

impl AchievementFilter {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "unlocked" | "已解锁" => Self::Unlocked,
            "locked" | "未解锁" => Self::Locked,
            "unknown" | "未知" => Self::Unknown,
            "hidden" | "隐藏" => Self::Hidden,
            "visible" | "可见" => Self::Visible,
            _ => Self::All,
        }
    }
}

/// How the achievement list is ordered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AchievementSort {
    /// The order the data source reports, which keeps related rows together.
    #[default]
    Default,
    /// Lowest global unlock rate first.
    RarityRarest,
    /// Highest global unlock rate first.
    RarityCommonest,
    /// Most recently unlocked first.
    UnlockNewest,
    /// Oldest unlock first.
    UnlockOldest,
    /// Display name, A to Z.
    Name,
    /// Locked and unknown rows first, unlocked rows after them.
    LockedFirst,
}

impl AchievementSort {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Default => "默认顺序",
            Self::RarityRarest => "最稀有优先",
            Self::RarityCommonest => "最常见优先",
            Self::UnlockNewest => "解锁时间：新到旧",
            Self::UnlockOldest => "解锁时间：旧到新",
            Self::Name => "名称",
            Self::LockedFirst => "未解锁优先",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::RarityRarest => "Rarest first",
            Self::RarityCommonest => "Most common first",
            Self::UnlockNewest => "Unlocked: newest",
            Self::UnlockOldest => "Unlocked: oldest",
            Self::Name => "Name",
            Self::LockedFirst => "Locked first",
        }
    }
}

/// The rarity band of a global unlock rate.
///
/// The fixed thresholds are 50 / 20 / 5 / 1 percent. A boundary value
/// belongs to the rarer band, so exactly 20 percent is rare and exactly 5
/// percent is very rare. A missing rate is unknown, never zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rarity {
    #[default]
    Unknown,
    Common,
    Uncommon,
    Rare,
    VeryRare,
    Legendary,
}

impl Rarity {
    pub fn from_global_percent(percent: Option<f64>) -> Self {
        let Some(percent) = percent.filter(|value| value.is_finite() && *value >= 0.0) else {
            return Self::Unknown;
        };
        if percent > 50.0 {
            Self::Common
        } else if percent > 20.0 {
            Self::Uncommon
        } else if percent > 5.0 {
            Self::Rare
        } else if percent > 1.0 {
            Self::VeryRare
        } else {
            Self::Legendary
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Unknown => "未知比例",
            Self::Common => "常见",
            Self::Uncommon => "少见",
            Self::Rare => "稀有",
            Self::VeryRare => "极稀有",
            Self::Legendary => "传说",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::Unknown => "Unknown rate",
            Self::Common => "Common",
            Self::Uncommon => "Uncommon",
            Self::Rare => "Rare",
            Self::VeryRare => "Very rare",
            Self::Legendary => "Legendary",
        }
    }
}

/// A rarity restriction for the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RarityFilter {
    #[default]
    All,
    Common,
    Uncommon,
    Rare,
    VeryRare,
    Legendary,
    Unknown,
}

impl RarityFilter {
    pub fn matches(self, rarity: Rarity) -> bool {
        match self {
            Self::All => true,
            Self::Common => rarity == Rarity::Common,
            Self::Uncommon => rarity == Rarity::Uncommon,
            Self::Rare => rarity == Rarity::Rare,
            Self::VeryRare => rarity == Rarity::VeryRare,
            Self::Legendary => rarity == Rarity::Legendary,
            Self::Unknown => rarity == Rarity::Unknown,
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::All => "全部稀有度",
            Self::Common => "常见",
            Self::Uncommon => "少见",
            Self::Rare => "稀有",
            Self::VeryRare => "极稀有",
            Self::Legendary => "传说",
            Self::Unknown => "未知比例",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::All => "All rarities",
            Self::Common => "Common",
            Self::Uncommon => "Uncommon",
            Self::Rare => "Rare",
            Self::VeryRare => "Very rare",
            Self::Legendary => "Legendary",
            Self::Unknown => "Unknown rate",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AchievementSummary {
    pub total: usize,
    pub unlocked: usize,
    pub locked: usize,
    /// Entries whose unlock state could not be read.
    pub unknown: usize,
    pub hidden: usize,
    pub completion_percent: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AchievementLoad {
    pub game_id: String,
    pub entries: Vec<AchievementEntry>,
    pub availability: AchievementAvailability,
    pub language: String,
    pub requested_language: String,
    pub cache_path: Option<PathBuf>,
    pub warning: Option<String>,
    /// The English form of `warning`, for the English interface.
    pub warning_en: Option<String>,
    /// Where the unlock state came from.
    pub source: AchievementSource,
    /// Why the requested data could not be fully read.
    pub issue: Option<AchievementIssue>,
    /// Achievement ids whose unlock state is unknown.
    pub unknown: HashSet<String>,
    /// Whether the entry list is the complete data set for the game.
    pub complete: bool,
    /// Human readable description of the data sources that were read.
    pub source_detail: Option<String>,
    /// Extra definition data (conditions, DLC checks, guide, raw script)
    /// keyed by achievement id. Missing entries simply have no detail.
    #[serde(default)]
    pub details: HashMap<String, AchievementDetail>,
}

/// Where the achievement data was read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AchievementSource {
    /// Read live from the Steam client through a short-lived host process.
    Steamworks,
    /// Read from the Steam client's own local achievement cache.
    SteamClientCache,
    /// Read from a launcher-written JSON cache.
    LauncherCache,
    /// Only the game's own definition files were found.
    LocalGame,
    /// No data source produced entries.
    None,
}

impl AchievementSource {
    /// Short label for the data source.
    pub fn label(self) -> &'static str {
        match self {
            Self::Steamworks => "Steamworks",
            Self::SteamClientCache => "Steam 客户端缓存",
            Self::LauncherCache => "启动器缓存",
            Self::LocalGame => "游戏本地定义",
            Self::None => "无",
        }
    }

    /// English label for the data source.
    pub fn label_en(self) -> &'static str {
        match self {
            Self::Steamworks => "Steamworks",
            Self::SteamClientCache => "Steam client cache",
            Self::LauncherCache => "Launcher cache",
            Self::LocalGame => "Local game definitions",
            Self::None => "None",
        }
    }
}

/// Why the achievement data could not be read completely.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AchievementIssue {
    /// The Steam client is not running.
    SteamNotRunning,
    /// Steam is running but no account is signed in.
    NoAccount,
    /// The signed in account has no data for this game.
    AccountDataUnavailable,
    /// The game's Steamworks library could not be found.
    LibraryUnavailable,
    /// The client answered with data that could not be decoded.
    InvalidData,
    /// The read did not finish in time.
    Timeout,
    /// The game ships no achievement resources.
    InstallResourcesUnavailable,
}

impl AchievementIssue {
    /// Chinese explanation of the issue.
    pub fn message_zh(self) -> &'static str {
        match self {
            Self::SteamNotRunning => "Steam 客户端未运行，无法读取解锁状态。",
            Self::NoAccount => "Steam 客户端未登录账号，无法读取解锁状态。",
            Self::AccountDataUnavailable => "当前 Steam 账号没有该游戏的成就数据。",
            Self::LibraryUnavailable => "未找到该游戏的 steam_api64.dll，无法通过 Steamworks 读取。",
            Self::InvalidData => "Steam 返回的数据无法解析。",
            Self::Timeout => "读取 Steam 成就超时，请重试。",
            Self::InstallResourcesUnavailable => "游戏安装目录中缺少成就资源。",
        }
    }

    /// English explanation of the issue.
    pub fn message_en(self) -> &'static str {
        match self {
            Self::SteamNotRunning => "Steam is not running, so unlock state is unavailable.",
            Self::NoAccount => "No Steam account is signed in, so unlock state is unavailable.",
            Self::AccountDataUnavailable => {
                "The signed in Steam account has no achievement data for this game."
            }
            Self::LibraryUnavailable => {
                "The game's steam_api64.dll was not found, so Steamworks could not be read."
            }
            Self::InvalidData => "Steam returned data that could not be decoded.",
            Self::Timeout => "Reading Steam achievements timed out. Try again.",
            Self::InstallResourcesUnavailable => {
                "The game install is missing its achievement resources."
            }
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Definition {
    pub(super) api_name: String,    pub(super) block_name: String,    pub(super) id: Option<u32>,    pub(super) hidden: bool,    pub(super) name_key: Option<String>,    pub(super) description_key: Option<String>,    /// The achievement block exactly as the game script defines it.
    pub(super) script: String,}

/// One line of an achievement's `possible` or `happened` condition tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AchievementCondition {
    /// Trigger name, for example `legitimacy_level` or `NOT`.
    pub key: String,
    /// Compared value, when the trigger has one.
    pub value: Option<String>,
    /// Nesting depth inside the block.
    pub depth: usize,
    /// Whether the line sits under a `NOT = { ... }` group.
    pub negated: bool,
    /// Whether this node opens a group or scope with nested conditions.
    #[serde(default)]
    pub group: bool,
}

/// The parts of an achievement definition that are not a single localized
/// string: its start conditions, completion conditions, DLC checks, guide
/// text and the original script.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AchievementDetail {
    pub possible: Vec<AchievementCondition>,
    pub happened: Vec<AchievementCondition>,
    /// The original trigger blocks, kept for evaluation by the shared engine.
    pub possible_script: String,
    pub happened_script: String,
    /// Chinese readable summary from the shared condition engine.
    pub possible_summary: Option<String>,
    pub happened_summary: Option<String>,
    /// DLC-gated trigger names found in the block.
    pub dlc: Vec<String>,
    /// Localized custom-description text that explains the conditions.
    pub guide: Vec<String>,
    /// The original Paradox script block.
    pub raw_script: String,
}

/// Tri-state evaluation of one achievement's start and completion triggers.
///
/// A save or installation snapshot supplies the facts. Anything the engine
/// cannot decide stays `Unknown`, never satisfied or failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AchievementEvaluation {
    pub possible: crate::conditions::ConditionResult,
    pub happened: crate::conditions::ConditionResult,
}

#[derive(Clone, Debug)]
pub(super) struct CachedAchievement {
    pub(super) api_name: String,    pub(super) name: String,    pub(super) description: String,    pub(super) unlocked: bool,    /// Whether the snapshot really carried an unlock state for this row.
    pub(super) state_known: bool,    pub(super) unlock_time: Option<String>,    pub(super) global_percent: Option<f64>,    pub(super) icon_path: Option<PathBuf>,    pub(super) icon_url: Option<String>,    pub(super) hidden: bool,}
