use super::cache::{atomic_write, build_curl_command, sanitize_curl_stderr, settings_for_cache_root};
use super::persistence::store_for_cache_root;
use crate::contracts::{AppError, AppResult, ErrorKind};
use crate::store::{now_ms, BoundedCache, ImageRecord};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

const IMAGE_LIMIT: usize = 12 * 1024 * 1024;
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "webp", "gif"];
const STEAM_IMAGE_HOSTS: &[&str] = &[
    "steamusercontent.com",
    "steamstatic.com",
    "steamuserimages-a.akamaihd.net",
    "steamcdn-a.akamaihd.net",
];
static IMAGE_LOCKS: [Mutex<()>; 8] = [const { Mutex::new(()) }; 8];

/// Process-wide permit gate honoring `PerformanceSettings::download_concurrency`.
struct DownloadPermit {
    state: Mutex<usize>,
    ready: Condvar,
}

impl DownloadPermit {
    fn acquire(&'static self, max_parallel: usize) -> DownloadPermitGuard {
        let limit = max_parallel.clamp(1, 16);
        let mut active = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while *active >= limit {
            active = self.ready.wait(active).unwrap_or_else(|e| e.into_inner());
        }
        *active += 1;
        DownloadPermitGuard { permit: self }
    }
}

struct DownloadPermitGuard {
    permit: &'static DownloadPermit,
}

impl Drop for DownloadPermitGuard {
    fn drop(&mut self) {
        let mut active = self.permit.state.lock().unwrap_or_else(|e| e.into_inner());
        *active = active.saturating_sub(1);
        self.permit.ready.notify_one();
    }
}

fn download_permit() -> &'static DownloadPermit {
    static PERMIT: OnceLock<DownloadPermit> = OnceLock::new();
    PERMIT.get_or_init(|| DownloadPermit {
        state: Mutex::new(0),
        ready: Condvar::new(),
    })
}

/// Bounded hot layer for validated image paths. It is memory only, so a
/// render-time lookup never touches the database.
fn hot_images() -> &'static BoundedCache<String, PathBuf> {
    static HOT: OnceLock<BoundedCache<String, PathBuf>> = OnceLock::new();
    HOT.get_or_init(|| BoundedCache::new(512, 4 * 1024 * 1024))
}

/// Hot image cache counters: (hits, misses, evictions).
pub fn workshop_image_cache_stats() -> (u64, u64, u64) {
    hot_images().stats()
}

/// Canonical workshop cache directory for a data root or cache root.
///
/// Sub-caches such as `achievement-cache` keep their own directory, while a
/// real data root stores workshop images under `workshop-cache`.
fn workshop_root(root: &Path) -> PathBuf {
    if root.file_name().and_then(|name| name.to_str()) == Some("workshop-cache") {
        root.to_path_buf()
    } else if root.join("workshop-cache").is_dir()
        || root.join("settings.json").is_file()
        || root.join("pdxnext.sqlite").is_file()
    {
        root.join("workshop-cache")
    } else {
        root.to_path_buf()
    }
}

pub fn cached_workshop_image(cache_root: &Path, url: &str) -> Option<PathBuf> {
    let digest = image_key(url, STEAM_IMAGE_HOSTS)?;
    let key = format!("{digest:x}");
    let hot_key = format!("workshop-images:{key}");
    if let Some(path) = hot_images().get(&hot_key) {
        return path.is_file().then_some(path);
    }
    let path = cached_image(&workshop_root(cache_root).join("workshop-images"), &key)?;
    hot_images().insert(hot_key, path.clone(), path_weight(&path));
    Some(path)
}

/// Fetch a Steam-hosted preview or screenshot on a background worker.
/// Return the original cached image plus a cached square blurred backdrop
/// made from the same source image.
///
/// The original is kept intact for the foreground `ObjectFit::Contain` layer;
/// the derivative only fills the uncovered edges of a 1:1 tile. Decoding is
/// isolated per image: a bad source never blocks other tiles.
pub fn load_workshop_cover(cache_root: &Path, url: &str) -> AppResult<(PathBuf, Option<PathBuf>)> {
    let root = workshop_root(cache_root);
    let source = load_workshop_image(&root, url)?;
    let backdrop = build_workshop_backdrop(&root, url, &source).ok();
    Ok((source, backdrop))
}

pub fn load_workshop_backdrop(cache_root: &Path, url: &str) -> AppResult<PathBuf> {
    let root = workshop_root(cache_root);
    let source = load_workshop_image(&root, url)?;
    build_workshop_backdrop(&root, url, &source)
}

fn build_workshop_backdrop(root: &Path, url: &str, source: &Path) -> AppResult<PathBuf> {
    build_remote_backdrop(root, "workshop-backdrops", url, source, STEAM_IMAGE_HOSTS)
}

pub(crate) fn build_remote_backdrop(
    root: &Path,
    directory_name: &str,
    url: &str,
    source: &Path,
    allowed_hosts: &[&str],
) -> AppResult<PathBuf> {
    let digest = image_key(url, allowed_hosts)
        .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "Invalid image URL"))?;
    let directory = root.join(directory_name);
    let target = directory.join(format!("{digest:x}.png"));
    if target.is_file() {
        return Ok(target);
    }
    fs::create_dir_all(&directory)
        .map_err(|error| AppError::io("Create backdrop cache", error))?;
    let lock = &IMAGE_LOCKS[(usize::from(digest[0]) + IMAGE_LOCKS.len() / 2) % IMAGE_LOCKS.len()];
    let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
    if target.is_file() {
        return Ok(target);
    }
    let image = image::open(source)
        .map_err(|error| AppError::new(ErrorKind::InvalidData, error.to_string()))?;
    let backdrop = image
        .resize_to_fill(64, 64, image::imageops::FilterType::Triangle)
        .blur(8.0)
        .resize_exact(192, 192, image::imageops::FilterType::Triangle);
    let mut encoded = Cursor::new(Vec::new());
    backdrop
        .write_to(&mut encoded, image::ImageFormat::Png)
        .map_err(|error| AppError::new(ErrorKind::InvalidData, error.to_string()))?;
    atomic_write(&target, encoded.get_ref())?;
    Ok(target)
}

pub(crate) fn load_remote_cover(
    cache_root: &Path,
    image_dir: &str,
    backdrop_dir: &str,
    url: &str,
    allowed_hosts: &[&str],
) -> AppResult<(PathBuf, Option<PathBuf>)> {
    let source = load_remote_image(cache_root, image_dir, url, allowed_hosts)?;
    let backdrop = build_remote_backdrop(cache_root, backdrop_dir, url, &source, allowed_hosts).ok();
    Ok((source, backdrop))
}
pub fn load_workshop_image(cache_root: &Path, url: &str) -> AppResult<PathBuf> {
    load_remote_image(
        &workshop_root(cache_root),
        "workshop-images",
        url,
        STEAM_IMAGE_HOSTS,
    )
}

/// Fetch an inline image referenced in a Workshop mod description.
///
/// Accepts public `https://` hosts (not just Steam CDNs) while rejecting
/// non-HTTPS, credentials-in-URL, localhost, `.local`, `.internal`, and raw
/// IP literals. Transfers remain bounded by `IMAGE_LIMIT`, magic-byte
/// validation, and `DownloadPermit`.
pub fn load_workshop_description_image(cache_root: &Path, url: &str) -> AppResult<PathBuf> {
    let root = workshop_root(cache_root);
    let digest = public_image_key(url).ok_or_else(|| {
        AppError::new(
            ErrorKind::InvalidData,
            "Invalid or disallowed description image URL",
        )
    })?;
    let settings = settings_for_cache_root(&root);
    if !settings.online_images_enabled {
        return Err(AppError::unsupported("Online images are disabled"));
    }
    let directory = root.join("workshop-description-images");
    let key = format!("{digest:x}");
    let lock = &IMAGE_LOCKS[usize::from(digest[0]) % IMAGE_LOCKS.len()];
    let _guard = lock.lock().unwrap_or_else(|err| err.into_inner());
    let hot_key = format!("workshop-description-images:{key}");
    if let Some(path) = hot_images().get(&hot_key) {
        if path.is_file() {
            return Ok(path);
        }
    }
    let cached = cached_image(&directory, &key);
    let lifetime = Duration::from_secs(u64::from(settings.thumbnail_cache_days) * 86_400);
    if let Some(path) = &cached {
        if fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age < lifetime))
        {
            hot_images().insert(hot_key, path.clone(), path_weight(path));
            return Ok(path.clone());
        }
    }
    let _permit = download_permit().acquire(
        crate::settings::current_performance().effective_download_concurrency(false),
    );
    match fetch_image(&directory, &key, url, settings.effective_proxy().as_deref()) {
        Ok(path) => {
            hot_images().insert(hot_key, path.clone(), path_weight(&path));
            Ok(path)
        }
        Err(error) => cached.ok_or(error),
    }
}

/// Fetch an allow-listed remote image into a named cache directory.
///
/// Shared by workshop covers and Home news art: the caller names the cache
/// directory and the hosts it trusts, and gets back the validated file path.
pub(crate) fn load_remote_image(
    cache_root: &Path,
    directory_name: &str,
    url: &str,
    hosts: &[&str],
) -> AppResult<PathBuf> {
    let digest = image_key(url, hosts)
        .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "Invalid image URL"))?;
    let settings = settings_for_cache_root(cache_root);
    if !settings.online_images_enabled {
        return Err(AppError::unsupported("Online images are disabled"));
    }
    let directory = cache_root.join(directory_name);
    let key = format!("{digest:x}");
    // Collapse simultaneous requests for one image and bound concurrent transfers.
    let lock = &IMAGE_LOCKS[usize::from(digest[0]) % IMAGE_LOCKS.len()];
    let _guard = lock.lock().unwrap_or_else(|err| err.into_inner());
    let hot_key = format!("{directory_name}:{key}");
    if let Some(path) = hot_images().get(&hot_key) {
        if path.is_file() {
            return Ok(path);
        }
    }
    let cached = cached_image(&directory, &key);
    let indexes_workshop = directory_name == "workshop-images"
        && cache_root.file_name().and_then(|name| name.to_str()) == Some("workshop-cache");
    let lifetime = Duration::from_secs(u64::from(settings.thumbnail_cache_days) * 86_400);
    if let Some(path) = &cached {
        if fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age < lifetime))
        {
            hot_images().insert(hot_key, path.clone(), path_weight(path));
            if indexes_workshop {
                touch_image_index(cache_root, &key);
            }
            return Ok(path.clone());
        }
    }

    let _permit = download_permit().acquire(
        crate::settings::current_performance().effective_download_concurrency(false),
    );
    match fetch_image(&directory, &key, url, settings.effective_proxy().as_deref()) {
        Ok(path) => {
            hot_images().insert(hot_key, path.clone(), path_weight(&path));
            if indexes_workshop {
                index_image(cache_root, &key, url, &path);
            }
            Ok(path)
        }
        Err(error) => cached.ok_or(error),
    }
}

fn path_weight(path: &Path) -> u64 {
    path.to_string_lossy().len() as u64
}

/// Record a downloaded workshop cover in the shared image index.
fn index_image(cache_root: &Path, key: &str, url: &str, path: &Path) {
    let Ok(store) = store_for_cache_root(cache_root) else {
        return;
    };
    let now = now_ms();
    let record = ImageRecord {
        key: key.to_string(),
        source: "workshop".to_string(),
        url: Some(url.to_string()),
        relative_path: path
            .file_name()
            .map(|name| format!("workshop-images/{name}", name = name.to_string_lossy()))
            .unwrap_or_default(),
        content_hash: fs::read(path)
            .ok()
            .map(|bytes| format!("{:x}", Sha256::digest(&bytes))),
        width: None,
        height: None,
        bytes: fs::metadata(path).ok().map(|metadata| metadata.len()),
        validated_at: Some(now),
        accessed_at: now,
        last_used_at: None,
    };
    let _ = store.repos().images.upsert(&record);
}

fn touch_image_index(cache_root: &Path, key: &str) {
    if let Ok(store) = store_for_cache_root(cache_root) {
        let _ = store.repos().images.touch(key);
    }
}

/// Validate a public `https://` image URL for inline Workshop description images.
/// Rejects local/private/raw-IP hosts, credentials, whitespace, and control chars.
fn public_image_key(url: &str) -> Option<sha2::digest::Output<Sha256>> {
    if url.contains(['\\', '\r', '\n'])
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
    if path.is_empty() || host.is_empty() || host.contains(['@', ':', '[', ']']) {
        return None;
    }
    let lower = host.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
        || !lower.contains('.')
        || lower.starts_with('.')
        || lower.ends_with('.')
    {
        return None;
    }
    if lower.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    let valid_host = lower
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'));
    valid_host.then(|| Sha256::digest(url.as_bytes()))
}

fn image_key(url: &str, hosts: &[&str]) -> Option<sha2::digest::Output<Sha256>> {
    let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
    let valid_host = host
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'));
    (host_allowed(host, hosts) && valid_host && !path.is_empty() && !url.contains(['\\', '\r', '\n']))
        .then(|| Sha256::digest(url.as_bytes()))
}

/// Whether `host` is one of `hosts` or a subdomain of one of them.
fn host_allowed(host: &str, hosts: &[&str]) -> bool {
    hosts.iter().any(|domain| {
        host == *domain
            || host
                .strip_suffix(domain)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

fn cached_image(directory: &Path, key: &str) -> Option<PathBuf> {
    IMAGE_EXTENSIONS
        .iter()
        .map(|extension| directory.join(format!("{key}.{extension}")))
        .find(|path| path.is_file())
}

fn fetch_image(directory: &Path, key: &str, url: &str, proxy: Option<&str>) -> AppResult<PathBuf> {
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let output = build_curl_command(curl, url, Path::new("-"), "12", proxy)
        .args(["--max-filesize", &IMAGE_LIMIT.to_string()])
        .output()
        .map_err(|error| AppError::io("Run the Steam image client", error))?;
    if !output.status.success() {
        let stderr =
            sanitize_curl_stderr(&String::from_utf8_lossy(&output.stderr), proxy);
        let message = if stderr.is_empty() {
            "Image request failed".to_string()
        } else {
            stderr
        };
        return Err(AppError::new(ErrorKind::Network, message));
    }
    if output.stdout.len() > IMAGE_LIMIT {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "Image exceeds 12 MB limit",
        ));
    }
    let extension = image_extension(&output.stdout).ok_or_else(|| {
        AppError::new(ErrorKind::InvalidData, "Response is not a supported image format")
    })?;
    let path = directory.join(format!("{key}.{extension}"));
    atomic_write(&path, &output.stdout)?;
    for old in IMAGE_EXTENSIONS.iter().filter(|old| **old != extension) {
        let _ = fs::remove_file(directory.join(format!("{key}.{old}")));
    }
    Ok(path)
}

fn image_extension(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', 13, 10, 26, 10, ..] => Some("png"),
        [0xff, 0xd8, 0xff, ..] => Some("jpg"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("gif"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_urls_are_limited_to_steam_cdn_hosts_and_cache_keys_include_the_query() {
        let url = "https://images.steamusercontent.com/ugc/123/hash/";
        let hosts = STEAM_IMAGE_HOSTS;
        assert!(image_key(url, hosts).is_some());
        assert_ne!(image_key(url, hosts), image_key(&format!("{url}?imw=128"), hosts));
        assert!(image_key("https://images.steamusercontent.com.example.org/ugc/123", hosts).is_none());
        assert!(image_key("https://outside.example@images.steamusercontent.com/ugc/123", hosts).is_none());
        assert!(image_key("http://images.steamusercontent.com/ugc/123", hosts).is_none());
        assert!(image_key("https://braze-images.com/a/b.jpg", STEAM_IMAGE_HOSTS).is_none());
        assert!(image_key("https://braze-images.com/a/b.jpg", &["braze-images.com"]).is_some());
        assert!(image_key("https://braze-images.com.example.org/a.jpg", &["braze-images.com"]).is_none());
    }

    #[test]
    fn html_error_pages_are_not_cached_as_images() {
        assert_eq!(image_extension(b"RIFF\x00\x00\x00\x00WEBP"), Some("webp"));
        assert_eq!(image_extension(b"<html>not found</html>"), None);
    }

    #[test]
    fn public_description_image_urls_allow_external_https_and_block_private_hosts() {
        assert!(public_image_key("https://i.imgur.com/fVVaDCS.gif").is_some());
        assert!(public_image_key("https://images.steamusercontent.com/ugc/123/hash/").is_some());
        assert!(public_image_key("http://i.imgur.com/fVVaDCS.gif").is_none());
        assert!(public_image_key("https://localhost/a.png").is_none());
        assert!(public_image_key("https://127.0.0.1/a.png").is_none());
        assert!(public_image_key("https://192.168.1.1/a.png").is_none());
        assert!(public_image_key("https://printer.local/a.png").is_none());
        assert!(public_image_key("https://internal.internal/a.png").is_none());
        assert!(public_image_key("https://user@i.imgur.com/a.png").is_none());
        assert!(public_image_key("https://i.imgur.com:8080/a.png").is_none());
        assert!(public_image_key("https://intranet/a.png").is_none());
    }
}
