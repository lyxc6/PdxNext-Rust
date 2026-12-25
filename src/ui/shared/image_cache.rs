//! Bounded LRU image cache for GPUI `img(...)` elements.
//!
//! Without a custom `ImageCache`, GPUI falls back to `window.use_asset`, which
//! retains every decoded `RenderImage` (uncompressed BGRA pixels plus its GPU
//! texture/atlas slot) for the lifetime of the window. Wrapping the shell root
//! with [`BoundedImageCache`] caps both entry count and decoded byte size,
//! downsamples oversized static images on the background executor, follows the
//! user's [`PerformanceSettings`] (`memory_mb` and `image_quality`), and calls
//! `cx.drop_image` on eviction.
//!
//! To avoid reload/IO thrashing and repaint storms on image-heavy pages (such
//! as Workshop + backdrop layers), the cache:
//! - never evicts entries that are still decoding (`Loading`),
//! - only evicts entries unused for at least [`EVICT_MIN_FRAME_GAP`] frames,
//! - coalesces decode-completion notifications into a 32 ms batch,
//! - scales both memory budget and max decoded edge from the active
//!   performance profile so switching presets in Settings takes effect live.

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::gpui::{
    hash, img, App, AppContext as _, Entity, ImageCache, ImageCacheError, ImageCacheItem, Img, RenderImage,
    Resource, Task, WeakEntity, Window,
};
use image::imageops::FilterType;
use image::Frame;

use crate::settings::PerformanceSettings;

/// Default maximum number of decoded images kept resident at once (balanced).
pub const DEFAULT_MAX_ENTRIES: usize = 128;

/// Default maximum decoded pixel bytes kept resident at once (balanced).
pub const DEFAULT_MAX_BYTES: usize = 48 * 1024 * 1024;

/// Soft limit for decoded Workshop thumbnails. Images in use can exceed it.
const MAX_THUMBNAIL_BYTES: usize = 16 * 1024 * 1024;

/// Longest edge (in pixels) allowed for full-bleed theme backgrounds (balanced).
pub const MAX_BACKDROP_EDGE: u32 = 1600;

/// Longest edge (in pixels) allowed for cards, thumbnails, and previews (balanced).
pub const MAX_CONTENT_EDGE: u32 = 640;

/// Minimum number of frames an entry must stay unused before it can be evicted.
const EVICT_MIN_FRAME_GAP: u64 = 4;

/// Window for coalescing background decode completion notifications.
const NOTIFY_COALESCE: Duration = Duration::from_millis(32);

/// Effective cache budget derived from [`PerformanceSettings`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ImageBudget {
    pub(crate) max_entries: usize,
    pub(crate) max_bytes: usize,
    pub(crate) backdrop_edge: u32,
    pub(crate) content_edge: u32,
}

impl ImageBudget {
    fn thumbnail_bytes(self) -> usize {
        (self.max_bytes / 4).min(MAX_THUMBNAIL_BYTES)
    }

    pub(crate) fn from_performance(perf: &PerformanceSettings) -> Self {
        let (max_entries, max_bytes) = if perf.memory_mb <= 128 {
            (96, 32 * 1024 * 1024)
        } else if perf.memory_mb <= 256 {
            (DEFAULT_MAX_ENTRIES, DEFAULT_MAX_BYTES)
        } else {
            (192, 96 * 1024 * 1024)
        };
        let (backdrop_edge, content_edge) = match perf.image_quality.as_str() {
            "saver" => (1280, 480),
            "high" => (2560, 1024),
            _ => (MAX_BACKDROP_EDGE, MAX_CONTENT_EDGE),
        };
        Self {
            max_entries,
            max_bytes,
            backdrop_edge,
            content_edge,
        }
    }
}

#[allow(dead_code)]
enum EntryState {
    Native(ImageCacheItem),
    Loading(Task<()>),
    Ready(Result<Arc<RenderImage>, ImageCacheError>),
}

impl EntryState {
    fn is_loading(&self) -> bool {
        matches!(self, Self::Loading(_))
    }

    fn loaded_image(&self) -> Option<Arc<RenderImage>> {
        match self {
            Self::Native(item) => item.get().and_then(Result::ok),
            Self::Loading(_) => None,
            Self::Ready(result) => result.as_ref().ok().cloned(),
        }
    }
}

struct CacheEntry {
    state: EntryState,
    bytes: usize,
    is_thumbnail: bool,
    last_used: u64,
    last_frame: u64,
    retry_after: Option<std::time::Instant>,
}

#[derive(Clone, Copy)]
enum DecodeSize {
    Default,
    Backdrop(u32),
    Thumbnail(u32),
}

/// LRU [`ImageCache`] that follows performance settings, downsamples large
/// static images, coalesces notifications, and drops evicted GPU textures.
pub struct BoundedImageCache {
    entries: HashMap<u64, CacheEntry>,
    total_bytes: usize,
    tick: u64,
    frame: u64,
    budget: ImageBudget,
    budget_trim_pending: bool,
    evictions: u64,
    backdrop_request: Option<BackdropRequest>,
    backdrop_lane: Arc<parking_lot::Mutex<()>>,
    notify_pending: bool,
    notify_task: Option<Task<()>>,
    window_active: bool,
    window_paused: bool,
    self_handle: Option<WeakEntity<Self>>,
}

impl BoundedImageCache {
    /// Create a cache entity initialized from the published performance profile.
    pub fn new(cx: &mut App) -> Entity<Self> {
        let budget = ImageBudget::from_performance(&crate::settings::current_performance());
        Self::with_budget(budget, cx)
    }

    /// Create a cache entity with explicit entry and byte budgets.
    #[allow(dead_code)]
    pub fn with_limits(max_entries: usize, max_bytes: usize, cx: &mut App) -> Entity<Self> {
        Self::with_budget(
            ImageBudget {
                max_entries: max_entries.max(1),
                max_bytes: max_bytes.max(1),
                backdrop_edge: MAX_BACKDROP_EDGE,
                content_edge: MAX_CONTENT_EDGE,
            },
            cx,
        )
    }

    fn with_budget(budget: ImageBudget, cx: &mut App) -> Entity<Self> {
        let entity = cx.new(|cx| Self {
            entries: HashMap::new(),
            total_bytes: 0,
            tick: 0,
            frame: 0,
            budget,
            budget_trim_pending: false,
            evictions: 0,
            backdrop_request: None,
            backdrop_lane: Arc::new(parking_lot::Mutex::new(())),
            notify_pending: false,
            notify_task: None,
            window_active: true,
            window_paused: false,
            self_handle: Some(cx.weak_entity()),
        });
        cx.observe_release(&entity, |cache, cx| {
            cache.notify_task = None;
            for (_, entry) in std::mem::take(&mut cache.entries) {
                if let Some(image) = entry.state.loaded_image() {
                    cx.drop_image(image, None);
                }
            }
            cache.total_bytes = 0;
        })
        .detach();
        entity
    }

    /// Sync the active performance profile, advance the frame counter, and
    /// evict stale entries when over budget.
    pub fn begin_frame(&mut self, window: &mut Window, cx: &mut App) {
        let perf = crate::settings::current_performance();
        let budget = ImageBudget::from_performance(&perf);
        let reduced = budget.max_bytes < self.budget.max_bytes
            || budget.max_entries < self.budget.max_entries;
        self.budget = budget;
        self.window_active = window.is_window_active();
        self.window_paused = !self.window_active;
        self.frame = self.frame.wrapping_add(1);
        if reduced || self.budget_trim_pending {
            // Keep the previous frame's images alive. Older images can be
            // reclaimed as soon as the settings change reaches the window.
            self.evict_stale(2, window, cx);
            self.budget_trim_pending = reduced && self.is_over_budget();
            if self.budget_trim_pending {
                window.request_animation_frame();
            }
        } else if !perf.should_pause_background_work(self.window_paused) {
            self.evict_stale(EVICT_MIN_FRAME_GAP, window, cx);
        }
    }

    /// Drop every cached image from this window and reset accounting.
    #[allow(dead_code)]
    pub fn clear(&mut self, window: &mut Window, cx: &mut App) {
        for (_, entry) in std::mem::take(&mut self.entries) {
            if let Some(image) = entry.state.loaded_image() {
                cx.drop_image(image, Some(window));
            }
        }
        self.cancel_backdrop();
        self.total_bytes = 0;
    }

    /// Current resident entry count, decoded bytes, and cumulative evictions.
    #[allow(dead_code)]
    pub fn stats(&self) -> (usize, usize, u64) {
        (self.entries.len(), self.total_bytes, self.evictions)
    }

    pub(crate) fn memory_usage(&self) -> (usize, usize) {
        (self.total_bytes, self.budget.max_bytes)
    }

    /// Size bounded thumbnails to their painted slot in physical pixels.
    /// Keep the generic image path for formats handled by GPUI, such as GIFs.
    pub(crate) fn thumbnail_element(cache: &Entity<Self>, path: &Path, slot_edge: f32) -> Img {
        if !is_static_raster_ext(path) {
            return img(path.to_path_buf()).image_cache(cache);
        }
        let resource = Resource::Path(Arc::from(path));
        let cache = cache.clone();
        img(move |window: &mut Window, cx: &mut App| {
            cache.update(cx, |cache, cx| {
                let edge = thumbnail_decode_edge(slot_edge, window.scale_factor(), cache.budget.content_edge);
                let key = hash(&("thumbnail", &resource, edge));
                cache.load_keyed(key, &resource, DecodeSize::Thumbnail(edge), window, cx)
            })
        })
    }

    fn is_over_budget(&self) -> bool {
        self.entries.len() > self.budget.max_entries || self.total_bytes > self.budget.max_bytes
    }

    fn evict_stale(&mut self, min_frame_gap: u64, window: &mut Window, cx: &mut App) {
        let mut thumbnail_bytes = self
            .entries
            .values()
            .filter(|entry| entry.is_thumbnail)
            .map(|entry| entry.bytes)
            .sum::<usize>();
        loop {
            let over_budget = self.is_over_budget();
            let over_thumbnail_budget = thumbnail_bytes > self.budget.thumbnail_bytes();
            if !over_budget && !over_thumbnail_budget {
                break;
            }
            let Some((&victim_key, _)) = self
                .entries
                .iter()
                .filter(|(_, entry)| {
                    (over_budget || entry.is_thumbnail)
                        && !entry.state.is_loading()
                        && self.frame.saturating_sub(entry.last_frame) >= min_frame_gap
                })
                .min_by_key(|(_, entry)| {
                    (over_thumbnail_budget && !entry.is_thumbnail, entry.last_used)
                })
            else {
                break;
            };
            if let Some(entry) = self.entries.remove(&victim_key) {
                self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
                if entry.is_thumbnail {
                    thumbnail_bytes -= entry.bytes;
                }
                self.evictions = self.evictions.saturating_add(1);
                if let Some(image) = entry.state.loaded_image() {
                    cx.drop_image(image, Some(window));
                }
            }
        }
    }

    fn schedule_notify(&mut self, cx: &mut App) {
        if self.notify_pending {
            return;
        }
        let perf = crate::settings::current_performance();
        if perf.should_pause_background_work(self.window_paused) {
            return;
        }
        let Some(weak) = self.self_handle.clone() else {
            return;
        };
        let coalesce = perf.notify_coalesce(self.window_active).max(NOTIFY_COALESCE);
        self.notify_pending = true;
        let bg = cx.background_executor().clone();
        self.notify_task = Some(cx.spawn(async move |cx| {
            bg.timer(coalesce).await;
            let _ = weak.update(cx, |cache, cx| {
                cache.notify_pending = false;
                cache.notify_task = None;
                cx.notify();
            });
        }));
    }

    fn spawn_static_load(
        &self,
        key: u64,
        resource: &Resource,
        size: DecodeSize,
        cx: &mut App,
    ) -> Option<EntryState> {
        let Resource::Path(path) = resource else {
            return None;
        };
        if !is_static_raster_ext(path) {
            return None;
        }
        let weak = self.self_handle.clone()?;
        let path_buf = path.as_ref().to_path_buf();
        let max_edge = match size {
            DecodeSize::Default => max_edge_for_path(&path_buf, self.budget),
            DecodeSize::Backdrop(edge) | DecodeSize::Thumbnail(edge) => edge,
        };
        let backdrop_request = self.backdrop_request.as_ref().filter(|request| request.key == key)
            .map(|request| (self.backdrop_lane.clone(), request.cancelled.clone(), request.disk_cache.clone(), request.revision));
        let bg = cx.background_executor().clone();
        let task = cx.spawn(async move |cx| {
            let decoded = bg.spawn(async move {
                if let Some((lane, cancelled, disk_cache, revision)) = backdrop_request {
                    let _lane = lane.lock();
                    if cancelled.load(Ordering::Relaxed) {
                        return None;
                    }
                    return Some(load_backdrop(&path_buf, max_edge, disk_cache.as_deref(), revision, &cancelled));
                }
                Some(decode_and_downsample(&path_buf, max_edge))
            }).await;
            let Some(decoded) = decoded else { return; };
            let _ = weak.update(cx, |cache, cx| {
                let Some(entry) = cache.entries.get_mut(&key) else {
                    return;
                };
                if let Ok(image) = &decoded {
                    let bytes = render_image_bytes(image);
                    if entry.bytes == 0 && bytes > 0 {
                        entry.bytes = bytes;
                        cache.total_bytes = cache.total_bytes.saturating_add(bytes);
                    }
                }
                if decoded.is_err() && matches!(size, DecodeSize::Backdrop(_)) {
                    entry.retry_after = Some(std::time::Instant::now() + Duration::from_secs(10));
                }
                entry.state = EntryState::Ready(decoded);
                if cache.backdrop_request.as_ref().is_some_and(|request| request.key == key)
                    && cache.window_active
                {
                    cx.notify();
                } else {
                    cache.schedule_notify(cx);
                }
            });
        });
        Some(EntryState::Loading(task))
    }
}

impl ImageCache for BoundedImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        self.load_keyed(hash(resource), resource, DecodeSize::Default, window, cx)
    }
}

impl BoundedImageCache {
    /// Keep reusable backgrounds in the bounded LRU when the stage releases them.
    /// A restored startup snapshot has no cache entry and releases its texture here.
    pub(crate) fn release_backdrop(&self, image: Arc<RenderImage>, window: &mut Window, cx: &mut App) {
        let cached = self.entries.values().any(|entry| {
            matches!(&entry.state, EntryState::Ready(Ok(cached)) if Arc::ptr_eq(cached, &image))
        });
        if !cached {
            cx.drop_image(image, Some(window));
        }
    }

    pub(crate) fn cancel_backdrop(&mut self) {
        if let Some(request) = self.backdrop_request.take() {
            if self.entries.get(&request.key).is_some_and(|entry| entry.state.is_loading()) {
                self.entries.remove(&request.key);
            }
        }
    }

    pub(crate) fn backdrop(
        &mut self,
        path: &Path,
        revision: u64,
        disk_cache: Option<&Path>,
        viewport_edge: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let resource = Resource::Path(Arc::from(path));
        // Quantize physical pixels so resize events do not start a job per DIP.
        let edge = ((viewport_edge * window.scale_factor()) as u32)
            .max(640).next_multiple_of(256).min(self.budget.backdrop_edge);
        let key = hash(&("home", &resource, revision, edge));
        if self.backdrop_request.as_ref().is_none_or(|request| request.key != key) {
            self.cancel_backdrop();
            self.backdrop_request = Some(BackdropRequest {
                key,
                revision,
                disk_cache: disk_cache.map(Path::to_path_buf),
                cancelled: Arc::new(AtomicBool::new(false)),
            });
        }
        if self.entries.get(&key).is_some_and(|entry| {
            entry.retry_after.is_some_and(|deadline| std::time::Instant::now() >= deadline)
        }) {
            self.entries.remove(&key);
        }
        self.load_keyed(key, &resource, DecodeSize::Backdrop(edge), window, cx)
    }

    fn load_keyed(
        &mut self, key: u64, resource: &Resource, size: DecodeSize,
        window: &mut Window, cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        let frame = self.frame;

        if !self.entries.contains_key(&key) {
            let state = self
                .spawn_static_load(key, resource, size, cx)
                .unwrap_or_else(|| EntryState::Native(ImageCacheItem::new(resource, cx)));
            self.entries.insert(
                key,
                CacheEntry {
                    state,
                    bytes: 0,
                    is_thumbnail: matches!(size, DecodeSize::Thumbnail(_)),
                    last_used: tick,
                    last_frame: frame,
                    retry_after: None,
                },
            );
        }

        let entry = self.entries.get_mut(&key).expect("entry just inserted");
        entry.last_used = tick;
        entry.last_frame = frame;
        let result = match &entry.state {
            EntryState::Native(item) => item.use_image(window),
            EntryState::Loading(_) => None,
            EntryState::Ready(res) => Some(res.clone()),
        };
        if entry.bytes == 0 {
            if let Some(Ok(image)) = &result {
                let bytes = render_image_bytes(image);
                if bytes > 0 {
                    entry.bytes = bytes;
                    self.total_bytes = self.total_bytes.saturating_add(bytes);
                }
            }
        }
        result
    }
}

struct BackdropRequest {
    key: u64,
    revision: u64,
    disk_cache: Option<PathBuf>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for BackdropRequest {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

type DecodedImage = Result<Arc<RenderImage>, ImageCacheError>;

fn load_backdrop(
    source: &Path,
    max_edge: u32,
    disk_cache: Option<&Path>,
    revision: u64,
    cancelled: &AtomicBool,
) -> DecodedImage {
    let Some((cache_path, stamp)) = disk_cache.zip(backdrop_stamp(source, revision, max_edge)) else {
        return decode_and_downsample(source, max_edge);
    };
    if let Some(image) = read_backdrop_pixels(cache_path, stamp, max_edge) {
        return Ok(image);
    }
    let decoded = decode_and_downsample(source, max_edge)?;
    if !cancelled.load(Ordering::Relaxed) && backdrop_stamp(source, revision, max_edge) == Some(stamp) {
        let _ = write_backdrop_pixels(cache_path, stamp, &decoded);
    }
    Ok(decoded)
}

fn backdrop_stamp(source: &Path, revision: u64, edge: u32) -> Option<u64> {
    let metadata = source.metadata().ok()?;
    // The cache is disposable. Any change to the rendering format invalidates it.
    Some(hash(&("pdx-home-bgra-v1", source, revision, edge, metadata.len(), metadata.modified().ok()?)))
}

fn read_backdrop_pixels(path: &Path, stamp: u64, max_edge: u32) -> Option<Arc<RenderImage>> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut header = [0; 16];
    file.read_exact(&mut header).ok()?;
    if header[..8] != stamp.to_le_bytes() {
        return None;
    }
    let width = u32::from_le_bytes(header[8..12].try_into().ok()?);
    let height = u32::from_le_bytes(header[12..16].try_into().ok()?);
    if width == 0 || height == 0 || width.max(height) > max_edge {
        return None;
    }
    let bytes = u64::from(width) * u64::from(height) * 4;
    if file.metadata().ok()?.len() != bytes + header.len() as u64 {
        return None;
    }
    let mut pixels = Vec::with_capacity(bytes as usize);
    file.take(bytes).read_to_end(&mut pixels).ok()?;
    if pixels.len() != bytes as usize {
        return None;
    }
    let rgba = image::RgbaImage::from_raw(width, height, pixels)?;
    Some(Arc::new(RenderImage::new([Frame::new(rgba)])))
}

fn write_backdrop_pixels(path: &Path, stamp: u64, image: &RenderImage) -> std::io::Result<()> {
    let Some((parent, pixels)) = path.parent().zip(image.as_bytes(0)) else {
        return Ok(());
    };
    std::fs::create_dir_all(parent)?;
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let size = image.size(0);
    let result = (|| {
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(&stamp.to_le_bytes())?;
        file.write_all(&(size.width.0 as u32).to_le_bytes())?;
        file.write_all(&(size.height.0 as u32).to_le_bytes())?;
        file.write_all(pixels)?;
        drop(file);
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

fn is_static_raster_ext(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|value| value.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "bmp"
    )
}

fn thumbnail_decode_edge(slot_edge: f32, scale: f32, quality_limit: u32) -> u32 {
    let physical_edge = (slot_edge * scale).ceil().clamp(1.0, quality_limit as f32) as u32;
    // Adjacent window sizes can reuse the same decoded image.
    physical_edge.next_multiple_of(64).min(quality_limit)
}

pub(crate) fn max_edge_for_path(path: &Path, budget: ImageBudget) -> u32 {
    let text = path.to_string_lossy().to_ascii_lowercase();
    if text.contains("theme-cache") || text.contains("background") {
        budget.backdrop_edge
    } else {
        budget.content_edge
    }
}

pub(crate) fn downsampled_dimensions(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    if width <= max_edge && height <= max_edge {
        return (width, height);
    }
    let scale = max_edge as f64 / width.max(height) as f64;
    let new_w = ((width as f64 * scale).round() as u32).max(1);
    let new_h = ((height as f64 * scale).round() as u32).max(1);
    (new_w, new_h)
}

fn decode_and_downsample(
    path: &Path,
    max_edge: u32,
) -> Result<Arc<RenderImage>, ImageCacheError> {
    let image = image::open(path)
        .map_err(|error| ImageCacheError::Other(Arc::new(error.into())))?;
    let (w, h) = (image.width(), image.height());
    let (target_w, target_h) = downsampled_dimensions(w, h, max_edge);
    let resized = if (target_w, target_h) != (w, h) {
        image.resize_exact(target_w, target_h, FilterType::Triangle)
    } else {
        image
    };
    let mut bgra = resized.into_rgba8();
    for pixel in bgra.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    let frame = Frame::new(bgra);
    Ok(Arc::new(RenderImage::new([frame])))
}

fn render_image_bytes(image: &RenderImage) -> usize {
    (0..image.frame_count())
        .filter_map(|index| image.as_bytes(index).map(|bytes| bytes.len()))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_follows_performance_profile() {
        let mut perf = PerformanceSettings::default();
        perf.memory_mb = 128;
        perf.image_quality = "saver".into();
        let saver = ImageBudget::from_performance(&perf);
        assert_eq!(saver.max_entries, 96);
        assert_eq!(saver.max_bytes, 32 * 1024 * 1024);
        assert_eq!(saver.thumbnail_bytes(), 8 * 1024 * 1024);
        assert_eq!(saver.backdrop_edge, 1280);
        assert_eq!(saver.content_edge, 480);

        perf.memory_mb = 256;
        perf.image_quality = "balanced".into();
        let balanced = ImageBudget::from_performance(&perf);
        assert_eq!(balanced.max_entries, 128);
        assert_eq!(balanced.max_bytes, 48 * 1024 * 1024);
        assert_eq!(balanced.thumbnail_bytes(), 12 * 1024 * 1024);
        assert_eq!(balanced.backdrop_edge, 1600);
        assert_eq!(balanced.content_edge, 640);

        perf.memory_mb = 512;
        perf.image_quality = "high".into();
        let high = ImageBudget::from_performance(&perf);
        assert_eq!(high.max_entries, 192);
        assert_eq!(high.max_bytes, 96 * 1024 * 1024);
        assert_eq!(high.thumbnail_bytes(), 16 * 1024 * 1024);
        assert_eq!(high.backdrop_edge, 2560);
        assert_eq!(high.content_edge, 1024);
    }

    #[test]
    fn max_edge_uses_full_size_for_backdrops_and_caps_cards() {
        let budget = ImageBudget::from_performance(&PerformanceSettings::default());
        assert_eq!(
            max_edge_for_path(Path::new("C:/data/theme-cache/ck3-background.jpg"), budget),
            MAX_BACKDROP_EDGE
        );
        assert_eq!(
            max_edge_for_path(
                Path::new("C:/data/workshop-cache/workshop-images/abc.png"),
                budget
            ),
            MAX_CONTENT_EDGE
        );
    }

    #[test]
    fn downsampled_dimensions_preserve_aspect_ratio_and_cap_edge() {
        assert_eq!(downsampled_dimensions(2560, 1440, 1600), (1600, 900));
        assert_eq!(downsampled_dimensions(2408, 1340, 1600), (1600, 890));
        assert_eq!(downsampled_dimensions(1024, 1024, 640), (640, 640));
        assert_eq!(downsampled_dimensions(2560, 1440, 640), (640, 360));
        assert_eq!(downsampled_dimensions(400, 300, 640), (400, 300));
    }

    #[test]
    fn backdrop_disk_cache_reuses_pixels_and_rejects_stale_or_truncated_entries() {
        let path = std::env::temp_dir().join(format!("pdx-home-bgra-test-{}.bin", std::process::id()));
        let pixels = image::RgbaImage::from_pixel(4, 3, image::Rgba([10, 20, 30, 255]));
        let original = RenderImage::new([Frame::new(pixels)]);
        write_backdrop_pixels(&path, 42, &original).expect("write first cache entry");
        let restored = read_backdrop_pixels(&path, 42, 4).expect("matching source and size");
        assert_eq!(restored.as_bytes(0), original.as_bytes(0));
        assert!(read_backdrop_pixels(&path, 41, 4).is_none());
        assert!(read_backdrop_pixels(&path, 42, 3).is_none());

        write_backdrop_pixels(&path, 43, &original).expect("replace existing cache entry");
        assert!(read_backdrop_pixels(&path, 42, 4).is_none());
        assert!(read_backdrop_pixels(&path, 43, 4).is_some());
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(17).unwrap();
        assert!(read_backdrop_pixels(&path, 43, 4).is_none());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn thumbnails_use_physical_pixels_up_to_the_selected_quality() {
        assert_eq!(thumbnail_decode_edge(56.0, 1.5, 640), 128);
        assert_eq!(thumbnail_decode_edge(198.0, 1.5, 640), 320);
        assert_eq!(thumbnail_decode_edge(300.0, 2.0, 480), 480);
        assert_eq!(thumbnail_decode_edge(300.0, 2.0, 640), 640);
    }
}
