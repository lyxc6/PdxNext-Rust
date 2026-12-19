//! Cached frosted-glass backdrop for the floating Home sidebar.
//!
//! GPUI 0.11 has no native backdrop blur, so the shell takes the approved
//! fallback: crop the same artwork region that sits under the sidebar, blur it
//! once on the background executor, cache the PNG next to the theme cache and
//! paint that file. The sidebar width animates by clipping this fixed image,
//! which means no decode and no blur per frame.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use image::{imageops, GenericImageView, ImageFormat};

/// Identity of one cached glass crop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlassKey {
    /// Source artwork.
    pub source: PathBuf,
    /// Source modification time, so a replaced theme invalidates the cache.
    pub modified: Option<SystemTime>,
    /// Crop in source pixels: x, y, width, height.
    pub crop: (u32, u32, u32, u32),
    /// The artwork is bright, so the frost should be light and carry dark ink.
    pub light: bool,
}

impl GlassKey {
    /// Stable cache key.
    pub fn hash(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        // Bump whenever `blur_crop` changes its output, so an old cached PNG
        // can never resurrect the previous tint or a hard edge.
        const GLASS_CACHE_VERSION: u32 = 2;
        GLASS_CACHE_VERSION.hash(&mut hasher);
        self.source.hash(&mut hasher);
        self.modified.hash(&mut hasher);
        self.crop.hash(&mut hasher);
        self.light.hash(&mut hasher);
        hasher.finish()
    }

    /// Cached file for this key under `<data root>/theme-cache/glass`.
    pub fn path(&self, data_root: &Path) -> PathBuf {
        data_root
            .join("theme-cache")
            .join("glass")
            .join(format!("{:016x}.png", self.hash()))
    }
}

/// Blur the crop and write it to `output` as a PNG.
///
/// The crop is downscaled before blurring, which keeps the work small and the
/// result smooth at the 200 DIP sidebar width. Runs on the background
/// executor; it never touches GPU state.
pub fn blur_crop(key: &GlassKey, output: &Path) -> Result<(), String> {
    let source = image::open(&key.source)
        .map_err(|error| format!("open {}: {error}", key.source.display()))?;
    let (width, height) = source.dimensions();
    if width == 0 || height == 0 {
        return Err("empty artwork".to_string());
    }
    let x = key.crop.0.min(width - 1);
    let y = key.crop.1.min(height - 1);
    let crop_width = key.crop.2.clamp(1, width - x);
    let crop_height = key.crop.3.clamp(1, height - y);
    let crop = source.crop_imm(x, y, crop_width, crop_height);

    // Keep roughly 1.6 physical pixels per DIP at the 200 DIP width.
    let target_width = 320u32;
    let target_height = ((crop_height as f32 / crop_width as f32) * target_width as f32)
        .round()
        .max(1.0) as u32;
    let small = crop.resize_exact(target_width, target_height, imageops::FilterType::Triangle);
    let mut blurred = imageops::blur(&small, 7.0);

    // Turn the blurred artwork into frosted glass and bake the edge fades
    // into the alpha channel, so the sidebar never draws a flat grey plate or
    // a hard seam against the artwork or the title row:
    // - the right edge eases out over the last third with a smoothstep, so
    //   the glass melts into the sharp artwork at every sidebar width,
    // - the top fades in over the first 64 px so the title row has no
    //   horizontal cut.
    let width = blurred.width().max(1) as f32;
    const TOP_FADE_PX: f32 = 64.0;
    for (x, y, pixel) in blurred.enumerate_pixels_mut() {
        let [r, g, b, a] = pixel.0;
        let luma = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
        let right = (x as f32 / width).clamp(0.0, 1.0);
        let right_alpha = if right <= 0.66 {
            1.0
        } else {
            let t = ((right - 0.66) / 0.34).clamp(0.0, 1.0);
            1.0 - t * t * (3.0 - 2.0 * t)
        };
        let top_alpha = (y as f32 / TOP_FADE_PX).clamp(0.0, 1.0);
        let (r, g, b, alpha) = if key.light {
            // Bright artwork: a milky frost that keeps the art's hue but
            // lifts it toward white, so the dark `ON_LIGHT` ink stays legible
            // without a grey plate.
            let lift = |channel: u8| {
                let value = channel as f32;
                let desaturated = value + (luma - value) * 0.5;
                desaturated + (246.0 - desaturated) * 0.62
            };
            (
                lift(r),
                lift(g),
                lift(b),
                (a as f32 / 255.0) * right_alpha * top_alpha * 0.80,
            )
        } else {
            let darken = |channel: u8| {
                let value = channel as f32;
                (value + (luma - value) * 0.7) * 0.42
            };
            (
                darken(r),
                darken(g),
                darken(b),
                (a as f32 / 255.0) * right_alpha * top_alpha,
            )
        };
        pixel.0 = [
            r.round().clamp(0.0, 255.0) as u8,
            g.round().clamp(0.0, 255.0) as u8,
            b.round().clamp(0.0, 255.0) as u8,
            (alpha * 255.0).round() as u8,
        ];
    }

    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    blurred
        .save_with_format(output, ImageFormat::Png)
        .map_err(|error| format!("write {}: {error}", output.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_changes_with_crop_and_source_time() {
        let base = GlassKey {
            source: PathBuf::from("a.png"),
            modified: None,
            crop: (0, 0, 10, 10),
            light: false,
        };
        let moved = GlassKey {
            crop: (0, 0, 11, 10),
            ..base.clone()
        };
        assert_ne!(base.hash(), moved.hash());
    }

    #[test]
    fn blur_crop_bakes_dark_glass_and_edge_fades() {
        let dir = std::env::temp_dir().join("pdxnext-glass-test");
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("source.png");
        let output_path = dir.join("output.png");
        let source = image::RgbaImage::from_pixel(64, 64, image::Rgba([220, 180, 120, 255]));
        source.save(&source_path).unwrap();
        let key = GlassKey {
            source: source_path,
            modified: None,
            crop: (0, 0, 64, 64),
            light: false,
        };
        blur_crop(&key, &output_path).unwrap();
        let output = image::open(&output_path).unwrap().to_rgba8();
        let width = output.width();
        let height = output.height();
        let left = output.get_pixel(4, height / 2);
        let right = output.get_pixel(width - 2, height / 2);
        let top = output.get_pixel(4, 0);
        // Low-saturation dark glass: the warm source collapses toward grey
        // and loses most of its luminance.
        let [r, g, b, a] = left.0;
        assert!(a > 200, "left edge stays opaque, got {a}");
        let max = r.max(g).max(b);
        assert!(max < 120, "glass is dark, got {max}");
        assert!(
            (r as i32 - b as i32).abs() < 20,
            "warm source is desaturated, got {r}/{g}/{b}"
        );
        // Right edge fades out and the top ramps in.
        assert!(right.0[3] < 40, "right edge fades, got {}", right.0[3]);
        assert!(top.0[3] < 40, "top edge fades, got {}", top.0[3]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
