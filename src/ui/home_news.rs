//! Home-page official announcements backed by Paradox Braze content cards.
//!
//! The service mirrors the legacy `NewsFeedService`: cache version 3 with a
//! 15 minute TTL, a 30 minute failure backoff and a separate 5 minute retry
//! for images. Every network operation is bounded and runs in a helper
//! process with a hidden window when called from `load_news`, so callers must
//! invoke it from a worker thread and keep the result in view state.

use crate::contracts::GameInstallation;
use crate::paths;
use crate::settings::SettingsStore;
use crate::store::{now_ms, ImageRecord, Store};
use crate::workshop::{build_curl_command, sanitize_curl_stderr};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CACHE_VERSION: u32 = 3;
const CACHE_FILE: &str = "news-cards.json";
const CACHE_DOCUMENT_KEY: &str = "news-cards";
const IMAGES_DIR: &str = "images";
const NEWS_IMAGE_HOSTS: &[&str] = &["braze-images.com"];
const ENDPOINT: &str =
    "https://api.paradox-interactive.com/communication/braze/contentcards/{game}?distributionPlatform={platform}";
const CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const FAILURE_BACKOFF: Duration = Duration::from_secs(30 * 60);
const IMAGE_RETRY_BACKOFF: Duration = Duration::from_secs(5 * 60);
const FETCH_TIMEOUT_SECS: u64 = 12;
const MAX_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub(crate) enum NewsSlot {
    Main,
    Secondary1,
    Secondary2,
}

impl NewsSlot {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Secondary1 => "secondary-1",
            Self::Secondary2 => "secondary-2",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "main" => Some(Self::Main),
            "secondary-1" => Some(Self::Secondary1),
            "secondary-2" => Some(Self::Secondary2),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NewsSource {
    Network,
    Cache,
    Offline,
}

impl Default for NewsSource {
    fn default() -> Self {
        Self::Offline
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub(crate) struct HomeNewsItem {
    pub slot: NewsSlot,
    pub title: String,
    pub body: String,
    pub image_path: Option<PathBuf>,
    pub link: Option<String>,
}

impl HomeNewsItem {
    /// Only absolute `http(s)` links can be handed to the browser or shell.
    pub(crate) fn can_open(&self) -> bool {
        self.link
            .as_deref()
            .is_some_and(|link| absolute_http_url(link).is_some())
    }

    fn has_content(&self) -> bool {
        self.image_path.is_some() || !self.title.is_empty() || !self.body.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HomeNewsFeed {
    pub items: Vec<HomeNewsItem>,
    pub source: NewsSource,
    pub warning: Option<String>,
}

impl Default for HomeNewsFeed {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            source: NewsSource::Offline,
            warning: None,
        }
    }
}

impl HomeNewsFeed {
    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub(crate) fn for_slot(&self, slot: NewsSlot) -> Vec<HomeNewsItem> {
        self.items
            .iter()
            .filter(|item| item.slot == slot)
            .cloned()
            .collect()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct CacheDocument {
    version: u32,
    entries: BTreeMap<String, CacheEntry>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct CacheEntry {
    fetched_at: u64,
    last_failure_at: Option<u64>,
    last_image_failure_at: Option<u64>,
    items: Vec<CacheItem>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct CacheItem {
    slot: String,
    title: String,
    body: String,
    image_name: String,
    image_url: String,
    link: String,
}

static CACHE_WRITE: Mutex<()> = Mutex::new(());

/// Unified store for the news cache and image index.
///
/// Opening the database spawns its writer thread, so it happens once per
/// process and only for the real data root. Calls run on worker threads.
fn store_for(root: &Path) -> Option<Store> {
    if root != paths::data_root() {
        return None;
    }
    static STORE: OnceLock<Option<Store>> = OnceLock::new();
    STORE.get_or_init(|| Store::open(root).ok()).clone()
}

/// Load announcements for a game. This performs bounded disk and network IO
/// and must be called from a worker thread, never from a render callback.
pub(crate) fn load_news(
    game: &GameInstallation,
    allow_online: bool,
    force_refresh: bool,
) -> HomeNewsFeed {
    let game_id = news_game_id(game);
    if game_id.is_empty() {
        return HomeNewsFeed::default();
    }
    let root = paths::data_root();
    let platform = distribution_platform(game);
    let key = format!("{}:{}", game_id.to_ascii_lowercase(), platform.to_ascii_lowercase());
    let now = unix_seconds();
    let mut cache = load_cache(&root);
    let previous = cache.entries.get(&key).cloned();
    let cached = build_feed(&root, previous.as_ref());

    if !allow_online {
        return HomeNewsFeed {
            items: cached,
            source: NewsSource::Offline,
            warning: None,
        };
    }

    if !force_refresh {
        if let Some(entry) = previous.as_ref() {
            // An empty entry is retried immediately: it may come from a game
            // with no cards, but it may also be a stale failed parse.
            if entry.fetched_at > 0
                && !entry.items.is_empty()
                && now.saturating_sub(entry.fetched_at) < CACHE_TTL.as_secs()
            {
                return HomeNewsFeed {
                    items: cached,
                    source: NewsSource::Cache,
                    warning: None,
                };
            }
            if entry
                .last_failure_at
                .is_some_and(|at| now.saturating_sub(at) < FAILURE_BACKOFF.as_secs())
            {
                return HomeNewsFeed {
                    items: cached,
                    source: NewsSource::Cache,
                    warning: Some("上次联网获取失败，正在退避".to_string()),
                };
            }
            if entry
                .last_image_failure_at
                .is_some_and(|at| now.saturating_sub(at) < IMAGE_RETRY_BACKOFF.as_secs())
            {
                return HomeNewsFeed {
                    items: cached,
                    source: NewsSource::Cache,
                    warning: Some("公告图稍后重试".to_string()),
                };
            }
        }
    }

    let url = endpoint_url(&game_id, &platform);
    let proxy = SettingsStore::new(&root).load().effective_proxy();
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let output_path = root.join(format!(".news-fetch-{}-{}.json", std::process::id(), now));
    let mut command = build_curl_command(curl, &url, &output_path, &FETCH_TIMEOUT_SECS.to_string(), proxy.as_deref());
    command.args([
        "--max-filesize",
        &MAX_RESPONSE_BYTES.to_string(),
        "--write-out",
        "%{http_code}",
    ]);
    let fetched = match command.output() {
        Ok(output) => {
            let code = String::from_utf8_lossy(&output.stdout);
            let code = code.trim().to_string();
            // `--fail` also reports 404 as a failed exit, so the status code
            // is checked before the process status.
            if code == "404" || code == "204" {
                let _ = fs::remove_file(&output_path);
                update_entry(&root, &key, CacheEntry {
                    fetched_at: now,
                    ..CacheEntry::default()
                }, &mut cache);
                return HomeNewsFeed::default();
            }
            if output.status.success() && code == "200" {
                fs::read_to_string(&output_path).ok()
            } else if output.status.success() {
                let _ = fs::remove_file(&output_path);
                record_failure(&root, &key, previous.as_ref(), now, &mut cache, format!("官方公告返回 HTTP {code}"));
                return HomeNewsFeed {
                    items: cached,
                    source: NewsSource::Cache,
                    warning: Some(format!("官方公告返回 HTTP {code}")),
                };
            } else {
                let stderr = sanitize_curl_stderr(&String::from_utf8_lossy(&output.stderr), proxy.as_deref());
                record_failure(&root, &key, previous.as_ref(), now, &mut cache, format!("官方公告请求失败: {stderr}"));
                let _ = fs::remove_file(&output_path);
                return HomeNewsFeed {
                    items: cached,
                    source: NewsSource::Cache,
                    warning: Some("官方公告请求失败，已沿用本地缓存".to_string()),
                };
            }
        }
        Err(error) => {
            record_failure(&root, &key, previous.as_ref(), now, &mut cache,format!("官方公告传输不可用: {error}"));
            return HomeNewsFeed {
                items: cached,
                source: NewsSource::Cache,
                warning: Some("官方公告传输不可用，已沿用本地缓存".to_string()),
            };
        }
    };
    let _ = fs::remove_file(&output_path);

    let Some(json) = fetched else {
        record_failure(&root, &key, previous.as_ref(), now, &mut cache,"官方公告响应无法读取".to_string());
        return HomeNewsFeed {
            items: cached,
            source: NewsSource::Cache,
            warning: Some("官方公告响应无法读取，已沿用本地缓存".to_string()),
        };
    };

    let mut items = parse_items(&json, game, &platform);
    let mut images_incomplete = false;
    for item in &mut items {
        let Some(url) = absolute_image_url(&item.image_url) else {
            continue;
        };
        match download_image(&url, &root) {
            Ok(Some(name)) => {
                item.image_name = name;
            }
            Ok(None) => {}
            Err(()) => {
                images_incomplete = true;
                break;
            }
        }
    }
    if items.is_empty() {
        update_entry(&root, &key, CacheEntry {
            fetched_at: now,
            ..CacheEntry::default()
        }, &mut cache);
        return HomeNewsFeed::default();
    }
    if images_incomplete && !force_refresh {
        let mut entry = CacheEntry {
            fetched_at: previous.as_ref().map_or(0, |old| old.fetched_at),
            last_image_failure_at: Some(now),
            items,
            ..CacheEntry::default()
        };
        if let Some(old) = previous.as_ref() {
            for item in &mut entry.items {
                if item.image_name.is_empty() {
                    let old_item = old
                        .items
                        .iter()
                        .find(|old_item| {
                            !old_item.image_url.is_empty()
                                && old_item.image_url == item.image_url
                        })
                        .or_else(|| old.items.iter().find(|old_item| old_item.slot == item.slot));
                    if let Some(old_item) = old_item {
                        item.image_name = old_item.image_name.clone();
                    }
                }
            }
        }
        update_entry(&root, &key, entry, &mut cache);
        return HomeNewsFeed {
            items: build_feed(&root, cache.entries.get(&key)),
            source: NewsSource::Cache,
            warning: Some("公告图下载超时，稍后自动补图".to_string()),
        };
    }
    update_entry(&root, &key, CacheEntry {
        fetched_at: now,
        items,
        ..CacheEntry::default()
    }, &mut cache);
    HomeNewsFeed {
        items: build_feed(&root, cache.entries.get(&key)),
        source: NewsSource::Network,
        warning: None,
    }
}

/// Read the on-disk cache only. Safe offline, but still IO: call from a worker.
pub(crate) fn cached_news(game: &GameInstallation) -> HomeNewsFeed {
    let root = paths::data_root();
    let cache = load_cache(&root);
    let key = format!(
        "{}:{}",
        news_game_id(game).to_ascii_lowercase(),
        distribution_platform(game).to_ascii_lowercase()
    );
    HomeNewsFeed {
        items: build_feed(&root, cache.entries.get(&key)),
        source: NewsSource::Offline,
        warning: None,
    }
}

fn news_game_id(game: &GameInstallation) -> String {
    let id = if game.raw_game_id.trim().is_empty() {
        game.id.trim()
    } else {
        game.raw_game_id.trim()
    };
    if id.eq_ignore_ascii_case("cities_skylines") {
        "cities_v2".to_string()
    } else {
        id.to_string()
    }
}

fn launcher_settings_value(game: &GameInstallation, key: &str) -> Option<String> {
    if game.launcher_settings_path.as_os_str().is_empty() {
        return None;
    }
    let raw = fs::read_to_string(&game.launcher_settings_path).ok()?;
    let json = serde_json::from_str::<Value>(&raw).ok()?;
    json.get(key)?
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn distribution_platform(game: &GameInstallation) -> String {
    launcher_settings_value(game, "distPlatform")
        .or_else(|| launcher_settings_value(game, "distributionPlatform"))
        .unwrap_or_else(|| "pdx".to_string())
}

fn endpoint_url(game_id: &str, platform: &str) -> String {
    ENDPOINT
        .replace("{game}", &percent_encode(game_id))
        .replace("{platform}", &percent_encode(platform))
}

fn percent_encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(*byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn absolute_http_url(value: &str) -> Option<String> {
    let value = value.trim();
    let (scheme, rest) = value.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    if rest.is_empty() || rest.starts_with('/') {
        return None;
    }
    Some(value.to_string())
}

fn absolute_image_url(value: &str) -> Option<String> {
    absolute_http_url(value).filter(|url| {
        let host = url.split_once("://").map(|(_, rest)| rest).unwrap_or_default();
        let host = host.split('/').next().unwrap_or_default().to_ascii_lowercase();
        host == "braze-images.com" || host.ends_with(".braze-images.com")
    })
}

fn parse_items(json: &str, game: &GameInstallation, platform: &str) -> Vec<CacheItem> {
    let Ok(value) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let Some(root) = value.as_object() else {
        return Vec::new();
    };
    let game_id = news_game_id(game);
    let launch_count = launcher_settings_value(game, "launchCount")
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(0);
    let mut result = Vec::new();
    for slot in [NewsSlot::Main, NewsSlot::Secondary1, NewsSlot::Secondary2] {
        let Some(section) = root.get(slot.as_str()).and_then(Value::as_object) else {
            continue;
        };
        // Modern Braze payloads put flat cards under `contentCards`; the
        // official launcher endpoint still answers with the older
        // `contentGroups -> contentItems` shape for several games.
        if let Some(cards) = section.get("contentCards") {
            for card in enumerate_values(cards) {
                let Some(card) = card.as_object() else {
                    continue;
                };
                if !visible(card)
                    || !section_filter(card, slot)
                    || !matches_filters(card, &game_id, &game.id, platform, launch_count)
                {
                    continue;
                }
                if let Some(item) = read_card(slot, card) {
                    result.push(item);
                }
            }
            continue;
        }
        let Some(groups) = section.get("contentGroups") else {
            continue;
        };
        for group in enumerate_values(groups) {
            let Some(group) = group.as_object() else {
                continue;
            };
            if !group_visible(group) {
                continue;
            }
            let Some(items) = group.get("contentItems") else {
                continue;
            };
            for item in enumerate_values(items) {
                let Some(item) = item.as_object() else {
                    continue;
                };
                if let Some(card) = read_card(slot, item) {
                    result.push(card);
                }
            }
        }
    }
    result
}

/// Visibility window of a legacy content group (`settings.visible`).
fn group_visible(group: &Map<String, Value>) -> bool {
    let Some(visible) = group
        .get("settings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get("visible"))
        .and_then(Value::as_object)
    else {
        return true;
    };
    let now = unix_seconds() as i64;
    for (key, is_end) in [("from", false), ("until", true)] {
        let Some(timestamp) = visible
            .get(key)
            .and_then(Value::as_str)
            .and_then(parse_timestamp)
        else {
            continue;
        };
        if (is_end && now > timestamp) || (!is_end && now < timestamp) {
            return false;
        }
    }
    true
}

fn enumerate_values(value: &Value) -> Vec<&Value> {
    match value {
        Value::Array(items) => items.iter().collect(),
        Value::Object(map) => map.values().collect(),
        _ => Vec::new(),
    }
}

fn visible(card: &Map<String, Value>) -> bool {
    let now = unix_seconds() as i64;
    for (key, before) in [("from", false), ("until", true), ("start", false), ("end", true)] {
        let Some(raw) = json_string(card.get(key)) else {
            continue;
        };
        let Some(timestamp) = parse_timestamp(&raw) else {
            continue;
        };
        if (before && now > timestamp) || (!before && now < timestamp) {
            return false;
        }
    }
    true
}

fn parse_timestamp(value: &str) -> Option<i64> {
    if let Ok(seconds) = value.parse::<i64>() {
        return Some(if seconds > 10_000_000_000 {
            seconds / 1000
        } else {
            seconds
        });
    }
    let trimmed = value.trim().replace('Z', "+00:00");
    let parts: Vec<&str> = trimmed.split('T').collect();
    let date: Vec<u32> = parts.first()?.split('-').filter_map(|part| part.parse().ok()).collect();
    if date.len() != 3 {
        return None;
    }
    let time_text = parts.get(1).unwrap_or(&"00:00:00");
    let time = time_text.split(['+', '-']).next()?;
    let time: Vec<u32> = time.split(':').filter_map(|part| part.parse().ok()).collect();
    let days = days_from_civil(date[0], date[1], date[2]);
    let mut seconds = days * 86400 + time[0] as i64 * 3600
        + time.get(1).copied().unwrap_or(0) as i64 * 60
        + time.get(2).copied().unwrap_or(0) as i64;
    for (index, separator) in time_text.match_indices(['+', '-']) {
        let zone = &time_text[index + 1..];
        let zone: Vec<u32> = zone.split(':').filter_map(|part| part.parse().ok()).collect();
        let offset = zone[0] as i64 * 3600 + zone.get(1).copied().unwrap_or(0) as i64 * 60;
        seconds += if separator == "+" { -offset } else { offset };
    }
    Some(seconds)
}

fn days_from_civil(year: u32, month: u32, day: u32) -> i64 {
    let year = year as i64 - if month <= 2 { 1 } else { 0 };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let month = month as i64;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn section_filter(card: &Map<String, Value>, slot: NewsSlot) -> bool {
    let Some(extras) = card.get("extras").and_then(Value::as_object) else {
        return true;
    };
    matches_csv(extras, "sections", slot.as_str())
}

fn matches_filters(
    card: &Map<String, Value>,
    game_id: &str,
    raw_game_id: &str,
    platform: &str,
    launch_count: i64,
) -> bool {
    let Some(extras) = card.get("extras").and_then(Value::as_object) else {
        return true;
    };
    if !matches_csv(extras, "game", game_id) && !matches_csv(extras, "game", raw_game_id)
        || !matches_csv(extras, "distributionPlatforms", platform)
    {
        return false;
    }
    if let Some(exact) = json_integer(extras.get("numberOfLauncherStarts")) {
        if exact != launch_count {
            return false;
        }
    }
    if let Some(min) = json_integer(extras.get("minNumberOfLauncherStarts")) {
        if launch_count < min {
            return false;
        }
    }
    if let Some(max) = json_integer(extras.get("maxNumberOfLauncherStarts")) {
        if launch_count > max {
            return false;
        }
    }
    true
}

fn matches_csv(extras: &Map<String, Value>, key: &str, expected: &str) -> bool {
    let Some(Value::String(value)) = extras.get(key) else {
        return true;
    };
    let entries: Vec<_> = value.split(',').map(str::trim).filter(|item| !item.is_empty()).collect();
    entries.is_empty() || entries.iter().any(|item| item.eq_ignore_ascii_case(expected))
}

fn json_integer(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn read_card(slot: NewsSlot, card: &Map<String, Value>) -> Option<CacheItem> {
    let content = card
        .get("content")
        .and_then(Value::as_object)
        .unwrap_or(card);
    let extras = card.get("extras");
    let title = localized_text(content.get("title"))
        .or_else(|| json_string(card.get("title")))
        .unwrap_or_default();
    let body = localized_text(content.get("text"))
        .or_else(|| localized_text(content.get("description")))
        .or_else(|| json_string(card.get("description")))
        .unwrap_or_default();
    let image_url = legacy_image_url(content.get("imageUrl"))
        .or_else(|| legacy_image_url(content.get("image")))
        .or_else(|| json_string(content.get("image")))
        .or_else(|| json_string(card.get("imageUrl")))
        .unwrap_or_default();
    let link = extras
        .and_then(|extras| json_string(extras.get("launcherUrl")))
        .or_else(|| json_string(card.get("url")))
        .or_else(|| legacy_link(content.get("link")))
        .unwrap_or_default();
    if title.is_empty() && body.is_empty() && image_url.is_empty() && link.is_empty() {
        return None;
    }
    Some(CacheItem {
        slot: slot.as_str().to_string(),
        title,
        body,
        image_url,
        link,
        ..CacheItem::default()
    })
}

fn localized_text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Object(map) => map
            .get("en")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
            .or_else(|| {
                map.values()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .find(|text| !text.is_empty())
                    .map(str::to_string)
            }),
        _ => None,
    }
}

fn legacy_image_url(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Object(map) => json_string(map.get("src"))
            .or_else(|| json_string(map.get("cacheSrc")))
            .or_else(|| {
                json_string(map.get("backgroundImage")).and_then(|css| extract_css_url(&css))
            }),
        _ => None,
    }
}

/// Legacy links are either a string or `{ "href": "..." }`.
fn legacy_link(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Object(map) => json_string(map.get("href")),
        _ => None,
    }
}

fn extract_css_url(css: &str) -> Option<String> {
    let (_, tail) = css.split_once("url(")?;
    let (url, _) = tail.split_once(')')?;
    let url = url.trim().trim_matches(['"', '\'']);
    (!url.is_empty()).then(|| url.to_string())
}

fn json_string(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Object(map) => map
            .get("en")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
            .or_else(|| {
                map.values()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .find(|text| !text.is_empty())
                    .map(str::to_string)
            }),
        _ => None,
    }
}

/// Download one Braze card image through the shared image cache, then index
/// it in SQLite. Returns the cached file name.
fn download_image(url: &str, root: &Path) -> Result<Option<String>, ()> {
    let path = match crate::workshop::load_remote_image(root, IMAGES_DIR, url, NEWS_IMAGE_HOSTS) {
        Ok(path) => path,
        Err(error) if error.kind == crate::contracts::ErrorKind::Unsupported => return Ok(None),
        Err(_) => return Err(()),
    };
    let Some(name) = path
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string)
    else {
        return Ok(None);
    };
    if let Some(store) = store_for(root) {
        let now = now_ms();
        let record = ImageRecord {
            key: hex_lower(&Sha256::digest(url.as_bytes())),
            source: "news".to_string(),
            url: Some(url.to_string()),
            relative_path: format!("{IMAGES_DIR}/{name}"),
            bytes: fs::metadata(&path).ok().map(|metadata| metadata.len()),
            accessed_at: now,
            last_used_at: Some(now),
            ..ImageRecord::default()
        };
        let _ = store.repos().images.upsert(&record);
    }
    Ok(Some(name))
}

fn hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn build_feed(root: &Path, entry: Option<&CacheEntry>) -> Vec<HomeNewsItem> {
    let images_dir = root.join(IMAGES_DIR);
    let Some(entry) = entry else {
        return Vec::new();
    };
    entry
        .items
        .iter()
        .filter_map(|cached| {
            let slot = NewsSlot::parse(&cached.slot)?;
            let image_path = if cached.image_name.is_empty() {
                None
            } else {
                let path = images_dir.join(&cached.image_name);
                path.is_file().then_some(path)
            };
            let item = HomeNewsItem {
                slot,
                title: cached.title.clone(),
                body: cached.body.clone(),
                image_path,
                link: if cached.link.is_empty() {
                    None
                } else {
                    Some(cached.link.clone())
                },
            };
            item.has_content().then_some(item)
        })
        .collect()
}

fn load_cache(root: &Path) -> CacheDocument {
    if let Some(store) = store_for(root) {
        if let Ok(Some(json)) = store.repos().documents.get(CACHE_DOCUMENT_KEY) {
            if let Ok(cache) = serde_json::from_str::<CacheDocument>(&json) {
                if cache.version == CACHE_VERSION {
                    return cache;
                }
            }
        }
    }
    // Read-only fallback for the legacy JSON until the mainline migration
    // imports it. This domain never writes the JSON file again.
    let Ok(bytes) = fs::read(root.join(CACHE_FILE)) else {
        return CacheDocument {
            version: CACHE_VERSION,
            entries: BTreeMap::new(),
        };
    };
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    serde_json::from_slice(bytes)
        .ok()
        .filter(|cache: &CacheDocument| cache.version == CACHE_VERSION)
        .unwrap_or(CacheDocument {
            version: CACHE_VERSION,
            entries: BTreeMap::new(),
        })
}

fn update_entry(root: &Path, key: &str, entry: CacheEntry, cache: &mut CacheDocument) {
    let _guard = CACHE_WRITE.lock().unwrap_or_else(|error| error.into_inner());
    let mut current = load_cache(root);
    current.entries.insert(key.to_string(), entry.clone());
    if let Some(store) = store_for(root) {
        if let Ok(json) = serde_json::to_string(&current) {
            let _ = store.repos().documents.put(CACHE_DOCUMENT_KEY, &json);
        }
    }
    cache.entries.insert(key.to_string(), entry);
}

fn record_failure(
    root: &Path,
    key: &str,
    previous: Option<&CacheEntry>,
    now: u64,
    cache: &mut CacheDocument,
    message: String,
) {
    let _ = message;
    let entry = CacheEntry {
        fetched_at: previous.map_or(0, |old| old.fetched_at),
        last_failure_at: Some(now),
        items: previous.map(|old| old.items.clone()).unwrap_or_default(),
        ..CacheEntry::default()
    };
    update_entry(root, key, entry, cache);
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::{Capabilities, SupportLevel};

    fn game() -> GameInstallation {
        GameInstallation {
            id: "cities_skylines".to_string(),
            raw_game_id: "cities_v2".to_string(),
            display_name: "Cities: Skylines".to_string(),
            version: String::new(),
            raw_version: String::new(),
            install_root: PathBuf::new(),
            launcher_settings_path: PathBuf::new(),
            user_data_dir: PathBuf::new(),
            exe_path: PathBuf::new(),
            exe_args: Vec::new(),
            format_version: String::new(),
            support: SupportLevel::LaunchOnly,
            capabilities: Capabilities::for_game("cities_skylines", SupportLevel::LaunchOnly),
            app_id: Some(255710),
            theme_file: None,
            dlc_path: PathBuf::new(),
            mod_path: PathBuf::new(),
            discovery_source: String::new(),
            missing: false,
        }
    }

    #[test]
    fn parses_slots_and_rejects_expired_cards() {
        let json = r#"{
          "main": {"contentCards": {
            "a": {"title": {"en": "Main news"}, "description": "Body", "url": "https://example.com/news", "imageUrl": "https://braze-images.com/a.jpg"},
            "b": {"title": "Expired", "until": "2020-01-01T00:00:00Z"}
          }},
          "secondary-1": {"contentCards": [{"description": "Second"}]}
        }"#;
        let items = parse_items(json, &game(), "steam");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].slot, "main");
        assert_eq!(items[0].title, "Main news");
        assert_eq!(items[1].slot, "secondary-1");
    }

    #[test]
    fn parses_legacy_content_groups_used_by_the_official_endpoint() {
        let json = r#"{
          "main": {"contentGroups": [{
            "settings": {"visible": {"from": "2024-01-01T00:00:00Z", "until": "2099-12-31T23:59:59Z"}},
            "contentItems": [{
              "content": {
                "title": {"en": ""},
                "text": {"en": ""},
                "image": {"src": "https://braze-images.com/a.jpg"},
                "link": {"href": "https://example.com/a"}
              }
            }]
          }]},
          "secondary-1": {"contentGroups": [{
            "settings": {"visible": {"from": "2099-01-01T00:00:00Z", "until": "2099-12-31T23:59:59Z"}},
            "contentItems": [{"content": {"image": {"src": "https://braze-images.com/hidden.jpg"}}}]
          }]}
        }"#;
        let items = parse_items(json, &game(), "steam");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].slot, "main");
        assert_eq!(items[0].image_url, "https://braze-images.com/a.jpg");
        assert_eq!(items[0].link, "https://example.com/a");
    }

    #[test]
    fn reads_actual_distribution_platform() {
        let root = std::env::temp_dir().join(format!("pdx-news-platform-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("launcher-settings.json");
        fs::write(&path, r#"{"gameId":"cities_v2","distPlatform":"steam"}"#).unwrap();
        let mut game = game();
        game.launcher_settings_path = path;
        assert_eq!(distribution_platform(&game), "steam");
        assert_eq!(news_game_id(&game), "cities_v2");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn filters_links_and_resolves_cached_images() {
        let root = std::env::temp_dir().join(format!("pdx-news-test-{}", std::process::id()));
        let images = root.join(IMAGES_DIR);
        fs::create_dir_all(&images).unwrap();
        fs::write(images.join("cover.jpg"), b"jpeg").unwrap();
        let entry = CacheEntry {
            fetched_at: 0,
            last_failure_at: None,
            last_image_failure_at: None,
            items: vec![CacheItem {
                slot: "main".into(),
                title: "Title".into(),
                link: "pdxlaun://accountonboarding".into(),
                image_name: "cover.jpg".into(),
                ..CacheItem::default()
            }],
        };
        let feed = build_feed(&root, Some(&entry));
        assert_eq!(feed.len(), 1);
        assert!(feed[0].image_path.is_some());
        assert!(!feed[0].can_open());
        let mut feed = feed;
        feed[0].link = Some("https://example.com".into());
        assert!(feed[0].can_open());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn news_game_id_keeps_cities_v2_alias() {
        assert_eq!(news_game_id(&game()), "cities_v2");
        assert_eq!(endpoint_url("cities_v2", "pdx"),
            "https://api.paradox-interactive.com/communication/braze/contentcards/cities_v2?distributionPlatform=pdx");
    }
}
