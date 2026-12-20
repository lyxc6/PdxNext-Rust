use super::super::*;
use super::state::*;
use super::state::Scope;
use std::collections::HashMap;
use crate::workshop;
use crate::workshop::online::{self, BrowseQuery};
use crate::workshop::{WorkshopPage, WorkshopSort};
pub(super) fn split_workshop_tags(value: &str) -> Vec<String> {
    value
        .split([',', '，'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Minimal item for a direct open; the detail request fills the real data.
pub(super) fn direct_workshop_item(app_id: u32, id: u64) -> WorkshopItem {
    WorkshopItem {
        id: id.to_string(),
        app_id,
        title: String::new(),
        creator: String::new(),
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
        source: "steam".to_string(),
        installed: false,
        local_path: None,
        update_available: false,
        dependency_ids: Vec::new(),
    }
}

/// Whether the comments tab still needs its first request.
///
/// The creator id only arrives with the detail page, so a tab clicked while
/// the page is loading must be picked up once the page arrives.
pub(super) fn should_load_comments(tab: DetailTab, has_comments: bool, loading: bool) -> bool {
    tab == DetailTab::Comments && !has_comments && !loading
}

/// Only an explicit subscription change may start the Steamworks host.
///
/// Status reads and retries use the cached readback and public Workshop web
/// pages, so entering the page never loads the target game's Steam DLL.
pub(super) fn requires_steam_host(intent: Option<bool>) -> bool {
    intent.is_some()
}

pub(super) fn browse(
    game: &GameInstallation,
    request: &BrowseRequest,
    cache: &std::path::Path,
) -> AppResult<WorkshopPage> {
    let libraries = crate::games::steam_libraries();
    let local = workshop::scan_workshop_with_cache(game, &libraries, cache).unwrap_or_default();
    browse_with(request, local, |app_id, query| {
        online::browse(app_id, query, cache, REQUEST_TIMEOUT)
    })
}

/// Browse with the local scan and the online fetch injected.
///
/// Online scopes only ever return what the ASCII Steam fetch produced. A
/// timeout or other network error is returned as-is: local items annotate
/// installed state on a successful online page but never replace it. Only an
/// explicit Installed scope skips the network and pages the local scan.
pub(super) fn browse_with(
    request: &BrowseRequest,
    local: Vec<WorkshopItem>,
    fetch_online: impl FnOnce(u32, &BrowseQuery) -> AppResult<WorkshopPage>,
) -> AppResult<WorkshopPage> {
    if request.scope.local() {
        let installed = local.into_iter().filter(|item| item.installed).collect();
        return Ok(local_page(request, installed, None));
    }
    let mut page = fetch_online(request.app_id, &online_query(request))?;
    let installed: HashMap<_, _> = local.iter().map(|item| (&item.id, item)).collect();
    for row in &mut page.items {
        if let Some(item) = installed.get(&row.id) {
            row.installed = item.installed;
            row.update_available = item.update_available;
            row.local_path = item.local_path.clone();
            row.preview_path = item
                .preview_path
                .clone()
                .or_else(|| row.preview_path.clone());
        }
    }
    Ok(page)
}

/// Whether a completed browse request may still update the page.
///
/// `load_workshop_page` bumps `browse_epoch` before every request, so two
/// requests in flight settle out of order: only the response matching the
/// latest epoch is current. The request itself is compared as well, so a
/// response can never land after the visible request changed without an
/// epoch bump. The check runs before any state, cache or image work so a
/// slow old response is dropped whole, not merged into newer rows.
pub(super) fn browse_response_is_current(
    current_epoch: u64,
    response_epoch: u64,
    same_workshop: bool,
    request_is_current: bool,
) -> bool {
    current_epoch == response_epoch && same_workshop && request_is_current
}

/// Begin a new browse request by advancing the page epoch. Every click that
/// starts a request calls this; a response carries the epoch it was started
/// with and is compared against the current one when it completes.
pub(super) fn begin_browse_request(epoch: &mut u64) -> u64 {
    *epoch = epoch.wrapping_add(1);
    *epoch
}

/// A sort click from the hot panel: choosing an order closes the panel,
/// returns to page one and requests the new order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SortSelection {
    pub(super) sort: WorkshopSort,
    pub(super) panel_open: bool,
    pub(super) page: u32,
}

impl SortSelection {
    pub(super) fn choose(sort: WorkshopSort) -> Self {
        Self {
            sort,
            panel_open: false,
            page: 1,
        }
    }
}

/// A time-window click: 0=Any, 1=7, 2=30, 3=90 days. Choosing one returns to
/// page one; the time window only applies to Trending and Top rated, which is
/// where the controls are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TimeWindowSelection {
    pub(super) days: Option<i32>,
    pub(super) page: u32,
}

impl TimeWindowSelection {
    pub(super) fn choose(index: usize) -> Self {
        Self {
            days: match index {
                1 => Some(7),
                2 => Some(30),
                3 => Some(90),
                _ => None,
            },
            page: 1,
        }
    }
}

/// Map the UI request onto the Steam query. Every field that can change the
/// result set is carried over, including the required-DLC ids, so the online
/// cache key (the resulting URL) fully isolates each query.
pub(super) fn online_query(request: &BrowseRequest) -> BrowseQuery {
    let mut required_app_ids = request.required_app_ids.clone();
    required_app_ids.sort_unstable();
    required_app_ids.dedup();
    BrowseQuery {
        text: request.query.clone(),
        sort: request.sort,
        page: request.page,
        per_page: request.per_page,
        required_tags: request.tags.clone(),
        excluded_tags: request.excluded_tags.clone(),
        included_app_ids: request.included_app_ids.clone(),
        excluded_app_ids: request.excluded_app_ids.clone(),
        required_app_ids,
        show_incompatible: request.show_incompatible,
        days: request.days,
        collections: request.scope == Scope::Collections,
    }
}

pub(super) fn local_page(
    request: &BrowseRequest,
    mut items: Vec<WorkshopItem>,
    warning: Option<String>,
) -> WorkshopPage {
    let (update_count, unknown_update_count) = update_evidence(&items);
    if request.scope == Scope::Installed {
        items.retain(|item| match request.installed_filter {
            InstalledFilter::All => true,
            InstalledFilter::Updates => item.update_available,
            InstalledFilter::Unknown => !item.update_available && item.updated == 0,
        });
    }
    let matched =
        workshop::filter_sort_workshop(&items, &request.query, &request.tags, request.sort);
    let total = matched.len();
    let page_size = request.per_page as usize;
    let offset = (request.page.saturating_sub(1) as usize).saturating_mul(page_size);
    WorkshopPage {
        items: matched.into_iter().skip(offset).take(page_size).collect(),
        total: total as u64,
        total_pages: total.div_ceil(page_size).max(1) as u32,
        page: request.page,
        source: "local".to_string(),
        warning,
        update_count,
        unknown_update_count,
    }
}

/// Confirmed updates and items whose update state cannot be decided from the
/// local Steam manifest alone. Installed items without a remote timestamp are
/// unknown, never counted as up to date.
pub(super) fn update_evidence(items: &[WorkshopItem]) -> (u64, u64) {
    let updates = items
        .iter()
        .filter(|item| item.installed && item.update_available)
        .count() as u64;
    let unknown = items
        .iter()
        .filter(|item| item.installed && !item.update_available && item.updated == 0)
        .count() as u64;
    (updates, unknown)
}

/// One short, localized message for the page banner.
pub(super) fn workshop_error_message(error: &AppError, lang: Lang) -> String {
    match error.kind {
        ErrorKind::Network => pick(
            lang,
            "无法连接 Steam 创意工坊，请检查网络或代理后重试。未用本地结果替代。",
            "Couldn't reach the Steam Workshop. Check the network or proxy and retry. Local results were not substituted.",
        )
        .to_string(),
        _ => error.to_string(),
    }
}
