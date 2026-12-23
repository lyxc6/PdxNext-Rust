//! Restart-safe snapshot of the Home page's game, artwork, and origin paths.
//!
//! One bounded binary file holds the metadata record, a downsampled
//! background, and an optional logo. A write replaces the previous snapshot
//! only after every field has been encoded and synced, and a read verifies
//! the complete file before any image reaches GPUI.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::gpui::RenderImage;
use image::imageops::FilterType as ResizeFilter;

use image::Frame;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::contracts::GameInstallation;

const FILE_NAME: &str = "home-preview.bin";
const MAGIC: &[u8; 8] = b"PDXHOMV1";
const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_RECORD_BYTES: usize = 256 * 1024;
const MAX_PREVIEW_EDGE: u32 = 960;
const MAX_BACKGROUND_BYTES: usize = 4 * 1024 * 1024;
const MAX_LOGO_BYTES: usize = 4 * 1024 * 1024;
const PREFIX_BYTES: usize = MAGIC.len() + 4;
const HASH_BYTES: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Record {
    pub game: GameInstallation,
    pub custom_background: Option<PathBuf>,
    #[serde(default)]
    pub display: DisplayData,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DisplayData {
    pub playset: Option<String>,
    pub news: Vec<crate::ui::pages::home_page::home_news::HomeNewsItem>,
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ImageBlob {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Snapshot {
    record: Record,
    background: ImageBlob,
    logo: Option<ImageBlob>,
}

/// Restore the last saved Home snapshot from `root`.
///
/// Missing, oversized, malformed, or partially valid files are ignored as a
/// whole. The returned paths are the original sources, not temporary copies.
pub(super) type Preview = (Record, Arc<RenderImage>, Option<Arc<RenderImage>>);

pub(super) fn read(root: &Path) -> Option<Preview> {
    let snapshot = read_snapshot(&root.join(FILE_NAME))?;
    let background = decode_render_image(snapshot.background)?;
    let logo = match snapshot.logo {
        Some(logo) => Some(decode_render_image(logo)?),
        None => None,
    };
    Some((snapshot.record, background, logo))
}

/// Atomically replace the Home snapshot in `root`.
///
/// The background must decode into a preview, otherwise the previous file is
/// left untouched. An unreadable or overly large optional logo is omitted so
/// the usable background and game record can still be restored.
pub(super) fn save_display(
    root: &Path,
    game: &GameInstallation,
    background: &RenderImage,
    logo: Option<&RenderImage>,
    custom: Option<&Path>,
    display: DisplayData,
) {
    let Some(background) = encode_preview(background) else {
        return;
    };
    let logo = logo.and_then(encode_preview);
    let snapshot = Snapshot {
        record: Record {
            game: game.clone(),
            display,
            custom_background: custom.map(Path::to_path_buf),
        },
        background,
        logo,
    };
    let Ok(bytes) = encode_snapshot(&snapshot) else {
        return;
    };
    let _ = crate::games::fs_util::atomic_write(&root.join(FILE_NAME), &bytes, None, false);
}

// Reuse the actual frame, even if an online update already removed its source.
// RenderImage pixels are BGRA. Scaling each channel preserves that order.
fn encode_preview(image: &RenderImage) -> Option<ImageBlob> {
    let size = image.size(0);
    let (w, h) = (size.width.0 as u32, size.height.0 as u32);
    if w == 0 || h == 0 { return None; }
    let pixels = image.as_bytes(0)?;
    let source = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(w, h, pixels)?;
    let (width, height) = preview_dimensions(w, h);
    let pixels = if (width, height) == (w, h) {
        pixels.to_vec()
    } else {
        image::imageops::resize(&source, width, height, ResizeFilter::Triangle).into_raw()
    };
    Some(ImageBlob { width, height, pixels })
}

fn decode_render_image(blob: ImageBlob) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(blob.width, blob.height, blob.pixels)?;
    Some(Arc::new(RenderImage::new([Frame::new(buffer)])))
}

fn preview_dimensions(width: u32, height: u32) -> (u32, u32) {
    if width <= MAX_PREVIEW_EDGE && height <= MAX_PREVIEW_EDGE {
        return (width, height);
    }
    let scale = MAX_PREVIEW_EDGE as f64 / width.max(height) as f64;
    (
        ((width as f64 * scale).round() as u32).clamp(1, MAX_PREVIEW_EDGE),
        ((height as f64 * scale).round() as u32).clamp(1, MAX_PREVIEW_EDGE),
    )
}

fn encode_snapshot(snapshot: &Snapshot) -> Result<Vec<u8>, ()> {
    let record = serde_json::to_vec(&snapshot.record).map_err(|_| ())?;
    if record.len() > MAX_RECORD_BYTES {
        return Err(());
    }
    let logo = snapshot.logo.as_ref().map_or(&[][..], |item| item.pixels.as_slice());
    let total = PREFIX_BYTES + HASH_BYTES + 4 + record.len() + 12
        + snapshot.background.pixels.len() + 1 + if logo.is_empty() { 0 } else { 12 + logo.len() };
    if total as u64 > MAX_FILE_BYTES {
        return Err(());
    }
    let mut bytes = Vec::with_capacity(total);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&VERSION.to_le_bytes());
    bytes.extend_from_slice(&[0; HASH_BYTES]);
    put_u32(&mut bytes, record.len() as u32);
    bytes.extend_from_slice(&record);
    put_image(&mut bytes, &snapshot.background);
    match snapshot.logo.as_ref() {
        Some(logo) => {
            bytes.push(1);
            put_image(&mut bytes, logo);
        }
        None => bytes.push(0),
    }
    let digest = Sha256::digest(&bytes[PREFIX_BYTES + HASH_BYTES..]);
    bytes[PREFIX_BYTES..PREFIX_BYTES + HASH_BYTES].copy_from_slice(&digest);
    Ok(bytes)
}

fn read_snapshot(path: &Path) -> Option<Snapshot> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file()
        || metadata.len() < (PREFIX_BYTES + HASH_BYTES) as u64
        || metadata.len() > MAX_FILE_BYTES
    {
        return None;
    }
    let bytes = read_bounded(path, MAX_FILE_BYTES).ok()?;
    if bytes.get(..MAGIC.len()) != Some(MAGIC)
        || bytes.get(MAGIC.len()..PREFIX_BYTES) != Some(&VERSION.to_le_bytes())
    {
        return None;
    }
    let stored = bytes.get(PREFIX_BYTES..PREFIX_BYTES + HASH_BYTES)?;
    if stored != Sha256::digest(&bytes[PREFIX_BYTES + HASH_BYTES..]).as_slice() {
        return None;
    }
    let mut cursor = Cursor { bytes: &bytes, position: PREFIX_BYTES + HASH_BYTES };
    let record_len = cursor.u32()? as usize;
    if record_len == 0 || record_len > MAX_RECORD_BYTES {
        return None;
    }
    let record: Record = serde_json::from_slice(cursor.take(record_len)?).ok()?;
    let background = cursor.image(MAX_BACKGROUND_BYTES)?;
    let logo = match cursor.u8()? {
        0 => None,
        1 => Some(cursor.image(MAX_LOGO_BYTES)?),
        _ => return None,
    };
    (cursor.position == bytes.len()).then_some(Snapshot { record, background, logo })
}

fn read_bounded(path: &Path, max_bytes: u64) -> io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "file exceeds limit"));
    }
    Ok(bytes)
}

fn put_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn put_image(bytes: &mut Vec<u8>, image: &ImageBlob) {
    put_u32(bytes, image.width);
    put_u32(bytes, image.height);
    put_u32(bytes, image.pixels.len() as u32);
    bytes.extend_from_slice(&image.pixels);
}

struct Cursor<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.position.checked_add(len)?;
        let slice = self.bytes.get(self.position..end)?;
        self.position = end;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn u32(&mut self) -> Option<u32> {
        let bytes: [u8; 4] = self.take(4)?.try_into().ok()?;
        Some(u32::from_le_bytes(bytes))
    }

    fn image(&mut self, max_bytes: usize) -> Option<ImageBlob> {
        let width = self.u32()?;
        let height = self.u32()?;
        let len = self.u32()? as usize;
        if len == 0
            || len > max_bytes
            || len as u64 != (u64::from(width) * u64::from(height)).saturating_mul(4)
            || width == 0 || height == 0
            || width > MAX_PREVIEW_EDGE
            || height > MAX_PREVIEW_EDGE
        {
            return None;
        }
        Some(ImageBlob { width, height, pixels: self.take(len)?.to_vec() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(root: &Path) -> Option<(GameInstallation, Arc<RenderImage>, Option<Arc<RenderImage>>, Option<PathBuf>)> {
        let (record, background, logo) = super::read(root)?;
        Some((record.game, background, logo, record.custom_background))
    }
    use crate::contracts::{Capabilities, SupportLevel};
    use image::{ImageEncoder as _, ExtendedColorType, codecs::png::PngEncoder};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);

    fn save(root: &Path, game: &GameInstallation, background: &Path, logo: Option<&Path>, custom: Option<&Path>) {
        let load = |path: &Path| {
            let mut pixels = image::open(path).ok()?.into_rgba8();
            for pixel in pixels.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            Some(RenderImage::new([Frame::new(pixels)]))
        };
        let Some(image) = load(background) else { return; };
        save_display(root, game, &image, logo.and_then(load).as_ref(), custom, DisplayData::default());
    }

    fn test_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "pdxnext-home-preview-{name}-{}-{}",
            std::process::id(),
            NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("create test root");
        root
    }

    fn test_game(id: &str) -> GameInstallation {
        GameInstallation {
            id: id.to_string(),
            raw_game_id: id.to_string(),
            display_name: "Test Game".to_string(),
            version: "1.0".to_string(),
            raw_version: "1.0".to_string(),
            install_root: PathBuf::from(r"D:\Games\Test Game"),
            launcher_settings_path: PathBuf::from(r"D:\Games\Test Game\launcher-settings.json"),
            user_data_dir: PathBuf::from(r"C:\Users\Player\Documents\Test Game"),
            exe_path: PathBuf::from(r"D:\Games\Test Game\test.exe"),
            exe_args: vec!["-example".to_string()],
            format_version: "1.1".to_string(),
            support: SupportLevel::Full,
            capabilities: Capabilities::for_game(id, SupportLevel::Full),
            app_id: Some(12345),
            theme_file: Some(PathBuf::from(r"D:\Games\Test Game\theme.json")),
            dlc_path: PathBuf::from(r"D:\Games\Test Game\dlc"),
            mod_path: PathBuf::from(r"C:\Users\Player\Documents\Test Game\mod"),
            discovery_source: "test".to_string(),
            missing: false,
        }
    }

    fn write_png(path: &Path, width: u32, height: u32, rgba: [u8; 4]) {
        let pixels = vec![rgba; (width * height) as usize]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let mut bytes = Vec::new();
        let encoder = PngEncoder::new(&mut bytes);
        encoder
            .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
            .expect("encode test png");
        fs::write(path, bytes).expect("write test png");
    }

    #[test]
    fn restores_display_state_without_using_it_as_active_game_data() {
        use crate::ui::pages::home_page::home_news::{HomeNewsItem, NewsSlot};
        let root = test_root("display");
        let image = RenderImage::new([Frame::new(image::RgbaImage::new(2, 2))]);
        let display = DisplayData {
            playset: Some("Local".into()),
            news: vec![HomeNewsItem {
                slot: NewsSlot::Main, title: "News".into(), body: String::new(),
                image_path: None, link: None,
            }],
            key: "snapshot".into(),
        };
        save_display(&root, &test_game("ck3"), &image, None, None, display.clone());
        assert_eq!(super::read(&root).unwrap().0.display, display);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn roundtrip_restores_game_bgra_images_and_origin_paths() {
        let root = test_root("roundtrip");
        let assets = root.join("assets");
        fs::create_dir_all(&assets).unwrap();
        let background = assets.join("background.png");
        let logo = assets.join("logo.png");
        let custom = assets.join("custom-background.png");
        write_png(&background, 1200, 600, [10, 20, 30, 255]);
        write_png(&logo, 300, 200, [40, 50, 60, 128]);
        let game = test_game("ck3");

        save(&root, &game, &background, Some(&logo), Some(&custom));

        let (stored_game, stored_background, stored_logo, stored_custom) =
            read(&root).expect("restored snapshot");
        assert_eq!(stored_game, game);
        assert_eq!(stored_custom.as_deref(), Some(custom.as_path()));
        assert_eq!(stored_background.size(0).width.0, MAX_PREVIEW_EDGE as i32);
        assert_eq!(stored_background.size(0).height.0, 480);
        assert_eq!(
            &stored_background.as_bytes(0).unwrap()[..4],
            &[30, 20, 10, 255]
        );
        let stored_logo = stored_logo.expect("restored logo");
        assert_eq!((stored_logo.size(0).width.0, stored_logo.size(0).height.0), (300, 200));
        assert_eq!(
            &stored_logo.as_bytes(0).unwrap()[..4],
            &[60, 50, 40, 128]
        );
        assert_eq!(stored_background.frame_count(), 1);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn missing_logo_and_custom_path_roundtrip_without_logo() {
        let root = test_root("optional");
        let background = root.join("background.png");
        write_png(&background, 320, 180, [1, 2, 3, 255]);
        let game = test_game("stellaris");

        save(&root, &game, &background, None, None);

        let (stored_game, image, logo, custom) = read(&root).expect("restored snapshot");
        assert_eq!(stored_game, game);
        assert_eq!((image.size(0).width.0, image.size(0).height.0), (320, 180));
        assert!(logo.is_none());
        assert!(custom.is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn invalid_optional_logo_is_omitted_and_does_not_block_save() {
        let root = test_root("invalid-logo");
        let background = root.join("background.png");
        let logo = root.join("broken.png");
        write_png(&background, 64, 64, [7, 8, 9, 255]);
        fs::write(&logo, b"not an image").unwrap();
        let game = test_game("eu4");

        save(&root, &game, &background, Some(&logo), None);

        let (stored_game, _, stored_logo, _) = read(&root).expect("snapshot with omitted logo");
        assert_eq!(stored_game, game);
        assert!(stored_logo.is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_background_save_keeps_the_previous_snapshot() {
        let root = test_root("rollback");
        let old_background = root.join("old-background.png");
        let invalid_background = root.join("invalid-background.png");
        write_png(&old_background, 80, 60, [11, 22, 33, 255]);
        fs::write(&invalid_background, b"corrupt").unwrap();
        let old_game = test_game("ck3");
        save(&root, &old_game, &old_background, None, None);
        let before = fs::read(root.join(FILE_NAME)).unwrap();

        save(&root, &test_game("eu4"), &invalid_background, None, None);

        assert_eq!(fs::read(root.join(FILE_NAME)).unwrap(), before);
        let (stored_game, image, _, _) = read(&root).expect("old snapshot remains valid");
        assert_eq!(stored_game, old_game);
        assert_eq!(image.size(0).width.0, 80);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn oversized_or_malformed_files_are_rejected() {
        let root = test_root("bounds");
        let background = root.join("background.png");
        write_png(&background, 40, 30, [4, 5, 6, 255]);
        save(&root, &test_game("hoi4"), &background, None, None);
        let valid = fs::read(root.join(FILE_NAME)).unwrap();

        fs::write(root.join(FILE_NAME), &valid[..valid.len() - 1]).unwrap();
        assert!(read(&root).is_none());

        let mut corrupted = valid.clone();
        *corrupted.last_mut().unwrap() ^= 1;
        fs::write(root.join(FILE_NAME), corrupted).unwrap();
        assert!(read(&root).is_none());

        fs::write(root.join(FILE_NAME), vec![0u8; MAX_FILE_BYTES as usize + 1]).unwrap();
        assert!(read(&root).is_none());

        assert!(read(&root.join("missing")).is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn oversized_record_is_not_written() {
        let root = test_root("record-bound");
        let background = root.join("background.png");
        write_png(&background, 32, 32, [9, 9, 9, 255]);
        let mut game = test_game("vic3");
        game.display_name = "x".repeat(MAX_RECORD_BYTES + 1);

        save(&root, &game, &background, None, None);

        assert!(!root.join(FILE_NAME).exists());
        assert!(read(&root).is_none());
        let _ = fs::remove_dir_all(root);
    }
}
