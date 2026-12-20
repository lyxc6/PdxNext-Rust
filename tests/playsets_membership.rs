//! Plan B local Mod-library domain: membership lookup and batch append.

use pdxnext_rust::contracts::{Capabilities, ErrorKind, GameInstallation};
use pdxnext_rust::games;
use pdxnext_rust::games::loadfile;
use pdxnext_rust::playsets::PlaySetService;
use pdxnext_rust::store::Store;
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
            "pdxnext-plan-b-{name}-{}-{sequence}-{stamp}",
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

fn service(root: &Path) -> (Store, PlaySetService) {
    let data_root = root.join("app");
    let store = Store::open(&data_root).unwrap();
    let service = PlaySetService::from_store(data_root, store.clone());
    (store, service)
}

fn fixture_game(root: &Path, id: &str, exe: &Path) -> GameInstallation {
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
        format_version: "0".to_string(),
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

fn ids(service: &PlaySetService, playset_id: &str) -> Vec<String> {
    service
        .get(playset_id)
        .unwrap()
        .mods
        .into_iter()
        .map(|item| item.mod_id)
        .collect()
}

#[test]
fn membership_query_is_game_scoped_and_counts_disabled_members() {
    let temp = TempDir::new("membership-query");
    let (_store, service) = service(temp.path());
    let ck3_enabled = service.create("ck3", "CK3 Enabled").unwrap();
    let ck3_disabled = service.create("ck3", "CK3 Disabled").unwrap();
    let hoi4 = service.create("hoi4", "HOI4").unwrap();
    service.add_mod(&ck3_enabled.id, "mod/ugc_100.mod").unwrap();
    service.add_mod(&ck3_disabled.id, "mod/ugc_100.mod").unwrap();
    service
        .set_mod_enabled(&ck3_disabled.id, "mod/ugc_100.mod", false)
        .unwrap();
    service.add_mod(&hoi4.id, "mod/ugc_100.mod").unwrap();

    let memberships = service
        .playset_memberships_for_mod("ck3", " MOD/UGC_100.MOD ")
        .unwrap();
    assert_eq!(memberships.len(), 2);
    assert!(memberships.iter().all(|item| item.game_id == "ck3"));
    assert!(memberships
        .iter()
        .any(|item| item.playset_id == ck3_enabled.id && item.enabled));
    assert!(memberships
        .iter()
        .any(|item| item.playset_id == ck3_disabled.id && !item.enabled));

    let hoi4_memberships = service
        .playset_memberships_for_mod("hoi4", "mod/ugc_100.mod")
        .unwrap();
    assert_eq!(hoi4_memberships.len(), 1);
    assert_eq!(hoi4_memberships[0].playset_id, hoi4.id);

    assert!(service.playset_memberships_for_mod("ck3", "   ").is_err());
    assert!(service.playset_memberships_for_mod("", "mod/ugc_100.mod").is_err());
}

#[test]
fn append_batch_dedupes_mixed_input_and_preserves_order_and_disabled_members() {
    let temp = TempDir::new("membership-append");
    let (store, service) = service(temp.path());
    let set = service.create("ck3", "Target").unwrap();
    service
        .add_mods(&set.id, &["mod/a.mod".into(), "mod/b.mod".into()])
        .unwrap();
    service.set_mod_enabled(&set.id, "mod/b.mod", false).unwrap();
    store
        .repos()
        .playsets
        .set_active("ck3", &set.id)
        .unwrap();

    let outcome = service
        .append_mods_to_playset(
            "ck3",
            &set.id,
            &[
                "mod/c.mod".into(),
                "mod/a.mod".into(),
                "MOD/C.MOD".into(),
                "mod/b.mod".into(),
                "MOD/A.MOD".into(),
                "mod/d.mod".into(),
            ],
        )
        .unwrap();

    assert_eq!(outcome.added, vec!["mod/c.mod", "mod/d.mod"]);
    assert_eq!(
        outcome.already_present,
        vec!["mod/a.mod", "mod/b.mod"]
    );
    assert_eq!(outcome.duplicates_ignored, 2);
    assert!(!outcome.no_op);
    assert_eq!(
        ids(&service, &set.id),
        vec!["mod/a.mod", "mod/b.mod", "mod/c.mod", "mod/d.mod"]
    );
    let after = service.get(&set.id).unwrap();
    assert!(after.mods[0].enabled);
    assert!(!after.mods[1].enabled, "disabled member must stay disabled");
    assert!(after.mods[2].enabled);
    assert!(after.mods[3].enabled);
    assert!(after.active, "append must not change activation");
    assert_eq!(
        after.mods.iter().map(|item| item.position).collect::<Vec<_>>(),
        vec![0, 1, 2, 3]
    );
}

#[test]
fn append_all_present_is_a_no_op_without_side_effects() {
    let temp = TempDir::new("membership-noop");
    let (_store, service) = service(temp.path());
    let set = service.create("ck3", "Target").unwrap();
    service
        .append_mods_to_playset("ck3", &set.id, &["mod/a.mod".into(), "mod/b.mod".into()])
        .unwrap();
    let before = service.get(&set.id).unwrap();

    let outcome = service
        .append_mods_to_playset(
            "ck3",
            &set.id,
            &["mod/b.mod".into(), "MOD/A.MOD".into(), "mod/a.mod".into()],
        )
        .unwrap();

    assert!(outcome.no_op);
    assert!(outcome.added.is_empty());
    assert_eq!(outcome.already_present.len(), 2);
    assert_eq!(outcome.existing(), 2);
    assert_eq!(service.get(&set.id).unwrap(), before);
}

#[test]
fn append_rejects_cross_game_target_without_writing() {
    let temp = TempDir::new("membership-cross-game");
    let (_store, service) = service(temp.path());
    let set = service.create("ck3", "Target").unwrap();
    service.add_mod(&set.id, "mod/a.mod").unwrap();
    let before = service.get(&set.id).unwrap();

    let error = service
        .append_mods_to_playset("hoi4", &set.id, &["mod/b.mod".into()])
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotFound);
    assert_eq!(service.get(&set.id).unwrap(), before);
}

#[test]
fn append_rejects_missing_target() {
    let temp = TempDir::new("membership-missing");
    let (_store, service) = service(temp.path());
    let error = service
        .append_mods_to_playset("ck3", "ps-missing", &["mod/a.mod".into()])
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotFound);
}

#[test]
fn append_keeps_game_load_configuration_bytes_unchanged() {
    let temp = TempDir::new("membership-loadfile");
    let game = fixture_game(temp.path(), "hoi4", Path::new("unused.exe"));
    let load_path = loadfile::load_file_path(&game);
    let before = b"{\n  \"enabled_mods\": [\"mod/original.mod\"]\n}\n";
    write(&load_path, before);

    let (_store, service) = service(temp.path());
    let set = service.create("hoi4", "Target").unwrap();
    let outcome = service
        .append_mods_to_playset("hoi4", &set.id, &["mod/new.mod".into()])
        .unwrap();

    assert_eq!(outcome.added, vec!["mod/new.mod"]);
    assert_eq!(fs::read(&load_path).unwrap(), before.to_vec());
    assert!(service
        .list_for_game("hoi4")
        .unwrap()
        .iter()
        .all(|playset| !playset.active));
}

#[test]
fn append_rolls_back_when_playset_validation_rejects_the_store() {
    let temp = TempDir::new("membership-rollback");
    let (_store, service) = service(temp.path());
    let set = service.create("ck3", "Target").unwrap();
    service.add_mod(&set.id, "mod/a.mod").unwrap();
    let before = service.get(&set.id).unwrap();

    // Inject a second set with the same name behind the service's back. The
    // next mutate must fail validation and leave the target untouched.
    let connection =
        rusqlite::Connection::open(temp.path().join("app").join("pdxnext.sqlite")).unwrap();
    connection
        .execute(
            "INSERT INTO playsets
                (game_id, playset_id, name, is_active, load_order, created_at, updated_at)
             VALUES ('ck3', 'ps-duplicate-name', 'Target', 0, 99, 0, '0')",
            [],
        )
        .unwrap();
    drop(connection);

    let error = service
        .append_mods_to_playset("ck3", &set.id, &["mod/b.mod".into()])
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidData);
    assert_eq!(service.get(&set.id).unwrap(), before);
    assert!(service
        .get(&set.id)
        .unwrap()
        .mods
        .iter()
        .all(|item| item.mod_id != "mod/b.mod"));
}