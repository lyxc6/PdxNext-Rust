//! Right-panel cover data for the selected Mod: the real Workshop cover,
//! a bilingual summary and the author, fetched through the shared Workshop
//! services.
//!
//! Local and cached data is shown immediately. Anything online (the detail
//! page and its preview image, a machine translation of the summary) is only
//! attempted when the user enabled the matching online setting. Every
//! request is started for one Mod identity and its result is only ever
//! stored under that identity, so a slow reply for a previously selected Mod
//! can never be painted on the newly selected one.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui_kit::Context;

use crate::contracts::{ModEntry, WorkshopItem};
use crate::settings::{
    translate_bilingual, AppSettings, BilingualText, TranslationCache, TranslationPreferences,
};
use crate::ui::shell::AppView;
use crate::workshop::online::WorkshopDetail;

/// Request timeout for the Workshop detail page, seconds.
const DETAIL_TIMEOUT: u64 = 12;

/// What is known about one Mod beyond its own descriptor.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ModCoverMeta {
    pub(crate) author: Option<String>,
    /// Original-language description from the Workshop page.
    pub(crate) description: Option<String>,
    /// Real cover image (local file, pre-existing cache, or fetched preview).
    pub(crate) cover_path: Option<PathBuf>,
    /// Workshop "updated" timestamp, seconds since the Unix epoch.
    pub(crate) updated: Option<u64>,

}

#[derive(Default)]
struct CoverCache {
    meta: HashMap<String, ModCoverMeta>,
    /// Identities whose detail lookup already finished (success or failure).
    attempted: HashSet<String>,
    /// Identities with a lookup currently in flight.
    in_flight: HashSet<String>,
    /// Identities whose local and pre-existing image sources were inspected.
    cache_checked: HashSet<u32>,
    /// Identities whose online cover attempt already finished.
    cover_attempted: HashSet<String>,
    /// Preview URLs learned from a detail page or a cached Workshop row.
    cover_urls: HashMap<String, Vec<String>>,
}

thread_local! {
    static COVER_CACHE: RefCell<CoverCache> = RefCell::new(CoverCache::default());
}

/// One selected Mod's source description and the translation most recently
/// applied for the current provider/target. Results arrive asynchronously and
/// are applied only to the exact identity and source paragraph that asked.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DescriptionRecord {
    pub(crate) source: String,
    pub(crate) blocks: Option<BilingualText>,
}

#[derive(Default)]
struct DescriptionCache {
    records: HashMap<String, DescriptionRecord>,
    in_flight: HashSet<String>,
    attempted: HashSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DescriptionTicket {
    request: String,
    cache_key: String,
    source: String,
}

thread_local! {
    static DESCRIPTION_CACHE: RefCell<DescriptionCache> =
        RefCell::new(DescriptionCache::default());
}

fn description_translation_signature(settings: &AppSettings) -> Option<String> {
    let preferences = TranslationPreferences::from_settings(settings);
    preferences.wants_translation().then(|| {
        format!(
            "{}:{}:{}",
            preferences.provider.key(),
            preferences.target.code(),
            preferences.display.key()
        )
    })
}

/// Pin a source to an identity and return one ticket only when a translation
/// is wanted and has not already been claimed for that exact source.
fn prepare_description_request(
    cache: &mut DescriptionCache,
    key: &str,
    source: &str,
    signature: Option<&str>,
) -> Option<DescriptionTicket> {
    if source.trim().is_empty() {
        return None;
    }
    let signature = signature?;
    let cache_key = format!("{key}\u{1f}{signature}");
    let record = cache.records.entry(cache_key.clone()).or_default();
    if record.source != source {
        *record = DescriptionRecord {
            source: source.to_string(),
            ..DescriptionRecord::default()
        };
    } else if record.blocks.is_some() {
        return None;
    }
    let request = format!("{key}\u{1e}{signature}\u{1e}{source}");
    if cache.in_flight.contains(&request) || cache.attempted.contains(&request) {
        return None;
    }
    cache.in_flight.insert(request.clone());
    cache.attempted.insert(request.clone());
    Some(DescriptionTicket {
        request,
        cache_key,
        source: source.to_string(),
    })
}

/// Apply one completed request only while its identity, source and translation
/// preferences still match. A late reply can never fill another Mod's record.
fn complete_description_request(
    cache: &mut DescriptionCache,
    ticket: &DescriptionTicket,
    blocks: BilingualText,
) -> bool {
    cache.in_flight.remove(&ticket.request);
    let Some(record) = cache.records.get_mut(&ticket.cache_key) else {
        return false;
    };
    if record.source != ticket.source {
        return false;
    }
    record.blocks = Some(blocks);
    true
}

fn description_record_in(
    cache: &DescriptionCache,
    key: &str,
    source: &str,
    signature: Option<&str>,
) -> Option<DescriptionRecord> {
    let Some(signature) = signature else {
        return Some(DescriptionRecord {
            source: source.to_string(),
            blocks: None,
        });
    };
    let cache_key = format!("{key}\u{1f}{signature}");
    cache
        .records
        .get(&cache_key)
        .filter(|record| record.source == source)
        .cloned()
}

/// The visible record for this identity and exact description text.
pub(crate) fn description_record_for(
    settings: &AppSettings,
    key: &str,
    source: &str,
) -> Option<DescriptionRecord> {
    let signature = description_translation_signature(settings);
    DESCRIPTION_CACHE.with(|cache| {
        description_record_in(&cache.borrow(), key, source, signature.as_deref())
    })
}

/// A source whose current translation is still in flight. The detail panel
/// uses this to show that the body is loading instead of "no description".
pub(crate) fn description_lookup_pending(
    settings: &AppSettings,
    key: &str,
    source: &str,
) -> bool {
    let Some(signature) = description_translation_signature(settings) else {
        return false;
    };
    let request = format!("{key}\u{1e}{signature}\u{1e}{source}");
    DESCRIPTION_CACHE.with(|cache| cache.borrow().in_flight.contains(&request))
}

/// Request the real description's paragraph translation with the shared
/// settings, service and cache. Blank descriptions never start a request.
/// One (identity, source, provider, target, display) claim is de-duplicated,
/// and a reply is accepted only while that exact ticket is still current.
pub(crate) fn ensure_description_translated(
    settings: AppSettings,
    data_root: PathBuf,
    key: &str,
    source: &str,
    cx: &mut Context<AppView>,
) {
    if source.trim().is_empty() {
        return;
    }
    let signature = description_translation_signature(&settings);
    let ticket = DESCRIPTION_CACHE.with(|cache| {
        prepare_description_request(&mut cache.borrow_mut(), key, source, signature.as_deref())
    });
    let Some(ticket) = ticket else {
        return;
    };
    cx.spawn(async move |this, cx| {
        let source = ticket.source.clone();
        let blocks = cx
            .background_executor()
            .spawn(async move {
                let translation_root = data_root;
                let cache = TranslationCache::open(&translation_root).ok().flatten();
                translate_bilingual(&settings, &source, cache.as_ref())
            })
            .await;
        let accepted = DESCRIPTION_CACHE.with(|cache| {
            complete_description_request(&mut cache.borrow_mut(), &ticket, blocks)
        });
        if accepted {
            let _ = this.update(cx, |_this, cx| cx.notify());
        }
    })
    .detach();
}

/// Whether the Workshop metadata lookup for this identity is still pending.
pub(crate) fn cover_lookup_pending(key: &str) -> bool {
    COVER_CACHE.with(|cache| cache.borrow().in_flight.contains(key))
}

/// The metadata known so far for `key`; unknown fields stay empty so the
/// detail panel can hide them instead of showing placeholders.
pub(crate) fn cover_key(entry: &ModEntry) -> String {
    match entry.workshop_id.as_deref().and_then(|id| id.trim().parse::<u64>().ok()) {
        Some(id) if id != 0 => format!("{}|steam|{id}", entry.game_id),
        _ => format!("{}|local|{}", entry.game_id, entry.id),
    }
}

pub(crate) fn cover_meta_for(key: &str) -> ModCoverMeta {
    COVER_CACHE.with(|cache| {
        cache.borrow().meta.get(key).cloned().unwrap_or_default()
    })
}

fn workshop_item_matches(item: &WorkshopItem, app_id: u32, workshop_id: u64) -> bool {
    item.app_id == app_id
        && item.id.trim().parse::<u64>().ok() == Some(workshop_id)
}

#[cfg(test)]
fn cached_item_for(
    items: &[WorkshopItem],
    app_id: u32,
    workshop_id: u64,
) -> Option<&WorkshopItem> {
    items
        .iter()
        .find(|item| workshop_item_matches(item, app_id, workshop_id))
}

fn cover_urls(candidates: &[&WorkshopItem]) -> Vec<String> {
    let mut urls = Vec::new();
    for item in candidates {
        push_unique_url(&mut urls, item.preview_url.trim());
    }
    urls
}

fn push_unique_url(urls: &mut Vec<String>, url: &str) {
    if !url.is_empty() && !urls.iter().any(|known| known == url) {
        urls.push(url.to_string());
    }
}

fn existing_local_cover(candidates: &[&WorkshopItem]) -> Option<PathBuf> {
    candidates.iter().find_map(|item| {
        item.preview_path
            .as_deref()
            .filter(|path| path.is_file())
            .map(PathBuf::from)
    })
}

/// Resolve an already-fetched URL from the shared image cache or, when
/// allowed, from the shared downloader. Every URL is tried before moving on.
fn resolve_cover_urls_with(
    cache_root: &std::path::Path,
    urls: &[String],
    allow_network: bool,
    mut download: impl FnMut(&std::path::Path, &str) -> Option<PathBuf>,
) -> (Option<PathBuf>, bool) {
    for url in urls {
        if let Some(path) = crate::workshop::cached_workshop_image(cache_root, url) {
            return (Some(path), false);
        }
    }
    if !allow_network {
        return (None, false);
    }
    let mut attempted = false;
    for url in urls {
        attempted = true;
        if let Some(path) = download(cache_root, url) {
            return (Some(path), attempted);
        }
    }
    (None, attempted)
}

/// Resolve one cover from identity-checked Workshop items. Existing local
/// previews win, then files already in the shared image cache. Only when all
/// of those are unavailable and online images are enabled is a download
/// attempted, in source order with duplicate URLs removed.
fn resolve_cover_with(
    cache_root: &std::path::Path,
    candidates: &[&WorkshopItem],
    allow_network: bool,
    download: impl FnMut(&std::path::Path, &str) -> Option<PathBuf>,
) -> Option<PathBuf> {
    existing_local_cover(candidates)
        .or_else(|| {
            resolve_cover_urls_with(
                cache_root,
                &cover_urls(candidates),
                allow_network,
                download,
            )
            .0
        })
}

/// Start the asynchronous lookup for the selected Mod when it is worth
/// trying. Does nothing without a real Workshop id, when both the cover and
/// translation are switched off, or for an identity already looked up.
pub(crate) fn ensure_mod_cover(
    settings: AppSettings,
    data_root: PathBuf,
    entry: &ModEntry,
    workshop_app_id: Option<u32>,
    cx: &mut Context<AppView>,
) {
    let Some((app_id, workshop_id)) = super::helpers::mod_library_workshop_target(
        entry.workshop_id.as_deref(),
        workshop_app_id,
    ) else {
        return;
    };
    let key = cover_key(entry);
    let wants_cover = settings.online_images_enabled;
    let wants_text = super::translation_wanted(&settings);
    let wants_detail = wants_cover || wants_text;
    let (need_cache, detail_attempted, cover_attempted, existing_cover) =
        COVER_CACHE.with(|cache| {
        let cache = cache.borrow();
        if cache.in_flight.contains(&key) {
            return (false, true, true, None);
        }
        let existing_cover = cache
            .meta
            .get(&key)
            .and_then(|meta| meta.cover_path.as_ref())
            .filter(|path| path.is_file())
            .cloned();
        let missing_cover = existing_cover.is_none();
        let cache_checked = cache.cache_checked.contains(&app_id);
        let detail_attempted = cache.attempted.contains(&key);
        let cover_attempted = cache.cover_attempted.contains(&key);
        (
            missing_cover && !cache_checked,
            detail_attempted,
            cover_attempted,
            existing_cover,
        )
    });
    let needs_detail = wants_detail && !detail_attempted && (wants_text || existing_cover.is_none());
    let needs_cover = wants_cover && existing_cover.is_none() && !cover_attempted;
    if !need_cache && !needs_detail && !needs_cover {
        return;
    }

    COVER_CACHE.with(|cache| {
        cache.borrow_mut().in_flight.insert(key.clone());
    });

    let game_id = entry.game_id.clone();
    let cache_root = data_root.join("workshop-cache");
    let known_urls = COVER_CACHE.with(|cache| {
        cache
            .borrow()
            .cover_urls
            .get(&key)
            .cloned()
            .unwrap_or_default()
    });

    cx.spawn(async move |this, cx| {
        let mut known_urls = known_urls;
        let mut preflight_cover = existing_cover;

        // One background pass supplies cache hits for the entire inventory.
        // Only the selected item may initiate a network request.
        if need_cache {
            let stage_root = cache_root.clone();
            let previews = cx.background_executor().spawn(async move {
                let items = crate::workshop::load_cached_workshop_items(&data_root, app_id);
                let legacy = crate::workshop::legacy_cached_workshop_items(&data_root, app_id);
                let mut by_id: HashMap<u64, Vec<&WorkshopItem>> = HashMap::new();
                for item in items.iter().chain(&legacy) {
                    if let Ok(id) = item.id.trim().parse::<u64>() {
                        if id != 0 && workshop_item_matches(item, app_id, id) {
                            by_id.entry(id).or_default().push(item);
                        }
                    }
                }
                by_id.into_iter().map(|(id, candidates)| {
                    let path = resolve_cover_with(&stage_root, &candidates, false, |_, _| None);
                    (format!("{game_id}|steam|{id}"), path, cover_urls(&candidates))
                }).collect::<Vec<_>>()
            }).await;
            COVER_CACHE.with(|cache| {
                let mut cache = cache.borrow_mut();
                cache.cache_checked.insert(app_id);
                for (id, path, urls) in previews {
                    if let Some(path) = path {
                        cache.meta.entry(id.clone()).or_default().cover_path.get_or_insert(path);
                    }
                    cache.cover_urls.entry(id).or_insert(urls);
                }
                known_urls = cache.cover_urls.get(&key).cloned().unwrap_or_default();
                preflight_cover = cache.meta.get(&key).and_then(|meta| meta.cover_path.clone());
            });
            let _ = this.update(cx, |_this, cx| cx.notify());
        }

        let has_preflight_cover = preflight_cover
            .as_ref()
            .is_some_and(|path| path.is_file());
        let need_detail =
            wants_detail && !detail_attempted && (wants_text || !has_preflight_cover);
        let need_download = wants_cover && !has_preflight_cover && !cover_attempted;
        if !need_detail && !need_download {
            COVER_CACHE.with(|cache| {
                cache.borrow_mut().in_flight.remove(&key);
            });
            return;
        }

        let stage_root = cache_root;
        let stage_urls = known_urls;
        let result = cx
            .background_executor()
            .spawn(async move {
                let fetched = if need_detail {
                    Some(crate::workshop::online::detail(
                        app_id,
                        &workshop_id.to_string(),
                        &stage_root,
                        DETAIL_TIMEOUT,
                    ))
                } else {
                    None
                };
                // `online::detail` already falls back to its cached page on a
                // network error; a failure here means neither was available.
                let detail: Option<WorkshopDetail> = fetched
                    .as_ref()
                    .and_then(|result| result.as_ref().ok())
                    .map(|result| result.value.clone())
                    .filter(|detail| workshop_item_matches(&detail.item, app_id, workshop_id));
                let mut candidates = Vec::new();
                if let Some(detail) = &detail {
                    candidates.push(&detail.item);
                }
                let fresh_urls = cover_urls(&candidates);
                let mut urls = fresh_urls;
                for url in stage_urls {
                    push_unique_url(&mut urls, &url);
                }
                let (cover_path, download_attempted) = if preflight_cover
                    .as_ref()
                    .is_some_and(|path| path.is_file())
                {
                    (preflight_cover.clone(), false)
                } else if let Some(local) = existing_local_cover(&candidates) {
                    (Some(local), false)
                } else {
                    resolve_cover_urls_with(
                        &stage_root,
                        &urls,
                        need_download,
                        |root, url| crate::workshop::load_workshop_image(root, url).ok(),
                    )
                };
                let mut author: Option<String> = None;
                let mut updated: Option<u64> = None;
                let mut description: Option<String> = None;
                if let Some(detail) = &detail {
                    let item = &detail.item;
                    let creator = item.creator.trim();
                    if !creator.is_empty() {
                        author = Some(creator.to_string());
                    }
                    if item.updated > 0 {
                        updated = Some(item.updated);
                    }
                    let text = description_text(detail);
                    if !text.trim().is_empty() {
                        description = Some(text);
                    }
                }
                (
                    fetched.is_some(),
                    author,
                    updated,
                    cover_path,
                    description,
                    urls,
                    download_attempted,
                )
            })
            .await;

        let (
            attempted,
            author,
            updated,
            cover_path,
            description,
            urls,
            download_attempted,
        ) = result;
        COVER_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.in_flight.remove(&key);
            if attempted {
                cache.attempted.insert(key.clone());
            }
            if need_download || download_attempted {
                cache.cover_attempted.insert(key.clone());
            }
            cache.cover_urls.insert(key.clone(), urls);
            let meta = cache.meta.entry(key.clone()).or_default();
            if let Some(author) = author {
                meta.author = Some(author);
            }
            if let Some(updated) = updated {
                meta.updated = Some(updated);
            }
            if let Some(path) = cover_path.filter(|path| path.is_file()) {
                meta.cover_path = Some(path);
            }
            if let Some(original) = description {
                meta.description = Some(original);
            }
        });
        let _ = this.update(cx, |_this, cx| cx.notify());
    })
    .detach();
}

/// The plain-text summary of a Workshop detail: the description blocks when
/// the page carries them, otherwise the short description. Link-only blocks
/// (whose text is the URL) and empty placeholders are not prose.
pub(crate) fn description_text(detail: &WorkshopDetail) -> String {
    let mut parts: Vec<String> = Vec::new();
    for block in &detail.blocks {
        if block.url.as_deref() == Some(block.text.as_str()) {
            continue;
        }
        let text = collapse_whitespace(&block.text);
        if text.is_empty() || text == "&nbsp;" {
            continue;
        }
        parts.push(text);
    }
    if parts.is_empty() {
        let fallback = collapse_whitespace(&detail.item.description);
        if !fallback.is_empty() {
            parts.push(fallback);
        }
    }
    parts.join("\n")
}

/// Extract usable paragraphs from a local `.mod` description. Link-only and
/// blank fragments are ignored; no purpose is invented.
pub(crate) fn description_from_text(text: &str) -> String {
    text.split("\n\n")
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| collapse_whitespace(part))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Collapse runs of whitespace into single spaces.
pub(crate) fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Human readable "updated" date (UTC, day precision) from a Workshop
/// timestamp; `None` when the value is missing or not a real date.
#[cfg(test)]
pub(crate) fn format_updated_unix(seconds: u64) -> Option<String> {
    if seconds < 100_000_000 {
        return None;
    }
    let days = (seconds / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

#[cfg(test)]
mod mod_library_cover_tests {
    use super::*;
    use crate::contracts::WorkshopItem;
    use crate::workshop::online::{DescriptionBlock, DescriptionKind};
    use sha2::{Digest, Sha256};
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn item(title: &str, creator: &str, description: &str) -> WorkshopItem {
        WorkshopItem {
            id: "3344414337".into(),
            app_id: 1158310,
            title: title.into(),
            creator: creator.into(),
            description: description.into(),
            preview_url: "https://example.invalid/preview.jpg".into(),
            preview_path: None,
            views: 0,
            subscriptions: 0,
            favorited: 0,
            vote_score: 0,
            created: 0,
            updated: 1_700_000_000,
            tags: Vec::new(),
            source: "network".into(),
            installed: true,
            local_path: None,
            update_available: false,
            dependency_ids: Vec::new(),
        }
    }

    fn detail(blocks: Vec<DescriptionBlock>, item: WorkshopItem) -> WorkshopDetail {
        WorkshopDetail {
            blocks,
            item,
            creator_id: None,
            creator_url: None,
            creator_avatar_url: None,
            creator_avatar_frame_url: None,
            creator_status: crate::workshop::online::PersonaStatus::Unknown,
            creator_status_text: None,
            images: Vec::new(),
            links: Vec::new(),
            dependencies: Vec::new(),
            collection_items: Vec::new(),
            collections_url: None,
            dependents_url: None,
            url: String::new(),
        }
    }

    fn unique_cache_root(label: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "pdxnext-cover-test-{label}-{}-{stamp}",
            std::process::id()
        ))
    }

    fn cached_image_path(cache_root: &std::path::Path, url: &str) -> PathBuf {
        let key = format!("{:x}", Sha256::digest(url.as_bytes()));
        cache_root
            .join("workshop-cache")
            .join("workshop-images")
            .join(format!("{key}.jpg"))
    }

    #[::core::prelude::v1::test]
    fn cached_cover_prefers_local_preview_path_over_download() {
        let root = unique_cache_root("local-preview");
        let local = root.join("preview.jpg");
        fs::create_dir_all(&root).unwrap();
        fs::write(&local, b"preview").unwrap();
        let mut candidate = item("T", "Author", "");
        candidate.preview_path = Some(local.clone());
        let candidates = [&candidate];
        let mut downloads = 0;
        let resolved = resolve_cover_with(&root, &candidates, true, |_, _| {
            downloads += 1;
            Some(root.join("downloaded.jpg"))
        });
        assert_eq!(resolved, Some(local));
        assert_eq!(downloads, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[::core::prelude::v1::test]
    fn cached_cover_uses_shared_image_cache_without_network() {
        let root = unique_cache_root("shared-cache");
        let url = "https://images.steamusercontent.com/ugc/123/cover.jpg";
        let mut candidate = item("T", "Author", "");
        candidate.preview_url = url.into();
        let path = cached_image_path(&root, url);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"cached").unwrap();
        let mut downloads = 0;
        let resolved = resolve_cover_with(&root, &[&candidate], false, |_, _| {
            downloads += 1;
            Some(root.join("downloaded.jpg"))
        });
        assert_eq!(resolved, Some(path));
        assert_eq!(downloads, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[::core::prelude::v1::test]
    fn cached_cover_does_not_download_when_online_images_are_disabled() {
        let root = unique_cache_root("offline");
        let candidate = item("T", "Author", "");
        let mut downloads = 0;
        let resolved = resolve_cover_with(&root, &[&candidate], false, |_, _| {
            downloads += 1;
            Some(root.join("downloaded.jpg"))
        });
        assert_eq!(resolved, None);
        assert_eq!(downloads, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[::core::prelude::v1::test]
    fn cached_cover_tries_the_next_distinct_url_after_a_failed_download() {
        let root = unique_cache_root("fallback");
        let mut first = item("T", "Author", "");
        first.preview_url = "https://images.steamusercontent.com/ugc/1/first.jpg".into();
        let mut second = item("T", "Author", "");
        second.preview_url = "https://images.steamusercontent.com/ugc/2/second.jpg".into();
        let mut attempts = Vec::new();
        let resolved = resolve_cover_with(&root, &[&first, &second], true, |_, url| {
            attempts.push(url.to_string());
            (url == second.preview_url).then(|| root.join("second.jpg"))
        });
        assert_eq!(resolved, Some(root.join("second.jpg")));
        assert_eq!(attempts, vec![first.preview_url.clone(), second.preview_url.clone()]);
        let _ = fs::remove_dir_all(&root);
    }

    #[::core::prelude::v1::test]
    fn cached_item_must_match_both_game_and_workshop_id() {
        let mut other_game = item("Other game", "Author", "");
        other_game.app_id = 255710;
        let mut other_id = item("Other item", "Author", "");
        other_id.id = "111".into();
        let wanted = item("Wanted", "Author", "");
        let items = [other_game, other_id, wanted.clone()];
        let found = cached_item_for(&items, wanted.app_id, 3344414337)
            .expect("matching game and workshop id");
        assert_eq!(found.id, "3344414337");
        assert!(cached_item_for(&items, 255710, 3344414337).is_some());
        assert!(cached_item_for(&items, 999999, 3344414337).is_none());
    }

    #[::core::prelude::v1::test]
    fn cached_cover_urls_are_trimmed_and_deduplicated() {
        let mut first = item("First", "Author", "");
        first.preview_url = " https://images.steamusercontent.com/ugc/1/a.jpg ".into();
        let mut second = item("Second", "Author", "");
        second.preview_url = "https://images.steamusercontent.com/ugc/1/a.jpg".into();
        let mut third = item("Third", "Author", "");
        third.preview_url = "   ".into();
        let urls = cover_urls(&[&first, &second, &third]);
        assert_eq!(
            urls,
            vec!["https://images.steamusercontent.com/ugc/1/a.jpg"]
        );
    }

    #[test]
    fn description_prefers_real_blocks_and_skips_link_urls() {
        let blocks = vec![
            DescriptionBlock {
                kind: DescriptionKind::Paragraph,
                text: "  A   small\nmod  ".into(),
                url: None,
            },
            DescriptionBlock {
                kind: DescriptionKind::Paragraph,
                text: "https://example.invalid/x".into(),
                url: Some("https://example.invalid/x".into()),
            },
            DescriptionBlock {
                kind: DescriptionKind::Paragraph,
                text: "&nbsp;".into(),
                url: None,
            },
        ];
        let detail = detail(blocks, item("T", "Author", "short"));
        assert_eq!(description_text(&detail), "A small mod");
    }

    #[test]
    fn description_falls_back_to_the_short_description() {
        let detail = detail(Vec::new(), item("T", "Author", "  short   text "));
        assert_eq!(description_text(&detail), "short text");
    }

    #[test]
    fn description_keeps_real_paragraphs_without_inventing_text() {
        let blocks = vec![
            DescriptionBlock {
                kind: DescriptionKind::Paragraph,
                text: "First real paragraph".into(),
                url: None,
            },
            DescriptionBlock {
                kind: DescriptionKind::ListItem,
                text: "Second useful detail".into(),
                url: None,
            },
        ];
        let filled = detail(blocks, item("T", "Author", "short"));
        assert_eq!(description_text(&filled), "First real paragraph\nSecond useful detail");
        let empty = detail(Vec::new(), item("T", "Author", "  "));
        assert_eq!(description_text(&empty), "");
    }

    #[test]
    fn a_slow_reply_cannot_fill_another_mod_or_a_changed_description() {
        let mut cache = DescriptionCache::default();
        let settings = AppSettings::default();
        let signature = description_translation_signature(&settings);
        let first = prepare_description_request(
            &mut cache,
            "ugc:first",
            "Original description",
            signature.as_deref(),
        )
        .expect("first request");
        assert!(prepare_description_request(
            &mut cache,
            "ugc:first",
            "Original description",
            signature.as_deref(),
        )
        .is_none());
        let blocks = BilingualText::default();
        assert!(complete_description_request(&mut cache, &first, blocks.clone()));
        assert!(description_record_in(
            &cache,
            "ugc:first",
            "Original description",
            signature.as_deref()
        )
        .is_some());
        assert!(description_record_in(
            &cache,
            "ugc:second",
            "Original description",
            signature.as_deref()
        )
        .is_none());
        assert!(description_record_in(
            &cache,
            "ugc:first",
            "Different description",
            signature.as_deref()
        )
        .is_none());
    }

    #[test]
    fn translation_off_keeps_the_original_without_claiming_a_request() {
        let mut settings = AppSettings::default();
        settings.translation_engine = "off".into();
        assert_eq!(description_translation_signature(&settings), None);
        let mut cache = DescriptionCache::default();
        assert!(prepare_description_request(
            &mut cache,
            "ugc:first",
            "Original description",
            None,
        )
        .is_none());
        let record = description_record_in(&cache, "ugc:first", "Original description", None)
            .expect("original is always visible");
        assert_eq!(record.source, "Original description");
        assert!(record.blocks.is_none());
    }

    #[test]
    fn updated_timestamp_formats_only_real_dates() {
        assert_eq!(format_updated_unix(0), None);
        assert_eq!(format_updated_unix(1), None);
        // 2024-01-01T00:00:00Z
        assert_eq!(format_updated_unix(1_704_067_200), Some("2024-01-01".into()));
        // 2023-11-14T22:13:20Z
        assert_eq!(format_updated_unix(1_700_000_000), Some("2023-11-14".into()));
    }

    #[test]
    fn cover_meta_starts_empty_for_an_unknown_identity() {
        let meta = cover_meta_for("steam:3344414337");
        assert_eq!(meta.author, None);
        assert_eq!(meta.cover_path, None);
        assert_eq!(meta.updated, None);
    }
}
