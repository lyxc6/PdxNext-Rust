//! Read-only public Steam Community Workshop service. Call from a worker.

use super::cache::{
    build_curl_command, parse_workshop_page_html, sanitize_curl_stderr, settings_for_cache_root,
    WorkshopPage,
};
use super::persistence::store_for_cache_root;
use super::WorkshopSort;
use crate::contracts::{AppError, AppResult, ErrorKind, WorkshopItem};
use crate::store::{now_ms, DocumentRepo};
use crate::settings::AppSettings;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const COMMUNITY: &str = "https://steamcommunity.com";
const ONLINE_CACHE_VERSION: u32 = 2;
const GALLERY_THUMB_WIDTH: u32 = 320;
const GALLERY_THUMB_HEIGHT: u32 = 180;
/// Page sizes Steam actually honours. 60 and 100 silently fall back to 30;
/// 15 and 50 were confirmed from the echoed `serverQuery` and `total_pages`.
pub const STEAM_PAGE_SIZES: [u32; 3] = [15, 30, 50];
pub const STEAM_PAGE_SIZE_DEFAULT: u32 = 30;

pub fn normalized_page_size(value: u32) -> u32 {
    if STEAM_PAGE_SIZES.contains(&value) {
        value
    } else {
        STEAM_PAGE_SIZE_DEFAULT
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowseQuery {
    pub text: String,
    pub sort: WorkshopSort,
    pub page: u32,
    pub per_page: u32,
    pub required_tags: Vec<String>,
    pub excluded_tags: Vec<String>,
    pub collections: bool,
    pub required_app_ids: Vec<u32>,
    pub included_app_ids: Vec<u32>,
    pub excluded_app_ids: Vec<u32>,
    pub show_incompatible: bool,
    pub days: Option<i32>,
}

impl Default for BrowseQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            sort: WorkshopSort::Relevance,
            page: 1,
            per_page: STEAM_PAGE_SIZE_DEFAULT,
            required_tags: Vec::new(),
            excluded_tags: Vec::new(),
            collections: false,
            required_app_ids: Vec::new(),
            included_app_ids: Vec::new(),
            excluded_app_ids: Vec::new(),
            show_incompatible: false,
            days: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnlineResult<T> {
    pub value: T,
    pub source: String,
    pub warning: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkshopLink {
    pub title: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelatedItem {
    pub id: String,
    pub title: String,
    pub preview_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DescriptionBlock {
    pub kind: DescriptionKind,
    pub text: String,
    pub url: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DescriptionKind {
    Paragraph,
    Heading,
    ListItem,
    Image,
    Link,
    Quote,
    Code,
    Divider,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersonaStatus {
    #[default]
    Unknown,
    Offline,
    Online,
    InGame,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkshopDetail {
    #[serde(default)]
    pub blocks: Vec<DescriptionBlock>,
    pub item: WorkshopItem,
    pub creator_id: Option<String>,
    pub creator_url: Option<String>,
    #[serde(default)]
    pub creator_avatar_url: Option<String>,
    #[serde(default)]
    pub creator_avatar_frame_url: Option<String>,
    #[serde(default)]
    pub creator_status: PersonaStatus,
    #[serde(default)]
    pub creator_status_text: Option<String>,
    pub images: Vec<String>,
    pub links: Vec<WorkshopLink>,
    pub dependencies: Vec<RelatedItem>,
    pub collection_items: Vec<RelatedItem>,
    pub collections_url: Option<String>,
    pub dependents_url: Option<String>,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkshopComment {
    pub author: String,
    pub author_url: Option<String>,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    #[serde(default)]
    pub author_avatar_frame_url: Option<String>,
    #[serde(default)]
    pub author_status: PersonaStatus,
    pub date: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkshopComments {
    pub items: Vec<WorkshopComment>,
    pub start: u32,
    pub total: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkshopChange {
    pub date: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterOption {
    pub value: String,
    pub label: String,
    pub app_id: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterGroup {
    pub title: String,
    pub options: Vec<FilterOption>,
}

pub fn filter_catalog(
    app_id: u32,
    cache_root: &Path,
    timeout_secs: u64,
) -> AppResult<OnlineResult<Vec<FilterGroup>>> {
    validate_app(app_id)?;
    let language = request_language(cache_root);
    let url = format!("{COMMUNITY}/workshop/browse/?appid={app_id}&section=readytouseitems&browsesort=trend&num_per_page=30&p=1&l={language}");
    cached_request(&format!("filters:{url}"), cache_root, || {
        parse_filter_catalog(&fetch(&url, cache_root, timeout_secs)?, app_id)
    })
}

pub fn browse(
    app_id: u32,
    query: &BrowseQuery,
    cache_root: &Path,
    timeout_secs: u64,
) -> AppResult<WorkshopPage> {
    validate_app(app_id)?;
    let url = browse_url(app_id, query, &request_language(cache_root));
    let OnlineResult {
        mut value,
        source,
        warning,
    } = cached_request(&url, cache_root, || {
        let html = fetch(&url, cache_root, timeout_secs)?;
        let page = parse_workshop_page_html(&html, app_id, query.page)?;
        if page.items.iter().any(|item| item.app_id != app_id) {
            return Err(invalid("Steam Workshop returned results for another game"));
        }
        Ok(page)
    })?;
    if source == "cache" {
        for item in &mut value.items {
            item.source = source.clone();
        }
    }
    value.source = source;
    value.warning = warning;
    Ok(value)
}

pub fn detail(
    app_id: u32,
    id: &str,
    cache_root: &Path,
    timeout_secs: u64,
) -> AppResult<OnlineResult<WorkshopDetail>> {
    validate_app(app_id)?;
    let id = validate_id(id)?;
    let language = request_language(cache_root);
    let url = format!("{COMMUNITY}/sharedfiles/filedetails/?id={id}&l={language}");
    // The detail payload is rendered in the request language: a title,
    // description or comment from an English response must never be shown
    // after switching to Chinese (or the reverse). Include the language in
    // the persisted key so an old language can only be a last resort offline.
    let detail_key = format!("{app_id}:{id}:{language}");
    let mut result = cached_detail(&detail_key, cache_root, || {
        parse_detail(&fetch(&url, cache_root, timeout_secs)?, app_id, &id)
    })?;
    if result.source == "cache" {
        result.value.item.source = result.source.clone();
    }
    Ok(result)
}

/// `start` is a zero-based comment offset, for example 0, 10, 20.
pub fn comments(
    id: &str,
    creator_id: &str,
    start: u32,
    count: u32,
    cache_root: &Path,
    timeout_secs: u64,
) -> AppResult<OnlineResult<WorkshopComments>> {
    let id = validate_id(id)?;
    let creator_id = validate_id(creator_id)?;
    let count = count.clamp(1, 30);
    let url = format!(
        "{COMMUNITY}/comment/PublishedFile_Public/render/{creator_id}/{id}/?start={start}&count={count}&l={}",
        request_language(cache_root)
    );
    cached_request(&url, cache_root, || {
        parse_comment_response(&fetch(&url, cache_root, timeout_secs)?, start, count)
    })
}

pub fn changelog(
    id: &str,
    cache_root: &Path,
    timeout_secs: u64,
) -> AppResult<OnlineResult<Vec<WorkshopChange>>> {
    changelog_page(id, 1, cache_root, timeout_secs)
}

pub fn changelog_page(
    id: &str,
    page: u32,
    cache_root: &Path,
    timeout_secs: u64,
) -> AppResult<OnlineResult<Vec<WorkshopChange>>> {
    let id = validate_id(id)?;
    let url = format!(
        "{COMMUNITY}/sharedfiles/filedetails/changelog/{id}?l={}&p={}",
        request_language(cache_root),
        page.max(1)
    );
    cached_request(&url, cache_root, || {
        parse_changelog(&fetch(&url, cache_root, timeout_secs)?)
    })
}

fn parse_filter_catalog(html: &str, app_id: u32) -> AppResult<Vec<FilterGroup>> {
    let script = html
        .split_once("id=\"valve-ssr-data\"")
        .and_then(|(_, tail)| tail.split_once('>'))
        .and_then(|(_, tail)| tail.split_once("</script>"))
        .ok_or_else(|| invalid("Steam Workshop filter catalog data was missing"))?
        .0;
    let ssr: Value =
        serde_json::from_str(script).map_err(|_| invalid("Invalid Steam Workshop catalog data"))?;
    let data = ssr
        .pointer("/props/pageProps/renderContext/queryData")
        .or_else(|| ssr.pointer("/renderContext/queryData"))
        .ok_or_else(|| invalid("Steam Workshop filter queries were missing"))?;
    let decoded;
    let data = if let Some(json) = data.as_str() {
        decoded = serde_json::from_str::<Value>(json)
            .map_err(|_| invalid("Invalid Steam Workshop filter queries"))?;
        &decoded
    } else {
        data
    };
    let queries = data["queries"]
        .as_array()
        .ok_or_else(|| invalid("Steam Workshop filter queries were missing"))?;
    let key = |query: &Value| {
        let key = &query["queryKey"];
        key.as_str()
            .and_then(|json| serde_json::from_str::<Value>(json).ok())
            .unwrap_or_else(|| key.clone())
    };
    let names: BTreeMap<_, _> = queries
        .iter()
        .filter_map(|query| {
            let key = key(query);
            if key[0] != "StoreItem" || key[2] != "default_info" {
                return None;
            }
            let id = key[1].as_str()?.strip_prefix("app_")?.parse::<u32>().ok()?;
            Some((id, query.pointer("/state/data/name")?.as_str()?))
        })
        .collect();
    let get = |name: &str| {
        queries.iter().find_map(|query| {
            let key = key(query);
            (key[0] == name && key[1].as_u64() == Some(u64::from(app_id)))
                .then(|| query.pointer("/state/data"))
                .flatten()
        })
    };
    let declared = get("declared_tags_v6");
    let required_dlc = get("workshop_required_dlc_v5");
    if declared.is_none() && required_dlc.is_none() {
        return Err(invalid(
            "Steam Workshop filter catalog did not match the requested game",
        ));
    }
    let mut groups: Vec<_> = declared
        .and_then(|data| data["readytouse_tags"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|group| {
            let options: Vec<_> = group["tags"]
                .as_array()?
                .iter()
                .filter_map(|tag| {
                    let value = tag["name"]
                        .as_str()
                        .filter(|tag| !tag.is_empty())
                        .or_else(|| tag["display_name"].as_str())?;
                    let label = tag["display_name"]
                        .as_str()
                        .filter(|label| !label.is_empty())
                        .unwrap_or(value);
                    Some(FilterOption {
                        value: value.into(),
                        label: label.into(),
                        app_id: None,
                    })
                })
                .collect();
            let title = group["name"]
                .as_str()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or("Category");
            (!options.is_empty()).then(|| FilterGroup {
                title: title.into(),
                options,
            })
        })
        .collect();
    let options: Vec<_> = required_dlc
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let id = u32::try_from(entry["appid"].as_u64()?)
                .ok()
                .filter(|id| *id != 0)?;
            let value = id.to_string();
            let label = names
                .get(&id)
                .map(|name| {
                    names
                        .get(&app_id)
                        .and_then(|game| name.strip_prefix(game)?.strip_prefix(": "))
                        .unwrap_or(name)
                })
                .unwrap_or(&value)
                .to_string();
            Some(FilterOption {
                value,
                label,
                app_id: Some(id),
            })
        })
        .collect();
    if !options.is_empty() {
        groups.push(FilterGroup {
            title: "Required DLC".into(),
            options,
        });
    }
    Ok(groups)
}

fn browse_url(app_id: u32, query: &BrowseQuery, language: &str) -> String {
    let text = query.text.trim();
    let sort = match query.sort {
        WorkshopSort::Relevance if !text.is_empty() => "textsearch",
        sort => sort.browse_sort(),
    };
    let section = if query.collections {
        "collections"
    } else {
        "readytouseitems"
    };
    let page = query.page.max(1);
    let per_page = normalized_page_size(query.per_page);
    let mut url = format!("{COMMUNITY}/workshop/browse/?appid={app_id}&section={section}&browsesort={sort}&num_per_page={per_page}&p={page}");
    let _ = language;
    if !text.is_empty() {
        append_param(&mut url, "searchtext", text);
    }
    if matches!(sort, "trend" | "toprated") {
        if let Some(days) = query.days {
            append_param(&mut url, "days", &days.to_string());
        }
    }
    for (name, tags) in [
        ("requiredtags[]", &query.required_tags),
        ("excludedtags[]", &query.excluded_tags),
    ] {
        for tag in tags
            .iter()
            .map(|tag| tag.trim())
            .filter(|tag| !tag.is_empty())
            .collect::<BTreeSet<_>>()
        {
            append_param(&mut url, name, tag);
        }
    }
    for (name, ids) in [
        ("appids_required_for_use[]", &query.required_app_ids),
        (
            "excluded_appids_required_for_use[]",
            &query.excluded_app_ids,
        ),
    ] {
        for id in ids
            .iter()
            .copied()
            .filter(|id| *id != 0)
            .collect::<BTreeSet<_>>()
        {
            append_param(&mut url, name, &id.to_string());
        }
    }
    for id in bounded_app_ids(&query.included_app_ids) {
        append_param(&mut url, "appids[]", &id.to_string());
    }
    if query.show_incompatible {
        append_param(&mut url, "requiredflags[]", "incompatible");
    }
    url
}

fn append_param(url: &mut String, name: &str, value: &str) {
    use std::fmt::Write;
    for (separator, part) in [('&', name), ('=', value)] {
        url.push(separator);
        for byte in part.bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                url.push(char::from(byte));
            } else {
                let _ = write!(url, "%{byte:02X}");
            }
        }
    }
}

fn parse_detail(html: &str, app_id: u32, id: &str) -> AppResult<WorkshopDetail> {
    let title = by_class(html, "workshopItemTitle")
        .map(plain_text)
        .filter(|title| !title.is_empty())
        .ok_or_else(|| page_error(html, "Steam Workshop item title was missing"))?;
    if let Some(found) = tags(html)
        .filter(|tag| tag.has_class("apphub_sectionTab"))
        .filter_map(|tag| tag.attr("href"))
        .find_map(|url| {
            url.split_once("steamcommunity.com/app/")?
                .1
                .split(|ch: char| !ch.is_ascii_digit())
                .next()?
                .parse::<u32>()
                .ok()
        })
    {
        if found != app_id {
            return Err(AppError::new(
                ErrorKind::NotFound,
                "Steam Workshop item belongs to another game",
            ));
        }
    }
    let description = by_class(html, "workshopItemDescription").unwrap_or_default();
    let blocks = parse_description_blocks(description);
    let creator = by_class(html, "friendBlockContent")
        .map(plain_text)
        .and_then(|text| text.lines().next().map(str::to_owned))
        .unwrap_or_default();
    // The friend block can expose only a numeric SteamID. Resolve the public
    // persona name from the same page payload; an unknown id keeps the value.
    let creator = detail_creator_names(html)
        .get(&creator)
        .cloned()
        .unwrap_or(creator);
    let creators_block = by_class(html, "creatorsBlock").unwrap_or_default();
    let (creator_avatar_url, creator_avatar_frame_url) = extract_avatar_layers(creators_block);
    let creator_status = tags(creators_block)
        .find(|tag| tag.has_class("playerAvatar") || tag.has_class("friendBlock"))
        .map(|tag| persona_status_from_tag(&tag))
        .unwrap_or(PersonaStatus::Unknown);
    let creator_status_text = by_class(creators_block, "friendSmallText")
        .map(plain_text)
        .filter(|text| !text.is_empty());
    let creator_url = by_class(html, "creatorsBlock").and_then(|block| {
        tags(block)
            .filter_map(|tag| safe_url(tag.attr("href")?))
            .find(|url| {
                url.starts_with(&format!("{COMMUNITY}/profiles/"))
                    || url.starts_with(&format!("{COMMUNITY}/id/"))
            })
    });
    let creator_id = html
        .split("PublishedFile_Public_")
        .skip(1)
        .find_map(|tail| {
            let (owner, item) = tail.split_once('_')?;
            (item.split(|ch: char| !ch.is_ascii_digit()).next()? == id)
                .then(|| validate_id(owner).ok())
                .flatten()
        })
        .or_else(|| {
            creator_url
                .as_deref()?
                .strip_prefix("https://steamcommunity.com/profiles/")?
                .split('/')
                .next()
                .and_then(|id| validate_id(id).ok())
        });
    let preview_url = tags(html)
        .find(|tag| tag.attr("property") == Some("og:image"))
        .and_then(|tag| safe_url(tag.attr("content")?))
        .unwrap_or_default();
    let mut images = Vec::new();
    // Prefer full-resolution screenshot URLs when Steam exposes them in the
    // page script so the inline detail showcase and lightbox stay crisp; fall
    // back to the highlight strip thumbnails otherwise. Description images
    // stay inline in the structured body and the preview is shown when no
    // separate gallery strip is present.
    if let Some(script) = html
        .split_once("var rgFullScreenshotURLs")
        .or_else(|| html.split_once("var rgScreenshotURLs"))
        .map(|(_, script)| script)
    {
        let gallery = script.split([';', '<']).next().unwrap_or_default();
        for value in gallery
            .split(['\'', '"'])
            .filter(|value| value.starts_with("https://"))
        {
            push_unique(&mut images, safe_url(value));
            if images.len() >= 21 {
                break;
            }
        }
    }
    if images.is_empty() {
        if let Some(strip) = by_id(html, "highlight_strip") {
            for tag in tags(strip).filter(|tag| tag.name() == "img").take(21) {
                push_unique(
                    &mut images,
                    tag.attr("src")
                        .and_then(safe_url)
                        .and_then(|url| gallery_thumbnail(Some(url))),
                );
            }
        }
    }
    let links = tags(description)
        .filter(|tag| tag.name() == "a")
        .filter_map(|tag| {
            Some(WorkshopLink {
                title: plain_text(tag.body()?),
                url: safe_url(tag.attr("href")?)?,
            })
        })
        .collect();

    let dependencies = related_links(
        by_id(html, "RequiredItems")
            .or_else(|| by_id(html, "requiredItemsContainer"))
            .or_else(|| by_class(html, "requiredItemsContainer"))
            .unwrap_or_default(),
        id,
    );
    let collection_items = parse_collection_children(html, id);
    let parent_url = |section| {
        tags(html)
            .filter_map(|tag| safe_url(tag.attr("href")?))
            .find(|url| {
                url.starts_with("https://steamcommunity.com/workshop/browse/")
                    && url.contains(section)
                    && query_value(url, "childpublishedfileid") == Some(id)
            })
    };
    let item = WorkshopItem {
        id: id.into(),
        app_id,
        title,
        creator,
        description: plain_text(description),
        preview_url,
        preview_path: None,
        views: stat_any(
            html,
            &[
                "Unique Visitors",
                "不重复访客数",
                "不重复访客",
                "独立访客",
                "不重複訪客數",
                "不重複訪客",
            ],
        ),
        subscriptions: stat_any(
            html,
            &[
                "Current Subscribers",
                "当前订阅者",
                "当前订户",
                "目前訂閱者",
                "目前訂戶",
            ],
        ),
        favorited: stat_any(
            html,
            &[
                "Current Favorites",
                "当前收藏人数",
                "当前收藏数",
                "当前收藏",
                "目前最愛人數",
                "目前最愛",
                "目前收藏人數",
                "目前收藏",
            ],
        ),
        vote_score: 0,
        created: 0,
        updated: 0,
        tags: tags(html)
            .filter(|tag| tag.has_class("workshopTags"))
            .filter_map(|tag| tag.body())
            .flat_map(tags)
            .filter(|tag| tag.name() == "a")
            .filter_map(|tag| tag.body().map(plain_text))
            .collect(),
        source: "steam".into(),
        installed: false,
        local_path: None,
        update_available: false,
        dependency_ids: dependencies
            .iter()
            .map(|dependency| dependency.id.clone())
            .collect(),
    };
    Ok(WorkshopDetail {
        item,
        creator_id,
        creator_url,
        creator_avatar_url,
        creator_avatar_frame_url,
        creator_status,
        creator_status_text,
        images,
        links,
        dependencies,
        collection_items,
        collections_url: parent_url("section=collections"),
        dependents_url: parent_url("section=readytouseitems"),
        url: format!("{COMMUNITY}/sharedfiles/filedetails/?id={id}"),
        blocks,
    })
}

/// Public collection markup has changed shape over time. Prefer the member
/// links with an explicit `sharedfile_` anchor; fall back to the legacy
/// `collectionItem` cards, which are useful for older cached pages and tests.
/// Unrelated required-item and description links never become collection
/// members.
pub(crate) fn parse_collection_children(html: &str, collection_id: &str) -> Vec<RelatedItem> {
    let mut items = Vec::new();
    let mut seen = BTreeSet::new();
    for tag in tags(html).filter(|tag| tag.has_class("collectionItem")) {
        let Some(raw_id) = tag.attr("id").and_then(|value| value.strip_prefix("sharedfile_"))
        else {
            continue;
        };
        let Ok(id) = validate_id(raw_id) else {
            continue;
        };
        if id == collection_id || !seen.insert(id.clone()) {
            continue;
        }
        let body = tag.body().unwrap_or_default();
        let title = by_class(body, "workshopItemTitle")
            .map(plain_text)
            .unwrap_or_default();
        let preview_url = tags(body)
            .find(|tag| tag.has_class("workshopItemPreviewImage"))
            .and_then(|tag| safe_url(tag.attr("src")?));
        items.push(RelatedItem {
            id,
            title,
            preview_url,
        });
    }
    if !items.is_empty() {
        return items;
    }
    let member_region = by_class(html, "collectionChildren").unwrap_or_default();
    for tag in tags(member_region).filter(|tag| tag.name() == "a") {
        let Some(href) = tag.attr("href") else {
            continue;
        };
        let url = decode_entities(href);
        let path = url.strip_prefix(COMMUNITY).unwrap_or(&url);
        let Some(raw_id) = query_value(&url, "id") else {
            continue;
        };
        let Ok(id) = validate_id(raw_id) else {
            continue;
        };
        if id == collection_id || !seen.insert(id.clone()) {
            continue;
        }
        let in_member_container = path.starts_with("/sharedfiles/filedetails/")
            || path.starts_with("/workshop/filedetails/");
        if !in_member_container {
            continue;
        }
        items.push(RelatedItem {
            id,
            title: tag.body().map(plain_text).unwrap_or_default(),
            preview_url: None,
        });
    }
    items
}


/// Public persona names keyed by SteamID from the detail page's SSR JSON.
fn detail_creator_names(html: &str) -> BTreeMap<String, String> {
    let Some(ssr) = detail_ssr_json(html) else {
        return BTreeMap::new();
    };
    let mut names = BTreeMap::new();
    collect_creator_names(&ssr, &mut names);
    names
}

fn detail_ssr_json(html: &str) -> Option<Value> {
    let marker = html
        .find("id=\"valve-ssr-data\"")
        .or_else(|| html.find("id='valve-ssr-data'"))?;
    let open_end = html[marker..].find('>')? + marker;
    let close_start = html[open_end..].find("</script>")? + open_end;
    serde_json::from_str::<Value>(html[open_end + 1..close_start].trim()).ok()
}

fn collect_creator_names(value: &Value, names: &mut BTreeMap<String, String>) {
    match value {
        Value::Object(object) => {
            if let (Some(id), Some(name)) = (
                object
                    .get("steamid")
                    .or_else(|| object.get("creator"))
                    .and_then(Value::as_str),
                object
                    .get("persona_name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty()),
            ) {
                names.insert(id.to_owned(), name.to_owned());
            }
            for child in object.values() {
                collect_creator_names(child, names);
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_creator_names(child, names);
            }
        }
        _ => {}
    }
}

fn request_language(cache_root: &Path) -> String {
    let settings = settings_for_cache_root(cache_root);
    match steam_language(&settings) {
        Some(language) => language,
        None if settings.language.starts_with("zh") => "schinese".to_string(),
        None => "english".to_string(),
    }
}

fn steam_language(settings: &AppSettings) -> Option<String> {
    let value = settings.language.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("auto") {
        return None;
    }
    let normalized = value.to_ascii_lowercase().replace(['-', '_'], "");
    let mapped = match normalized.as_str() {
        "schinese" | "chinesesimplified" | "zhcn" | "zh" | "zhhans" | "chinese" => "schinese",
        "tchinese" | "chinesetraditional" | "zhtw" | "zhhk" | "zhhant" => "tchinese",
        "japanese" | "ja" | "jp" => "japanese",
        "koreana" | "korean" | "ko" | "kr" => "koreana",
        "english" | "en" | "enus" | "engb" | "eng" => "english",
        _ => return None,
    };
    Some(mapped.to_owned())
}

fn gallery_thumbnail(url: Option<String>) -> Option<String> {
    let mut url = url?;
    if !url.contains("imw=") {
        url.push_str(if url.contains('?') { "&" } else { "?" });
        url.push_str(&format!("imw={GALLERY_THUMB_WIDTH}&imh={GALLERY_THUMB_HEIGHT}&ima=fit&impolicy=Letterbox&imcolor=%23000000&letterbox=true"));
    }
    Some(url)
}

fn parse_description_blocks(html: &str) -> Vec<DescriptionBlock> {
    let mut blocks = Vec::new();
    let mut pending = String::new();
    let mut pending_url: Option<String> = None;
    let flush = |blocks: &mut Vec<DescriptionBlock>,
                 pending: &mut String,
                 pending_url: &mut Option<String>| {
        let text = std::mem::take(pending).trim().to_owned();
        let url = pending_url.take();
        if !text.is_empty() {
            blocks.push(DescriptionBlock {
                kind: DescriptionKind::Paragraph,
                text,
                url,
            });
        }
    };
    let append_text = |pending: &mut String, raw: &str| {
        let text = plain_text(raw);
        if text.is_empty() {
            return;
        }
        if !pending.is_empty() {
            pending.push(' ');
        }
        pending.push_str(&text);
    };
    let consume_end = |tag: &Tag<'_>| {
        tag.closing()
            .map(|closing| html.len() - closing.rest.len())
    };
    let mut offset = 0;
    let mut skip_until = 0;
    for tag in tags(html) {
        let tag_start = html.len() - tag.rest.len() - tag.open.len() - 2;
        if tag_start < skip_until {
            continue;
        }
        if offset < tag_start {
            append_text(&mut pending, &html[offset..tag_start]);
        }
        let tag_end = html.len() - tag.rest.len();
        offset = tag_end;
        let name = tag.name();
        match name {
            "ul" | "ol" => {}
            "/ul" | "/ol" => flush(&mut blocks, &mut pending, &mut pending_url),
            "hr" => {
                flush(&mut blocks, &mut pending, &mut pending_url);
                blocks.push(DescriptionBlock {
                    kind: DescriptionKind::Divider,
                    text: String::new(),
                    url: None,
                });
            }
            "li" => {
                flush(&mut blocks, &mut pending, &mut pending_url);
                blocks.push(DescriptionBlock {
                    kind: DescriptionKind::ListItem,
                    text: plain_text(tag.body().unwrap_or_default()),
                    url: None,
                });
                if let Some(end) = consume_end(&tag) {
                    skip_until = end;
                    offset = end;
                }
            }
            "blockquote" => {
                flush(&mut blocks, &mut pending, &mut pending_url);
                let text = plain_text(tag.body().unwrap_or_default());
                if !text.is_empty() {
                    blocks.push(DescriptionBlock {
                        kind: DescriptionKind::Quote,
                        text,
                        url: None,
                    });
                }
                if let Some(end) = consume_end(&tag) {
                    skip_until = end;
                    offset = end;
                }
            }
            "div" if tag.has_class("bb_quote") => {
                flush(&mut blocks, &mut pending, &mut pending_url);
                let text = plain_text(tag.body().unwrap_or_default());
                if !text.is_empty() {
                    blocks.push(DescriptionBlock {
                        kind: DescriptionKind::Quote,
                        text,
                        url: None,
                    });
                }
                if let Some(end) = consume_end(&tag) {
                    skip_until = end;
                    offset = end;
                }
            }
            "pre" => {
                flush(&mut blocks, &mut pending, &mut pending_url);
                let text = preserve_block_text(tag.body().unwrap_or_default());
                if !text.is_empty() {
                    blocks.push(DescriptionBlock {
                        kind: DescriptionKind::Code,
                        text,
                        url: None,
                    });
                }
                if let Some(end) = consume_end(&tag) {
                    skip_until = end;
                    offset = end;
                }
            }
            "div" if tag.has_class("bb_code") => {
                flush(&mut blocks, &mut pending, &mut pending_url);
                let text = preserve_block_text(tag.body().unwrap_or_default());
                if !text.is_empty() {
                    blocks.push(DescriptionBlock {
                        kind: DescriptionKind::Code,
                        text,
                        url: None,
                    });
                }
                if let Some(end) = consume_end(&tag) {
                    skip_until = end;
                    offset = end;
                }
            }
            "div"
                if ["bb_h1", "bb_h2", "bb_h3"]
                    .into_iter()
                    .any(|class| tag.has_class(class)) =>
            {
                flush(&mut blocks, &mut pending, &mut pending_url);
                blocks.push(DescriptionBlock {
                    kind: DescriptionKind::Heading,
                    text: plain_text(tag.body().unwrap_or_default()),
                    url: None,
                });
                if let Some(end) = consume_end(&tag) {
                    skip_until = end;
                    offset = end;
                }
            }
            "br" | "/p" | "/div" => flush(&mut blocks, &mut pending, &mut pending_url),
            name if name.starts_with('h') && name[1..].chars().all(|ch| ch.is_ascii_digit()) => {
                flush(&mut blocks, &mut pending, &mut pending_url);
                blocks.push(DescriptionBlock {
                    kind: DescriptionKind::Heading,
                    text: plain_text(tag.body().unwrap_or_default()),
                    url: None,
                });
                if let Some(end) = consume_end(&tag) {
                    skip_until = end;
                    offset = end;
                }
            }
            "a" => {
                let text = plain_text(tag.body().unwrap_or_default());
                let href = tag.attr("href").and_then(safe_url).map(unwrap_steam_linkfilter);
                if !text.is_empty() {
                    if pending.trim().is_empty() {
                        if let Some(url) = href {
                            blocks.push(DescriptionBlock {
                                kind: DescriptionKind::Link,
                                text,
                                url: Some(url),
                            });
                        } else {
                            append_text(&mut pending, &text);
                        }
                    } else {
                        append_text(&mut pending, &text);
                        if pending_url.is_none() {
                            pending_url = href;
                        }
                    }
                }
                if let Some(end) = consume_end(&tag) {
                    skip_until = end;
                    offset = end;
                }
            }
            "img" => {
                let src = tag.attr("src").and_then(safe_url);
                if let Some(src) = src {
                    flush(&mut blocks, &mut pending, &mut pending_url);
                    blocks.push(DescriptionBlock {
                        kind: DescriptionKind::Image,
                        text: src.clone(),
                        url: Some(src),
                    });
                }
            }
            _ => {}
        }
    }
    if offset < html.len() {
        append_text(&mut pending, &html[offset..]);
    }
    flush(&mut blocks, &mut pending, &mut pending_url);
    blocks.retain(|block| block.kind == DescriptionKind::Divider || !block.text.is_empty());
    blocks
}

fn preserve_block_text(raw: &str) -> String {
    let with_newlines = raw
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<BR>", "\n")
        .replace("<BR/>", "\n")
        .replace("<BR />", "\n");
    let mut text = String::with_capacity(with_newlines.len());
    let mut in_tag = false;
    for ch in with_newlines.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    decode_entities(&text).trim().to_owned()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Unwrap Steam's `steamcommunity.com/linkfilter/?u=...` (or legacy `?url=...`)
/// redirect wrapper back to its real destination URL when valid.
pub fn unwrap_steam_linkfilter(url: String) -> String {
    let lower = url.to_ascii_lowercase();
    let is_linkfilter = lower.starts_with("https://steamcommunity.com/linkfilter/")
        || lower.starts_with("http://steamcommunity.com/linkfilter/");
    if !is_linkfilter {
        return url;
    }
    let Some((_, query)) = url.split_once('?') else {
        return url;
    };
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if key.eq_ignore_ascii_case("u") || key.eq_ignore_ascii_case("url") {
            let decoded = percent_decode(value);
            if let Some(clean) = safe_url(&decoded) {
                return clean;
            }
        }
    }
    url
}

/// Extract a Steam Workshop published file id from a Steam Community filedetails URL.
pub fn parse_workshop_file_id(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://steamcommunity.com/")
        .or_else(|| url.strip_prefix("http://steamcommunity.com/"))?;
    let (path, query) = rest.split_once('?')?;
    if !matches!(
        path,
        "sharedfiles/filedetails/"
            | "sharedfiles/filedetails"
            | "workshop/filedetails/"
            | "workshop/filedetails"
    ) {
        return None;
    }
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if key.eq_ignore_ascii_case("id") {
            let digits = value.trim();
            if !digits.is_empty() && digits.parse::<u64>().is_ok_and(|id| id != 0) {
                return Some(digits.to_string());
            }
        }
    }
    None
}

/// Steam accepts at most five app IDs in one browse filter.
fn bounded_app_ids(ids: &[u32]) -> Vec<u32> {
    ids.iter()
        .copied()
        .filter(|id| *id != 0)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(5)
        .collect()
}
fn stat_any(html: &str, labels: &[&str]) -> u64 {
    let Some(table) = by_class(html, "stats_table") else {
        return 0;
    };
    tags(table)
        .filter(|tag| tag.name() == "tr")
        .filter_map(|tag| tag.body())
        .find_map(|row| {
            let mut cells = tags(row)
                .filter(|tag| tag.name() == "td")
                .filter_map(|tag| tag.body().map(plain_text));
            let value = cells.next()?;
            let label = cells.next()?;
            let label = label.trim();
            labels
                .iter()
                .any(|candidate| label == *candidate)
                .then(|| {
                    value
                        .chars()
                        .filter(|ch| ch.is_ascii_digit())
                        .collect::<String>()
                        .parse()
                        .ok()
                })
                .flatten()
        })
        .unwrap_or_default()
}

fn related_links(html: &str, current_id: &str) -> Vec<RelatedItem> {
    let mut seen = BTreeSet::new();
    tags(html)
        .filter(|tag| tag.name() == "a")
        .filter_map(|tag| {
            let url = decode_entities(tag.attr("href")?);
            let path = url.strip_prefix(COMMUNITY).unwrap_or(&url);
            if !path.starts_with("/sharedfiles/filedetails/")
                && !path.starts_with("/workshop/filedetails/")
            {
                return None;
            }
            let id = validate_id(query_value(&url, "id")?).ok()?;
            (id != current_id && seen.insert(id.clone())).then(|| RelatedItem {
                id,
                title: tag.body().map(plain_text).unwrap_or_default(),
                preview_url: None,
            })
        })
        .collect()
}

fn query_value<'a>(url: &'a str, key: &str) -> Option<&'a str> {
    url.split_once('?')?
        .1
        .split(['&', '#'])
        .filter_map(|param| param.split_once('='))
        .find_map(|(name, value)| (key == name).then_some(value))
}

fn parse_comment_response(json: &str, start: u32, count: u32) -> AppResult<WorkshopComments> {
    let response: Value = serde_json::from_str(json)
        .map_err(|_| invalid("Invalid Steam Workshop comments response"))?;
    if response["success"] != true {
        return Err(invalid("Steam Workshop comments request was rejected"));
    }
    let total = response["total_count"]
        .as_u64()
        .or_else(|| response["total_count"].as_str()?.parse().ok())
        .ok_or_else(|| invalid("Steam Workshop comment count was missing"))?;
    let html = response["comments_html"]
        .as_str()
        .ok_or_else(|| invalid("Steam Workshop comments were missing"))?;
    let items: Vec<_> = tags(html)
        .filter(|tag| tag.has_class("commentthread_comment"))
        .filter_map(|tag| {
            let block = tag.body()?;
            let author = by_class(block, "commentthread_author_link")?;
            let author = tags(author)
                .find(|tag| tag.name() == "bdi")
                .and_then(|tag| tag.body())
                .unwrap_or(author);
            let author_url = tags(block)
                .find(|tag| tag.has_class("commentthread_author_link"))
                .and_then(|tag| safe_url(tag.attr("href")?));
            let avatar_tag = tags(block).find(|tag| tag.has_class("playerAvatar"));
            let author_status = avatar_tag
                .as_ref()
                .map(persona_status_from_tag)
                .unwrap_or(PersonaStatus::Unknown);
            let avatar_block = by_class(block, "commentthread_comment_avatar").unwrap_or(block);
            let (author_avatar_url, author_avatar_frame_url) = extract_avatar_layers(avatar_block);
            let date = by_class(block, "commentthread_comment_timestamp")
                .map(plain_text)
                .unwrap_or_default();
            let text = plain_text(by_class(block, "commentthread_comment_text")?);
            Some(WorkshopComment {
                author: plain_text(author),
                author_url,
                author_avatar_url,
                author_avatar_frame_url,
                author_status,
                date,
                text,
            })
        })
        .take(count as usize)
        .collect();
    if items.is_empty() && u64::from(start) < total {
        return Err(invalid("Steam Workshop comment markup could not be parsed"));
    }
    Ok(WorkshopComments {
        items,
        start,
        total,
    })
}

/// Extract `(avatar_url, frame_url)` from a Steam `playerAvatar` or
/// `creatorsBlock` fragment.
///
/// Steam places `<div class="profile_avatar_frame"><img ...></div>` *before*
/// the real avatar `<img>` inside the container. Naive `.find("img")` picks
/// the transparent frame instead of the user's avatar.
fn extract_avatar_layers(html: &str) -> (Option<String>, Option<String>) {
    let mut frame_url = None;
    let mut frame_range = None;
    if let Some(frame_tag) = tags(html).find(|tag| tag.has_class("profile_avatar_frame")) {
        let start = html.len() - frame_tag.rest.len() - frame_tag.open.len() - 2;
        let end = frame_tag
            .closing()
            .map(|closing| html.len() - closing.rest.len())
            .unwrap_or(html.len() - frame_tag.rest.len());
        if let Some(body) = frame_tag.body() {
            frame_url = tags(body)
                .find(|tag| tag.name() == "img")
                .and_then(|tag| {
                    tag.attr("srcset")
                        .and_then(preferred_srcset_url)
                        .or_else(|| tag.attr("src").and_then(safe_url))
                });
        }
        frame_range = Some(start..end);
    }
    let avatar_url = tags(html)
        .filter(|tag| tag.name() == "img")
        .filter(|tag| {
            let pos = html.len() - tag.rest.len() - tag.open.len() - 2;
            frame_range
                .as_ref()
                .is_none_or(|range| !range.contains(&pos))
        })
        .find_map(|tag| {
            tag.attr("srcset")
                .and_then(preferred_srcset_url)
                .or_else(|| tag.attr("src").and_then(safe_url))
        });
    (avatar_url, frame_url)
}

fn persona_status_from_tag(tag: &Tag<'_>) -> PersonaStatus {
    if tag.has_class("in-game") {
        PersonaStatus::InGame
    } else if tag.has_class("online") {
        PersonaStatus::Online
    } else if tag.has_class("offline") {
        PersonaStatus::Offline
    } else {
        PersonaStatus::Unknown
    }
}

fn preferred_srcset_url(srcset: &str) -> Option<String> {
    let decoded = decode_entities(srcset);
    let mut best: Option<String> = None;
    for candidate in decoded.split(',') {
        let mut parts = candidate.split_whitespace();
        let Some(url) = parts.next().and_then(safe_url) else {
            continue;
        };
        if parts.next() == Some("2x") {
            return Some(url);
        }
        if best.is_none() {
            best = Some(url);
        }
    }
    best
}

fn parse_changelog(html: &str) -> AppResult<Vec<WorkshopChange>> {
    let changes: Vec<_> = tags(html)
        .filter(|tag| tag.has_class("changeLogCtn"))
        .filter_map(|tag| {
            let block = tag.body()?;
            let heading = tags(block).find(|tag| tag.has_class("headline"))?;
            let date = plain_text(heading.body()?);
            let note = tags(block)
                .find(|tag| tag.name() == "p" && tag.attr("id").is_some())?
                .body()?;
            Some(WorkshopChange {
                date: date.strip_prefix("Update:").unwrap_or(&date).trim().into(),
                text: plain_text(note),
            })
        })
        .collect();
    if changes.is_empty() && !plain_text(html).contains("There are no change notes") {
        return Err(page_error(
            html,
            "Steam Workshop change notes could not be parsed",
        ));
    }
    Ok(changes)
}

fn page_error(html: &str, fallback: &str) -> AppError {
    if by_class(html, "error_ctn").is_some() {
        return AppError::new(ErrorKind::NotFound, "Steam Workshop item is unavailable");
    }
    invalid(fallback)
}

// The legacy Community pages are HTML fragments, including nested divs in
// descriptions and comments. Scan opening/closing tags without treating text
// inside quoted attributes, comments, or script bodies as markup.
#[derive(Clone, Copy)]
struct Tag<'a> {
    open: &'a str,
    rest: &'a str,
}

fn tags(mut html: &str) -> impl Iterator<Item = Tag<'_>> {
    std::iter::from_fn(move || loop {
        let (_, tail) = html.split_once('<')?;
        html = tail;
        if let Some(comment) = html.strip_prefix("!--") {
            html = comment.split_once("-->")?.1;
            continue;
        }
        if !html
            .trim_start_matches('/')
            .starts_with(|ch: char| ch.is_ascii_alphabetic())
        {
            continue;
        }
        let mut quote = None;
        let end = html.bytes().position(|byte| match (quote, byte) {
            (Some(current), byte) if current == byte => {
                quote = None;
                false
            }
            (None, b'\'' | b'"') => {
                quote = Some(byte);
                false
            }
            (None, b'>') => true,
            _ => false,
        })?;
        let tag = Tag {
            open: &html[..end],
            rest: &html[end + 1..],
        };
        html = tag.rest;
        if matches!(tag.name(), "script" | "style") {
            let closing = if tag.name() == "script" {
                "</script>"
            } else {
                "</style>"
            };
            html = html.split_once(closing).map_or("", |(_, rest)| rest);
        }
        return Some(tag);
    })
}

impl<'a> Tag<'a> {
    fn name(&self) -> &'a str {
        self.open
            .split(|ch: char| ch.is_ascii_whitespace() || ch == '>')
            .next()
            .unwrap_or_default()
            .trim_end_matches('/')
    }

    fn attr(&self, key: &str) -> Option<&'a str> {
        let mut input = &self.open[self.name().len()..];
        while !input.trim_start().is_empty() {
            input = input.trim_start();
            let end = input
                .find(|ch: char| ch.is_ascii_whitespace() || ch == '=')
                .unwrap_or(input.len());
            let name = &input[..end];
            input = input[end..].trim_start();
            let Some(value) = input.strip_prefix('=') else {
                continue;
            };
            input = value.trim_start();
            let value = if input.starts_with(['\'', '"']) {
                let quote = input.as_bytes()[0] as char;
                let (value, tail) = input[1..].split_once(quote)?;
                input = tail;
                value
            } else {
                let end = input.find(char::is_whitespace).unwrap_or(input.len());
                let value = &input[..end];
                input = &input[end..];
                value
            };
            if name.eq_ignore_ascii_case(key) {
                return Some(value);
            }
        }
        None
    }

    fn has_class(&self, class: &str) -> bool {
        self.attr("class")
            .is_some_and(|list| list.split_ascii_whitespace().any(|name| name == class))
    }

    fn closing(&self) -> Option<Tag<'a>> {
        let name = self.name();
        let mut depth = 1;
        for tag in tags(self.rest) {
            if tag.name() == name {
                depth += usize::from(!tag.open.ends_with('/'));
            } else if tag.name().strip_prefix('/') == Some(name) {
                depth -= 1;
                if depth == 0 {
                    return Some(tag);
                }
            }
        }
        None
    }

    fn body(&self) -> Option<&'a str> {
        let closing = self.closing()?;
        let len = self.rest.len() - closing.rest.len() - closing.open.len() - 2;
        Some(&self.rest[..len])
    }
}

fn by_id<'a>(html: &'a str, id: &str) -> Option<&'a str> {
    tags(html).find(|tag| tag.attr("id") == Some(id))?.body()
}

fn by_class<'a>(html: &'a str, class: &str) -> Option<&'a str> {
    tags(html).find(|tag| tag.has_class(class))?.body()
}

fn plain_text(html: &str) -> String {
    let mut result = String::new();
    let mut offset = 0;
    for tag in tags(html) {
        let start = html.len() - tag.rest.len() - tag.open.len() - 2;
        result.push_str(&html[offset..start].replace(['\r', '\n'], " "));
        match tag.name() {
            "br" | "/p" | "/div" | "/li" | "/blockquote" => result.push('\n'),
            "li" => result.push_str("• "),
            _ => {}
        }
        offset = html.len() - tag.rest.len();
    }
    result.push_str(&html[offset..].replace(['\r', '\n'], " "));
    decode_entities(&result)
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

fn decode_entities(mut text: &str) -> String {
    let mut decoded = String::with_capacity(text.len());
    while let Some((before, tail)) = text.split_once('&') {
        decoded.push_str(before);
        let entity = tail
            .split_once(';')
            .filter(|(entity, _)| entity.len() <= 12);
        let replacement = entity.and_then(|(entity, rest)| {
            let ch = match entity {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                "ndash" => '–',
                "mdash" => '—',
                "hellip" => '…',
                number if number.starts_with("#x") || number.starts_with("#X") => {
                    char::from_u32(u32::from_str_radix(&number[2..], 16).ok()?)?
                }
                number if number.starts_with('#') => char::from_u32(number[1..].parse().ok()?)?,
                _ => return None,
            };
            Some((ch, rest))
        });
        if let Some((ch, remaining)) = replacement {
            decoded.push(ch);
            text = remaining;
        } else {
            decoded.push('&');
            text = tail;
        }
    }
    decoded.push_str(text);
    decoded
}

fn safe_url(value: &str) -> Option<String> {
    let url = decode_entities(value);
    if url.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return None;
    }
    if url.starts_with('/') && !url.starts_with("//") {
        return Some(format!("{COMMUNITY}{url}"));
    }
    (url.starts_with("https://") || url.starts_with("http://")).then_some(url)
}

fn push_unique(values: &mut Vec<String>, value: Option<String>) {
    if let Some(value) = value {
        if !values.contains(&value) {
            values.push(value);
        }
    }
}

fn validate_app(app_id: u32) -> AppResult<()> {
    if app_id == 0 {
        return Err(invalid("Invalid Steam App ID"));
    }
    Ok(())
}

fn validate_id(id: &str) -> AppResult<String> {
    id.trim()
        .parse::<u64>()
        .ok()
        .filter(|id| *id != 0)
        .map(|id| id.to_string())
        .ok_or_else(|| invalid("Invalid Steam ID"))
}

fn invalid(message: &str) -> AppError {
    AppError::new(ErrorKind::InvalidData, message)
}

fn fetch(url: &str, cache_root: &Path, timeout_secs: u64) -> AppResult<String> {
    let proxy = settings_for_cache_root(cache_root).effective_proxy();
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    // The transport takes an output path. curl writes to stdout for `-`.
    let mut command = build_curl_command(
        curl,
        url,
        Path::new("-"),
        &timeout_secs.clamp(1, 60).to_string(),
        proxy.as_deref(),
    );
    command.args([
        "--max-filesize",
        "16777216",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
    ]);
    let response = command.output().map_err(|error| {
        AppError::new(
            ErrorKind::Network,
            format!("Steam Workshop transport: {error}"),
        )
    })?;
    if !response.status.success() {
        let stderr =
            sanitize_curl_stderr(&String::from_utf8_lossy(&response.stderr), proxy.as_deref());
        return Err(AppError::new(
            ErrorKind::Network,
            format!("Steam Workshop: {stderr}"),
        ));
    }
    String::from_utf8(response.stdout)
        .map_err(|_| invalid("Invalid Steam Workshop response encoding"))
}

fn cached_request<T: Serialize + DeserializeOwned>(
    key: &str,
    cache_root: &Path,
    load: impl FnOnce() -> AppResult<T>,
) -> AppResult<OnlineResult<T>> {
    let documents = store_for_cache_root(cache_root)
        .ok()
        .map(|store| store.repos().documents);
    if let Some(documents) = &documents {
        import_legacy_online_cache(documents, cache_root);
    }
    let document_key = format!(
        "workshop-online-v{}/{:x}.json",
        ONLINE_CACHE_VERSION,
        Sha256::digest(key.as_bytes())
    );
    match load() {
        Ok(value) => {
            let warning = serde_json::to_string(&value)
                .map_err(|error| AppError::new(ErrorKind::InvalidData, error.to_string()))
                .and_then(|json| match &documents {
                    Some(documents) => documents.put(&document_key, &json),
                    None => Ok(()),
                })
                .err()
                .map(|error| format!("Workshop cache: {}", error.message));
            Ok(OnlineResult {
                value,
                source: "network".into(),
                warning,
            })
        }
        Err(error) if matches!(error.kind, ErrorKind::Network | ErrorKind::InvalidData) => {
            let cached = documents
                .as_ref()
                .and_then(|documents| documents.get(&document_key).ok().flatten())
                .and_then(|json| serde_json::from_str(&json).ok());
            match cached {
                Some(value) => Ok(OnlineResult {
                    value,
                    source: "cache".into(),
                    warning: Some(error.message),
                }),
                None => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

/// Detail pages are cached by published file id and language in
/// `workshop_pages` so a dependency or collection opened later can be
/// resolved without the URL, and a language switch never reuses stale text.
fn cached_detail<T: Serialize + DeserializeOwned>(
    key: &str,
    cache_root: &Path,
    load: impl FnOnce() -> AppResult<T>,
) -> AppResult<OnlineResult<T>> {
    let repo = store_for_cache_root(cache_root)
        .ok()
        .map(|store| store.repos().workshop);
    match load() {
        Ok(value) => {
            let warning = serde_json::to_string(&value)
                .map_err(|error| AppError::new(ErrorKind::InvalidData, error.to_string()))
                .and_then(|json| match &repo {
                    Some(repo) => repo.set_page(key, now_ms(), &json),
                    None => Ok(()),
                })
                .err()
                .map(|error| format!("Workshop cache: {}", error.message));
            Ok(OnlineResult {
                value,
                source: "network".into(),
                warning,
            })
        }
        Err(error) if matches!(error.kind, ErrorKind::Network | ErrorKind::InvalidData) => {
            let cached = repo
                .as_ref()
                .and_then(|repo| repo.get_page(key).ok().flatten())
                .and_then(|(_, payload)| serde_json::from_str(&payload).ok());
            match cached {
                Some(value) => Ok(OnlineResult {
                    value,
                    source: "cache".into(),
                    warning: Some(error.message),
                }),
                None => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

const ONLINE_CACHE_IMPORT_MARKER: &str = "workshop-online-v1-imported";

/// Import the old per-request JSON files once. They stay on disk as a backup.
fn import_legacy_online_cache(documents: &DocumentRepo, cache_root: &Path) {
    if documents
        .get(ONLINE_CACHE_IMPORT_MARKER)
        .ok()
        .flatten()
        .is_some()
    {
        return;
    }
    let directory = if cache_root.file_name().and_then(|name| name.to_str())
        == Some("workshop-cache")
    {
        cache_root.join("workshop-online-v1")
    } else if cache_root.join("workshop-cache").is_dir() {
        cache_root.join("workshop-cache").join("workshop-online-v1")
    } else {
        cache_root.join("workshop-online-v1")
    };
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return;
    };
    let mut imported = false;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if documents
            .put(&format!("workshop-online-v1/{name}"), &text)
            .is_ok()
        {
            imported = true;
        }
    }
    if imported {
        let _ = documents.put(
            ONLINE_CACHE_IMPORT_MARKER,
            "{\"source\":\"workshop-online-v1\",\"mode\":\"one-time\"}",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn browse_url_combines_search_sort_filters_and_page() {
        let app_id = 1158310;
        let mut query = BrowseQuery {
            text: " 地图 & Rails ".into(),
            sort: WorkshopSort::TopRated,
            page: 2,
            required_tags: vec!["Transport".into(), "Map".into(), "Map".into()],
            excluded_tags: vec!["Deprecated".into()],
            collections: true,
            required_app_ids: vec![234, 123, 234],
            show_incompatible: true,
            days: Some(7),
            ..BrowseQuery::default()
        };
        let url = browse_url(app_id, &query, "english");
        assert!(url.contains("section=collections&browsesort=toprated&num_per_page=30&p=2"));
        assert!(!url.contains("&l="));
        assert!(url.contains("searchtext=%E5%9C%B0%E5%9B%BE%20%26%20Rails"));
        assert!(url.contains("&days=7&requiredtags%5B%5D=Map&requiredtags%5B%5D=Transport"));
        assert!(url.contains("excludedtags%5B%5D=Deprecated"));
        assert!(url.contains("appids_required_for_use%5B%5D=123&appids_required_for_use%5B%5D=234"));
        assert!(url.contains("requiredflags%5B%5D=incompatible"));
        query.required_tags.reverse();
        assert_eq!(url, browse_url(app_id, &query, "english"));
        query.sort = WorkshopSort::Relevance;
        assert!(browse_url(app_id, &query, "english").contains("browsesort=textsearch"));
        query.text.clear();
        assert!(browse_url(app_id, &query, "english").contains("browsesort=trend"));
    }

    #[test]
    fn cache_preserves_empty_pages_and_isolates_requests() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "pdx-workshop-online-{}-{stamp}",
            std::process::id()
        ));
        let offline = || AppError::new(ErrorKind::Network, "offline");
        let empty = Vec::<u32>::new();
        let first = cached_request("game/one?p=2", &directory, || Ok(empty.clone())).unwrap();
        assert_eq!(first.source, "network");
        let cached =
            cached_request::<Vec<u32>>("game/one?p=2", &directory, || Err(offline())).unwrap();
        assert_eq!(cached.value, empty);
        assert_eq!(cached.source, "cache");
        assert_eq!(cached.warning.as_deref(), Some("offline"));
        assert!(cached_request::<Vec<u32>>("game/one?p=3", &directory, || Err(offline())).is_err());
        assert!(
            cached_request::<Vec<u32>>("game/one?p=2", &directory, || Err(AppError::new(
                ErrorKind::NotFound,
                "deleted"
            )))
            .is_err()
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn parses_detail_relations_and_handles_wrong_game() {
        let html = r##"
            <a class="apphub_sectionTab" href="https://steamcommunity.com/app/255710">All</a>
            <meta property="og:image" content="https://images.example/cover.jpg">
            <div class="workshopItemTitle">Search &amp; filter</div>
            <div class="creatorsBlock"><a href="https://steamcommunity.com/id/author">Author</a>
            <div class="friendBlockContent">Author<br><span>Offline</span></div></div>
            <div class="workshopItemDescription"><div>Intro &lt;3</div>
            <a href="https://example.org/?a=1&amp;b=2">Docs</a><img src="https://images.example/embedded.jpg"></div>
            <div class="requiredItemsContainer" id="RequiredItems">
              <a href="https://steamcommunity.com/workshop/filedetails/?id=42"><div>Required</div></a>
            </div>
            <div id="sharedfile_43" class="collectionItem"><div class="workshopItemTitle">Member</div></div>
            <a href="https://steamcommunity.com/workshop/browse/?section=collections&amp;childpublishedfileid=41">Collections</a>
            <script>InitializeCommentThread("PublishedFile_Public", "PublishedFile_Public_76561198340914723_41", {});</script>
        "##;
        let detail = parse_detail(html, 255710, "41").unwrap();
        assert_eq!(detail.item.title, "Search & filter");
        assert_eq!(detail.item.description, "Intro <3\nDocs");
        assert_eq!(detail.item.creator, "Author");
        assert_eq!(detail.creator_id.as_deref(), Some("76561198340914723"));
        assert_eq!(detail.item.dependency_ids, ["42"]);
        assert_eq!(detail.collection_items[0].id, "43");
        assert!(detail.images.is_empty());
        assert!(detail.blocks.iter().any(|block| {
            block.url.as_deref() == Some("https://images.example/embedded.jpg")
        }));
        assert_eq!(detail.links[0].url, "https://example.org/?a=1&b=2");
        assert!(detail.collections_url.is_some());
        assert_eq!(
            parse_detail(html, 394360, "41").unwrap_err().kind,
            ErrorKind::NotFound
        );
    }

    #[test]
    fn parses_paged_comments_and_changelog_markup() {
        let response = json!({"success": true, "total_count": 11, "comments_html": r#"
            <div class="commentthread_comment responsive_body_text">
            <a class="hoverunderline commentthread_author_link" href="https://steamcommunity.com/id/profile"><bdi>Player</bdi></a>
            <span class="commentthread_comment_timestamp">12 Dec</span>
            <div class="commentthread_comment_text">中文 &amp; &amp; A<br>&#x1F642;</div></div>
        "#});
        let comments = parse_comment_response(&response.to_string(), 10, 10).unwrap();
        assert_eq!(comments.total, 11);
        assert_eq!(comments.start, 10);
        assert_eq!(comments.items[0].text, "中文 & & A\n🙂");
        assert_eq!(comments.items[0].author, "Player");
        let changes = parse_changelog(
            r#"
            <div class="detailBox workshopAnnouncement noFooter changeLogCtn">
                <div class="changelog headline">Update: 13 Dec</div>
                <div style="clear: inline-end"></div>
                <p id="1670924686">Improved<br>Fixed &amp; added features</p>
                <div class="commentsLink changeLog">Discuss this update</div>
            </div>
        "#,
        )
        .unwrap();
        assert_eq!(changes[0].date, "13 Dec");
        assert_eq!(changes[0].text, "Improved\nFixed & added features");
        assert!(parse_changelog("<p>There are no change notes</p>")
            .unwrap()
            .is_empty());
        assert!(parse_changelog("<html>Steam unavailable</html>").is_err());
    }

    #[test]
    fn catalogs_use_requested_game_and_steam_filter_values() {
        let queries = json!({"queries": [
            {"queryKey": ["declared_tags_v6",766], "state": {"data": {"readytouse_tags": []}}},
            {"queryKey": ["declared_tags_v6",255710], "state": {"data": {"readytouse_tags": [
                {"name":"", "tags":[{"name":"Map", "display_name":"Maps"}]}
            ]}}},
            {"queryKey": ["workshop_required_dlc_v5",255710], "state": {"data": [{"appid":2225940,"count":5}]}},
            {"queryKey": ["StoreItem","app_255710","default_info"], "state": {"data":{"name":"Cities: Skylines"}}},
            {"queryKey": ["StoreItem","app_2225940","default_info"], "state": {"data":{"name":"Cities: Skylines: DLC"}}}
        ]});
        let payload =
            json!({"props":{"pageProps":{"renderContext":{"queryData":queries.to_string()}}}});
        let html = format!(r#"<script id="valve-ssr-data">{payload}</script>"#);
        let groups = parse_filter_catalog(&html, 255710).unwrap();
        assert_eq!(groups[0].options[0].value, "Map");
        assert_eq!(groups[0].options[0].label, "Maps");
        assert_eq!(groups[1].options[0].app_id, Some(2225940));
        assert_eq!(groups[1].options[0].label, "DLC");
        assert!(parse_filter_catalog(&html, 394360).is_err());
    }
}


/// Test-only access to the exact browse URL so page-level tests can assert
/// which parameters reach Steam without making the builder public API.
#[cfg(test)]
pub(crate) fn browse_url_for_test(app_id: u32, query: &BrowseQuery, language: &str) -> String {
    browse_url(app_id, query, language)
}

#[cfg(test)]
mod b1_regression_tests {
    use super::*;

    #[test]
    fn steam_browse_url_keeps_every_filter_and_supported_page_size() {
        let query = BrowseQuery {
            text: "Princes of Darkness".into(),
            sort: WorkshopSort::Trending,
            page: 3,
            per_page: 50,
            required_tags: vec!["Overhaul".into(), "Total Conversion".into()],
            excluded_tags: vec!["Fixes".into()],
            collections: false,
            required_app_ids: vec![3315550],
            included_app_ids: vec![1158310, 1158310, 0],
            excluded_app_ids: vec![222],
            show_incompatible: true,
            days: Some(30),
        };
        let url = browse_url(1158310, &query, "schinese");
        assert!(url.contains("num_per_page=50&p=3"));
        assert!(!url.contains("&l="));
        assert!(url.contains("browsesort=trend"));
        assert!(url.contains("days=30"));
        assert!(url.contains("requiredtags%5B%5D=Overhaul"));
        assert!(!url.contains("tag_types"));
        assert!(url.contains("excludedtags%5B%5D=Fixes"));
        assert!(url.contains("appids_required_for_use%5B%5D=3315550"));
        assert!(url.contains("appids%5B%5D=1158310"));
        assert!(url.contains("excluded_appids_required_for_use%5B%5D=222"));
        assert!(url.contains("requiredflags%5B%5D=incompatible"));
        assert!(url.contains("searchtext=Princes%20of%20Darkness"));
    }

    #[test]
    fn every_browse_parameter_changes_the_cache_key() {
        let base = BrowseQuery {
            text: "Princes".into(),
            sort: WorkshopSort::Trending,
            ..BrowseQuery::default()
        };
        let url = browse_url(1158310, &base, "english");
        let variants = [
            BrowseQuery { text: "Other".into(), ..base.clone() },
            BrowseQuery { per_page: 15, ..base.clone() },
            BrowseQuery { per_page: 50, ..base.clone() },
            BrowseQuery { page: 2, ..base.clone() },
            BrowseQuery { sort: WorkshopSort::TopRated, ..base.clone() },
            BrowseQuery { required_tags: vec!["Tag".into()], ..base.clone() },
            BrowseQuery { excluded_tags: vec!["Tag".into()], ..base.clone() },
            BrowseQuery { collections: true, ..base.clone() },
            BrowseQuery { required_app_ids: vec![3315550], ..base.clone() },
            BrowseQuery { included_app_ids: vec![1158310], ..base.clone() },
            BrowseQuery { excluded_app_ids: vec![222], ..base.clone() },
            BrowseQuery { show_incompatible: true, ..base.clone() },
            BrowseQuery { days: Some(7), ..base.clone() },
        ];
        for variant in variants {
            assert_ne!(url, browse_url(1158310, &variant, "english"), "{variant:?}");
        }
        // Browse URLs intentionally omit `&l=` (see browse_url_combines_search_sort_filters_and_page);
        // language isolation is enforced on detail cache keys instead.
        assert_eq!(url, browse_url(1158310, &base, "schinese"));
    }

    #[test]
    fn detail_cache_is_isolated_by_language_key() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "pdx-workshop-detail-{}-{stamp}",
            std::process::id()
        ));
        let offline = || AppError::new(ErrorKind::Network, "offline");
        let english_key = "1158310:3344414337:english";
        let chinese_key = "1158310:3344414337:schinese";
        cached_detail(english_key, &directory, || Ok("English title".to_string())).unwrap();
        assert!(cached_detail::<String>(chinese_key, &directory, || Err(offline())).is_err());
        let cached = cached_detail::<String>(english_key, &directory, || Err(offline())).unwrap();
        assert_eq!(cached.value, "English title");
        assert_eq!(cached.source, "cache");
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn steam_description_keeps_headings_lists_links_and_inline_image_positions() {
        let html = r#"<div class="bb_h3">Features</div>Intro <a href="https://example.com/guide">guide</a><br><ul class="bb_ul"><li>First item</li><li>Second item</li></ul><img src="https://images.steamusercontent.com/ugc/1/a"><br>After"#;
        let blocks = parse_description_blocks(html);
        assert_eq!(blocks[0].kind, DescriptionKind::Heading);
        assert_eq!(blocks[0].text, "Features");
        assert!(blocks.iter().any(|block| block.text == "Intro guide"));
        assert!(blocks.iter().any(|block| block.kind == DescriptionKind::ListItem && block.text == "First item"));
        assert!(blocks.iter().any(|block| block.kind == DescriptionKind::ListItem && block.text == "Second item"));
        let image = blocks
            .iter()
            .position(|block| block.kind == DescriptionKind::Image && block.text.contains("/ugc/1/a"))
            .expect("inline image");
        assert_eq!(image + 2, blocks.len());
        assert_eq!(blocks.last().unwrap().text, "After");
    }

    #[test]
    fn bare_workshop_links_are_links_not_images_and_external_img_is_image() {
        let html = r#"<div class="bb_h1"> 12 Support Companies </div>Not compatible with Ironman<br>6 Support Companies updated:<br><a class="bb_link" href="https://steamcommunity.com/sharedfiles/filedetails/?id=2962681550" target="_blank">https://steamcommunity.com/sharedfiles/filedetails/?id=2962681550</a><br>8 Support Companies updated:<br><a class="bb_link" href="https://steamcommunity.com/sharedfiles/filedetails/?id=3576436151">https://steamcommunity.com/sharedfiles/filedetails/?id=3576436151</a><br><img src="https://i.imgur.com/fVVaDCS.gif" />"#;
        let blocks = parse_description_blocks(html);
        let links: Vec<_> = blocks
            .iter()
            .filter(|block| block.kind == DescriptionKind::Link)
            .collect();
        assert_eq!(links.len(), 2);
        assert_eq!(
            parse_workshop_file_id(links[0].url.as_deref().unwrap()).as_deref(),
            Some("2962681550")
        );
        assert_eq!(
            parse_workshop_file_id(links[1].url.as_deref().unwrap()).as_deref(),
            Some("3576436151")
        );
        let images: Vec<_> = blocks
            .iter()
            .filter(|block| block.kind == DescriptionKind::Image)
            .collect();
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].url.as_deref(), Some("https://i.imgur.com/fVVaDCS.gif"));
    }

    #[test]
    fn linkfilter_and_rich_bb_blocks_are_parsed() {
        let html = r#"<a href="https://steamcommunity.com/linkfilter/?u=https%3A%2F%2Fexample.com%2Fdocs%3Fa%3D1">Docs</a><br><div class="bb_quote">Quoted note</div><div class="bb_code">line1<br>line2</div><hr>"#;
        let blocks = parse_description_blocks(html);
        assert_eq!(blocks[0].kind, DescriptionKind::Link);
        assert_eq!(blocks[0].text, "Docs");
        assert_eq!(blocks[0].url.as_deref(), Some("https://example.com/docs?a=1"));
        assert_eq!(blocks[1].kind, DescriptionKind::Quote);
        assert_eq!(blocks[1].text, "Quoted note");
        assert_eq!(blocks[2].kind, DescriptionKind::Code);
        assert_eq!(blocks[2].text, "line1\nline2");
        assert_eq!(blocks[3].kind, DescriptionKind::Divider);
    }

    #[test]
    fn parses_workshop_file_id_from_steam_urls() {
        assert_eq!(
            parse_workshop_file_id("https://steamcommunity.com/sharedfiles/filedetails/?id=2962686641").as_deref(),
            Some("2962686641")
        );
        assert_eq!(
            parse_workshop_file_id("https://steamcommunity.com/workshop/filedetails/?l=schinese&id=12345").as_deref(),
            Some("12345")
        );
        assert_eq!(
            parse_workshop_file_id("https://steamcommunity.com/sharedfiles/filedetails/discussions/2962686641"),
            None
        );
        assert_eq!(
            parse_workshop_file_id("https://example.com/sharedfiles/filedetails/?id=12345"),
            None
        );
    }

    #[test]
    fn creator_persona_names_are_resolved_from_the_same_detail_payload() {
        let html = r##"<script id="valve-ssr-data">{"props":{"creator_player_link_details":[{"public_data":{"steamid":"76561198000000001","persona_name":"Princes of Darkness Team"}}]}}</script><div class="friendBlockContent">76561198000000001</div>"##;
        let names = detail_creator_names(html);
        assert_eq!(
            names.get("76561198000000001").map(String::as_str),
            Some("Princes of Darkness Team")
        );
        assert!(detail_creator_names("<div>plain</div>").is_empty());
    }

    #[test]
    fn only_the_three_steam_page_sizes_are_accepted() {
        assert_eq!(STEAM_PAGE_SIZES, [15, 30, 50]);
        for size in STEAM_PAGE_SIZES {
            assert_eq!(normalized_page_size(size), size);
        }
        assert_eq!(normalized_page_size(0), 30);
        assert_eq!(normalized_page_size(60), 30);
        assert_eq!(normalized_page_size(100), 30);
    }

    #[test]
    fn gallery_thumbnails_are_small_and_full_urls_are_not_replaced() {
        let url = "https://images.steamusercontent.com/ugc/1/a".to_string();
        let thumb = gallery_thumbnail(Some(url)).unwrap();
        assert!(thumb.contains("imw=320&imh=180"));
        let query = "https://images.steamusercontent.com/ugc/1/a?imw=116".to_string();
        assert_eq!(gallery_thumbnail(Some(query.clone())), Some(query));
    }

    #[test]
    fn parses_chinese_and_english_stats_table() {
        let zh = r#"
            <table class="stats_table">
                <tr><td>74,180</td><td>不重复访客数</td></tr>
                <tr><td>31,055</td><td>当前订阅者</td></tr>
                <tr><td>2,564</td><td>当前收藏人数</td></tr>
            </table>
        "#;
        assert_eq!(stat_any(zh, &["Unique Visitors", "不重复访客数", "独立访客"]), 74180);
        assert_eq!(stat_any(zh, &["Current Subscribers", "当前订阅者"]), 31055);
        assert_eq!(stat_any(zh, &["Current Favorites", "当前收藏人数", "当前收藏"]), 2564);
    }

    #[test]
    fn parses_comment_avatars_and_persona_status() {
        let payload = serde_json::json!({
            "success": true,
            "total_count": 1,
            "comments_html": r#"<div class="commentthread_comment"><div class="commentthread_comment_author"><div class="commentthread_comment_avatar playerAvatar in-game"><div class="profile_avatar_frame"><img src="https://shared.fastly.steamstatic.com/community_assets/images/items/123/frame.png"></div><a href="https://steamcommunity.com/profiles/123"><img src="https://avatars.akamai.steamstatic.com/abc.jpg" srcset="https://avatars.akamai.steamstatic.com/abc.jpg 1x, https://avatars.akamai.steamstatic.com/abc_medium.jpg 2x"></a></div><a class="commentthread_author_link" href="https://steamcommunity.com/profiles/123"><bdi>Tester</bdi></a><div class="commentthread_comment_timestamp">now</div></div><div class="commentthread_comment_text">hello</div></div>"#
        });
        let parsed = parse_comment_response(&payload.to_string(), 0, 10).unwrap();
        assert_eq!(parsed.items.len(), 1);
        assert_eq!(parsed.items[0].author_status, PersonaStatus::InGame);
        assert_eq!(
            parsed.items[0].author_avatar_url.as_deref(),
            Some("https://avatars.akamai.steamstatic.com/abc_medium.jpg")
        );
        assert_eq!(
            parsed.items[0].author_avatar_frame_url.as_deref(),
            Some("https://shared.fastly.steamstatic.com/community_assets/images/items/123/frame.png")
        );
    }
}
