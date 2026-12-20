//! Workshop browsing and Mod Studio page contracts.
//!
//! The UI layer renders these pages from the public `workshop` and
//! `mod_studio` APIs. These tests lock the exact behaviour the pages rely on:
//! real local scans, Workshop capability detection, and the
//! create → save → preview → package → bind draft lifecycle.

use pdxnext_rust::contracts::{
    Capabilities, ErrorKind, GameInstallation, SupportLevel, WorkshopItem,
};
use pdxnext_rust::mod_studio::{
    bind_workshop_id, create_draft, list_drafts, load_draft, package_draft, preview_publish,
    publish_draft, save_draft, CreateModDraftRequest,
};
use pdxnext_rust::workshop::{
    filter_sort_workshop, resolve_dependencies, scan_workshop, store_cached_workshop_items,
    WorkshopSort,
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
            "pdxnext-workshop-studio-ui-{}-{}-{}",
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
        user_data_dir: install_root.join("user"),
        exe_path: install_root.join("game.exe"),
        exe_args: Vec::new(),
        format_version: format_version.to_string(),
        support: SupportLevel::Full,
        capabilities: Capabilities::for_game(id, SupportLevel::Full),
        app_id,
        theme_file: None,
        dlc_path: install_root.join("dlc"),
        mod_path: mod_path.to_path_buf(),
        discovery_source: "test".to_string(),
        missing: false,
    }
}

fn cached_item(id: &str, title: &str) -> WorkshopItem {
    WorkshopItem {
        id: id.to_string(),
        app_id: 1158310,
        title: title.to_string(),
        creator: "cache".to_string(),
        description: format!("{title} from cache"),
        preview_url: String::new(),
        preview_path: None,
        views: 10,
        subscriptions: 20,
        favorited: 0,
        vote_score: 3,
        created: 1_700_000_000,
        updated: 1_700_000_500,
        tags: vec!["Cached".to_string()],
        source: "cache".to_string(),
        installed: false,
        local_path: None,
        update_available: false,
        dependency_ids: Vec::new(),
    }
}

#[test]
fn workshop_page_reads_real_local_scan_and_cache_rows() {
    let temp = TempDir::new();
    let mod_root = temp.path().join("mod");
    fs::create_dir_all(&mod_root).expect("mod root");
    let game = make_game("ck3", "1", temp.path(), &mod_root, Some(1158310));
    let libraries = vec![repo_path("steam/library_main")];
    let items = scan_workshop(&game, &libraries).expect("scan workshop");

    assert!(
        !items.is_empty(),
        "the workshop page must be able to render real local items"
    );
    assert!(items.iter().all(|item| item.installed));
    assert!(items.iter().all(|item| item.source == "steam"));

    // The cache row is what the page shows as "metadata only" entries.
    let cache_root = temp.path().join("workshop-cache");
    store_cached_workshop_items(&cache_root, &[cached_item("9001", "Cached Only Mod")])
        .expect("store cache");
    let cached = pdxnext_rust::workshop::load_cached_workshop_items(&cache_root, 1158310);
    assert_eq!(cached.len(), 1);
    assert!(!cached[0].installed);
    assert_eq!(cached[0].source, "cache");
}

#[test]
fn workshop_page_search_and_sort_use_shared_filter_pipeline() {
    let items = vec![
        cached_item("2", "Second Entry"),
        cached_item("1", "First Entry"),
    ];
    let searched = filter_sort_workshop(&items, "first", &[], WorkshopSort::Relevance);
    assert_eq!(searched.len(), 1);
    assert_eq!(searched[0].id, "1");

    let sorted = filter_sort_workshop(&items, "", &[], WorkshopSort::Subscribers);
    assert_eq!(sorted.len(), 2);
    assert!(sorted
        .windows(2)
        .all(|pair| pair[0].subscriptions >= pair[1].subscriptions));

    // Every sort mode used by the page toolbar must return every row.
    for sort in WorkshopSort::ALL {
        assert_eq!(
            filter_sort_workshop(&items, "", &[], sort).len(),
            2,
            "sort {sort:?} dropped rows"
        );
    }
}

#[test]
fn workshop_page_dependency_panel_resolves_and_reports_missing() {
    let dependency = cached_item("111", "Dependency");
    let mut item = cached_item("222", "Main Mod");
    item.dependency_ids = vec!["111".to_string(), "999".to_string()];
    let items = vec![item.clone(), dependency.clone()];

    let resolved = resolve_dependencies(&item, &items);
    assert_eq!(
        resolved
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<Vec<_>>(),
        vec!["111"]
    );
    let resolved_ids: Vec<&str> = resolved.iter().map(|entry| entry.id.as_str()).collect();
    let missing: Vec<String> = item
        .dependency_ids
        .iter()
        .filter(|id| !resolved_ids.contains(&id.as_str()))
        .cloned()
        .collect();
    assert_eq!(missing, vec!["999".to_string()]);
}

#[test]
fn mod_studio_page_draft_lifecycle_is_real() {
    let temp = TempDir::new();
    let mod_root = temp.path().join("mod");
    fs::create_dir_all(&mod_root).expect("mod root");
    let game = make_game("victoria3", "1", temp.path(), &mod_root, Some(529340));

    let request = CreateModDraftRequest::new("ui_test_mod", "UI Test Mod");
    let created = create_draft(&game, &request).expect("create draft");
    assert_eq!(created.folder_name, "ui_test_mod");
    assert!(created.path.is_dir());
    assert!(created
        .path
        .join(".metadata")
        .join("metadata.json")
        .is_file());

    let listed = list_drafts(&game).expect("list drafts");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].folder_name, "ui_test_mod");

    let mut edited = created.clone();
    edited.name = "UI Test Mod Renamed".to_string();
    edited.version = "1.2.3".to_string();
    edited.tags = vec!["UI".to_string(), "Automation".to_string()];
    edited.description = "Draft written by the page.".to_string();
    edited.youtube_url = "https://example.invalid/video".to_string();
    let saved = save_draft(&game, &edited).expect("save draft");
    assert_eq!(saved.name, "UI Test Mod Renamed");

    let reloaded = load_draft(&game, "ui_test_mod").expect("reload draft");
    assert_eq!(reloaded.name, "UI Test Mod Renamed");
    assert_eq!(reloaded.version, "1.2.3");
    assert_eq!(
        reloaded.tags,
        vec!["UI".to_string(), "Automation".to_string()]
    );
    assert_eq!(reloaded.description, "Draft written by the page.");

    let preview = preview_publish(&saved).expect("preview publish");
    assert_eq!(preview.title, "UI Test Mod Renamed");
    assert!(preview.payload_json.contains("UI Test Mod Renamed"));

    let output = temp.path().join("exports").join("ui_test_mod.zip");
    fs::create_dir_all(output.parent().expect("export dir")).expect("create export dir");
    let packaged = package_draft(&saved, &output).expect("package draft");
    assert!(packaged.is_file());
    assert!(fs::metadata(&packaged).expect("zip metadata").len() > 0);

    let bound = bind_workshop_id(&game, "ui_test_mod", "123456").expect("bind workshop id");
    assert_eq!(bound.workshop_id.as_deref(), Some("123456"));
    let bound_reloaded = load_draft(&game, "ui_test_mod").expect("reload bound draft");
    assert_eq!(bound_reloaded.workshop_id.as_deref(), Some("123456"));
}

#[test]
fn mod_studio_page_refuses_an_unattended_publish() {
    let temp = TempDir::new();
    let mod_root = temp.path().join("mod");
    fs::create_dir_all(&mod_root).expect("mod root");
    let game = make_game("victoria3", "1", temp.path(), &mod_root, Some(529340));
    let created = create_draft(
        &game,
        &CreateModDraftRequest::new("publish_probe", "Publish Probe"),
    )
    .expect("create draft");

    let error = publish_draft(&created).expect_err("unattended publish must fail honestly");
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert!(
        error.message.contains("确认后执行"),
        "unexpected publish error: {}",
        error.message
    );
    assert!(
        error.message.contains("未向 Steam 提交"),
        "unexpected publish error: {}",
        error.message
    );
}

#[test]
fn mod_studio_page_rejects_invalid_binding_and_missing_drafts() {
    let temp = TempDir::new();
    let mod_root = temp.path().join("mod");
    fs::create_dir_all(&mod_root).expect("mod root");
    let game = make_game("victoria3", "1", temp.path(), &mod_root, Some(529340));
    create_draft(
        &game,
        &CreateModDraftRequest::new("bind_probe", "Bind Probe"),
    )
    .expect("create draft");

    let invalid = bind_workshop_id(&game, "bind_probe", "not-a-number").expect_err("invalid id");
    assert_eq!(invalid.kind, ErrorKind::InvalidData);

    let missing = bind_workshop_id(&game, "missing_mod", "1234").expect_err("missing draft");
    assert_eq!(missing.kind, ErrorKind::NotFound);
}

#[test]
fn mixed_chinese_and_ascii_names_never_share_an_ascii_folder() {
    use pdxnext_rust::mod_studio::folder_slug;
    let left = folder_slug("中文 甲");
    let right = folder_slug("中文 乙");
    assert_ne!(left, right);
    assert!(left.is_ascii() && right.is_ascii());
    assert_eq!(folder_slug("Mod 中文"), folder_slug("Mod 中文"));
    assert_ne!(folder_slug("Mod 中文"), folder_slug("Mod"));
    assert_ne!(folder_slug("中文123"), folder_slug("123"));
    // All generated folders remain valid ASCII components for Victoria 3.
    for label in ["中文 甲", "Mod 中文", "中文123", "测试-Mod-2", "Café"] {
        let slug = folder_slug(label);
        assert!(slug.is_ascii(), "{label} => {slug}");
        assert!(slug.len() <= 64);
    }
}

#[test]
fn tag_candidates_are_per_game_deduplicated_and_keep_custom_tags() {
    use pdxnext_rust::mod_studio::{tag_options, toggle_tag};
    let victoria = tag_options("victoria3", &["Economy And Buildings".into(), "自定义标签".into()]);
    assert!(victoria.iter().any(|tag| tag == "Economy And Buildings"));
    assert_eq!(victoria.iter().filter(|tag| *tag == "Economy And Buildings").count(), 1);
    assert!(victoria.iter().any(|tag| tag == "自定义标签"));
    let ck3 = tag_options("ck3", &[]);
    assert!(ck3.iter().any(|tag| tag == "Characters"));
    assert!(!ck3.iter().any(|tag| tag == "Economy And Buildings"));
    let mut tags = vec!["Gameplay".into(), "自定义标签".into()];
    toggle_tag(&mut tags, "Gameplay");
    assert!(!tags.iter().any(|tag| tag == "Gameplay"));
    toggle_tag(&mut tags, "Custom");
    assert!(tags.iter().any(|tag| tag == "Custom"));
    assert!(tags.iter().any(|tag| tag == "自定义标签"));
}

#[test]
fn main_cover_replacement_preserves_descriptor_and_reads_back() {
    use pdxnext_rust::mod_studio::replace_draft_cover;
    let temp = TempDir::new();
    let mod_root = temp.path().join("mod");
    fs::create_dir_all(&mod_root).expect("mod root");
    let game = make_game("victoria3", "1", temp.path(), &mod_root, Some(529340));
    let created = create_draft(
        &game,
        &CreateModDraftRequest::new("cover_probe", "中文封面"),
    )
    .expect("create draft");
    let before = fs::read_to_string(created.path.join(".metadata").join("metadata.json")).expect("metadata");
    let source = temp.path().join("cover.png");
    fs::write(&source, vec![0u8; 1024]).expect("cover bytes");
    let updated = replace_draft_cover(&game, &created, &source).expect("replace cover");
    assert_eq!(updated.picture.as_deref(), Some("thumbnail.png"));
    assert!(updated.path.join(".metadata").join("thumbnail.png").is_file());
    let after = fs::read_to_string(created.path.join(".metadata").join("metadata.json")).expect("metadata");
    let before_value: serde_json::Value = serde_json::from_str(&before).expect("before json");
    let after_value: serde_json::Value = serde_json::from_str(&after).expect("after json");
    assert_eq!(before_value.get("name"), after_value.get("name"));
    assert_eq!(after_value.get("picture").and_then(|v| v.as_str()), Some("thumbnail.png"));
    let too_large = temp.path().join("large.png");
    fs::write(&too_large, vec![0u8; 1024 * 1024]).expect("large");
    let error = replace_draft_cover(&game, &updated, &too_large).expect_err("large cover rejected");
    assert_eq!(error.kind, ErrorKind::InvalidData);
}

#[test]
fn media_descriptions_enforce_preview_rules_without_upload() {
    use pdxnext_rust::mod_studio::{describe_media_paths, preview_slots};
    let temp = TempDir::new();
    let directory = temp.path();
    let png = directory.join("shot.png");
    fs::write(&png, vec![0u8; 1024]).expect("png");
    let text = directory.join("notes.txt");
    fs::write(&text, b"notes").expect("text");
    let empty = directory.join("empty.png");
    fs::write(&empty, []).expect("empty");
    let large = directory.join("large.jpg");
    fs::write(&large, vec![0u8; 1024 * 1024]).expect("large");
    let media = describe_media_paths(&[png.clone(), text.clone(), empty.clone(), large.clone()]);
    assert!(media[0].is_preview && media[0].problem.is_none());
    assert!(!media[1].is_preview && media[1].problem.is_none());
    assert!(media[2].problem.is_some());
    assert!(media[3].problem.is_some());
    let error = preview_slots(&media).expect_err("invalid previews block");
    assert_eq!(error.kind, ErrorKind::InvalidData);
    let clean = describe_media_paths(&[png]);
    assert_eq!(preview_slots(&clean).expect("valid preview").len(), 1);
}
