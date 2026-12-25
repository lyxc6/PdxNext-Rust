//! Persistent application settings and process-local proxy configuration.

use crate::contracts::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

mod content_translation;
mod keybindings;
mod performance;
mod preferences;
mod translation;
mod typography;
pub(crate) use content_translation::translation_cache_memory_usage;
pub use content_translation::{
    is_translatable, normalize_target_language, protect_placeholders, resolve_target_language,
    restore_placeholders, translate_bilingual, translate_bilingual_with, translate_content,
    translate_content_with, translate_mod_names, translate_mod_names_with, translate_sample,
    translate_text, BilingualBlock, BilingualText, ModNameParts, ModNameTranslation,
    TranslationBudget, TranslationCache, TranslationDisplay, TranslationLanguage,
    TranslationOutcome, TranslationPreferences, TranslationProvider, CACHE_KEY_PREFIX,
    MAX_REQUESTS_PER_CALL,
};
pub use keybindings::{
    format_keybinding_label, keybinding_from_keystroke, keybinding_matches,
    normalize_keybinding, KeybindingsSettings, ShortcutAction,
};
pub use performance::{
    current as current_performance, hot_entries, memory_bytes, publish as publish_performance,
    motion_duration_for, surface_motion, MotionSurface, PerformancePreset, PerformanceSettings,
    PerformanceTargets, FOREGROUND_FOLLOW, MEMORY_CHOICES, MOTION_SPEED_MAX, MOTION_SPEED_MIN,
};// surface_motion returns this type, so callers must be able to name it.
pub use crate::ui::motion::MotionResolution;

pub use preferences::{
    apply_always_on_top, clear_workshop_cache, expired_workshop_images, parse_launch_arguments,
    resolve_executable, validate_background_image, validate_backup_directory, validate_proxy,
    BackgroundFit, ModBackupMissingAction, ModBackupPreferences, WorkshopHostMode,
};
pub use translation::{
    parse_translation, test_translation, valid_translation_base, OpenAiTranslator,
};
pub use typography::{
    body_size, family_installed, line_height, normalize_density, normalize_family,
    normalize_font_size, normalize_scale, resolve_family, resolve_family_or,
    resolve_mono_family, scale_factor, DENSITIES, SYSTEM_UI_FONT,
};

fn default_language() -> String {
    "zh-CN".to_string()
}
fn default_theme() -> String {
    "midnight".to_string()
}
fn default_background_mode() -> String {
    "cover".to_string()
}
fn default_playset_layout() -> String {
    "single".to_string()
}
fn default_proxy_mode() -> String {
    "direct".to_string()
}
fn default_translation_engine() -> String {
    "auto".to_string()
}
fn default_thumbnail_cache_days() -> u32 {
    30
}
fn default_update_manifest() -> String {
    crate::updates::DEFAULT_MANIFEST_URL.to_string()
}
fn default_true() -> bool {
    true
}
fn default_workshop_host_mode() -> String {
    WorkshopHostMode::ShortLived.key().to_string()
}
fn default_ui_density() -> String {
    "standard".to_string()
}
fn default_ui_font_size() -> u32 {
    0
}
fn default_ui_font_scale() -> u32 {
    100
}
fn default_ui_font_family() -> String {
    crate::ui::theme::FONT_UI.to_string()
}
fn default_ui_mono_font_family() -> String {
    // An empty family means "follow the platform monospace default".
    String::new()
}
fn default_ui_motion() -> String {
    "system".to_string()
}
fn default_ui_appearance() -> String {
    "system".to_string()
}
fn default_accent_mode() -> String {
    "follow_game".to_string()
}
fn normalize_accent_color(value: &str) -> String {
    crate::ui::palette::parse_hex_color(value)
        .map(|color| format!("#{color:06x}"))
        .unwrap_or_else(|| "#e9b44c".to_string())
}

/// Everything persisted under `<data_root>/settings.json`.
///
/// Secrets (translation API key, proxy URL credentials, MCP access key) are
/// never included in exported settings or diagnostics.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AppSettings {
    pub language: String,
    pub theme: String,
    pub accent_color: String,
    /// Accent colour source: `follow_game` (default) or `custom`.
    pub accent_mode: String,
    pub background_mode: String,
    pub background_image: Option<PathBuf>,
    /// Directory for Mod Studio backups; `None` uses the app default.
    pub mod_backup_dir: Option<PathBuf>,
    /// Missing backup behaviour: `prompt` (default) or `restore`.
    pub mod_backup_missing: String,
    pub window_always_on_top: bool,
    /// `None` follows the context default (Home 56 DIP, management 200 DIP);
    /// `Some(true)` / `Some(false)` is the user's manual preference.
    pub sidebar_collapsed: Option<bool>,
    pub follow_system_theme: bool,
    pub playset_layout: String,
    /// Persisted two-column split position as a percentage (32-68).
    pub playset_split_percent: u16,
    pub compact_lists: bool,
    pub selected_game_id: Option<String>,
    pub last_route: String,
    pub preferred_exe_paths: Vec<String>,
    pub game_executables: BTreeMap<String, PathBuf>,
    pub launch_extra_args: String,
    /// Structured launch flags / mutually exclusive backend choices.
    /// Composed on top of `game.exe_args` without overwriting them.
    #[serde(default)]
    pub launch_args_selection: crate::launch::args::LaunchArgsSelection,
    pub auto_check_updates: bool,
    pub update_manifest_url: String,
    pub thumbnail_cache_days: u32,
    pub online_images_enabled: bool,
    pub proxy_mode: String,
    pub proxy_url: String,
    pub translation_engine: String,
    pub translation_api_base: String,
    pub translation_api_key: String,
    pub translation_target_language: String,
    pub translation_model: String,
    /// Content translation display: `bilingual` (default) or `original`.
    pub translation_display: String,
    pub mcp_enabled: bool,
    pub mcp_read_write_enabled: bool,
    pub mcp_access_key_sha256: Option<String>,
    pub mcp_key_label: Option<String>,
    pub mcp_legacy_read_only: bool,
    pub startup_logging: bool,
    pub max_log_bytes: u64,
    /// Interface density: `compact`, `standard` or `loose`.
    pub ui_density: String,
    /// Explicit body font size in DIP; `0` follows the density preset.
    pub ui_font_size: u32,
    /// Interface scale in percent; `100` keeps the system DPI unchanged.
    pub ui_font_scale: u32,
    /// Interface font family; empty follows the system UI font.
    pub ui_font_family: String,
    /// Monospace font family; empty follows the platform monospace default.
    pub ui_mono_font_family: String,
    /// Motion preference: `system`, `full`, `reduced` or `off`.
    ///
    /// `system` follows the Windows animation setting. `reduced` keeps
    /// essential feedback but drops movement, `off` completes every
    /// transition immediately, and `full` always animates.
    pub ui_motion: String,
    /// Colour appearance: `system` follows Windows, `light` or `dark` pins it,
    /// and `custom` selects a theme from the Store's `ThemeRepo`.
    #[serde(rename = "appearance_mode", alias = "ui_appearance")]
    pub ui_appearance: String,
    /// Performance and rendering profile shared with the shell and Store.
    pub performance: PerformanceSettings,
    /// Steam Workshop host mode: `short_lived` (default) or `persistent`.
    #[serde(default = "default_workshop_host_mode")]
    pub workshop_host_mode: String,
    /// User-configurable global keyboard shortcuts.
    #[serde(default)]
    pub keybindings: KeybindingsSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: default_language(),
            theme: default_theme(),
            accent_color: "#e9b44c".to_string(),
            accent_mode: default_accent_mode(),
            background_mode: default_background_mode(),
            background_image: None,
            mod_backup_dir: None,
            mod_backup_missing: "prompt".to_string(),
            window_always_on_top: false,
            sidebar_collapsed: None,
            follow_system_theme: true,
            playset_layout: default_playset_layout(),
            playset_split_percent: 50,
            compact_lists: false,
            selected_game_id: None,
            last_route: "home".to_string(),
            preferred_exe_paths: Vec::new(),
            game_executables: BTreeMap::new(),
            launch_extra_args: String::new(),
            launch_args_selection: crate::launch::args::LaunchArgsSelection::default(),
            auto_check_updates: default_true(),
            update_manifest_url: default_update_manifest(),
            thumbnail_cache_days: default_thumbnail_cache_days(),
            online_images_enabled: default_true(),
            proxy_mode: default_proxy_mode(),
            proxy_url: String::new(),
            translation_engine: default_translation_engine(),
            translation_api_base: String::new(),
            translation_api_key: String::new(),
            // Empty follows the interface language.
            translation_target_language: String::new(),
            translation_model: String::new(),
            translation_display: "bilingual".to_string(),
            mcp_enabled: true,
            mcp_read_write_enabled: false,
            mcp_access_key_sha256: None,
            mcp_key_label: None,
            mcp_legacy_read_only: true,
            startup_logging: true,
            max_log_bytes: 8 * 1024 * 1024,
            ui_density: default_ui_density(),
            ui_font_size: default_ui_font_size(),
            ui_font_scale: default_ui_font_scale(),
            ui_font_family: default_ui_font_family(),
            ui_mono_font_family: default_ui_mono_font_family(),
            ui_motion: default_ui_motion(),
            ui_appearance: default_ui_appearance(),
            performance: PerformanceSettings::default(),
            workshop_host_mode: default_workshop_host_mode(),
            keybindings: KeybindingsSettings::default(),
        }
    }
}

impl AppSettings {
    pub fn is_english(&self) -> bool {
        self.language.to_ascii_lowercase().starts_with("en")
    }

    /// A copy safe to show in logs, diagnostics or read-only MCP responses.
    pub fn redacted(&self) -> Self {
        let mut copy = self.clone();
        if !copy.translation_api_key.is_empty() {
            copy.translation_api_key = "***".to_string();
        }
        if !copy.proxy_url.is_empty()
            && (copy.proxy_url.contains('@') || copy.proxy_url.contains(':'))
        {
            copy.proxy_url = redact_proxy(&copy.proxy_url);
        }
        copy.mcp_access_key_sha256 = copy.mcp_access_key_sha256.as_ref().map(|_| "***".into());
        copy
    }

    pub fn normalized(mut self) -> Self {
        if !matches!(self.accent_mode.as_str(), "follow_game" | "custom") {
            self.accent_mode = default_accent_mode();
        }
        self.accent_color = normalize_accent_color(&self.accent_color);
        if !matches!(self.proxy_mode.as_str(), "direct" | "system" | "manual") {
            self.proxy_mode = "direct".to_string();
        }
        if !matches!(
            self.translation_engine.as_str(),
            "auto" | "openai" | "microsoft" | "google" | "google_free" | "mymemory" | "off"
        ) {
            self.translation_engine = "auto".to_string();
        }
        self.translation_api_base = self.translation_api_base.trim().trim_end_matches('/').to_string();
        self.translation_model = self.translation_model.trim().to_string();
        if !matches!(self.playset_layout.as_str(), "single" | "two_column") {
            self.playset_layout = default_playset_layout();
        }
        if self.playset_split_percent == 0 {
            self.playset_split_percent = 50;
        }
        self.playset_split_percent = self.playset_split_percent.clamp(32, 68);
        if !matches!(
            self.background_mode.as_str(),
            "cover" | "fill" | "center" | "solid"
        ) {
            self.background_mode = default_background_mode();
        }
        self.background_image = self
            .background_image
            .take()
            .map(|path| PathBuf::from(path.to_string_lossy().trim().trim_matches('"').to_string()));
        self.mod_backup_dir = self
            .mod_backup_dir
            .take()
            .map(|path| PathBuf::from(path.to_string_lossy().trim().trim_matches('"').to_string()))
            .filter(|path| !path.as_os_str().is_empty());
        if !matches!(self.mod_backup_missing.as_str(), "prompt" | "restore") {
            self.mod_backup_missing = "prompt".to_string();
        }
        self.workshop_host_mode = WorkshopHostMode::parse(&self.workshop_host_mode)
            .key()
            .to_string();
        self.launch_args_selection = self.launch_args_selection.clone().normalized();
        self.thumbnail_cache_days = self.thumbnail_cache_days.clamp(1, 3650);
        self.max_log_bytes = self.max_log_bytes.clamp(64 * 1024, 256 * 1024 * 1024);
        self.proxy_url = self.proxy_url.trim().trim_matches('"').to_string();
        self.language = if self.language.to_ascii_lowercase().starts_with("en") {
            "en-US".to_string()
        } else {
            "zh-CN".to_string()
        };
        self.translation_target_language =
            normalize_target_language(&self.translation_target_language);
        if !matches!(self.translation_display.as_str(), "bilingual" | "original") {
            self.translation_display = "bilingual".to_string();
        }
        self.ui_density = normalize_density(&self.ui_density);
        self.ui_font_size = normalize_font_size(self.ui_font_size);
        self.ui_font_scale = normalize_scale(self.ui_font_scale);
        self.ui_font_family =
            normalize_family(&self.ui_font_family, &default_ui_font_family());
        self.ui_mono_font_family = normalize_family(
            &self.ui_mono_font_family,
            &default_ui_mono_font_family(),
        );
        if !matches!(self.ui_motion.as_str(), "system" | "full" | "reduced" | "off") {
            self.ui_motion = default_ui_motion();
        }
        // Older files kept the choice in `follow_system_theme` + `theme`.
        if self.ui_appearance == "system"
            && !self.follow_system_theme
            && matches!(self.theme.as_str(), "light" | "dark")
        {
            self.ui_appearance = self.theme.clone();
        }
        if !matches!(
            self.ui_appearance.as_str(),
            "system" | "light" | "dark" | "custom"
        ) {
            self.ui_appearance = default_ui_appearance();
        }
        self.performance = self.performance.clone().normalized();
        self
    }

    /// The page-transition resolution for a render with this profile. This is
    /// the shell handoff: `ui_motion` and Windows' reduce-motion flag plus the
    /// independent Page switch.
    pub fn page_motion_resolution(
        &self,
        app_reduce_motion: bool,
    ) -> crate::ui::motion::MotionResolution {
        if !self.performance.motion_enabled(crate::settings::MotionSurface::Page) {
            return crate::ui::motion::MotionResolution::Snap;
        }
        crate::ui::motion::resolution(&self.ui_motion, app_reduce_motion)
    }

    /// Duration of a semantic motion step after speed scaling and mode checks.
    pub fn motion_duration(&self, base_ms: u64, app_reduce_motion: bool) -> std::time::Duration {
        crate::settings::surface_motion(
            self,
            crate::settings::MotionSurface::Page,
            app_reduce_motion,
            base_ms,
        )
        .1
    }

    /// Whether the interface should use the dark palette.
    ///
    /// `system` follows the Windows preference passed by the shell; the
    /// explicit choices override it.
    pub fn prefers_dark(&self, system_dark: bool) -> bool {
        match self.ui_appearance.as_str() {
            "light" => false,
            "dark" => true,
            // A custom theme lives in `ThemeRepo`; the shell resolves it with
            // the palette before asking this question.
            _ => system_dark,
        }
    }

    /// Backup directory and missing-backup behaviour for Mod Studio.
    pub fn mod_backup(&self) -> ModBackupPreferences {
        ModBackupPreferences::from_settings(self)
    }

    /// Returns the manual/system proxy URL usable by curl, if configured.
    /// `None` means direct. Credentials are never logged here.
    pub fn effective_proxy(&self) -> Option<String> {
        match self.proxy_mode.as_str() {
            "manual" => {
                let trimmed = self.proxy_url.trim();
                if !validate_proxy(trimmed) {
                    None
                } else if trimmed.contains("://") {
                    Some(trimmed.to_string())
                } else {
                    Some(format!("http://{trimmed}"))
                }
            }
            "system" => read_system_proxy(),
            _ => None,
        }
    }

    pub fn proxy_summary(&self) -> String {
        match self.proxy_mode.as_str() {
            "manual" => {
                if self.proxy_url.trim().is_empty() {
                    "手动（未填写地址，按直连）".to_string()
                } else if let Some(url) = self.effective_proxy() {
                    format!("手动 · {}", redact_proxy(&url))
                } else {
                    "手动（地址无效，按直连）".to_string()
                }
            }
            "system" => self
                .effective_proxy()
                .map(|url| format!("跟随系统 · {}", redact_proxy(&url)))
                .unwrap_or_else(|| "跟随系统（未检测到 HTTP 代理，按直连）".to_string()),
            _ => "直连".to_string(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SettingsStore {
    data_root: PathBuf,
}

impl SettingsStore {
    pub fn new(data_root: impl Into<PathBuf>) -> Self {
        Self {
            data_root: data_root.into(),
        }
    }

    /// Where the current settings live: the unified database once it exists,
    /// otherwise the legacy JSON file.
    pub fn path(&self) -> PathBuf {
        if self.database_path().is_file() {
            self.database_path()
        } else {
            self.json_path()
        }
    }

    fn json_path(&self) -> PathBuf {
        self.data_root.join("settings.json")
    }

    fn database_path(&self) -> PathBuf {
        self.data_root.join(crate::store::DB_FILE_NAME)
    }

    pub fn load(&self) -> AppSettings {
        let settings = self.load_raw();
        // Consumers without a settings handle (shared caches, renderer) read
        // the last published profile from `performance::current`.
        performance::publish(&settings.performance);
        settings
    }

    fn load_raw(&self) -> AppSettings {
        if self.database_path().is_file() {
            if let Ok(Some(settings)) = self.load_database() {
                return settings;
            }
        }
        match fs::read(self.json_path()) {
            Ok(bytes) => serde_json::from_slice::<AppSettings>(&bytes)
                .map(AppSettings::normalized)
                .unwrap_or_default(),
            Err(_) => AppSettings::default(),
        }
    }

    pub fn save(&self, settings: &AppSettings) -> AppResult<PathBuf> {
        let copy = settings.clone().normalized();
        if self.database_path().is_file()
            && !matches!(
                crate::app_data::store_ready(&self.data_root, "settings"),
                Ok(Some(false))
            )
        {
            let repos = crate::app_data::shared_repos(&self.data_root)?;
            let value = serde_json::to_value(&copy)
                .map_err(|error| AppError::io("序列化设置", error))?;
            repos.settings.save(&value)?;
            performance::publish(&copy.performance);
            return Ok(self.database_path());
        }
        fs::create_dir_all(&self.data_root)
            .map_err(|error| AppError::path(&self.data_root, error))?;
        let bytes =
            serde_json::to_vec_pretty(&copy).map_err(|error| AppError::io("序列化设置", error))?;
        atomic_write(&self.json_path(), &bytes)?;
        performance::publish(&copy.performance);
        Ok(self.json_path())
    }

    pub fn update(&self, mutator: impl FnOnce(&mut AppSettings)) -> AppResult<AppSettings> {
        let mut settings = self.load();
        mutator(&mut settings);
        let normalized = settings.clone().normalized();
        self.save(&normalized)?;
        Ok(normalized)
    }

    /// Read the migrated settings document. `None` while the legacy import has
    /// not finished, so the caller keeps using the JSON source.
    fn load_database(&self) -> AppResult<Option<AppSettings>> {
        if matches!(
            crate::app_data::store_ready(&self.data_root, "settings"),
            Ok(Some(false))
        ) {
            return Ok(None);
        }
        let repos = crate::app_data::shared_repos(&self.data_root)?;
        let Some(value) = repos.settings.load()? else {
            return Ok(None);
        };
        Ok(serde_json::from_value::<AppSettings>(value)
            .ok()
            .map(AppSettings::normalized))
    }
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| AppError::path(parent, error))?;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let staged = path.with_file_name(format!(
        ".{}.{}-{}.tmp",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("settings"),
        std::process::id(),
        stamp
    ));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&staged)?;
        use std::io::Write;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if path.exists() {
            let backup = path.with_extension("json.bak");
            let _ = fs::copy(path, backup);
        }
        fs::rename(&staged, path)
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&staged);
        return Err(AppError::path(path, error));
    }
    Ok(())
}

pub fn redact_proxy(url: &str) -> String {
    let scheme_sep = url.find("://").map(|index| index + 3).unwrap_or(0);
    let authority = &url[scheme_sep..];
    if let Some(at) = authority.find('@') {
        format!("{}***@{}{}", &url[..scheme_sep], &authority[at + 1..], "")
    } else {
        url.to_string()
    }
}

fn read_system_proxy() -> Option<String> {
    let mut command = Command::new("reg.exe");
    command.args([
        "query",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
    ]);
    crate::updates::hide_console(&mut command);
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut enabled = false;
    let mut server = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("ProxyEnable") {
            enabled = rest.split_whitespace().last() == Some("0x1");
        }
        if let Some(rest) = trimmed.strip_prefix("ProxyServer") {
            if let Some(value) = rest.split_whitespace().last() {
                server = Some(value.to_string());
            }
        }
    }
    if !enabled {
        return None;
    }
    let server = server?;
    let chosen = if server.contains('=') {
        server
            .split(';')
            .filter_map(|part| part.split_once('='))
            .find(|(key, _)| key.eq_ignore_ascii_case("http"))
            .map(|(_, value)| value.to_string())?
    } else {
        server
    };
    if chosen.contains("://") {
        Some(chosen)
    } else {
        Some(format!("http://{chosen}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_redacts_secrets() {
        let dir =
            std::env::temp_dir().join(format!("pdxnext-settings-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = SettingsStore::new(&dir);
        let mut settings = store.load();
        assert_eq!(settings.language, "zh-CN");
        settings.language = "en-US".into();
        settings.proxy_mode = "manual".into();
        settings.proxy_url = "http://user:secret@127.0.0.1:7890".into();
        settings.translation_api_key = "sk-secret".into();
        settings.thumbnail_cache_days = 99999;
        let saved = store.save(&settings).unwrap();
        assert!(saved.exists());
        let loaded = store.load();
        assert_eq!(loaded.thumbnail_cache_days, 3650);
        assert_eq!(
            loaded.effective_proxy().as_deref(),
            Some("http://user:secret@127.0.0.1:7890")
        );
        let redacted = loaded.redacted();
        assert_eq!(redacted.translation_api_key, "***");
        assert!(!redacted.proxy_url.contains("secret"));
        assert!(redacted.proxy_summary().contains("***"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalizes_accent_mode_and_color() {
        let mut settings = AppSettings::default();
        assert_eq!(settings.accent_mode, "follow_game");
        assert_eq!(settings.accent_color, "#e9b44c");

        settings.accent_mode = "unsupported".into();
        settings.accent_color = "not-a-colour".into();
        let normalized = settings.normalized();
        assert_eq!(normalized.accent_mode, "follow_game");
        assert_eq!(normalized.accent_color, "#e9b44c");

        let custom = AppSettings {
            accent_mode: "custom".into(),
            accent_color: " #ABC ".into(),
            ..AppSettings::default()
        }
        .normalized();
        assert_eq!(custom.accent_mode, "custom");
        assert_eq!(custom.accent_color, "#aabbcc");
    }

    #[test]
    fn launch_args_selection_defaults_for_legacy_files_and_round_trips() {
        let legacy: AppSettings = serde_json::from_str(r#"{"launch_extra_args":"-windowed"}"#).unwrap();
        assert_eq!(legacy.launch_extra_args, "-windowed");
        assert!(legacy.launch_args_selection.is_empty());

        let mut settings = legacy.normalized();
        settings.launch_args_selection.set_toggle("debug_mode", true);
        settings.launch_args_selection.set_choice("network", "nakama");
        let bytes = serde_json::to_vec(&settings).unwrap();
        let loaded = serde_json::from_slice::<AppSettings>(&bytes).unwrap().normalized();
        assert_eq!(loaded.launch_extra_args, "-windowed");
        assert!(loaded.launch_args_selection.is_toggle_enabled("debug_mode"));
        assert_eq!(loaded.launch_args_selection.choice("network"), "nakama");
    }
}
