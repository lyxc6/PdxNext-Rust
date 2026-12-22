//! Optional Workshop network browsing with a bounded timeout and disk cache.

use super::WorkshopSort;
use super::persistence::store_for_cache_root;
use crate::contracts::{AppError, AppResult, ErrorKind, WorkshopItem};
use crate::settings::SettingsStore;
use crate::store::{now_ms, Store, WorkshopItemRow};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const CACHE_FILE: &str = "workshop-cache.json";
const PAGE_SIZE: u32 = 30;
const CACHE_IMPORT_MARKER: &str = "workshop-cache-imported";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkshopPage {
    pub items: Vec<WorkshopItem>,
    pub total: u64,
    pub page: u32,
    pub total_pages: u32,
    pub source: String,
    pub warning: Option<String>,
    /// Installed items that Steam marks as needing an update.
    #[serde(default)]
    pub update_count: u64,
    /// Installed items with no remote timestamp, so an update cannot be ruled
    /// out. Kept apart from the confirmed count.
    #[serde(default)]
    pub unknown_update_count: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    items: BTreeMap<String, CachedWorkshopItem>,
}

impl Default for CacheFile {
    fn default() -> Self {
        Self {
            version: 1,
            items: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CachedWorkshopItem {
    fetched_at: u64,
    item: WorkshopItem,
}

fn cache_path(cache_root: &Path) -> PathBuf {
    cache_root.join(CACHE_FILE)
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) fn settings_for_cache_root(cache_root: &Path) -> crate::settings::AppSettings {
    let mut candidates = vec![cache_root.to_path_buf()];
    if let Some(parent) = cache_root.parent() {
        if parent != cache_root {
            candidates.push(parent.to_path_buf());
        }
    }
    for root in candidates {
        if root.as_os_str().is_empty() {
            continue;
        }
        let store = SettingsStore::new(root);
        if store.path().is_file() {
            return store.load();
        }
    }
    crate::settings::AppSettings::default()
}

pub(crate) fn build_curl_command(
    curl: &str,
    url: &str,
    output: &Path,
    timeout: &str,
    proxy: Option<&str>,
) -> Command {
    let mut command = Command::new(curl);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let connect_timeout = timeout
        .parse::<u64>()
        .unwrap_or(10)
        .clamp(1, 10)
        .to_string();
    command.args([
        "--disable",
        "--silent",
        "--show-error",
        "--location",
        "--max-redirs",
        "5",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--fail",
        "--connect-timeout",
        &connect_timeout,
        "--max-time",
        timeout,
        "--user-agent",
        "ParadoxLauncher/1.0",
    ]);
    if let Some(proxy) = proxy.map(str::trim).filter(|value| !value.is_empty()) {
        command.arg("--proxy").arg(proxy);
    }
    command.arg("--output").arg(output).arg(url);
    command
}

pub(super) fn sanitize_curl_stderr(stderr: &str, proxy: Option<&str>) -> String {
    let mut message = stderr.trim().to_string();
    if let Some(proxy) = proxy {
        message = message.replace(proxy, &crate::settings::redact_proxy(proxy));
        if let Some((_, authority)) = proxy.split_once("://") {
            if let Some((credentials, _)) = authority.rsplit_once('@') {
                if !credentials.is_empty() {
                    message = message.replace(&format!("{credentials}@"), "***@");
                }
            }
        }
    }
    message
}

fn load_cache_file(cache_root: &Path) -> CacheFile {
    let Ok(bytes) = fs::read(cache_path(cache_root)) else {
        return CacheFile::default();
    };
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    serde_json::from_slice(stripped).unwrap_or_default()
}

pub fn load_cached_workshop_items(cache_root: &Path, app_id: u32) -> Vec<WorkshopItem> {
    let Ok(store) = store_for_cache_root(cache_root) else {
        return Vec::new();
    };
    import_legacy_cache(&store, cache_root);
    let repo = store.repos().workshop;
    let game_id = app_id.to_string();
    let mut items = BTreeMap::new();
    // Older rows used the item's own source string, which can be "cache"
    // after an offline fallback. Both spellings describe the same item.
    for source in ["steam", "cache"] {
        let Ok(rows) = repo.list(source, Some(game_id.as_str()), 5_000) else {
            continue;
        };
        for row in rows {
            if let Some(item) = row_to_item(row, cache_root) {
                items.entry(item.id.clone()).or_insert(item);
            }
        }
    }
    items.into_values().collect()
}

/// Read-only view of the legacy JSON snapshot.
///
/// Render-time callers cannot run database IO, so they keep using the
/// untouched backup file until the shell provides a background snapshot.
pub fn legacy_cached_workshop_items(cache_root: &Path, app_id: u32) -> Vec<WorkshopItem> {
    let mut items = BTreeMap::new();
    for root in legacy_cache_roots(cache_root) {
        for entry in load_cache_file(&root).items.into_values() {
            if entry.item.app_id == app_id {
                items.entry(entry.item.id.clone()).or_insert(entry.item);
            }
        }
    }
    items.into_values().collect()
}

pub fn store_cached_workshop_items(cache_root: &Path, items: &[WorkshopItem]) -> AppResult<()> {
    let store = store_for_cache_root(cache_root)?;
    import_legacy_cache(&store, cache_root);
    let repo = store.repos().workshop;
    let fetched_at = now_ms();
    for item in items {
        if item.app_id == 0 || item.id.trim().is_empty() {
            continue;
        }
        repo.upsert(&item_to_row(item, fetched_at))?;
    }
    let _ = repo.trim(5_000);
    Ok(())
}

fn item_to_row(item: &WorkshopItem, fetched_at: i64) -> WorkshopItemRow {
    // Empty fields mean "not in this response". Passing them as NULL keeps
    // the richer values already stored for the same item.
    let text = |value: &str| {
        (!value.trim().is_empty()).then(|| value.to_string())
    };
    WorkshopItemRow {
        source: if item.source.trim().is_empty() {
            "steam".to_string()
        } else {
            item.source.clone()
        },
        id: item.id.clone(),
        game_id: Some(item.app_id.to_string()),
        name: text(&item.title),
        author: text(&item.creator),
        rating: (item.vote_score != 0).then_some(item.vote_score as f64),
        subscriptions: (item.subscriptions != 0).then_some(item.subscriptions as i64),
        updated_at: (item.updated != 0).then_some(item.updated as i64),
        cover_url: text(&item.preview_url),
        cover_file: item
            .preview_path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned()),
        detail_text: text(&item.description),
        tags: (!item.tags.is_empty())
            .then(|| serde_json::to_string(&item.tags).ok())
            .flatten(),
        views: (item.views != 0).then_some(item.views as i64),
        fetched_at,
        ..WorkshopItemRow::default()
    }
}

fn row_to_item(row: WorkshopItemRow, cache_root: &Path) -> Option<WorkshopItem> {
    let app_id: u32 = row.game_id.as_deref()?.parse().ok()?;
    let preview_path = row.cover_file.map(|file| {
        let path = PathBuf::from(&file);
        if path.is_absolute() {
            path
        } else {
            let cache = if cache_root.file_name().and_then(|name| name.to_str())
                == Some("workshop-cache")
            {
                cache_root.to_path_buf()
            } else {
                cache_root.join("workshop-cache")
            };
            cache.join("workshop-images").join(path)
        }
    });
    Some(WorkshopItem {
        id: row.id,
        app_id,
        title: row.name.unwrap_or_default(),
        creator: row.author.unwrap_or_default(),
        description: row.detail_text.unwrap_or_default(),
        preview_url: row.cover_url.unwrap_or_default(),
        preview_path,
        views: row.views.unwrap_or(0).max(0) as u64,
        subscriptions: row.subscriptions.unwrap_or(0).max(0) as u64,
        favorited: 0,
        vote_score: row.rating.unwrap_or(0.0).round() as i64,
        created: 0,
        updated: row.updated_at.unwrap_or(0).max(0) as u64,
        tags: row
            .tags
            .as_deref()
            .and_then(|tags| serde_json::from_str(tags).ok())
            .unwrap_or_default(),
        source: row.source,
        installed: false,
        local_path: None,
        update_available: false,
        dependency_ids: Vec::new(),
    })
}

/// Import the legacy JSON cache once. The file is left untouched as a
/// backup and is never written again.
fn import_legacy_cache(store: &Store, cache_root: &Path) {
    let documents = store.repos().documents;
    if documents
        .get(CACHE_IMPORT_MARKER)
        .ok()
        .flatten()
        .is_some()
    {
        return;
    }
    let mut imported = false;
    let repo = store.repos().workshop;
    for root in legacy_cache_roots(cache_root) {
        let path = cache_path(&root);
        if !path.is_file() {
            continue;
        }
        imported = true;
        for entry in load_cache_file(&root).items.into_values() {
            let fetched_at = (entry.fetched_at as i64).saturating_mul(1000);
            let _ = repo.upsert(&item_to_row(&entry.item, fetched_at));
        }
    }
    if imported {
        let _ = documents.put(
            CACHE_IMPORT_MARKER,
            "{\"source\":\"workshop-cache.json\",\"mode\":\"one-time\"}",
        );
    }
}

/// The cache root and, for `<data_root>/workshop-cache`, the data root where
/// the oldest JSON snapshots lived.
fn legacy_cache_roots(cache_root: &Path) -> Vec<PathBuf> {
    let mut roots = vec![cache_root.to_path_buf()];
    if cache_root.file_name().and_then(|name| name.to_str()) == Some("workshop-cache") {
        if let Some(parent) = cache_root.parent() {
            if parent != cache_root {
                roots.push(parent.to_path_buf());
            }
        }
    }
    roots
}

/// Fetch a Steam Workshop browse page using the public SSR JSON response.
///
/// Uses a local curl binary with a hard wall-clock timeout. Any network,
/// timeout, or parse failure falls back to cached items for this app. If no
/// cache exists, a typed `Network` error is returned and local scanning remains
/// unaffected.
pub fn refresh_workshop_page(
    app_id: u32,
    query: &str,
    sort: WorkshopSort,
    page: u32,
    cache_root: &Path,
    timeout_secs: u64,
) -> AppResult<WorkshopPage> {
    if app_id == 0 {
        return Err(AppError::new(ErrorKind::InvalidData, "invalid app_id 0"));
    }
    let page = page.max(1);
    fs::create_dir_all(cache_root).map_err(|error| AppError::path(cache_root, error))?;
    let url = workshop_browse_url(app_id, query, sort, page);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temp_html = cache_root.join(format!(
        ".workshop-fetch-{}-{stamp}.html",
        std::process::id()
    ));
    let _temp_cleanup = TempFileGuard(temp_html.clone());
    let timeout = timeout_secs.clamp(1, 60).to_string();
    let proxy = settings_for_cache_root(cache_root).effective_proxy();
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let mut command = build_curl_command(curl, &url, &temp_html, &timeout, proxy.as_deref());
    let command_result = command.output();
    let fetched = match command_result {
        Ok(output) if output.status.success() => fs::read_to_string(&temp_html).ok(),
        Ok(output) => {
            let raw_stderr = String::from_utf8_lossy(&output.stderr);
            let stderr = sanitize_curl_stderr(&raw_stderr, proxy.as_deref());
            return fallback_page(
                app_id,
                query,
                sort,
                page,
                cache_root,
                format!("Steam Workshop 网络请求失败: {stderr}"),
            );
        }
        Err(error) => {
            return fallback_page(
                app_id,
                query,
                sort,
                page,
                cache_root,
                format!("Steam Workshop 网络客户端不可用: {error}"),
            );
        }
    };
    let Some(html) = fetched else {
        return fallback_page(
            app_id,
            query,
            sort,
            page,
            cache_root,
            "Steam Workshop 响应无法读取".to_string(),
        );
    };
    match parse_workshop_html(&html, app_id) {
        Some(parsed) => {
            let mut items = parsed.items;
            normalize_cached_flags(&mut items);
            store_cached_workshop_items(cache_root, &items)?;
            Ok(WorkshopPage {
                items,
                total: parsed.total,
                page,
                total_pages: parsed.total_pages.max(1),
                source: "network".to_string(),
                warning: None,
                update_count: 0,
                unknown_update_count: 0,
            })
        }
        None => fallback_page(
            app_id,
            query,
            sort,
            page,
            cache_root,
            "Steam Workshop 响应结构无法解析".to_string(),
        ),
    }
}

fn normalize_cached_flags(items: &mut [WorkshopItem]) {
    for item in items {
        item.installed = false;
        item.local_path = None;
        item.update_available = false;
        if item.source.trim().is_empty() {
            item.source = "steam".to_string();
        }
    }
}

fn fallback_page(
    app_id: u32,
    query: &str,
    sort: WorkshopSort,
    page: u32,
    cache_root: &Path,
    warning: String,
) -> AppResult<WorkshopPage> {
    let cached = load_cached_workshop_items(cache_root, app_id);
    if cached.is_empty() {
        return Err(AppError::new(ErrorKind::Network, warning));
    }
    let filtered = super::filter_sort_workshop(&cached, query, &[], sort);
    let total = filtered.len() as u64;
    let offset = (page.saturating_sub(1) as usize).saturating_mul(PAGE_SIZE as usize);
    let items: Vec<WorkshopItem> = filtered
        .into_iter()
        .skip(offset)
        .take(PAGE_SIZE as usize)
        .collect();
    let total_pages = ((total as u32).saturating_add(PAGE_SIZE - 1) / PAGE_SIZE).max(1);
    Ok(WorkshopPage {
        items,
        total,
        page,
        total_pages,
        source: "cache".to_string(),
        warning: Some(warning),
        update_count: 0,
        unknown_update_count: 0,
    })
}

pub fn workshop_browse_url(app_id: u32, query: &str, sort: WorkshopSort, page: u32) -> String {
    let mut url = format!(
        "https://steamcommunity.com/workshop/browse/?appid={}&section=readytouseitems&browsesort={}&num_per_page={}&p={}&days=-1",
        app_id,
        sort.browse_sort(),
        PAGE_SIZE,
        page.max(1)
    );
    let trimmed = query.trim();
    if !trimmed.is_empty() {
        url.push_str("&searchtext=");
        url.push_str(&percent_encode(trimmed));
    }
    url
}

fn percent_encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(*byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[derive(Debug)]
struct ParsedPage {
    items: Vec<WorkshopItem>,
    total: u64,
    total_pages: u32,
}

fn parse_workshop_html(html: &str, app_id: u32) -> Option<ParsedPage> {
    let data = extract_ssr_json(html)?;
    let query_data = query_data(&data)?;
    let queries = query_data.get("queries")?.as_array()?;
    let mut results = None;
    let mut total = 0u64;
    let mut total_pages = 0u32;
    for query in queries {
        let state = query.get("state");
        let Some(data) = state.and_then(|state| state.get("data")) else {
            continue;
        };
        let Some(found) = data.get("results").and_then(Value::as_array) else {
            continue;
        };
        results = Some((found, data));
        total = json_u64(data.get("total_count")).unwrap_or(found.len() as u64);
        total_pages = json_u64(data.get("total_pages")).unwrap_or(0) as u32;
        break;
    }
    let (results, browse_data) = results?;
    let creator_names: BTreeMap<&str, &str> = browse_data
        .get("creator_player_link_details")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let public = entry.get("public_data")?;
            let steam_id = public.get("steamid")?.as_str()?;
            let name = public.get("persona_name")?.as_str()?.trim();
            (!name.is_empty()).then_some((steam_id, name))
        })
        .collect();
    let items: Vec<WorkshopItem> = results
        .iter()
        .filter_map(|result| workshop_item_from_ssr(result, app_id))
        .map(|mut item| {
            if let Some(name) = creator_names.get(item.creator.as_str()) {
                item.creator = (*name).to_owned();
            }
            item
        })
        .collect();
    if total_pages == 0 && total > 0 {
        total_pages = ((total as u32).saturating_add(PAGE_SIZE - 1) / PAGE_SIZE).max(1);
    }
    Some(ParsedPage {
        items,
        total,
        total_pages,
    })
}

/// Parse a captured Steam Workshop browse HTML page (SSR JSON) without network.
pub fn parse_workshop_page_html(html: &str, app_id: u32, page: u32) -> AppResult<WorkshopPage> {
    let parsed = parse_workshop_html(html, app_id).ok_or_else(|| {
        AppError::new(
            ErrorKind::InvalidData,
            "Steam Workshop HTML 中没有可解析的 valve-ssr-data 列表",
        )
    })?;
    Ok(WorkshopPage {
        items: parsed.items,
        total: parsed.total,
        page: page.max(1),
        total_pages: parsed.total_pages.max(1),
        source: "html".to_string(),
        warning: None,
        update_count: 0,
        unknown_update_count: 0,
    })
}

fn extract_ssr_json(html: &str) -> Option<Value> {
    for marker in [
        "id=\"valve-ssr-data\"",
        "id='valve-ssr-data'",
        "valve-ssr-data",
    ] {
        let Some(marker_index) = html.find(marker) else {
            continue;
        };
        let script_start = html[..marker_index].rfind("<script")?;
        let open_end = html[marker_index..].find('>')? + marker_index;
        let close_start = html[open_end..].find("</script>")? + open_end;
        let json_text = html[open_end + 1..close_start].trim();
        if let Ok(value) = serde_json::from_str::<Value>(json_text) {
            return Some(value);
        }
        let _ = script_start;
    }
    None
}

fn query_data(data: &Value) -> Option<Value> {
    let candidate = data
        .pointer("/props/pageProps/renderContext/queryData")
        .or_else(|| data.pointer("/renderContext/queryData"))?;
    match candidate {
        Value::String(text) => serde_json::from_str(text).ok(),
        Value::Object(_) => Some(candidate.clone()),
        _ => None,
    }
}

fn workshop_item_from_ssr(value: &Value, app_id: u32) -> Option<WorkshopItem> {
    let object = value.as_object()?;
    let id = value_to_string(object.get("publishedfileid").or_else(|| object.get("id")))?;
    let title = string_value(object.get("title")).unwrap_or_default();
    let description = string_value(
        object
            .get("short_description")
            .or_else(|| object.get("description")),
    )
    .unwrap_or_default();
    let creator = value_to_string(object.get("creator")).unwrap_or_default();
    let preview_url = string_value(
        object
            .get("preview_url")
            .or_else(|| object.get("previewurl")),
    )
    .unwrap_or_default();
    let views = json_u64(object.get("views")).unwrap_or(0);
    let subscriptions = json_u64(object.get("subscriptions")).unwrap_or(0);
    let favorited = json_u64(object.get("favorited")).unwrap_or(0);
    let total_votes = json_u64(object.get("total_votes")).unwrap_or(0) as i64;
    let star_rating = json_i64(object.get("star_rating")).unwrap_or(-1);
    let vote_score = json_i64(object.get("vote_score")).unwrap_or_else(|| {
        if star_rating >= 0 {
            (star_rating * total_votes) / 5
        } else {
            0
        }
    });
    let created =
        json_u64(object.get("time_created").or_else(|| object.get("created"))).unwrap_or(0);
    let updated =
        json_u64(object.get("time_updated").or_else(|| object.get("updated"))).unwrap_or(0);
    let mut tags = Vec::new();
    if let Some(tag_values) = object.get("tags").and_then(Value::as_array) {
        for tag in tag_values {
            let text = match tag {
                Value::String(text) => Some(text.clone()),
                Value::Object(tag_object) => tag_object
                    .get("display_name")
                    .or_else(|| tag_object.get("tag"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                _ => None,
            };
            if let Some(text) = text.map(|text| text.trim().to_string()) {
                if !text.is_empty() && !tags.contains(&text) {
                    tags.push(text);
                }
            }
        }
    }
    let mut dependency_ids = Vec::new();
    if let Some(dependencies) = object.get("dependency_ids").and_then(Value::as_array) {
        for dependency in dependencies {
            if let Some(id) = value_to_string(Some(dependency)) {
                if !dependency_ids.contains(&id) {
                    dependency_ids.push(id);
                }
            }
        }
    }
    let item_app_id = json_u64(object.get("consumer_appid"))
        .map(|id| id as u32)
        .filter(|id| *id > 0)
        .unwrap_or(app_id);
    Some(WorkshopItem {
        id,
        app_id: item_app_id,
        title,
        creator,
        description,
        preview_url,
        preview_path: None,
        views,
        subscriptions,
        favorited,
        vote_score,
        created,
        updated,
        tags,
        source: "steam".to_string(),
        installed: false,
        local_path: None,
        update_available: false,
        dependency_ids,
    })
}

fn string_value(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn value_to_string(value: Option<&Value>) -> Option<String> {
    let text = string_value(value)?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn json_u64(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn json_i64(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|value| value.round() as i64)),
        Value::String(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    }
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| AppError::path(parent, error))?;
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("state");
    let staged = path.with_file_name(format!(".{file_name}.{}-{stamp}.tmp", std::process::id()));
    fs::write(&staged, bytes).map_err(|error| AppError::path(&staged, error))?;
    if let Err(error) = replace_file(&staged, path) {
        let _ = fs::remove_file(&staged);
        return Err(AppError::path(path, error));
    }
    Ok(())
}

#[cfg(windows)]
fn replace_file(staged: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, ReplaceFileW, MOVEFILE_REPLACE_EXISTING, REPLACEFILE_IGNORE_MERGE_ERRORS,
        REPLACEFILE_WRITE_THROUGH,
    };
    let wide =
        |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain(Some(0)).collect() };
    let staged_wide = wide(staged);
    let target_wide = wide(target);
    let success = if target.exists() {
        unsafe {
            ReplaceFileW(
                target_wide.as_ptr(),
                staged_wide.as_ptr(),
                std::ptr::null(),
                REPLACEFILE_WRITE_THROUGH | REPLACEFILE_IGNORE_MERGE_ERRORS,
                std::ptr::null(),
                std::ptr::null(),
            )
        }
    } else {
        unsafe {
            MoveFileExW(
                staged_wide.as_ptr(),
                target_wide.as_ptr(),
                MOVEFILE_REPLACE_EXISTING,
            )
        }
    };
    if success == 0 {
        let code = unsafe { GetLastError() };
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            format!("atomic replace failed: Windows error {code}"),
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn replace_file(staged: &Path, target: &Path) -> std::io::Result<()> {
    fs::rename(staged, target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::AppSettings;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "pdxnext-workshop-cache-{label}-{}-{stamp}",
            std::process::id()
        ))
    }

    #[test]
    fn settings_proxy_is_loaded_from_cache_parent_and_passed_to_curl() {
        let root = unique_temp_dir("proxy");
        let cache_root = root.join("workshop-cache");
        fs::create_dir_all(&cache_root).unwrap();
        let settings = AppSettings {
            proxy_mode: "manual".to_string(),
            proxy_url: "127.0.0.1:7890".to_string(),
            ..AppSettings::default()
        };
        SettingsStore::new(&root).save(&settings).unwrap();

        let loaded = settings_for_cache_root(&cache_root);
        let proxy = loaded.effective_proxy();
        assert_eq!(proxy.as_deref(), Some("http://127.0.0.1:7890"));

        let output = cache_root.join("response.html");
        let command = build_curl_command(
            "curl.exe",
            "https://steamcommunity.com/workshop/browse/?appid=1158310",
            &output,
            "5",
            proxy.as_deref(),
        );
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let proxy_pos = args.iter().position(|arg| arg == "--proxy").unwrap();
        assert_eq!(args[proxy_pos + 1], "http://127.0.0.1:7890");
        assert!(args.iter().any(|arg| arg == "--max-time"));
        assert_eq!(
            args.last().unwrap(),
            "https://steamcommunity.com/workshop/browse/?appid=1158310"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn curl_stderr_redacts_proxy_credentials() {
        let proxy = "http://alice:topsecret@127.0.0.1:7890";
        let sanitized = sanitize_curl_stderr(
            "curl: (5) Could not connect to alice:topsecret@127.0.0.1:7890 via http://alice:topsecret@127.0.0.1:7890",
            Some(proxy),
        );
        assert!(!sanitized.contains("alice"));
        assert!(!sanitized.contains("topsecret"));
        assert!(sanitized.contains("***@127.0.0.1:7890"));
    }

    #[test]
    fn temp_file_guard_removes_stale_response() {
        let root = unique_temp_dir("cleanup");
        fs::create_dir_all(&root).unwrap();
        let response = root.join(".workshop-fetch-test.html");
        fs::write(&response, b"body").unwrap();
        {
            let _guard = TempFileGuard(response.clone());
            assert!(response.exists());
        }
        assert!(!response.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sqlite_rows_roundtrip_the_workshop_item_fields() {
        let item = WorkshopItem {
            id: "42".to_string(),
            app_id: 255_710,
            title: "Real Title".to_string(),
            creator: "Author".to_string(),
            description: "Description".to_string(),
            preview_url: "https://images.steamusercontent.com/a.png".to_string(),
            preview_path: Some(PathBuf::from("abc.png")),
            views: 5,
            subscriptions: 6,
            favorited: 0,
            vote_score: 4,
            created: 0,
            updated: 9,
            tags: vec!["Map".to_string()],
            source: "steam".to_string(),
            installed: false,
            local_path: None,
            update_available: false,
            dependency_ids: Vec::new(),
        };
        let row = item_to_row(&item, 1_234);
        assert_eq!(row.game_id.as_deref(), Some("255710"));
        assert_eq!(row.fetched_at, 1_234);
        let back = row_to_item(row, Path::new("data/workshop-cache")).expect("row");
        assert_eq!(back.id, item.id);
        assert_eq!(back.app_id, item.app_id);
        assert_eq!(back.title, item.title);
        assert_eq!(back.creator, item.creator);
        assert_eq!(back.description, item.description);
        assert_eq!(back.tags, item.tags);
        assert_eq!(back.subscriptions, item.subscriptions);
        assert_eq!(
            back.preview_path,
            Some(Path::new("data/workshop-cache/workshop-images/abc.png").to_path_buf())
        );
    }
}
