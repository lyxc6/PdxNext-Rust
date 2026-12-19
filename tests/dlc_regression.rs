//! DLC regressions for the product page's data path:
//! Victoria 3 metadata-only descriptors, error recovery and reopen read-back.

use pdxnext_rust::contracts::{Capabilities, GameInstallation, SupportLevel};
use pdxnext_rust::dlc::{scan_dlc, set_dlc_enabled};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pdxnext-dlc-regression-{}-{}-{unique}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn game(id: &str, format_version: &str, root: &Path) -> GameInstallation {
    let install = root.join("install");
    let user = root.join("user");
    let dlc = install.join("game").join("dlc");
    fs::create_dir_all(&dlc).expect("dlc dir");
    fs::create_dir_all(&user).expect("user dir");
    GameInstallation {
        id: id.to_string(),
        raw_game_id: id.to_string(),
        display_name: id.to_string(),
        version: "1.0".to_string(),
        raw_version: "1.0".to_string(),
        install_root: install.clone(),
        launcher_settings_path: install.join("launcher-settings.json"),
        user_data_dir: user,
        exe_path: install.join("game.exe"),
        exe_args: Vec::new(),
        format_version: format_version.to_string(),
        support: SupportLevel::Full,
        capabilities: Capabilities::for_game(id, SupportLevel::Full),
        app_id: None,
        theme_file: None,
        dlc_path: dlc,
        mod_path: install.join("mod"),
        discovery_source: "test".to_string(),
        missing: false,
    }
}

fn write(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("parent dir");
    }
    fs::write(path, text).expect("write fixture");
}

#[test]
fn vic3_metadata_only_dlcs_are_scanned_toggled_and_read_back() {
    let temp = TempDir::new();
    let game = game("victoria3", "1.1", &temp.0);
    let load_path = game.user_data_dir.join("content_load.json");
    write(
        &load_path,
        r#"{"disabledDLC": [], "enabledMods": [], "enabledUGC": [], "sentinel": {"keep": [3, 2, 1]}}"#,
    );
    // A legacy descriptor for the first DLC: metadata must not duplicate it.
    write(
        &game
            .dlc_path
            .join("dlc001")
            .join("dlc001.dlc.json"),
        r#"{
  "id": {"paradox": "dlc001", "steam": "4314659"},
  "displayName": {"en": "Legacy Descriptor"},
  "description": {"en": "Already on disk"},
  "thirdPartyContent": false
}"#,
    );
    write(
        &game
            .dlc_path
            .join("dlc_metadata")
            .join("vic3_dlc_metadata.txt"),
        "# Victoria 3 1.15 descriptors\n\
         dlc001 = { name = \"Duplicate Of Descriptor\" steam_id = \"4314659\" type = minor }\n\
         dlc020 = { name = \"State and Revolution\" steam_id = \"4314660\" type = major priority = 8 }\n\
         dlc021 = { name = \"Trade Winds\" steam_id = \"4314661\" type = minor }\n",
    );
    // A file in another metadata schema must be ignored as a whole.
    write(
        &game
            .dlc_path
            .join("dlc_metadata")
            .join("other_schema.txt"),
        "localisation = { key = \"dlc_title\" value = \"Not A DLC\" }\n",
    );

    let entries = scan_dlc(&game).expect("scan metadata dlcs");
    let ids: Vec<&str> = entries.iter().map(|entry| entry.id.as_str()).collect();
    assert_eq!(ids, vec!["dlc001", "dlc020", "dlc021"], "disk descriptor wins, metadata fills the rest");
    let metadata = entries.iter().find(|entry| entry.id == "dlc020").expect("dlc020");
    assert_eq!(metadata.name, "State and Revolution");
    assert_eq!(metadata.steam_id.as_deref(), Some("4314660"));
    assert_eq!(metadata.relative_path, "dlc_metadata/dlc020");
    assert!(metadata.manageable, "metadata blocks carry a pops_id and can be toggled");

    let after_disable = set_dlc_enabled(&game, "dlc020", false).expect("disable metadata dlc");
    assert!(!after_disable.iter().find(|entry| entry.id == "dlc020").unwrap().enabled);
    let reopened: Value =
        serde_json::from_str(&fs::read_to_string(&load_path).unwrap()).expect("load json");
    assert_eq!(reopened["disabledDLC"], serde_json::json!([{"paradoxAppId": "dlc020"}]));
    assert_eq!(reopened["sentinel"], serde_json::json!({"keep": [3, 2, 1]}));

    let reopened_entries = scan_dlc(&game).expect("reopen scan");
    assert!(!reopened_entries.iter().find(|entry| entry.id == "dlc020").unwrap().enabled);
    assert!(reopened_entries.iter().find(|entry| entry.id == "dlc021").unwrap().enabled);

    let after_enable = set_dlc_enabled(&game, "4314660", true).expect("enable by steam id");
    assert!(after_enable.iter().find(|entry| entry.id == "dlc020").unwrap().enabled);
    let reopened: Value =
        serde_json::from_str(&fs::read_to_string(&load_path).unwrap()).expect("load json");
    assert_eq!(reopened["disabledDLC"], serde_json::json!([]));
    assert_eq!(reopened["sentinel"], serde_json::json!({"keep": [3, 2, 1]}));
}

#[test]
fn broken_load_file_reports_error_untouched_and_recovers_after_fix() {
    let temp = TempDir::new();
    let game = game("ck3", "0", &temp.0);
    write(
        &game.dlc_path.join("ck3_dlc001").join("ck3_dlc001.dlc"),
        "name = \"Fate of Iberia\"\npops_id = \"ck3_dlc001\"\nsteam_id = \"1591810\"\n",
    );
    let load_path = game.user_data_dir.join("dlc_load.json");
    write(&load_path, "{ broken");
    let broken = fs::read(&load_path).unwrap();

    assert!(scan_dlc(&game).is_err(), "a malformed load file must not invent enable state");
    assert!(set_dlc_enabled(&game, "ck3_dlc001", false).is_err());
    assert_eq!(fs::read(&load_path).unwrap(), broken, "failed reads never rewrite the file");

    write(
        &load_path,
        r#"{"disabled_dlcs": [], "enabled_mods": [], "sentinel": "keep-me"}"#,
    );
    let entries = scan_dlc(&game).expect("scan after repairing the load file");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, "ck3_dlc001");
    assert!(entries[0].enabled);

    let disabled = set_dlc_enabled(&game, "ck3_dlc001", false).expect("disable");
    assert!(!disabled[0].enabled);
    let reopened = scan_dlc(&game).expect("reopen after disable");
    assert!(!reopened[0].enabled, "disabled state survives a fresh scan");
    let raw: Value = serde_json::from_str(&fs::read_to_string(&load_path).unwrap()).unwrap();
    assert_eq!(raw["disabled_dlcs"], serde_json::json!(["ck3_dlc001"]));
    assert_eq!(raw["sentinel"], "keep-me");

    let enabled = set_dlc_enabled(&game, "ck3_dlc001", true).expect("enable");
    assert!(enabled[0].enabled);
    let reopened = scan_dlc(&game).expect("reopen after enable");
    assert!(reopened[0].enabled);
    let raw: Value = serde_json::from_str(&fs::read_to_string(&load_path).unwrap()).unwrap();
    assert_eq!(raw["disabled_dlcs"], serde_json::json!([]));
    assert_eq!(raw["sentinel"], "keep-me");
}
