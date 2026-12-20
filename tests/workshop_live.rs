//! Read-only smoke checks against public Workshop and an installed Steam client.
//!
//! Online smoke uses a new cache below PDXNEXT_WORKSHOP_SMOKE_ROOT and the
//! Windows proxy setting. Run explicitly with `--ignored --nocapture`.

use pdxnext_rust::settings::{AppSettings, SettingsStore};
use pdxnext_rust::workshop::online::{self, BrowseQuery};
use pdxnext_rust::workshop::{cached_workshop_image, load_workshop_image, translate_workshop_text};
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const ITEMS: [(u32, &str, &str); 2] = [
    (255710, "TM:PE", "1637663252"),
    (529340, "Tech & Res", "3472248460"),
];

#[test]
#[ignore = "requires Steam Community, Windows network settings and a dedicated data root"]
fn public_workshop_online_and_offline_round_trip() {
    let parent = std::env::var_os("PDXNEXT_WORKSHOP_SMOKE_ROOT")
        .map(PathBuf::from)
        .expect("set PDXNEXT_WORKSHOP_SMOKE_ROOT to a dedicated test directory");
    let run = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let root = parent.join(format!("public-{run}-{}", std::process::id()));
    let store = SettingsStore::new(&root);
    let mut settings = AppSettings {
        proxy_mode: "system".into(),
        ..Default::default()
    };
    store.save(&settings).unwrap();
    let mut matched = Vec::new();

    for (app_id, search, id) in ITEMS {
        let query = BrowseQuery {
            text: search.into(),
            ..Default::default()
        };
        let search_started = Instant::now();
        let page = online::browse(app_id, &query, &root, 15).expect("online search");
        let search_ms = search_started.elapsed().as_millis();
        assert_eq!(page.source, "network");
        assert!(
            page.total > 0 && !page.items.is_empty(),
            "{app_id} {search}"
        );
        assert!(page.items.iter().all(|item| item.app_id == app_id));
        assert!(page.items.iter().any(|item| {
            !item.creator.is_empty() && !item.creator.bytes().all(|c| c.is_ascii_digit())
        }));
        let detail = online::detail(app_id, id, &root, 15).expect("online detail");
        assert_eq!(detail.source, "network");
        let item = detail.value.item;
        assert_eq!(item.id, id);
        assert!(!item.description.is_empty());
        assert!(!detail.value.dependencies.is_empty(), "{app_id}/{id}");
        let comments = online::comments(
            id,
            &detail.value.creator_id.expect("creator ID"),
            0,
            10,
            &root,
            15,
        )
        .expect("online comments");
        assert_eq!(comments.source, "network");
        assert!(!comments.value.items.is_empty());
        let changes = online::changelog(id, &root, 15).expect("online changelog");
        assert_eq!(changes.source, "network");
        assert!(!changes.value.is_empty());
        let cover = load_workshop_image(&root, &item.preview_url).expect("cover");
        assert_eq!(
            cached_workshop_image(&root, &item.preview_url),
            Some(cover.clone())
        );
        assert!(cover.metadata().unwrap().len() > 0);
        println!(
            "{app_id} search={} rows={} search_ms={search_ms} detail={} dependencies={} comments={} updates={} cover={}",
            page.total,
            page.items.len(),
            item.title,
            detail.value.dependencies.len(),
            comments.value.total,
            changes.value.len(),
            cover.display(),
        );
        matched.push((app_id, query, id, page.items[0].id.clone()));
    }
    let sample = "Add new cities and roads with this workshop modification.";
    let translation = translate_workshop_text(&root, sample).expect("online translation");
    assert_ne!(translation, sample);

    settings.proxy_mode = "manual".into();
    settings.proxy_url = "http://127.0.0.1:1".into();
    store.save(&settings).unwrap();
    for (app_id, query, id, first) in matched {
        let page = online::browse(app_id, &query, &root, 2).expect("cached search");
        assert_eq!(page.source, "cache");
        assert!(page.warning.is_some());
        assert_eq!(page.items[0].id, first);
        let detail = online::detail(app_id, id, &root, 2).expect("cached detail");
        assert_eq!(detail.source, "cache");
        assert!(detail.warning.is_some());
        assert!(!detail.value.dependencies.is_empty());
        let missing = BrowseQuery {
            text: format!("offline probe {run}"),
            ..query
        };
        assert!(online::browse(app_id, &missing, &root, 2).is_err());
        println!("{app_id} cached search and detail, uncached request failed");
    }
    assert_eq!(translate_workshop_text(&root, sample).unwrap(), translation);
}
/// CK3 B1 smoke: the named search, a known detail item, a real page switch,
/// and a timeout that must fail instead of substituting local data.
///
/// Kept `ignored` like the round-trip test: it needs Steam Community, the
/// Windows proxy settings and a dedicated data root. Run with
/// `cargo test --test workshop_live -- --ignored --nocapture`.
#[test]
#[ignore = "requires Steam Community, Windows network settings and a dedicated data root"]
fn crusader_kings_search_detail_paging_and_timeout() {
    const CK3: u32 = 1158310;
    const PRINCES_OF_DARKNESS: &str = "3344414337";
    let parent = std::env::var_os("PDXNEXT_WORKSHOP_SMOKE_ROOT")
        .map(PathBuf::from)
        .expect("set PDXNEXT_WORKSHOP_SMOKE_ROOT to a dedicated test directory");
    let run = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let root = parent.join(format!("ck3-{run}-{}", std::process::id()));
    let store = SettingsStore::new(&root);
    let mut settings = AppSettings {
        proxy_mode: "system".into(),
        ..Default::default()
    };
    store.save(&settings).unwrap();

    let query = BrowseQuery {
        text: "Princes of Darkness+".into(),
        ..Default::default()
    };
    let first = online::browse(CK3, &query, &root, 15).expect("CK3 online search");
    assert_eq!(first.source, "network");
    assert!(first.total > 0 && !first.items.is_empty());
    assert!(first.items.iter().all(|item| item.app_id == CK3));
    let first_id = first.items[0].id.clone();

    // A real page switch must request page 2 and keep its own cache entry.
    let second_query = BrowseQuery { page: 2, ..query.clone() };
    let second = online::browse(CK3, &second_query, &root, 15).expect("CK3 page 2");
    assert_eq!(second.source, "network");
    assert_eq!(second.page, 2);

    let detail = online::detail(CK3, PRINCES_OF_DARKNESS, &root, 15).expect("CK3 detail");
    assert_eq!(detail.source, "network");
    assert_eq!(detail.value.item.id, PRINCES_OF_DARKNESS);
    assert!(!detail.value.item.title.is_empty());
    assert!(!detail.value.item.description.is_empty());
    if let Some(creator_id) = detail.value.creator_id.clone() {
        let comments = online::comments(PRINCES_OF_DARKNESS, &creator_id, 0, 10, &root, 15)
            .expect("CK3 comments");
        assert_eq!(comments.source, "network");
        let changes = online::changelog(PRINCES_OF_DARKNESS, &root, 15).expect("CK3 changelog");
        assert_eq!(changes.source, "network");
        println!(
            "CK3 search={} page2={} detail={} media={} comments={} updates={}",
            first.total,
            second.items.len(),
            detail.value.item.title,
            detail.value.images.len(),
            comments.value.total,
            changes.value.len(),
        );
    }

    // A dead proxy turns online calls into timeouts/errors. Cached pages may
    // still resolve, but an uncached query must error: no local substitution.
    settings.proxy_mode = "manual".into();
    settings.proxy_url = "http://127.0.0.1:1".into();
    store.save(&settings).unwrap();
    let cached = online::browse(CK3, &query, &root, 2).expect("CK3 cached search");
    assert_eq!(cached.source, "cache");
    assert!(cached.warning.is_some());
    assert_eq!(cached.items[0].id, first_id);
    let uncached = BrowseQuery {
        text: format!("offline probe {run}"),
        ..query.clone()
    };
    assert!(online::browse(CK3, &uncached, &root, 2).is_err());
    println!("CK3 cached search reused; uncached timeout returned an error");
}
