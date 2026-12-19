//! Read-only official launcher adapter, snapshot retention and copy-on-write.

use pdxnext_rust::store::{
    OfficialDb, OfficialDbStatus, OfficialImportOutcome, Store,
};
use rusqlite::{params, Connection};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

fn temp_root(label: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let root = std::env::temp_dir().join(format!(
        "pdxnext-official-{label}-{}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn create_official(path: &Path, with_dlc: bool, playset_name: &str) {
    let connection = Connection::open(path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE playsets (
                id TEXT PRIMARY KEY, name TEXT, isActive INTEGER, loadOrder INTEGER,
                createdOn INTEGER, updatedOn INTEGER);
             CREATE TABLE mods (
                id TEXT PRIMARY KEY, displayName TEXT, gameRegistryId TEXT,
                steamId TEXT, dirPath TEXT, archivePath TEXT);
             CREATE TABLE playsets_mods (
                playsetId TEXT, modId TEXT, enabled INTEGER, position INTEGER);",
        )
        .unwrap();
    if with_dlc {
        connection
            .execute_batch(
                "CREATE TABLE playsets_dlcs (
                    playsetId TEXT, dlcId TEXT, enabled INTEGER);",
            )
            .unwrap();
    }
    connection
        .execute(
            "INSERT INTO playsets (id, name, isActive, loadOrder, createdOn, updatedOn)
             VALUES ('official-ps', ?1, 1, 1, 10, 20)",
            params![playset_name],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO mods (id, displayName, gameRegistryId, steamId, dirPath)
             VALUES ('mod-a', 'Alpha', 'mod/alpha.mod', '111', 'mod/alpha')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO mods (id, displayName, gameRegistryId, steamId, dirPath)
             VALUES ('mod-b', 'Beta', 'mod/beta.mod', '222', 'mod/beta')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO playsets_mods (playsetId, modId, enabled, position)
             VALUES ('official-ps', 'mod-b', 0, 1), ('official-ps', 'mod-a', 1, 0),
                    ('official-ps', 'missing-mod', 1, 2)",
            [],
        )
        .unwrap();
    if with_dlc {
        connection
            .execute(
                "INSERT INTO playsets_dlcs (playsetId, dlcId, enabled)
                 VALUES ('official-ps', 'dlc-1', 0), ('official-ps', 'dlc-2', 1)",
                [],
            )
            .unwrap();
    }
}

#[test]
fn snapshot_reads_order_missing_items_and_never_writes() {
    let root = temp_root("snapshot");
    let path = root.join("launcher-v2.sqlite");
    create_official(&path, true, "Official Set");
    let before = fs::read(&path).unwrap();

    let snapshot = OfficialDb::at(path.as_path()).snapshot("ck3").unwrap();
    assert_eq!(snapshot.status, OfficialDbStatus::Ready);
    assert_eq!(snapshot.playsets.len(), 1);
    let playset = &snapshot.playsets[0];
    assert_eq!(playset.id, "official-ps");
    assert!(playset.active);
    assert!(playset.has_dlc_table);
    assert_eq!(playset.mods.len(), 3);
    assert_eq!(playset.mods[0].mod_id, "mod-a");
    assert!(playset.mods[0].enabled);
    assert_eq!(playset.mods[1].mod_id, "mod-b");
    assert!(!playset.mods[1].enabled);
    assert!(!playset.mods[2].present_in_mods);
    assert_eq!(snapshot.missing_mods.len(), 1);
    assert_eq!(snapshot.missing_mods[0].mod_id, "missing-mod");
    assert_eq!(playset.dlcs.len(), 2);
    assert!(!snapshot.fingerprint.is_empty());

    assert_eq!(fs::read(&path).unwrap(), before);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn distinguishes_missing_empty_and_unreadable() {
    let root = temp_root("status");
    let missing = OfficialDb::at(root.join("absent.sqlite"))
        .snapshot("ck3")
        .unwrap();
    assert_eq!(missing.status, OfficialDbStatus::Missing);

    let empty_path = root.join("empty.sqlite");
    drop(Connection::open(&empty_path).unwrap());
    let empty = OfficialDb::at(empty_path.as_path()).snapshot("ck3").unwrap();
    assert_eq!(empty.status, OfficialDbStatus::Empty);

    let broken_path = root.join("broken.sqlite");
    fs::write(&broken_path, b"not a sqlite database").unwrap();
    let broken = OfficialDb::at(broken_path.as_path()).snapshot("ck3").unwrap();
    assert_eq!(broken.status, OfficialDbStatus::Unreadable);
    assert!(broken.error.is_some());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_failed_snapshot_keeps_the_last_ready_payload() {
    let root = temp_root("retain");
    let path = root.join("launcher-v2.sqlite");
    create_official(&path, false, "Official Set");
    let store = Store::open(root.join("app")).unwrap();
    let snapshots = store.repos().official_snapshots;

    let ready = OfficialDb::at(path.as_path()).snapshot("ck3").unwrap();
    assert_eq!(ready.status, OfficialDbStatus::Ready);
    snapshots.save(&ready).unwrap();

    fs::remove_file(&path).unwrap();
    let missing = OfficialDb::at(path.as_path()).snapshot("ck3").unwrap();
    assert_eq!(missing.status, OfficialDbStatus::Missing);
    snapshots.save(&missing).unwrap();

    let row = snapshots.latest("ck3").unwrap().unwrap();
    assert_eq!(row.status, OfficialDbStatus::Missing);
    let retained = row.snapshot().unwrap();
    assert_eq!(retained.status, OfficialDbStatus::Ready);
    assert_eq!(retained.playsets.len(), 1);
    assert_eq!(snapshots.status("ck3").unwrap(), OfficialDbStatus::Missing);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn copy_on_write_imports_once_then_preserves_conflicts() {
    let root = temp_root("cow");
    let official_path = root.join("official").join("launcher-v2.sqlite");
    fs::create_dir_all(official_path.parent().unwrap()).unwrap();
    create_official(&official_path, true, "Official Set");

    let store = Store::open(root.join("app")).unwrap();
    let playsets = store.repos().playsets;
    let snapshot = OfficialDb::at(official_path.as_path())
        .snapshot("ck3")
        .unwrap();

    let first = playsets
        .import_official(&snapshot, "official-ps", None)
        .unwrap()
        .unwrap();
    assert_eq!(first.outcome, OfficialImportOutcome::Imported);
    assert_eq!(first.playset.name, "Official Set");
    assert_eq!(first.playset.mods.len(), 3);
    assert_eq!(first.playset.disabled_dlcs, vec!["dlc-1".to_string()]);

    let second = playsets
        .import_official(&snapshot, "official-ps", None)
        .unwrap()
        .unwrap();
    assert_eq!(second.outcome, OfficialImportOutcome::Unchanged);
    assert_eq!(second.playset.id, first.playset.id);

    // The official launcher changes the playset behind our back.
    Connection::open(&official_path)
        .unwrap()
        .execute("UPDATE playsets SET name = 'Changed Officially'", [])
        .unwrap();
    let changed = OfficialDb::at(official_path.as_path())
        .snapshot("ck3")
        .unwrap();
    let third = playsets
        .import_official(&changed, "official-ps", None)
        .unwrap()
        .unwrap();
    assert_eq!(third.outcome, OfficialImportOutcome::Conflict);
    assert_eq!(third.playset.id, first.playset.id);
    assert_eq!(third.playset.name, "Official Set");

    // The same official content does not append the conflict again.
    let again = playsets
        .import_official(&changed, "official-ps", None)
        .unwrap()
        .unwrap();
    assert_eq!(again.outcome, OfficialImportOutcome::Conflict);

    let history = playsets.history("ck3", 20).unwrap();
    assert!(history.iter().any(|entry| entry.action == "official-import"));
    assert_eq!(
        history
            .iter()
            .filter(|entry| entry.action == "official-conflict")
            .count(),
        1
    );
    assert_eq!(playsets.list("ck3").unwrap().len(), 1);

    assert!(playsets
        .clear_official_conflict("ck3", &first.playset.id)
        .unwrap());
    assert!(!playsets
        .clear_official_conflict("ck3", &first.playset.id)
        .unwrap());
    let settled = playsets
        .import_official(&changed, "official-ps", None)
        .unwrap()
        .unwrap();
    assert_eq!(settled.outcome, OfficialImportOutcome::Unchanged);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rules_and_launch_snapshots_round_trip() {
    let root = temp_root("sessions");
    let store = Store::open(root.join("app")).unwrap();
    let playsets = store.repos().playsets;

    assert!(playsets.rules("ck3").unwrap().is_none());
    playsets.set_rules("ck3", r#"{"keep_disabled":true}"#).unwrap();
    assert_eq!(
        playsets.rules("ck3").unwrap().as_deref(),
        Some(r#"{"keep_disabled":true}"#)
    );

    let id = playsets
        .begin_launch_session(
            "ck3",
            Some("ps-1"),
            Some("dlc_load.json"),
            Some("abc"),
            r#"{"enabled_mods":["mod/a.mod"]}"#,
        )
        .unwrap();
    let session = playsets.latest_launch_session("ck3").unwrap().unwrap();
    assert_eq!(session.id, id);
    assert_eq!(session.load_file_hash.as_deref(), Some("abc"));
    assert!(playsets.mark_launch_session_restored(id).unwrap());
    assert!(playsets.latest_launch_session("ck3").unwrap().is_none());
    assert!(!playsets.mark_launch_session_restored(id).unwrap());
    let _ = fs::remove_dir_all(&root);
}


// --- Local-only playset design: one-time idempotent import from official DB ---

mod local_import {
    use super::*;
    use pdxnext_rust::contracts::{Capabilities, GameInstallation, SupportLevel};
    use pdxnext_rust::playsets::PlaySetService;

    /// A temp `GameInstallation` whose user data dir is the app data root,
    /// mirroring production where the official DB lives under it.
    fn temp_game(root: &Path) -> GameInstallation {
        let data = root.join("game_data");
        fs::create_dir_all(&data).unwrap();
        GameInstallation {
            id: "ck3".to_string(),
            raw_game_id: "ck3".to_string(),
            display_name: "Crusader Kings III".to_string(),
            version: String::new(),
            raw_version: String::new(),
            install_root: root.to_path_buf(),
            launcher_settings_path: PathBuf::new(),
            user_data_dir: data,
            exe_path: PathBuf::new(),
            exe_args: Vec::new(),
            format_version: String::new(),
            support: SupportLevel::Full,
            capabilities: Capabilities::for_game("ck3", SupportLevel::Full),
            app_id: Some(1158310),
            theme_file: None,
            dlc_path: PathBuf::new(),
            mod_path: PathBuf::new(),
            discovery_source: String::new(),
            missing: false,
        }
    }

    /// Two official playsets, active `off-a`. `off-a` keeps a known enabled mod
    /// then a disabled mod the official `mods` table does not know about.
    fn create_two_official(path: &Path, active: &str) {
        let connection = Connection::open(path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE playsets (id TEXT PRIMARY KEY, name TEXT, isActive INTEGER,
                    loadOrder INTEGER, createdOn INTEGER, updatedOn INTEGER);
                 CREATE TABLE mods (id TEXT PRIMARY KEY, displayName TEXT, gameRegistryId TEXT,
                    steamId TEXT, dirPath TEXT, archivePath TEXT);
                 CREATE TABLE playsets_mods (playsetId TEXT, modId TEXT, enabled INTEGER, position INTEGER);",
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO playsets (id, name, isActive, loadOrder, createdOn, updatedOn)
                 VALUES ('off-a', 'Official A', ?1, 0, 10, 20)",
                params![i64::from(active == "off-a")],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO playsets (id, name, isActive, loadOrder, createdOn, updatedOn)
                 VALUES ('off-b', 'Official B', ?1, 1, 11, 21)",
                params![i64::from(active == "off-b")],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO mods (id, displayName, gameRegistryId, steamId, dirPath)
                 VALUES ('mod-known', 'Known', 'mod/k.mod', '111', 'mod/k')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO playsets_mods (playsetId, modId, enabled, position)
                 VALUES ('off-a', 'mod-known', 1, 0), ('off-a', 'mod-missing', 0, 1),
                        ('off-b', 'mod-known', 1, 0)",
                [],
            )
            .unwrap();
    }

    #[test]
    fn imports_once_preserves_content_and_activates_official_current() {
        let root = temp_root("local-import-first");
        let game = temp_game(&root);
        create_two_official(&game.user_data_dir.join("launcher-v2.sqlite"), "off-a");
        let store = Store::open(root.join("app")).unwrap();
        let service = PlaySetService::from_store(root.join("app"), store.clone());

        let first = service.import_official_once(&game).unwrap();
        assert_eq!(first.status, "ready");
        assert!(!first.already_done);
        assert_eq!(first.imported, 2);
        assert!(first.activated.is_some());

        let sets = service.list_for_game("ck3").unwrap();
        assert_eq!(sets.len(), 2);
        let a = sets.iter().find(|s| s.name == "Official A").unwrap();
        assert_eq!(a.mods.len(), 2);
        assert_eq!(a.mods[0].mod_id, "mod-known");
        assert!(a.mods[0].enabled);
        assert_eq!(a.mods[1].mod_id, "mod-missing");
        assert!(!a.mods[1].enabled);
        assert!(a.active);
        assert!(sets.iter().any(|s| s.name == "Official B"));

        let second = service.import_official_once(&game).unwrap();
        assert!(second.already_done);
        assert_eq!(second.imported, 0);
        assert_eq!(service.list_for_game("ck3").unwrap().len(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deletes_and_no_active_are_respected_on_refresh() {
        let root = temp_root("local-import-respect");
        let game = temp_game(&root);
        create_two_official(&game.user_data_dir.join("launcher-v2.sqlite"), "off-a");
        let store = Store::open(root.join("app")).unwrap();
        let service = PlaySetService::from_store(root.join("app"), store.clone());
        service.import_official_once(&game).unwrap();

        let sets = service.list_for_game("ck3").unwrap();
        let b = sets.iter().find(|s| s.name == "Official B").unwrap().clone();
        store.repos().playsets.delete("ck3", &b.id).unwrap();
        service.clear_active("ck3").unwrap();
        assert!(service.get_active_for_game("ck3").unwrap().is_none());

        let again = service.import_official_once(&game).unwrap();
        assert!(again.already_done);
        let after = service.list_for_game("ck3").unwrap();
        assert_eq!(after.len(), 1);
        assert!(service.get_active_for_game("ck3").unwrap().is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_source_is_not_marked_done_and_later_ready_imports() {
        let root = temp_root("local-import-missing");
        let game = temp_game(&root);
        let store = Store::open(root.join("app")).unwrap();
        let service = PlaySetService::from_store(root.join("app"), store.clone());

        let missing = service.import_official_once(&game).unwrap();
        assert_eq!(missing.status, "missing");
        assert!(!missing.already_done);
        assert_eq!(service.list_for_game("ck3").unwrap().len(), 0);

        create_two_official(&game.user_data_dir.join("launcher-v2.sqlite"), "off-b");
        let ready = service.import_official_once(&game).unwrap();
        assert_eq!(ready.status, "ready");
        assert_eq!(ready.imported, 2);
        assert_eq!(service.list_for_game("ck3").unwrap().len(), 2);
        let _ = fs::remove_dir_all(&root);
    }
}