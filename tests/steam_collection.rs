use pdxnext_rust::contracts::{Capabilities, GameInstallation, ModEntry, ModSource, SupportLevel};
use pdxnext_rust::playsets::PlaySetService;
use pdxnext_rust::workshop::collection::{
    build_import_plan, import_preview, load_preview, parse_collection_input, reconcile_preview,
    CollectionMemberState,
};
use pdxnext_rust::workshop::online::RelatedItem;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "pdxnext-steam-collection-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn game() -> GameInstallation {
    let root = std::env::temp_dir();
    GameInstallation {
        id: "ck3".into(),
        raw_game_id: "ck3".into(),
        display_name: "CK3".into(),
        version: String::new(),
        raw_version: String::new(),
        install_root: root.clone(),
        launcher_settings_path: root.join("launcher-settings.json"),
        user_data_dir: root.clone(),
        exe_path: root.join("ck3.exe"),
        exe_args: Vec::new(),
        format_version: String::new(),
        support: SupportLevel::Full,
        capabilities: Capabilities::for_game("ck3", SupportLevel::Full),
        app_id: Some(1158310),
        theme_file: None,
        dlc_path: root.clone(),
        mod_path: root,
        discovery_source: "test".into(),
        missing: false,
    }
}

fn local_mod(workshop_id: &str) -> ModEntry {
    ModEntry {
        id: format!("mod/ugc_{workshop_id}.mod"),
        game_id: "ck3".into(),
        name: format!("Local {workshop_id}"),
        version: String::new(),
        supported_version: String::new(),
        path: None,
        archive_path: None,
        thumbnail_path: None,
        size_bytes: 0,
        workshop_id: Some(workshop_id.into()),
        source: ModSource::Workshop,
        description: String::new(),
        tags: Vec::new(),
        enabled: false,
        in_playset: false,
        unregistered: false,
        warning: None,
    }
}

fn collection_members() -> Vec<RelatedItem> {
    vec![
        RelatedItem {
            id: "3820722518".into(),
            title: "Medieval Flavor: Hephaestus Workshop".into(),
            preview_url: Some("https://images.steamusercontent.com/ugc/first/".into()),
        },
        RelatedItem {
            id: "3595709555".into(),
            title: "Second".into(),
            preview_url: None,
        },
        RelatedItem {
            id: "3846107142".into(),
            title: "Third".into(),
            preview_url: None,
        },
        RelatedItem {
            id: "3732584001".into(),
            title: "Fourth".into(),
            preview_url: None,
        },
        RelatedItem {
            id: "3836650151".into(),
            title: "Fifth".into(),
            preview_url: None,
        },
    ]
}

#[test]
fn accepts_real_collection_urls_and_rejects_unsupported_links() {
    assert_eq!(parse_collection_input("3862091612").unwrap(), "3862091612");
    assert_eq!(
        parse_collection_input(
            "https://steamcommunity.com/sharedfiles/filedetails/?id=3862091612&l=english"
        )
        .unwrap(),
        "3862091612"
    );
    assert!(parse_collection_input("https://example.com/sharedfiles/filedetails/?id=1").is_err());
    assert!(parse_collection_input("not an id").is_err());
}

#[test]
fn public_member_dependencies_are_previewed_and_only_resolved_ones_are_added() {
    let collection = collection_members();
    let primary = local_mod("3820722518");
    let dependency = local_mod("9001");
    let local = vec![primary.clone(), dependency.clone()];
    let by_workshop: HashMap<String, Vec<&ModEntry>> = local
        .iter()
        .map(|entry| (entry.workshop_id.clone().unwrap(), vec![entry]))
        .collect();
    let mut details = HashMap::new();
    let item = pdxnext_rust::contracts::WorkshopItem {
        id: "3820722518".into(),
        app_id: 1158310,
        title: "Member".into(),
        creator: "Author".into(),
        description: String::new(),
        preview_url: String::new(),
        preview_path: None,
        views: 0,
        subscriptions: 0,
        favorited: 0,
        vote_score: 0,
        created: 0,
        updated: 0,
        tags: Vec::new(),
        source: "network".into(),
        installed: false,
        local_path: None,
        update_available: false,
        dependency_ids: vec!["9001".into(), "9002".into()],
    };
    details.insert(
        "3820722518".into(),
        pdxnext_rust::workshop::online::WorkshopDetail {
            blocks: Vec::new(),
            item,
            creator_id: None,
            creator_url: None,
            creator_avatar_url: None,
            creator_avatar_frame_url: None,
            creator_status: pdxnext_rust::workshop::online::PersonaStatus::Unknown,
            creator_status_text: None,
            images: Vec::new(),
            links: Vec::new(),
            dependencies: Vec::new(),
            collection_items: Vec::new(),
            collections_url: None,
            dependents_url: None,
            url: String::new(),
        },
    );
    let preview = reconcile_preview(
        1158310,
        "3862091612",
        "Dependencies".into(),
        String::new(),
        &collection,
        &by_workshop,
        &details,
        "network".into(),
        None,
    );
    assert_eq!(preview.verified_dependencies, 2);
    assert_eq!(preview.members[0].dependencies.len(), 2);
    assert_eq!(preview.members[0].dependencies[0].installed_id.as_deref(), Some("mod/ugc_9001.mod"));
    assert!(preview.members[0].dependencies[1].installed_id.is_none());
    let plan = build_import_plan(&preview);
    assert_eq!(plan.plan.len(), 2);
    assert_eq!(plan.unresolved_dependencies, vec!["9002"]);
}

#[test]
fn preview_distinguishes_installed_missing_and_other_game_members() {
    let collection = collection_members();
    let local = vec![local_mod("3820722518"), local_mod("3836650151")];
    let by_workshop: HashMap<String, Vec<&ModEntry>> = local
        .iter()
        .map(|entry| (entry.workshop_id.clone().unwrap(), vec![entry]))
        .collect();
    let preview = reconcile_preview(
        1158310,
        "3862091612",
        "Test collection".into(),
        "Author".into(),
        &collection,
        &by_workshop,
        &HashMap::new(),
        "network".into(),
        None,
    );
    assert_eq!(preview.members.len(), 5);
    assert_eq!(preview.installed_count(), 2);
    assert_eq!(preview.missing_count(), 3);
    assert_eq!(preview.members[0].state, CollectionMemberState::Installed);
    assert_eq!(preview.members[1].state, CollectionMemberState::Missing);
    let plan = build_import_plan(&preview);
    assert_eq!(plan.plan.len(), 2);
    assert_eq!(plan.plan[0].mod_id, "mod/ugc_3820722518.mod");
    assert_eq!(plan.plan[1].mod_id, "mod/ugc_3836650151.mod");
}

#[test]
fn confirmed_import_is_atomic_new_inactive_and_preserves_existing_sets() {
    let temp = TempDir::new();
    let service = PlaySetService::new(&temp.0);
    let game = game();
    let existing = service.create(&game.id, "Collection").unwrap();
    let collection = collection_members();
    let local = vec![local_mod("3820722518")];
    let by_workshop: HashMap<String, Vec<&ModEntry>> = local
        .iter()
        .map(|entry| (entry.workshop_id.clone().unwrap(), vec![entry]))
        .collect();
    let preview = reconcile_preview(
        1158310,
        "3862091612",
        "Collection".into(),
        String::new(),
        &collection,
        &by_workshop,
        &HashMap::new(),
        "network".into(),
        None,
    );
    let first = import_preview(&service, &game, &preview, "").unwrap();
    assert_eq!(first.playset.name, "Collection (2)");
    assert!(!first.playset.active);
    assert_eq!(first.playset.mods.len(), 1);
    assert_eq!(first.missing.len(), 4);
    assert_eq!(service.list_for_game(&game.id).unwrap().len(), 2);
    assert!(!service.get(&existing.id).unwrap().active);
    assert!(service.get(&existing.id).unwrap().mods.is_empty());

    let second = import_preview(&service, &game, &preview, "Custom name").unwrap();
    assert_eq!(second.playset.name, "Custom name");
    assert!(!second.playset.active);
    assert_eq!(service.list_for_game(&game.id).unwrap().len(), 3);
}

#[test]
#[ignore = "requires access to a public Steam Workshop collection"]
fn public_steam_collection_preview() {
    let temp = TempDir::new();
    let mut game = game();
    game.mod_path = temp.0.join("mods");
    std::fs::create_dir_all(&game.mod_path).unwrap();
    let collection_id = std::env::var("PDXNEXT_TEST_STEAM_COLLECTION")
        .unwrap_or_else(|_| "3862091612".to_string());
    let preview = load_preview(1158310, &collection_id, &game, &temp.0.join("workshop-cache"))
        .expect("read public CK3 collection");
    assert_eq!(preview.id, collection_id);
    assert_eq!(preview.source, "network");
    assert!(!preview.members.is_empty());
    println!("{}: {} members", preview.title, preview.members.len());
}
