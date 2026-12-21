//! Game library card covers: Steam portrait capsules with graceful fallbacks.
//!
//! The grid tile is a 2:3 poster, so only genuine portrait art may fill it:
//! Steam's `library_600x900` / `library_capsule` images (local cache first, then
//! the official CDN) or a designed placeholder. Wide `header`/`hero` art is
//! never cropped into the card.

use std::collections::HashMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::label::Label;
use gpui_kit::*;
use sha2::{Digest, Sha256};

use crate::contracts::GameInstallation;
use crate::store::{now_ms, ImageRecord};
use crate::ui::shell::{game_monogram, AppView};
use crate::ui::theme;

use super::super::shared_page::{game_cover_fallback, game_detail_art};

/// Steam's portrait library capsule is a strict 2:3 poster.
pub(super) const LIBRARY_POSTER_RATIO: f32 = 2.0 / 3.0;

/// Portrait files written by Steam into `appcache/librarycache`. Each entry is
/// a portrait capsule (300x450 locally, 600x900 official). Landscape headers
/// (`library_header`/`header`) and wide heroes are deliberately absent.
const LOCAL_PORTRAIT_NAMES: &[&str] = &[
    "library_600x900.jpg",
    "library_600x900.png",
    "library_600x900_2x.jpg",
    "library_600x900_schinese.jpg",
    "library_600x900_english.jpg",
    "library_capsule.jpg",
    "library_capsule.png",
    "library_capsule_2x.jpg",
    "library_capsule_schinese.jpg",
    "library_capsule_english.jpg",
];

/// Official Steam CDN hosts (subdomains of `steamstatic.com`).
const PORTRAIT_HOSTS: &[&str] = &["steamstatic.com"];
const LIBRARY_COVER_CACHE_DIR: &str = "library-covers";
const PORTRAIT_CACHE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp", "bmp"];
const PORTRAIT_DOWNLOAD_LIMIT: u64 = 12 * 1024 * 1024;
static PORTRAIT_LOCKS: [Mutex<()>; 8] = [const { Mutex::new(()) }; 8];
/// A failed download may be retried after this long, or immediately when the
/// online-images switch is turned back on.
const PORTRAIT_RETRY_AFTER: Duration = Duration::from_secs(600);

#[derive(Clone)]
pub(super) enum PortraitState {
    Ready(PathBuf),
    Pending,
    Missing(Instant, bool),
}

/// Process-local in-memory cache of resolved game library artwork.
///
/// Rendering reads exclusively from this cache (zero filesystem I/O, zero
/// `reg.exe` spawns, zero header decoding). Resolution and optional CDN
/// downloads run on the background executor via `AppView::warm_library_art`.
#[derive(Default)]
pub(crate) struct GameArtCache {
    portraits: HashMap<String, PortraitState>,
    details: HashMap<String, Option<(PathBuf, bool)>>,
    prewarm_epoch: u64,
}

impl GameArtCache {
    pub(super) fn portrait(&self, key: &str, allow_online: bool) -> PortraitState {
        match self.portraits.get(key) {
            Some(PortraitState::Ready(path)) => PortraitState::Ready(path.clone()),
            Some(PortraitState::Pending) => PortraitState::Pending,
            Some(PortraitState::Missing(failed_at, attempted_online))
                if !should_retry_missing(allow_online, *failed_at, *attempted_online) =>
            {
                PortraitState::Missing(*failed_at, *attempted_online)
            }
            _ => PortraitState::Pending,
        }
    }

    pub(super) fn needs_portrait_warm(&self, key: &str, allow_online: bool) -> bool {
        match self.portraits.get(key) {
            Some(PortraitState::Ready(_)) | Some(PortraitState::Pending) => false,
            Some(PortraitState::Missing(failed_at, attempted_online)) => {
                should_retry_missing(allow_online, *failed_at, *attempted_online)
            }
            None => true,
        }
    }

    pub(super) fn detail_art(&self, game_id: &str) -> Option<&(PathBuf, bool)> {
        self.details.get(game_id).and_then(Option::as_ref)
    }

    pub(super) fn needs_detail_warm(&self, game_id: &str) -> bool {
        !self.details.contains_key(game_id)
    }

    #[cfg(test)]
    pub(super) fn clear(&mut self) {
        self.portraits.clear();
        self.details.clear();
    }
}

/// Official portrait capsule URLs, highest resolution first. `library_600x900`
/// exists for every Steam app; the `_2x` variant is 600x900 when published.
fn portrait_urls(app_id: u32) -> [String; 2] {
    [
        format!(
            "https://cdn.cloudflare.steamstatic.com/steam/apps/{app_id}/library_600x900_2x.jpg"
        ),
        format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{app_id}/library_600x900.jpg"),
    ]
}

pub(super) fn portrait_key(game: &GameInstallation) -> String {
    let app_id = crate::steam::app_id_for_game(game)
        .map(|id| id.to_string())
        .unwrap_or_default();
    format!("{}|{app_id}", game.id)
}

fn should_retry_missing(allow_online: bool, failed_at: Instant, attempted_online: bool) -> bool {
    allow_online && (!attempted_online || failed_at.elapsed() >= PORTRAIT_RETRY_AFTER)
}

/// Pure-memory cover element for one library tile. Never performs I/O on the
/// render thread; missing entries are filled by `AppView::warm_library_art`.
pub(super) fn library_card_cover(
    game: &GameInstallation,
    cache: &GameArtCache,
    allow_online: bool,
) -> AnyElement {
    let monogram = game_monogram(&game.id);
    let key = portrait_key(game);
    match cache.portrait(&key, allow_online) {
        PortraitState::Ready(path) => portrait_image(path, monogram),
        PortraitState::Pending | PortraitState::Missing(..) => portrait_placeholder(monogram),
    }
}

enum LocalResolveResult {
    Ready(PathBuf),
    NeedsOnline(u32),
    Missing,
}

fn indexed_portrait(data_root: &Path, app_id: u32) -> Option<PathBuf> {
    let store = crate::data::app_data::shared_store(data_root).ok()?;
    let repos = store.repos();
    for url in portrait_urls(app_id) {
        let Some(key) = portrait_cache_key(&url, PORTRAIT_HOSTS) else {
            continue;
        };
        let record_key = format!("library-cover:{app_id}:{key}");
        let Ok(Some(record)) = repos.images.get(&record_key) else {
            continue;
        };
        if record.relative_path.is_empty() {
            continue;
        }
        let (Some(width), Some(height)) = (record.width, record.height) else {
            continue;
        };
        if !portrait_dimensions_ok(width, height) {
            continue;
        }
        let candidate = data_root.join(&record.relative_path);
        if !is_reparse_or_symlink(&candidate) && candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn resolve_local_portrait(game: &GameInstallation, data_root: &Path, allow_online: bool) -> LocalResolveResult {
    let Some(app_id) = crate::steam::app_id_for_game(game) else {
        return LocalResolveResult::Missing;
    };
    if let Some(path) = indexed_portrait(data_root, app_id) {
        return LocalResolveResult::Ready(path);
    }
    if let Some(path) = local_portrait_paths(app_id)
        .into_iter()
        .find(|path| portrait_file_ok(path))
    {
        return LocalResolveResult::Ready(path);
    }
    if let Some(path) = cached_portrait(data_root, app_id) {
        return LocalResolveResult::Ready(path);
    }
    if allow_online {
        LocalResolveResult::NeedsOnline(app_id)
    } else {
        LocalResolveResult::Missing
    }
}

impl AppView {
    /// Pre-resolve portrait capsules and detail hero art for all discovered
    /// games on the background executor. Local results are applied in a single
    /// batch notify so opening the library renders covers on the very first
    /// frame with zero UI-thread I/O.
    pub(crate) fn warm_library_art(&mut self, cx: &mut Context<Self>) {
        if self.games.is_empty() {
            return;
        }
        let allow_online = self.settings.online_images_enabled;
        let mut portrait_jobs: Vec<(String, GameInstallation)> = Vec::new();
        let mut detail_jobs: Vec<GameInstallation> = Vec::new();
        for game in &self.games {
            let key = portrait_key(game);
            if self.library_art.needs_portrait_warm(&key, allow_online) {
                self.library_art
                    .portraits
                    .insert(key.clone(), PortraitState::Pending);
                portrait_jobs.push((key, game.clone()));
            }
            if self.library_art.needs_detail_warm(&game.id) {
                detail_jobs.push(game.clone());
            }
        }
        if portrait_jobs.is_empty() && detail_jobs.is_empty() {
            return;
        }
        self.library_art.prewarm_epoch = self.library_art.prewarm_epoch.wrapping_add(1);
        let epoch = self.library_art.prewarm_epoch;
        let data_root = self.data_root.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let data_root_for_local = data_root.clone();
            let (local_portraits, local_details, online_queue) = executor
                .spawn(async move {
                    let mut portraits = Vec::with_capacity(portrait_jobs.len());
                    let mut online = Vec::new();
                    for (key, game) in portrait_jobs {
                        match resolve_local_portrait(&game, &data_root_for_local, allow_online) {
                            LocalResolveResult::Ready(path) => {
                                portraits.push((key, PortraitState::Ready(path)));
                            }
                            LocalResolveResult::NeedsOnline(app_id) => {
                                online.push((key, app_id));
                            }
                            LocalResolveResult::Missing => {
                                portraits.push((key, PortraitState::Missing(Instant::now(), false)));
                            }
                        }
                    }
                    let details: Vec<(String, Option<(PathBuf, bool)>)> = detail_jobs
                        .into_iter()
                        .map(|game| {
                            let art = game_detail_art(&game);
                            (game.id, art)
                        })
                        .collect();
                    (portraits, details, online)
                })
                .await;

            let keep_going = this
                .update(cx, |this, cx| {
                    if this.library_art.prewarm_epoch != epoch {
                        return false;
                    }
                    let mut changed = false;
                    for (key, state) in local_portraits {
                        this.library_art.portraits.insert(key, state);
                        changed = true;
                    }
                    for (game_id, art) in local_details {
                        this.library_art.details.insert(game_id, art);
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                    true
                })
                .unwrap_or(false);

            if !keep_going || online_queue.is_empty() {
                return;
            }

            // Bounded sequential download in the background so we never spawn
            // a burst of curl processes on startup.
            let mut fetched_batch = Vec::with_capacity(online_queue.len());
            for (key, app_id) in online_queue {
                let data_root_for_fetch = data_root.clone();
                let fetched = executor
                    .spawn(async move { download_portrait(app_id, &data_root_for_fetch) })
                    .await;
                let state = match fetched {
                    Some(path) => PortraitState::Ready(path),
                    None => PortraitState::Missing(Instant::now(), true),
                };
                fetched_batch.push((key, state));
            }

            let _ = this.update(cx, |this, cx| {
                if this.library_art.prewarm_epoch != epoch {
                    return;
                }
                for (key, state) in fetched_batch {
                    this.library_art.portraits.insert(key, state);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// Keep the downloaded original only after its pixels prove a portrait
/// capsule. The shared workshop loader accepts any image, so a missing `_2x`
/// placeholder or a wide `header` returned by the CDN must not become a poster.
fn download_portrait(app_id: u32, data_root: &Path) -> Option<PathBuf> {
    let cache = data_root.join(LIBRARY_COVER_CACHE_DIR);
    let settings = crate::settings::SettingsStore::new(data_root.to_path_buf()).load();
    if !settings.online_images_enabled {
        return None;
    }
    let proxy = settings.effective_proxy();
    for url in portrait_urls(app_id) {
        let Some(key) = portrait_cache_key(&url, PORTRAIT_HOSTS) else {
            continue;
        };
        let lock = &PORTRAIT_LOCKS[usize::from(key.as_bytes()[0]) % PORTRAIT_LOCKS.len()];
        let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(path) = cached_portrait_candidate(&cache, &key) {
            if portrait_file_ok(&path) {
                return Some(path);
            }
            discard_invalid_portrait(&path);
        }
        let Some(bytes) = fetch_portrait_bytes(&url, proxy.as_deref()) else {
            continue;
        };
        let Some(extension) = portrait_bytes_extension(&bytes) else {
            continue;
        };
        if !portrait_bytes_ok(&bytes) {
            continue;
        }
        if fs::create_dir_all(&cache).is_err() {
            continue;
        }
        let path = cache.join(format!("{key}.{extension}"));
        if crate::workshop::atomic_write(&path, &bytes).is_err() || !portrait_file_ok(&path) {
            let _ = fs::remove_file(&path);
            continue;
        }
        for old in PORTRAIT_CACHE_EXTENSIONS
            .iter()
            .filter(|old| **old != extension)
        {
            let _ = fs::remove_file(cache.join(format!("{key}.{old}")));
        }
        index_portrait(data_root, app_id, &key, &url, &path);
        return Some(path);
    }
    None
}

fn fetch_portrait_bytes(url: &str, proxy: Option<&str>) -> Option<Vec<u8>> {
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let output = crate::workshop::build_curl_command(curl, url, Path::new("-"), "8", proxy)
        .args(["--max-filesize", &PORTRAIT_DOWNLOAD_LIMIT.to_string()])
        .output()
        .ok()?;
    if !output.status.success() || output.stdout.len() as u64 > PORTRAIT_DOWNLOAD_LIMIT {
        return None;
    }
    Some(output.stdout)
}

/// Find a portrait capsule in the local Steam library cache, including the
/// hashed subdirectories newer Steam clients use.
fn local_portrait_paths(app_id: u32) -> Vec<PathBuf> {
    let Some(root) = crate::steam::find_steam_root() else {
        return Vec::new();
    };
    let app_dir = root
        .join("appcache")
        .join("librarycache")
        .join(app_id.to_string());
    if !app_dir.is_dir() {
        return Vec::new();
    }
    let mut candidates = portrait_candidates_in_dir(&app_dir);
    let mut subdirs: Vec<PathBuf> = fs::read_dir(&app_dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir() && !is_reparse_or_symlink(path))
        .collect();
    subdirs.sort();
    for dir in subdirs {
        candidates.extend(portrait_candidates_in_dir(&dir));
    }
    candidates
}

fn portrait_candidates_in_dir(dir: &Path) -> Vec<PathBuf> {
    LOCAL_PORTRAIT_NAMES
        .iter()
        .map(|name| dir.join(name))
        .filter(|path| !is_reparse_or_symlink(path) && path.is_file())
        .collect()
}

/// Local cover cache lives under the caller's data root. The key is the SHA-256
/// of the exact official URL, matching the files written by `download_portrait`.
fn portrait_cache_key(url: &str, hosts: &[&str]) -> Option<String> {
    let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
    let valid_host = host
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'));
    let allowed = hosts.iter().any(|domain| {
        host == *domain
            || host
                .strip_suffix(domain)
                .is_some_and(|prefix| prefix.ends_with('.'))
    });
    (allowed && valid_host && !path.is_empty() && !url.contains(['\\', '\r', '\n']))
        .then(|| format!("{:x}", Sha256::digest(url.as_bytes())))
}

/// Offline-first lookup: both official portrait URLs are checked in the data
/// root's disk cache without consulting the online-images switch. Candidate
/// pixels are validated before any hit is returned, so a wide or truncated file
/// falls through to Steam's local cache/placeholder and never renders as a poster.
fn cached_portrait(data_root: &Path, app_id: u32) -> Option<PathBuf> {
    let cache = data_root.join(LIBRARY_COVER_CACHE_DIR);
    let candidates = portrait_urls(app_id);
    for url in candidates.iter() {
        let Some(key) = portrait_cache_key(url, PORTRAIT_HOSTS) else {
            continue;
        };
        if let Some(path) = cached_portrait_candidate(&cache, &key) {
            if portrait_file_ok(&path) {
                return Some(path);
            }
            discard_invalid_portrait(&path);
        }
    }
    None
}

fn cached_portrait_candidate(cache: &Path, key: &str) -> Option<PathBuf> {
    PORTRAIT_CACHE_EXTENSIONS
        .iter()
        .map(|extension| cache.join(format!("{key}.{extension}")))
        .find(|path| !is_reparse_or_symlink(path) && path.is_file())
}

fn discard_invalid_portrait(path: &Path) {
    let _ = fs::remove_file(path);
}

fn is_reparse_or_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
}

/// Decode dimensions from the fetched bytes before writing, then verify the
/// atomic destination too. This rejects landscape art and HTML error pages.
fn portrait_bytes_ok(bytes: &[u8]) -> bool {
    image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_dimensions().ok())
        .is_some_and(|(width, height)| portrait_dimensions_ok(width, height))
}

fn portrait_bytes_extension(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', 13, 10, 26, 10, ..] => Some("png"),
        [0xff, 0xd8, 0xff, ..] => Some("jpg"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        [b'B', b'M', ..] => Some("bmp"),
        _ => None,
    }
}

fn index_portrait(data_root: &Path, app_id: u32, key: &str, url: &str, path: &Path) {
    let Ok(store) = crate::data::app_data::shared_store(data_root) else {
        return;
    };
    let now = now_ms();
    let dimensions = image::image_dimensions(path).ok();
    let relative_path = path
        .strip_prefix(data_root)
        .ok()
        .map(|relative| relative.to_string_lossy().replace('\\', "/"));
    let content_hash = fs::read(path)
        .ok()
        .map(|bytes| format!("{:x}", Sha256::digest(&bytes)));
    let record = ImageRecord {
        key: format!("library-cover:{app_id}:{key}"),
        source: "library-cover".to_string(),
        url: Some(url.to_string()),
        relative_path: relative_path.unwrap_or_default(),
        content_hash,
        width: dimensions.map(|(width, _)| width),
        height: dimensions.map(|(_, height)| height),
        bytes: fs::metadata(path).ok().map(|metadata| metadata.len()),
        validated_at: Some(now),
        accessed_at: now,
        last_used_at: None,
    };
    let _ = store.repos().images.upsert(&record);
}

fn portrait_dimensions_ok(width: u32, height: u32) -> bool {
    height > width && ((width as f32 / height as f32) - LIBRARY_POSTER_RATIO).abs() <= 0.05
}

/// A candidate only counts when its pixels are actually portrait, so a
/// mislabeled landscape capsule can never be cropped into a poster.
fn portrait_file_ok(path: &Path) -> bool {
    image::image_dimensions(path)
        .map(|(width, height)| portrait_dimensions_ok(width, height))
        .unwrap_or(false)
}

fn portrait_image(path: PathBuf, monogram: &'static str) -> AnyElement {
    div()
        .size_full()
        .bg(gpui::rgb(theme::SURFACE_HI()))
        .child(
            img(path)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .with_fallback(move || game_cover_fallback(monogram)),
        )
        .into_any_element()
}

fn portrait_placeholder(monogram: &'static str) -> AnyElement {
    let typography = theme::typography();
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .bg(gpui::linear_gradient(
            0.0,
            gpui::linear_color_stop(gpui::rgb(theme::SURFACE_HI()), 0.0),
            gpui::linear_color_stop(gpui::rgb(theme::SURFACE()), 1.0),
        ))
        .child(
            Label::new(monogram)
                .text_color(gpui::rgb(theme::MUTED()))
                .text_size(px(typography.section_size()))
                .font_family(typography.font_family.clone())
                .font_semibold(),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    #[::core::prelude::v1::test]
    fn local_names_never_use_landscape_capsules() {
        for name in LOCAL_PORTRAIT_NAMES {
            assert!(!name.contains("header"), "{name} is a landscape header");
            assert!(!name.contains("hero"), "{name} is a wide hero image");
            assert!(!name.contains("logo"), "{name} is a logo, not a capsule");
        }
    }

    #[::core::prelude::v1::test]
    fn official_urls_target_the_portrait_capsule() {
        let urls = portrait_urls(1158310);
        assert!(urls[0].contains("/steam/apps/1158310/library_600x900_2x.jpg"));
        assert!(urls[1].contains("/steam/apps/1158310/library_600x900.jpg"));
        assert!(urls
            .iter()
            .all(|url| url.starts_with("https://cdn.cloudflare.steamstatic.com/")));
    }

    #[::core::prelude::v1::test]
    fn a_landscape_image_is_never_accepted_as_a_portrait() {
        let landscape =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/assets/themes/eu5/background.jpg");
        if landscape.is_file() {
            assert!(!portrait_file_ok(&landscape));
        }
    }

    #[::core::prelude::v1::test]
    fn retry_follows_the_online_switch_without_hammering_the_cdn() {
        let now = Instant::now();
        // Offline: never fetch. Just enabled after an offline miss: fetch now.
        assert!(!should_retry_missing(false, now, false));
        assert!(should_retry_missing(true, now, false));
        // A failed online attempt waits for the cooldown before retrying.
        assert!(!should_retry_missing(true, now, true));
    }
    fn temp_root(name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pdxnext-library-cover-{name}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("temp root");
        root
    }

    fn write_portrait_bytes(width: u32, height: u32, format: image::ImageFormat) -> Vec<u8> {
        let image = image::RgbImage::from_pixel(width, height, image::Rgb([40, 52, 76]));
        let mut encoded = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut encoded, format)
            .expect("encode portrait");
        encoded.into_inner()
    }

    #[::core::prelude::v1::test]
    fn offline_cache_uses_official_keys_and_validates_portrait_pixels() {
        let root = temp_root("offline");
        let cache = root.join(LIBRARY_COVER_CACHE_DIR);
        fs::create_dir_all(&cache).expect("seed cache");
        let urls = portrait_urls(1158310);
        let key = portrait_cache_key(&urls[1], PORTRAIT_HOSTS).expect("cache key");
        assert_eq!(
            key,
            "67228cc4960ede6bf41fc8a2c106dbca9a38ad0b712a7f6745a97fa9f319f7a2"
        );
        let path = cache.join(format!("{key}.jpg"));
        fs::write(
            &path,
            write_portrait_bytes(300, 450, image::ImageFormat::Jpeg),
        )
        .expect("write portrait cache");
        let cached = cached_portrait(&root, 1158310).expect("offline cached portrait");
        assert_eq!(cached, path);
        // A cache hit does not need a live Steam library; the caller can render
        // it while Steam is offline and online images are disabled.
        assert!(portrait_file_ok(&cached));
        let _ = fs::remove_dir_all(root);
    }

    #[::core::prelude::v1::test]
    fn offline_cache_discards_wide_or_truncated_candidates_and_falls_back() {
        let root = temp_root("invalid");
        let cache = root.join(LIBRARY_COVER_CACHE_DIR);
        fs::create_dir_all(&cache).expect("seed cache");
        let urls = portrait_urls(1158310);
        let key_2x = portrait_cache_key(&urls[0], PORTRAIT_HOSTS).expect("key 2x");
        let wide_path = cache.join(format!("{key_2x}.jpg"));
        fs::write(
            &wide_path,
            write_portrait_bytes(600, 330, image::ImageFormat::Jpeg),
        )
        .expect("write landscape candidate");
        assert!(cached_portrait(&root, 1158310).is_none());
        assert!(
            !wide_path.exists(),
            "a landscape cache candidate must be evicted"
        );
        let key_1x = portrait_cache_key(&urls[1], PORTRAIT_HOSTS).expect("key 1x");
        let fallback = cache.join(format!("{key_1x}.png"));
        fs::write(&fallback, b"not an image").expect("write corrupt candidate");
        assert!(cached_portrait(&root, 1158310).is_none());
        assert!(
            !fallback.exists(),
            "a truncated cache candidate must be evicted"
        );
        assert!(!portrait_bytes_ok(b"<html>404</html>"));
        let _ = fs::remove_dir_all(root);
    }

    #[::core::prelude::v1::test]
    fn cache_keys_are_strict_to_official_https_hosts() {
        let url = portrait_urls(1158310)[0].clone();
        assert!(portrait_cache_key(&url, &["steamstatic.com"]).is_some());
        assert!(portrait_cache_key(
            "http://cdn.cloudflare.steamstatic.com/steam/apps/1/a.jpg",
            PORTRAIT_HOSTS
        )
        .is_none());
        assert!(
            portrait_cache_key("https://steamstatic.com.evil.test/a.jpg", PORTRAIT_HOSTS).is_none()
        );
        assert_eq!(
            portrait_cache_key(&url, PORTRAIT_HOSTS),
            portrait_cache_key(&url, &["cdn.cloudflare.steamstatic.com"])
        );
    }

    #[::core::prelude::v1::test]
    fn first_download_then_rebuilt_state_reuses_the_cache_offline() {
        let root = temp_root("offline-reuse");
        let cache = root.join(LIBRARY_COVER_CACHE_DIR);
        fs::create_dir_all(&cache).expect("cache dir");
        let urls = portrait_urls(1158310);
        let key_2x = portrait_cache_key(&urls[0], PORTRAIT_HOSTS).expect("2x key");
        let key_1x = portrait_cache_key(&urls[1], PORTRAIT_HOSTS).expect("1x key");
        // First successful download: only the 600x900 candidate is valid, the
        // 2x URL returned a wide header that must be refused.
        let wide = write_portrait_bytes(600, 330, image::ImageFormat::Jpeg);
        assert!(!portrait_bytes_ok(&wide));
        let portrait = write_portrait_bytes(600, 900, image::ImageFormat::Jpeg);
        assert!(portrait_bytes_ok(&portrait));
        let downloaded = cache.join(format!("{key_1x}.jpg"));
        crate::workshop::atomic_write(&downloaded, &portrait).expect("atomic write");
        index_portrait(&root, 1158310, &key_1x, &urls[1], &downloaded);
        // Rebuild the in-memory state as a fresh launch would: the memo is
        // empty, and the disk cache alone must answer with no network.
        let mut art_cache = GameArtCache::default();
        art_cache.clear();
        let reused = cached_portrait(&root, 1158310).expect("cached portrait after rebuild");
        assert_eq!(reused, downloaded);
        assert!(portrait_file_ok(&reused));
        // The wide 2x file, if it ever landed on disk, is rejected and removed.
        let wide_path = cache.join(format!("{key_2x}.jpg"));
        fs::write(&wide_path, &wide).expect("write wide candidate");
        assert!(!portrait_file_ok(&wide_path));
        assert_eq!(cached_portrait(&root, 1158310), Some(reused.clone()));
        assert!(!wide_path.exists(), "wide candidate must be discarded");
        let _ = fs::remove_dir_all(root);
    }

    #[::core::prelude::v1::test]
    fn downloaded_portrait_is_written_atomically_and_indexed_with_dimensions() {
        let root = temp_root("index");
        let cache = root.join(LIBRARY_COVER_CACHE_DIR);
        fs::create_dir_all(&cache).expect("cache dir");
        let urls = portrait_urls(1158310);
        let key = portrait_cache_key(&urls[0], PORTRAIT_HOSTS).expect("key");
        let path = cache.join(format!("{key}.jpg"));
        let bytes = write_portrait_bytes(600, 900, image::ImageFormat::Jpeg);
        assert!(portrait_bytes_ok(&bytes));
        assert_eq!(portrait_bytes_extension(&bytes), Some("jpg"));
        crate::workshop::atomic_write(&path, &bytes).expect("atomic write");
        index_portrait(&root, 1158310, &key, &urls[0], &path);
        let store = crate::data::app_data::shared_store(&root).expect("store");
        let record = store
            .repos()
            .images
            .get(&format!("library-cover:1158310:{key}"))
            .expect("query")
            .expect("indexed portrait");
        assert_eq!(record.source, "library-cover");
        assert_eq!(record.url.as_deref(), Some(urls[0].as_str()));
        assert_eq!(record.relative_path, format!("library-covers/{key}.jpg"));
        assert_eq!((record.width, record.height), (Some(600), Some(900)));
        assert!(cached_portrait(&root, 1158310).is_some());
        let _ = fs::remove_dir_all(root);
    }
}
