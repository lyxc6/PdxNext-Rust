//! Steam Workshop publishing contracts.
//!
//! The Mod Studio page uploads through a one-shot Steam host child. These
//! tests lock the parts that can be checked without touching an account:
//! the request that reaches the child, the rejection of payloads Steam would
//! refuse, and the failure reports the child writes when Steam is not
//! reachable. No test here submits an item.

use pdxnext_rust::contracts::{ErrorKind, ModDraft, ModLocalization};
use pdxnext_rust::mod_studio::publish::{run_publish_host_verb, PUBLISH_VERB};
use pdxnext_rust::mod_studio::{build_publish_request, publish_draft_to_steam};
use pdxnext_rust::steam::host::RESULT_PREFIX;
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
            "pdxnext-workshop-publish-{}-{}-{}",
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

fn draft(root: &Path) -> ModDraft {
    let content = root.join("publish_probe");
    fs::create_dir_all(&content).expect("content dir");
    fs::write(content.join("cover.png"), b"png").expect("cover");
    ModDraft {
        game_id: "ck3".to_string(),
        folder_name: "publish_probe".to_string(),
        name: "发布探针".to_string(),
        version: "1.0.0".to_string(),
        supported_version: "1.15.*".to_string(),
        tags: vec!["Gameplay".to_string()],
        description: "描述".to_string(),
        path: content,
        picture: Some("cover.png".to_string()),
        workshop_id: None,
        visibility: "unlisted".to_string(),
        languages: vec![ModLocalization {
            language: "schinese".to_string(),
            title: "发布探针".to_string(),
            description: "描述".to_string(),
        }],
        attachments: Vec::new(),
        youtube_url: String::new(),
        published: false,
    }
}

fn report(line: &str) -> Value {
    let payload = line
        .trim()
        .strip_prefix(RESULT_PREFIX)
        .expect("result prefix");
    serde_json::from_str(payload).expect("report json")
}

#[test]
fn publish_request_carries_every_field_the_host_child_needs() {
    let temp = TempDir::new();
    let request = build_publish_request(&draft(temp.path())).expect("publish request");

    assert_eq!(request.app_id, 1158310);
    assert_eq!(request.title, "发布探针");
    assert_eq!(request.visibility, 3, "unlisted is the third Steam visibility");
    assert_eq!(request.tags, vec!["Gameplay".to_string()]);
    assert_eq!(request.localizations.len(), 1);
    assert_eq!(request.localizations[0].language, "schinese");
    assert!(Path::new(&request.content_path).is_dir());
    assert!(request
        .preview_path
        .as_deref()
        .expect("preview path")
        .ends_with("cover.png"));
    assert!(request.published_file_id.is_none());
}

#[test]
fn publish_request_keeps_a_bound_workshop_id_and_skips_english() {
    let temp = TempDir::new();
    let mut draft = draft(temp.path());
    draft.workshop_id = Some("123456789".to_string());
    draft.languages.push(ModLocalization {
        language: "english".to_string(),
        title: "Probe".to_string(),
        description: String::new(),
    });

    let request = build_publish_request(&draft).expect("publish request");
    assert_eq!(request.published_file_id, Some(123_456_789));
    assert_eq!(request.localizations.len(), 1, "english is never uploaded again");
}

#[test]
fn publish_request_rejects_payloads_steam_would_refuse() {
    let temp = TempDir::new();

    let mut no_cover = draft(temp.path());
    no_cover.picture = Some("missing.png".to_string());
    let error = build_publish_request(&no_cover).expect_err("missing cover");
    assert_eq!(error.kind, ErrorKind::InvalidData);

    let mut unknown_game = draft(temp.path());
    unknown_game.game_id = "not_a_game".to_string();
    let error = build_publish_request(&unknown_game).expect_err("unknown game");
    assert_eq!(error.kind, ErrorKind::InvalidData);

    let mut invalid_id = draft(temp.path());
    invalid_id.workshop_id = Some("not-a-number".to_string());
    let error = build_publish_request(&invalid_id).expect_err("invalid workshop id");
    assert_eq!(error.kind, ErrorKind::InvalidData);
}

#[test]
fn publish_entry_point_reports_invalid_payloads_before_reaching_steam() {
    let temp = TempDir::new();
    let mut unknown_game = draft(temp.path());
    unknown_game.game_id = "not_a_game".to_string();

    let error = publish_draft_to_steam(&unknown_game).expect_err("unknown game");
    assert_eq!(error.kind, ErrorKind::InvalidData);
}

#[test]
fn publish_host_child_reports_a_missing_request_file() {
    let line = run_publish_host_verb(Path::new("unused.dll"), Path::new("missing-request.json"));
    let report = report(&line);

    assert_eq!(report["ok"], Value::Bool(false));
    assert_eq!(report["code"], Value::String("badRequest".to_string()));
    assert!(report["publishedFileId"].is_null());
}

#[test]
fn publish_host_child_reports_a_missing_steam_library() {
    let temp = TempDir::new();
    let request = build_publish_request(&draft(temp.path())).expect("publish request");
    let request_path = temp.path().join("request.json");
    fs::write(
        &request_path,
        serde_json::to_vec_pretty(&request).expect("serialize request"),
    )
    .expect("write request");

    let line = run_publish_host_verb(&temp.path().join("missing.dll"), &request_path);
    let report = report(&line);

    assert_eq!(report["ok"], Value::Bool(false));
    assert_eq!(report["code"], Value::String("missingLibrary".to_string()));
}

#[test]
fn publish_host_verb_matches_the_dispatch_name() {
    assert_eq!(PUBLISH_VERB, "workshop_publish");
}

#[test]
fn publish_request_rejects_preview_size_count_and_text_limits() {
    let temp = TempDir::new();
    let mut empty = draft(temp.path());
    let content = temp.path().join("publish_probe");
    fs::write(content.join("empty.png"), []).expect("empty preview");
    empty.attachments = vec![PathBuf::from("empty.png")];
    assert_eq!(
        build_publish_request(&empty).expect_err("empty preview").kind,
        ErrorKind::InvalidData
    );

    let mut huge = draft(temp.path());
    fs::write(content.join("huge.png"), vec![0u8; 1024 * 1024]).expect("huge preview");
    huge.attachments = vec![PathBuf::from("huge.png")];
    assert_eq!(
        build_publish_request(&huge).expect_err("large preview").kind,
        ErrorKind::InvalidData
    );

    let mut many = draft(temp.path());
    for index in 0..9 {
        fs::write(content.join(format!("p{index}.png")), b"png").expect("preview");
    }
    many.attachments = (0..9).map(|index| PathBuf::from(format!("p{index}.png"))).collect();
    assert_eq!(
        build_publish_request(&many).expect_err("too many previews").kind,
        ErrorKind::InvalidData
    );

    let mut long_title = draft(temp.path());
    long_title.name = "汉".repeat(43);
    assert_eq!(
        build_publish_request(&long_title).expect_err("title bytes").kind,
        ErrorKind::InvalidData
    );

    let mut long_desc = draft(temp.path());
    long_desc.description = "a".repeat(8001);
    assert_eq!(
        build_publish_request(&long_desc).expect_err("description bytes").kind,
        ErrorKind::InvalidData
    );
}

#[test]
fn ownership_gate_and_verify_mode_never_update_without_owned_item() {
    use pdxnext_rust::mod_studio::publish::{
        workshop_ownership, OwnedWorkshopItem, WorkshopOwnership,
    };
    let temp = TempDir::new();
    let mut bound = draft(temp.path());
    bound.workshop_id = Some("42".to_string());
    let request = build_publish_request(&bound).expect("request");
    assert_eq!(request.published_file_id, Some(42));
    assert!(!request.verify_only);
    assert!(WorkshopOwnership::Unbound.allows_update());
    let item = OwnedWorkshopItem {
        published_file_id: 42,
        title: "发布探针".into(),
        tags: vec![],
        visibility: 1,
        owner_steam_id: 76_561_198_370_719_182,
        creator_app_id: 1_158_310,
        time_updated: 1,
    };
    assert_eq!(
        workshop_ownership(76_561_198_370_719_182, 1_158_310, Some(&item)),
        WorkshopOwnership::Owned
    );
    assert_eq!(
        workshop_ownership(1, 1_158_310, Some(&item)),
        WorkshopOwnership::OtherAccount
    );
    assert_eq!(
        workshop_ownership(76_561_198_370_719_182, 529_340, Some(&item)),
        WorkshopOwnership::OtherApp
    );
    assert!(!WorkshopOwnership::OtherAccount.allows_update());
    assert!(!WorkshopOwnership::OtherApp.allows_update());
    assert!(!WorkshopOwnership::Unverified.allows_update());
    // Ownership checks validate the same positive numeric id before touching Steam.
    let invalid = pdxnext_rust::mod_studio::verify_workshop_ownership("ck3", "not-an-id");
    assert_eq!(invalid.expect_err("invalid id").kind, ErrorKind::InvalidData);
}
