use pdxnext_rust::contracts::{
    Capabilities, ErrorKind, GameInstallation, ModEntry, ModSource, PlaySetMod, SupportLevel,
};
use pdxnext_rust::games;
use pdxnext_rust::games::loadfile::{self, LoadFileKind};
use pdxnext_rust::launch;
use pdxnext_rust::launch::session::{self, ApplyMode, SessionOutcome, SessionState};
use pdxnext_rust::store::Store;
use pdxnext_rust::mods::{self, AutoSortMode};
use pdxnext_rust::playsets::PlaySetService;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(name: &str) -> Self {
        let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pdxnext-b-line-{name}-{}-{sequence}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write(path: impl AsRef<Path>, content: impl AsRef<[u8]>) {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn fixture_game(root: &Path, id: &str, format_version: &str, exe: &Path) -> GameInstallation {
    let user_data = root.join("user");
    let mod_path = user_data.join("mod");
    fs::create_dir_all(&mod_path).unwrap();
    let support = games::known_support(id);
    GameInstallation {
        id: id.to_string(),
        raw_game_id: id.to_string(),
        display_name: id.to_string(),
        version: "1.0.0".to_string(),
        raw_version: "1.0.0".to_string(),
        install_root: root.join("game-install"),
        launcher_settings_path: root.join("game-install").join("launcher-settings.json"),
        user_data_dir: user_data,
        exe_path: exe.to_path_buf(),
        exe_args: Vec::new(),
        format_version: format_version.to_string(),
        support,
        capabilities: Capabilities::for_game(id, support),
        app_id: None,
        theme_file: None,
        dlc_path: root.join("game-install"),
        mod_path,
        discovery_source: "fixture".to_string(),
        missing: false,
    }
}

fn fixture_mod(id: &str, name: &str, path: Option<&Path>, archive: Option<&Path>) -> ModEntry {
    ModEntry {
        id: id.to_string(),
        game_id: "hoi4".to_string(),
        name: name.to_string(),
        version: "1.0".to_string(),
        supported_version: "1.20.*".to_string(),
        path: path.map(Path::to_path_buf),
        archive_path: archive.map(Path::to_path_buf),
        thumbnail_path: None,
        size_bytes: 0,
        workshop_id: None,
        source: ModSource::Local,
        description: String::new(),
        tags: Vec::new(),
        enabled: false,
        in_playset: false,
        unregistered: false,
        warning: None,
    }
}

#[test]
fn launcher_settings_probe_expands_paths_and_canonicalizes_aliases() {
    let temp = TempDir::new("probe");
    let install = temp.path().join("Cities_Skylines");
    let launcher_dir = install.join("launcher");
    fs::create_dir_all(&launcher_dir).unwrap();
    let exe = install.join("binaries").join("cities.exe");
    write(&exe, b"fixture");
    let user_dir = temp.path().join("city-user");
    fs::create_dir_all(&user_dir).unwrap();
    write(
        launcher_dir.join("launcher-settings.json"),
        format!(
            r#"{{
                // comments and trailing commas are accepted
                "gameId": "cities_v2",
                "displayName": "Cities: Skylines",
                "version": "1.20.2",
                "rawVersion": "1.20.2",
                "formatVersion": 1.1,
                "gameDataPath": {:?},
                "dlcPath": "../dlc",
                "modsCompatibilityStandardConfig": {{ "enabled": true, "path": {:?} }},
                "exePath": "../binaries/cities.exe",
                "exeArgs": ["--launched-from-launcher", ""],
                "themeFile": "../assets/theme.json",
                "alternativeExecutables": [{{
                    "exePath": "../binaries/cities.exe",
                    "exeArgs": ["--debug"],
                    "label": {{ "en": "Debug", "zh-hans": "调试模式" }}
                }}]
            }}"#,
            user_dir.to_string_lossy(),
            user_dir.join("mods").to_string_lossy()
        ),
    );
    assert_eq!(
        games::find_launcher_settings(&install),
        Some(launcher_dir.join("launcher-settings.json"))
    );
    let game = games::probe_game_path(&install).unwrap();
    assert_eq!(game.id, "cities_skylines");
    assert_eq!(game.raw_game_id, "cities_v2");
    assert_eq!(game.support, SupportLevel::LaunchOnly);
    assert!(game.capabilities.launch);
    assert!(game.capabilities.playsets);
    assert!(game.capabilities.mod_library);
    assert_eq!(game.format_version, "1.1");
    assert_eq!(game.exe_path, exe);
    assert_eq!(game.mod_path, user_dir.join("mods"));
    assert_eq!(game.exe_args, vec!["--launched-from-launcher"]);
    assert_eq!(
        game.theme_file.as_deref(),
        Some(install.join("assets").join("theme.json").as_path())
    );
    assert!(!game.missing);
    let alternatives = games::alternative_executables(&game);
    assert_eq!(alternatives.len(), 1);
    assert_eq!(alternatives[0].label, "调试模式");
    assert_eq!(alternatives[0].args, vec!["--debug"]);
    assert!(
        games::expand_env("%USER_DOCUMENTS%/Paradox Interactive").contains("Paradox Interactive")
    );
    assert!(!games::expand_env("%USER_DOCUMENTS%/x").contains('%'));
}

#[test]
fn probe_cs2_uses_compatibility_mod_path_and_reports_full_capabilities() {
    let temp = TempDir::new("cs2");
    let install = temp.path().join("CS2");
    let user_dir = temp.path().join("cs2-user");
    let mod_dir = temp.path().join("cs2-cache-mods");
    fs::create_dir_all(&install).unwrap();
    fs::create_dir_all(&user_dir).unwrap();
    fs::create_dir_all(&mod_dir).unwrap();
    let exe = install.join("Cities2.exe");
    write(&exe, b"fixture");
    write(
        install.join("launcher-settings.json"),
        serde_json::to_vec_pretty(&json!({
            "gameId": "cities_skylines_2",
            "displayName": "Cities: Skylines II",
            "version": "1.5.0",
            "formatVersion": 1.1,
            "gameDataPath": user_dir.to_string_lossy(),
            "exePath": "./Cities2.exe",
            "modsCompatibilityStandardConfig": {
                "enabled": true,
                "path": mod_dir.to_string_lossy()
            }
        }))
        .unwrap(),
    );
    let game = games::probe_game_path(&install).unwrap();
    assert_eq!(game.id, "cities_skylines_2");
    assert_eq!(game.support, SupportLevel::Full);
    assert_eq!(game.mod_path, mod_dir);
    assert!(game.capabilities.playsets);
    assert_eq!(
        loadfile::format_for_game(&game),
        LoadFileKind::PlaysetConfigV1
    );
    assert_eq!(
        loadfile::load_file_path(&game),
        mod_dir.join("playset_config.json")
    );
}

#[test]
fn discovery_is_sorted_unique_and_uses_support_matrix() {
    let games = games::discover_games().unwrap();
    eprintln!(
        "discovered games: {:?}",
        games
            .iter()
            .map(|game| format!(
                "{} [{}] app={:?} format={} user={}",
                game.id,
                game.support.label_zh(),
                game.app_id,
                game.format_version,
                game.user_data_dir.display()
            ))
            .collect::<Vec<_>>()
    );
    let mut ids = games
        .iter()
        .map(|game| game.id.to_ascii_lowercase())
        .collect::<Vec<_>>();
    let original_len = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), original_len, "discovered ids must be unique");
    let known = games::known_games();
    assert!(known
        .iter()
        .any(|game| game.id == "hoi4" && game.support == SupportLevel::Full));
    assert!(known
        .iter()
        .any(|game| game.id == "cities_skylines" && game.support == SupportLevel::LaunchOnly));
    assert_eq!(games::canonical_game_id("cities_v2"), "cities_skylines");
    assert_eq!(games::known_support("eu5"), SupportLevel::Full);
}

#[test]
fn loadfile_v0_preserves_unknown_keys_and_writes_compact_atomic_json() {
    let temp = TempDir::new("loadfile-v0");
    let game = fixture_game(temp.path(), "hoi4", "0", Path::new("unused.exe"));
    let config = loadfile::load_file_path(&game);
    let original = br#"{"future":{"keep":[3,2,1]},"enabled_mods":["mod/old.mod"],"disabled_dlcs":["dlc/old.dlc"]}"#;
    write(&config, original);
    let mod_a = fixture_mod("mod/a.mod", "A", Some(temp.path()), None);
    let mod_b = fixture_mod("mod/b.mod", "B", Some(temp.path()), None);
    let mod_c = fixture_mod("mod/c.mod", "C", Some(temp.path()), None);
    let playset = pdxnext_rust::contracts::PlaySet {
        id: "ps".to_string(),
        game_id: "hoi4".to_string(),
        name: "Main".to_string(),
        active: true,
        mods: vec![
            PlaySetMod {
                mod_id: "mod/b.mod".into(),
                enabled: true,
                position: 0,
            },
            PlaySetMod {
                mod_id: "mod/a.mod".into(),
                enabled: true,
                position: 1,
            },
            PlaySetMod {
                mod_id: "mod/c.mod".into(),
                enabled: false,
                position: 2,
            },
        ],
        disabled_dlcs: vec!["dlc/disabled.dlc".into()],
        updated_at: "2026-01-01T00:00:00Z".into(),
    };
    let preview = loadfile::apply_playset(&game, &playset, &[mod_a, mod_b, mod_c]).unwrap();
    let bytes = fs::read(&config).unwrap();
    assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert!(!bytes.ends_with(b"\n"));
    assert!(!preview.content.contains('\n'));
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    let keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, vec!["future", "enabled_mods", "disabled_dlcs"]);
    assert_eq!(value["future"]["keep"], json!([3, 2, 1]));
    assert_eq!(value["enabled_mods"], json!(["mod/b.mod", "mod/a.mod"]));
    assert_eq!(value["disabled_dlcs"], json!(["dlc/disabled.dlc"]));
    assert_eq!(
        fs::read(format!("{}.bak", config.display())).unwrap(),
        original
    );
    assert_eq!(preview.format, "dlc_load_v0");
    let parsed = loadfile::read_load_file(&config).unwrap();
    assert_eq!(parsed.enabled_mods, vec!["mod/b.mod", "mod/a.mod"]);
    assert_eq!(parsed.disabled_dlcs, vec!["dlc/disabled.dlc"]);
    assert_eq!(parsed.revision, preview.revision);
}

#[test]
fn cities1_playsets_use_cgsf_and_not_pdx_content_load() {
    let temp = TempDir::new("cities1-playset");
    let game = fixture_game(temp.path(), "cities_skylines", "1", Path::new("unused.exe"));
    assert!(game.capabilities.playsets);
    let config = loadfile::load_file_path(&game);
    let legacy = br#"{"enabledUGC":[{"path":"keep-me"}],"enabledMods":[],"disabledDLC":[]}"#;
    write(&config, legacy);
    let mod_entry = fixture_mod("pdx:1", "One", Some(temp.path()), None);
    let playset = pdxnext_rust::contracts::PlaySet {
        id: "ps".into(), game_id: "cities_skylines".into(), name: "CGSF".into(), active: true,
        mods: vec![PlaySetMod { mod_id: "pdx:1".into(), enabled: true, position: 0 }],
        disabled_dlcs: Vec::new(), updated_at: "2026-01-01T00:00:00Z".into(),
    };
    let report = loadfile::apply_playset_with_report(&game, &playset, &[mod_entry.clone()]).unwrap();
    assert_eq!(report.preview.format, "cities_skylines_cgsf");
    assert_eq!(fs::read(&config).unwrap(), legacy);
    assert!(!loadfile::load_file_path(&game).file_name().unwrap().eq("dlc_load.json"));
    let created = PlaySetService::new(temp.path().join("data-root")).create("cities_skylines", "CGSF").unwrap();
    assert_eq!(created.game_id, "cities_skylines");
}

#[test]
fn loadfile_v1_and_v11_map_dirs_and_archives_and_preserve_ugc() {
    let temp = TempDir::new("loadfile-v1");
    let dir_mod = temp.path().join("mods/dir_mod");
    let archive = temp.path().join("mods/archive_mod.zip");
    fs::create_dir_all(&dir_mod).unwrap();
    write(&archive, b"PK fixture");
    let mod_dir = fixture_mod("local:hoi4:dir_mod", "Dir Mod", Some(&dir_mod), None);
    let mod_zip = fixture_mod("mod/archive.mod", "Archive", None, Some(&archive));
    let playset = pdxnext_rust::contracts::PlaySet {
        id: "ps".into(),
        game_id: "victoria3".into(),
        name: "V".into(),
        active: true,
        mods: vec![
            PlaySetMod {
                mod_id: "mod/archive.mod".into(),
                enabled: true,
                position: 0,
            },
            PlaySetMod {
                mod_id: "local:hoi4:dir_mod".into(),
                enabled: true,
                position: 1,
            },
        ],
        disabled_dlcs: vec!["pops-1".into()],
        updated_at: "2026-01-01T00:00:00Z".into(),
    };

    let game_v1 = fixture_game(
        &temp.path().join("v1"),
        "victoria3",
        "1",
        Path::new("unused.exe"),
    );
    let v1_config = loadfile::load_file_path(&game_v1);
    write(
        &v1_config,
        br#"{"enabledUGC":[{"path":"D:/ugc"}],"disabledDLC":[],"enabledMods":[],"custom":{"x":1}}"#,
    );
    let report = loadfile::apply_playset_with_report(
        &game_v1,
        &playset,
        &[mod_dir.clone(), mod_zip.clone()],
    )
    .unwrap();
    assert_eq!(report.skipped_mods, vec!["local:hoi4:dir_mod"]);
    let value: Value = serde_json::from_slice(&fs::read(&v1_config).unwrap()).unwrap();
    assert_eq!(
        value["enabledMods"],
        json!([{"path": archive.to_string_lossy()}])
    );
    assert_eq!(value["enabledUGC"], json!([{"path": "D:/ugc"}]));
    assert_eq!(value["disabledDLC"], json!([{"paradoxAppId": "pops-1"}]));
    assert_eq!(value["custom"]["x"], json!(1));
    let keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        vec!["enabledUGC", "disabledDLC", "enabledMods", "custom"]
    );

    let game_v11 = fixture_game(
        &temp.path().join("v11"),
        "victoria3",
        "1.1",
        Path::new("unused.exe"),
    );
    let v11_config = loadfile::load_file_path(&game_v11);
    write(
        &v11_config,
        br#"{"enabledUGC":[],"disabledDLC":[],"enabledMods":[]}"#,
    );
    let report = loadfile::apply_playset_with_report(
        &game_v11,
        &playset,
        &[mod_dir.clone(), mod_zip.clone()],
    )
    .unwrap();
    assert!(report.skipped_mods.is_empty());
    let value: Value = serde_json::from_slice(&fs::read(&v11_config).unwrap()).unwrap();
    // The playset lists the archive at position 0 and the directory at 1.
    // enabledMods must keep that exact position order; directories are not
    // hoisted ahead of archives.
    assert_eq!(
        value["enabledMods"],
        json!([
            {"path": archive.to_string_lossy()},
            {"path": dir_mod.to_string_lossy()}
        ])
    );
}

#[test]
fn loadfile_toggle_dlc_invalid_json_conflict_and_v1_ids() {
    let temp = TempDir::new("loadfile-dlc");
    let game = fixture_game(temp.path(), "hoi4", "0", Path::new("unused.exe"));
    let path = loadfile::load_file_path(&game);
    let first = loadfile::toggle_dlc(&game, "dlc/a.dlc", true).unwrap();
    assert_eq!(
        first.revision.as_deref(),
        Some(loadfile::file_revision(&path).unwrap().as_str())
    );
    let value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        value,
        json!({"disabled_dlcs":["dlc/a.dlc"],"enabled_mods":[]})
    );
    let repeated = loadfile::toggle_dlc(&game, "dlc/a.dlc", true).unwrap();
    assert_eq!(repeated.revision, first.revision);
    loadfile::toggle_dlc(&game, "dlc/a.dlc", false).unwrap();
    assert!(loadfile::read_disabled_dlcs(&game).unwrap().is_empty());

    let v3 = fixture_game(
        &temp.path().join("v3"),
        "victoria3",
        "1.1",
        Path::new("unused.exe"),
    );
    loadfile::toggle_dlc(&v3, "pops-99", true).unwrap();
    assert_eq!(loadfile::read_disabled_dlcs(&v3).unwrap(), vec!["pops-99"]);
    let preview = loadfile::toggle_dlc(&v3, "pops-99", false).unwrap();
    assert!(preview.content.contains("\"disabledDLC\":[]"));

    let broken = temp.path().join("broken.json");
    write(&broken, b"{ not json");
    let error = loadfile::read_load_file(&broken).unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidData);
    let conflict =
        loadfile::write_load_content(&path, LoadFileKind::DlcLoadV0, json!({}), Some("bogus"))
            .unwrap_err();
    assert_eq!(conflict.kind, ErrorKind::Conflict);
}

#[test]
fn scan_mods_merges_descriptors_metadata_and_reads_active_enabled_state() {
    let temp = TempDir::new("scan");
    let game = fixture_game(temp.path(), "hoi4", "0", Path::new("unused.exe"));
    let alpha_dir = game.mod_path.join("alpha_dir");
    let local_dir = game.mod_path.join("local_dir");
    write(alpha_dir.join("thumbnail.png"), b"png");
    write(alpha_dir.join("common/a.txt"), b"alpha");
    write(local_dir.join("common/l.txt"), b"local");
    write(
        game.mod_path.join("alpha.mod"),
        format!(
            "# comment with name=\"wrong\"\nname = \"Alpha Mod\"\nversion=\"2.0\"\nsupported_version=\"1.20.*\"\nremote_file_id=\"123456\"\npath=\"{}\"\npicture=\"thumbnail.png\"\ntags={{ \"Gameplay\" \"Graphics\" }}\n",
            alpha_dir.to_string_lossy().replace('\\', "/")
        ),
    );
    write(
        game.mod_path.join("local.mod"),
        format!(
            "name=\"Local Mod\"\nversion=\"0.5\"\npath=\"{}\"\n",
            local_dir.to_string_lossy().replace('\\', "/")
        ),
    );
    write(game.mod_path.join("bad.mod"), "name=\"Unterminated\n");
    let meta_dir = game.mod_path.join("meta_dir");
    write(
        meta_dir.join(".metadata/metadata.json"),
        serde_json::to_vec(&json!({
            "name": "Metadata Mod",
            "version": "3.1",
            "supported_game_version": "1.20.*",
            "short_description": "from metadata",
            "tags": ["Utilities"],
            "picture": "thumbnail.png"
        }))
        .unwrap(),
    );
    write(meta_dir.join(".metadata/thumbnail.png"), b"png");
    write(
        game.user_data_dir.join("dlc_load.json"),
        br#"{"enabled_mods":["alpha.mod"]}"#,
    );

    let rows = mods::scan_mods(&game, &[]).unwrap();
    assert_eq!(rows.len(), 4);
    assert!(rows
        .iter()
        .any(|row| row.name == "Alpha Mod" && row.enabled));
    let alpha = rows.iter().find(|row| row.name == "Alpha Mod").unwrap();
    assert_eq!(alpha.id, "mod/alpha.mod");
    assert_eq!(alpha.version, "2.0");
    assert_eq!(alpha.supported_version, "1.20.*");
    assert_eq!(alpha.tags, vec!["Gameplay", "Graphics"]);
    assert_eq!(alpha.workshop_id.as_deref(), Some("123456"));
    assert_eq!(alpha.source, ModSource::Workshop);
    assert!(alpha.path.as_ref().unwrap().is_dir());
    assert!(alpha.thumbnail_path.as_ref().unwrap().is_file());
    assert!(alpha.size_bytes > 0);
    let bad = rows.iter().find(|row| row.title_is("bad.mod")).unwrap();
    assert!(bad.warning.is_some());
    let meta = rows.iter().find(|row| row.name == "Metadata Mod").unwrap();
    assert_eq!(meta.version, "3.1");
    assert_eq!(meta.description, "from metadata");
    assert!(meta.path.as_ref().unwrap().is_dir());
    assert_eq!(rows.iter().filter(|row| row.enabled).count(), 1);
}

trait RowTitleExt {
    fn title_is(&self, wanted: &str) -> bool;
}

impl RowTitleExt for ModEntry {
    fn title_is(&self, wanted: &str) -> bool {
        self.id == format!("mod/{wanted}") || self.name == wanted
    }
}

#[test]
fn extra_workshop_metadata_merges_and_marks_unregistered() {
    let temp = TempDir::new("workshop-meta");
    let game = fixture_game(temp.path(), "ck3", "0", Path::new("unused.exe"));
    let workshop = temp
        .path()
        .join("steamapps/workshop/content/1158310/555001");
    write(
        workshop.join(".metadata/metadata.json"),
        serde_json::to_vec(&json!({
            "name": "Workshop Only",
            "id": "555001",
            "version": "9",
            "supported_game_version": "1.20.*"
        }))
        .unwrap(),
    );
    let rows = mods::scan_mods(&game, &[workshop]).unwrap();
    let row = rows.iter().find(|row| row.name == "Workshop Only").unwrap();
    assert_eq!(row.id, "mod/ugc_555001.mod");
    assert_eq!(row.source, ModSource::Workshop);
    assert!(row.unregistered);
    assert_eq!(row.workshop_id.as_deref(), Some("555001"));
}

#[test]
fn auto_sort_orders_footprints_dependencies_and_handles_cycles() {
    let holder = TempDir::new("sort-game");
    let root = holder.path().join("sort-holder");
    fs::create_dir_all(&root).unwrap();
    let game = fixture_game(&root, "hoi4", "0", Path::new("unused.exe"));
    let vanilla = game.install_root.join("game");
    for index in 0..15 {
        write(vanilla.join(format!("common/base_{index}.txt")), b"vanilla");
    }
    for index in 0..5 {
        write(vanilla.join(format!("gfx/base_{index}.dds")), b"vanilla");
    }

    let base_dir = game.mod_path.join("base");
    for index in 0..12 {
        write(
            base_dir.join(format!("common/base_{index}.txt")),
            b"override",
        );
    }
    let addon_dir = game.mod_path.join("addon");
    write(addon_dir.join("common/new_addon.txt"), b"added");
    let patch_dir = game.mod_path.join("patch");
    write(patch_dir.join("common/patched.txt"), b"added");
    let loc_dir = game.mod_path.join("translation");
    for index in 0..6 {
        write(loc_dir.join(format!("localisation/l_{index}.yml")), b"loc");
    }
    write(
        game.mod_path.join("base.mod"),
        format!(
            "name=\"Base Mod\"\npath=\"{}\"\n",
            base_dir.to_string_lossy()
        ),
    );
    write(
        game.mod_path.join("addon.mod"),
        format!(
            "name=\"Addon\"\ndependencies={{ \"Base Mod\" }}\npath=\"{}\"\n",
            addon_dir.to_string_lossy()
        ),
    );
    write(
        game.mod_path.join("patch.mod"),
        format!(
            "name=\"Compatibility Patch\"\npath=\"{}\"\n",
            patch_dir.to_string_lossy()
        ),
    );
    write(
        game.mod_path.join("translation.mod"),
        format!(
            "name=\"Translation Pack\"\npath=\"{}\"\n",
            loc_dir.to_string_lossy()
        ),
    );
    let mut rows = mods::scan_mods(&game, &[]).unwrap();
    rows.iter_mut().for_each(|row| row.enabled = true);
    let sorted = mods::compute_auto_sort_for_game(Some(&game), &rows, AutoSortMode::Footprint);
    let ids: Vec<&str> = sorted.iter().map(|row| row.id.as_str()).collect();
    let base_pos = ids.iter().position(|id| *id == "mod/base.mod").unwrap();
    let addon_pos = ids.iter().position(|id| *id == "mod/addon.mod").unwrap();
    let patch_pos = ids.iter().position(|id| *id == "mod/patch.mod").unwrap();
    let loc_pos = ids
        .iter()
        .position(|id| *id == "mod/translation.mod")
        .unwrap();
    assert!(
        base_pos < addon_pos,
        "declared dependency must load first: {ids:?}"
    );
    assert!(
        addon_pos < patch_pos,
        "patch tier should come after small addon: {ids:?}"
    );
    assert!(patch_pos < loc_pos, "localization must load last: {ids:?}");

    let reverse = mods::compute_auto_sort_for_game(None, &rows, AutoSortMode::Alphabetical);
    let names: Vec<&str> = reverse.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "Addon",
            "Base Mod",
            "Compatibility Patch",
            "Translation Pack"
        ]
    );
}

#[test]
fn path_repair_updates_descriptor_without_moving_content() {
    let temp = TempDir::new("repair");
    let game = fixture_game(temp.path(), "hoi4", "0", Path::new("unused.exe"));
    let moved_dir = game.mod_path.join("moved_mod");
    write(moved_dir.join("descriptor.mod"), b"name=\"Moved\"\n");
    write(moved_dir.join("common/x.txt"), b"data");
    let old = game.user_data_dir.join("old-drive").join("moved_mod");
    write(
        game.mod_path.join("moved.mod"),
        format!(
            "# keep this comment\nname = \"Moved Mod\"\nversion=\"1\"\npath = \"{}\"\n",
            old.to_string_lossy().replace('\\', "/")
        ),
    );
    let mut rows = mods::scan_mods(&game, &[]).unwrap();
    let entry = rows.iter().find(|row| row.id == "mod/moved.mod").unwrap();
    assert!(entry.warning.is_some());
    let repairs = mods::repair::repair_mod_paths(&game, &rows);
    assert_eq!(repairs.len(), 1);
    assert_eq!(repairs[0].new_path, moved_dir);
    assert!(!old.exists());
    assert_eq!(
        mods::repair::apply_path_repairs(&game, &mut rows, &repairs).unwrap(),
        1
    );
    assert!(moved_dir.exists());
    assert!(!old.exists());
    let descriptor = fs::read_to_string(game.mod_path.join("moved.mod")).unwrap();
    assert!(descriptor.contains(&moved_dir.to_string_lossy().replace('\\', "/")));
    assert!(descriptor.contains("# keep this comment"));
    assert!(rows
        .iter()
        .find(|row| row.id == "mod/moved.mod")
        .unwrap()
        .warning
        .is_none());
}

#[test]
fn playset_service_crud_duplicate_reorder_and_reopen() {
    let temp = TempDir::new("playsets");
    let service = PlaySetService::new(temp.path().join("data"));
    let first = service.create("hoi4", "Main").unwrap();
    assert!(!first.active);
    assert_eq!(
        service.create("hoi4", "main").unwrap_err().kind,
        ErrorKind::Conflict
    );
    let renamed = service.rename(&first.id, "Primary").unwrap();
    assert_eq!(renamed.name, "Primary");
    let with_mods = service
        .add_mods(
            &first.id,
            &["mod/a.mod".into(), "mod/b.mod".into(), "mod/c.mod".into()],
        )
        .unwrap();
    assert_eq!(with_mods.mods.len(), 3);
    let toggled = service
        .set_mod_enabled(&first.id, "mod/b.mod", false)
        .unwrap();
    assert!(!toggled.mods[1].enabled);
    let reordered = service
        .reorder(
            &first.id,
            &["mod/c.mod".into(), "mod/a.mod".into(), "mod/b.mod".into()],
        )
        .unwrap();
    assert_eq!(reordered.mods[0].mod_id, "mod/c.mod");
    assert_eq!(reordered.mods[0].position, 0);
    let moved = service.move_mod(&first.id, "mod/c.mod", 2).unwrap();
    assert_eq!(moved.mods.last().unwrap().mod_id, "mod/c.mod");
    let copy = service.duplicate(&first.id).unwrap();
    assert_ne!(copy.id, first.id);
    assert!(!copy.active);
    assert!(copy.name.contains("Primary"));
    assert_eq!(copy.mods.len(), 3);

    let reopened = PlaySetService::new(temp.path().join("data"));
    let list = reopened.list_for_game("hoi4").unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].mods.len(), 3);
    assert!(temp.path().join("data/playsets.json").is_file());
    let deleted = reopened.delete(&first.id).unwrap();
    assert_eq!(deleted.id, first.id);
    assert_eq!(reopened.list_for_game("hoi4").unwrap().len(), 1);
    let active = reopened.delete(&copy.id).unwrap();
    assert!(active.name.contains("Primary"));
    assert!(reopened.list_for_game("hoi4").unwrap().is_empty());
}

#[test]
fn playset_activation_writes_loadfile_and_syncs_dlc_state() {
    let temp = TempDir::new("activate");
    let game = fixture_game(temp.path(), "hoi4", "0", Path::new("unused.exe"));
    let a_dir = game.mod_path.join("a_dir");
    let b_dir = game.mod_path.join("b_dir");
    write(a_dir.join("common/a.txt"), b"a");
    write(b_dir.join("common/b.txt"), b"b");
    write(
        game.mod_path.join("a.mod"),
        format!("name=\"A\"\npath=\"{}\"\n", a_dir.to_string_lossy()),
    );
    write(
        game.mod_path.join("b.mod"),
        format!("name=\"B\"\npath=\"{}\"\n", b_dir.to_string_lossy()),
    );
    let rows = mods::scan_mods(&game, &[]).unwrap();
    let service = PlaySetService::new(temp.path().join("data"));
    let first = service.create("hoi4", "First").unwrap();
    service.add_mod(&first.id, "mod/a.mod").unwrap();
    service
        .set_dlc_disabled(&first.id, &["dlc/x.dlc".into()])
        .unwrap();
    let activated = service.activate(&first.id, &game, &rows).unwrap();
    assert!(activated.active);
    let path = loadfile::load_file_path(&game);
    let config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(config["enabled_mods"], json!(["mod/a.mod"]));
    assert_eq!(config["disabled_dlcs"], json!(["dlc/x.dlc"]));

    let second = service.create("hoi4", "Second").unwrap();
    service.add_mod(&second.id, "mod/b.mod").unwrap();
    service.activate(&second.id, &game, &rows).unwrap();
    let list = service.list_for_game("hoi4").unwrap();
    assert_eq!(list.iter().filter(|playset| playset.active).count(), 1);
    assert!(
        list.iter()
            .find(|playset| playset.id == second.id)
            .unwrap()
            .active
    );
    assert!(
        !list
            .iter()
            .find(|playset| playset.id == first.id)
            .unwrap()
            .active
    );
    let config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(config["enabled_mods"], json!(["mod/b.mod"]));

    service
        .set_dlc_disabled(&second.id, &["dlc/y.dlc".into()])
        .unwrap();
    let preview = service.sync_active(&game, &rows).unwrap();
    assert!(preview.content.contains("dlc/y.dlc"));
}

#[test]
fn playset_export_import_roundtrip_and_merge() {
    let temp = TempDir::new("share");
    let mut workshop = fixture_mod("mod/ugc_123.mod", "Workshop Mod", Some(temp.path()), None);
    workshop.source = ModSource::Workshop;
    workshop.workshop_id = Some("123".into());
    let local = fixture_mod("local:hoi4:local", "Local Mod", Some(temp.path()), None);
    let service = PlaySetService::new(temp.path().join("data"));
    let playset = service.create("hoi4", "Share Me").unwrap();
    service
        .add_mods(&playset.id, &[workshop.id.clone(), local.id.clone()])
        .unwrap();
    let destination = temp.path().join("share.json");
    let export = service
        .export(
            &playset.id,
            &destination,
            &[workshop.clone(), local.clone()],
        )
        .unwrap();
    assert_eq!(export.exported_mods, 1);
    let exported: Value = serde_json::from_slice(&fs::read(&destination).unwrap()).unwrap();
    assert_eq!(exported["game"], "hoi4");
    assert_eq!(exported["name"], "Share Me");
    assert_eq!(exported["mods"][0]["steamId"], "123");
    assert_eq!(exported["mods"].as_array().unwrap().len(), 1);

    let imported = service
        .import(&destination, &[workshop.clone(), local.clone()], None)
        .unwrap();
    assert!(!imported.merged);
    assert_eq!(imported.play_set_name, "Share Me (2)");
    assert_eq!(imported.imported_mods, 1);
    let imported_set = service.get(&imported.play_set_id).unwrap();
    assert_eq!(imported_set.mods[0].mod_id, "mod/ugc_123.mod");

    let merged = service
        .import(
            &destination,
            &[workshop.clone(), local.clone()],
            Some(&imported.play_set_id),
        )
        .unwrap();
    assert!(merged.merged);
    assert_eq!(merged.added_mods, 0);

    let missing = service
        .import(&destination, &[local.clone()], None)
        .unwrap();
    assert_eq!(missing.imported_mods, 0);
    assert_eq!(missing.missing.len(), 1);
}

#[test]
fn playset_snapshot_revision_detects_external_conflict() {
    let temp = TempDir::new("conflict");
    let root = temp.path().join("data");
    let first = PlaySetService::new(&root);
    let second = PlaySetService::new(&root);
    first.create("hoi4", "One").unwrap();
    let snapshot = first.snapshot().unwrap();
    assert!(snapshot.revision.is_some());
    second.create("hoi4", "Two").unwrap();
    let error = first.commit_snapshot(&snapshot).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Conflict);
    assert_eq!(first.list().unwrap().len(), 2);
    let fresh = first.snapshot().unwrap();
    first.commit_snapshot(&fresh).unwrap();
}

#[test]
fn launch_plan_validates_and_spawns_harmless_helper_detached() {
    let temp = TempDir::new("launch");
    let cmd = PathBuf::from(
        std::env::var("COMSPEC").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into()),
    );
    if !cmd.is_file() {
        return;
    }
    let game = fixture_game(temp.path(), "hoi4", "0", &cmd);
    let extra = vec![
        "/C".to_string(),
        "ping".to_string(),
        "-n".to_string(),
        "1".to_string(),
        "127.0.0.1".to_string(),
    ];
    let plan = launch::build_plan(&game, &extra, false).unwrap();
    assert_eq!(plan.executable, cmd);
    assert_eq!(plan.args, extra);
    assert_eq!(plan.working_dir, cmd.parent().unwrap());
    assert!(plan
        .preflight
        .iter()
        .any(|line| line.starts_with("executable=")));

    let bad = launch::build_plan(&game, &["bad\0arg".into()], false).unwrap_err();
    assert_eq!(bad.kind, ErrorKind::InvalidData);
    let missing = fixture_game(temp.path(), "hoi4", "0", &temp.path().join("missing.exe"));
    assert_eq!(
        launch::build_plan(&missing, &[], false).unwrap_err().kind,
        ErrorKind::NotFound
    );

    #[cfg(windows)]
    {
        let outcome = launch::launch(&plan).unwrap();
        assert!(outcome.pid > 0);
        assert_eq!(outcome.executable, cmd);
        assert_eq!(outcome.args, extra);
        assert!(!outcome.started_at.is_empty());
    }

    let service = PlaySetService::new(temp.path().join("data"));
    let playset = service.create("hoi4", "Launch").unwrap();
    let a_dir = game.mod_path.join("a_dir");
    write(a_dir.join("common/a.txt"), b"a");
    write(
        game.mod_path.join("a.mod"),
        format!("name=\"A\"\npath=\"{}\"\n", a_dir.to_string_lossy()),
    );
    let rows = mods::scan_mods(&game, &[]).unwrap();
    service.add_mod(&playset.id, "mod/a.mod").unwrap();
    service.activate(&playset.id, &game, &rows).unwrap();
    let aligned = launch::prepare_plan_aligned(&game, &service, &rows, &extra, false).unwrap();
    assert!(aligned
        .preflight
        .iter()
        .any(|line| line.contains("active_playset=aligned")));
    assert!(loadfile::load_file_path(&game).is_file());
}

#[test]
fn sync_active_reports_missing_mods_and_preserves_other_load_file_keys() {
    let temp = TempDir::new("playset-sync-missing");
    let game = fixture_game(temp.path(), "hoi4", "0", &temp.path().join("game.exe"));
    let path = loadfile::load_file_path(&game);
    write(&path, r#"{"enabled_mods":["mod/ugc_old.mod"],"disabled_dlcs":[],"unrelated":"keep"}"#);

    let service = PlaySetService::new(temp.path());
    let set = service.create("hoi4", "Sync Set").unwrap();
    let set = service
        .add_mods(&set.id, &["mod/present.mod".to_string(), "mod/absent.mod".to_string()])
        .unwrap();
    service.activate(&set.id, &game, &[]).unwrap();
    let present = fixture_mod("mod/present.mod", "Present", Some(&temp.path().join("mod/present")), None);
    let preview = service.sync_active(&game, &[present]).unwrap();

    let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw["enabled_mods"], serde_json::json!(["mod/present.mod"]));
    assert_eq!(raw["unrelated"], serde_json::json!("keep"));
    assert_eq!(preview.path, path);
}

#[test]
fn import_reports_missing_mods_in_share_file_order() {
    let temp = TempDir::new("playset-import-missing-order");
    let service = PlaySetService::new(temp.path());
    let source = temp.path().join("shared.json");
    write(&source, r#"{"game":"hoi4","name":"Shared","mods":[{"displayName":"One","enabled":true,"position":0,"steamId":"111"},{"displayName":"Two","enabled":true,"position":1,"steamId":"222"},{"displayName":"Three","enabled":false,"position":2,"steamId":"333"}]}"#);

    let result = service.import(&source, &[], None).unwrap();
    assert_eq!(result.missing.len(), 3);
    assert_eq!(result.missing[0].display_name, "One");
    assert_eq!(result.missing[0].steam_id.as_deref(), Some("111"));
    assert_eq!(result.missing[2].display_name, "Three");
    assert_eq!(result.missing[2].steam_id.as_deref(), Some("333"));
}

#[test]
fn launch_session_spawn_failure_restores_previous_load_file() {
    let temp = TempDir::new("launch-spawn-failure");
    let invalid_exe = temp.path().join("not-an-executable.exe");
    write(&invalid_exe, b"this is not a valid executable");
    let game = fixture_game(temp.path(), "hoi4", "0", &invalid_exe);
    let config = loadfile::load_file_path(&game);
    let data_root = temp.path().join("app-data");
    let store = Store::open(&data_root).unwrap();
    let service = PlaySetService::from_store(data_root.clone(), store.clone());
    let repo = store.repos().documents;
    let playset = service.create("hoi4", "Spawn Failure").unwrap();
    service.add_mod(&playset.id, "mod/absent.mod").unwrap();
    service.activate(&playset.id, &game, &[]).unwrap();
    // A previous launch left content that differs from what this playset will
    // write: the pre-launch bytes are the rollback baseline.
    let original = r#"{"enabled_mods":["mod/keep.mod"],"disabled_dlcs":["dlc/x"],"sentinel":7}"#;
    write(&config, original);

    let plan = launch::build_plan(&game, &[], false).unwrap();
    assert_eq!(plan.executable, invalid_exe);
    let error = launch::launch_with_session(
        &game,
        &service,
        &[],
        &[],
        false,
        &data_root,
        &repo,
        ApplyMode::Persistent,
    )
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Io);
    // Even under Persistent the failed spawn must restore the bytes that
    // were on disk before this launch wrote its own alignment.
    assert_eq!(fs::read(&config).unwrap(), original.as_bytes());
    assert!(session::pending(&repo, "hoi4").unwrap().is_none());
}

#[test]
fn restart_recovers_prepared_launch_session_once() {
    let temp = TempDir::new("launch-restart-prepared");
    let game = fixture_game(temp.path(), "hoi4", "0", Path::new("unused.exe"));
    let config = loadfile::load_file_path(&game);
    let data_root = temp.path().join("app-data");
    let store = Store::open(&data_root).unwrap();
    let service = PlaySetService::from_store(data_root.clone(), store.clone());
    let repo = store.repos().documents;
    let playset = service.create("hoi4", "Prepared").unwrap();
    service.add_mod(&playset.id, "mod/absent.mod").unwrap();
    service.activate(&playset.id, &game, &[]).unwrap();
    // Different enabled mods so the upcoming alignment really changes bytes.
    let original = br#"{"enabled_mods":["mod/old.mod"],"disabled_dlcs":[],"sentinel":"keep"}"#;
    write(&config, original);
    // Simulate a crash right after alignment: a Prepared session exists but
    // no process was ever recorded.
    let prepared_pending =
        session::prepare_at(config.clone(), "hoi4", &data_root, ApplyMode::Manual).unwrap();
    let preview = service.sync_active(&game, &[]).unwrap();
    let expected = preview.revision.clone().unwrap();
    let prepared = session::confirm(&repo, prepared_pending, &expected).unwrap();
    assert_eq!(prepared.state, SessionState::Prepared);

    // "Restart": reopen the same data root and recover with a dead process.
    let reopened_store = Store::open(&data_root).unwrap();
    let reopened_repo = reopened_store.repos().documents;
    let stored = session::pending(&reopened_repo, "hoi4").unwrap().unwrap();
    assert_eq!(stored.state, SessionState::Prepared);
    let outcomes = session::recover_all(&reopened_repo, |_| false).unwrap();
    assert_eq!(outcomes, vec![("hoi4".to_string(), SessionOutcome::Restored)]);
    assert_eq!(fs::read(&config).unwrap(), original.as_slice());
    assert!(session::pending(&reopened_repo, "hoi4").unwrap().is_none());
    // A second restart does not restore again.
    assert!(session::recover_all(&reopened_repo, |_| false).unwrap().is_empty());
}

#[cfg(windows)]
#[test]
fn align_and_launch_records_session_and_keeps_aligned_config_after_exit() {
    let temp = TempDir::new("launch-entry-session");
    let cmd = PathBuf::from(
        std::env::var("COMSPEC").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into()),
    );
    if !cmd.is_file() {
        return;
    }
    let game = fixture_game(temp.path(), "hoi4", "0", &cmd);
    let config = loadfile::load_file_path(&game);
    let mod_dir = game.mod_path.join("a_dir");
    write(mod_dir.join("common/a.txt"), b"a");
    write(
        game.mod_path.join("a.mod"),
        format!("name=\"A\"\npath=\"{}\"\n", mod_dir.to_string_lossy()),
    );
    let rows = mods::scan_mods(&game, &[]).unwrap();
    let data_root = temp.path().join("app-data");
    let store = Store::open(&data_root).unwrap();
    let service = PlaySetService::from_store(data_root.clone(), store.clone());
    let repo = store.repos().documents;
    let playset = service.create("hoi4", "Entry Session").unwrap();
    service.add_mod(&playset.id, "mod/a.mod").unwrap();
    service.activate(&playset.id, &game, &rows).unwrap();
    // Drift the load file away from the active playset before launching.
    let pre_launch = r#"{"enabled_mods":[],"disabled_dlcs":[]}"#;
    write(&config, pre_launch);

    // The executable itself is cmd; these arguments run the harmless ping helper.
    let extra = vec![
        "/C".to_string(),
        "ping".to_string(),
        "-n".to_string(),
        "1".to_string(),
        "127.0.0.1".to_string(),
    ];
    let outcome = launch::align_and_launch(&game, &service, &rows, &extra, false).unwrap();
    assert!(outcome.pid > 0);
    let stored = session::pending(&repo, "hoi4").unwrap().unwrap();
    assert_eq!(stored.state, SessionState::Running);
    assert_eq!(stored.pid, Some(outcome.pid));
    let raw: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    assert_eq!(raw["enabled_mods"], json!(["mod/a.mod"]));
    // After the game exits the previous load configuration is restored.
    let outcomes = session::recover_all(&repo, |_| false).unwrap();
    assert_eq!(outcomes, vec![("hoi4".to_string(), SessionOutcome::Restored)]);
    assert!(session::pending(&repo, "hoi4").unwrap().is_none());
    assert_eq!(fs::read(&config).unwrap(), pre_launch.as_bytes());
}

#[cfg(windows)]
#[test]
fn external_rewrite_after_exit_is_not_overwritten_by_launch_session() {
    let temp = TempDir::new("launch-external-rewrite");
    let cmd = PathBuf::from(
        std::env::var("COMSPEC").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into()),
    );
    if !cmd.is_file() {
        return;
    }
    let game = fixture_game(temp.path(), "hoi4", "0", &cmd);
    let config = loadfile::load_file_path(&game);
    let data_root = temp.path().join("app-data");
    let store = Store::open(&data_root).unwrap();
    let service = PlaySetService::from_store(data_root.clone(), store.clone());
    let repo = store.repos().documents;
    let playset = service.create("hoi4", "Rewrite").unwrap();
    service.add_mod(&playset.id, "mod/absent.mod").unwrap();
    service.activate(&playset.id, &game, &[]).unwrap();
    write(&config, r#"{"enabled_mods":[],"disabled_dlcs":[]}"#);
    let extra = vec![
        "/C".to_string(),
        "ping".to_string(),
        "-n".to_string(),
        "1".to_string(),
        "127.0.0.1".to_string(),
    ];
    let (_plan, outcome, stored) = launch::launch_with_session(
        &game,
        &service,
        &[],
        &extra,
        false,
        &data_root,
        &repo,
        ApplyMode::Manual,
    )
    .unwrap();
    assert!(outcome.pid > 0);
    assert!(stored.is_some());
    // The game exited; another launcher rewrote the load file meanwhile.
    let external = br#"{"enabled_mods":["mod/official.mod"],"official":true}"#;
    write(&config, external);
    let outcomes = session::recover_all(&repo, |_| false).unwrap();
    assert!(matches!(
        outcomes.as_slice(),
        [(gid, SessionOutcome::Conflict { .. })] if gid == "hoi4"
    ));
    assert_eq!(fs::read(&config).unwrap(), external.as_slice());
}

#[cfg(windows)]
#[test]
fn checked_launch_reviews_missing_without_writing_and_preserves_playset() {
    use launch::checked::{run, ResultState};
    let temp = TempDir::new("checked-launch");
    let exe = PathBuf::from(std::env::var_os("COMSPEC").unwrap());
    let game = fixture_game(temp.path(), "ck3", "0", &exe);
    let root = temp.path().join("data");
    let store = Store::open(&root).unwrap();
    let service = PlaySetService::from_store(root, store.clone());
    let set = service.create("ck3", "1.21").unwrap();
    for id in ["z", "missing", "a"] {
        service.add_mod(&set.id, &format!("mod/{id}.mod")).unwrap();
        if id != "missing" {
            write(game.mod_path.join(format!("{id}.mod")), format!("name=\"{id}\"\npath=\"mod/{id}\"\n"));
            write(game.mod_path.join(id).join("common/test.txt"), b"fixture");
        }
    }
    service.activate(&set.id, &game, &[]).unwrap();
    let original = service.get_active_for_game("ck3").unwrap().unwrap();
    let config = loadfile::load_file_path(&game);
    let before = r#"{"enabled_mods":["mod/old.mod"],"disabled_dlcs":[],"custom":1}"#;
    write(&config, before);
    let args = vec!["/C".into(), "exit".into(), "0".into()];
    let repo = store.repos().documents;
    let last = br#"{"enabled_mods":["mod/previous.mod"],"disabled_dlcs":[]}"#;
    session::begin(&game, service.data_root(), &repo, last, ApplyMode::Manual).unwrap();
    let ResultState::Review(review) = run(&game, &service, &args, false, None).unwrap() else {
        panic!("missing mod must require explicit consent")
    };
    assert_eq!(review.available, ["mod/z.mod", "mod/a.mod"]);
    assert_eq!(review.missing.len(), 1);
    assert_eq!(fs::read(&config).unwrap(), last);
    assert!(session::pending(&repo, "ck3").unwrap().unwrap().pid.is_none());
    let ResultState::Started(outcome, summary) = run(&game, &service, &args, true, Some(&review)).unwrap() else {
        panic!("confirmed subset did not start")
    };
    assert!(outcome.args.contains(&launch::CONTINUE_LAST_SAVE_ARG.to_string()));
    assert_eq!(summary, Some(("1.21".into(), 2)));
    let actual = loadfile::read_load_file(&config).unwrap();
    assert_eq!(actual.enabled_mods, review.available);
    assert_eq!(actual.raw["custom"], 1);
    assert_eq!(service.get_active_for_game("ck3").unwrap(), Some(original));
    let repo = store.repos().documents;
    let current = session::pending(&repo, "ck3").unwrap().unwrap();
    session::complete(&repo, current, |_| false).unwrap();
    assert_eq!(fs::read_to_string(&config).unwrap(), before);
    service.set_all_enabled(&set.id, false).unwrap();
    assert!(matches!(run(&game, &service, &args, false, None).unwrap(),
        ResultState::Started(_, Some((_, 0)))));
    assert!(loadfile::read_load_file(&config).unwrap().enabled_mods.is_empty());
}

#[cfg(windows)]
#[test]
fn checked_launch_rescans_victoria_and_restores_on_spawn_failure() {
    use launch::checked::{run, ResultState};
    let temp = TempDir::new("checked-victoria");
    let exe = PathBuf::from(std::env::var_os("COMSPEC").unwrap());
    let mut game = fixture_game(temp.path(), "victoria3", "1.1", &exe);
    let root = temp.path().join("data");
    let store = Store::open(&root).unwrap();
    let service = PlaySetService::from_store(root, store);
    let set = service.create(&game.id, "v3").unwrap();
    write(game.mod_path.join("a.mod"), "name=\"A\"\npath=\"mod/a\"\n");
    write(game.mod_path.join("a/common/test.txt"), "fixture");
    service.add_mod(&set.id, "mod/a.mod").unwrap();
    service.activate(&set.id, &game, &[]).unwrap();
    let file = loadfile::load_file_path(&game);
    let before = fs::read(&file).unwrap();
    game.exe_path = temp.path().join("bad.exe");
    write(&game.exe_path, b"invalid executable");
    assert!(run(&game, &service, &[], false, None).is_err());
    assert_eq!(fs::read(&file).unwrap(), before);
    game.exe_path = exe;
    let args = vec!["/C".into(), "exit".into(), "0".into()];
    assert!(matches!(run(&game, &service, &args, false, None).unwrap(),
        ResultState::Started(_, Some((_, 1)))));
    let loaded = loadfile::read_load_file(&file).unwrap();
    assert_eq!(loaded.enabled_mods, [game.mod_path.join("a").to_string_lossy()]);
}

#[test]
fn supported_games_switch_and_reopen_without_cross_game_writes() {
    for (id, version) in [
        ("ck3", "0"),
        ("hoi4", "0"),
        ("eu4", "0"),
        ("stellaris", "0"),
        ("imperator_rome", "0"),
        ("victoria3", "1.1"),
        ("millenia", "1"),
        ("aow4", "1.1"),
        ("eu5", "2"),
        ("cities_skylines_2", "1"),
    ] {
        let temp = TempDir::new(id);
        let game = fixture_game(temp.path(), id, version, Path::new("unused.exe"));
        let data = temp.path().join("data");
        let service = PlaySetService::new(&data);
        let path = loadfile::load_file_path(&game);
        let a = service.create(id, "A").unwrap();
        let b = service.create(id, "B").unwrap();
        let archive = temp.path().join("test.zip");
        write(&archive, b"PK");
        let mut entry = fixture_mod("mod/a.mod", "A", None, Some(&archive));
        entry.game_id = id.into();
        entry.workshop_id = Some("123".into());
        let rows = [entry];
        service.add_mod(&a.id, "mod/a.mod").unwrap();
        if id == "eu5" {
            write(&path, br#"{"playsets":[{"name":"A","isActive":true,"custom":17},{"name":"B","id":"official","isActive":false}]}"#);
        }
        service.activate(&a.id, &game, &rows).unwrap();
        service.rename(&a.id, "Renamed").unwrap();
        service.activate(&b.id, &game, &rows).unwrap();
        let before = fs::read(&path).unwrap();
        let mut foreign = a.clone();
        foreign.game_id = "other".into();
        assert!(loadfile::apply_playset_verified(&game, &foreign, &rows).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        let reopened = PlaySetService::new(&data);
        assert_eq!(reopened.get_active_for_game(id).unwrap().unwrap().id, b.id);
        reopened.activate(&a.id, &game, &rows).unwrap();
        let raw = loadfile::read_load_file(&path).unwrap().raw;
        match id {
            "eu5" => {
                let sets = raw["playsets"].as_array().unwrap();
                assert_eq!(sets.len(), 3);
                assert_eq!(sets.iter().filter(|s| s["isActive"] == true).count(), 1);
                assert_eq!(sets[0]["id"], a.id);
                assert_eq!(sets[0]["custom"], 17);
                assert_eq!(sets[0]["name"], "Renamed");
                assert_eq!(sets[0]["orderedListMods"][0]["isEnabled"], true);
                assert_eq!(sets[1]["id"], "official");
            }
            "cities_skylines_2" => {
                assert_eq!(raw["activePlaysetId"], a.id);
                assert_eq!(raw["playsets"][0]["mods"][0]["sourceId"], "123");
            }
            _ if version == "0" => assert_eq!(raw["enabled_mods"], json!(["mod/a.mod"])),
            _ => assert_eq!(
                raw["enabledMods"][0]["path"],
                archive.to_string_lossy().as_ref()
            ),
        }
    }
}

#[test]
fn broken_active_config_blocks_launch_before_spawning() {
    let temp = TempDir::new("invalid-active");
    let exe = temp.path().join("invalid.exe");
    write(&exe, b"not an executable");
    let game = fixture_game(temp.path(), "eu5", "2", &exe);
    let data = temp.path().join("data");
    let store = pdxnext_rust::store::Store::open(&data).unwrap();
    let service = PlaySetService::from_store(data, store);
    let set = service.create("eu5", "A").unwrap();
    service.activate(&set.id, &game, &[]).unwrap();
    let path = loadfile::load_file_path(&game);
    write(&path, b"{broken");
    let expected = loadfile::read_load_file(&path).unwrap_err();
    let error = launch::prepare_plan_aligned(&game, &service, &[], &[], false).unwrap_err();
    assert_eq!(error.kind, expected.kind);
    let error = launch::align_and_launch(&game, &service, &[], &[], false).unwrap_err();
    assert_eq!(error.kind, expected.kind);
    assert_eq!(fs::read(path).unwrap(), b"{broken");
}

#[test]
fn registered_but_missing_content_is_not_ready() {
    let temp = TempDir::new("missing-directory");
    let game = fixture_game(temp.path(), "stellaris", "0", Path::new("unused.exe"));
    write(game.mod_path.join("a.mod"), "name=\"A\"\npath=\"mod/a\"\n");
    let service = PlaySetService::new(temp.path().join("data"));
    let set = service.create("stellaris", "A").unwrap();
    service.add_mod(&set.id, "mod/a.mod").unwrap();
    let set = service.get(&set.id).unwrap();
    let missing_count = || {
        let rows = mods::scan_mods(&game, &[]).unwrap();
        pdxnext_rust::playsets::diff_playset(&rows, &set, &Default::default()).missing
    };
    assert_eq!(missing_count(), 1);
    write(game.mod_path.join("a/common/content.txt"), b"fixture");
    assert_eq!(missing_count(), 0);
}

#[test]
fn signature_only_eu5_has_workshop_identity() {
    let temp = TempDir::new("eu5-signature");
    write(temp.path().join("binaries/eu5.exe"), b"fixture");
    let game = games::probe_game_path(temp.path()).unwrap();
    assert_eq!(game.app_id, Some(3450310));
}

#[test]
fn cs2_requires_a_matching_active_id_before_marking_mods_enabled() {
    let temp = TempDir::new("cs2-active");
    let game = fixture_game(
        temp.path(),
        "cities_skylines_2",
        "1.1",
        Path::new("unused.exe"),
    );
    write(game.mod_path.join("pdx_mods/75190_5/mod.dll"), b"fixture");
    let mut raw =
        json!({"playsets":[{"id":"first","mods":[{"sourceId":"75190","isEnabled":true}]}]});
    for (id, expected) in [
        (None, false),
        (Some("missing"), false),
        (Some("first"), true),
    ] {
        if let Some(id) = id {
            raw["activePlaysetId"] = json!(id);
        }
        write(loadfile::load_file_path(&game), raw.to_string());
        let rows = mods::scan_mods(&game, &[]).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].enabled, expected);
    }
}

#[test]
fn native_playsets_import_once_without_editing_the_source() {
    for id in ["eu5", "cities_skylines_2"] {
        let temp = TempDir::new(id);
        let game = fixture_game(temp.path(), id, "2", Path::new("unused.exe"));
        let data = temp.path().join("data");
        let service = PlaySetService::from_store(&data, Store::open(&data).unwrap());
        let path = loadfile::load_file_path(&game);
        let uuid = "dbaaac5f-56b0-475f-a250-cd268ad33fef";
        let raw = if id == "eu5" {
            json!({"playsets":[{"name":"Original","isActive":true,
                "orderedListMods":[{"path":"E:/steamapps/workshop/content/3450310/123/","isEnabled":false}],
                "DLC":[{"paradoxAppId":"example","isEnabled":false}]}]})
        } else {
            json!({"activePlaysetId":uuid,"playsets":[{"id":uuid,"presentation":{"name":"Original"},
                "mods":[{"source":"pdx_mods","sourceId":"123","isEnabled":false}]}]})
        };
        write(&path, raw.to_string());
        assert_eq!(service.import_official_once(&game).unwrap().imported, 1);
        let set = service.get_active_for_game(id).unwrap().unwrap();
        assert_eq!(set.name, "Original");
        assert_eq!(set.mods.len(), 1);
        assert!(!set.mods[0].enabled);
        assert_eq!(fs::read_to_string(&path).unwrap(), raw.to_string());
        if id == "eu5" {
            assert_eq!(set.mods[0].mod_id, "mod/ugc_123.mod");
            assert_eq!(set.disabled_dlcs, ["example"]);
            assert!(service.sync_active(&game, &[]).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), raw.to_string());
        } else {
            assert_eq!(set.id, uuid);
            assert_eq!(set.mods[0].mod_id, "pdx:123");
            service.sync_active(&game, &[]).unwrap();
            let file = loadfile::read_load_file(&path).unwrap();
            assert_eq!(file.raw["playsets"][0]["mods"], raw["playsets"][0]["mods"]);
        }
        service.rename(&set.id, "Edited").unwrap();
        assert!(service.import_official_once(&game).unwrap().already_done);
        assert_eq!(service.list_for_game(id).unwrap().len(), 1);
    }
}
