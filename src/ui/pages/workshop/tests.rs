use super::service::{
    SortSelection, TimeWindowSelection, begin_browse_request, browse_response_is_current,
    browse_with, direct_workshop_item, online_query, requires_steam_host,
    should_load_comments,
};
use super::state::{AccountOperation, BrowseRequest, DetailTab, DEFAULT_PAGE_SIZE, InstalledFilter, Scope};
use crate::contracts::{ErrorKind, WorkshopItem};
use crate::ui::shared::Lang;
use crate::workshop::{WorkshopPage, WorkshopSort};

    #[test]
    fn comments_are_requested_once_the_tab_is_open_and_nothing_is_loaded() {
        assert!(should_load_comments(DetailTab::Comments, false, false));
        assert!(!should_load_comments(DetailTab::Comments, true, false));
        assert!(!should_load_comments(DetailTab::Comments, false, true));
        assert!(!should_load_comments(DetailTab::Description, false, false));
    }

    #[test]
    fn account_operations_follow_the_requested_intent() {
        assert_eq!(AccountOperation::from_intent(None), AccountOperation::Status);
        assert_eq!(
            AccountOperation::from_intent(Some(true)),
            AccountOperation::Subscribe
        );
        assert_eq!(
            AccountOperation::from_intent(Some(false)),
            AccountOperation::Unsubscribe
        );
        assert_eq!(AccountOperation::Subscribe.label(Lang::Zh), "正在订阅…");
        assert_eq!(
            AccountOperation::Unsubscribe.label(Lang::En),
            "Unsubscribing…"
        );
    }

    #[test]
    fn status_and_retry_never_start_the_steam_host() {
        assert!(!requires_steam_host(None));
        assert!(requires_steam_host(Some(true)));
        assert!(requires_steam_host(Some(false)));
    }

    #[test]
    fn direct_items_keep_the_full_workshop_id() {
        let id = u64::from(u32::MAX) + 77;
        let item = direct_workshop_item(255_710, id);
        assert_eq!(item.app_id, 255_710);
        assert_eq!(item.id, id.to_string());
        assert_eq!(item.source, "steam");
    }

    #[test]
    fn the_online_query_keeps_every_ui_filter() {
        let request = BrowseRequest {
            game_id: "ck3".into(),
            app_id: 1158310,
            query: "Princes of Darkness+".into(),
            tags: vec!["Overhaul".into()],
            excluded_tags: vec!["Fixes".into()],
            included_app_ids: vec![1158310],
            excluded_app_ids: vec![222],
            required_app_ids: vec![3315550, 3315550],
            show_incompatible: true,
            days: Some(30),
            sort: WorkshopSort::TopRated,
            scope: Scope::Collections,
            installed_filter: InstalledFilter::Updates,
            page: 3,
            per_page: DEFAULT_PAGE_SIZE,
        };
        let query = online_query(&request);
        assert_eq!(query.text, "Princes of Darkness+");
        assert_eq!(query.sort, WorkshopSort::TopRated);
        assert_eq!(query.page, 3);
        assert_eq!(query.required_tags, ["Overhaul"]);
        assert_eq!(query.excluded_tags, ["Fixes"]);
        assert_eq!(query.included_app_ids, [1158310]);
        assert_eq!(query.excluded_app_ids, [222]);
        assert_eq!(query.required_app_ids, [3315550]);
        assert!(query.show_incompatible);
        assert_eq!(query.days, Some(30));
        assert!(query.collections);
    }

    #[test]
    fn a_page_and_page_size_change_reach_the_steam_query() {
        let mut browse = request(None, WorkshopSort::Trending, 2);
        browse.per_page = 50;
        let query = online_query(&browse);
        assert_eq!(query.page, 2);
        assert_eq!(query.per_page, 50);
        let url = crate::workshop::online::browse_url_for_test(1158310, &query, "english");
        assert!(url.contains("p=2"), "{url}");
        assert!(url.contains("num_per_page=50"), "{url}");
        // Page and page size are part of the cache key, so an answer for page 1
        // with 30 rows can never be shown as page 2 with 50 rows.
        let first = crate::workshop::online::browse_url_for_test(
            1158310,
            &online_query(&request(None, WorkshopSort::Trending, 1)),
            "english",
        );
        assert_ne!(first, url);
    }
    #[test]
    fn only_the_installed_scope_uses_local_items() {
        assert!(!Scope::Mods.local());
        assert!(!Scope::Collections.local());
        assert!(Scope::Installed.local());
    }
#[test]
fn choose_an_order_closes_the_hot_panel_and_returns_to_page_one() {
    for sort in WorkshopSort::ALL {
        let selection = SortSelection::choose(sort);
        assert_eq!(selection.sort, sort);
        assert!(!selection.panel_open);
        assert_eq!(selection.page, 1);
        let request = request(Some(30), sort, 3);
        let query = online_query(&request);
        assert_eq!(query.sort, sort);
        // The time window only belongs to Trending and Top rated; the other
        // orders still carry the selected value in the request but Steam's
        // URL drops it because those pages do not offer a time window.
        assert_eq!(query.days, Some(30));
        assert_eq!(
            crate::workshop::online::browse_url_for_test(1158310, &query, "english")
                .contains("days=30"),
            sort_window(sort)
        );
    }
}

#[test]
fn choose_a_time_window_maps_the_segment_and_returns_to_page_one() {
    assert_eq!(TimeWindowSelection::choose(0).days, None);
    assert_eq!(TimeWindowSelection::choose(1).days, Some(7));
    assert_eq!(TimeWindowSelection::choose(2).days, Some(30));
    assert_eq!(TimeWindowSelection::choose(3).days, Some(90));
    for index in 0..4 {
        let selection = TimeWindowSelection::choose(index);
        assert_eq!(selection.page, 1);
        let request = request(selection.days, sort_pinned(), selection.page);
        let query = online_query(&request);
        assert_eq!(query.days, selection.days);
        assert_eq!(query.page, 1);
        assert_eq!(query.sort, sort_pinned());
    }
}

#[test]
fn a_page_one_request_after_a_change_carries_both_new_filters() {
    let request = request(Some(30), WorkshopSort::TopRated, 1);
    let query = online_query(&request);
    assert_eq!(query.page, 1);
    assert_eq!(query.days, Some(30));
    assert_eq!(query.sort, WorkshopSort::TopRated);
}

#[test]
fn the_online_fetch_receives_the_clicked_sort_window_and_page_one() {
    let sort_click = SortSelection::choose(WorkshopSort::TopRated);
    let window_click = TimeWindowSelection::choose(2);
    let request = request(window_click.days, sort_click.sort, sort_click.page);
    let result = browse_with(&request, Vec::new(), |app_id, query| {
        assert_eq!(app_id, 1158310);
        assert_eq!(query.sort, WorkshopSort::TopRated);
        assert_eq!(query.days, Some(30));
        assert_eq!(query.page, 1);
        assert_eq!(query.text, "Princes of Darkness+");
        assert!(query.collections == false);
        Err(crate::contracts::AppError::new(ErrorKind::Network, "simulated"))
    });
    assert!(result.is_err());
}

#[test]
fn an_out_of_order_browse_response_is_dropped_whole() {
    // Simulate: hot order clicked (epoch 1) and its slow response is still in
    // flight; a time window is then clicked (epoch 2) and completes first. The
    // old response arriving last must not pass the current-epoch check.
    let mut epoch = 0u64;
    let first_sort = begin_browse_request(&mut epoch);
    let second_window = begin_browse_request(&mut epoch);
    assert_eq!((first_sort, second_window), (1, 2));
    assert!(browse_response_is_current(epoch, second_window, true, true));
    assert!(!browse_response_is_current(epoch, first_sort, true, true));
    // Switching game also invalidates a response even if the epoch matched.
    assert!(!browse_response_is_current(epoch, second_window, false, true));
    // So does a request that changed without an epoch bump.
    assert!(!browse_response_is_current(epoch, second_window, true, false));
}

#[test]
fn an_online_timeout_never_falls_back_to_local_items() {
    let request = request(None, WorkshopSort::Trending, 1);
    let local = vec![item("3344414337", "Princes of Darkness+")];
    let result = browse_with(&request, local, |_, _| {
        Err(crate::contracts::AppError::new(ErrorKind::Network, "timeout"))
    });
    let error = result.expect_err("timeout must surface as an error");
    assert_eq!(error.kind, ErrorKind::Network);
    assert!(error.message.contains("timeout"));
}

#[test]
fn an_online_success_keeps_the_remote_rows_and_annotates_local_state() {
    let request = request(None, WorkshopSort::Trending, 1);
    let mut remote = item("3344414337", "Princes of Darkness+");
    remote.installed = false;
    let page = page(vec![remote.clone()]);
    let local = vec![item("3344414337", "Princes of Darkness+")];
    let result = browse_with(&request, local, |_, _| Ok(page)).expect("online page");
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.items[0].title, "Princes of Darkness+");
    assert!(result.items[0].installed);
}

#[test]
fn an_explicit_installed_scope_does_not_call_the_network() {
    let mut request = request(None, WorkshopSort::Trending, 1);
    request.scope = Scope::Installed;
    let local = vec![item("3344414337", "Princes of Darkness+")];
    let result = browse_with(&request, local, |_, _| {
        panic!("installed scope must be local-only")
    })
    .expect("local page");
    assert_eq!(result.source, "local");
    assert_eq!(result.items.len(), 1);
}

fn sort_pinned() -> WorkshopSort { WorkshopSort::TopRated }
fn sort_window(sort: WorkshopSort) -> bool {
    matches!(sort, WorkshopSort::Trending | WorkshopSort::TopRated)
}

fn request(days: Option<i32>, sort: WorkshopSort, page_number: u32) -> BrowseRequest {
    BrowseRequest {
        game_id: "ck3".into(),
        app_id: 1158310,
        query: "Princes of Darkness+".into(),
        tags: vec!["Overhaul".into()],
        excluded_tags: vec!["Fixes".into()],
        included_app_ids: vec![1158310],
        excluded_app_ids: vec![222],
        required_app_ids: vec![3315550, 3315550],
        show_incompatible: true,
        days,
        sort,
        scope: Scope::Mods,
        installed_filter: InstalledFilter::All,
        page: page_number,
        per_page: DEFAULT_PAGE_SIZE,
    }
}

fn item(id: &str, title: &str) -> WorkshopItem {
    WorkshopItem {
        app_id: 1158310,
        id: id.into(),
        title: title.into(),
        creator: "Paradox".into(),
        description: "Description".into(),
        preview_url: "https://images.steamusercontent.com/ugc/1/a".into(),
        preview_path: None,
        views: 1,
        subscriptions: 1,
        favorited: 1,
        vote_score: 1,
        created: 1,
        updated: 1,
        tags: vec!["Overhaul".into()],
        source: "network".into(),
        installed: true,
        local_path: None,
        update_available: false,
        dependency_ids: Vec::new(),
    }
}

fn page(items: Vec<WorkshopItem>) -> WorkshopPage {
    WorkshopPage {
        items,
        total: 30,
        page: 1,
        total_pages: 1,
        source: "network".into(),
        warning: None,
        update_count: 0,
        unknown_update_count: 0,
    }
}