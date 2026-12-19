use pdxnext_rust::game::{ensure_demo_user_dir, load, set_enabled};
use pdxnext_rust::model::{GameError, ModId};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempUserDir {
    path: PathBuf,
}

impl TempUserDir {
    fn new() -> Self {
        let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pdxnext-qa-{}-{}-{}",
            std::process::id(),
            sequence,
            now_nanos()
        ));
        if path.exists() {
            fs::remove_dir_all(&path).expect("remove stale QA temp dir");
        }
        fs::create_dir_all(&path).expect("create QA temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempUserDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos()
}

fn repo_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name)
}

fn copy_fixture(name: &str) -> TempUserDir {
    let target = TempUserDir::new();
    copy_tree(&repo_fixture(name), target.path());
    target
}

fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).expect("create copy destination");
    for entry in fs::read_dir(source).expect("read fixture source") {
        let entry = entry.expect("fixture entry");
        let target = destination.join(entry.file_name());
        if entry.file_type().expect("fixture entry type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy fixture file");
        }
    }
}

fn read_config(dir: &Path) -> String {
    fs::read_to_string(dir.join("dlc_load.json")).expect("read config")
}

fn write_config(dir: &Path, content: &str) {
    fs::write(dir.join("dlc_load.json"), content).expect("write config");
}

fn has_title(snapshot: &pdxnext_rust::model::Snapshot, wanted: &str) -> bool {
    snapshot.rows.iter().any(|row| row.title == wanted)
}

#[test]
fn initial_load_reads_small_fixture_and_preserves_unknown_entries() {
    let dir = copy_fixture("small");
    let snapshot = load(dir.path()).expect("load small fixture");

    assert_eq!(snapshot.rows.len(), 3, "all descriptors should appear");
    assert_eq!(snapshot.enabled_count(), 2, "two descriptors start enabled");
    assert!(
        has_title(&snapshot, "华夏风云录"),
        "Chinese title must be read"
    );
    assert!(snapshot.revision.exists);
    assert!(!snapshot.read_only, "fixture has a config file");

    let config = read_config(dir.path());
    assert!(config.contains("mod/unknown_extra.mod"));
    assert!(config.contains("disabled_dlc"));
}

#[test]
fn enable_disable_repeat_and_reopen_readback() {
    let dir = copy_fixture("small");
    let first = load(dir.path()).expect("initial load");
    let id = first
        .rows
        .iter()
        .find(|row| row.title == "Clean Borders Atlas")
        .map(|row| row.id.clone())
        .expect("my_mod descriptor");

    let enabled = set_enabled(dir.path(), &id, true, first.revision).expect("enable");
    assert!(
        enabled
            .rows
            .iter()
            .find(|row| row.id == id)
            .expect("enabled row")
            .enabled
    );
    assert_ne!(
        enabled.revision, first.revision,
        "enable must change revision"
    );

    let config_after_enable = read_config(dir.path());
    assert!(config_after_enable.contains("mod/my_mod.mod"));
    let modified_after_enable = fs::metadata(dir.path().join("dlc_load.json"))
        .expect("config metadata")
        .modified()
        .expect("modified time");
    std::thread::sleep(std::time::Duration::from_millis(40));

    let repeated = set_enabled(dir.path(), &id, true, enabled.revision).expect("repeat enable");
    assert_eq!(
        repeated.revision, enabled.revision,
        "same-state operation must not rewrite the file"
    );
    assert_eq!(read_config(dir.path()), config_after_enable);
    assert_eq!(
        fs::metadata(dir.path().join("dlc_load.json"))
            .expect("config metadata")
            .modified()
            .expect("modified time"),
        modified_after_enable,
        "same-state operation must not write the file"
    );

    let disabled = set_enabled(dir.path(), &id, false, repeated.revision).expect("disable");
    assert!(
        !disabled
            .rows
            .iter()
            .find(|row| row.id == id)
            .expect("disabled row")
            .enabled
    );
    assert!(!read_config(dir.path()).contains("mod/my_mod.mod"));

    let reopened = load(dir.path()).expect("reopen readback");
    assert_eq!(reopened.revision, disabled.revision);
    assert!(
        !reopened
            .rows
            .iter()
            .find(|row| row.id == id)
            .expect("reopened row")
            .enabled
    );
    assert!(
        reopened
            .rows
            .iter()
            .find(|row| row.id.as_str() == "mod/ugc_1234567890.mod")
            .expect("other enabled mod")
            .enabled
    );
}

#[test]
fn writes_preserve_unrelated_keys_values_and_order() {
    let dir = copy_fixture("small");
    let original = read_config(dir.path());
    let first = load(dir.path()).expect("load");
    let id = first.rows[0].id.clone();
    let target_enabled = !first.rows[0].enabled;

    let updated = set_enabled(dir.path(), &id, target_enabled, first.revision).expect("write");

    assert_eq!(updated.rows.len(), first.rows.len());
    let final_config = read_config(dir.path());
    let original_json: serde_json::Value = serde_json::from_str(&original).expect("original JSON");
    let final_json: serde_json::Value = serde_json::from_str(&final_config).expect("final JSON");

    assert_eq!(original_json["disabled_dlc"], final_json["disabled_dlc"]);
    assert_eq!(
        original_json["future_setting"],
        final_json["future_setting"]
    );
    assert_eq!(
        original_json["future_setting"]["keep_order"], final_json["future_setting"]["keep_order"],
        "array order must not be changed"
    );

    let original_mods = original_json["enabled_mods"]
        .as_array()
        .expect("original enabled_mods array");
    let final_mods = final_json["enabled_mods"]
        .as_array()
        .expect("final enabled_mods array");
    assert_eq!(original_mods.len(), 3);
    assert!(final_mods
        .iter()
        .any(|value| value == "mod/unknown_extra.mod"));
    if target_enabled {
        assert!(final_mods.last().expect("non-empty") == &serde_json::json!(id.as_str()));
    } else {
        let kept: Vec<_> = original_mods
            .iter()
            .filter(|value| *value != &serde_json::json!(id.as_str()))
            .collect();
        assert_eq!(final_mods, &kept.into_iter().cloned().collect::<Vec<_>>());
    }
}

#[test]
fn malformed_config_is_never_overwritten() {
    let dir = TempUserDir::new();
    fs::create_dir_all(dir.path().join("mod")).expect("create mod dir");
    let broken = "{ this is not json }\n";
    write_config(dir.path(), broken);

    let error = load(dir.path()).expect_err("malformed config must fail");
    assert!(
        matches!(error, GameError::InvalidConfig { .. }),
        "unexpected error: {error}"
    );
    assert_eq!(read_config(dir.path()), broken, "broken bytes kept");

    let id = ModId::new("ugc_any.mod");
    let write_error = set_enabled(
        dir.path(),
        &id,
        true,
        pdxnext_rust::model::Revision::from_bytes(Some(broken.as_bytes())),
    )
    .expect_err("write must refuse malformed config");
    assert!(
        matches!(write_error, GameError::InvalidConfig { .. }),
        "unexpected write error: {write_error}"
    );
    assert_eq!(read_config(dir.path()), broken);
}

#[test]
fn wrong_enabled_mods_type_is_invalid_config() {
    let dir = TempUserDir::new();
    fs::create_dir_all(dir.path().join("mod")).expect("create mod dir");
    let invalid = "{\"enabled_mods\":\"not-an-array\"}";
    write_config(dir.path(), invalid);

    let error = load(dir.path()).expect_err("wrong field type must fail");
    assert!(matches!(error, GameError::InvalidConfig { .. }), "{error}");
    assert_eq!(read_config(dir.path()), invalid);
}

#[test]
fn external_modification_is_detected_before_save() {
    let dir = copy_fixture("small");
    let first = load(dir.path()).expect("load");
    let id = first.rows[0].id.clone();

    let mut edited: serde_json::Value =
        serde_json::from_str(&read_config(dir.path())).expect("valid fixture JSON");
    edited["external"] = serde_json::json!(true);
    write_config(
        dir.path(),
        &serde_json::to_string_pretty(&edited).expect("serialize external edit"),
    );
    let error = set_enabled(dir.path(), &id, !first.rows[0].enabled, first.revision)
        .expect_err("stale revision must conflict");
    assert!(matches!(error, GameError::Conflict { .. }), "{error}");
}

#[test]
fn missing_config_in_live_dir_is_read_only_and_refuses_writes() {
    let dir = TempUserDir::new();
    fs::create_dir_all(dir.path().join("mod")).expect("create mod dir");
    fs::write(
        dir.path().join("mod").join("local.mod"),
        "version=\"1\"\nname=\"Local Mod\"\n",
    )
    .expect("write descriptor");

    let snapshot = load(dir.path()).expect("load missing config");
    assert!(
        snapshot.read_only,
        "live dir without config must be read-only"
    );
    assert_eq!(snapshot.rows.len(), 1);
    assert!(!snapshot.revision.exists);
    assert!(!dir.path().join("dlc_load.json").exists());

    let error = set_enabled(dir.path(), &snapshot.rows[0].id, true, snapshot.revision)
        .expect_err("read-only dir must refuse writes");
    assert!(
        matches!(
            error,
            GameError::SaveFailed { .. } | GameError::InvalidConfig { .. }
        ),
        "unexpected read-only error: {error}"
    );
    assert!(!dir.path().join("dlc_load.json").exists());
}

#[test]
fn descriptor_parse_error_keeps_row_visible() {
    let dir = copy_fixture("malformed");
    let snapshot = load(dir.path()).expect("malformed descriptor must not fail whole load");
    assert_eq!(snapshot.rows.len(), 2, "both descriptors remain visible");

    let bad = snapshot
        .rows
        .iter()
        .find(|row| row.id.as_str() == "mod/bad_quote.mod")
        .expect("bad descriptor row");
    assert!(bad.problem.is_some(), "bad descriptor carries a problem");

    let good = snapshot
        .rows
        .iter()
        .find(|row| row.title == "Good Neighbour")
        .expect("good descriptor row");
    assert!(good.problem.is_none());
}

#[test]
fn missing_user_dir_is_path_error() {
    let dir = TempUserDir::new();
    let missing = dir.path().join("does-not-exist");
    let error = load(&missing).expect_err("missing user dir must fail");
    assert!(matches!(error, GameError::Path { .. }), "{error}");
}

#[test]
fn missing_mod_dir_yields_empty_snapshot() {
    let dir = TempUserDir::new();
    write_config(dir.path(), "{\"enabled_mods\":[]}");

    let snapshot = load(dir.path()).expect("missing mod dir yields empty list");
    assert!(snapshot.rows.is_empty());
    assert!(snapshot.revision.exists);
    assert!(!snapshot.read_only);
}

#[test]
fn unknown_mod_id_is_rejected() {
    let dir = copy_fixture("small");
    let first = load(dir.path()).expect("load");
    let before = read_config(dir.path());

    let error = set_enabled(
        dir.path(),
        &ModId::new("mod/not-scanned.mod"),
        true,
        first.revision,
    )
    .expect_err("unscanned id must fail");
    assert!(matches!(error, GameError::UnknownMod { .. }), "{error}");
    assert_eq!(read_config(dir.path()), before);
}

#[test]
fn replacement_failure_preserves_original_and_cleans_temp() {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use std::os::windows::ffi::OsStrExt;

        #[link(name = "kernel32")]
        extern "system" {
            fn CreateFileW(
                file_name: *const u16,
                desired_access: u32,
                share_mode: u32,
                security_attributes: *const c_void,
                creation_disposition: u32,
                flags_and_attributes: u32,
                template_file: *mut c_void,
            ) -> *mut c_void;
            fn CloseHandle(object: *mut c_void) -> i32;
        }

        struct Handle(*mut c_void);
        impl Drop for Handle {
            fn drop(&mut self) {
                assert_ne!(unsafe { CloseHandle(self.0) }, 0);
            }
        }

        const GENERIC_READ: u32 = 0x8000_0000;
        const FILE_SHARE_READ: u32 = 0x1;
        const OPEN_EXISTING: u32 = 3;
        const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;

        let dir = copy_fixture("small");
        let original = read_config(dir.path());
        let first = load(dir.path()).expect("load");
        let id = first.rows[0].id.clone();
        let target_enabled = !first.rows[0].enabled;

        // Share reads only: the game can still read/revision-check the target,
        // but ReplaceFileW cannot delete/replace it while this handle is open.
        let config_wide: Vec<u16> = dir
            .path()
            .join("dlc_load.json")
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        let raw_handle = unsafe {
            CreateFileW(
                config_wide.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(
            raw_handle,
            usize::MAX as *mut c_void,
            "failed to open config lock handle"
        );
        let _lock = Handle(raw_handle);

        let result = set_enabled(dir.path(), &id, target_enabled, first.revision);

        assert!(
            matches!(&result, Err(GameError::SaveFailed { .. })),
            "{result:?}"
        );
        assert_eq!(
            read_config(dir.path()),
            original,
            "original bytes preserved"
        );
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .expect("list dir after failed replace")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".dlc_load.json.") && name.ends_with(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files left behind: {leftovers:?}"
        );
    }
}

#[test]
fn demo_user_dir_is_idempotent_and_keeps_user_state() {
    let dir = TempUserDir::new();
    ensure_demo_user_dir(dir.path()).expect("init demo");
    let first = load(dir.path()).expect("load demo");
    assert!(!first.rows.is_empty(), "demo must contain at least one mod");
    assert!(first.revision.exists);
    assert!(!first.read_only);

    let id = first.rows[0].id.clone();
    let wanted = !first.rows[0].enabled;
    let updated = set_enabled(dir.path(), &id, wanted, first.revision).expect("demo toggle");

    ensure_demo_user_dir(dir.path()).expect("re-init demo must be idempotent");
    let reopened = load(dir.path()).expect("reload demo");
    assert_eq!(
        reopened.revision, updated.revision,
        "demo state survives restart"
    );
    assert_eq!(
        reopened
            .rows
            .iter()
            .find(|row| row.id == id)
            .expect("demo row")
            .enabled,
        wanted
    );
}

#[test]
fn large_fixture_with_1000_mods_loads_and_toggles() {
    let dir = TempUserDir::new();
    let mod_dir = dir.path().join("mod");
    fs::create_dir_all(&mod_dir).expect("create large mod dir");
    let mut enabled = Vec::new();
    for index in 1..=1000u32 {
        let file_name = format!("ugc_{}.mod", 9000000000u64 + u64::from(index));
        let descriptor = format!(
            "version=\"1\"\ntags={{\n\t\"Gameplay\"\n}}\nname=\"Benchmark Mod {index}\"\npath=\"mod/ugc_{}\"\n",
            9000000000u64 + u64::from(index)
        );
        fs::write(mod_dir.join(&file_name), descriptor).expect("write large descriptor");
        if index % 10 == 0 {
            enabled.push(format!("mod/{file_name}"));
        }
    }
    let config = serde_json::json!({
        "enabled_mods": enabled,
        "unrelated": { "order": [3, 2, 1], "flag": true }
    });
    write_config(
        dir.path(),
        &serde_json::to_string_pretty(&config).expect("serialize large config"),
    );

    let started = std::time::Instant::now();
    let snapshot = load(dir.path()).expect("load 1,000 mods");
    let elapsed = started.elapsed();
    assert_eq!(snapshot.rows.len(), 1000);
    assert_eq!(snapshot.enabled_count(), 100);
    eprintln!("load of 1,000 descriptors took {elapsed:?}");

    let target = snapshot
        .rows
        .iter()
        .find(|row| !row.enabled)
        .expect("a disabled mod")
        .id
        .clone();
    let updated =
        set_enabled(dir.path(), &target, true, snapshot.revision).expect("enable one of 1,000");
    assert_eq!(updated.enabled_count(), 101);
    let disk: serde_json::Value =
        serde_json::from_str(&read_config(dir.path())).expect("parse updated large config");
    let entries = disk["enabled_mods"].as_array().expect("enabled_mods array");
    assert_eq!(entries.len(), 101);
    assert_eq!(
        entries.last().expect("last entry"),
        &serde_json::json!(target.as_str())
    );
    assert_eq!(disk["unrelated"]["order"], serde_json::json!([3, 2, 1]));
    assert_eq!(disk["unrelated"]["flag"], serde_json::json!(true));
}
