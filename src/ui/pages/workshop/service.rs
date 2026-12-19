use super::super::*;
use super::state::*;
use super::state::Scope;
use std::collections::HashMap;
use crate::workshop;
use crate::workshop::online::{self, BrowseQuery};
use crate::workshop::WorkshopPage;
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
    if !request.scope.local() {
        match online::browse(
            request.app_id,
            &BrowseQuery {
                text: request.query.clone(),
                sort: request.sort,
                page: request.page,
                required_tags: request.tags.clone(),
                excluded_tags: request.excluded_tags.clone(),
                included_app_ids: request.included_app_ids.clone(),
                excluded_app_ids: request.excluded_app_ids.clone(),
                show_incompatible: request.show_incompatible,
                days: request.days,
                collections: request.scope == Scope::Collections,
                ..BrowseQuery::default()
            },
            cache,
            REQUEST_TIMEOUT,
        ) {
            Ok(mut page) => {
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
                return Ok(page);
            }
            Err(error) => return Err(error),
        }
    }
    let local = local
        .into_iter()
        .filter(|item| item.installed)
        .collect();
    Ok(local_page(request, local, None))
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
    let offset = (request.page.saturating_sub(1) as usize).saturating_mul(LOCAL_PAGE_SIZE);
    WorkshopPage {
        items: matched
            .into_iter()
            .skip(offset)
            .take(LOCAL_PAGE_SIZE)
            .collect(),
        total: total as u64,
        total_pages: total.div_ceil(LOCAL_PAGE_SIZE).max(1) as u32,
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
            "无法连接 Steam 创意工坊，请检查网络或代理后重试。",
            "Couldn't reach the Steam Workshop. Check the network or proxy and retry.",
        )
        .to_string(),
        _ => error.to_string(),
    }
}
