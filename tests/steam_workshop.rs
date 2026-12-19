use pdxnext_rust::contracts::{
    AppError, Capabilities, ErrorKind, GameInstallation, SupportLevel, WorkshopItem,
};
use pdxnext_rust::steam;
use pdxnext_rust::workshop::{
    filter_sort_workshop, load_cached_workshop_items, parse_dependency_ids,
    parse_workshop_page_html, refresh_workshop_page, resolve_dependencies, scan_workshop,
    scan_workshop_with_cache, store_cached_workshop_items, workshop_browse_url, WorkshopSort,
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
            "pdxnext-steam-test-{}-{}-{}",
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

fn game_fixture(id: &str, app_id: Option<u32>, temp: &TempDir) -> GameInstallation {
    let mod_path = temp.path().join("mod");
    fs::create_dir_all(&mod_path).expect("create mod path");
    make_game(id, "1", app_id, temp.path(), &mod_path)
}

fn make_game(
    id: &str,
    format_version: &str,
    app_id: Option<u32>,
    install_root: &Path,
    mod_path: &Path,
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

fn synthetic_item(
    id: &str,
    title: &str,
    tags: &[&str],
    subscriptions: u64,
    votes: i64,
    created: u64,
    updated: u64,
) -> WorkshopItem {
    WorkshopItem {
        id: id.to_string(),
        app_id: 1158310,
        title: title.to_string(),
        creator: "creator".to_string(),
        description: format!("{title} description"),
        preview_url: String::new(),
        preview_path: None,
        views: 0,
        subscriptions,
        favorited: 0,
        vote_score: votes,
        created,
        updated,
        tags: tags.iter().map(|tag| tag.to_string()).collect(),
        source: "steam".to_string(),
        installed: false,
        local_path: None,
        update_available: false,
        dependency_ids: Vec::new(),
    }
}

#[test]
fn parses_real_shape_appmanifest() {
    let path = repo_path("steam/library_main/steamapps/appmanifest_1158310.acf");
    let manifest = steam::parse_appmanifest(&path).expect("parse manifest");
    assert_eq!(manifest.app_id, 1158310);
    assert_eq!(manifest.name, "Crusader Kings III");
    assert_eq!(manifest.install_dir, "Crusader Kings III");
    assert!(manifest.install_path.ends_with(
        Path::new("steamapps")
            .join("common")
            .join("Crusader Kings III")
    ));
    assert_eq!(manifest.state_flags, 4);
    assert!(manifest.is_installed());
    assert_eq!(manifest.size_on_disk, 123_456_789);
    assert_eq!(manifest.last_owner.as_deref(), Some("76561198370719182"));
    assert_eq!(manifest.disabled_dlc, vec!["2071470", "999999"]);
    assert!(manifest.knows_dlc_depots);
    assert_eq!(manifest.installed_depots.as_ref().map(Vec::len), Some(2));
    assert_eq!(manifest.installed_dlc_app_ids(), vec![2071470]);
    assert_eq!(manifest.build_id.as_deref(), Some("12345678"));
    assert_eq!(manifest.source_path, path);
}

#[test]
fn rejects_malformed_appmanifest() {
    let source = Path::new("bad.acf");
    let error = steam::parse_appmanifest_text(
        "\"AppState\" { \"name\" \"No App Id\" \"installdir\" \"Game\" }",
        source,
    )
    .expect_err("missing appid must fail");
    assert_eq!(error.kind, ErrorKind::InvalidData);
    let error = steam::parse_appmanifest_text(
        "\"AppState\" { \"appid\" \"123\" \"name\" \"No Install Dir\" }",
        source,
    )
    .expect_err("missing installdir must fail");
    assert_eq!(error.kind, ErrorKind::InvalidData);
}

#[test]
fn parses_library_folders_both_schemas_and_resolves_existing_dirs() {
    let vdf_path = repo_path("steam/library_main/steamapps/libraryfolders.vdf");
    let text = fs::read_to_string(vdf_path).expect("read vdf");
    let folders = steam::parse_library_folders_vdf(&text);
    assert_eq!(
        folders,
        vec![
            PathBuf::from(r"C:\Steam\library_main"),
            PathBuf::from(r"C:\Steam\library_extra"),
            PathBuf::from(r"D:\LegacySteam"),
        ]
    );
    let main = repo_path("steam/library_main");
    let extra = repo_path("steam/library_extra");
    let missing = PathBuf::from(r"Z:\definitely-missing-pdxnext-library");
    let resolved =
        steam::resolve_libraries(vec![main.clone(), extra.clone(), missing, main.clone()]);
    assert_eq!(resolved, vec![main, extra]);
}

#[test]
fn maps_known_games_to_steam_app_ids() {
    let temp = TempDir::new();
    let mut game = game_fixture("ck3", None, &temp);
    assert_eq!(steam::app_id_for_game(&game), Some(1158310));
    game.id = "custom".to_string();
    game.raw_game_id = "cities_v2".to_string();
    assert_eq!(steam::app_id_for_game(&game), Some(255710));
    game.id = "unknown".to_string();
    game.raw_game_id = "unknown".to_string();
    game.install_root = temp.path().join("Hearts of Iron IV");
    assert_eq!(steam::app_id_for_game(&game), Some(394360));
    game.install_root = temp.path().join("Some Other Game");
    assert_eq!(steam::app_id_for_game(&game), None);
    game.app_id = Some(42);
    assert_eq!(steam::app_id_for_game(&game), Some(42));
    assert_eq!(steam::known_app_id("victoria3"), Some(529340));
    assert_eq!(steam::known_app_id("eu5"), Some(3450310));
    assert_eq!(steam::known_app_id("unrecognized"), None);
}

#[test]
fn scans_workshop_metadata_descriptors_and_update_state() {
    let temp = TempDir::new();
    let game = game_fixture("ck3", Some(1158310), &temp);
    let libraries = vec![repo_path("steam/library_main")];
    let items = scan_workshop(&game, &libraries).expect("scan workshop");
    assert_eq!(
        items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        vec!["111", "333", "444", "2216623537"]
    );

    let metadata_item = items.iter().find(|item| item.id == "2216623537").unwrap();
    assert_eq!(metadata_item.app_id, 1158310);
    assert_eq!(metadata_item.title, "Renovatio Local");
    assert!(metadata_item.description.contains("Local-first metadata"));
    assert_eq!(metadata_item.tags, vec!["Gameplay", "Overhaul"]);
    assert_eq!(metadata_item.dependency_ids, vec!["111"]);
    assert_eq!(metadata_item.views, 10_000);
    assert_eq!(metadata_item.subscriptions, 550);
    assert_eq!(metadata_item.favorited, 42);
    assert_eq!(metadata_item.vote_score, 93);
    assert_eq!(metadata_item.created, 1_700_000_000);
    assert_eq!(metadata_item.updated, 1_700_000_100);
    assert!(metadata_item
        .preview_url
        .starts_with("https://images.steamusercontent.com/"));
    assert!(metadata_item
        .preview_path
        .as_ref()
        .expect("local metadata thumbnail")
        .ends_with(Path::new(".metadata").join("thumbnail.png")));
    assert!(metadata_item.installed);
    assert!(metadata_item.local_path.is_some());
    assert_eq!(metadata_item.source, "steam");
    assert!(
        metadata_item.update_available,
        "appworkshop details timestamp is newer than installed timestamp"
    );

    let descriptor_item = items.iter().find(|item| item.id == "111").unwrap();
    assert_eq!(descriptor_item.title, "Local Dependency Mod");
    assert_eq!(descriptor_item.tags, vec!["Gameplay", "Fixes"]);
    assert_eq!(descriptor_item.dependency_ids, vec!["333", "444", "999"]);
    assert!(!descriptor_item.update_available);
    assert!(descriptor_item
        .preview_path
        .as_ref()
        .expect("thumbnail")
        .ends_with("thumbnail.png"));

    let fallback_item = items.iter().find(|item| item.id == "444").unwrap();
    assert_eq!(fallback_item.title, "444");
    assert!(fallback_item.installed);
    assert!(fallback_item
        .preview_path
        .as_ref()
        .expect("fallback thumbnail")
        .ends_with("thumbnail.png"));
}

#[test]
fn workshop_scan_tolerates_missing_libraries_and_missing_app_id() {
    let temp = TempDir::new();
    let game = game_fixture("victoria3", Some(529340), &temp);
    assert!(scan_workshop(&game, &[])
        .expect("empty library list")
        .is_empty());
    assert!(scan_workshop(&game, &[temp.path().join("nope")])
        .expect("missing library")
        .is_empty());
    let unknown_game = game_fixture("unknown", None, &temp);
    assert!(scan_workshop(&unknown_game, &[])
        .expect("unknown game")
        .is_empty());
}

#[test]
fn filters_sorts_and_searches_without_io() {
    let items = vec![
        synthetic_item(
            "1",
            "Alpha Focus Tree",
            &["Gameplay", "Overhaul"],
            10,
            5,
            50,
            100,
        ),
        synthetic_item("2", "Beta Map Expansion", &["Map"], 50, 20, 200, 300),
        synthetic_item(
            "3",
            "Alpha Overhaul",
            &["Gameplay", "Overhaul"],
            30,
            40,
            100,
            200,
        ),
    ];

    let ids =
        |result: Vec<WorkshopItem>| result.into_iter().map(|item| item.id).collect::<Vec<_>>();
    assert_eq!(
        ids(filter_sort_workshop(
            &items,
            "overhaul",
            &[],
            WorkshopSort::Relevance
        )),
        vec!["3", "1"]
    );
    assert_eq!(
        ids(filter_sort_workshop(
            &items,
            "alpha gameplay",
            &[],
            WorkshopSort::Relevance
        )),
        vec!["3", "1"]
    );
    assert_eq!(
        ids(filter_sort_workshop(
            &items,
            "",
            &["Gameplay".to_string(), "overhaul".to_string()],
            WorkshopSort::Relevance
        )),
        vec!["1", "3"]
    );
    assert_eq!(
        ids(filter_sort_workshop(
            &items,
            "zzz",
            &[],
            WorkshopSort::Trending
        )),
        Vec::<String>::new()
    );
    assert_eq!(
        ids(filter_sort_workshop(
            &items,
            "",
            &[],
            WorkshopSort::Subscribers
        )),
        vec!["2", "3", "1"]
    );
    assert_eq!(
        ids(filter_sort_workshop(&items, "", &[], WorkshopSort::Updated)),
        vec!["2", "3", "1"]
    );
    assert_eq!(
        ids(filter_sort_workshop(&items, "", &[], WorkshopSort::Recent)),
        vec!["2", "3", "1"]
    );
    assert_eq!(
        ids(filter_sort_workshop(
            &items,
            "",
            &[],
            WorkshopSort::TopRated
        )),
        vec!["3", "2", "1"]
    );
    assert_eq!(
        ids(filter_sort_workshop(
            &items,
            "",
            &[],
            WorkshopSort::Relevance
        )),
        vec!["1", "2", "3"]
    );
}

#[test]
fn parses_dependencies_and_resolves_transitive_prerequisite_order() {
    let quoted = "name=\"X\"\ndependencies={\n\"workshop_item_id = 123\"\n\"workshop_item_id = 456\"\n\"workshop_item_id = 123\"\n}\n";
    assert_eq!(parse_dependency_ids(quoted), vec!["123", "456"]);
    let unquoted =
        "name=\"X\"\ndependencies={\n workshop_item_id = 789\n workshop_item_id = 1011\n}\n";
    assert_eq!(parse_dependency_ids(unquoted), vec!["789", "1011"]);
    assert!(parse_dependency_ids("workshop_item_id = 999\nname=\"X\"\ndependencies={}").is_empty());
    assert!(parse_dependency_ids("no dependencies here").is_empty());

    let temp = TempDir::new();
    let game = game_fixture("ck3", Some(1158310), &temp);
    let items = scan_workshop(&game, &[repo_path("steam/library_main")]).expect("scan");
    let root = items.iter().find(|item| item.id == "2216623537").unwrap();
    let resolved = resolve_dependencies(root, &items);
    assert_eq!(
        resolved
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        vec!["444", "333", "111"],
        "transitive dependencies precede their dependants; missing 999 is omitted"
    );
}

#[test]
fn workshop_cache_roundtrips_and_merges_cached_items() {
    let temp = TempDir::new();
    let cache_root = temp.path().join("cache");
    let game = game_fixture("ck3", Some(1158310), &temp);
    let mut remote = synthetic_item(
        "2216623537",
        "Remote Renovatio",
        &["Gameplay"],
        999,
        90,
        1_700_000_000,
        4_000_000_000,
    );
    remote.description = "Remote description".to_string();
    remote.preview_url = "https://images.example/remote.jpg".to_string();
    let mut cached_only = synthetic_item("555", "Cached Only Mod", &["Map"], 12, 5, 10, 20);
    cached_only.source = "steam".to_string();
    store_cached_workshop_items(&cache_root, &[remote, cached_only]).expect("store cache");
    let loaded = load_cached_workshop_items(&cache_root, 1158310);
    assert_eq!(loaded.len(), 2);
    assert!(load_cached_workshop_items(&cache_root, 529340).is_empty());

    let merged = scan_workshop_with_cache(&game, &[repo_path("steam/library_main")], &cache_root)
        .expect("merged scan");
    assert_eq!(merged.len(), 5);
    let local = merged.iter().find(|item| item.id == "2216623537").unwrap();
    assert!(local.installed);
    assert!(local.local_path.is_some());
    assert_eq!(local.title, "Renovatio Local");
    assert!(local.description.contains("Local-first metadata"));
    assert_eq!(local.subscriptions, 550);
    assert!(local.update_available);
    let cached = merged.iter().find(|item| item.id == "555").unwrap();
    assert!(!cached.installed);
    assert!(cached.local_path.is_none());
    assert_eq!(cached.source, "cache");
    assert_eq!(cached.title, "Cached Only Mod");
}

#[test]
fn parses_captured_workshop_ssr_json_for_both_page_shapes() {
    let query = serde_json::json!({
        "queries": [
            { "queryKey": ["other"], "state": { "data": null } },
            {
                "queryKey": ["workshop_browse"],
                "state": {
                    "data": {
                        "total_count": 42,
                        "total_pages": 2,
                        "creator_player_link_details": [
                            { "public_data": {
                                "steamid": "76561198370719182",
                                "persona_name": "Workshop Author"
                            } }
                        ],
                        "results": [
                            {
                                "publishedfileid": "987654",
                                "title": "SSR Fixture Mod",
                                "short_description": "Fixture description",
                                "preview_url": "https://images.example/ssr.jpg",
                                "creator": "76561198370719182",
                                "consumer_appid": 1158310,
                                "views": "1234",
                                "subscriptions": 321,
                                "favorited": 12,
                                "time_created": 1700000000,
                                "time_updated": 1700000200,
                                "star_rating": 4,
                                "total_votes": 25,
                                "tags": [
                                    { "tag": "Gameplay", "display_name": "Gameplay" },
                                    { "tag": "Overhaul", "display_name": "Overhaul" }
                                ]
                            }
                        ]
                    }
                }
            }
        ]
    });
    let query_string = serde_json::to_string(&query).expect("serialize query");
    let modern = serde_json::json!({
        "renderContext": { "queryData": query_string }
    });
    let old = serde_json::json!({
        "props": { "pageProps": { "renderContext": { "queryData": query_string } } }
    });
    for data in [modern, old] {
        let html = format!(
            "<html><head><script type=\"application/json\" id=\"valve-ssr-data\">{}</script></head></html>",
            data
        );
        let page = parse_workshop_page_html(&html, 1158310, 1).expect("parse SSR");
        assert_eq!(page.total, 42);
        assert_eq!(page.total_pages, 2);
        assert_eq!(page.source, "html");
        assert_eq!(page.items.len(), 1);
        let item = &page.items[0];
        assert_eq!(item.id, "987654");
        assert_eq!(item.app_id, 1158310);
        assert_eq!(item.title, "SSR Fixture Mod");
        assert_eq!(item.description, "Fixture description");
        assert_eq!(item.creator, "Workshop Author");
        assert_eq!(item.views, 1234);
        assert_eq!(item.subscriptions, 321);
        assert_eq!(item.favorited, 12);
        assert_eq!(item.vote_score, 20);
        assert_eq!(item.created, 1_700_000_000);
        assert_eq!(item.updated, 1_700_000_200);
        assert_eq!(item.tags, vec!["Gameplay", "Overhaul"]);
        assert!(!item.installed);
    }
    assert!(parse_workshop_page_html("<html></html>", 1158310, 1).is_err());
}

#[test]
fn builds_browse_urls_with_documented_sort_values() {
    assert_eq!(WorkshopSort::Relevance.browse_sort(), "trend");
    assert_eq!(WorkshopSort::Trending.browse_sort(), "trend");
    assert_eq!(WorkshopSort::TopRated.browse_sort(), "toprated");
    assert_eq!(WorkshopSort::Recent.browse_sort(), "mostrecent");
    assert_eq!(WorkshopSort::Updated.browse_sort(), "lastupdated");
    assert_eq!(
        WorkshopSort::Subscribers.browse_sort(),
        "totaluniquesubscribers"
    );
    let url = workshop_browse_url(1158310, "地图 overhaul", WorkshopSort::Updated, 2);
    assert!(url.contains("appid=1158310"));
    assert!(url.contains("browsesort=lastupdated"));
    assert!(url.contains("num_per_page=30"));
    assert!(url.contains("p=2"));
    assert!(url.contains("days=-1"));
    assert!(url.contains("searchtext=%E5%9C%B0%E5%9B%BE%20overhaul"));
}

#[test]
fn workshop_capability_is_independent_of_game_content_management() {
    let cities = Capabilities::for_game("cities_v2", SupportLevel::LaunchOnly);
    assert!(cities.workshop);
    assert!(!cities.mod_library);
    assert!(Capabilities::for_game("prison_architect", SupportLevel::LaunchOnly).workshop);
    assert!(!Capabilities::for_game("cities_skylines_2", SupportLevel::Full).workshop);
    assert!(pdxnext_rust::workshop::supports_workshop_app(255710));
    assert!(!pdxnext_rust::workshop::supports_workshop_app(949230));
}

#[test]
fn refresh_falls_back_to_cache_when_network_client_is_unavailable() {
    let temp = TempDir::new();
    let cache_root = temp.path().join("cache");
    let mut cached = synthetic_item("777", "Cached Browse Entry", &["Map"], 10, 5, 1, 2);
    cached.app_id = 1158310;
    cached.source = "steam".to_string();
    store_cached_workshop_items(&cache_root, &[cached]).expect("seed cache");
    // Pointing curl at an invalid proxy forces a deterministic client-side failure
    // before any network connection is possible, then exercises cache fallback.
    let previous_https_proxy = std::env::var_os("HTTPS_PROXY");
    let previous_all_proxy = std::env::var_os("ALL_PROXY");
    std::env::set_var("HTTPS_PROXY", "http://127.0.0.1:9");
    std::env::set_var("ALL_PROXY", "http://127.0.0.1:9");
    let page = refresh_workshop_page(
        1158310,
        "cached",
        WorkshopSort::Relevance,
        1,
        &cache_root,
        2,
    )
    .expect("offline cache fallback");
    match previous_https_proxy {
        Some(value) => std::env::set_var("HTTPS_PROXY", value),
        None => std::env::remove_var("HTTPS_PROXY"),
    }
    match previous_all_proxy {
        Some(value) => std::env::set_var("ALL_PROXY", value),
        None => std::env::remove_var("ALL_PROXY"),
    }
    assert_eq!(page.source, "cache");
    assert!(page.warning.is_some());
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, "777");
    assert_eq!(page.total, 1);
    let _ = AppError::new(ErrorKind::Network, "type import check");
}
