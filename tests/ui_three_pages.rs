use pdxnext_rust::contracts::{Capabilities, ErrorKind, GameInstallation, ModSource, SupportLevel};
use pdxnext_rust::games;
use pdxnext_rust::games::loadfile::{self, LoadFileKind};
use pdxnext_rust::launch;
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
            "pdxnext-ui-three-pages-{name}-{}-{sequence}-{stamp}",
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

fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn fixture_game(
    root: &Path,
    id: &str,
    format_version: &str,
    app_id: Option<u32>,
) -> GameInstallation {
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
        exe_path: root.join("game-install").join("game.exe"),
        exe_args: Vec::new(),
        format_version: format_version.to_string(),
        support,
        capabilities: Capabilities::for_game(id, support),
        app_id,
        theme_file: None,
        dlc_path: root.join("game-install"),
        mod_path,
        discovery_source: "fixture".to_string(),
        missing: false,
    }
}

fn write_mod(
    game: &GameInstallation,
    stem: &str,
    dir_name: &str,
    display_name: &str,
    version: &str,
    supported_version: &str,
    remote_file_id: Option<&str>,
) -> PathBuf {
    let directory = game.mod_path.join(dir_name);
    write(directory.join("common/data.txt"), display_name.as_bytes());
    write(directory.join("thumbnail.png"), b"fixture thumbnail");
    let mut descriptor = format!(
        "name=\"{display_name}\"\nversion=\"{version}\"\nsupported_version=\"{supported_version}\"\npath=\"{}\"\npicture=\"thumbnail.png\"\ntags={{ \"Gameplay\" }}\n",
        slash(&directory)
    );
    if let Some(id) = remote_file_id {
        descriptor.push_str(&format!("remote_file_id=\"{id}\"\n"));
    }
    write(game.mod_path.join(format!("{stem}.mod")), descriptor);
    directory
}

fn normalize_path(path: &Path) -> String {
    path.to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .replace('\\', "/")
        .to_ascii_lowercase()
}

#[test]
fn game_library_refresh_discovers_real_libraries_and_standalone_without_writes() {
    let first = games::discover_games().expect("discover installed games");
    if first.is_empty() {
        eprintln!("no real Steam or standalone game installed on this machine, skipped");
        return;
    }

    let mut ids: Vec<String> = first
        .iter()
        .map(|game| game.id.to_ascii_lowercase())
        .collect();
    ids.sort();
    ids.dedup();
    assert_eq!(
        ids.len(),
        first.len(),
        "refresh must not duplicate game ids"
    );

    for game in &first {
        assert!(
            game.install_root.is_dir(),
            "{} install root is missing",
            game.id
        );
        assert!(game.exe_path.is_file(), "{} executable is missing", game.id);
        assert!(game.capabilities.launch);
        match game.support {
            SupportLevel::Full => {
                assert!(
                    game.capabilities.playsets && game.capabilities.mod_library,
                    "{} should expose full content management",
                    game.id
                );
            }
            SupportLevel::LaunchOnly => {
                if game.id.eq_ignore_ascii_case("cities_skylines") {
                    assert!(game.capabilities.playsets);
                    assert!(game.capabilities.mod_library);
                    assert!(!game.capabilities.dlc);
                    assert!(!game.capabilities.saves);
                } else {
                    assert!(!game.capabilities.playsets);
                    assert!(!game.capabilities.mod_library);
                }
            }
            SupportLevel::Unsupported => {
                assert!(!game.capabilities.playsets);
                assert!(!game.capabilities.mod_library);
            }
        }
    }

    let load_files: Vec<(PathBuf, Option<Vec<u8>>)> = first
        .iter()
        .map(|game| {
            let path = loadfile::load_file_path(game);
            let before = fs::read(&path).ok();
            (path, before)
        })
        .collect();

    let refreshed = games::discover_games().expect("refresh installed games");
    let first_summary: Vec<(String, String, String, String, Option<u32>)> = first
        .iter()
        .map(|game| {
            (
                game.id.clone(),
                normalize_path(&game.install_root),
                game.version.clone(),
                game.format_version.clone(),
                game.app_id,
            )
        })
        .collect();
    let refreshed_summary: Vec<(String, String, String, String, Option<u32>)> = refreshed
        .iter()
        .map(|game| {
            (
                game.id.clone(),
                normalize_path(&game.install_root),
                game.version.clone(),
                game.format_version.clone(),
                game.app_id,
            )
        })
        .collect();
    assert_eq!(
        first_summary, refreshed_summary,
        "game library refresh must be deterministic"
    );
    for (path, before) in load_files {
        assert_eq!(
            fs::read(&path).ok(),
            before,
            "discovery/refresh must not change {}",
            path.display()
        );
    }

    let steam_libraries = games::steam_libraries();
    let mut unique_libraries: Vec<String> = steam_libraries
        .iter()
        .map(|path| normalize_path(path))
        .collect();
    unique_libraries.sort();
    unique_libraries.dedup();
    assert_eq!(
        unique_libraries.len(),
        steam_libraries.len(),
        "Steam library discovery should deduplicate canonical paths"
    );

    let temp = TempDir::new("standalone");
    let install = temp.path().join("Cities_Skylines");
    let launcher = install.join("launcher");
    let user_dir = temp.path().join("cities-user");
    let user_mod_dir = temp.path().join("cities-mods");
    let exe = install.join("binaries").join("cities.exe");
    write(&exe, b"fixture exe");
    write(
        launcher.join("launcher-settings.json"),
        format!(
            r#"{{
                "gameId": "cities_v2",
                "displayName": "Cities: Skylines",
                "version": "1.21.2-f5",
                "rawVersion": "1.21.2-f5",
                "formatVersion": 1.1,
                "gameDataPath": {:?},
                "modsCompatibilityStandardConfig": {{ "enabled": true, "path": {:?} }},
                "dlcPath": "../game",
                "exePath": "../binaries/cities.exe",
                "exeArgs": ["--launched-from-launcher"]
            }}"#,
            slash(&user_dir),
            slash(&user_mod_dir)
        ),
    );

    let standalone = games::probe_game_path(&install).unwrap();
    assert_eq!(standalone.id, "cities_skylines");
    assert_eq!(standalone.raw_game_id, "cities_v2");
    assert_eq!(standalone.support, SupportLevel::LaunchOnly);
    assert!(standalone.capabilities.launch);
    assert!(standalone.capabilities.playsets);
    assert!(standalone.capabilities.mod_library);
    assert_eq!(
        normalize_path(&standalone.user_data_dir),
        normalize_path(&user_dir)
    );
    assert_eq!(
        normalize_path(&standalone.mod_path),
        normalize_path(&user_mod_dir)
    );
    assert_eq!(standalone.exe_path, exe);
    assert_eq!(standalone.exe_args, vec!["--launched-from-launcher"]);
    assert_eq!(
        loadfile::load_file_path(&standalone).file_name().unwrap(),
        "content_load.json"
    );

    let missing = games::probe_game_path(&temp.path().join("not-installed")).unwrap_err();
    assert_eq!(missing.kind, ErrorKind::NotFound);

    let launch_only_plan = launch::build_plan(&standalone, &[], false).unwrap();
    assert_eq!(launch_only_plan.executable, exe);
    let broken = GameInstallation {
        exe_path: temp.path().join("missing-game.exe"),
        ..standalone.clone()
    };
    let launch_error = launch::build_plan(&broken, &[], false).unwrap_err();
    assert_eq!(launch_error.kind, ErrorKind::NotFound);
}

fn expected_sort_key(source: ModSource) -> u8 {
    match source {
        ModSource::Local => 0,
        ModSource::Workshop => 1,
        ModSource::Registered => 2,
        ModSource::BuiltIn => 3,
    }
}

#[test]
fn mod_library_scans_local_and_registered_workshop_without_touching_load_file() {
    let temp = TempDir::new("mod-library");
    let game = fixture_game(temp.path(), "ck3", "0", None);
    let config_path = loadfile::load_file_path(&game);
    let original_config =
        br#"{"enabled_mods":["mod/ugc_10001.mod"],"disabled_dlcs":[],"future":{"keep":true}}"#;
    write(&config_path, original_config);

    let local_dir = write_mod(
        &game,
        "local_descriptor",
        "local_content",
        "Local Chronicle",
        "0.9-beta",
        "1.21.*",
        None,
    );
    let workshop_dir = write_mod(
        &game,
        "ugc_10001",
        "workshop_content",
        "Workshop Realm",
        "2.4",
        "1.20.*",
        Some("10001"),
    );
    write(game.mod_path.join("broken.mod"), "name=\"Broken\n");

    let rows = mods::scan_mods(&game, &[]).unwrap();
    assert_eq!(rows.len(), 3);
    let local = rows
        .iter()
        .find(|row| row.name == "Local Chronicle")
        .unwrap();
    assert_eq!(local.source, ModSource::Local);
    assert_eq!(local.version, "0.9-beta");
    assert_eq!(local.supported_version, "1.21.*");
    assert_eq!(local.tags, vec!["Gameplay"]);
    assert_eq!(
        local.thumbnail_path.as_deref(),
        Some(local_dir.join("thumbnail.png").as_path())
    );
    assert!(local.thumbnail_path.as_ref().unwrap().is_file());
    assert_eq!(local.path.as_deref(), Some(local_dir.as_path()));
    assert!(!local.enabled);
    assert!(!local.unregistered);
    assert!(local.warning.is_none());

    let workshop = rows
        .iter()
        .find(|row| row.name == "Workshop Realm")
        .unwrap();
    assert_eq!(workshop.source, ModSource::Workshop);
    assert_eq!(workshop.workshop_id.as_deref(), Some("10001"));
    assert_eq!(workshop.version, "2.4");
    assert_eq!(workshop.supported_version, "1.20.*");
    assert!(
        workshop.enabled,
        "active load file should mark registered workshop mod enabled"
    );
    assert_eq!(
        workshop.thumbnail_path.as_deref(),
        Some(workshop_dir.join("thumbnail.png").as_path())
    );
    assert_eq!(workshop.id, "mod/ugc_10001.mod");

    let broken = rows.iter().find(|row| row.id == "mod/broken.mod").unwrap();
    assert!(broken.warning.is_some());
    assert!(broken.path.is_none());
    assert!(rows.iter().all(|entry| entry.game_id == "ck3"));

    let mut sorted: Vec<_> = rows.iter().collect();
    sorted.sort_by(|left, right| {
        expected_sort_key(left.source)
            .cmp(&expected_sort_key(right.source))
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    assert_eq!(
        sorted
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        vec!["broken.mod", "Local Chronicle", "Workshop Realm"]
    );
    let query = "workshop";
    let filtered: Vec<_> = rows
        .iter()
        .filter(|row| row.name.to_lowercase().contains(query))
        .collect();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].workshop_id.as_deref(), Some("10001"));
    assert_eq!(rows.iter().filter(|row| row.enabled).count(), 1);

    let duplicates = mods::duplicate_id_check(&rows);
    assert!(duplicates.is_ok());
    assert_eq!(fs::read(&config_path).unwrap(), original_config);
    assert!(
        !game.user_data_dir.join("..").join("playsets.json").exists(),
        "scanning must not create application state"
    );
}

fn assert_loadfile_readback(
    game: &GameInstallation,
    expected_enabled: &[String],
    expected_disabled_dlc: &[&str],
) {
    let parsed = loadfile::read_load_file(&loadfile::load_file_path(game)).unwrap();
    assert_eq!(parsed.enabled_mods, expected_enabled);
    assert_eq!(
        parsed.disabled_dlcs,
        expected_disabled_dlc
            .iter()
            .map(|value| value.to_string())
            .collect::<Vec<_>>()
    );
}

fn run_playset_activate_readback_case(game_id: &str, format_version: &str) {
    let temp = TempDir::new(&format!("playsets-{game_id}"));
    let game = fixture_game(temp.path(), game_id, format_version, Some(1_000_000));
    let config_path = loadfile::load_file_path(&game);
    match loadfile::format_for_game(&game) {
        LoadFileKind::DlcLoadV0 => write(
            &config_path,
            br#"{"future":{"keep":true},"enabled_mods":[],"disabled_dlcs":[]}"#,
        ),
        LoadFileKind::ContentLoadV1 | LoadFileKind::ContentLoadV1_1 => write(
            &config_path,
            br#"{"custom":{"keep":true},"enabledUGC":[{"path":"D:/ugc"}],"enabledMods":[],"disabledDLC":[]}"#,
        ),
        other => panic!("unexpected fixture load file kind: {other:?}"),
    }
    let alpha_dir = write_mod(
        &game,
        "alpha",
        "alpha_content",
        "Alpha Rules",
        "1.2",
        "1.21.*",
        None,
    );
    let zeta_dir = write_mod(
        &game,
        "zeta",
        "zeta_content",
        "Zeta Tweaks",
        "1.3",
        "1.21.*",
        None,
    );
    let rows = mods::scan_mods(&game, &[]).unwrap();
    let alpha = rows.iter().find(|row| row.name == "Alpha Rules").unwrap();
    let zeta = rows.iter().find(|row| row.name == "Zeta Tweaks").unwrap();
    assert_eq!(alpha.id, "mod/alpha.mod");
    assert_eq!(zeta.id, "mod/zeta.mod");

    let store_root = temp.path().join("data");
    let service = PlaySetService::new(&store_root);
    let created = service.create(game_id, "Campaign Main").unwrap();
    assert!(!created.active);
    assert!(created.mods.is_empty());
    let added = service
        .add_mods(&created.id, &[zeta.id.clone(), alpha.id.clone()])
        .unwrap();
    assert_eq!(added.mods.len(), 2);
    let sorted = service
        .auto_sort(&created.id, &rows, AutoSortMode::Alphabetical)
        .unwrap();
    assert_eq!(
        sorted
            .mods
            .iter()
            .map(|item| item.mod_id.as_str())
            .collect::<Vec<_>>(),
        vec!["mod/alpha.mod", "mod/zeta.mod"]
    );
    let moved = service.move_mod(&created.id, "mod/zeta.mod", -1).unwrap();
    assert_eq!(
        moved
            .mods
            .iter()
            .map(|item| item.mod_id.as_str())
            .collect::<Vec<_>>(),
        vec!["mod/zeta.mod", "mod/alpha.mod"]
    );
    let toggled = service
        .set_mod_enabled(&created.id, "mod/zeta.mod", false)
        .unwrap();
    assert!(!toggled.mods[0].enabled);
    let disabled_all = service.set_all_enabled(&created.id, false).unwrap();
    assert!(disabled_all.mods.iter().all(|item| !item.enabled));
    let enabled_all = service.set_all_enabled(&created.id, true).unwrap();
    assert!(enabled_all.mods.iter().all(|item| item.enabled));
    service
        .set_mod_enabled(&created.id, "mod/zeta.mod", false)
        .unwrap();
    let renamed = service.rename(&created.id, "Campaign Final").unwrap();
    assert_eq!(renamed.name, "Campaign Final");
    let copy = service.duplicate(&created.id).unwrap();
    assert_ne!(copy.id, created.id);
    assert!(!copy.active);
    assert_eq!(copy.mods, renamed.mods);
    assert!(copy.name.contains("Campaign Final"));
    service
        .set_dlc_disabled(&created.id, &["dlc/test.dlc".into()])
        .unwrap();
    let activated = service.activate(&created.id, &game, &rows).unwrap();
    assert!(activated.active);

    let reopened = PlaySetService::new(&store_root);
    let active = reopened.get_active_for_game(game_id).unwrap().unwrap();
    assert_eq!(active.id, created.id);
    assert_eq!(active.name, "Campaign Final");
    assert_eq!(
        active
            .mods
            .iter()
            .map(|item| item.mod_id.as_str())
            .collect::<Vec<_>>(),
        vec!["mod/zeta.mod", "mod/alpha.mod"]
    );
    assert!(!active.mods[0].enabled);
    assert!(active.mods[1].enabled);
    assert_eq!(active.disabled_dlcs, vec!["dlc/test.dlc"]);
    let expected_alpha = match loadfile::format_for_game(&game) {
        LoadFileKind::DlcLoadV0 => "mod/alpha.mod".to_string(),
        _ => alpha_dir.to_string_lossy().into_owned(),
    };
    assert_loadfile_readback(&game, &[expected_alpha], &["dlc/test.dlc"]);
    let raw: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    match loadfile::format_for_game(&game) {
        LoadFileKind::DlcLoadV0 => assert_eq!(raw["future"]["keep"], json!(true)),
        _ => {
            assert_eq!(raw["custom"]["keep"], json!(true));
            assert_eq!(raw["enabledUGC"], json!([{"path": "D:/ugc"}]));
        }
    }

    service
        .set_mod_enabled(&copy.id, "mod/zeta.mod", true)
        .unwrap();
    let copy_activated = service.activate(&copy.id, &game, &rows).unwrap();
    assert!(copy_activated.active);
    let list = reopened.list_for_game(game_id).unwrap();
    assert_eq!(list.iter().filter(|playset| playset.active).count(), 1);
    assert!(
        list.iter()
            .find(|playset| playset.id == copy.id)
            .unwrap()
            .active
    );
    assert!(
        !list
            .iter()
            .find(|playset| playset.id == created.id)
            .unwrap()
            .active
    );
    let expected_order = vec![
        match loadfile::format_for_game(&game) {
            LoadFileKind::DlcLoadV0 => "mod/zeta.mod".to_string(),
            _ => zeta_dir.to_string_lossy().into_owned(),
        },
        match loadfile::format_for_game(&game) {
            LoadFileKind::DlcLoadV0 => "mod/alpha.mod".to_string(),
            _ => alpha_dir.to_string_lossy().into_owned(),
        },
    ];
    assert_loadfile_readback(&game, &expected_order, &[]);

    let removed = service.remove_mod(&copy.id, "mod/alpha.mod").unwrap();
    assert_eq!(removed.mods.len(), 1);
    let reordered = service.reorder(&copy.id, &["mod/zeta.mod".into()]).unwrap();
    assert_eq!(reordered.mods[0].position, 0);
    let bad_order = service
        .reorder(&copy.id, &["mod/zeta.mod".into(), "mod/alpha.mod".into()])
        .unwrap_err();
    assert_eq!(bad_order.kind, ErrorKind::InvalidData);

    service.delete(&copy.id).unwrap();
    assert!(!service
        .list_for_game(game_id)
        .unwrap()
        .iter()
        .any(|set| set.id == copy.id));
    let synced = service.sync_active(&game, &rows).unwrap();
    assert!(!synced.content.is_empty());
    assert_eq!(
        service.get_active_for_game(game_id).unwrap().unwrap().id,
        created.id
    );

    let corrupt_backup = fs::read(&config_path).unwrap();
    write(&config_path, b"{ not valid json");
    let sync_error = service.sync_active(&game, &rows).unwrap_err();
    assert_eq!(sync_error.kind, ErrorKind::InvalidData);
    assert_eq!(
        service.get_active_for_game(game_id).unwrap().unwrap().id,
        created.id,
        "failed writes must leave the active playset untouched"
    );
    write(&config_path, corrupt_backup);

    fs::remove_dir_all(&alpha_dir).unwrap();
    let rescanned = mods::scan_mods(&game, &[]).unwrap();
    let missing_alpha = rescanned
        .iter()
        .find(|entry| entry.id == "mod/alpha.mod")
        .unwrap();
    assert!(
        missing_alpha.warning.is_some(),
        "a missing mod directory must be reported by the library scan"
    );
    let report =
        loadfile::apply_playset_with_report(&game, &service.get(&created.id).unwrap(), &rows)
            .unwrap();
    if loadfile::format_for_game(&game) == LoadFileKind::ContentLoadV1_1 {
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("Alpha Rules")),
            "missing mod paths must be surfaced to the editor: {:?}",
            report.warnings
        );
        assert!(
            report.skipped_mods.iter().any(|id| id == "mod/alpha.mod"),
            "missing enabled mod should be skipped: {:?}",
            report.skipped_mods
        );
    }
}

#[test]
fn playset_full_workflow_roundtrips_v0_loadfile_and_reopens() {
    run_playset_activate_readback_case("ck3", "0");
}

#[test]
fn playset_full_workflow_roundtrips_v11_loadfile_and_reopens() {
    run_playset_activate_readback_case("victoria3", "1.1");
}

#[test]
fn playset_import_export_preserves_workshop_order_and_enabled_state() {
    let temp = TempDir::new("export-import");
    let game = fixture_game(temp.path(), "hoi4", "0", None);
    let _first_dir = write_mod(
        &game,
        "ugc_20001",
        "workshop_alpha",
        "Workshop Alpha",
        "3.1",
        "1.20.*",
        Some("20001"),
    );
    let _second_dir = write_mod(
        &game,
        "ugc_20002",
        "workshop_beta",
        "Workshop Beta",
        "3.2",
        "1.20.*",
        Some("20002"),
    );
    let _local_dir = write_mod(
        &game,
        "local_share",
        "local_share_content",
        "Local Share",
        "0.1",
        "1.20.*",
        None,
    );
    let rows = mods::scan_mods(&game, &[]).unwrap();
    assert_eq!(
        rows.iter()
            .filter(|row| row.source == ModSource::Workshop)
            .count(),
        2
    );
    let alpha = rows
        .iter()
        .find(|row| row.workshop_id.as_deref() == Some("20001"))
        .unwrap();
    let beta = rows
        .iter()
        .find(|row| row.workshop_id.as_deref() == Some("20002"))
        .unwrap();
    let local = rows
        .iter()
        .find(|row| row.source == ModSource::Local)
        .unwrap();
    assert_eq!(alpha.version, "3.1");
    assert_eq!(beta.version, "3.2");

    let service = PlaySetService::new(temp.path().join("data"));
    let set = service.create("hoi4", "Shareable Order").unwrap();
    service
        .add_mods(
            &set.id,
            &[alpha.id.clone(), local.id.clone(), beta.id.clone()],
        )
        .unwrap();
    service.set_mod_enabled(&set.id, &beta.id, false).unwrap();

    let destination = temp.path().join("exports/shareable.json");
    let exported = service.export(&set.id, &destination, &rows).unwrap();
    assert_eq!(exported.exported_mods, 2);
    assert_eq!(exported.path, destination);
    let document: Value = serde_json::from_slice(&fs::read(&destination).unwrap()).unwrap();
    assert_eq!(document["game"], json!("hoi4"));
    assert_eq!(document["name"], json!("Shareable Order"));
    let shared = document["mods"].as_array().unwrap();
    assert_eq!(shared.len(), 2);
    assert_eq!(shared[0]["steamId"], json!("20001"));
    assert_eq!(shared[0]["enabled"], json!(true));
    assert_eq!(shared[0]["position"], json!(0));
    assert_eq!(shared[1]["steamId"], json!("20002"));
    assert_eq!(shared[1]["enabled"], json!(false));
    assert_eq!(shared[1]["position"], json!(2));
    assert_eq!(shared[0]["displayName"], json!("Workshop Alpha"));

    let fresh_root = temp.path().join("fresh-data");
    let fresh = PlaySetService::new(&fresh_root);
    let imported = fresh.import(&destination, &rows, None).unwrap();
    assert!(!imported.merged);
    assert_eq!(imported.play_set_name, "Shareable Order");
    assert_eq!(imported.imported_mods, 2);
    assert_eq!(imported.added_mods, 2);
    assert!(imported.missing.is_empty());
    let imported_set = fresh.get(&imported.play_set_id).unwrap();
    assert_eq!(imported_set.mods.len(), 2);
    assert_eq!(imported_set.mods[0].mod_id, alpha.id);
    assert_eq!(imported_set.mods[0].position, 0);
    assert!(imported_set.mods[0].enabled);
    assert_eq!(imported_set.mods[1].mod_id, beta.id);
    assert_eq!(imported_set.mods[1].position, 1);
    assert!(!imported_set.mods[1].enabled);

    let reopened = PlaySetService::new(&fresh_root);
    let reopened_set = reopened.get(&imported.play_set_id).unwrap();
    assert_eq!(reopened_set.mods, imported_set.mods);
    let merged = reopened
        .import(&destination, &rows, Some(&imported.play_set_id))
        .unwrap();
    assert!(merged.merged);
    assert_eq!(merged.added_mods, 0);

    let missing = fresh.import(&destination, &[local.clone()], None).unwrap();
    assert_eq!(missing.imported_mods, 0);
    assert_eq!(missing.missing.len(), 2);

    let malformed = temp.path().join("exports/malformed.json");
    write(
        &malformed,
        br#"{"game":"hoi4","name":"Broken","mods":[{"steamId":"not-digits"}]}"#,
    );
    assert_eq!(
        fresh.import(&malformed, &rows, None).unwrap_err().kind,
        ErrorKind::InvalidData
    );
}

#[test]
fn export_reports_local_mods_excluded_from_share_file() {
    let temp = TempDir::new("export-count");
    let game = fixture_game(temp.path(), "hoi4", "0", None);
    write_mod(
        &game,
        "ugc_30001",
        "workshop_shared",
        "Workshop Shared",
        "1.0",
        "1.20.*",
        Some("30001"),
    );
    write_mod(
        &game,
        "local_stays_home",
        "local_shared",
        "Local Stays Home",
        "1.0",
        "1.20.*",
        None,
    );
    let rows = mods::scan_mods(&game, &[]).unwrap();
    let workshop = rows
        .iter()
        .find(|row| row.workshop_id.as_deref() == Some("30001"))
        .unwrap();
    let local = rows
        .iter()
        .find(|row| row.source == ModSource::Local)
        .unwrap();

    let service = PlaySetService::new(temp.path().join("data"));
    let set = service.create("hoi4", "Mostly Shareable").unwrap();
    service
        .add_mods(&set.id, &[workshop.id.clone(), local.id.clone()])
        .unwrap();
    let exported = service
        .export(&set.id, &temp.path().join("exports/count.json"), &rows)
        .unwrap();
    assert_eq!(exported.exported_mods, 1);
    assert_eq!(
        exported.excluded_local, 1,
        "the export summary used by the UI must count local mods that were omitted"
    );
    assert!(exported.unsupported.is_empty());
}

#[test]
fn v0_loadfile_reports_missing_enabled_mod_path() {
    let temp = TempDir::new("v0-missing");
    let game = fixture_game(temp.path(), "ck3", "0", None);
    let content_dir = write_mod(
        &game,
        "vanished",
        "vanished_content",
        "Vanished Realms",
        "1.0",
        "1.21.*",
        None,
    );
    let rows = mods::scan_mods(&game, &[]).unwrap();
    let entry = rows
        .iter()
        .find(|row| row.id == "mod/vanished.mod")
        .unwrap();
    let service = PlaySetService::new(temp.path().join("data"));
    let set = service.create("ck3", "Missing Paths").unwrap();
    service.add_mod(&set.id, &entry.id).unwrap();
    fs::remove_dir_all(&content_dir).unwrap();
    let report =
        loadfile::apply_playset_with_report(&game, &service.get(&set.id).unwrap(), &rows).unwrap();
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("Vanished Realms") && warning.contains("路径")),
        "missing v0 mod path should be surfaced as a warning: {:?}",
        report.warnings
    );
    assert!(
        !report.skipped_mods.iter().any(|id| id == &entry.id),
        "a v0 mod with a missing path must stay enabled and only be annotated: {:?}",
        report.skipped_mods
    );
    let written: Value =
        serde_json::from_slice(&fs::read(loadfile::load_file_path(&game)).unwrap()).unwrap();
    assert_eq!(
        written["enabled_mods"],
        json!(["mod/vanished.mod"]),
        "v0 load file keeps the registry id even when the local path is gone"
    );
}

#[test]
fn playset_position_reconcile_and_reopen_stay_consistent() {
    let temp = TempDir::new("playset-position-reconcile");
    // CK3's dlc_load.json is the v0 format; the test asserts on enabled_mods.
    let game = fixture_game(temp.path(), "ck3", "0", Some(1158310));
    let config_path = loadfile::load_file_path(&game);
    write(&config_path, br#"{"enabled_mods":[],"disabled_dlcs":[]}"#);
    write_mod(
        &game,
        "alpha",
        "alpha_content",
        "Alpha Rules",
        "1.0",
        "1.21.*",
        None,
    );
    write_mod(
        &game,
        "beta",
        "beta_content",
        "Beta Tweaks",
        "1.1",
        "1.21.*",
        None,
    );
    write_mod(
        &game,
        "gamma",
        "gamma_content",
        "Gamma Fixes",
        "1.2",
        "1.21.*",
        None,
    );
    let rows = mods::scan_mods(&game, &[]).unwrap();
    let ids: Vec<String> = ["mod/alpha.mod", "mod/beta.mod", "mod/gamma.mod"]
        .iter()
        .map(|id| id.to_string())
        .collect();

    let store_root = temp.path().join("data");
    let service = PlaySetService::new(&store_root);
    let set = service.create("ck3", "Order Test").unwrap();
    service.add_mods(&set.id, &ids).unwrap();

    // Position edit: move the last mod to the first slot, then reopen.
    let moved = service.move_mod_to(&set.id, "mod/gamma.mod", 0).unwrap();
    assert_eq!(
        moved
            .mods
            .iter()
            .map(|item| item.mod_id.as_str())
            .collect::<Vec<_>>(),
        vec!["mod/gamma.mod", "mod/alpha.mod", "mod/beta.mod"]
    );
    let reopened = PlaySetService::new(&store_root);
    assert_eq!(
        reopened
            .get(&set.id)
            .unwrap()
            .mods
            .iter()
            .map(|item| item.mod_id.as_str())
            .collect::<Vec<_>>(),
        vec!["mod/gamma.mod", "mod/alpha.mod", "mod/beta.mod"],
        "a position change must survive reopening the service"
    );
    assert_eq!(
        reopened
            .get(&set.id)
            .unwrap()
            .mods
            .iter()
            .map(|item| item.position)
            .collect::<Vec<_>>(),
        vec![0, 1, 2],
        "positions are renumbered after a move"
    );
    let unknown = service.move_mod_to(&set.id, "mod/missing.mod", 0).unwrap_err();
    assert_eq!(unknown.kind, ErrorKind::NotFound);

    // Activate, then change one enabled flag through the same reconcile path
    // the toggle and batch actions use.
    service.activate(&set.id, &game, &rows).unwrap();
    let changes = vec![("mod/beta.mod".to_string(), false)];
    let reconciled = service
        .reconcile_active_mods("ck3", &changes)
        .unwrap()
        .expect("the active set is reconciled");
    assert!(
        !reconciled
            .mods
            .iter()
            .find(|item| item.mod_id == "mod/beta.mod")
            .unwrap()
            .enabled
    );
    service.sync_active(&game, &rows).unwrap();

    let parsed = loadfile::read_load_file(&config_path).unwrap();
    assert_eq!(
        parsed.enabled_mods,
        vec!["mod/gamma.mod".to_string(), "mod/alpha.mod".to_string()],
        "the load file follows the reconciled enabled flags"
    );
    let restarted = PlaySetService::new(&store_root);
    let active = restarted.get_active_for_game("ck3").unwrap().unwrap();
    assert_eq!(active.id, set.id);
    assert!(
        !active
            .mods
            .iter()
            .find(|item| item.mod_id == "mod/beta.mod")
            .unwrap()
            .enabled,
        "the disabled flag persists across a restart"
    );

    // Re-enable through the single-toggle path and confirm the read-back.
    restarted
        .set_mod_enabled(&set.id, "mod/beta.mod", true)
        .unwrap();
    restarted.sync_active(&game, &rows).unwrap();
    let parsed = loadfile::read_load_file(&config_path).unwrap();
    assert_eq!(
        parsed.enabled_mods,
        vec![
            "mod/gamma.mod".to_string(),
            "mod/alpha.mod".to_string(),
            "mod/beta.mod".to_string()
        ]
    );
}

#[test]
fn missing_mods_keep_their_share_order_and_enabled_state() {
    let temp = TempDir::new("missing-share-order");
    let service = PlaySetService::new(temp.path());
    let source = temp.path().join("shared.json");
    write(&source, r#"{"game":"hoi4","name":"Ordered Share","mods":[{"displayName":"First Missing","enabled":true,"position":0,"steamId":"111"},{"displayName":"Second Missing","enabled":false,"position":1,"steamId":"222"},{"displayName":"Third Missing","enabled":true,"position":2,"steamId":"333"}]}"#);

    let result = service.import(&source, &[], None).unwrap();
    assert_eq!(result.imported_mods, 0);
    assert_eq!(result.missing.len(), 3);
    let names: Vec<&str> = result.missing.iter().map(|entry| entry.display_name.as_str()).collect();
    assert_eq!(names, vec!["First Missing", "Second Missing", "Third Missing"]);
    let ids: Vec<&str> = result.missing.iter().filter_map(|entry| entry.steam_id.as_deref()).collect();
    assert_eq!(ids, vec!["111", "222", "333"]);
}
