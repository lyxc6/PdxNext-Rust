use pdxnext_rust::contracts::ErrorKind;
use pdxnext_rust::settings::{
    body_size, clear_workshop_cache, expired_workshop_images, line_height, normalize_font_size,
    parse_launch_arguments, resolve_family, resolve_mono_family, resolve_target_language,
    validate_background_image, validate_backup_directory, validate_proxy, AppSettings,
    BackgroundFit, ModBackupMissingAction, OpenAiTranslator, PerformancePreset, SettingsStore,
    TranslationLanguage, DENSITIES, SYSTEM_UI_FONT,
};
use pdxnext_rust::store::{CustomTheme, ThemeMode};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pdxnext-settings-page-{name}-{}-{}-{stamp}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &PathBuf {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn settings_page_values_round_trip_and_legacy_files_keep_safe_defaults() {
    let temp = TempDir::new("roundtrip");
    let store = SettingsStore::new(temp.path());
    let mut settings = AppSettings::default();
    settings.language = "en-US".into();
    settings.playset_layout = "two_column".into();
    settings.compact_lists = true;
    settings.window_always_on_top = true;
    settings.online_images_enabled = false;
    settings.thumbnail_cache_days = 14;
    settings.proxy_mode = "manual".into();
    settings.proxy_url = "socks5h://reader:private@127.0.0.1:1080".into();
    settings.translation_engine = "google_free".into();
    settings.translation_target_language = "en".into();
    settings.translation_display = "original".into();
    settings.ui_appearance = "light".into();
    settings.launch_extra_args = r#"--mode "review copy""#.into();
    settings.startup_logging = false;
    settings.game_executables.insert(
        "ck3".into(),
        PathBuf::from(r"C:\Games\CK3\binaries\ck3.exe"),
    );
    store.save(&settings).unwrap();

    let reopened = SettingsStore::new(temp.path()).load();
    assert_eq!(reopened.compact_lists, true);
    assert_eq!(reopened.window_always_on_top, true);
    assert_eq!(reopened.thumbnail_cache_days, 14);
    assert_eq!(reopened.translation_engine, "google_free");
    assert_eq!(reopened.translation_display, "original");
    assert_eq!(reopened.ui_appearance, "light");
    assert_eq!(reopened.proxy_url, settings.proxy_url);
    assert_eq!(reopened.launch_extra_args, settings.launch_extra_args);
    assert_eq!(reopened.game_executables, settings.game_executables);
    assert_eq!(
        reopened.effective_proxy().as_deref(),
        Some("socks5h://reader:private@127.0.0.1:1080")
    );
    assert!(!reopened.proxy_summary().contains("private"));

    let legacy = TempDir::new("legacy");
    fs::write(
        legacy.path().join("settings.json"),
        br#"{"language":"en-GB","proxy_mode":"manual","proxy_url":"not a proxy","thumbnail_cache_days":0}"#,
    )
    .unwrap();
    let old = SettingsStore::new(legacy.path()).load();
    assert_eq!(old.language, "en-US");
    assert_eq!(old.thumbnail_cache_days, 1);
    assert!(old.game_executables.is_empty());
    assert_eq!(old.effective_proxy(), None);
    assert!(old.proxy_summary().contains("无效"));
}

#[test]
fn proxy_editor_validation_accepts_supported_schemes_and_rejects_credentials_leaks() {
    for value in [
        "127.0.0.1:7890",
        "localhost:8080",
        "http://proxy.example:3128",
        "https://user:pass@proxy.example:443",
        "socks5h://user@example.org:1080",
        "socks4a://[::1]:1080",
    ] {
        assert!(validate_proxy(value), "expected valid proxy: {value}");
    }
    for value in [
        "",
        "proxy.example",
        "http://:7890",
        "http://host:0",
        "http://host:99999",
        "http://host:80/path",
        "ftp://host:21",
        "http://a@b@host:80",
        "http://host:80\nInjected",
        "http://user pass@host:80",
    ] {
        assert!(!validate_proxy(value), "expected invalid proxy: {value:?}");
    }
}

#[test]
fn launch_arguments_keep_quotes_empty_values_windows_paths_and_unicode() {
    assert_eq!(parse_launch_arguments("").unwrap(), Vec::<String>::new());
    assert_eq!(
        parse_launch_arguments(
            r#"--flag "two words" C:\Games\mod "" "中文 参数" "C:\Program Files\\" tail"#
        )
        .unwrap(),
        vec![
            "--flag",
            "two words",
            r"C:\Games\mod",
            "",
            "中文 参数",
            r"C:\Program Files\\",
            "tail",
        ]
    );
    assert_eq!(
        parse_launch_arguments("one\t\"two three\"   four").unwrap(),
        vec!["one", "two three", "four"]
    );
    let too_long = "a".repeat(32_001);
    for invalid in ["\"unfinished", "--flag \u{0000}", too_long.as_str()] {
        assert_eq!(
            parse_launch_arguments(invalid).unwrap_err().kind,
            ErrorKind::InvalidData
        );
    }
}

#[test]
fn cover_retention_removes_only_matching_expired_thumbnail_files() {
    let temp = TempDir::new("expiry");
    let covers = temp.path().join("workshop-cache").join("workshop-images");
    fs::create_dir_all(covers.join("nested")).unwrap();
    let old = covers.join(format!("{}.png", "a".repeat(64)));
    let recent = covers.join(format!("{}.jpg", "b".repeat(64)));
    let unrelated = covers.join("notes.txt");
    let nested = covers.join("nested").join(format!("{}.webp", "c".repeat(64)));
    let directory = covers.join(format!("{}.gif", "d".repeat(64)));
    for path in [&old, &recent, &unrelated, &nested] {
        fs::write(path, b"thumbnail").unwrap();
    }
    fs::create_dir(&directory).unwrap();
    fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(8 * 86_400))
        .unwrap();
    let exact_old_limit = covers.join(format!("{}.png", "e".repeat(64)));
    fs::write(&exact_old_limit, b"thumbnail").unwrap();
    fs::File::options()
        .write(true)
        .open(&exact_old_limit)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(7 * 86_400 + 30))
        .unwrap();

    assert_eq!(expired_workshop_images(temp.path(), 7).unwrap(), 2);
    assert!(!old.exists());
    assert!(!exact_old_limit.exists());
    for path in [&recent, &unrelated, &nested, &directory] {
        assert!(path.exists(), "should be retained: {}", path.display());
    }
    assert_eq!(expired_workshop_images(temp.path(), 7).unwrap(), 0);
}

#[test]
fn clear_all_workshop_cache_keeps_settings_games_and_saves() {
    let temp = TempDir::new("clear");
    let cache = temp.path().join("workshop-cache");
    for (relative, bytes) in [
        ("workshop-images/new.png", &b"four"[..]),
        ("workshop-translations/description.txt", &b"eightbytes"[..]),
        ("workshop-online-v1/details.json", &b"metadata"[..]),
    ] {
        let file = cache.join(relative);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }
    let settings = temp.path().join("settings.json");
    let save = temp.path().join("saves").join("slot.sav");
    fs::create_dir_all(save.parent().unwrap()).unwrap();
    fs::write(&settings, b"{}").unwrap();
    fs::write(&save, b"save-game").unwrap();

    assert_eq!(clear_workshop_cache(temp.path()).unwrap(), 22);
    assert!(temp.path().join("workshop-cache").is_dir());
    assert!(!cache.join("workshop-images").join("new.png").exists());
    assert!(!cache.join("workshop-translations").join("description.txt").exists());
    assert!(!cache.join("workshop-online-v1").join("details.json").exists());
    assert!(settings.is_file());
    assert_eq!(fs::read(save).unwrap(), b"save-game");
    assert_eq!(clear_workshop_cache(temp.path()).unwrap(), 0);
    assert_eq!(clear_workshop_cache(&temp.path().join("missing")).unwrap(), 0);
}

#[test]
fn background_image_requires_a_real_supported_file_and_survives_normalization() {
    let temp = TempDir::new("background");
    let picture = temp.path().join("wallpaper.png");
    fs::write(&picture, b"not really a png").unwrap();
    let text = temp.path().join("notes.txt");
    fs::write(&text, b"text").unwrap();
    assert!(validate_background_image(&picture));
    assert!(!validate_background_image(&text));
    assert!(!validate_background_image(&temp.path().join("missing.png")));

    let store = SettingsStore::new(temp.path());
    let mut settings = store.load();
    settings.background_image = Some(picture.clone());
    settings.background_mode = "fill".into();
    store.save(&settings).unwrap();
    let loaded = store.load();
    assert_eq!(loaded.background_image.as_deref(), Some(picture.as_path()));
    assert_eq!(loaded.background_mode, "fill");
    assert_eq!(
        BackgroundFit::from_setting(&loaded.background_mode),
        BackgroundFit::Fill
    );

    fs::remove_file(&picture).unwrap();
    let kept = store.load();
    assert_eq!(
        kept.background_image.as_deref(),
        Some(picture.as_path()),
        "a missing file must not silently drop the saved preference"
    );
    assert_eq!(kept.background_mode, "fill");
}

#[test]
fn background_fit_values_map_to_the_persisted_catalog() {
    assert_eq!(BackgroundFit::from_setting("cover"), BackgroundFit::Cover);
    assert_eq!(BackgroundFit::from_setting("fill"), BackgroundFit::Fill);
    assert_eq!(BackgroundFit::from_setting("center"), BackgroundFit::Center);
    assert_eq!(BackgroundFit::from_setting("solid"), BackgroundFit::Solid);
    assert_eq!(BackgroundFit::from_setting("unknown"), BackgroundFit::Cover);
    for fit in [
        BackgroundFit::Cover,
        BackgroundFit::Fill,
        BackgroundFit::Center,
        BackgroundFit::Solid,
    ] {
        assert_eq!(
            BackgroundFit::from_setting(fit.as_setting()),
            fit,
            "round trip failed for {fit:?}"
        );
    }
}

#[test]
fn appearance_and_target_language_normalize_without_losing_the_follow_modes() {
    let mut settings = AppSettings::default();
    assert_eq!(settings.ui_appearance, "system");
    assert!(settings.prefers_dark(true));
    assert!(!settings.prefers_dark(false));

    settings.ui_appearance = "light".into();
    assert!(!settings.prefers_dark(true));
    settings.ui_appearance = "dark".into();
    assert!(settings.prefers_dark(false));
    settings.ui_appearance = "sepia".into();
    assert_eq!(settings.clone().normalized().ui_appearance, "system");

    settings.translation_target_language = "en".into();
    assert_eq!(
        settings.clone().normalized().translation_target_language,
        "en-US"
    );
    settings.translation_target_language = String::new();
    assert_eq!(
        settings.clone().normalized().translation_target_language,
        ""
    );
    assert_eq!(
        resolve_target_language("", "en-US"),
        TranslationLanguage::English
    );
    assert_eq!(
        resolve_target_language("zh-Hans", "en-US"),
        TranslationLanguage::SimplifiedChinese
    );

    settings.translation_display = "unknown".into();
    assert_eq!(
        settings.clone().normalized().translation_display,
        "bilingual"
    );
}

#[test]
fn mod_backup_preferences_normalize_and_resolve_the_app_default() {
    let mut settings = AppSettings::default();
    assert_eq!(settings.mod_backup_dir, None);
    assert_eq!(settings.mod_backup_missing, "prompt");
    assert_eq!(
        settings.mod_backup().missing,
        ModBackupMissingAction::Prompt
    );
    let default = std::path::Path::new(r"C:\Data\Backups");
    assert_eq!(
        settings.mod_backup().resolve_directory(default),
        default.to_path_buf()
    );

    settings.mod_backup_dir = Some(PathBuf::from(r#""C:\My Backups""#));
    settings.mod_backup_missing = "restore".into();
    let normalized = settings.clone().normalized();
    assert_eq!(
        normalized.mod_backup_dir,
        Some(PathBuf::from(r"C:\My Backups"))
    );
    assert_eq!(
        normalized.mod_backup().missing,
        ModBackupMissingAction::Restore
    );
    assert_eq!(
        normalized.mod_backup().resolve_directory(default),
        PathBuf::from(r"C:\My Backups")
    );

    settings.mod_backup_missing = "sometimes".into();
    assert_eq!(settings.normalized().mod_backup_missing, "prompt");
}

#[test]
fn backup_directory_validation_requires_an_existing_folder() {
    let temp = TempDir::new("backup-dir");
    assert!(validate_backup_directory(temp.path()));
    assert!(!validate_backup_directory(&temp.path().join("missing")));
}

#[test]
fn performance_presets_round_trip_and_normalize() {
    let temp = TempDir::new("performance");
    let store = SettingsStore::new(temp.path());
    let mut settings = store.load();
    settings.performance.apply_preset(PerformancePreset::High);
    let saved = store.save(&settings).unwrap();
    assert!(saved.is_file());

    let reopened = SettingsStore::new(temp.path()).load();
    assert_eq!(reopened.performance.preset(), PerformancePreset::High);
    assert_eq!(reopened.performance.memory_mb, 512);
    assert_eq!(reopened.performance.background_fps, 30);
    assert_eq!(reopened.performance.download_concurrency, 10);

    let mut broken = reopened.performance.clone();
    broken.preset = "turbo".into();
    broken.memory_mb = 1;
    let broken = broken.normalized();
    assert_eq!(broken.preset(), PerformancePreset::Balanced);
    assert_eq!(broken.memory_mb, 256);
}

#[test]
fn settings_prefer_sqlite_once_the_database_exists() {
    let temp = TempDir::new("sqlite");
    let store = SettingsStore::new(temp.path());
    let database = pdxnext_rust::store::Store::open(temp.path()).unwrap();
    let mut settings = AppSettings::default();
    settings.ui_appearance = "dark".into();
    settings.translation_target_language = "en-US".into();
    store.save(&settings).unwrap();

    let reopened = SettingsStore::new(temp.path()).load();
    assert_eq!(reopened.ui_appearance, "dark");
    assert_eq!(reopened.translation_target_language, "en-US");
    assert_eq!(
        store.path(),
        temp.path().join(pdxnext_rust::store::DB_FILE_NAME)
    );
    drop(database);
}

#[test]
fn translation_credentials_require_https_base_key_and_keep_the_key_out_of_reports() {
    let mut settings = AppSettings::default();
    settings.translation_engine = "openai".into();
    settings.translation_api_base = "https://api.example.com/v1".into();
    settings.translation_api_key = "sk-secret-value".into();
    settings.translation_model = "local-model".into();
    settings.translation_target_language = "zh-CN".into();
    let translator = OpenAiTranslator::from_settings(&settings).unwrap();
    assert_eq!(
        translator.endpoint(),
        "https://api.example.com/v1/chat/completions"
    );
    assert_eq!(translator.model, "local-model");

    let redacted = settings.redacted();
    assert_eq!(redacted.translation_api_key, "***");
    assert!(!redacted.translation_api_key.contains("sk-secret-value"));
}

#[test]
fn settings_persist_newer_fields_without_losing_older_values() {
    let temp = TempDir::new("fields");
    let store = SettingsStore::new(temp.path());
    let mut settings = store.load();
    settings.translation_model = "local-model".into();
    settings.window_always_on_top = true;
    settings.background_mode = "center".into();
    settings.game_executables
        .insert("victoria3".into(), PathBuf::from(r"D:\Games\V3\binaries\v3.exe"));
    store.save(&settings).unwrap();

    let raw: serde_json::Value =
        serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(raw["translation_model"], "local-model");
    assert_eq!(raw["window_always_on_top"], true);
    assert_eq!(raw["background_mode"], "center");
    assert!(raw["game_executables"]["victoria3"].is_string());

    let reopened = store.load();
    assert_eq!(reopened.translation_model, "local-model");
    assert!(reopened.window_always_on_top);
    assert_eq!(
        reopened
            .game_executables
            .get("victoria3")
            .map(|path| path.to_string_lossy().into_owned()),
        Some(r"D:\Games\V3\binaries\v3.exe".to_string())
    );
}

#[test]
fn typography_settings_survive_a_reopen() {
    let temp = TempDir::new("typography");
    let store = SettingsStore::new(temp.path());
    let mut settings = store.load();
    settings.ui_density = "loose".into();
    settings.ui_font_size = 18;
    settings.ui_font_scale = 125;
    settings.ui_font_family = "Segoe UI".into();
    settings.ui_mono_font_family = "Consolas".into();
    store.save(&settings).unwrap();

    let reopened = SettingsStore::new(temp.path()).load();
    assert_eq!(reopened.ui_density, "loose");
    assert_eq!(reopened.ui_font_size, 18);
    assert_eq!(reopened.ui_font_scale, 125);
    assert_eq!(reopened.ui_font_family, "Segoe UI");
    assert_eq!(reopened.ui_mono_font_family, "Consolas");

    let raw: serde_json::Value =
        serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(raw["ui_density"], "loose");
    assert_eq!(raw["ui_font_size"], 18);
    assert_eq!(raw["ui_font_scale"], 125);
    assert_eq!(raw["ui_font_family"], "Segoe UI");
    assert_eq!(raw["ui_mono_font_family"], "Consolas");
}

#[test]
fn typography_settings_keep_legacy_files_and_reject_out_of_range_values() {
    let legacy = TempDir::new("typography-legacy");
    fs::write(
        legacy.path().join("settings.json"),
        br#"{"language":"zh-CN","proxy_mode":"direct"}"#,
    )
    .unwrap();
    let old = SettingsStore::new(legacy.path()).load();
    assert_eq!(old.ui_density, "standard");
    assert_eq!(old.ui_font_size, 0);
    assert_eq!(old.ui_font_scale, 100);
    assert_eq!(old.ui_font_family, ".SystemUIFont");
    // The monospace face follows the system until the user picks one.
    assert_eq!(old.ui_mono_font_family, "");

    let store = SettingsStore::new(legacy.path());
    let mut settings = store.load();
    settings.ui_density = "huge".into();
    settings.ui_font_size = 99;
    settings.ui_font_scale = 900;
    settings.ui_font_family = "   ".into();
    settings.ui_mono_font_family = String::new();
    store.save(&settings).unwrap();
    let normalized = store.load();
    assert_eq!(normalized.ui_density, "standard");
    assert_eq!(normalized.ui_font_size, 0);
    assert_eq!(normalized.ui_font_scale, 200);
    assert_eq!(normalized.ui_font_family, ".SystemUIFont");
    assert_eq!(normalized.ui_mono_font_family, "");
    assert!(DENSITIES.contains(&normalized.ui_density.as_str()));
}

#[test]
fn density_presets_drive_body_size_and_line_height() {
    assert_eq!(body_size("compact", 0), 13.0);
    assert_eq!(body_size("standard", 0), 14.0);
    assert_eq!(body_size("loose", 0), 15.0);
    assert_eq!(line_height("compact", 0), 30.0);
    assert_eq!(line_height("standard", 0), 36.0);
    assert_eq!(line_height("loose", 0), 44.0);
    // A separate size override moves the glyphs without leaving the density.
    assert_eq!(body_size("standard", 18), 18.0);
    assert_eq!(line_height("standard", 18), 36.0);
    assert_eq!(normalize_font_size(18), 18);
    assert_eq!(normalize_font_size(4), 0);
}

#[test]
fn a_font_the_machine_does_not_have_falls_back_to_the_system_font() {
    let installed = vec![
        "Segoe UI".to_string(),
        "Consolas".to_string(),
        "Cascadia Mono".to_string(),
    ];
    assert_eq!(resolve_family("Segoe UI", &installed), "Segoe UI");
    assert_eq!(
        resolve_family("Nonexistent Face", &installed),
        SYSTEM_UI_FONT
    );
    // The monospace face follows the system when it is unset or missing.
    assert_eq!(resolve_mono_family("", &installed), "");
    assert_eq!(
        resolve_mono_family("Nonexistent Mono", &installed),
        ""
    );
    assert_eq!(resolve_mono_family("Consolas", &installed), "Consolas");
    // A machine without any mono family still renders with the system font.
    let without_mono = vec!["Segoe UI".to_string()];
    assert_eq!(resolve_mono_family("Nonexistent Mono", &without_mono), "");
}

#[test]
fn typography_defaults_follow_the_system_and_survive_a_reopen() {
    let temp = TempDir::new("typography-defaults");
    let store = SettingsStore::new(temp.path());
    let settings = store.load();
    assert_eq!(settings.ui_font_family, ".SystemUIFont");
    assert_eq!(settings.ui_mono_font_family, "");
    assert_eq!(settings.ui_font_scale, 100);
    assert_eq!(settings.ui_density, "standard");
    assert_eq!(settings.ui_font_size, 0);

    // Reopening reads the same defaults back.
    let reopened = SettingsStore::new(temp.path()).load();
    assert_eq!(reopened.ui_font_family, ".SystemUIFont");
    assert_eq!(reopened.ui_mono_font_family, "");

    // A monospace face the user picked is kept across a reopen.
    let mut picked = reopened;
    picked.ui_mono_font_family = "Consolas".into();
    store.save(&picked).unwrap();
    let after = SettingsStore::new(temp.path()).load();
    assert_eq!(after.ui_mono_font_family, "Consolas");
    assert_eq!(after.ui_font_family, ".SystemUIFont");
}

#[test]
fn clearing_manual_proxy_persists_an_empty_value_and_returns_to_direct() {
    let temp = TempDir::new("proxy-clear");
    let store = SettingsStore::new(temp.path());
    let mut settings = AppSettings::default();
    settings.proxy_mode = "manual".into();
    settings.proxy_url = "http://127.0.0.1:7890".into();
    store.save(&settings).unwrap();
    assert_eq!(
        SettingsStore::new(temp.path()).load().effective_proxy().as_deref(),
        Some("http://127.0.0.1:7890")
    );

    // Clearing the field writes an empty URL instead of leaving the old one
    // behind, so the next render and a reopen both report no manual proxy.
    let cleared = store
        .update(|settings| settings.proxy_url.clear())
        .unwrap();
    assert_eq!(cleared.proxy_url, "");
    assert_eq!(cleared.proxy_mode, "manual");
    assert_eq!(cleared.effective_proxy(), None);
    let reopened = SettingsStore::new(temp.path()).load();
    assert_eq!(reopened.proxy_url, "");
    assert_eq!(reopened.effective_proxy(), None);
}

#[test]
fn clearing_translation_base_and_key_removes_the_credentials() {
    let temp = TempDir::new("translation-clear");
    let store = SettingsStore::new(temp.path());
    let mut settings = AppSettings::default();
    settings.translation_engine = "openai".into();
    settings.translation_api_base = "https://api.example.com/v1".into();
    settings.translation_api_key = "sk-secret".into();
    settings.translation_model = "local-model".into();
    store.save(&settings).unwrap();
    assert!(OpenAiTranslator::from_settings(&SettingsStore::new(temp.path()).load()).is_ok());

    let cleared_key = store
        .update(|settings| settings.translation_api_key.clear())
        .unwrap();
    assert_eq!(cleared_key.translation_api_key, "");
    assert_eq!(
        OpenAiTranslator::from_settings(&cleared_key).unwrap_err().kind,
        ErrorKind::InvalidData
    );

    let cleared = store
        .update(|settings| settings.translation_api_base.clear())
        .unwrap();
    assert_eq!(cleared.translation_api_base, "");
    let reopened = SettingsStore::new(temp.path()).load();
    assert_eq!(reopened.translation_api_base, "");
    assert_eq!(reopened.translation_api_key, "");
    assert!(!reopened.redacted().translation_api_key.contains("sk-secret"));
}

#[test]
fn motion_preference_defaults_to_system_and_normalizes_unknown_values() {
    let temp = TempDir::new("motion");
    let store = SettingsStore::new(temp.path());
    // Default and legacy files (no field) follow the Windows setting.
    assert_eq!(AppSettings::default().ui_motion, "system");
    fs::write(
        temp.path().join("settings.json"),
        br#"{"language":"zh-CN"}"#,
    )
    .unwrap();
    assert_eq!(SettingsStore::new(temp.path()).load().ui_motion, "system");

    // Every supported mode round-trips through a reopen.
    for mode in ["full", "reduced", "off", "system"] {
        let saved = store
            .update(|settings| settings.ui_motion = mode.to_string())
            .unwrap();
        assert_eq!(saved.ui_motion, mode);
        assert_eq!(SettingsStore::new(temp.path()).load().ui_motion, mode);
    }

    // A hand-edited unknown value falls back to following the system.
    fs::write(
        temp.path().join("settings.json"),
        br#"{"ui_motion":"turbo"}"#,
    )
    .unwrap();
    assert_eq!(SettingsStore::new(temp.path()).load().ui_motion, "system");
}

fn sample_theme(name: &str, mode: ThemeMode) -> CustomTheme {
    let mut colors = BTreeMap::new();
    colors.insert("bg".to_string(), "#101114".to_string());
    colors.insert("text".to_string(), "#f5f5f7".to_string());
    CustomTheme::new(name, mode, colors)
}

#[test]
fn custom_themes_save_select_rename_and_delete_through_the_theme_repo() {
    let temp = TempDir::new("themes");
    let store = pdxnext_rust::store::Store::open(temp.path()).unwrap();
    let themes = store.repos().themes;

    let first = themes
        .create(
            "Ocean",
            ThemeMode::Dark,
            sample_theme("Ocean", ThemeMode::Dark).colors,
        )
        .unwrap();
    let second = themes
        .create(
            "Sunset",
            ThemeMode::Light,
            sample_theme("Sunset", ThemeMode::Light).colors,
        )
        .unwrap();
    assert_eq!(themes.list().unwrap().len(), 2);

    let mut renamed = first.clone();
    renamed.name = "Ocean renamed".to_string();
    renamed
        .colors
        .insert("accent".to_string(), "#7c8cf8".to_string());
    let renamed = themes.upsert(&renamed).unwrap();
    assert_eq!(
        themes.get(&renamed.id).unwrap().unwrap().name,
        "Ocean renamed"
    );
    assert_eq!(
        themes.get(&renamed.id).unwrap().unwrap().color("accent"),
        Some("#7c8cf8")
    );

    assert!(themes.select(Some(renamed.id.as_str())).unwrap());
    assert_eq!(themes.selected().unwrap().unwrap().id, renamed.id);

    assert!(themes.delete(&renamed.id).unwrap());
    assert!(themes.selected().unwrap().is_none());
    let remaining = themes.list().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id.as_str(), second.id.as_str());
}

#[test]
fn the_selected_custom_theme_survives_a_database_reopen() {
    let temp = TempDir::new("themes-reopen");
    let theme: CustomTheme = {
        let store = pdxnext_rust::store::Store::open(temp.path()).unwrap();
        let themes = store.repos().themes;
        let mut colors = sample_theme("Persisted", ThemeMode::Light).colors;
        colors.insert("accent".to_string(), "#e0a64b".to_string());
        let theme = themes
            .create("Persisted", ThemeMode::Light, colors)
            .unwrap();
        assert!(themes.select(Some(theme.id.as_str())).unwrap());
        theme
    };
    let store = pdxnext_rust::store::Store::open(temp.path()).unwrap();
    let reopened = store.repos().themes.selected().unwrap().unwrap();
    assert_eq!(reopened.id, theme.id);
    assert_eq!(reopened.name, "Persisted");
    assert_eq!(reopened.mode, ThemeMode::Light);
    assert_eq!(reopened.color("accent"), Some("#e0a64b"));
}

mod settings_nav_and_performance {
    use pdxnext_rust::settings::{
        current_performance, motion_duration_for, publish_performance, surface_motion, AppSettings,
        BackgroundFit, MotionSurface, PerformancePreset, PerformanceSettings, SettingsStore,
        FOREGROUND_FOLLOW, MOTION_SPEED_MAX, MOTION_SPEED_MIN,
    };
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    static Y: AtomicU64 = AtomicU64::new(1);
    static SERIAL: Mutex<()> = Mutex::new(());

    fn temp(name: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pdxnext-settings-nav-perf-{name}-{}-{}-{stamp}",
            std::process::id(),
            Y.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn motion_speed_scales_and_clamps_to_the_canonical_ladder() {
        assert_eq!(motion_duration_for(160, 100), Duration::from_millis(160));
        assert_eq!(motion_duration_for(160, 200), Duration::from_millis(80));
        assert_eq!(motion_duration_for(160, 125), Duration::from_millis(128));
        assert_eq!(motion_duration_for(160, 50), Duration::from_millis(320));
        assert_eq!(motion_duration_for(350, 50), Duration::from_millis(350));
        assert_eq!(motion_duration_for(160, 1), Duration::from_millis(320));
        assert_eq!(motion_duration_for(160, 10_000), Duration::from_millis(80));
        assert_eq!(MOTION_SPEED_MIN, 50);
        assert_eq!(MOTION_SPEED_MAX, 200);
    }

    #[test]
    fn eight_surfaces_and_four_modes_resolve_against_windows_reduce_motion() {
        let mut settings = AppSettings::default();
        settings.ui_motion = "full".to_string();
        for surface in [
            MotionSurface::Page,
            MotionSurface::Hover,
            MotionSurface::Sidebar,
            MotionSurface::Popup,
            MotionSurface::Image,
            MotionSurface::Skeleton,
            MotionSurface::Scroll,
            MotionSurface::Sort,
        ] {
            let (resolution, duration) = surface_motion(&settings, surface, true, 160);
            assert_eq!(resolution, pdxnext_rust::settings::MotionResolution::Animate);
            assert_eq!(duration, Duration::from_millis(160));
        }

        settings.ui_motion = "reduced".to_string();
        let (resolution, duration) = surface_motion(&settings, MotionSurface::Page, false, 280);
        assert_eq!(resolution, pdxnext_rust::settings::MotionResolution::Essential);
        assert_eq!(duration, Duration::from_millis(80));

        settings.ui_motion = "off".to_string();
        let (resolution, duration) = surface_motion(&settings, MotionSurface::Page, false, 280);
        assert_eq!(resolution, pdxnext_rust::settings::MotionResolution::Snap);
        assert_eq!(duration, Duration::ZERO);

        settings.ui_motion = "system".to_string();
        let (resolution, _) = surface_motion(&settings, MotionSurface::Page, true, 160);
        assert_eq!(resolution, pdxnext_rust::settings::MotionResolution::Essential);
        let (resolution, _) = surface_motion(&settings, MotionSurface::Page, false, 160);
        assert_eq!(resolution, pdxnext_rust::settings::MotionResolution::Animate);
    }

    #[test]
    fn every_per_surface_motion_switch_can_snap_its_own_surface() {
        let mut settings = AppSettings::default();
        settings.ui_motion = "full".to_string();
        let surfaces = [
            (MotionSurface::Page, 0),
            (MotionSurface::Hover, 1),
            (MotionSurface::Sidebar, 2),
            (MotionSurface::Popup, 3),
            (MotionSurface::Image, 4),
            (MotionSurface::Skeleton, 5),
            (MotionSurface::Scroll, 6),
            (MotionSurface::Sort, 7),
        ];
        for (surface, index) in surfaces {
            settings.performance = PerformanceSettings::default();
            match index {
                0 => settings.performance.page_motion = false,
                1 => settings.performance.hover_motion = false,
                2 => settings.performance.sidebar_motion = false,
                3 => settings.performance.popup_motion = false,
                4 => settings.performance.image_motion = false,
                5 => settings.performance.skeleton_motion = false,
                6 => settings.performance.scroll_motion = false,
                7 => settings.performance.sort_motion = false,
                _ => unreachable!(),
            }
            let (resolution, duration) = surface_motion(&settings, surface, false, 160);
            assert_eq!(resolution, pdxnext_rust::settings::MotionResolution::Snap);
            assert_eq!(duration, Duration::ZERO);
            for (other, i) in surfaces {
                if i != index {
                    let (r, d) = surface_motion(&settings, other, false, 160);
                    assert_eq!(r, pdxnext_rust::settings::MotionResolution::Animate);
                    assert_eq!(d, Duration::from_millis(160));
                }
            }
        }
    }

    #[test]
    fn app_settings_expose_page_and_speed_resolution_wrappers() {
        let mut settings = AppSettings::default();
        settings.ui_motion = "full".to_string();
        settings.performance.motion_speed = 125;
        settings.performance.page_motion = false;
        assert_eq!(
            settings.page_motion_resolution(false),
            pdxnext_rust::settings::MotionResolution::Snap
        );
        assert_eq!(settings.motion_duration(160, false), Duration::ZERO);
        settings.performance.page_motion = true;
        assert_eq!(
            settings.page_motion_resolution(false),
            pdxnext_rust::settings::MotionResolution::Animate
        );
        assert_eq!(settings.motion_duration(160, false), Duration::from_millis(128));
    }

    #[test]
    fn saving_the_profile_publishes_it_immediately_for_shared_consumers() {
        let _lock = SERIAL.lock().unwrap();
        let dir = temp("publish");
        let store = SettingsStore::new(&dir);
        let mut settings = store.load();
        settings.performance = PerformanceSettings {
            preset: "custom".into(),
            foreground_fps: 120,
            background_fps: 10,
            memory_mb: 512,
            download_concurrency: 4,
            image_quality: "high".into(),
            motion_speed: 150,
            ..PerformanceSettings::default()
        };
        store.save(&settings).unwrap();
        let live = current_performance();
        assert_eq!(live.preset, "custom");
        assert_eq!(live.foreground_fps, 120);
        assert_eq!(live.background_fps, 10);
        assert_eq!(live.memory_mb, 512);
        assert_eq!(live.download_concurrency, 4);
        assert_eq!(live.image_quality, "high");
        assert_eq!(live.motion_speed, 150);
        assert_eq!(pdxnext_rust::settings::memory_bytes(), 512 * 1024 * 1024);
        assert_eq!(pdxnext_rust::settings::hot_entries(), 512 * 32);

        let saved = store
            .update(|current| current.performance.apply_preset(PerformancePreset::Saver))
            .unwrap();
        assert_eq!(saved.performance.preset(), PerformancePreset::Saver);
        assert_eq!(saved.performance.foreground_fps, 60);
        assert_eq!(saved.performance.background_fps, 5);
        assert_eq!(saved.performance.memory_mb, 128);
        assert_eq!(saved.performance.download_concurrency, 3);
        assert_eq!(current_performance().preset(), PerformancePreset::Saver);
        assert_eq!(pdxnext_rust::settings::memory_bytes(), 128 * 1024 * 1024);

        publish_performance(&PerformanceSettings::default());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn performance_profile_round_trips_through_sqlite_and_json() {
        let _lock = SERIAL.lock().unwrap();
        let dir = temp("roundtrip");
        let store = SettingsStore::new(&dir);
        let mut settings = store.load();
        settings.performance.motion_speed = 175;
        settings.performance.image_quality = "saver".into();
        settings.performance.minimize_pause = false;
        settings.performance.idle_pause = false;
        settings.performance.game_eco = false;
        settings.performance.hover_motion = false;
        settings.performance.sort_motion = false;
        settings.performance.mark_custom();
        store.save(&settings).unwrap();
        let reopened = SettingsStore::new(&dir).load();
        assert_eq!(reopened.performance, settings.clone().normalized().performance);

        let db = pdxnext_rust::store::Store::open(&dir).unwrap();
        let saved = store
            .update(|current| {
                current.performance.foreground_fps = 144;
                current.performance.background_fps = 12;
                current.performance.download_concurrency = 9;
                current.performance.mark_custom();
            })
            .unwrap();
        assert_eq!(saved.performance.foreground_fps, 144);
        drop(db);
        let reopened = SettingsStore::new(&dir).load();
        assert_eq!(reopened.performance.foreground_fps, 144);
        assert_eq!(reopened.performance.background_fps, 12);
        assert_eq!(reopened.performance.download_concurrency, 9);
        assert_eq!(reopened.performance.motion_speed, 175);
        assert_eq!(reopened.performance.image_quality, "saver");
        assert_eq!(reopened.performance.preset(), PerformancePreset::Custom);
        assert!(!reopened.performance.minimize_pause);
        assert!(!reopened.performance.idle_pause);
        assert!(!reopened.performance.game_eco);
        assert!(!reopened.performance.hover_motion);
        assert!(!reopened.performance.sort_motion);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_performance_values_fall_back_and_balanced_pins_targets() {
        let mut settings = PerformanceSettings::default();
        settings.preset = "saver".into();
        settings.foreground_fps = FOREGROUND_FOLLOW;
        settings.background_fps = 30;
        settings.memory_mb = 512;
        settings.download_concurrency = 10;
        let pinned = settings.clone().normalized();
        assert_eq!(pinned.preset(), PerformancePreset::Saver);
        assert_eq!(pinned.foreground_fps, 60);
        assert_eq!(pinned.background_fps, 5);
        assert_eq!(pinned.memory_mb, 128);
        assert_eq!(pinned.download_concurrency, 3);

        let mut corrupt = PerformanceSettings::default();
        corrupt.preset = "custom".into();
        corrupt.foreground_fps = 17;
        corrupt.background_fps = 0;
        corrupt.memory_mb = 2;
        corrupt.download_concurrency = 0;
        corrupt.image_quality = "ultra".into();
        corrupt.motion_speed = 3;
        let repaired = corrupt.normalized();
        assert_eq!(repaired.foreground_fps, 30);
        assert_eq!(repaired.background_fps, 1);
        assert_eq!(repaired.memory_mb, 64);
        assert_eq!(repaired.download_concurrency, 1);
        assert_eq!(repaired.image_quality, "balanced");
        assert_eq!(repaired.motion_speed, 50);
        assert_eq!(BackgroundFit::from_setting("bogus"), BackgroundFit::Cover);
    }
}