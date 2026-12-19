//! Localized Steam Store media and the public, account-independent DLC list.

use super::ownership::{entry_app_id, Listing, Snapshot};
use crate::contracts::{DlcEntry, GameInstallation};
use crate::settings::SettingsStore;
use crate::store::{migrate, now_ms, Store};
use crate::workshop::{atomic_write, build_curl_command, cached_workshop_image, load_workshop_image};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const STORE_LIMIT: usize = 2 * 1024 * 1024;
const STORE_TTL: Duration = Duration::from_secs(7 * 86_400);

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Media {
    name: String,
    description: String,
    cover: String,
    #[serde(default)]
    fetched_at: i64,
}

/// One DLC after a media pass. The entry keeps the original game text and the
/// localized Steam copy travels beside it so the page can show both.
pub(crate) struct MediaText {
    pub entry: DlcEntry,
    pub localized_name: Option<String>,
    pub localized_description: Option<String>,
}

/// One cache owner for the DLC domain.
///
/// The legacy JSON files stay the only writer until `migrate_legacy_json`
/// records the `dlc-cache` domain as done. After that this switches to the
/// unified Store document index and never writes both places.
#[derive(Clone)]
pub(crate) struct CacheStore {
    store: Option<Store>,
    migrated: bool,
}

impl CacheStore {
    pub(crate) fn new(store: Option<Store>) -> Self {
        let migrated = store.as_ref().is_some_and(|store| {
            migrate::migration_records(store)
                .ok()
                .is_some_and(|records| {
                    records
                        .iter()
                        .any(|record| record.domain == "dlc-cache" && record.status == "done")
                })
        });
        Self { store, migrated }
    }

    fn read<T: DeserializeOwned>(&self, key: &str, legacy: &Path) -> Option<T> {
        if self.migrated {
            let store = self.store.as_ref()?;
            let json = store.repos().documents.get(key).ok()??;
            return serde_json::from_str(&json).ok();
        }
        fs::read(legacy)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    }

    fn write<T: Serialize>(&self, key: &str, legacy: &Path, value: &T) {
        let Ok(json) = serde_json::to_string(value) else {
            return;
        };
        if self.migrated {
            if let Some(store) = &self.store {
                let _ = store.repos().documents.put(key, &json);
            }
        } else {
            let _ = atomic_write(legacy, json.as_bytes());
        }
    }
}

pub(crate) fn apply_ownership(entries: &mut [DlcEntry], steam: Option<&Snapshot>) {
    for entry in entries {
        // Fill only what the local manifest or a live account check can prove.
        // Entries without a verdict stay None and render as unknown.
        entry.owned = steam.and_then(|steam| steam.owned.get(&entry_app_id(entry)?).copied());
    }
}

/// A real store catalogue is short and named. DLC loaders advertise hundreds
/// of placeholder rows (one Stellaris loader reports 490), which must never be
/// turned into product rows.
pub(crate) fn listing_is_trusted(steam: &Snapshot) -> bool {
    let total = steam.total.max(steam.listing.len() + steam.unnamed);
    total == 0 || (total <= 200 && steam.unnamed * 2 <= total)
}

/// Merge Steam's catalogue into the rows discovered on disk.
///
/// * Cities: Skylines II has no local descriptors, so every Steam row is shown
///   and the ownership verdict is filled in afterwards.
/// * Other games keep disk rows authoritative. Steam-only entries are added
///   only when the signed-in account definitely does not own them, matching
///   the baseline's "not owned" section.
pub(crate) fn add_steam_listing(
    game: &GameInstallation,
    root: &Path,
    entries: &mut Vec<DlcEntry>,
    steam: Option<&Snapshot>,
    cache: &CacheStore,
) {
    let Some(app) = crate::steam::app_id_for_game(game) else {
        return;
    };
    let cs2 = game.id == "cities_skylines_2";
    let listing = match steam {
        Some(steam) if !steam.listing.is_empty() => {
            if listing_is_trusted(steam) {
                cache.write(
                    &format!("dlc-cache/list-{app}.json"),
                    &root.join("cache/dlc").join(format!("list-{app}.json")),
                    &steam.listing,
                );
                steam.listing.clone()
            } else if cs2 {
                cached_listing(root, app, cache)
            } else {
                return;
            }
        }
        _ if cs2 => cached_listing(root, app, cache),
        _ => return,
    };
    let verdict = |id: u32| steam.and_then(|steam| steam.owned.get(&id).copied());
    append_listing_rows(entries, listing, verdict, cs2);
}

fn cached_listing(root: &Path, app: u32, cache: &CacheStore) -> Vec<Listing> {
    let listing: Vec<Listing> = cache
        .read(
            &format!("dlc-cache/list-{app}.json"),
            &root.join("cache/dlc").join(format!("list-{app}.json")),
        )
        .unwrap_or_default();
    // A cache written by an older build (or copied from a loader) must not
    // turn into hundreds of fake covers while offline.
    if listing.len() > 200 {
        Vec::new()
    } else {
        listing
    }
}

fn append_listing_rows(
    entries: &mut Vec<DlcEntry>,
    listing: Vec<Listing>,
    verdict: impl Fn(u32) -> Option<bool>,
    all_rows: bool,
) {
    for item in listing {
        if item.id == 0 || item.name.trim().is_empty() {
            continue;
        }
        if entries
            .iter()
            .any(|existing| entry_app_id(existing) == Some(item.id))
        {
            continue;
        }
        let id = format!("steam:{}", item.id);
        if entries.iter().any(|existing| existing.id == id) {
            continue;
        }
        let owned = verdict(item.id);
        if !all_rows && owned != Some(false) {
            continue;
        }
        entries.push(DlcEntry {
            id: id.clone(),
            name: item.name,
            description: String::new(),
            path: PathBuf::new(),
            relative_path: id,
            thumbnail_path: None,
            steam_id: Some(item.id.to_string()),
            pops_id: String::new(),
            owned: if all_rows { None } else { Some(false) },
            content_state: "steam".into(),
            enabled: false,
            manageable: false,
            third_party: false,
        });
    }
}

/// Shared inputs for one media pass, so a large catalog reads settings once.
#[derive(Clone)]
pub(crate) struct MediaContext {
    cache_root: PathBuf,
    chinese: bool,
    online_images: bool,
    proxy: Option<String>,
    cache: CacheStore,
}

impl MediaContext {
    pub(crate) fn load(data_root: &Path, chinese: bool, cache: CacheStore) -> Self {
        let settings = SettingsStore::new(data_root).load();
        Self {
            cache_root: data_root.join("cache"),
            chinese,
            online_images: settings.online_images_enabled,
            proxy: settings.effective_proxy(),
            cache,
        }
    }
}

pub(crate) fn with_media(
    mut entry: DlcEntry,
    media_context: &MediaContext,
    fetch: bool,
) -> MediaText {
    if entry
        .thumbnail_path
        .as_ref()
        .is_some_and(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("dds")))
    {
        // The UI cannot decode DDS; fall through to a cached Steam cover instead.
        entry.thumbnail_path = None;
    }
    let Some(app) = entry_app_id(&entry) else {
        return MediaText { entry, localized_name: None, localized_description: None };
    };
    let language = if media_context.chinese { "schinese" } else { "english" };
    let cache = &media_context.cache_root;
    let path = cache.join("dlc").join(format!("{app}-{language}.json"));
    let key = format!("dlc-cache/{app}-{language}.json");
    let cached: Option<Media> = media_context.cache.read(&key, &path);
    let use_cached = !fetch
        || cached.as_ref().is_some_and(|media| {
            media.fetched_at > 0
                && now_ms().saturating_sub(media.fetched_at) < STORE_TTL.as_millis() as i64
        });
    let media = if use_cached {
        cached
    } else {
        let mut fresh = fetch_media(app, language, media_context.proxy.as_deref());
        if let Some(data) = &mut fresh {
            data.fetched_at = now_ms();
            media_context.cache.write(&key, &path, data);
        }
        fresh.or(cached)
    };
    let standard_cover = format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{app}/header.jpg");
    let mut cover = standard_cover.as_str();
    let mut localized_name = None;
    let mut localized_description = None;
    if let Some(media) = &media {
        localized_name = Some(media.name.clone())
            .filter(|name| !name.trim().is_empty() && name.trim() != entry.name.trim());
        localized_description = Some(media.description.clone()).filter(|text| {
            !text.trim().is_empty()
                && text.trim() != entry.description.trim()
                && (!media_context.chinese || has_cjk(text))
        });
        if !media.cover.is_empty() {
            cover = &media.cover;
        }
    }
    if media_context.online_images && entry.thumbnail_path.is_none() {
        let mut thumbnail = cached_workshop_image(cache, cover)
            .or_else(|| cached_workshop_image(cache, &standard_cover));
        if thumbnail.is_none() && fetch {
            thumbnail = load_workshop_image(cache, cover).ok();
            if thumbnail.is_none() && cover != standard_cover.as_str() {
                // A missing or rejected store cover must still leave the
                // standard Steam header as the final online fallback.
                thumbnail = load_workshop_image(cache, &standard_cover).ok();
            }
        }
        entry.thumbnail_path = thumbnail;
    }
    if entry.name.trim().is_empty() {
        if let Some(name) = localized_name.take() {
            entry.name = name;
        }
    }
    if entry.description.trim().is_empty() {
        if let Some(description) = localized_description.take() {
            entry.description = description;
        }
    }
    MediaText {
        entry,
        localized_name,
        localized_description,
    }
}

fn has_cjk(text: &str) -> bool {
    text.chars()
        .any(|ch| matches!(ch, '\u{4e00}'..='\u{9fff}'))
}

fn fetch_media(app: u32, language: &str, proxy: Option<&str>) -> Option<Media> {
    let url = format!("https://store.steampowered.com/api/appdetails?appids={app}&l={language}");
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let response = build_curl_command(curl, &url, Path::new("-"), "6", proxy)
        .args(["--max-filesize", &STORE_LIMIT.to_string()]).output().ok()?;
    if !response.status.success() || response.stdout.len() > STORE_LIMIT {
        return None;
    }
    parse_media(app, &response.stdout)
}

fn parse_media(app: u32, bytes: &[u8]) -> Option<Media> {
    let root: Value = serde_json::from_slice(bytes).ok()?;
    let envelope = root.get(app.to_string())?;
    let data = envelope.get("data")?;
    if envelope["success"].as_bool() != Some(true) || data["steam_appid"].as_u64()? != u64::from(app) {
        return None;
    }
    let text = |key: &str| data.get(key).and_then(Value::as_str).unwrap_or_default();
    Some(Media {
        name: plain_text(text("name")),
        description: plain_text(text("short_description")),
        cover: text("header_image").to_owned(),
        fetched_at: 0,
    })
}

fn plain_text(text: &str) -> String {
    let mut plain = String::new();
    let mut in_tag = false;
    for ch in text.chars().take(8192) {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                plain.push(' ');
            }
            _ if !in_tag => plain.push(ch),
            _ => {}
        }
    }
    plain.replace("&quot;", "\"").replace("&#39;", "'")
        .replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
        .replace("&nbsp;", " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn entry(id: &str, steam_id: Option<&str>) -> DlcEntry {
        DlcEntry {
            id: id.to_string(),
            name: format!("Name {id}"),
            description: String::new(),
            path: PathBuf::new(),
            relative_path: format!("{id}.dlc"),
            thumbnail_path: None,
            steam_id: steam_id.map(str::to_string),
            pops_id: id.to_string(),
            owned: Some(true),
            content_state: "files_present".to_string(),
            enabled: true,
            manageable: true,
            third_party: false,
        }
    }

    fn temp_root() -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("pdxnext-dlc-catalog-{}-{unique}", std::process::id()));
        fs::create_dir_all(&root).expect("create temp root");
        root
    }

    #[test]
    fn store_media_is_parsed_and_markup_is_stripped() {
        let payload = br#"{
            "1158310": {
                "success": true,
                "data": {
                    "steam_appid": 1158310,
                    "name": "Crusader Kings III: <b>Tours</b> &amp; Tournaments",
                    "short_description": "Adds <i>grand</i> tours&#39; and tournaments.",
                    "header_image": "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/1158310/header.jpg"
                }
            }
        }"#;
        let media = parse_media(1158310, payload).expect("parse media");
        assert_eq!(media.name, "Crusader Kings III: Tours & Tournaments");
        assert_eq!(media.description, "Adds grand tours' and tournaments.");
        assert!(media.cover.ends_with("/1158310/header.jpg"));
    }

    #[test]
    fn store_media_rejects_failed_or_mismatched_envelopes() {
        assert!(parse_media(1, br#"{"1":{"success":false}}"#).is_none());
        assert!(parse_media(1, br#"{"1":{"success":true,"data":{"steam_appid":2,"name":"x"}}}"#).is_none());
        assert!(parse_media(1, b"<html>blocked</html>").is_none());
    }

    #[test]
    fn ownership_stays_unknown_without_steam_and_follows_account_app_ids() {
        let mut entries = vec![entry("a", Some("10")), entry("b", Some("11")), entry("c", None)];
        apply_ownership(&mut entries, None);
        assert_eq!(entries.iter().map(|entry| entry.owned).collect::<Vec<_>>(), vec![None, None, None]);

        let mut owned = BTreeMap::new();
        owned.insert(10u32, true);
        owned.insert(11u32, false);
        let snapshot = Snapshot { listing: Vec::new(), owned, account: 76561198000000000, total: 0, unnamed: 0 };
        apply_ownership(&mut entries, Some(&snapshot));
        assert_eq!(entries.iter().map(|entry| entry.owned).collect::<Vec<_>>(), vec![Some(true), Some(false), None]);
    }

    #[test]
    fn a_loader_template_catalogue_is_not_trusted() {
        let real = Snapshot { listing: Vec::new(), owned: BTreeMap::new(), account: 1, total: 26, unnamed: 0 };
        assert!(listing_is_trusted(&real));
        let loader = Snapshot { listing: Vec::new(), owned: BTreeMap::new(), account: 1, total: 490, unnamed: 300 };
        assert!(!listing_is_trusted(&loader), "a loader table must never become DLC rows");
        let mostly_blank = Snapshot { listing: Vec::new(), owned: BTreeMap::new(), account: 1, total: 20, unnamed: 11 };
        assert!(!listing_is_trusted(&mostly_blank));
    }

    #[test]
    fn steam_only_rows_are_unowned_entries_and_never_duplicate_disk_rows() {
        let listing = vec![
            Listing { id: 10, name: "Owned on disk".to_string() },
            Listing { id: 11, name: "Not owned".to_string() },
            Listing { id: 12, name: "Owned but not installed".to_string() },
            Listing { id: 0, name: "Broken".to_string() },
        ];
        let mut disk = vec![entry("disk", Some("10"))];
        let verdict = |id: u32| match id {
            10 | 12 => Some(true),
            11 => Some(false),
            _ => None,
        };
        append_listing_rows(&mut disk, listing.clone(), verdict, false);
        assert_eq!(disk.len(), 2, "only the definitely unowned Steam-only row is added");
        assert_eq!(disk[1].id, "steam:11");
        assert_eq!(disk[1].owned, Some(false));
        assert_eq!(disk[1].steam_id.as_deref(), Some("11"));
        assert!(!disk[1].manageable);
        assert_eq!(disk[0].name, "Name disk", "disk rows stay authoritative");

        let mut cs2: Vec<DlcEntry> = Vec::new();
        append_listing_rows(&mut cs2, listing, verdict, true);
        assert_eq!(cs2.len(), 3, "Cities: Skylines II lists every named Steam row");
        assert!(cs2.iter().all(|row| row.owned.is_none() && !row.manageable));
    }

    #[test]
    fn cached_steam_listing_survives_offline() {
        let root = temp_root();
        let listing = vec![
            Listing { id: 949231, name: "Beach Properties".to_string() },
        ];
        let path = root.join("cache/dlc/list-949230.json");
        atomic_write(&path, &serde_json::to_vec(&listing).expect("listing json")).expect("cache listing");
        let offline = cached_listing(&root, 949230, &CacheStore::new(None));
        assert_eq!(offline.len(), 1, "list is cached for the next offline start");
        assert_eq!(offline[0].name, "Beach Properties");
        assert_eq!(offline[0].id, 949231);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn oversized_cached_listing_is_discarded() {
        let root = temp_root();
        let listing: Vec<Listing> = (1..=201)
            .map(|id| Listing { id, name: format!("DLC {id}") })
            .collect();
        let path = root.join("cache/dlc/list-1.json");
        atomic_write(&path, &serde_json::to_vec(&listing).expect("listing json"))
            .expect("cache listing");
        assert!(
            cached_listing(&root, 1, &CacheStore::new(None)).is_empty(),
            "a poisoned cache must not become hundreds of offline covers"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cache_switches_to_store_only_after_the_dlc_migration() {
        let root = temp_root();
        let legacy = root.join("cache/dlc/1-english.json");
        fs::create_dir_all(legacy.parent().expect("cache dir")).expect("create cache dir");
        fs::write(
            &legacy,
            br#"{"name":"Legacy","description":"old","cover":"","fetched_at":0}"#,
        )
        .expect("write legacy cache");
        let store = Store::open(&root).expect("open store");
        let key = "dlc-cache/1-english.json";

        let before = CacheStore::new(Some(store.clone()));
        assert!(!before.migrated, "a fresh database has not imported the JSON yet");
        let media: Media = before.read(key, &legacy).expect("legacy read");
        assert_eq!(media.name, "Legacy");

        let report = migrate::migrate_legacy_json(&store, &root).expect("migrate");
        assert!(report.all_done(), "the dlc-cache domain imports cleanly");

        let after = CacheStore::new(Some(store));
        assert!(after.migrated);
        let original = fs::read(&legacy).expect("legacy backup stays");
        let changed = Media {
            name: "From store".to_string(),
            ..Media::default()
        };
        after.write(key, &legacy, &changed);
        assert_eq!(fs::read(&legacy).expect("legacy unchanged"), original, "no dual write");
        let media: Media = after.read(key, &legacy).expect("store read");
        assert_eq!(media.name, "From store");
        let _ = fs::remove_dir_all(root);
    }
}
