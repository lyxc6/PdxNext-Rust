//! Paradox Mods publish contracts. These checks never create or update an
//! online item: the SDK path runs only against host-side validation errors.

use pdxnext_rust::contracts::{ModDraft, ModLocalization};
use pdxnext_rust::mod_studio::paradox_publish::{
    self, ParadoxDependency, ParadoxDependencyKind, ParadoxPublishPayload,
    ParadoxPublishPreflight, ParadoxPublishRequest, ParadoxPublishSettings,
};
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
            "pdxnext-paradox-publish-{}-{sequence}",
            std::process::id()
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

fn draft(root: &Path) -> ModDraft {
    let draft = root.join("publish_probe");
    fs::create_dir_all(draft.join(".metadata")).expect("draft dir");
    fs::write(draft.join("descriptor.mod"), b"name=\"Probe\"").expect("content");
    fs::write(draft.join("thumbnail.png"), b"png").expect("thumbnail");
    fs::write(draft.join("screen-one.png"), b"png").expect("screenshot");
    ModDraft {
        game_id: "ck3".to_string(),
        folder_name: "publish_probe".to_string(),
        name: "发布探针".to_string(),
        version: "1.2.0".to_string(),
        supported_version: "1.15.*".to_string(),
        tags: vec!["Gameplay".to_string()],
        description: "完整描述".to_string(),
        path: draft,
        picture: Some("thumbnail.png".to_string()),
        workshop_id: None,
        visibility: "public".to_string(),
        languages: vec![ModLocalization {
            language: "schinese".to_string(),
            title: "发布探针".to_string(),
            description: "完整描述".to_string(),
        }],
        attachments: Vec::new(),
        youtube_url: String::new(),
        published: false,
    }
}

fn payload(preflight: &ParadoxPublishPreflight) -> ParadoxPublishPayload {
    serde_json::from_str(&preflight.payload_json).expect("payload json")
}

#[test]
fn first_publish_reuses_draft_media_and_records_paradox_metadata() {
    let temp = TempDir::new();
    let source = draft(temp.path());
    let settings = ParadoxPublishSettings::default();
    let preview = paradox_publish::preflight(&source, &settings).expect("preflight");

    assert!(preview.can_publish, "{:?}", preview.warnings);
    assert!(!preview.update);
    assert_eq!(preview.mod_id, None);
    let thumbnail = source.path.join("thumbnail.png").canonicalize().expect("canonical thumbnail");
    assert_eq!(preview.thumbnail.as_deref(), Some(thumbnail.as_path()));
    assert_eq!(preview.screenshots, vec!["screen-one.png".to_string()]);
    let payload = payload(&preview);
    assert_eq!(payload.title, "发布探针");
    assert_eq!(payload.user_mod_version, "1.2.0");
    assert_eq!(payload.recommended_game_version, "1.15.*");
    assert_eq!(payload.screenshot_files, vec!["screen-one.png".to_string()]);
    assert_eq!(payload.mod_id, None);
    let request = paradox_publish::build_transport_request(&preview, "account", "token", Vec::new())
        .expect("transport request");
    assert_eq!(request.action, "publish");
    assert_eq!(request.publish.wip_guid, paradox_publish::wip_guid(&source.path));
    assert_eq!(request.publish.mod_id, None);
}

#[test]
fn update_carries_id_changelog_dependencies_and_new_version() {
    let temp = TempDir::new();
    let source = draft(temp.path());
    let settings = ParadoxPublishSettings {
        mod_id: Some("76546".to_string()),
        changelog: "修复存档兼容。".to_string(),
        dependencies: vec![
            ParadoxDependency::mod_id("1234").unwrap(),
            ParadoxDependency::dlc("Royal Court").unwrap(),
        ],
        screenshot_files: vec!["screen-one.png".to_string()],
    };
    let preview = paradox_publish::preflight(&source, &settings).expect("preflight");

    assert!(preview.can_publish, "{:?}", preview.warnings);
    assert!(preview.update);
    assert_eq!(preview.mod_id, Some(76546));
    assert_eq!(preview.changelog, "修复存档兼容。");
    assert_eq!(preview.dependencies.len(), 2);
    assert_eq!(preview.dependencies[0].kind, ParadoxDependencyKind::Mod);
    let payload = payload(&preview);
    assert_eq!(payload.mod_id, Some(76546));
    assert_eq!(payload.dependencies.len(), 2);
    assert_eq!(payload.user_mod_version, "1.2.0");
}

#[test]
fn settings_round_trip_under_isolated_draft_only() {
    let temp = TempDir::new();
    let source = draft(temp.path());
    let settings = ParadoxPublishSettings {
        mod_id: Some("76546".to_string()),
        changelog: "版本说明".to_string(),
        dependencies: vec![ParadoxDependency::mod_id("1234").unwrap()],
        screenshot_files: vec!["screen-one.png".to_string()],
    };
    settings.save(&source.path).expect("save");
    let loaded = ParadoxPublishSettings::load(&source.path).expect("load");
    assert_eq!(loaded, settings);
}

#[test]
fn draft_attachment_images_are_reused_as_flat_screenshots() {
    let temp = TempDir::new();
    let mut source = draft(temp.path());
    let attachment_dir = source.path.join("_attachments");
    fs::create_dir_all(&attachment_dir).expect("attachment dir");
    let attachment = attachment_dir.join("screen-attached.jpg");
    fs::write(&attachment, b"jpeg").expect("attachment screenshot");
    source.attachments = vec![PathBuf::from("_attachments/screen-attached.jpg")];

    let preview = paradox_publish::preflight(&source, &ParadoxPublishSettings::default())
        .expect("preflight");

    assert!(preview.can_publish, "{:?}", preview.warnings);
    assert_eq!(
        preview.screenshots,
        vec![
            "screen-attached.jpg".to_string(),
            "screen-one.png".to_string()
        ]
    );
    let payload = payload(&preview);
    assert_eq!(payload.screenshot_files, preview.screenshots);
    assert!(payload.screenshot_files.iter().all(|name| !name.contains('\\') && !name.contains('/')));
}

#[test]
fn preflight_blocks_missing_cover_or_screenshot_and_bad_dependency() {
    let temp = TempDir::new();
    let source = draft(temp.path());
    let settings = ParadoxPublishSettings {
        screenshot_files: vec!["missing.png".to_string()],
        dependencies: vec![ParadoxDependency {
            kind: ParadoxDependencyKind::Mod,
            id: Some(0),
            display_name: String::new(),
            version: String::new(),
        }],
        ..Default::default()
    };
    let preview = paradox_publish::preflight(&source, &settings).expect("preflight");
    assert!(!preview.can_publish);
    assert!(preview.warnings.iter().any(|item| item.contains("missing.png")));
    assert!(preview.warnings.iter().any(|item| item.contains("依赖")));
    assert!(paradox_publish::build_transport_request(&preview, "account", "token", Vec::new()).is_err());
}

#[test]
fn unstable_or_unsupported_games_do_not_build_requests() {
    let temp = TempDir::new();
    let mut source = draft(temp.path());
    source.game_id = "unknown_game".to_string();
    let error = paradox_publish::preflight(&source, &ParadoxPublishSettings::default())
        .expect_err("unsupported game");
    assert_eq!(error.kind, pdxnext_rust::contracts::ErrorKind::Unsupported);

    let mut bad_id = draft(temp.path());
    bad_id.name = String::new();
    let _ = bad_id;
    assert!(ParadoxPublishSettings {
        mod_id: Some("-1".to_string()),
        ..Default::default()
    }.mod_id_number().is_err());
}

#[test]
fn invalid_request_is_rejected_before_host_or_account_state() {
    let temp = TempDir::new();
    let source = draft(temp.path());
    let preview = paradox_publish::preflight(&source, &ParadoxPublishSettings::default())
        .expect("preflight");
    let request = ParadoxPublishRequest {
        action: "publish".to_string(),
        account_id: "synthetic-account".to_string(),
        session_token: "synthetic-token".to_string(),
        receipts: Vec::new(),
        upload_root: temp.path().join("upload").to_string_lossy().to_string(),
        publish: ParadoxPublishPayload {
            wip_guid: "bad".to_string(),
            content_path: String::new(),
            title: String::new(),
            description: String::new(),
            recommended_game_version: String::new(),
            user_mod_version: String::new(),
            mod_id: None,
            tags: Vec::new(),
            thumbnail_file: String::new(),
            screenshot_files: Vec::new(),
            dependencies: Vec::new(),
            changelog: String::new(),
        },
    };
    let root = temp.path().join("sdk-root");
    let result = paradox_publish::run_host(&request, "ck3", &root, &mut |_| {});
    let error = result.expect_err("invalid request is rejected");
    assert_eq!(error.kind, pdxnext_rust::contracts::ErrorKind::InvalidData);
}
