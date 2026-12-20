//! Home page theme resolution.
//!
//! Every supported game ships an official `theme-settings.json` next to its
//! launcher assets. That file is the single source of truth for the Home
//! page: background art, wordmark, button artwork, button text colour and
//! the button font. We parse it instead of hard-coding per-game palettes so
//! each game keeps its own identity (no shared orange button).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use flate2::read::ZlibDecoder;
use image::GenericImageView as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::contracts::{GameInstallation, SupportLevel};
use crate::store::Store;

use super::shared::Lang;

/// Theme facts resolved for the active game.
#[derive(Clone, Debug, Default)]
pub(crate) struct HomeTheme {
    /// Official launcher background art (full-bleed backdrop).
    pub background: Option<PathBuf>,
    /// Official wordmark.
    pub logo: Option<PathBuf>,
    /// Official button artwork, when the game ships one.
    pub button_art: Option<PathBuf>,
    /// Intrinsic button artwork dimensions, cached with the theme.
    pub button_art_size: Option<(u32, u32)>,
    /// Button label colour (RGBA).
    pub button_text: u32,
    /// Button label colour while hovered.
    pub button_text_hover: u32,
    /// Accent colour used for focus rings and selection marks.
    pub accent: u32,
    /// Button font family declared by the theme, when it is a usable family.
    pub button_font: Option<String>,
    /// Where the interesting subject sits in the background art.
    pub crop: HomeCrop,
    /// True when the background is bright enough to need light scrims.
    pub light_backdrop: bool,
    /// Dimension used to scale the background art under a cover crop.
    pub image_size: Option<(u32, u32)>,
    /// Intrinsic wordmark dimensions, resolved once with the cached theme so
    /// redraws never reopen the logo file.
    pub logo_size: Option<(u32, u32)>,
    /// Visible part of the wordmark inside its image, normalised to 0..=1.
    /// Official launcher logos often carry large transparent margins; this
    /// lets the Home page centre the pixels that are actually visible.
    pub logo_bounds: HomeLogoBounds,
}

/// A normalised rectangle inside the source wordmark image.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HomeLogoBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Default for HomeLogoBounds {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        }
    }
}

/// Anchor used to crop the background art around its visible subject.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct HomeCrop {
    /// Horizontal anchor in 0..=1 (0 = left edge, 0.5 = centre, 1 = right).
    pub x: f32,
    /// Vertical anchor in 0..=1 (0 = top edge, 0.5 = centre, 1 = bottom).
    pub y: f32,
}

impl HomeCrop {
    pub(crate) fn new(x: f32, y: f32) -> Self {
        Self {
            x: x.clamp(0.0, 1.0),
            y: y.clamp(0.0, 1.0),
        }
    }
}

/// Locate the official theme file of a game.
///
/// `launcher-settings.json` may point at a theme file directly; otherwise the
/// known launcher asset directories are searched, in the order of the old
/// product.
fn find_theme_file(game: &GameInstallation) -> Option<PathBuf> {
    if !game.launcher_settings_path.as_os_str().is_empty() {
        if let Ok(raw) = std::fs::read_to_string(&game.launcher_settings_path) {
            if let Some(value) = json_path_string(&raw, "themeFile") {
                let candidate = PathBuf::from(value.trim());
                let candidate = if candidate.is_absolute() {
                    candidate
                } else {
                    game.install_root.join(candidate)
                };
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    for dir in theme_dirs(game) {
        let candidate = dir.join("theme-settings.json");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Resolve a theme resource path relative to the theme file's directory.
fn resolve_theme_path(dir: &Path, value: &str) -> PathBuf {
    let path = PathBuf::from(value.trim());
    if path.is_absolute() {
        path
    } else {
        dir.join(path)
    }
}

/// Steam library art from the local Steam cache.
///
/// `library_hero` is the wide library image, `header` the small capsule; the
/// capsule is the last fallback before the plain background colour.
fn steam_library_art(game: &GameInstallation, kind: &str) -> Option<PathBuf> {
    let app_id = crate::steam::app_id_for_game(game)?;
    let steam_root = crate::steam::find_steam_root()?;
    let candidate = steam_root
        .join("appcache/librarycache")
        .join(format!("{app_id}{kind}.jpg"));
    candidate.is_file().then_some(candidate)
}

/// Read a nested string value from a JSON document.
///
/// The official theme files are nested (`background.backgroundImage`,
/// `logo.imagePath`, `button.backgroundImage`), so the keys are walked
/// instead of guessing with a flat split.
fn json_path_string(source: &str, path: &str) -> Option<String> {
    let mut current = source;
    let mut parts = path.split('.').peekable();
    while let Some(key) = parts.next() {
        let value = json_member(current, key)?;
        if parts.peek().is_none() {
            return json_string_value(value);
        }
        current = json_object_body(value)?;
    }
    None
}

/// The body of a JSON object, without the braces.
fn json_object_body(value: &str) -> Option<&str> {
    let value = value.trim_start();
    let value = value.strip_prefix('{')?;
    let end = value.rfind('}')?;
    Some(&value[..end])
}

/// Find a member of a JSON object body and return its raw value.
fn json_member<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    let bytes = body.as_bytes();
    let mut index = 0usize;
    let mut depth = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'{' | b'[' => {
                depth += 1;
                index += 1;
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            b'"' => {
                let start = index;
                index += 1;
                while index < bytes.len() {
                    if bytes[index] == b'\\' {
                        index += 2;
                        continue;
                    }
                    if bytes[index] == b'"' {
                        index += 1;
                        break;
                    }
                    index += 1;
                }
                if depth == 0 && &body[start + 1..index - 1] == key {
                    let after = body[index..].trim_start();
                    let after = after.strip_prefix(':')?;
                    return Some(after.trim_start());
                }
            }
            _ => index += 1,
        }
    }
    None
}

/// Read a JSON string value.
fn json_string_value(value: &str) -> Option<String> {
    let value = value.trim_start();
    if !value.starts_with('"') {
        return None;
    }
    let body = &value[1..];
    let mut out = String::new();
    let mut escaped = false;
    for ch in body.chars() {
        if escaped {
            out.push(match ch {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                other => other,
            });
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            return Some(out);
        }
        out.push(ch);
    }
    None
}

/// Candidate directories that may hold `theme-settings.json` for a game.
fn theme_dirs(game: &GameInstallation) -> Vec<PathBuf> {
    let root = game.install_root.clone();
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut push = |relative: &str, dirs: &mut Vec<PathBuf>| {
        let path = root.join(relative);
        if path.is_dir() && !dirs.contains(&path) {
            dirs.push(path);
        }
    };
    match game.id.as_str() {
        "victoria3" | "ck3" => push("launcher/assets", &mut dirs),
        "hoi4" | "stellaris" => push("assets", &mut dirs),
        "cities_skylines" => push("LauncherAssets", &mut dirs),
        "cities_skylines_2" => push("Launcher/launcher-assets", &mut dirs),
        _ => {
            push("launcher/assets", &mut dirs);
            push("assets", &mut dirs);
            push("LauncherAssets", &mut dirs);
            push("Launcher/launcher-assets", &mut dirs);
        }
    }
    dirs
}

/// Very small JSON reader: enough for the flat `theme-settings.json` shape
/// without pulling in a parser dependency.
fn json_string(source: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let start = source.find(&needle)? + needle.len();
    let rest = &source[start..];
    let colon = rest.find(':')? + 1;
    let rest = rest[colon..].trim_start();
    if !rest.starts_with('"') {
        return None;
    }
    let body = &rest[1..];
    let mut out = String::new();
    let mut escaped = false;
    for ch in body.chars() {
        if escaped {
            out.push(match ch {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                other => other,
            });
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' => return Some(out),
            other => out.push(other),
        }
    }
    None
}

/// Parse `#rgb`, `#rrggbb`, `#rrggbbaa` into packed RGBA.
fn parse_hex_color(value: &str) -> Option<u32> {
    let hex = value.trim().trim_start_matches('#');
    let digits: Vec<u32> = hex.chars().filter_map(|c| c.to_digit(16)).collect();
    let (r, g, b, a) = match digits.len() {
        3 => (digits[0] * 17, digits[1] * 17, digits[2] * 17, 255),
        6 => (
            digits[0] * 16 + digits[1],
            digits[2] * 16 + digits[3],
            digits[4] * 16 + digits[5],
            255,
        ),
        8 => (
            digits[0] * 16 + digits[1],
            digits[2] * 16 + digits[3],
            digits[4] * 16 + digits[5],
            digits[6] * 16 + digits[7],
        ),
        _ => return None,
    };
    Some((r << 24) | (g << 16) | (b << 8) | a)
}

/// Parse `hsla(h, s%, l%, a)` into packed RGBA.
fn parse_hsla_color(value: &str) -> Option<u32> {
    let trimmed = value.trim();
    let inner = trimmed
        .strip_prefix("hsla(")
        .or_else(|| trimmed.strip_prefix("hsl("))?
        .trim_end_matches(')');
    let mut parts = inner.split(',').map(|part| part.trim());
    let hue: f32 = parts.next()?.parse().ok()?;
    let saturation: f32 = parts.next()?.trim_end_matches('%').parse::<f32>().ok()? / 100.0;
    let lightness: f32 = parts.next()?.trim_end_matches('%').parse::<f32>().ok()? / 100.0;
    let alpha: f32 = match parts.next() {
        Some(raw) => raw.trim_end_matches('%').parse::<f32>().ok().unwrap_or(1.0),
        None => 1.0,
    };
    let alpha = alpha.clamp(0.0, 1.0);
    let h = (hue % 360.0) / 360.0;
    let s = saturation.clamp(0.0, 1.0);
    let l = lightness.clamp(0.0, 1.0);
    let (r, g, b) = if s == 0.0 {
        (l, l, l)
    } else {
        let q = if l < 0.5 {
            l * (1.0 + s)
        } else {
            l + s - l * s
        };
        let p = 2.0 * l - q;
        let hue_to_rgb = |mut t: f32| {
            if t < 0.0 {
                t += 1.0;
            }
            if t > 1.0 {
                t -= 1.0;
            }
            if t < 1.0 / 6.0 {
                p + (q - p) * 6.0 * t
            } else if t < 1.0 / 2.0 {
                q
            } else if t < 2.0 / 3.0 {
                p + (q - p) * (2.0 / 3.0 - t) * 6.0
            } else {
                p
            }
        };
        (
            hue_to_rgb(h + 1.0 / 3.0),
            hue_to_rgb(h),
            hue_to_rgb(h - 1.0 / 3.0),
        )
    };
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
    Some((channel(r) << 24) | (channel(g) << 16) | (channel(b) << 8) | channel(alpha))
}

/// Read the intrinsic pixel size of common launcher images without an image
/// crate. PNG stores it in IHDR and JPEG in the first SOF marker.
fn image_dimensions(path: &Path) -> Option<(u32, u32)> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() >= 24 && bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
        let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
        return (width > 0 && height > 0).then_some((width, height));
    }
    if bytes.len() < 4 || bytes[0] != 0xff || bytes[1] != 0xd8 {
        return None;
    }
    let mut index = 2usize;
    while index + 9 < bytes.len() {
        if bytes[index] != 0xff {
            index += 1;
            continue;
        }
        while index < bytes.len() && bytes[index] == 0xff {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let marker = bytes[index];
        index += 1;
        if marker == 0xd8 || marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        if index + 2 > bytes.len() {
            break;
        }
        let segment_len = u16::from_be_bytes(bytes[index..index + 2].try_into().ok()?) as usize;
        if segment_len < 2 || index + segment_len > bytes.len() {
            break;
        }
        let is_sof = matches!(
            marker,
            0xc0 | 0xc1
                | 0xc2
                | 0xc3
                | 0xc5
                | 0xc6
                | 0xc7
                | 0xc9
                | 0xca
                | 0xcb
                | 0xcd
                | 0xce
                | 0xcf
        );
        if is_sof && segment_len >= 7 {
            let height = u16::from_be_bytes(bytes[index + 3..index + 5].try_into().ok()?) as u32;
            let width = u16::from_be_bytes(bytes[index + 5..index + 7].try_into().ok()?) as u32;
            return (width > 0 && height > 0).then_some((width, height));
        }
        index += segment_len;
    }
    None
}

/// Resolve a wordmark's intrinsic size and its visible alpha rectangle.
///
/// This runs only while `home_theme` builds its per-game cache, never from
/// `render`. PNGs are decoded just far enough to find the first and last
/// pixels whose alpha is above a small threshold. Formats without an alpha
/// channel keep the whole image as their visible rectangle.
fn logo_metrics(path: &Path) -> Option<((u32, u32), HomeLogoBounds)> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        if let Some(metrics) = png_logo_metrics(&bytes) {
            return Some(metrics);
        }
        return image_dimensions(path).map(|size| (size, HomeLogoBounds::default()));
    }
    if bytes
        .iter()
        .copied()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| byte == b'<')
    {
        if let Some(size) = svg_dimensions(&bytes) {
            return Some((size, HomeLogoBounds::default()));
        }
    }
    image_dimensions(path).map(|size| (size, HomeLogoBounds::default()))
}

/// A tiny PNG alpha-bounds reader for wordmarks. It handles the 8-bit,
/// non-interlaced PNG encodings used by the official launchers, including
/// palette transparency. Anything else falls back to the full image.
fn png_logo_metrics(bytes: &[u8]) -> Option<((u32, u32), HomeLogoBounds)> {
    let mut position = 8usize;
    let mut header: Option<(u32, u32, u8, u8, u8)> = None;
    let mut palette: Vec<u8> = Vec::new();
    let mut transparency: Vec<u8> = Vec::new();
    let mut compressed: Vec<u8> = Vec::new();
    while position + 12 <= bytes.len() {
        let length = u32::from_be_bytes(bytes[position..position + 4].try_into().ok()?) as usize;
        if position + 12 + length > bytes.len() {
            break;
        }
        let kind = &bytes[position + 4..position + 8];
        let data = &bytes[position + 8..position + 8 + length];
        match kind {
            [b'I', b'H', b'D', b'R'] if data.len() >= 13 => {
                let width = u32::from_be_bytes(data[0..4].try_into().ok()?);
                let height = u32::from_be_bytes(data[4..8].try_into().ok()?);
                header = Some((width, height, data[8], data[9], data[12]));
            }
            [b'P', b'L', b'T', b'E'] => palette = data.to_vec(),
            [b't', b'R', b'N', b'S'] => transparency = data.to_vec(),
            [b'I', b'D', b'A', b'T'] => compressed.extend_from_slice(data),
            [b'I', b'E', b'N', b'D'] => break,
            _ => {}
        }
        position += 12 + length;
    }

    let (width, height, bit_depth, color_type, interlace) = header?;
    let full = HomeLogoBounds::default();
    if width == 0 || height == 0 {
        return None;
    }
    let fallback = Some(((width, height), full));
    if bit_depth != 8 || interlace != 0 {
        return fallback;
    }
    let channels = match color_type {
        0 => 1usize,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => return fallback,
    };
    let has_alpha = match color_type {
        4 | 6 => true,
        3 => !transparency.is_empty() && !palette.is_empty(),
        _ => false,
    };
    if !has_alpha {
        return fallback;
    }

    let mut decoder = ZlibDecoder::new(compressed.as_slice());
    let mut decoded = Vec::new();
    if decoder.read_to_end(&mut decoded).is_err() {
        return fallback;
    }
    let stride = match (width as usize).checked_mul(channels) {
        Some(stride) => stride,
        None => return fallback,
    };
    let expected = match (stride + 1).checked_mul(height as usize) {
        Some(length) => length,
        None => return fallback,
    };
    if decoded.len() < expected {
        return fallback;
    }

    let mut previous = vec![0u8; stride];
    let mut current = vec![0u8; stride];
    let mut min_x = width;
    let mut min_y = height;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut found = false;
    for y in 0..height as usize {
        let start = y * (stride + 1);
        let filter = decoded[start];
        png_unfilter_row(
            filter,
            &decoded[start + 1..start + 1 + stride],
            &previous,
            &mut current,
            channels,
        );
        for x in 0..width as usize {
            let alpha = match color_type {
                4 => current[x * 2 + 1],
                6 => current[x * 4 + 3],
                3 => transparency
                    .get(current[x] as usize)
                    .copied()
                    .unwrap_or(255),
                _ => 255,
            };
            if alpha > 8 {
                min_x = min_x.min(x as u32);
                min_y = min_y.min(y as u32);
                max_x = max_x.max(x as u32);
                max_y = max_y.max(y as u32);
                found = true;
            }
        }
        previous.copy_from_slice(&current);
    }
    if !found {
        return fallback;
    }

    let image_width = width as f32;
    let image_height = height as f32;
    Some((
        (width, height),
        HomeLogoBounds {
            x: min_x as f32 / image_width,
            y: min_y as f32 / image_height,
            width: (max_x + 1 - min_x) as f32 / image_width,
            height: (max_y + 1 - min_y) as f32 / image_height,
        },
    ))
}

fn png_unfilter_row(
    filter: u8,
    scanline: &[u8],
    previous: &[u8],
    output: &mut [u8],
    bytes_per_pixel: usize,
) {
    match filter {
        0 => output.copy_from_slice(scanline),
        1 => {
            for index in 0..scanline.len() {
                let left = if index >= bytes_per_pixel {
                    output[index - bytes_per_pixel]
                } else {
                    0
                };
                output[index] = scanline[index].wrapping_add(left);
            }
        }
        2 => {
            for index in 0..scanline.len() {
                output[index] = scanline[index].wrapping_add(previous[index]);
            }
        }
        3 => {
            for index in 0..scanline.len() {
                let left = if index >= bytes_per_pixel {
                    output[index - bytes_per_pixel] as u16
                } else {
                    0
                };
                let up = previous[index] as u16;
                output[index] = scanline[index].wrapping_add(((left + up) / 2) as u8);
            }
        }
        4 => {
            for index in 0..scanline.len() {
                let left = if index >= bytes_per_pixel {
                    output[index - bytes_per_pixel] as i32
                } else {
                    0
                };
                let up = previous[index] as i32;
                let upper_left = if index >= bytes_per_pixel {
                    previous[index - bytes_per_pixel] as i32
                } else {
                    0
                };
                let predictor = paeth_predictor(left, up, upper_left);
                output[index] = scanline[index].wrapping_add(predictor as u8);
            }
        }
        _ => output.copy_from_slice(scanline),
    }
}

fn paeth_predictor(left: i32, up: i32, upper_left: i32) -> i32 {
    let estimate = left + up - upper_left;
    let left_distance = (estimate - left).abs();
    let up_distance = (estimate - up).abs();
    let diagonal_distance = (estimate - upper_left).abs();
    if left_distance <= up_distance && left_distance <= diagonal_distance {
        left
    } else if up_distance <= diagonal_distance {
        up
    } else {
        upper_left
    }
}

fn svg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let text = std::str::from_utf8(bytes).ok()?;
    if !text.contains("<svg") {
        return None;
    }
    if let Some(view_box) = xml_attribute(text, "viewBox") {
        let parts: Vec<f32> = view_box
            .split(|character: char| character.is_whitespace() || character == ',')
            .filter(|part| !part.is_empty())
            .filter_map(|part| part.parse::<f32>().ok())
            .collect();
        if parts.len() == 4 && parts[2] > 0.0 && parts[3] > 0.0 {
            return Some((parts[2].round() as u32, parts[3].round() as u32));
        }
    }
    let width = xml_attribute(text, "width")
        .and_then(parse_svg_number)
        .filter(|value| *value > 0.0)?;
    let height = xml_attribute(text, "height")
        .and_then(parse_svg_number)
        .filter(|value| *value > 0.0)?;
    Some((width.round() as u32, height.round() as u32))
}

fn xml_attribute<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let start = text.find(name)?;
    let after_name = &text[start + name.len()..];
    let equals = after_name.find('=')?;
    let rest = after_name[equals + 1..].trim_start();
    let quote = rest.chars().next()?;
    if quote == '"' || quote == '\'' {
        let body = &rest[1..];
        let end = body.find(quote)?;
        Some(&body[..end])
    } else {
        rest.split_whitespace().next()
    }
}

fn parse_svg_number(value: &str) -> Option<f32> {
    let trimmed = value.trim();
    let numeric: String = trimmed
        .chars()
        .take_while(|character| {
            character.is_ascii_digit()
                || matches!(character, '.' | '-' | '+')
        })
        .collect();
    numeric.parse().ok()
}

/// Parse a CSS-ish colour string used by the official theme files.
pub(crate) fn parse_theme_color(value: &str) -> Option<u32> {
    let trimmed = value.trim();
    if trimmed.starts_with('#') {
        parse_hex_color(trimmed)
    } else if trimmed.starts_with("hsla") || trimmed.starts_with("hsl") {
        parse_hsla_color(trimmed)
    } else if trimmed.starts_with("rgb") {
        let inner = trimmed
            .trim_start_matches("rgba(")
            .trim_start_matches("rgb(")
            .trim_end_matches(')');
        let mut parts = inner.split(',').map(|part| part.trim());
        let r: u32 = parts.next()?.parse().ok()?;
        let g: u32 = parts.next()?.parse().ok()?;
        let b: u32 = parts.next()?.parse().ok()?;
        let a: u32 = match parts.next() {
            Some(raw) => (raw.trim_end_matches('%').parse::<f32>().ok().unwrap_or(1.0) * 255.0)
                .round() as u32,
            None => 255,
        };
        Some((r.min(255) << 24) | (g.min(255) << 16) | (b.min(255) << 8) | a.min(255))
    } else {
        None
    }
}

/// Where each game's art puts its subject, so cropping keeps it visible.
fn crop_for(game_id: &str) -> HomeCrop {
    match game_id {
        // Victoria 3: the ship and crowd sit low-centre.
        "victoria3" => HomeCrop::new(0.5, 0.56),
        // Cities: Skylines: the skyline sits centre, cranes reach up.
        "cities_skylines" => HomeCrop::new(0.5, 0.5),
        // CK3: the king is on the right, the red curtain on the left.
        "ck3" => HomeCrop::new(0.62, 0.45),
        // HOI4: the beach landing is centre-low.
        "hoi4" => HomeCrop::new(0.5, 0.58),
        // Stellaris: the cloaked figure stands left of centre.
        "stellaris" => HomeCrop::new(0.38, 0.5),
        // Cities: Skylines II: the skyline is wide and centred.
        "cities_skylines_2" => HomeCrop::new(0.5, 0.62),
        _ => HomeCrop::new(0.5, 0.5),
    }
}

/// Games whose official artwork is bright enough that light scrims read
/// better than the usual dark treatment.
fn prefers_light_backdrop(game_id: &str) -> bool {
    matches!(game_id, "victoria3" | "cities_skylines_2")
}

/// Whether the artwork behind the Home sidebar is bright enough for the
/// milky frost and dark chrome ink.
///
/// The per-game list above is only a fallback: artwork changes with DLC,
/// custom themes and mods, so the decision samples the actual left strip
/// (the part under the sidebar). Decoding runs once per theme on the
/// background executor and the answer is cached with the theme.
fn artwork_prefers_light(path: &Path) -> Option<bool> {
    let image = image::open(path).ok()?;
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let strip_width = ((width as f32) * 0.22).round().max(1.0) as u32;
    // The navigation occupies the upper part of the rail; the bottom often
    // holds dark foreground subjects (trains, trees) that would flip an
    // otherwise bright painting to dark glass.
    let strip_height = ((height as f32) * 0.6).round().max(1.0) as u32;
    let strip = image
        .crop_imm(0, 0, strip_width.min(width), strip_height.min(height))
        .resize_exact(16, 16, image::imageops::FilterType::Triangle)
        .to_rgba8();
    let mut total = 0.0_f32;
    let mut count = 0.0_f32;
    for pixel in strip.pixels() {
        let [r, g, b, a] = pixel.0;
        if a == 0 {
            continue;
        }
        total += 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
        count += 1.0;
    }
    if count == 0.0 {
        return None;
    }
    // Perceptual midpoint: above this, dark ink reads better than white.
    // Bright skies sit around 110–180, moody key art around 25–60.
    Some(total / count > 90.0)
}

/// How long a failed or cancelled resolution waits before another attempt.
const THEME_RETRY_BACKOFF: Duration = Duration::from_secs(30);

fn theme_cache() -> &'static Mutex<HashMap<String, HomeTheme>> {
    static CACHE: OnceLock<Mutex<HashMap<String, HomeTheme>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn active_theme_key() -> &'static Mutex<Option<String>> {
    static ACTIVE: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    ACTIVE.get_or_init(|| Mutex::new(None))
}

fn theme_generation() -> &'static AtomicU64 {
    static GENERATION: AtomicU64 = AtomicU64::new(0);
    &GENERATION
}

fn themes_in_flight() -> &'static Mutex<HashSet<String>> {
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()))
}

fn theme_retry_after() -> &'static Mutex<HashMap<String, Instant>> {
    static RETRY: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    RETRY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Identity of the game build for theme caching. A patch changes the reported
/// version, so it bypasses both the in-memory theme hit and the online TTL.
fn theme_identity_for(version: &str, raw_version: &str) -> String {
    let version = version.trim();
    let raw = raw_version.trim();
    match (version.is_empty(), raw.is_empty()) {
        (true, true) => "unknown".to_string(),
        (false, true) => version.to_string(),
        (true, false) => raw.to_string(),
        (false, false) if version == raw => version.to_string(),
        (false, false) => format!("{version}|{raw}"),
    }
}

fn game_theme_identity(game: &GameInstallation) -> String {
    theme_identity_for(&game.version, &game.raw_version)
}

fn theme_key(game: &GameInstallation) -> String {
    format!(
        "{}|{}|{}",
        game.id,
        game.install_root.display(),
        game_theme_identity(game)
    )
}

fn cached_theme(key: &str) -> Option<HomeTheme> {
    theme_cache().lock().ok()?.get(key).cloned()
}

/// Cheap theme built only from data already in memory. It stands in for one
/// or two frames while the real theme resolves on the background executor.
fn fallback_theme(game: &GameInstallation) -> HomeTheme {
    local_default_theme(game)
}

/// Render-safe theme for the active game.
///
/// Returns the cached theme when ready and [`fallback_theme`] otherwise. It
/// never touches the disk; call [`request_home_theme_load`] during render to
/// schedule the background resolution.
pub(crate) fn home_theme(game: &GameInstallation) -> HomeTheme {
    cached_theme(&theme_key(game)).unwrap_or_else(|| fallback_theme(game))
}

/// Whether the resolved theme for `game` is already in the in-memory cache.
///
/// Callers use this to distinguish "still loading" from "resolved with no
/// artwork", so a pending switch can keep the previous artwork on screen
/// instead of blinking to the plain stage colour.
pub(crate) fn home_theme_ready(game: &GameInstallation) -> bool {
    cached_theme(&theme_key(game)).is_some()
}

/// One in-flight theme resolution.
///
/// Dropping it unfinished records a retry backoff, so a failed or cancelled
/// load is not retried on every frame.
pub(crate) struct HomeThemeLoad {
    key: String,
    generation: u64,
    finished: bool,
}

impl HomeThemeLoad {
    // A preview must not mark the theme ready or suppress the pending refresh.
    pub(crate) fn publish_preview(&self, preview: HomeTheme) -> bool {
        if theme_generation().load(Ordering::SeqCst) != self.generation {
            return false;
        }
        let Ok(mut cache) = local_theme_cache().lock() else {
            return false;
        };
        cache.insert(self.key.clone(), preview);
        true
    }
}

impl Drop for HomeThemeLoad {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        if let Ok(mut in_flight) = themes_in_flight().lock() {
            in_flight.remove(&self.key);
        }
        if let Ok(mut retry) = theme_retry_after().lock() {
            retry.insert(self.key.clone(), Instant::now() + THEME_RETRY_BACKOFF);
        }
    }
}

/// Start a background resolution unless the theme is cached, already loading
/// or backing off after a failure.
///
/// Switching games bumps the generation, so an older load's write-back is
/// discarded instead of repainting the new game with stale artwork.
pub(crate) fn request_home_theme_load(game: &GameInstallation) -> Option<HomeThemeLoad> {
    let key = theme_key(game);
    if let Ok(mut active) = active_theme_key().lock() {
        if active.as_deref() != Some(key.as_str()) {
            *active = Some(key.clone());
            theme_generation().fetch_add(1, Ordering::SeqCst);
        }
    }
    if cached_theme(&key).is_some() {
        return None;
    }
    if let Ok(retry) = theme_retry_after().lock() {
        if retry.get(&key).is_some_and(|until| Instant::now() < *until) {
            return None;
        }
    }
    match themes_in_flight().lock() {
        Ok(mut in_flight) => {
            if !in_flight.insert(key.clone()) {
                return None;
            }
        }
        _ => return None,
    }
    Some(HomeThemeLoad {
        key,
        generation: theme_generation().load(Ordering::SeqCst),
        finished: false,
    })
}

/// Blocking theme resolution. Only call this from a background executor.
pub(crate) fn resolve_home_theme_blocking(game: &GameInstallation) -> HomeTheme {
    resolve_home_theme(game)
}

/// Store a finished resolution.
///
/// Returns true when the cache changed and the UI should re-render. Results
/// from a superseded game are discarded.
pub(crate) fn finish_home_theme_load(mut load: HomeThemeLoad, theme: HomeTheme) -> bool {
    load.finished = true;
    if let Ok(mut in_flight) = themes_in_flight().lock() {
        in_flight.remove(&load.key);
    }
    if theme_generation().load(Ordering::SeqCst) != load.generation {
        return false;
    }
    if theme.background.is_none() && theme.logo.is_none() {
        // Nothing usable resolved (missing drive or assets); retry later
        // instead of pinning the fallback forever.
        if let Ok(mut retry) = theme_retry_after().lock() {
            retry.insert(load.key.clone(), Instant::now() + THEME_RETRY_BACKOFF);
        }
        return false;
    }
    match theme_cache().lock() {
        Ok(mut cache) => {
            cache.insert(load.key.clone(), theme);
        }
        Err(_) => return false,
    }
    if let Ok(mut retry) = theme_retry_after().lock() {
        retry.remove(&load.key);
    }
    true
}

/// Immediate, in-memory background for a newly selected game while its full
/// theme (online cache/download, palette metrics, logo and fonts) resolves.
///
/// Installation art provides the initial fallback. A disk preview can replace
/// it while the full theme is still resolving for the same game and build.
fn local_theme_cache() -> &'static Mutex<HashMap<String, HomeTheme>> {
    static CACHE: OnceLock<Mutex<HashMap<String, HomeTheme>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn local_default_theme(game: &GameInstallation) -> HomeTheme {
    let key = theme_key(game);
    if let Some(theme) = local_theme_cache().lock().ok().and_then(|cache| cache.get(&key).cloned()) {
        return theme;
    }
    let mut background = None;
    if let Some(theme_file) = find_theme_file(game) {
        let dir = theme_file.parent().unwrap_or(&game.install_root).to_path_buf();
        let raw = std::fs::read_to_string(&theme_file).unwrap_or_default();
        if let Some(relative) = json_path_string(&raw, "background.backgroundImage") {
            let candidate = resolve_theme_path(&dir, &relative);
            if candidate.is_file() {
                background = Some(candidate);
            }
        }
    }
    if background.is_none() {
        background = fallback_background(game);
    }
    if background.is_none() {
        background = steam_library_art(game, "_library_hero");
    }
    let theme = HomeTheme {
        image_size: background.as_deref().and_then(image_dimensions),
        background,
        button_text: 0xF2F3F7FF,
        button_text_hover: 0xFFFFFFFF,
        accent: 0xE8B86BFF,
        crop: crop_for(&game.id),
        light_backdrop: prefers_light_backdrop(&game.id),
        ..HomeTheme::default()
    };
    if let Ok(mut cache) = local_theme_cache().lock() {
        cache.insert(key, theme.clone());
    }
    theme
}

pub(crate) fn home_default_background(game: &GameInstallation) -> Option<PathBuf> {
    local_default_theme(game).background
}
fn resolve_home_theme(game: &GameInstallation) -> HomeTheme {
    let mut theme = HomeTheme {
        button_text: 0xF2F3F7FF,
        button_text_hover: 0xFFFFFFFF,
        accent: 0xE8B86BFF,
        crop: crop_for(&game.id),
        light_backdrop: prefers_light_backdrop(&game.id),
        ..HomeTheme::default()
    };

    // The theme file is read with its nested keys, and every resource path
    // is resolved relative to the directory of the theme file.
    if let Some(theme_file) = find_theme_file(game) {
        let dir = theme_file.parent().unwrap_or(&game.install_root).to_path_buf();
        // An unreadable theme file must not skip the Steam/built-in
        // fallbacks below: parse nothing and let the fallback chain run.
        let raw = std::fs::read_to_string(&theme_file).unwrap_or_default();
        if let Some(relative) = json_path_string(&raw, "background.backgroundImage") {
            let candidate = resolve_theme_path(&dir, &relative);
            if candidate.is_file() {
                theme.background = Some(candidate);
            }
        }
        if let Some(relative) = json_path_string(&raw, "logo.imagePath") {
            let candidate = resolve_theme_path(&dir, &relative);
            if candidate.is_file() {
                theme.logo = Some(candidate);
            }
        }
        if let Some(relative) = json_path_string(&raw, "button.backgroundImage") {
            let candidate = resolve_theme_path(&dir, &relative);
            if candidate.is_file() {
                theme.button_art = Some(candidate);
            }
        }
        // `button.color` and `buttonHover.color` are the label colours.
        if let Some(color) = json_path_string(&raw, "button.color")
            .and_then(|value| parse_theme_color(&value))
        {
            theme.button_text = color;
        }
        if let Some(color) = json_path_string(&raw, "buttonHover.color")
            .and_then(|value| parse_theme_color(&value))
        {
            theme.button_text_hover = color;
        }
        let font = json_path_string(&raw, "button.fontPath")
            .or_else(|| json_path_string(&raw, "button.fontFamily"));
        if let Some(font) = font {
            let family = font
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .trim_end_matches(".ttf")
                .trim_end_matches(".otf");
            if !family.is_empty() {
                theme.button_font = Some(family.replace(['-', '_'], " "));
            }
        }
    }

    if theme.background.is_none() {
        // Steam library art comes before the bundled assets, the capsule
        // image is the last fallback before the plain colour.
        theme.background = steam_library_art(game, "_library_hero");
    }
    if theme.background.is_none() {
        theme.background = fallback_background(game);
    }
    if theme.background.is_none() {
        theme.background = steam_library_art(game, "_header");
    }
    if theme.logo.is_none() {
        theme.logo = fallback_logo(game);
    }
    if theme.button_art.is_none() {
        theme.button_art = fallback_button_art(game);
    }
    if theme.button_font.is_none() {
        theme.button_font = Some("Segoe UI".to_string());
    }
    // Layer 1: official metadata cache art overrides the installation layer,
    // so each game version gets its new backdrop. A user custom background
    // still wins in the shell, and failed refreshes keep the old files.
    apply_online_theme(game, &mut theme);
    theme.accent = accent_for(game, &theme);
    theme.image_size = theme.background.as_deref().and_then(image_dimensions);
    theme.light_backdrop = theme
        .background
        .as_deref()
        .and_then(artwork_prefers_light)
        .unwrap_or_else(|| prefers_light_backdrop(&game.id));
    theme.button_art_size = theme.button_art.as_deref().and_then(image_dimensions);
    if let Some((size, bounds)) = theme.logo.as_deref().and_then(logo_metrics) {
        theme.logo_size = Some(size);
        theme.logo_bounds = bounds;
    }
    theme
}

/// Online theme layer (UI-SPEC 3.9, legacy `ThemeResolver`).
///
/// The Paradox metadata service can supply background, logo and button art.
/// It only fills fields the install did not provide, so the game's own
/// artwork keeps priority, and every network step is bounded and best effort.
const THEME_METADATA_ENDPOINT: &str = "https://api.paradox-interactive.com/metadata/graphql";
const THEME_ASSET_HOSTS: &[&str] = &["metadata-assets.paradox-interactive.com"];
const THEME_CACHE_DIR: &str = "theme-cache";
const THEME_ONLINE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const THEME_ONLINE_RETRY: Duration = Duration::from_secs(10 * 60);
const THEME_FETCH_TIMEOUT_SECS: u64 = 12;
const THEME_MAX_INDEX_BYTES: u64 = 2 * 1024 * 1024;
const THEME_MAX_ASSET_BYTES: u64 = 32 * 1024 * 1024;
const THEME_METADATA_QUERY: &str = r#"query GetMetadata($gameIds: [ID]) {
  games(ids: $gameIds) {
    id
    themeSettings {
      background
      logo
      button { backgroundImage }
    }
  }
}"#;

/// Per-game index of downloaded theme assets, stored in SQLite `app_state`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct OnlineThemeIndex {
    assets: BTreeMap<String, OnlineThemeAsset>,
    last_checked: u64,
    retry_after: u64,
    /// Game build identity the index was last checked against. A different
    /// version bypasses the TTL even while every entry is still fresh.
    version: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct OnlineThemeAsset {
    url: String,
    file: String,
    /// Validators for a conditional re-check of the same URL.
    etag: String,
    last_modified: String,
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn theme_store(root: &Path) -> Option<Store> {
    if root != crate::paths::data_root() {
        return None;
    }
    static STORE: OnceLock<Option<Store>> = OnceLock::new();
    STORE.get_or_init(|| Store::open(root).ok()).clone()
}

fn online_index_key(game_id: &str) -> String {
    format!("theme-assets:{game_id}")
}

fn load_online_index(root: &Path, game_id: &str) -> OnlineThemeIndex {
    if let Some(store) = theme_store(root) {
        if let Ok(Some(json)) = store.repos().documents.get(&online_index_key(game_id)) {
            if let Ok(index) = serde_json::from_str::<OnlineThemeIndex>(&json) {
                return index;
            }
        }
    }
    OnlineThemeIndex::default()
}

fn save_online_index(root: &Path, game_id: &str, index: &OnlineThemeIndex) {
    let Some(store) = theme_store(root) else {
        return;
    };
    if let Ok(json) = serde_json::to_string(index) {
        let _ = store
            .repos()
            .documents
            .put(&online_index_key(game_id), &json);
    }
}

/// Why the online theme should (or should not) be refreshed. Mirrors the
/// legacy `ThemeRefreshDecision` order: backoff wins before TTL, and a game
/// version change bypasses a still-fresh TTL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ThemeRefreshReason {
    Fresh,
    Backoff,
    NeverChecked,
    VersionChanged,
    TtlExpired,
}

fn theme_refresh_reason(
    now: u64,
    last_checked: u64,
    retry_after: u64,
    index_version: &str,
    identity: &str,
) -> ThemeRefreshReason {
    if retry_after > now {
        return ThemeRefreshReason::Backoff;
    }
    if last_checked == 0 {
        return ThemeRefreshReason::NeverChecked;
    }
    if index_version != identity {
        return ThemeRefreshReason::VersionChanged;
    }
    if now.saturating_sub(last_checked) >= THEME_ONLINE_TTL.as_secs() {
        return ThemeRefreshReason::TtlExpired;
    }
    ThemeRefreshReason::Fresh
}

/// Cached official art outranks installation art (legacy layer 1 over layer 2),
/// so a new game patch is never masked by an older launcher image. Missing
/// cache files simply leave the installation art in place.
fn should_override_install_art(index: &OnlineThemeIndex) -> bool {
    !index.assets.is_empty()
}

fn apply_online_asset(theme: &mut HomeTheme, key: &str, path: PathBuf, override_existing: bool) {
    let slot = match key {
        "background" => &mut theme.background,
        "logo" => &mut theme.logo,
        "button" => &mut theme.button_art,
        _ => return,
    };
    if override_existing || slot.is_none() {
        *slot = Some(path);
    }
}

pub(crate) fn cached_home_background(game: &GameInstallation) -> Option<HomeTheme> {
    let root = crate::paths::data_root();
    let index = load_online_index(&root, &game.id);
    background_preview(game, &root.join(THEME_CACHE_DIR), &index)
}

fn background_preview(
    game: &GameInstallation,
    dir: &Path,
    index: &OnlineThemeIndex,
) -> Option<HomeTheme> {
    let file = &index.assets.get("background")?.file;
    let path = dir.join(file);
    let size = image::image_dimensions(&path).ok()?;
    let mut preview = local_default_theme(game);
    preview.background = Some(path);
    preview.image_size = Some(size);
    Some(preview)
}

fn apply_cached_online_assets(
    theme: &mut HomeTheme,
    cache_dir: &Path,
    index: &OnlineThemeIndex,
    override_existing: bool,
) {
    for (key, asset) in &index.assets {
        let path = cache_dir.join(&asset.file);
        if path.is_file() {
            apply_online_asset(theme, key, path, override_existing);
        }
    }
}

fn record_theme_refresh_result(
    index: &mut OnlineThemeIndex,
    now: u64,
    identity: &str,
    result: Result<(), ThemeRefreshFailure>,
) {
    match result {
        Ok(()) => {
            index.last_checked = now;
            index.retry_after = 0;
            index.version = identity.to_string();
        }
        // Metadata matched but some downloads failed: remember this build
        // so newly downloaded art is used, and retry soon.
        Err(ThemeRefreshFailure::Assets) => {
            index.retry_after = now + THEME_ONLINE_RETRY.as_secs();
            index.version = identity.to_string();
        }
        // Metadata failed: keep the existing asset index (and its files) so
        // the previous artwork remains usable until the retry succeeds.
        Err(ThemeRefreshFailure::Metadata) => {
            index.retry_after = now + THEME_ONLINE_RETRY.as_secs();
        }
    }
}

/// Apply cached online assets, then refresh them when the index is stale.
///
/// Called only from [`resolve_home_theme`] on the background executor. A
/// failed refresh keeps the previous files and retries after ten minutes.
fn apply_online_theme(game: &GameInstallation, theme: &mut HomeTheme) {
    let root = crate::paths::data_root();
    let cache_dir = root.join(THEME_CACHE_DIR);
    let identity = game_theme_identity(game);
    let mut index = load_online_index(&root, &game.id);
    // Layer 1 (official metadata cache) overrides installation art, so a new
    // patch cannot be masked by the previous launcher image. Old files stay
    // usable offline.
    apply_cached_online_assets(
        theme,
        &cache_dir,
        &index,
        should_override_install_art(&index),
    );

    let now = now_seconds();
    let reason = theme_refresh_reason(
        now,
        index.last_checked,
        index.retry_after,
        &index.version,
        &identity,
    );
    if matches!(
        reason,
        ThemeRefreshReason::Fresh | ThemeRefreshReason::Backoff
    ) {
        return;
    }
    // The shared online-images switch also governs theme asset downloads.
    if !crate::settings::SettingsStore::new(&root)
        .load()
        .online_images_enabled
    {
        return;
    }
    let result = refresh_online_theme(game, &root, &cache_dir, &mut index);
    record_theme_refresh_result(&mut index, now, &identity, result);
    save_online_index(&root, &game.id, &index);
    apply_cached_online_assets(
        theme,
        &cache_dir,
        &index,
        should_override_install_art(&index),
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ThemeRefreshFailure {
    Metadata,
    Assets,
}

fn refresh_online_theme(
    game: &GameInstallation,
    root: &Path,
    cache_dir: &Path,
    index: &mut OnlineThemeIndex,
) -> Result<(), ThemeRefreshFailure> {
    let assets = fetch_online_theme(&game.id, root).map_err(|_| ThemeRefreshFailure::Metadata)?;
    if assets.is_empty() {
        return Err(ThemeRefreshFailure::Metadata);
    }
    std::fs::create_dir_all(cache_dir).map_err(|_| ThemeRefreshFailure::Assets)?;
    let proxy = crate::settings::SettingsStore::new(root)
        .load()
        .effective_proxy();
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let mut failed = false;
    for (key, url) in assets {
        if !allowed_theme_asset(&url) {
            failed = true;
            continue;
        }
        if refresh_one_theme_asset(curl, &game.id, key, &url, cache_dir, index, proxy.as_deref())
            .is_err()
        {
            failed = true;
        }
    }
    if failed {
        Err(ThemeRefreshFailure::Assets)
    } else {
        Ok(())
    }
}

/// Download one theme asset, using conditional headers when the URL is
/// unchanged. A 304 keeps the existing file; otherwise the bytes are named
/// after their URL *and* content hash so a content update always invalidates
/// the previous file.
fn refresh_one_theme_asset(
    curl: &str,
    game_id: &str,
    key: &str,
    url: &str,
    cache_dir: &Path,
    index: &mut OnlineThemeIndex,
    proxy: Option<&str>,
) -> Result<(), String> {
    let previous = index.assets.get(key).cloned();
    let same_url = previous.as_ref().is_some_and(|asset| asset.url == url);
    let etag = if same_url {
        previous
            .as_ref()
            .map(|asset| asset.etag.clone())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let last_modified = if same_url {
        previous
            .as_ref()
            .map(|asset| asset.last_modified.clone())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let sequence = theme_temp_seq();
    let temp = cache_dir.join(format!(".{game_id}-{key}-{sequence}.part"));
    let headers_path = cache_dir.join(format!(".{game_id}-{key}-{sequence}.headers"));
    let headers_arg = headers_path.to_string_lossy().to_string();
    let timeout = THEME_FETCH_TIMEOUT_SECS.to_string();
    let max_bytes = THEME_MAX_ASSET_BYTES.to_string();
    let mut command = crate::workshop::build_curl_command(curl, url, &temp, &timeout, proxy);
    command.args([
        "--max-filesize",
        max_bytes.as_str(),
        "--dump-header",
        headers_arg.as_str(),
        "--write-out",
        "%{http_code}",
    ]);
    if !etag.is_empty() {
        command.arg("-H").arg(format!("If-None-Match: {etag}"));
    }
    if !last_modified.is_empty() {
        command
            .arg("-H")
            .arg(format!("If-Modified-Since: {last_modified}"));
    }
    let output = command.output().map_err(|error| error.to_string())?;
    let status = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let headers = std::fs::read_to_string(&headers_path).unwrap_or_default();
    let _ = std::fs::remove_file(&headers_path);
    if !output.status.success() {
        let _ = std::fs::remove_file(&temp);
        return Err(crate::workshop::sanitize_curl_stderr(
            &String::from_utf8_lossy(&output.stderr),
            proxy,
        ));
    }
    if status == "304" {
        let _ = std::fs::remove_file(&temp);
        return Ok(());
    }
    let bytes = std::fs::read(&temp).map_err(|error| error.to_string())?;
    if bytes.is_empty() {
        let _ = std::fs::remove_file(&temp);
        return Err("空图片".to_string());
    }
    let file = theme_asset_file_name(game_id, key, url, &bytes);
    let target = cache_dir.join(&file);
    if target.is_file() {
        let _ = std::fs::remove_file(&temp);
    } else if let Err(error) = std::fs::rename(&temp, &target) {
        let _ = std::fs::remove_file(&temp);
        return Err(error.to_string());
    }
    let new_etag = header_value(&headers, "etag").unwrap_or(etag);
    let new_last_modified = header_value(&headers, "last-modified").unwrap_or(last_modified);
    if let Some(previous) = &previous {
        if previous.file != file {
            let _ = std::fs::remove_file(cache_dir.join(&previous.file));
        }
    }
    index.assets.insert(
        key.to_string(),
        OnlineThemeAsset {
            url: url.to_string(),
            file,
            etag: new_etag,
            last_modified: new_last_modified,
        },
    );
    Ok(())
}

fn theme_temp_seq() -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

fn short_hash_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest
        .iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn image_extension_for(bytes: &[u8]) -> &'static str {
    match bytes {
        [0xFF, 0xD8, 0xFF, ..] => "jpg",
        [0x89, b'P', b'N', b'G', ..] => "png",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "webp",
        [b'G', b'I', b'F', b'8', ..] => "gif",
        _ => "img",
    }
}

fn theme_asset_file_name(game_id: &str, key: &str, url: &str, content: &[u8]) -> String {
    format!(
        "{game_id}-{key}-{}-{}.{}",
        short_hash_hex(url.as_bytes()),
        short_hash_hex(content),
        image_extension_for(content)
    )
}

fn header_value(headers: &str, name: &str) -> Option<String> {
    // Redirect chains write several header blocks; the last match is the
    // final response and the one that carries the validators.
    headers.lines().rev().find_map(|line| {
        let (field, value) = line.split_once(':')?;
        field
            .trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim().to_string())
    })
}

/// Query the metadata service for the game's theme asset URLs.
fn fetch_online_theme(game_id: &str, root: &Path) -> Result<Vec<(&'static str, String)>, String> {
    let body = serde_json::json!({
        "operationName": "GetMetadata",
        "query": THEME_METADATA_QUERY,
        "variables": { "gameIds": [game_id] },
    })
    .to_string();
    let output_path = root.join(format!(
        ".theme-metadata-{}-{}.json",
        std::process::id(),
        theme_temp_seq()
    ));
    let proxy = crate::settings::SettingsStore::new(root)
        .load()
        .effective_proxy();
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let timeout = THEME_FETCH_TIMEOUT_SECS.to_string();
    let max_bytes = THEME_MAX_INDEX_BYTES.to_string();
    let mut command = crate::workshop::build_curl_command(
        curl,
        THEME_METADATA_ENDPOINT,
        &output_path,
        &timeout,
        proxy.as_deref(),
    );
    command.args([
        "-X",
        "POST",
        "-H",
        "content-type: application/json",
        "--data-binary",
        body.as_str(),
        "--max-filesize",
        max_bytes.as_str(),
    ]);
    let output = command.output().map_err(|error| error.to_string())?;
    let text = std::fs::read_to_string(&output_path).unwrap_or_default();
    let _ = std::fs::remove_file(&output_path);
    if !output.status.success() {
        return Err(crate::workshop::sanitize_curl_stderr(
            &String::from_utf8_lossy(&output.stderr),
            proxy.as_deref(),
        ));
    }
    let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let theme = value
        .pointer("/data/games/0/themeSettings")
        .ok_or_else(|| "metadata 没有主题字段".to_string())?;
    let mut assets = Vec::new();
    if let Some(url) = theme.get("background").and_then(Value::as_str) {
        assets.push(("background", url.trim().to_string()));
    }
    if let Some(url) = theme.get("logo").and_then(Value::as_str) {
        assets.push(("logo", url.trim().to_string()));
    }
    if let Some(url) = theme
        .pointer("/button/backgroundImage")
        .and_then(Value::as_str)
    {
        assets.push(("button", url.trim().to_string()));
    }
    Ok(assets
        .into_iter()
        .filter(|(_, url)| !url.is_empty())
        .collect())
}

fn allowed_theme_asset(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    THEME_ASSET_HOSTS
        .iter()
        .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")))
}



fn fallback_background(game: &GameInstallation) -> Option<PathBuf> {
    let candidates: &[&str] = match game.id.as_str() {
        "victoria3" => &["launcher/assets/launcher-background.jpg"],
        "ck3" => &["launcher/assets/app-background.png", "assets/app-background.png"],
        "stellaris" => &["assets/app-background.png"],
        "hoi4" => &["assets/app-background.png"],
        "cities_skylines" => &["LauncherAssets/app-background.png"],
        "cities_skylines_2" => {
            &["Launcher/launcher-assets/CITIES_SKYLINESII_2023KEYART_MASTER_1.1_CLEAN.png"]
        }
        _ => &[
            "assets/app-background.png",
            "launcher/assets/app-background.png",
            "launcher/assets/launcher-background.jpg",
        ],
    };
    candidates
        .iter()
        .map(|relative| game.install_root.join(relative))
        .find(|path| path.is_file())
}

fn fallback_logo(game: &GameInstallation) -> Option<PathBuf> {
    let candidates: &[&str] = match game.id.as_str() {
        "victoria3" => &["launcher/assets/launcher-logo.png"],
        "ck3" => &["launcher/assets/logo.svg"],
        "stellaris" => &["assets/game-logo.png"],
        "hoi4" => &["assets/game-logo.png"],
        "cities_skylines" => &["LauncherAssets/game-logo.png"],
        "cities_skylines_2" => {
            &["Launcher/launcher-assets/Cities_Skylines_II-Logo-Horizontal-Reflective-White.png"]
        }
        _ => &["launcher/assets/launcher-logo.png", "assets/game-logo.png"],
    };
    candidates
        .iter()
        .map(|relative| game.install_root.join(relative))
        .find(|path| path.is_file())
}

fn fallback_button_art(game: &GameInstallation) -> Option<PathBuf> {
    let candidates: &[&str] = match game.id.as_str() {
        "victoria3" => &["launcher/assets/launcher-button.jpg"],
        "ck3" => &["launcher/assets/button.png"],
        "hoi4" => &["assets/button.png"],
        "stellaris" => &["assets/button.png"],
        "cities_skylines" => &["LauncherAssets/button.png"],
        "cities_skylines_2" => &["Launcher/launcher-assets/play-button-tiled.png"],
        _ => &[],
    };
    candidates
        .iter()
        .map(|relative| game.install_root.join(relative))
        .find(|path| path.is_file())
}

/// Accent colour per game: each game keeps its own identity rather than a
/// shared shell accent.
fn accent_for(game: &GameInstallation, theme: &HomeTheme) -> u32 {
    match game.id.as_str() {
        "victoria3" => 0xE9C58AFF,
        "cities_skylines" => 0x4FD2E0FF,
        "cities_skylines_2" => 0x86C7F5FF,
        "ck3" => 0xE8C06AFF,
        "hoi4" => 0xB9C7D6FF,
        "stellaris" => 0x7FD4C6FF,
        _ => {
            let text = theme.button_text;
            let alpha = text & 0xFF;
            let rgb = text & 0x00FF_FFFF;
            if rgb == 0 {
                0xE8B86BFF
            } else {
                (rgb << 8) | alpha
            }
        }
    }
}

/// Official or local launcher background art for the active game.
pub(crate) fn home_background(game: &GameInstallation) -> Option<PathBuf> {
    home_theme(game).background
}

/// Official wordmark for the active game, when the installation ships one.
pub(crate) fn home_logo(game: &GameInstallation) -> Option<PathBuf> {
    home_theme(game).logo
}

/// Themed button artwork, if the game provides it.
pub(crate) fn home_button_art(game: &GameInstallation) -> Option<PathBuf> {
    home_theme(game).button_art
}

/// Victoria-style serif face for official themed titles and buttons.
pub(crate) fn home_display_font(game: &GameInstallation) -> &'static str {
    match game.id.as_str() {
        "victoria3" | "ck3" | "eu5" | "hoi4" | "stellaris" => "Georgia",
        _ => "Segoe UI Variable Display",
    }
}

/// Wordmark width for the current window: about 23% of the window, capped at
/// 340 DIP.
///
/// The width is taken from the whole window, not the area beside the floating
/// Home sidebar, so opening or collapsing the sidebar never moves the logo.
/// There is intentionally no hard minimum: on narrow windows a floor would
/// push the wordmark past its share and squeeze the launch area.
pub(crate) fn home_logo_width(
    _theme: &HomeTheme,
    viewport_width: f32,
    narrow: bool,
) -> f32 {
    let window_width = if viewport_width > 0.0 {
        viewport_width
    } else if narrow {
        900.0
    } else {
        1440.0
    };
    (window_width * 0.23).min(340.0)
}

/// Aspect ratio used to keep the enlarged wordmark's proportions intact.
pub(crate) fn home_logo_aspect(game: &GameInstallation, theme: &HomeTheme, fallback_width: f32) -> f32 {
    if let Some((width, height)) = theme.logo_size {
        if width > 0 && height > 0 {
            let visible_width = width as f32 * theme.logo_bounds.width;
            let visible_height = height as f32 * theme.logo_bounds.height;
            if visible_width > 0.0 && visible_height > 0.0 {
                return visible_width / visible_height;
            }
        }
    }
    let explicit = match game.id.as_str() {
        "victoria3" => 3.02,
        "cities_skylines" => 2.55,
        "cities_skylines_2" => 0.91,
        "ck3" => 1.12,
        "hoi4" => 2.73,
        "stellaris" => 2.8,
        _ => 2.9,
    };
    let _ = fallback_width;
    explicit
}

/// Brand colour used behind themed button art, derived from installation
/// assets rather than the shell's generic accent.
pub(crate) fn home_button_surface(game: &GameInstallation, light: bool) -> u32 {
    match game.id.as_str() {
        "victoria3" => 0x4a1830ff,
        "ck3" => 0x4a1d1bff,
        "hoi4" => 0x26323dff,
        "stellaris" => 0x142934ff,
        "cities_skylines" => 0x12333dff,
        "cities_skylines_2" => 0x162f4cff,
        _ if light => 0x243045ff,
        _ => 0x1b2430ff,
    }
}

/// The cropped home stage geometry for a given window size. GPUI's `Cover`
/// centers the image, so we render an oversized crop inside a clipped box to
/// keep each game's visible subject in frame.
pub(crate) fn home_stage_image(
    theme: &HomeTheme,
    container_width: f32,
    container_height: f32,
) -> (Option<(f32, f32)>, Option<(f32, f32)>) {
    let Some((image_width, image_height)) = theme.image_size else {
        return (None, None);
    };
    if container_width <= 0.0 || container_height <= 0.0 || image_width == 0 || image_height == 0 {
        return (None, None);
    }
    let image_ratio = image_width as f32 / image_height as f32;
    let container_ratio = container_width / container_height;
    let (scale, scaled_width, scaled_height) = if container_ratio > image_ratio {
        let scale = container_width / image_width as f32;
        (scale, container_width, image_height as f32 * scale)
    } else {
        let scale = container_height / image_height as f32;
        (scale, image_width as f32 * scale, container_height)
    };
    let extra_x = (scaled_width - container_width).max(0.0);
    let extra_y = (scaled_height - container_height).max(0.0);
    let offset_x = -extra_x * theme.crop.x;
    let offset_y = -extra_y * theme.crop.y;
    let _ = scale;
    (
        Some((offset_x, offset_y)),
        Some((scaled_width, scaled_height)),
    )
}

/// True when the game's artwork needs a light scrim instead of a dark one.
pub(crate) fn home_prefers_light_mist(game: &GameInstallation) -> bool {
    home_theme(game).light_backdrop
}

/// Low-weight version line shown once on the Home page. Platform and support
/// level live in the Game Library instead.
pub(crate) fn home_version_line(lang: Lang, game: &GameInstallation) -> String {
    let version = game.version.trim();
    if version.is_empty() {
        return match lang {
            Lang::Zh => "版本未标注".to_string(),
            Lang::En => "Version not listed".to_string(),
        };
    }
    version.to_string()
}

/// Backwards-compatible alias used by the current Home renderer; returns only
/// the low-weight version string.
pub(crate) fn home_meta_line(lang: Lang, game: &GameInstallation) -> String {
    home_version_line(lang, game)
}

/// Support level label, kept for the Game Library detail pane.
pub(crate) fn home_support_label(lang: Lang, support: SupportLevel) -> &'static str {
    match (lang, support) {
        (Lang::Zh, SupportLevel::Full) => "完整支持",
        (Lang::Zh, SupportLevel::LaunchOnly) => "仅启动",
        (Lang::Zh, SupportLevel::Unsupported) => "未适配",
        (Lang::En, SupportLevel::Full) => "Full support",
        (Lang::En, SupportLevel::LaunchOnly) => "Launch only",
        (Lang::En, SupportLevel::Unsupported) => "Unsupported",
    }
}

/// Announcement artwork that ships with the game install, when present.
///
/// Paradox ships a news placeholder background with some games; it is real
/// artwork from the install, so it can back the announcement row without
/// inventing content.
pub(crate) fn home_announcement_art(game: &GameInstallation) -> Option<PathBuf> {
    let candidates: &[&str] = match game.id.as_str() {
        "ck3" => &["launcher/assets/news-placeholder-background.png"],
        _ => &[],
    };
    candidates
        .iter()
        .map(|relative| game.install_root.join(relative))
        .find(|path| path.is_file())
}

/// True when the path exists and can back an image element.
pub(crate) fn is_readable_file(path: &Path) -> bool {
    path.is_file()
}

/// One nine-slice cell: the source rectangle in the texture and the target
/// rectangle on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ButtonSliceRect {
    pub(crate) src: (f32, f32, f32, f32),
    pub(crate) dst: (f32, f32, f32, f32),
}

/// Geometry of a nine-slice fill. Corners keep one uniform scale, edges
/// stretch along one axis and the middle takes the remainder.
pub(crate) fn button_slice_rects(
    image: (u32, u32),
    width: f32,
    height: f32,
) -> Vec<ButtonSliceRect> {
    let image_width = image.0 as f32;
    let image_height = image.1 as f32;
    if image_width <= 0.0 || image_height <= 0.0 || width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }
    let scale = height / image_height;
    let shortest = image_width.min(image_height);
    let inset = (shortest * 0.3).round().clamp(1.0, shortest / 2.0);
    let cap_x = (inset * scale).min(width / 2.0);
    let cap_y = (inset * scale).min(height / 2.0);
    let source_x = [0.0, inset, image_width - inset, image_width];
    let source_y = [0.0, inset, image_height - inset, image_height];
    let target_x = [0.0, cap_x, width - cap_x, width];
    let target_y = [0.0, cap_y, height - cap_y, height];

    let mut slices = Vec::with_capacity(9);
    for row in 0..3 {
        for column in 0..3 {
            let source_width = source_x[column + 1] - source_x[column];
            let source_height = source_y[row + 1] - source_y[row];
            let target_width = target_x[column + 1] - target_x[column];
            let target_height = target_y[row + 1] - target_y[row];
            if source_width <= 0.0
                || source_height <= 0.0
                || target_width <= 0.0
                || target_height <= 0.0
            {
                continue;
            }
            slices.push(ButtonSliceRect {
                src: (source_x[column], source_y[row], source_width, source_height),
                dst: (target_x[column], target_y[row], target_width, target_height),
            });
        }
    }
    slices
}

#[cfg(test)]
mod home_shell_tests {
    use super::*;

    #[test]
    fn cached_theme_returns_to_fallback_when_the_game_build_changes() {
        let game = GameInstallation {
            id: "victoria3".to_string(),
            raw_game_id: "victoria3".to_string(),
            display_name: "Victoria 3".to_string(),
            version: "1.0.0".to_string(),
            raw_version: "1.0.0".to_string(),
            install_root: PathBuf::from("C:/fake/victoria3"),
            launcher_settings_path: PathBuf::new(),
            user_data_dir: PathBuf::new(),
            exe_path: PathBuf::new(),
            exe_args: Vec::new(),
            format_version: "1.1".to_string(),
            support: SupportLevel::Full,
            capabilities: crate::contracts::Capabilities::for_game("victoria3", SupportLevel::Full),
            app_id: Some(529340),
            theme_file: None,
            dlc_path: PathBuf::new(),
            mod_path: PathBuf::new(),
            discovery_source: "test".to_string(),
            missing: false,
        };
        let key = theme_key(&game);
        let themed = HomeTheme {
            background: Some(PathBuf::from("cache/victoria3-background.jpg")),
            logo: Some(PathBuf::from("cache/victoria3-logo.png")),
            ..HomeTheme::default()
        };
        theme_cache().lock().unwrap().insert(key.clone(), themed);
        assert!(home_theme_ready(&game));
        assert_eq!(
            home_theme(&game).background,
            Some(PathBuf::from("cache/victoria3-background.jpg"))
        );

        let mut patched = game.clone();
        patched.version = "1.1.0".to_string();
        patched.raw_version = "1.1.0".to_string();
        assert_ne!(key, theme_key(&patched));
        assert!(!home_theme_ready(&patched));
        let fallback = home_theme(&patched);
        assert_eq!(fallback.background, None);
        let expected_crop = crop_for("victoria3");
        assert_eq!(fallback.crop, expected_crop);

        theme_cache().lock().unwrap().remove(&key);
    }
}
mod tests {
    use super::*;

    #[test]
    fn logo_width_follows_the_window_share() {
        let theme = HomeTheme::default();
        assert!((home_logo_width(&theme, 900.0, true) - 207.0).abs() < 0.5);
        assert!((home_logo_width(&theme, 1920.0, false) - 340.0).abs() < 0.5);
        assert!((home_logo_width(&theme, 400.0, true) - 92.0).abs() < 0.5);
    }

    #[test]
    fn nine_slice_keeps_corner_proportions_and_stays_inside_the_target() {
        let slices = button_slice_rects((512, 128), 208.0, 44.0);
        assert_eq!(slices.len(), 9);
        for slice in &slices {
            assert!(slice.dst.0 >= 0.0 && slice.dst.1 >= 0.0);
            assert!(slice.dst.0 + slice.dst.2 <= 208.01);
            assert!(slice.dst.1 + slice.dst.3 <= 44.01);
        }
        let corner = slices[0];
        assert!((corner.dst.2 / corner.src.2 - corner.dst.3 / corner.src.3).abs() < 0.001);
        // The middle cell absorbs the stretched remainder.
        let middle = slices[4];
        assert!(middle.dst.2 > corner.dst.2);
        assert!(middle.dst.3 > corner.dst.3);
    }

    #[test]
    fn nine_slice_rejects_degenerate_sizes() {
        assert!(button_slice_rects((0, 128), 208.0, 44.0).is_empty());
        assert!(button_slice_rects((512, 128), 0.0, 44.0).is_empty());
        assert!(button_slice_rects((512, 128), 208.0, 0.0).is_empty());
    }
}
#[cfg(test)]
mod theme_online_tests {
    use super::*;

    fn test_theme_game(label: &str) -> GameInstallation {
        let root = std::env::temp_dir().join(format!(
            "pdxnext-home-theme-{label}-{}-{}",
            std::process::id(),
            theme_temp_seq()
        ));
        GameInstallation {
            id: "victoria3".to_string(),
            raw_game_id: "victoria3".to_string(),
            display_name: "Victoria 3".to_string(),
            version: "1.0".to_string(),
            raw_version: "1.0".to_string(),
            install_root: root,
            launcher_settings_path: PathBuf::new(),
            user_data_dir: PathBuf::new(),
            exe_path: PathBuf::new(),
            exe_args: Vec::new(),
            format_version: "1.1".to_string(),
            support: SupportLevel::Full,
            capabilities: crate::contracts::Capabilities::for_game(
                "victoria3",
                SupportLevel::Full,
            ),
            app_id: None,
            theme_file: None,
            dlc_path: PathBuf::new(),
            mod_path: PathBuf::new(),
            discovery_source: "test".to_string(),
            missing: false,
        }
    }

    fn remove_test_theme_key(key: &str) {
        theme_cache().lock().unwrap().remove(key);
        themes_in_flight().lock().unwrap().remove(key);
        theme_retry_after().lock().unwrap().remove(key);
    }

    #[test]
    fn identity_tracks_the_game_version() {
        assert_eq!(theme_identity_for("1.16.0", "1.16.0"), "1.16.0");
        assert_ne!(
            theme_identity_for("1.16.0", "1.16.0"),
            theme_identity_for("1.17.0", "1.17.0")
        );
        assert_eq!(theme_identity_for("", ""), "unknown");
        assert_eq!(theme_identity_for("1.0", ""), "1.0");
    }

    #[test]
    fn a_version_change_bypasses_a_fresh_ttl_but_backoff_wins() {
        let now = 1_000_000u64;
        let last = now - 60; // well inside the 24h TTL
        assert_eq!(
            theme_refresh_reason(now, last, 0, "1.0", "1.0"),
            ThemeRefreshReason::Fresh
        );
        assert_eq!(
            theme_refresh_reason(now, last, 0, "1.0", "1.1"),
            ThemeRefreshReason::VersionChanged
        );
        assert_eq!(
            theme_refresh_reason(now, last, now + 10, "1.0", "1.1"),
            ThemeRefreshReason::Backoff
        );
        assert_eq!(
            theme_refresh_reason(now, 0, 0, "", "1.0"),
            ThemeRefreshReason::NeverChecked
        );
        assert_eq!(
            theme_refresh_reason(now, now - 90_000, 0, "1.0", "1.0"),
            ThemeRefreshReason::TtlExpired
        );
    }

    #[test]
    fn cached_official_art_overrides_install_art() {
        let mut index = OnlineThemeIndex::default();
        assert!(!should_override_install_art(&index));
        index.assets.insert(
            "background".to_string(),
            OnlineThemeAsset {
                url: "https://metadata-assets.paradox-interactive.com/ck3/bg".to_string(),
                file: "ck3-background-x.jpg".to_string(),
                ..OnlineThemeAsset::default()
            },
        );
        assert!(should_override_install_art(&index));
    }

    #[test]
    fn online_art_overrides_install_but_fills_gaps_when_unknown() {
        let mut theme = HomeTheme::default();
        theme.background = Some(PathBuf::from("install/bg.png"));
        apply_online_asset(&mut theme, "background", PathBuf::from("cache/bg.jpg"), true);
        assert_eq!(theme.background, Some(PathBuf::from("cache/bg.jpg")));
        theme.background = Some(PathBuf::from("install/bg.png"));
        apply_online_asset(&mut theme, "background", PathBuf::from("cache/bg.jpg"), false);
        assert_eq!(theme.background, Some(PathBuf::from("install/bg.png")));
        theme.background = None;
        apply_online_asset(&mut theme, "background", PathBuf::from("cache/bg.jpg"), false);
        assert_eq!(theme.background, Some(PathBuf::from("cache/bg.jpg")));
    }

    #[test]
    fn content_changes_get_a_new_cache_filename() {
        let jpeg = [0xFFu8, 0xD8, 0xFF, 0xE0, 0x00];
        let png = [0x89u8, b'P', b'N', b'G', 0x00];
        let first = theme_asset_file_name("ck3", "background", "https://x/bg", &jpeg);
        let second = theme_asset_file_name("ck3", "background", "https://x/bg", &png);
        assert_ne!(first, second);
        assert!(first.starts_with("ck3-background-"));
        assert!(first.ends_with(".jpg"));
        assert!(second.ends_with(".png"));
        assert_eq!(image_extension_for(&jpeg), "jpg");
        assert_eq!(image_extension_for(b"<html>"), "img");
    }

    #[test]
    fn response_headers_are_read_case_insensitively() {
        let headers = "HTTP/1.1 200 OK\nETag: \"abc\"\nLast-Modified: Tue, 17 Nov 2026 17:09:44 GMT\n";
        assert_eq!(header_value(headers, "etag").as_deref(), Some("\"abc\""));
        assert_eq!(
            header_value(headers, "last-modified").as_deref(),
            Some("Tue, 17 Nov 2026 17:09:44 GMT")
        );
        assert_eq!(header_value(headers, "missing"), None);
    }

    #[test]
    fn failed_refresh_keeps_previous_cached_background() {
        let cache_dir = std::env::temp_dir().join(format!(
            "pdxnext-home-theme-failure-{}-{}",
            std::process::id(),
            theme_temp_seq()
        ));
        std::fs::create_dir_all(&cache_dir).unwrap();
        let old_file = cache_dir.join("ck3-background-old.jpg");
        std::fs::write(&old_file, [0xFFu8, 0xD8, 0xFF, 0xD9]).unwrap();

        let mut index = OnlineThemeIndex {
            last_checked: 100,
            version: "1.0".to_string(),
            ..OnlineThemeIndex::default()
        };
        index.assets.insert(
            "background".to_string(),
            OnlineThemeAsset {
                url: "https://metadata-assets.paradox-interactive.com/ck3/bg".to_string(),
                file: "ck3-background-old.jpg".to_string(),
                ..OnlineThemeAsset::default()
            },
        );
        let now = 5_000;
        for failure in [ThemeRefreshFailure::Metadata, ThemeRefreshFailure::Assets] {
            let mut trial = index.clone();
            record_theme_refresh_result(
                &mut trial,
                now,
                "1.1",
                Err(failure),
            );
            assert_eq!(
                trial.assets["background"].file,
                "ck3-background-old.jpg"
            );
            assert_eq!(trial.retry_after, now + THEME_ONLINE_RETRY.as_secs());
            assert_eq!(trial.last_checked, 100);
            if failure == ThemeRefreshFailure::Assets {
                assert_eq!(trial.version, "1.1");
            } else {
                assert_eq!(trial.version, "1.0");
            }
            let mut theme = HomeTheme {
                background: Some(PathBuf::from("install/bg.png")),
                ..HomeTheme::default()
            };
            apply_cached_online_assets(
                &mut theme,
                &cache_dir,
                &trial,
                should_override_install_art(&trial),
            );
            assert_eq!(theme.background, Some(old_file.clone()));
        }

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    fn png_image(width: u32, height: u32) -> Vec<u8> {
        use image::ImageEncoder as _;
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        let pixels = vec![0u8; (width * height * 4) as usize];
        encoder
            .write_image(&pixels, width, height, image::ExtendedColorType::Rgba8)
            .unwrap();
        bytes
    }

    fn game_with_background(label: &str, game_id: &str, local: bool) -> GameInstallation {
        let mut game = test_theme_game(label);
        game.id = game_id.to_string();
        game.raw_game_id = game_id.to_string();
        if local {
            let art_dir = game.install_root.join("assets");
            std::fs::create_dir_all(&art_dir).unwrap();
            std::fs::write(art_dir.join("app-background.png"), png_image(4, 3)).unwrap();
        }
        game
    }

    #[test]
    fn immediate_default_background_prefers_target_local_art_and_never_old_game() {
        let ck3 = game_with_background("immediate-ck3", "ck3", true);
        let stellaris = game_with_background("immediate-stellaris", "stellaris", true);
        let ck3_path = home_default_background(&ck3).expect("CK3 local art");
        let stellaris_path = home_default_background(&stellaris).expect("Stellaris local art");
        assert!(ck3_path.starts_with(&ck3.install_root));
        assert!(stellaris_path.starts_with(&stellaris.install_root));
        assert_ne!(stellaris_path, ck3_path);
        let missing = game_with_background("immediate-offline", "stellaris", false);
        assert!(home_default_background(&missing).is_none());
        remove_test_theme_key(&theme_key(&missing));

        let key_ck3 = theme_key(&ck3);
        let key_st = theme_key(&stellaris);
        remove_test_theme_key(&key_ck3);
        remove_test_theme_key(&key_st);
        if let Ok(mut cache) = local_theme_cache().lock() { cache.remove(&key_ck3); cache.remove(&key_st); }
        let old_load = request_home_theme_load(&ck3).expect("old CK3 request");
        let new_load = request_home_theme_load(&stellaris).expect("new Stellaris request");
        let mut index = OnlineThemeIndex::default();
        let dir = &stellaris.install_root;
        assert!(background_preview(&stellaris, dir, &index).is_none());
        index.assets.insert("background".into(), OnlineThemeAsset {
            file: "cached.png".into(),
            ..Default::default()
        });
        let cached_path = dir.join("cached.png");
        assert!(background_preview(&stellaris, dir, &index).is_none());
        std::fs::write(&cached_path, png_image(8, 5)).unwrap();
        let preview = background_preview(&stellaris, dir, &index).unwrap();
        assert_eq!(preview.image_size, Some((8, 5)));
        assert!(!old_load.publish_preview(preview.clone()));
        assert!(new_load.publish_preview(preview));
        assert_eq!(home_theme(&stellaris).background, Some(cached_path));
        assert!(!home_theme_ready(&stellaris));
        assert!(request_home_theme_load(&stellaris).is_none());
        // An old CK3 response arriving after the switch must not be cached or
        // become visible under the Stellaris name.
        let stale_ck3 = HomeTheme {
            background: Some(ck3_path.clone()),
            ..HomeTheme::default()
        };
        assert!(!finish_home_theme_load(old_load, stale_ck3));

        // The latest Stellaris response replaces the immediate local default.
        let fresh_stellaris = HomeTheme {
            background: Some(stellaris_path.clone()),
            ..HomeTheme::default()
        };
        assert!(finish_home_theme_load(new_load, fresh_stellaris));
        assert_eq!(home_theme(&stellaris).background, Some(stellaris_path));

        // Rapid round-trip: CK3 -> Stellaris -> CK3. The older Stellaris
        // request cannot replace CK3's theme when it finishes late.
        let round_a = game_with_background("round-ck3-a", "ck3", true);
        let round_b = game_with_background("round-stellaris-b", "stellaris", true);
        let key_a = theme_key(&round_a);
        let key_b = theme_key(&round_b);
        remove_test_theme_key(&key_a);
        remove_test_theme_key(&key_b);
        if let Ok(mut cache) = local_theme_cache().lock() {
            cache.remove(&key_a);
            cache.remove(&key_b);
        }
        let load_a = request_home_theme_load(&round_a).expect("round-trip CK3 load");
        let load_b = request_home_theme_load(&round_b).expect("round-trip Stellaris load");
        assert!(request_home_theme_load(&round_a).is_none());
        assert!(!finish_home_theme_load(load_b, HomeTheme {
            background: home_default_background(&round_b),
            ..HomeTheme::default()
        }));
        // The first CK3 load is stale after the switch back as well; a fresh
        // request after it finishes resolves the visible game.
        assert!(!finish_home_theme_load(load_a, HomeTheme {
            background: home_default_background(&round_a),
            ..HomeTheme::default()
        }));
        let fresh_a = request_home_theme_load(&round_a).expect("fresh CK3 load");
        assert!(finish_home_theme_load(fresh_a, HomeTheme {
            background: home_default_background(&round_a),
            ..HomeTheme::default()
        }));
        assert_eq!(home_theme(&round_a).background, home_default_background(&round_a));
        assert!(!home_theme_ready(&round_b));

        for game in [&ck3, &stellaris, &missing, &round_a, &round_b] {
            remove_test_theme_key(&theme_key(game));
            if let Ok(mut cache) = local_theme_cache().lock() {
                cache.remove(&theme_key(game));
            }
            let _ = std::fs::remove_dir_all(&game.install_root);
        }
    }
    #[test]
    fn async_game_switch_discards_stale_theme_art() {
        let game_a = test_theme_game("switch-a");
        let game_b = test_theme_game("switch-b");
        let key_a = theme_key(&game_a);
        let key_b = theme_key(&game_b);
        remove_test_theme_key(&key_a);
        remove_test_theme_key(&key_b);

        let load_a = request_home_theme_load(&game_a).expect("first game load");
        let load_b = request_home_theme_load(&game_b).expect("second game load");
        let art_a = PathBuf::from("cache/switch-a.jpg");
        let art_b = PathBuf::from("cache/switch-b.jpg");
        let theme_a = HomeTheme {
            background: Some(art_a.clone()),
            ..HomeTheme::default()
        };
        let theme_b = HomeTheme {
            background: Some(art_b.clone()),
            ..HomeTheme::default()
        };
        assert!(!finish_home_theme_load(load_a, theme_a));
        assert!(!home_theme_ready(&game_a));
        assert!(finish_home_theme_load(load_b, theme_b));
        assert_eq!(home_theme(&game_b).background, Some(art_b.clone()));
        assert!(!home_theme_ready(&game_a));

        let game_c = test_theme_game("switch-c");
        let game_d = test_theme_game("switch-d");
        let key_c = theme_key(&game_c);
        let key_d = theme_key(&game_d);
        remove_test_theme_key(&key_c);
        remove_test_theme_key(&key_d);
        let art_c = PathBuf::from("cache/switch-c.jpg");
        theme_cache().lock().unwrap().insert(
            key_c.clone(),
            HomeTheme {
                background: Some(art_c.clone()),
                ..HomeTheme::default()
            },
        );
        assert!(request_home_theme_load(&game_c).is_none());
        let load_d = request_home_theme_load(&game_d).expect("switched game load");
        assert!(request_home_theme_load(&game_c).is_none());
        let stale_d = HomeTheme {
            background: Some(PathBuf::from("cache/switch-d-stale.jpg")),
            ..HomeTheme::default()
        };
        assert!(!finish_home_theme_load(load_d, stale_d));
        assert_eq!(home_theme(&game_c).background, Some(art_c));
        assert!(!home_theme_ready(&game_d));

        remove_test_theme_key(&key_a);
        remove_test_theme_key(&key_b);
        remove_test_theme_key(&key_c);
        remove_test_theme_key(&key_d);
    }
}
