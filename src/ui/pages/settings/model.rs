//! Settings page data model and stable section metadata.

use super::prelude::*;

pub(super) const CONTENT_WIDTH: f32 = 680.0;
/// Width of the category navigation column.
pub(super) const SETTINGS_NAV_WIDTH: f32 = 176.0;
/// Gap between the category navigation and the form column.
pub(super) const SETTINGS_NAV_GAP: f32 = 24.0;
/// Widest the navigation and form may become together.
pub(super) const SETTINGS_MAX_WIDTH: f32 = 904.0;
/// Below this content width the categories become a dropdown.
pub(super) const SETTINGS_NAV_BREAKPOINT: f32 = 900.0;
/// The settings container keeps at least this height; shorter windows scroll.
pub(super) const SETTINGS_MIN_HEIGHT: f32 = 320.0;
/// Height of a row without a description.
pub(super) const ROW_HEIGHT: f32 = 44.0;
/// Height of a row that carries a description.
pub(super) const ROW_HEIGHT_WITH_DETAIL: f32 = 60.0;
/// Compact vertical rhythm. Multi-line copy grows the row naturally.
#[allow(dead_code)]
pub(super) const ROW_VERTICAL_PADDING: f32 = 6.0;
/// Longest path shown before the middle is elided.
pub(super) const PATH_PREVIEW_CHARS: usize = 32;
/// Horizontal travel of the settings category switch in DIP.
pub(super) const SECTION_TRAVEL: f32 = 8.0;


/// Which font the picker is editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FontTarget {
    Interface,
    Monospace,
}

/// One row of a font selector.
///
/// `family` is the value written to the settings and the face the row is
/// drawn in; `label` adds the readable name, including the system default.
#[derive(Clone, Debug)]
pub(super) struct FontChoice {
    pub(super) family: String,
    pub(super) label: String,
}

impl SearchableListItem for FontChoice {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone().into()
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        Label::new(self.label.clone()).font_family(self.family.clone())
    }

    fn value(&self) -> &Self::Value {
        &self.family
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        let query = query.as_str();
        self.label.to_lowercase().contains(query) || self.family.to_lowercase().contains(query)
    }
}

/// One option of a dropdown or a segmented control.
#[derive(Clone, Copy, Debug)]
pub(super) struct ChoiceOption {
    pub(super) label: &'static str,
    pub(super) value: &'static str,
}

impl ChoiceOption {
    pub(super) const fn new(label: &'static str, value: &'static str) -> Self {
        Self { label, value }
    }
}

/// The setting a dropdown or a segmented control writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    Appearance,
    AccentMode,
    Language,
    PlaysetLayout,
    BackgroundFit,
    ProxyMode,
    TranslationEngine,
    TranslationTarget,
    TranslationDisplay,
    Density,
    FontScale,
    Motion,
    ModBackupMissing,
    WorkshopHostMode,
    PerformancePreset,
    PerformanceMemory,
    PerformanceForegroundFps,
    PerformanceBackgroundFps,
    PerformanceDownloads,
    PerformanceImageQuality,
    PerformanceMinimizePause,
    PerformanceIdlePause,
    PerformanceGameEco,
    PerformanceMotionSpeed,
    PerformanceSurface(usize),
    CompactLists,
    AlwaysOnTop,
    OnlineImages,
    StartupLogging,
}

impl Choice {
    /// Whether changing this row alters the live performance/motion profile.
    pub(super) fn is_performance(self) -> bool {
        matches!(
            self,
            Choice::PerformancePreset
                | Choice::PerformanceMemory
                | Choice::PerformanceForegroundFps
                | Choice::PerformanceBackgroundFps
                | Choice::PerformanceDownloads
                | Choice::PerformanceImageQuality
                | Choice::PerformanceMinimizePause
                | Choice::PerformanceIdlePause
                | Choice::PerformanceGameEco
                | Choice::PerformanceMotionSpeed
                | Choice::PerformanceSurface(_)
                | Choice::Motion
        )
    }
}

/// The eight independently switched UI motion surfaces in display order.
pub(super) const MOTION_SURFACES: [(&str, &str); 8] = [
    ("页面切换", "Page transitions"),
    ("悬停与按压", "Hover and press"),
    ("侧栏", "Sidebar"),
    ("弹层与菜单", "Popups and menus"),
    ("图片淡入", "Image reveal"),
    ("骨架与加载", "Skeletons and loading"),
    ("滚动回弹", "Scroll bounce"),
    ("排序与回流", "Sort and reorder"),
];

/// The text fields that are written as the user types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TextField {
    Proxy,
    TranslationBase,
    TranslationKey,
    TranslationModel,
    Retention,
    Args,
    Executable,
    FontSize,
}

/// Visual group heading shown in the category navigation sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsNavGroup {
    GameAndData,
    Interface,
    System,
}

impl SettingsNavGroup {
    pub(super) fn label(self, lang: Lang) -> &'static str {
        match self {
            SettingsNavGroup::GameAndData => pick(lang, "游戏与数据", "Game & data"),
            SettingsNavGroup::Interface => pick(lang, "界面与交互", "Interface"),
            SettingsNavGroup::System => pick(lang, "性能与系统", "Performance & system"),
        }
    }
}

/// Which settings category a page shows inside the shared settings container.
///
/// The first eight categories live on `Route::Settings`; `Accounts`, `Mcp` and
/// `Updates` are separate shell routes that keep the same category navigation
/// visible so every settings entry stays reachable from one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsSection {
    General,
    Network,
    Storage,
    Appearance,
    Typography,
    Language,
    Shortcuts,
    Performance,
    Accounts,
    Mcp,
    Updates,
}

/// Visual order of the category navigation.
pub(super) const SETTINGS_NAV_ORDER: [SettingsSection; 11] = [
    // Game & data
    SettingsSection::General,
    SettingsSection::Network,
    SettingsSection::Storage,
    // Interface
    SettingsSection::Appearance,
    SettingsSection::Typography,
    SettingsSection::Language,
    SettingsSection::Shortcuts,
    // Performance & system
    SettingsSection::Performance,
    SettingsSection::Accounts,
    SettingsSection::Mcp,
    SettingsSection::Updates,
];

impl SettingsSection {
    /// The stable index shared by the navigation, the page and the transition.
    pub(crate) fn index(self) -> usize {
        match self {
            SettingsSection::General => 0,
            SettingsSection::Network => 1,
            SettingsSection::Storage => 2,
            SettingsSection::Appearance => 3,
            SettingsSection::Typography => 4,
            SettingsSection::Language => 5,
            SettingsSection::Shortcuts => 6,
            SettingsSection::Performance => 7,
            SettingsSection::Accounts => 8,
            SettingsSection::Mcp => 9,
            SettingsSection::Updates => 10,
        }
    }

    pub(super) fn nav_group(self) -> SettingsNavGroup {
        match self {
            SettingsSection::General | SettingsSection::Network | SettingsSection::Storage => {
                SettingsNavGroup::GameAndData
            }
            SettingsSection::Appearance
            | SettingsSection::Typography
            | SettingsSection::Language
            | SettingsSection::Shortcuts => SettingsNavGroup::Interface,
            SettingsSection::Performance
            | SettingsSection::Accounts
            | SettingsSection::Mcp
            | SettingsSection::Updates => SettingsNavGroup::System,
        }
    }

    /// Whether the category renders inside the Settings route.
    pub(crate) fn is_local(self) -> bool {
        !matches!(
            self,
            SettingsSection::Accounts | SettingsSection::Mcp | SettingsSection::Updates
        )
    }

    pub(super) fn label(self, lang: Lang) -> &'static str {
        match self {
            SettingsSection::General => pick(lang, "游戏与启动", "Game & launch"),
            SettingsSection::Network => pick(lang, "网络与工坊", "Network & Workshop"),
            SettingsSection::Storage => pick(lang, "存储与缓存", "Storage & cache"),
            SettingsSection::Appearance => pick(lang, "外观与主题", "Appearance & theme"),
            SettingsSection::Typography => pick(lang, "字体与布局", "Font & layout"),
            SettingsSection::Language => pick(lang, "语言与翻译", "Language & translation"),
            SettingsSection::Shortcuts => pick(lang, "快捷键", "Shortcuts"),
            SettingsSection::Performance => pick(lang, "性能与动效", "Performance & motion"),
            SettingsSection::Accounts => pick(lang, "账号", "Accounts"),
            SettingsSection::Mcp => "AI / MCP",
            SettingsSection::Updates => pick(lang, "安装与更新", "Updates"),
        }
    }

    #[allow(dead_code)]
    pub(super) fn icon(self) -> gpui_kit::assets::IconName {
        use gpui_kit::assets::IconName;
        match self {
            SettingsSection::General => IconName::Settings2,
            SettingsSection::Network => IconName::Globe,
            SettingsSection::Storage => IconName::FolderOpen,
            SettingsSection::Appearance => IconName::Palette,
            SettingsSection::Typography => IconName::Type,
            SettingsSection::Language => IconName::Languages,
            SettingsSection::Shortcuts => IconName::Keyboard,
            SettingsSection::Performance => IconName::Gauge,
            SettingsSection::Accounts => IconName::User,
            SettingsSection::Mcp => IconName::Bot,
            SettingsSection::Updates => IconName::Download,
        }
    }

    /// The page title the shell should show in the single window bar.
    ///
    /// UI-SPEC §0.5 / §2.1 put the only page title in the window bar, so the
    /// settings content must not draw it. The page still exposes the title to
    /// the shell through this method.
    #[allow(dead_code)]
    pub(crate) fn heading(self, lang: Lang) -> &'static str {
        match self {
            SettingsSection::Language => pick(lang, "语言", "Language"),
            _ => pick(lang, "设置", "Settings"),
        }
    }
}

/// The custom background the user picked, together with the fill mode.
///
/// The shell asks this module for the layer so the rendering rules stay next
/// to the settings that drive them.
pub(crate) fn background_layer(settings: &AppSettings) -> Option<(PathBuf, BackgroundFit)> {
    let path = settings.background_image.clone()?;
    if !validate_background_image(&path) {
        return None;
    }
    let fit = BackgroundFit::from_setting(&settings.background_mode);
    Some((path, fit))
}

/// Map the persisted fill mode onto the image fitting used by the shell.
pub(crate) fn background_object_fit(fit: BackgroundFit) -> ObjectFit {
    match fit {
        BackgroundFit::Fill => ObjectFit::Fill,
        BackgroundFit::Center => ObjectFit::Contain,
        BackgroundFit::Cover | BackgroundFit::Solid => ObjectFit::Cover,
    }
}
