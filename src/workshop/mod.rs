//! Steam Workshop discovery, public browsing, and account actions.

mod cache;
pub(crate) mod catalog;
mod catalog_data;
pub mod collection;
mod images;
pub mod local_progress;
mod metadata;
pub mod online;
mod persistence;
pub mod subscription;
mod translation;

pub use cache::{
    legacy_cached_workshop_items, load_cached_workshop_items, parse_workshop_page_html,
    refresh_workshop_page, store_cached_workshop_items, workshop_browse_url, WorkshopPage,
};
pub use images::{
    cached_workshop_image, load_workshop_backdrop, load_workshop_cover,
    load_workshop_description_image, load_workshop_image, workshop_image_cache_stats,
};
pub use persistence::{load_workshop_preferences, save_workshop_preferences, WorkshopPreferences};
pub(crate) use images::{load_remote_cover, load_remote_image};
pub(crate) use cache::{atomic_write, build_curl_command};
pub use metadata::parse_dependency_ids;
pub(crate) fn sanitize_curl_stderr(stderr: &str, proxy: Option<&str>) -> String {
    cache::sanitize_curl_stderr(stderr, proxy)
}
pub use translation::translate_workshop_text;
pub(crate) use translation::translate_workshop_text_while;

use crate::contracts::{AppError, AppResult, ErrorKind, GameInstallation, WorkshopItem};
use crate::steam;
use metadata::{
    parse_appworkshop, parse_descriptor_text, parse_metadata_json, ParsedDescriptor,
    ParsedMetadata, WorkshopAcfState,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const THUMBNAIL_CANDIDATES: &[&str] = &[
    "thumbnail.png",
    "thumbnail.jpg",
    "thumbnail.jpeg",
    "thumbnail.webp",
    "thumbnail.bmp",
    "thumbnail.dds",
    "thumbnail.gif",
];

// This catalog is independent of the formats the launcher can edit. Steam
// serves browse/detail for launch-only titles such as Cities and Prison Architect.
const WORKSHOP_APPS: &[(&str, u32)] = &[
    ("ck3", 1158310),
    ("victoria3", 529340),
    ("stellaris", 281990),
    ("eu4", 236850),
    ("eu5", 3450310),
    ("hoi4", 394360),
    ("imperator_rome", 859580),
    ("cities_skylines", 255710),
    ("ck2", 203770),
    ("prison_architect_pc_console", 233450),
    ("aow4", 1669000),
    ("aow_planetfall", 718850),
    ("surviving_mars", 464920),
    ("surviving_mars_relaunched", 3215050),
    ("surviving_the_aftermath", 684450),
    ("foundry", 983870),
    ("star_trek_infinite", 1622900),
    ("millenia", 1268590),
    ("empire_of_sin", 604540),
    ("stardeus", 1380910),
];

pub fn workshop_app_id(game: &GameInstallation) -> Option<u32> {
    known_workshop_app(&game.id)
        .or_else(|| known_workshop_app(&game.raw_game_id))
        .or_else(|| steam::app_id_for_game(game).filter(|app_id| supports_workshop_app(*app_id)))
}

pub fn supports_workshop_app(app_id: u32) -> bool {
    WORKSHOP_APPS.iter().any(|(_, known)| *known == app_id)
}

pub(crate) fn known_workshop_app(game_id: &str) -> Option<u32> {
    let id = game_id.to_ascii_lowercase();
    let id = match id.as_str() {
        "cities_v2" => "cities_skylines",
        "prison_architect" => "prison_architect_pc_console",
        "infinite" => "star_trek_infinite",
        "surviving_aftermath" => "surviving_the_aftermath",
        other => other,
    };
    WORKSHOP_APPS
        .iter()
        .find_map(|(known, app_id)| (*known == id).then_some(*app_id))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkshopSort {
    Relevance,
    Trending,
    TopRated,
    Recent,
    Updated,
    Subscribers,
}

impl WorkshopSort {
    pub const ALL: [WorkshopSort; 6] = [
        Self::Relevance,
        Self::Trending,
        Self::TopRated,
        Self::Recent,
        Self::Updated,
        Self::Subscribers,
    ];

    pub fn browse_sort(self) -> &'static str {
        match self {
            Self::Relevance | Self::Trending => "trend",
            Self::TopRated => "toprated",
            Self::Recent => "mostrecent",
            Self::Updated => "lastupdated",
            Self::Subscribers => "totaluniquesubscribers",
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Relevance => "相关",
            Self::Trending => "最热门",
            Self::TopRated => "最受好评",
            Self::Recent => "最近发行",
            Self::Updated => "最新更新",
            Self::Subscribers => "订阅最多",
        }
    }
}

/// Scan locally installed Workshop content for a game.
///
/// Missing libraries, offline Steam, or empty content directories produce an
/// empty list rather than an error. Broken metadata falls back to descriptor
/// data or the directory id so one bad item never hides the rest.
pub fn scan_workshop(
    game: &GameInstallation,
    libraries: &[PathBuf],
) -> AppResult<Vec<WorkshopItem>> {
    let Some(app_id) = steam::app_id_for_game(game) else {
        return Ok(Vec::new());
    };
    let acf_state = find_appworkshop(libraries, app_id)
        .and_then(|path| fs::read_to_string(path).ok())
        .map(|text| parse_appworkshop(&text))
        .unwrap_or_default();
    let mut items: BTreeMap<String, WorkshopItem> = BTreeMap::new();

    for library in libraries {
        let content_root = library
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join(app_id.to_string());
        for dir in sorted_child_dirs(&content_root) {
            let Some(id) = dir.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if id.trim().is_empty() {
                continue;
            }
            let item = load_local_item(&dir, id, app_id, &acf_state);
            items.insert(id.to_string(), item);
        }
    }

    // Also honour launcher descriptors that may point at relocated Workshop
    // content, and numeric Workshop-shaped folders under the mod directory.
    if let Ok(entries) = fs::read_dir(&game.mod_path) {
        let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                let Some(id) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if id.chars().all(|ch| ch.is_ascii_digit())
                    && path.join(".metadata").join("metadata.json").is_file()
                    && !items.contains_key(id)
                {
                    items.insert(
                        id.to_string(),
                        load_local_item(&path, id, app_id, &acf_state),
                    );
                }
                continue;
            }
            if !path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("mod"))
            {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let descriptor = parse_descriptor_text(&text);
            let id = descriptor.remote_file_id.clone().or_else(|| {
                let stem = path.file_stem()?.to_string_lossy();
                stem.strip_prefix("ugc_").map(str::to_string)
            });
            let Some(id) = id else {
                continue;
            };
            if !id.chars().all(|ch| ch.is_ascii_digit()) || items.contains_key(&id) {
                continue;
            }
            let Some(content_dir) = resolve_descriptor_content_dir(
                &path,
                descriptor.path.as_deref(),
                &game.mod_path,
                libraries,
                app_id,
                &id,
            ) else {
                continue;
            };
            items.insert(
                id.clone(),
                load_local_item(&content_dir, &id, app_id, &acf_state),
            );
        }
    }

    let mut result: Vec<WorkshopItem> = items.into_values().collect();
    result.sort_by(|left, right| compare_ids(&left.id, &right.id));
    Ok(result)
}

/// Load a single locally installed Workshop item.
pub fn load_workshop_item(
    game: &GameInstallation,
    libraries: &[PathBuf],
    workshop_id: &str,
) -> AppResult<WorkshopItem> {
    scan_workshop(game, libraries)?
        .into_iter()
        .find(|item| item.id == workshop_id)
        .ok_or_else(|| {
            AppError::new(
                ErrorKind::NotFound,
                format!(
                    "Workshop item {workshop_id} is not installed locally for {}",
                    game.id
                ),
            )
        })
}

/// Local scan merged with cached public Workshop metadata.
///
/// Local install paths and thumbnails always win; cached non-empty descriptions
/// fill gaps, and cached-only items are returned as `source = "cache"`,
/// `installed = false`.
pub fn scan_workshop_with_cache(
    game: &GameInstallation,
    libraries: &[PathBuf],
    cache_root: &Path,
) -> AppResult<Vec<WorkshopItem>> {
    let app_id = steam::app_id_for_game(game);
    let mut local = scan_workshop(game, libraries)?;
    let Some(app_id) = app_id else {
        return Ok(local);
    };
    let cached = load_cached_workshop_items(cache_root, app_id);
    let mut local_by_id: HashMap<String, usize> = local
        .iter()
        .enumerate()
        .map(|(index, item)| (item.id.clone(), index))
        .collect();
    for cached_item in cached {
        if let Some(index) = local_by_id.get(&cached_item.id).copied() {
            let local_item = &mut local[index];
            let local_updated = local_item.updated;
            if local_item.title.trim().is_empty() || local_item.title == local_item.id {
                local_item.title = cached_item.title.clone();
            }
            if local_item.description.trim().is_empty() {
                local_item.description = cached_item.description.clone();
            }
            if local_item.creator.trim().is_empty() {
                local_item.creator = cached_item.creator.clone();
            }
            if local_item.preview_url.trim().is_empty() {
                local_item.preview_url = cached_item.preview_url.clone();
            }
            if local_item.tags.is_empty() {
                local_item.tags = cached_item.tags.clone();
            }
            if local_item.dependency_ids.is_empty() {
                local_item.dependency_ids = cached_item.dependency_ids.clone();
            }
            if local_item.views == 0 {
                local_item.views = cached_item.views;
            }
            if local_item.subscriptions == 0 {
                local_item.subscriptions = cached_item.subscriptions;
            }
            if local_item.favorited == 0 {
                local_item.favorited = cached_item.favorited;
            }
            if local_item.vote_score == 0 {
                local_item.vote_score = cached_item.vote_score;
            }
            if local_item.created == 0 {
                local_item.created = cached_item.created;
            }
            if cached_item.updated > local_updated && local_updated > 0 {
                local_item.updated = cached_item.updated;
                local_item.update_available = true;
            }
        } else {
            let mut cached_only = cached_item;
            cached_only.installed = false;
            cached_only.local_path = None;
            cached_only.update_available = false;
            cached_only.source = "cache".to_string();
            local_by_id.insert(cached_only.id.clone(), local.len());
            local.push(cached_only);
        }
    }
    local.sort_by(|left, right| compare_ids(&left.id, &right.id));
    Ok(local)
}

/// Filter and sort Workshop items without I/O.
pub fn filter_sort_workshop(
    items: &[WorkshopItem],
    query: &str,
    required_tags: &[String],
    sort: WorkshopSort,
) -> Vec<WorkshopItem> {
    let query = query.trim().to_ascii_lowercase();
    let tokens: Vec<&str> = query.split_whitespace().collect();
    let required_tags: Vec<String> = required_tags
        .iter()
        .map(|tag| tag.trim().to_ascii_lowercase())
        .filter(|tag| !tag.is_empty())
        .collect();
    let mut matched: Vec<WorkshopItem> = items
        .iter()
        .filter(|item| {
            if !required_tags.is_empty() {
                let item_tags: Vec<String> = item
                    .tags
                    .iter()
                    .map(|tag| tag.to_ascii_lowercase())
                    .collect();
                if !required_tags
                    .iter()
                    .all(|required| item_tags.iter().any(|tag| tag == required))
                {
                    return false;
                }
            }
            if tokens.is_empty() {
                return true;
            }
            let haystack = format!(
                "{} {} {} {} {}",
                item.title,
                item.description,
                item.id,
                item.creator,
                item.tags.join(" ")
            )
            .to_ascii_lowercase();
            tokens.iter().all(|token| haystack.contains(token))
        })
        .cloned()
        .collect();

    match sort {
        WorkshopSort::Relevance => {
            if !query.is_empty() {
                matched.sort_by(|left, right| {
                    let left_score = relevance_score(left, &query);
                    let right_score = relevance_score(right, &query);
                    right_score
                        .cmp(&left_score)
                        .then_with(|| right.subscriptions.cmp(&left.subscriptions))
                        .then_with(|| compare_ids(&left.id, &right.id))
                });
            }
        }
        WorkshopSort::Trending => matched.sort_by(|left, right| {
            right
                .subscriptions
                .cmp(&left.subscriptions)
                .then_with(|| right.updated.cmp(&left.updated))
                .then_with(|| compare_ids(&left.id, &right.id))
        }),
        WorkshopSort::TopRated => matched.sort_by(|left, right| {
            right
                .vote_score
                .cmp(&left.vote_score)
                .then_with(|| right.subscriptions.cmp(&left.subscriptions))
                .then_with(|| compare_ids(&left.id, &right.id))
        }),
        WorkshopSort::Recent => matched.sort_by(|left, right| {
            right
                .created
                .cmp(&left.created)
                .then_with(|| right.updated.cmp(&left.updated))
                .then_with(|| compare_ids(&left.id, &right.id))
        }),
        WorkshopSort::Updated => matched.sort_by(|left, right| {
            right
                .updated
                .cmp(&left.updated)
                .then_with(|| compare_ids(&left.id, &right.id))
        }),
        WorkshopSort::Subscribers => matched.sort_by(|left, right| {
            right
                .subscriptions
                .cmp(&left.subscriptions)
                .then_with(|| compare_ids(&left.id, &right.id))
        }),
    }
    matched
}

fn relevance_score(item: &WorkshopItem, query: &str) -> u32 {
    let title = item.title.to_ascii_lowercase();
    if title == query {
        100
    } else if title.starts_with(query) {
        80
    } else if title.split_whitespace().any(|word| word == query) {
        65
    } else if title.contains(query) {
        50
    } else if item.description.to_ascii_lowercase().contains(query) {
        30
    } else if item.tags.iter().any(|tag| tag.eq_ignore_ascii_case(query)) {
        25
    } else {
        10
    }
}

/// Resolve present dependencies in prerequisite order (depth-first,
/// cycle-safe). Missing dependencies are left out; callers can compare
/// `item.dependency_ids` with this result to identify unresolved ids.
pub fn resolve_dependencies(item: &WorkshopItem, all: &[WorkshopItem]) -> Vec<WorkshopItem> {
    let by_id: HashMap<&str, &WorkshopItem> = all
        .iter()
        .map(|candidate| (candidate.id.as_str(), candidate))
        .collect();
    let mut visited = HashSet::new();
    let mut result = Vec::new();
    visited.insert(item.id.as_str());
    for dependency in &item.dependency_ids {
        visit_dependency(
            dependency,
            &by_id,
            &item.id,
            &mut visited,
            &mut result,
            true,
        );
    }
    result
}

fn visit_dependency<'a>(
    id: &'a str,
    by_id: &HashMap<&'a str, &'a WorkshopItem>,
    root_id: &str,
    visited: &mut HashSet<&'a str>,
    result: &mut Vec<WorkshopItem>,
    include_self: bool,
) {
    if id == root_id || !visited.insert(id) {
        return;
    }
    let Some(found) = by_id.get(id).copied() else {
        return;
    };
    for dependency in &found.dependency_ids {
        visit_dependency(dependency.as_str(), by_id, root_id, visited, result, true);
    }
    if include_self {
        result.push(found.clone());
    }
}

fn find_appworkshop(libraries: &[PathBuf], app_id: u32) -> Option<PathBuf> {
    libraries
        .iter()
        .map(|library| {
            library
                .join("steamapps")
                .join("workshop")
                .join(format!("appworkshop_{app_id}.acf"))
        })
        .find(|path| path.is_file())
}

fn sorted_child_dirs(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    dirs
}

fn resolve_descriptor_content_dir(
    descriptor_path: &Path,
    path_field: Option<&str>,
    mod_path: &Path,
    libraries: &[PathBuf],
    app_id: u32,
    id: &str,
) -> Option<PathBuf> {
    if let Some(field) = path_field {
        let raw = PathBuf::from(field.replace('/', "\\"));
        let candidates = if raw.is_absolute() {
            vec![raw]
        } else {
            vec![
                descriptor_path.parent().unwrap_or(mod_path).join(&raw),
                mod_path.join(&raw),
            ]
        };
        if let Some(found) = candidates.into_iter().find(|candidate| candidate.is_dir()) {
            return Some(found);
        }
    }
    libraries
        .iter()
        .map(|library| {
            library
                .join("steamapps")
                .join("workshop")
                .join("content")
                .join(app_id.to_string())
                .join(id)
        })
        .find(|candidate| candidate.is_dir())
}

fn load_local_item(
    dir: &Path,
    id: &str,
    app_id: u32,
    acf_state: &WorkshopAcfState,
) -> WorkshopItem {
    let metadata_path = dir.join(".metadata").join("metadata.json");
    let descriptor_path = dir.join("descriptor.mod");
    let metadata = fs::read_to_string(&metadata_path)
        .ok()
        .and_then(|text| parse_metadata_json(&text));
    let descriptor_text = fs::read_to_string(&descriptor_path).ok();
    let descriptor = descriptor_text
        .as_deref()
        .map(parse_descriptor_text)
        .unwrap_or_default();
    let fallback_descriptor = if metadata.is_none() {
        first_descriptor_in_dir(dir)
    } else {
        None
    };
    let descriptor = if descriptor.name.is_some() {
        descriptor
    } else {
        fallback_descriptor.unwrap_or_default()
    };
    let metadata = metadata.unwrap_or_default();
    let folder_name = dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(id)
        .to_string();
    let title = metadata
        .title
        .clone()
        .or_else(|| descriptor.name.clone())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(folder_name);
    let description = metadata.description.clone().unwrap_or_default();
    let tags = if metadata.tags.is_empty() {
        descriptor.tags.clone()
    } else {
        metadata.tags.clone()
    };
    let dependency_ids = if !metadata.dependency_ids.is_empty() {
        metadata.dependency_ids.clone()
    } else {
        let raw_dependencies = descriptor_text
            .as_deref()
            .map(parse_dependency_ids)
            .unwrap_or_default();
        if raw_dependencies.is_empty() {
            descriptor.dependencies.clone()
        } else {
            raw_dependencies
        }
    };
    let preview_picture = metadata
        .picture
        .as_deref()
        .or(descriptor.picture.as_deref());
    let preview_path = resolve_preview(dir, preview_picture);
    let timestamp_path = if metadata_path.is_file() {
        metadata_path.as_path()
    } else if descriptor_path.is_file() {
        descriptor_path.as_path()
    } else {
        dir
    };
    let modified = file_unix_time(timestamp_path);
    let created = fs::metadata(dir)
        .ok()
        .and_then(|meta| meta.created().ok())
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(modified);
    let acf_installed = acf_state.installed.get(id).map(|entry| entry.time_updated);
    let update_available = acf_state.needs_update(id)
        || acf_installed.is_some_and(|installed| {
            metadata.updated.is_some_and(|updated| updated > installed) && installed > 0
        });
    WorkshopItem {
        id: id.to_string(),
        app_id,
        title,
        creator: metadata.creator.clone().unwrap_or_default(),
        description,
        preview_url: metadata.preview_url.clone(),
        preview_path,
        views: metadata.views.unwrap_or(0),
        subscriptions: metadata.subscriptions.unwrap_or(0),
        favorited: metadata.favorited.unwrap_or(0),
        vote_score: metadata.vote_score.unwrap_or(0),
        created: metadata.created.unwrap_or(created),
        updated: metadata.updated.unwrap_or(modified),
        tags,
        source: "steam".to_string(),
        installed: true,
        local_path: Some(dir.to_path_buf()),
        update_available,
        dependency_ids,
    }
}

fn first_descriptor_in_dir(dir: &Path) -> Option<ParsedDescriptor> {
    let entries = fs::read_dir(dir).ok()?;
    let mut descriptors: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("mod"))
        })
        .collect();
    descriptors.sort();
    let path = descriptors.into_iter().next()?;
    let text = fs::read_to_string(path).ok()?;
    Some(parse_descriptor_text(&text))
}

fn resolve_preview(dir: &Path, picture: Option<&str>) -> Option<PathBuf> {
    let metadata_dir = dir.join(".metadata");
    let roots = if metadata_dir.is_dir() {
        [metadata_dir.as_path(), dir]
    } else {
        [dir, metadata_dir.as_path()]
    };
    if let Some(picture) = picture.map(str::trim).filter(|value| !value.is_empty()) {
        let picture_path = Path::new(picture);
        let basename = picture_path.file_name();
        for root in roots {
            let direct = root.join(picture_path);
            if direct.is_file() {
                return Some(direct);
            }
            if let Some(name) = basename {
                let flattened = root.join(name);
                if flattened.is_file() {
                    return Some(flattened);
                }
            }
        }
    }
    for root in roots {
        for candidate in THUMBNAIL_CANDIDATES {
            let path = root.join(candidate);
            if path.is_file() {
                return Some(path);
            }
        }
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        let mut matches: Vec<(u8, PathBuf)> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter_map(|path| {
                if !path.is_file() {
                    return None;
                }
                let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
                let rest = name.strip_prefix("thumbnail.")?;
                let priority = match rest {
                    "png" => 0,
                    "jpg" => 1,
                    "jpeg" => 2,
                    "webp" => 3,
                    "bmp" => 4,
                    "dds" => 5,
                    "gif" => 6,
                    _ => return None,
                };
                Some((priority, path))
            })
            .collect();
        matches.sort();
        if let Some((_, path)) = matches.into_iter().next() {
            return Some(path);
        }
    }
    None
}

fn file_unix_time(path: &Path) -> u64 {
    fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn compare_ids(left: &str, right: &str) -> std::cmp::Ordering {
    match (left.parse::<u64>(), right.parse::<u64>()) {
        (Ok(left_num), Ok(right_num)) => left_num.cmp(&right_num).then_with(|| left.cmp(right)),
        _ => left.cmp(right),
    }
}

// Keep unused-import analysis honest for the parsers used only by submodules.
#[allow(dead_code)]
fn _assert_parser_types(_metadata: Option<ParsedMetadata>, _descriptor: Option<ParsedDescriptor>) {}
