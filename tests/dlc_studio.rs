use pdxnext_rust::contracts::{
    Capabilities, ErrorKind, GameInstallation, ModLocalization, SupportLevel,
};
use pdxnext_rust::dlc::{
    apply_patch, apply_patch_confirmed, patch_status, restore_patch, scan_dlc, set_dlc_enabled,
    DlcPatchState,
};
use pdxnext_rust::mod_studio::{
    bind_workshop_id, create_draft, descriptor_family, list_drafts, load_draft, package_draft,
    preview_publish, publish_draft, save_draft, CreateModDraftRequest, ModDescriptorFamily,
};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pdxnext-dlc-studio-test-{}-{}-{}",
            std::process::id(),
            sequence,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        fs::create_dir_all(&path).expect("create temp dir");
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

fn repo_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("full")
        .join(relative)
}

fn make_game(
    id: &str,
    format_version: &str,
    install_root: &Path,
    mod_path: &Path,
    dlc_path: &Path,
    user_data_dir: &Path,
    app_id: Option<u32>,
) -> GameInstallation {
    GameInstallation {
        id: id.to_string(),
        raw_game_id: id.to_string(),
        display_name: id.to_string(),
        version: "1.0".to_string(),
        raw_version: "1.0".to_string(),
        install_root: install_root.to_path_buf(),
        launcher_settings_path: install_root.join("launcher-settings.json"),
        user_data_dir: user_data_dir.to_path_buf(),
        exe_path: install_root.join("game.exe"),
        exe_args: Vec::new(),
        format_version: format_version.to_string(),
        support: SupportLevel::Full,
        capabilities: Capabilities::for_game(id, SupportLevel::Full),
        app_id,
        theme_file: None,
        dlc_path: dlc_path.to_path_buf(),
        mod_path: mod_path.to_path_buf(),
        discovery_source: "test".to_string(),
        missing: false,
    }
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

fn studio_game(
    id: &str,
    format_version: &str,
    mod_root: &Path,
    temp: &TempDir,
) -> GameInstallation {
    let install = temp.path().join("install");
    let user = temp.path().join("user");
    fs::create_dir_all(&install).expect("install dir");
    fs::create_dir_all(&user).expect("user dir");
    fs::create_dir_all(mod_root).expect("mod root");
    make_game(
        id,
        format_version,
        &install,
        mod_root,
        &install.join("dlc"),
        &user,
        None,
    )
}

#[test]
fn scan_v0_dlc_and_toggle_through_dlc_load_json() {
    let temp = TempDir::new();
    let user = temp.path().join("user");
    let mods = temp.path().join("mod");
    let library = temp.path().join("SteamLibrary");
    let install = library
        .join("steamapps")
        .join("common")
        .join("Crusader Kings III");
    fs::create_dir_all(&user).unwrap();
    fs::create_dir_all(&mods).unwrap();
    fs::create_dir_all(&install).unwrap();
    fs::write(
        library.join("steamapps").join("appmanifest_1158310.acf"),
        r#""AppState"
{
  "appid" "1158310"
  "name" "Crusader Kings III"
  "installdir" "Crusader Kings III"
  "StateFlags" "4"
  "InstalledDepots"
  {
    "1158311" { "manifest" "1" "size" "10" }
  }
}"#,
    )
    .unwrap();
    let dlc_path = repo_path("dlc/legacy");
    fs::write(
        user.join("dlc_load.json"),
        r#"{
  "disabled_dlcs": ["ck3_dlc001_preorder"],
  "enabled_mods": ["mod/keep_me.mod"],
  "future_key": {"keep": [3, 2, 1]}
}
"#,
    )
    .unwrap();
    let game = make_game("ck3", "0", &install, &mods, &dlc_path, &user, Some(1158310));

    let entries = scan_dlc(&game).expect("scan v0 dlc");
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.id, "ck3_dlc001_preorder");
    assert_eq!(entry.pops_id, "ck3_dlc001_preorder");
    assert_eq!(entry.name, "Garments of the Holy Roman Empire");
    assert_eq!(entry.steam_id.as_deref(), Some("1296730"));
    assert_eq!(entry.relative_path, "dlc001_preorder/dlc001_preorder.dlc");
    assert!(entry.thumbnail_path.as_ref().expect("thumb").is_file());
    assert!(entry
        .thumbnail_path
        .as_ref()
        .unwrap()
        .ends_with("thumbnail.png"));
    assert!(!entry.enabled);
    assert!(entry.manageable);
    assert!(!entry.third_party);
    assert_eq!(entry.owned, None, "manifest absent must remain unknown");
    assert_eq!(entry.content_state, "files_present");

    let enabled = set_dlc_enabled(&game, "ck3_dlc001_preorder", true).expect("enable dlc");
    assert!(enabled[0].enabled);
    let config: Value =
        serde_json::from_str(&fs::read_to_string(user.join("dlc_load.json")).unwrap()).unwrap();
    assert_eq!(config["disabled_dlcs"], serde_json::json!([]));
    assert_eq!(
        config["enabled_mods"],
        serde_json::json!(["mod/keep_me.mod"])
    );
    assert_eq!(config["future_key"]["keep"], serde_json::json!([3, 2, 1]));

    let disabled = set_dlc_enabled(&game, "ck3_dlc001_preorder", false).expect("disable dlc");
    assert!(!disabled[0].enabled);
    let reopened = scan_dlc(&game).expect("reopen dlc");
    assert!(!reopened[0].enabled);
    let config: Value =
        serde_json::from_str(&fs::read_to_string(user.join("dlc_load.json")).unwrap()).unwrap();
    assert_eq!(
        config["disabled_dlcs"],
        serde_json::json!(["ck3_dlc001_preorder"])
    );
    let error = set_dlc_enabled(&game, "not-a-dlc", true).expect_err("unknown dlc");
    assert_eq!(error.kind, ErrorKind::NotFound);
}

#[test]
fn scan_v1_json_prefers_json_skips_bad_and_preserves_load_fields() {
    let temp = TempDir::new();
    let user = temp.path().join("user");
    let mods = temp.path().join("mod");
    let install = temp.path().join("install");
    fs::create_dir_all(&user).unwrap();
    fs::create_dir_all(&mods).unwrap();
    fs::create_dir_all(&install).unwrap();
    let dlc_path = repo_path("dlc/json");
    fs::write(
        user.join("content_load.json"),
        r#"{
  "disabledDLC": [{"paradoxAppId": "dlc001_preorder"}],
  "enabledMods": [],
  "enabledUGC": [],
  "future_key": {"keep_order": [3, 2, 1]}
}
"#,
    )
    .unwrap();
    let game = make_game(
        "victoria3",
        "1.1",
        &install,
        &mods,
        &dlc_path,
        &user,
        Some(529340),
    );
    let entries = scan_dlc(&game).expect("scan v1 dlc");
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<Vec<_>>(),
        vec!["dlc001_preorder", "eu5_d010"],
        "bad JSON skipped and duplicate .dlc ignored"
    );
    let first = &entries[0];
    assert_eq!(first.name, "Victoria II Remastered Soundtrack");
    assert_eq!(
        first.description,
        "Victoria 3: Victoria II Remastered Soundtrack"
    );
    assert_eq!(first.steam_id.as_deref(), Some("2071470"));
    assert_eq!(
        first.relative_path,
        "dlc001_preorder/dlc001_preorder.dlc.json"
    );
    assert!(!first.enabled);
    assert!(first.manageable);
    assert!(!first.third_party);
    assert!(first
        .thumbnail_path
        .as_ref()
        .unwrap()
        .ends_with("thumbnail.png"));

    let eu5 = &entries[1];
    assert_eq!(eu5.id, "eu5_d010");
    assert_eq!(eu5.pops_id, "eu5_d010");
    assert_eq!(eu5.name, "Sacred Sites");
    assert_eq!(eu5.steam_id.as_deref(), Some("3450999"));
    assert_eq!(eu5.description, "Flat EU5-style descriptor fixture.");
    assert!(eu5.enabled);
    assert!(eu5
        .thumbnail_path
        .as_ref()
        .unwrap()
        .ends_with("thumbnail.dds"));

    let enabled = set_dlc_enabled(&game, "dlc001_preorder", true).expect("enable v1 dlc");
    assert!(enabled[0].enabled);
    let config: Value =
        serde_json::from_str(&fs::read_to_string(user.join("content_load.json")).unwrap()).unwrap();
    assert_eq!(config["disabledDLC"], serde_json::json!([]));
    assert_eq!(
        config["future_key"]["keep_order"],
        serde_json::json!([3, 2, 1])
    );

    let disabled = set_dlc_enabled(&game, "dlc001_preorder", false).expect("disable v1 dlc");
    assert!(!disabled[0].enabled);
    let config: Value =
        serde_json::from_str(&fs::read_to_string(user.join("content_load.json")).unwrap()).unwrap();
    assert_eq!(
        config["disabledDLC"],
        serde_json::json!([{"paradoxAppId": "dlc001_preorder"}])
    );
}

#[test]
fn scan_dlc_falls_back_to_legacy_and_handles_unsupported_playsets() {
    let temp = TempDir::new();
    let user = temp.path().join("user");
    let mods = temp.path().join("mod");
    let install = temp.path().join("install");
    let dlc_dir = temp.path().join("dlc");
    fs::create_dir_all(&user).unwrap();
    fs::create_dir_all(&mods).unwrap();
    fs::create_dir_all(&install).unwrap();
    fs::create_dir_all(dlc_dir.join("good")).unwrap();
    fs::write(dlc_dir.join("good").join("bad.dlc.json"), "{ broken").unwrap();
    fs::write(
        dlc_dir.join("good").join("good.dlc"),
        "name=\"Legacy Fallback\"\nsteam_id=\"11\"\npops_id=\"legacy_fallback\"\nthumbnail=\"thumb.png\"\n",
    )
    .unwrap();
    fs::write(dlc_dir.join("good").join("thumb.png"), "thumb").unwrap();
    fs::write(
        user.join("content_load.json"),
        r#"{"disabledDLC": [], "enabledMods": [], "enabledUGC": []}"#,
    )
    .unwrap();
    let mut game = make_game(
        "victoria3",
        "1.1",
        &install,
        &mods,
        &dlc_dir,
        &user,
        Some(529340),
    );
    let entries = scan_dlc(&game).expect("fallback scan");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, "legacy_fallback");
    assert_eq!(entries[0].name, "Legacy Fallback");
    assert!(entries[0].enabled);

    game.id = "eu5".to_string();
    game.raw_game_id = "eu5".to_string();
    game.format_version = "2".to_string();
    let playset_entries = scan_dlc(&game).expect("playset dlc scan");
    assert!(!playset_entries.is_empty());
    assert!(playset_entries.iter().all(|entry| !entry.manageable));
    let error = set_dlc_enabled(&game, &playset_entries[0].id, false)
        .expect_err("playset-managed DLC cannot be toggled directly");
    assert_eq!(error.kind, ErrorKind::Unsupported);

    game.id = "cities_skylines_2".to_string();
    game.raw_game_id = "cities_skylines_2".to_string();
    game.format_version = "1".to_string();
    assert!(scan_dlc(&game).expect("cs2 scan").is_empty());
}

#[test]
fn manifest_depot_marks_content_installed_but_unknown_ownership_stays_none() {
    let temp = TempDir::new();
    let library = temp.path().join("SteamLibrary");
    let install = library.join("steamapps").join("common").join("Victoria 3");
    let user = temp.path().join("user");
    let mods = temp.path().join("mod");
    fs::create_dir_all(&install).unwrap();
    fs::create_dir_all(&user).unwrap();
    fs::create_dir_all(&mods).unwrap();
    fs::write(
        library.join("steamapps").join("appmanifest_529340.acf"),
        r#""AppState"
{
  "appid" "529340"
  "name" "Victoria 3"
  "installdir" "Victoria 3"
  "StateFlags" "4"
  "InstalledDepots"
  {
    "529341" { "manifest" "1" "size" "10" }
    "2071471" { "manifest" "2" "size" "20" "dlcappid" "2071470" }
  }
}"#,
    )
    .unwrap();
    fs::write(
        user.join("content_load.json"),
        r#"{"disabledDLC": [], "enabledMods": [], "enabledUGC": []}"#,
    )
    .unwrap();
    let game = make_game(
        "victoria3",
        "1.1",
        &install,
        &mods,
        &repo_path("dlc/json"),
        &user,
        Some(529340),
    );
    let entries = scan_dlc(&game).expect("scan with manifest");
    let installed = entries
        .iter()
        .find(|entry| entry.id == "dlc001_preorder")
        .unwrap();
    assert_eq!(installed.owned, Some(true));
    assert_eq!(installed.content_state, "steam_installed");
    let other = entries.iter().find(|entry| entry.id == "eu5_d010").unwrap();
    assert_eq!(
        other.owned, None,
        "no manifest evidence must not invent ownership"
    );
    assert_eq!(other.content_state, "files_present");
}

#[test]
fn patch_applies_with_confirmation_and_restores_the_exact_original_bytes() {
    if !pdxnext_rust::dlc::patch::patch_assets_available() {
        eprintln!("skip: DLC patch assets are not installed");
        return;
    }
    let temp = TempDir::new();
    let install = temp.path().join("install");
    let mods = temp.path().join("mod");
    let user = temp.path().join("user");
    fs::create_dir_all(&install).unwrap();
    fs::create_dir_all(&mods).unwrap();
    fs::create_dir_all(&user).unwrap();
    let api = install.join("steam_api64.dll");
    let backup = install.join("steam_api64_o.dll");
    let ini = install.join("cream_api.ini");
    let original = b"original-steam-bytes-for-current-game";
    fs::write(&api, original).unwrap();
    let game = make_game(
        "victoria3",
        "1.1",
        &install,
        &mods,
        &install.join("dlc"),
        &user,
        Some(529340),
    );
    let status = patch_status(&game);
    assert!(status.supported);
    assert_eq!(status.state, DlcPatchState::UnverifiedVersion);
    assert!(!status.loader_present);
    assert!(!status.backup_present);
    assert_eq!(apply_patch(&game).unwrap_err().kind, ErrorKind::Conflict);
    assert_eq!(
        fs::read(&api).unwrap(),
        original,
        "unconfirmed apply writes nothing"
    );

    let applied = apply_patch_confirmed(&game).expect("confirmed apply");
    assert_eq!(applied.state, DlcPatchState::Patched);
    assert!(applied.loader_present);
    assert!(applied.backup_present);
    assert!(applied.configured);
    assert!(applied.can_revert);
    assert!(applied.patched_files.contains(&api));
    assert!(applied.patched_files.contains(&ini));
    assert_eq!(applied.backups, vec![backup.clone()]);
    assert_eq!(fs::read(&backup).unwrap(), original);
    let configured = fs::read_to_string(&ini).unwrap();
    assert!(configured.starts_with("; PdxNext"));
    assert!(configured.contains("appid = 529340"));
    assert!(configured.contains("4314660 = Victoria 3: State and Revolution - Immersion Pack"));

    let again = apply_patch_confirmed(&game).expect("idempotent re-apply");
    assert_eq!(again.state, DlcPatchState::Patched);
    assert_eq!(fs::read(&backup).unwrap(), original);

    let restored = restore_patch(&game).expect("restore");
    assert_eq!(restored.state, DlcPatchState::UnverifiedVersion);
    assert_eq!(fs::read(&api).unwrap(), original);
    assert!(!backup.exists());
    assert!(!ini.exists());

    let empty_install = temp.path().join("empty-install");
    fs::create_dir_all(&empty_install).unwrap();
    let mut empty_game = game.clone();
    empty_game.install_root = empty_install;
    empty_game.exe_path = empty_game.install_root.join("game.exe");
    let empty_status = patch_status(&empty_game);
    assert!(!empty_status.supported);
    assert!(empty_status.patched_files.is_empty());
}

#[test]
fn patch_never_replaces_a_third_party_loader_backup_or_unmarked_config() {
    if !pdxnext_rust::dlc::patch::patch_assets_available() {
        eprintln!("skip: DLC patch assets are not installed");
        return;
    }
    let temp = TempDir::new();
    let install = temp.path().join("install");
    fs::create_dir_all(&install).unwrap();
    let api = install.join("steam_api64.dll");
    let backup = install.join("steam_api64_o.dll");
    let ini = install.join("cream_api.ini");
    fs::write(&api, b"third-party-loader").unwrap();
    fs::write(&backup, b"third-party-backup").unwrap();
    fs::write(&ini, b"; user config\n[steam]\nappid = 1\n").unwrap();
    let game = make_game(
        "victoria3",
        "1.1",
        &install,
        &temp.path().join("mod"),
        &install.join("dlc"),
        &temp.path().join("user"),
        Some(529340),
    );
    let status = patch_status(&game);
    assert_eq!(status.state, DlcPatchState::PatchedOther);
    assert!(!status.can_apply);
    assert_eq!(
        apply_patch_confirmed(&game).unwrap_err().kind,
        ErrorKind::Conflict
    );
    assert_eq!(fs::read(&api).unwrap(), b"third-party-loader");
    assert_eq!(fs::read(&backup).unwrap(), b"third-party-backup");
    assert_eq!(
        fs::read(&ini).unwrap(),
        b"; user config\n[steam]\nappid = 1\n"
    );
    assert_eq!(restore_patch(&game).unwrap_err().kind, ErrorKind::Conflict);
    assert_eq!(fs::read(&backup).unwrap(), b"third-party-backup");
    assert_eq!(
        fs::read(&ini).unwrap(),
        b"; user config\n[steam]\nappid = 1\n"
    );

    let empty_install = temp.path().join("empty-install");
    fs::create_dir_all(&empty_install).unwrap();
    let mut empty_game = game.clone();
    empty_game.install_root = empty_install;
    empty_game.exe_path = empty_game.install_root.join("game.exe");
    let empty_status = patch_status(&empty_game);
    assert!(!empty_status.supported);
    assert!(empty_status.patched_files.is_empty());
}

#[test]
fn create_legacy_draft_preview_bind_and_reload_end_to_end() {
    let temp = TempDir::new();
    let mod_root = temp.path().join("mod");
    let game = studio_game("ck3", "0", &mod_root, &temp);
    let attachment = temp.path().join("attached-notes.txt");
    fs::write(&attachment, "attachment fixture").unwrap();
    let request = CreateModDraftRequest {
        folder_name: "custom_legacy".to_string(),
        name: "New Legacy Draft".to_string(),
        version: "1.2.3".to_string(),
        supported_version: "1.16.*".to_string(),
        tags: vec![
            "Gameplay".to_string(),
            "Gameplay".to_string(),
            " Overhaul ".to_string(),
        ],
        description: "A draft description".to_string(),
        thumbnail_source: None,
        visibility: "unlisted".to_string(),
        languages: vec![ModLocalization {
            language: "schinese".to_string(),
            title: "中文标题".to_string(),
            description: "中文描述".to_string(),
        }],
        attachments: vec![attachment.clone()],
        youtube_url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_string(),
    };
    let draft = create_draft(&game, &request).expect("create legacy draft");
    let stored_attachment = PathBuf::from("_attachments/attached-notes.txt");
    assert_eq!(draft.name, "New Legacy Draft");
    assert_eq!(draft.tags, vec!["Gameplay", "Overhaul"]);
    assert_eq!(draft.visibility, "unlisted");
    assert_eq!(draft.attachments, vec![stored_attachment.clone()]);
    assert_eq!(draft.picture.as_deref(), Some("thumbnail.png"));
    assert_eq!(draft.workshop_id, None);
    assert!(!draft.published);

    let target = mod_root.join("custom_legacy");
    let inner = target.join("descriptor.mod");
    let outer = mod_root.join("custom_legacy.mod");
    let thumbnail = target.join("thumbnail.png");
    assert!(inner.is_file() && outer.is_file() && thumbnail.is_file());
    assert!(target.join(".pdxnext-studio.json").is_file());
    assert!(!target.join(".metadata").join("metadata.json").exists());
    let inner_text = fs::read_to_string(&inner).unwrap();
    let outer_text = fs::read_to_string(&outer).unwrap();
    assert!(inner_text.contains("name=\"New Legacy Draft\""));
    assert!(inner_text.contains("version=\"1.2.3\""));
    assert!(inner_text.contains("supported_version=\"1.16.*\""));
    assert!(inner_text.contains("tags={\"Gameplay\" \"Overhaul\"}"));
    assert!(!inner_text.contains("\npath="));
    assert!(outer_text.contains("path=\""));
    assert!(outer_text.contains("/mod/custom_legacy\""));
    let png = fs::read(&thumbnail).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&png[16..20], &96u32.to_be_bytes());
    assert_eq!(&png[20..24], &96u32.to_be_bytes());

    let listed = list_drafts(&game).expect("list drafts");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].folder_name, "custom_legacy");
    let loaded = load_draft(&game, "custom_legacy").expect("load draft");
    assert_eq!(loaded.description, "A draft description");
    assert_eq!(loaded.languages, request.languages);
    assert_eq!(loaded.attachments, vec![stored_attachment.clone()]);
    assert_eq!(loaded.youtube_url, request.youtube_url);

    let preview = preview_publish(&loaded).expect("preview publish");
    assert!(preview.can_publish, "warnings: {:?}", preview.warnings);
    assert!(preview.warnings.is_empty(), "{:?}", preview.warnings);
    assert_eq!(preview.visibility, "unlisted");
    assert_eq!(preview.attachment_count, 1);
    assert!(preview.asset_count >= 3);
    let payload: Value = serde_json::from_str(&preview.payload_json).expect("payload JSON");
    assert_eq!(payload["appId"], 1158310);
    assert!(payload["publishedFileId"].is_null());
    assert_eq!(payload["visibility"], 3);
    assert_eq!(payload["tags"], serde_json::json!(["Gameplay", "Overhaul"]));
    assert_eq!(
        payload["previewVideoIds"],
        serde_json::json!(["dQw4w9WgXcQ"])
    );
    assert_eq!(payload["localizations"][0]["language"], "schinese");
    assert_eq!(payload["localizations"][0]["title"], "中文标题");
    assert!(Path::new(payload["attachmentPaths"][0].as_str().unwrap())
        .ends_with("_attachments/attached-notes.txt"));
    assert_eq!(payload["assetCount"], preview.asset_count);

    let bound = bind_workshop_id(&game, "custom_legacy", "2216623537").expect("bind id");
    assert_eq!(bound.workshop_id.as_deref(), Some("2216623537"));
    assert!(bound.published);
    let reopened = load_draft(&game, "custom_legacy").expect("reload bound draft");
    assert_eq!(reopened.workshop_id.as_deref(), Some("2216623537"));
    assert!(reopened.published);

    let duplicate = create_draft(&game, &request).expect_err("duplicate folder");
    assert_eq!(duplicate.kind, ErrorKind::Conflict);
}

#[test]
fn create_metadata_draft_v3_eu5_and_ascii_path_rule() {
    let temp = TempDir::new();
    let mod_root = temp.path().join("mod_v3");
    let game = studio_game("victoria3", "1.1", &mod_root, &temp);
    assert_eq!(descriptor_family(&game), ModDescriptorFamily::Metadata);
    let mut request = CreateModDraftRequest::new("v3_draft", "Victoria Draft");
    request.version = "2.1.0".to_string();
    request.supported_version = "1.9.*".to_string();
    request.tags = vec!["Economy".to_string(), "Fixes".to_string()];
    request.description = "V3 metadata description".to_string();
    request.visibility = "friends".to_string();
    let draft = create_draft(&game, &request).expect("create V3 draft");
    let target = mod_root.join("v3_draft");
    let metadata_path = target.join(".metadata").join("metadata.json");
    let thumbnail = target.join(".metadata").join("thumbnail.png");
    assert!(metadata_path.is_file());
    assert!(thumbnail.is_file());
    assert!(!mod_root.join("v3_draft.mod").exists());
    let metadata: Value =
        serde_json::from_str(&fs::read_to_string(&metadata_path).unwrap()).unwrap();
    assert_eq!(metadata["name"], "Victoria Draft");
    assert_eq!(metadata["id"], "");
    assert_eq!(metadata["version"], "2.1.0");
    assert_eq!(metadata["supported_game_version"], "1.9.*");
    assert_eq!(metadata["short_description"], "V3 metadata description");
    assert_eq!(metadata["picture"], "thumbnail.png");
    assert_eq!(metadata["tags"], serde_json::json!(["Economy", "Fixes"]));
    assert_eq!(metadata["relationships"], serde_json::json!([]));
    assert_eq!(
        metadata["game_custom_data"]["multiplayer_synchronized"],
        true
    );
    assert_eq!(draft.visibility, "friends");
    assert_eq!(draft.picture.as_deref(), Some("thumbnail.png"));
    let loaded = load_draft(&game, "v3_draft").expect("load V3 draft");
    assert_eq!(loaded.description, "V3 metadata description");
    assert_eq!(loaded.tags, vec!["Economy", "Fixes"]);

    let eu5_root = temp.path().join("mod_eu5");
    let eu5 = studio_game("eu5", "2", &eu5_root, &temp);
    assert_eq!(descriptor_family(&eu5), ModDescriptorFamily::Metadata);
    let eu5_draft = create_draft(&eu5, &CreateModDraftRequest::new("eu5_draft", "EU5 Draft"))
        .expect("create EU5 draft");
    assert_eq!(eu5_draft.folder_name, "eu5_draft");
    assert!(eu5_root
        .join("eu5_draft")
        .join(".metadata")
        .join("metadata.json")
        .is_file());

    let unicode_root = temp.path().join("中文路径");
    let unicode_game = studio_game("victoria3", "1.1", &unicode_root, &temp);
    let error = create_draft(
        &unicode_game,
        &CreateModDraftRequest::new("ascii_mod", "ASCII Rule"),
    )
    .expect_err("Victoria 3 non-ASCII target must be rejected");
    assert_eq!(error.kind, ErrorKind::InvalidData);
    assert!(error.message.contains("ASCII"));
}

#[test]
fn legacy_save_preserves_comments_unknown_keys_and_path() {
    let temp = TempDir::new();
    let mod_root = temp.path().join("mod");
    copy_tree(&repo_path("mod_studio/legacy/mod"), &mod_root);
    let game = studio_game("ck3", "0", &mod_root, &temp);
    let mut draft = load_draft(&game, "custom_legacy").expect("load legacy fixture");
    assert_eq!(draft.name, "Fixture Legacy Mod");
    assert_eq!(draft.version, "0.4.0");
    assert_eq!(draft.supported_version, "1.14.*");
    assert_eq!(draft.tags, vec!["Gameplay", "Old Tag"]);
    assert_eq!(draft.description, "Legacy fixture description");

    draft.name = "Updated Legacy Mod".to_string();
    draft.version = "1.0.0".to_string();
    draft.supported_version = "1.16.*".to_string();
    draft.tags = vec!["Economy".to_string(), "Fixes".to_string()];
    draft.description = "New legacy description".to_string();
    let saved = save_draft(&game, &draft).expect("save legacy draft");
    assert_eq!(saved.name, "Updated Legacy Mod");
    assert_eq!(saved.description, "New legacy description");
    assert_eq!(saved.tags, vec!["Economy", "Fixes"]);

    let outer = fs::read_to_string(mod_root.join("custom_legacy.mod")).unwrap();
    let inner = fs::read_to_string(mod_root.join("custom_legacy/descriptor.mod")).unwrap();
    assert!(outer.contains("# Outer descriptor comment must survive editing"));
    assert!(outer.contains("# inline name comment"));
    assert!(outer.contains("unknown_key=\"keep outer unknown\""));
    assert!(outer.contains("path=\"C:/Fixtures/Steam/workshop/content/1158310/custom_legacy\""));
    assert!(outer.contains("name = \"Updated Legacy Mod\""));
    assert!(outer.contains("version = \"1.0.0\""));
    assert!(outer.contains("supported_version=\"1.16.*\""));
    assert!(outer.contains("\"Economy\" \"Fixes\""));
    assert!(inner.contains("# Inner descriptor comment must survive editing"));
    assert!(inner.contains("# inline inner comment"));
    assert!(inner.contains("unknown_key=\"keep inner unknown\""));
    assert!(inner.contains("picture=\"thumbnail.png\""));
    assert!(!inner.contains("\npath="));
    let reopened = load_draft(&game, "custom_legacy").expect("reload legacy");
    assert_eq!(reopened.name, "Updated Legacy Mod");
    assert_eq!(reopened.version, "1.0.0");
    assert_eq!(reopened.tags, vec!["Economy", "Fixes"]);
}

#[test]
fn metadata_save_preserves_unknown_fields_and_rejects_corrupt_json() {
    let temp = TempDir::new();
    let mod_root = temp.path().join("mod");
    copy_tree(&repo_path("mod_studio/metadata/mod"), &mod_root);
    let game = studio_game("victoria3", "1.1", &mod_root, &temp);
    let mut draft = load_draft(&game, "custom_metadata").expect("load metadata fixture");
    assert_eq!(draft.name, "Fixture Metadata Mod");
    assert_eq!(draft.description, "Metadata fixture description");
    assert_eq!(draft.visibility, "friends");
    assert_eq!(draft.languages.len(), 1);
    assert_eq!(
        draft.youtube_url,
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
    );

    draft.name = "Updated Metadata Mod".to_string();
    draft.version = "2.0.0".to_string();
    draft.supported_version = "1.9.*".to_string();
    draft.tags = vec!["Economy".to_string(), "Fixes".to_string()];
    draft.description = "Updated metadata description".to_string();
    let saved = save_draft(&game, &draft).expect("save metadata draft");
    assert_eq!(saved.name, "Updated Metadata Mod");
    assert_eq!(saved.visibility, "friends");
    assert_eq!(saved.languages.len(), 1);
    assert_eq!(saved.youtube_url, draft.youtube_url);

    let metadata_path = mod_root
        .join("custom_metadata")
        .join(".metadata")
        .join("metadata.json");
    let raw = fs::read_to_string(&metadata_path).unwrap();
    assert!(raw.ends_with('\n') && !raw.contains("\r\n"));
    assert!(!raw.starts_with('\u{feff}'));
    let metadata: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(metadata["name"], "Updated Metadata Mod");
    assert_eq!(metadata["version"], "2.0.0");
    assert_eq!(metadata["supported_game_version"], "1.9.*");
    assert_eq!(
        metadata["short_description"],
        "Updated metadata description"
    );
    assert_eq!(metadata["tags"], serde_json::json!(["Economy", "Fixes"]));
    assert_eq!(metadata["id"], "12345");
    assert_eq!(
        metadata["relationships"],
        serde_json::json!([{"rel_type": "dependency", "id": "99"}])
    );
    assert_eq!(
        metadata["game_custom_data"]["multiplayer_synchronized"],
        true
    );
    assert_eq!(metadata["game_custom_data"]["unknown_nested"]["keep"], 7);
    assert_eq!(metadata["custom_key"], "keep me");

    let broken = "{ \"name\": \"Broken\", ";
    fs::write(&metadata_path, broken).unwrap();
    let sidecar_path = mod_root
        .join("custom_metadata")
        .join(".pdxnext-studio.json");
    let sidecar_before = fs::read(&sidecar_path).unwrap();
    let error = save_draft(&game, &saved).expect_err("corrupt metadata must reject save");
    assert_eq!(error.kind, ErrorKind::InvalidData);
    assert_eq!(fs::read_to_string(&metadata_path).unwrap(), broken);
    assert_eq!(fs::read(&sidecar_path).unwrap(), sidecar_before);
}

#[test]
fn publish_preview_enforces_utf8_limits_and_builds_extended_payload() {
    let temp = TempDir::new();
    let mod_root = temp.path().join("mod");
    let game = studio_game("ck3", "0", &mod_root, &temp);
    let draft = create_draft(
        &game,
        &CreateModDraftRequest::new("preview_mod", "Preview Draft"),
    )
    .expect("create draft");
    let valid = preview_publish(&draft).expect("valid preview");
    assert!(valid.can_publish, "{:?}", valid.warnings);
    assert_eq!(valid.visibility, "public");
    let payload: Value = serde_json::from_str(&valid.payload_json).unwrap();
    assert_eq!(payload["visibility"], 0);
    assert!(payload["localizations"].as_array().unwrap().is_empty());

    let mut too_long_title = draft.clone();
    too_long_title.name = "汉".repeat(43);
    let preview = preview_publish(&too_long_title).unwrap();
    assert!(!preview.can_publish);
    assert!(preview
        .warnings
        .iter()
        .any(|warning| warning.contains("128")));

    let mut too_long_description = draft.clone();
    too_long_description.description = "x".repeat(8_001);
    let preview = preview_publish(&too_long_description).unwrap();
    assert!(!preview.can_publish);
    assert!(preview
        .warnings
        .iter()
        .any(|warning| warning.contains("8000")));

    let mut invalid_visibility = draft.clone();
    invalid_visibility.visibility = "secret".to_string();
    let preview = preview_publish(&invalid_visibility).unwrap();
    assert!(!preview.can_publish);
    assert!(preview
        .warnings
        .iter()
        .any(|warning| warning.contains("可见性")));

    let mut missing_cover = draft.clone();
    missing_cover.picture = Some("does-not-exist.png".to_string());
    let preview = preview_publish(&missing_cover).unwrap();
    assert!(!preview.can_publish);
    assert!(preview
        .warnings
        .iter()
        .any(|warning| warning.contains("封面")));

    let mut extended = draft.clone();
    extended.youtube_url = "https://youtu.be/dQw4w9WgXcQ".to_string();
    extended.visibility = "private".to_string();
    extended.languages = (0..13)
        .map(|index| ModLocalization {
            language: format!("lang{index}"),
            title: format!("Title {index}"),
            description: format!("Description {index}"),
        })
        .chain(std::iter::once(ModLocalization {
            language: "english".to_string(),
            title: "English main".to_string(),
            description: "English description".to_string(),
        }))
        .collect();
    let preview = preview_publish(&extended).unwrap();
    assert!(preview.can_publish);
    assert!(preview
        .warnings
        .iter()
        .any(|warning| warning.contains("12")));
    let payload: Value = serde_json::from_str(&preview.payload_json).unwrap();
    assert_eq!(payload["visibility"], 2);
    assert_eq!(
        payload["previewVideoIds"],
        serde_json::json!(["dQw4w9WgXcQ"])
    );
    let localizations = payload["localizations"].as_array().unwrap();
    assert_eq!(
        localizations.len(),
        12,
        "English main locale is not duplicated"
    );
    assert!(!localizations
        .iter()
        .any(|entry| entry["language"] == "english"));
}

#[test]
fn package_draft_writes_valid_stored_zip_and_excludes_itself() {
    let temp = TempDir::new();
    let mod_root = temp.path().join("mod");
    let game = studio_game("ck3", "0", &mod_root, &temp);
    let attachment = temp.path().join("fixtures_attachment.txt");
    fs::write(&attachment, "attachment bytes").unwrap();
    let request = CreateModDraftRequest {
        folder_name: "package_mod".to_string(),
        name: "Package Me".to_string(),
        description: "Package description".to_string(),
        attachments: vec![attachment],
        ..CreateModDraftRequest::default()
    };
    let draft = create_draft(&game, &request).expect("create package draft");
    let output = draft.path.join("artifact.zip");
    let returned = package_draft(&draft, &output).expect("package draft");
    assert_eq!(returned, std::path::absolute(&output).unwrap());
    let first_bytes = fs::read(&output).expect("read zip");
    let first_entries = parse_zip_entries(&first_bytes);
    let names: Vec<&str> = first_entries.keys().map(String::as_str).collect();
    assert!(names.contains(&"package_mod.mod"));
    assert!(names.contains(&"package_mod/descriptor.mod"));
    assert!(names.contains(&"package_mod/thumbnail.png"));
    assert!(names.contains(&"package_mod/.pdxnext-studio.json"));
    assert!(names.contains(&"_attachments/fixtures_attachment.txt"));
    assert!(!names.contains(&"artifact.zip"));
    assert_eq!(
        first_entries["_attachments/fixtures_attachment.txt"],
        b"attachment bytes"
    );
    assert!(first_entries["package_mod/descriptor.mod"]
        .windows("name=\"Package Me\"".len())
        .any(|window| window == b"name=\"Package Me\""));

    package_draft(&draft, &output).expect("re-package over existing output");
    let second_entries = parse_zip_entries(&fs::read(&output).unwrap());
    assert!(!second_entries.contains_key("artifact.zip"));
    assert_eq!(second_entries.len(), first_entries.len());
}

#[test]
fn attachments_cannot_escape_the_draft_directory() {
    let temp = TempDir::new();
    let mod_root = temp.path().join("mod");
    let game = studio_game("ck3", "0", &mod_root, &temp);
    let draft = create_draft(
        &game,
        &CreateModDraftRequest::new("safe_attachments", "Safe Attachments"),
    )
    .expect("create draft");
    let outside = temp.path().join("private.txt");
    fs::write(&outside, "must not be packaged").unwrap();

    let mut tampered = draft.clone();
    tampered.attachments = vec![outside.clone()];
    let error = package_draft(&tampered, &draft.path.join("unsafe.zip")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Path);

    let sidecar_path = draft.path.join(".pdxnext-studio.json");
    let mut sidecar: Value =
        serde_json::from_str(&fs::read_to_string(&sidecar_path).unwrap()).unwrap();
    sidecar["attachments"] = serde_json::json!([outside.to_string_lossy()]);
    fs::write(
        &sidecar_path,
        serde_json::to_string_pretty(&sidecar).unwrap(),
    )
    .unwrap();
    let loaded = load_draft(&game, "safe_attachments").expect("load draft");
    assert!(
        loaded.attachments.is_empty(),
        "unsafe persisted attachments must be ignored"
    );
}

fn parse_zip_entries(bytes: &[u8]) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut entries = std::collections::BTreeMap::new();
    let mut offset = 0usize;
    while offset + 30 <= bytes.len() {
        let signature = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        if signature != 0x0403_4B50 {
            break;
        }
        let flags = u16::from_le_bytes(bytes[offset + 6..offset + 8].try_into().unwrap());
        assert_ne!(flags & 0x0800, 0, "UTF-8 name flag must be set");
        let method = u16::from_le_bytes(bytes[offset + 8..offset + 10].try_into().unwrap());
        assert_eq!(method, 0, "stored entries only");
        let crc = u32::from_le_bytes(bytes[offset + 14..offset + 18].try_into().unwrap());
        let compressed =
            u32::from_le_bytes(bytes[offset + 18..offset + 22].try_into().unwrap()) as usize;
        let uncompressed =
            u32::from_le_bytes(bytes[offset + 22..offset + 26].try_into().unwrap()) as usize;
        assert_eq!(compressed, uncompressed);
        let name_len =
            u16::from_le_bytes(bytes[offset + 26..offset + 28].try_into().unwrap()) as usize;
        let extra_len =
            u16::from_le_bytes(bytes[offset + 28..offset + 30].try_into().unwrap()) as usize;
        let name_start = offset + 30;
        let name_end = name_start + name_len;
        let data_start = name_end + extra_len;
        let data_end = data_start + compressed;
        assert!(data_end <= bytes.len());
        let name = String::from_utf8(bytes[name_start..name_end].to_vec()).unwrap();
        let data = bytes[data_start..data_end].to_vec();
        assert_eq!(crc, test_crc32(&data), "CRC mismatch for {name}");
        entries.insert(name, data);
        offset = data_end;
    }
    let end_signature = 0x0605_4B50u32.to_le_bytes();
    let end_offset = bytes
        .windows(4)
        .rposition(|window| window == end_signature)
        .expect("EOCD signature");
    let entries_count =
        u16::from_le_bytes(bytes[end_offset + 10..end_offset + 12].try_into().unwrap()) as usize;
    assert_eq!(entries_count, entries.len());
    let central_offset =
        u32::from_le_bytes(bytes[end_offset + 16..end_offset + 20].try_into().unwrap()) as usize;
    let central_size =
        u32::from_le_bytes(bytes[end_offset + 12..end_offset + 16].try_into().unwrap()) as usize;
    assert_eq!(
        central_offset, offset,
        "central directory starts after local entries"
    );
    assert_eq!(central_size, end_offset - central_offset);
    entries
}

fn test_crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

#[test]
fn unsupported_games_and_validation_edges_are_explicit() {
    let temp = TempDir::new();
    let cs2_root = temp.path().join("mod_cs2");
    let cs2 = studio_game("cities_skylines_2", "1", &cs2_root, &temp);
    assert_eq!(descriptor_family(&cs2), ModDescriptorFamily::Unsupported);
    let error = create_draft(&cs2, &CreateModDraftRequest::new("cs2_mod", "CS2 Mod"))
        .expect_err("unsupported family");
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert!(list_drafts(&cs2).expect("list unsupported").is_empty());

    let ck3_root = temp.path().join("mod_ck3");
    let ck3 = studio_game("ck3", "0", &ck3_root, &temp);
    for bad_folder in [
        "",
        "../escape",
        "bad/name",
        "-leading",
        "CON",
        "trailing.",
        &"a".repeat(65),
    ] {
        let error = create_draft(&ck3, &CreateModDraftRequest::new(bad_folder, "Bad"))
            .expect_err("invalid folder must fail");
        assert_eq!(error.kind, ErrorKind::InvalidData, "folder '{bad_folder}'");
    }
    let missing_name = create_draft(&ck3, &CreateModDraftRequest::new("valid_folder", "   "))
        .expect_err("empty name");
    assert_eq!(missing_name.kind, ErrorKind::InvalidData);
    let draft = create_draft(&ck3, &CreateModDraftRequest::new("valid_folder", "Valid"))
        .expect("create valid");
    assert_eq!(
        publish_draft(&draft).unwrap_err().kind,
        ErrorKind::Unsupported
    );
    assert_eq!(
        bind_workshop_id(&ck3, "valid_folder", "not-a-number")
            .unwrap_err()
            .kind,
        ErrorKind::InvalidData
    );
    assert_eq!(
        bind_workshop_id(&ck3, "valid_folder", "0")
            .unwrap_err()
            .kind,
        ErrorKind::InvalidData
    );
    let missing_package = package_draft(
        &pdxnext_rust::contracts::ModDraft {
            path: temp.path().join("missing-dir"),
            ..draft
        },
        &temp.path().join("out.zip"),
    )
    .expect_err("missing content dir");
    assert_eq!(missing_package.kind, ErrorKind::Path);
    assert!(temp.path().join("out.zip").exists() == false);
}
