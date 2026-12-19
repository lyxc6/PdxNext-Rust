//! Typography preferences: density presets, size overrides, scale and fonts.
//!
//! The rules live here so the settings page, the persistence layer and the
//! tests agree on one answer. The window layer only renders what this module
//! resolves.

use crate::ui::theme::Density;

/// The virtual family GPUI resolves to the platform UI font.
pub const SYSTEM_UI_FONT: &str = ".SystemUIFont";

/// Density keys the settings file accepts.
pub const DENSITIES: [&str; 3] = ["compact", "standard", "loose"];

/// Normalized density key. Unknown values fall back to `standard`.
pub fn normalize_density(value: &str) -> String {
    Density::parse(value).key().to_string()
}

/// Normalized body size override in DIP.
///
/// `0` follows the density preset. A value outside 11–22 DIP is treated as
/// "follow the density", so a hand-edited settings file cannot produce
/// unreadable text.
pub fn normalize_font_size(value: u32) -> u32 {
    if (11..=22).contains(&value) {
        value
    } else {
        0
    }
}

/// Normalized interface scale in percent.
pub fn normalize_scale(value: u32) -> u32 {
    value.clamp(75, 200)
}

/// Trimmed family name. An empty value falls back to `fallback`.
pub fn normalize_family(value: &str, fallback: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Whether a family can be used on this machine.
///
/// Virtual families (`.SystemUIFont`) always resolve. An empty `installed`
/// list means the machine fonts were not enumerated, so the requested family
/// is kept and GPUI resolves it at layout time.
pub fn family_installed(name: &str, installed: &[String]) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with('.') {
        return true;
    }
    if installed.is_empty() {
        return true;
    }
    installed
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(trimmed))
}

/// The interface family to render with.
///
/// A family this machine does not have falls back to the system UI font, so a
/// settings file copied between machines cannot leave the window blank.
pub fn resolve_family(requested: &str, installed: &[String]) -> String {
    resolve_family_or(requested, installed, SYSTEM_UI_FONT)
}

/// The interface family to render with, falling back to `fallback`.
pub fn resolve_family_or(requested: &str, installed: &[String], fallback: &str) -> String {
    let trimmed = requested.trim();
    if family_installed(trimmed, installed) {
        trimmed.to_string()
    } else {
        fallback.to_string()
    }
}

/// The monospace family to render with.
///
/// An empty family means "follow the platform monospace default", and a
/// family this machine does not have falls back to the same default, so the
/// setting never leaves the window without a monospace face.
pub fn resolve_mono_family(requested: &str, installed: &[String]) -> String {
    let trimmed = requested.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if family_installed(trimmed, installed) {
        return trimmed.to_string();
    }
    String::new()
}

/// Body text size in DIP for a density and an optional override.
pub fn body_size(density: &str, font_size: u32) -> f32 {
    let density = Density::parse(density);
    match normalize_font_size(font_size) {
        0 => density.body_size(),
        size => size as f32,
    }
}

/// Row and line height in DIP for a density and an optional override.
pub fn line_height(density: &str, font_size: u32) -> f32 {
    let density = Density::parse(density);
    density.line_height().max(body_size(density.key(), font_size) + 14.0)
}

/// Scale factor for a percentage.
pub fn scale_factor(percent: u32) -> f32 {
    normalize_scale(percent) as f32 / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn density_size_and_scale_normalize_to_supported_ranges() {
        assert_eq!(normalize_density("compact"), "compact");
        assert_eq!(normalize_density("loose"), "loose");
        assert_eq!(normalize_density("Standard"), "standard");
        assert_eq!(normalize_density("huge"), "standard");
        assert_eq!(normalize_density(""), "standard");

        assert_eq!(normalize_font_size(0), 0);
        assert_eq!(normalize_font_size(14), 14);
        assert_eq!(normalize_font_size(22), 22);
        assert_eq!(normalize_font_size(10), 0);
        assert_eq!(normalize_font_size(64), 0);

        assert_eq!(normalize_scale(100), 100);
        assert_eq!(normalize_scale(0), 75);
        assert_eq!(normalize_scale(400), 200);
    }

    #[test]
    fn density_drives_body_size_and_line_height() {
        assert_eq!(body_size("compact", 0), 13.0);
        assert_eq!(body_size("standard", 0), 14.0);
        assert_eq!(body_size("loose", 0), 15.0);
        assert_eq!(body_size("standard", 18), 18.0);
        assert_eq!(line_height("compact", 0), 30.0);
        assert_eq!(line_height("standard", 0), 36.0);
        assert_eq!(line_height("loose", 0), 44.0);
        // A large override keeps the row tall enough for its glyphs.
        assert_eq!(line_height("compact", 22), 36.0);
    }

    #[test]
    fn missing_font_families_fall_back_instead_of_breaking_the_window() {
        let installed = vec![
            "Segoe UI".to_string(),
            "Consolas".to_string(),
            crate::ui::theme::FONT_MONO.to_string(),
        ];
        assert_eq!(resolve_family("Segoe UI", &installed), "Segoe UI");
        assert_eq!(resolve_family("segoe ui", &installed), "segoe ui");
        assert_eq!(resolve_family("Nonexistent Face", &installed), SYSTEM_UI_FONT);
        assert_eq!(resolve_family("", &installed), SYSTEM_UI_FONT);
        assert_eq!(resolve_family(".SystemUIFont", &installed), ".SystemUIFont");
        // The monospace face follows the platform default unless the user
        // picks one this machine has.
        assert_eq!(resolve_mono_family("", &installed), "");
        assert_eq!(resolve_mono_family("Nonexistent Mono", &installed), "");
        assert_eq!(
            resolve_mono_family("Consolas", &installed),
            "Consolas"
        );
        // Without an installed list the user's choice is kept.
        assert_eq!(resolve_family("Anything", &[]), "Anything");
    }
}
