//! Semantic visual tokens for the PdxNext desktop shell.
//!
//! Colours stay constant while typography follows the user's density preset,
//! optional font size override and interface scale. The scale is applied on
//! top of the system DPI, so a 100% scale must not multiply the system
//! factor twice.

use serde::{Deserialize, Serialize};
use std::sync::RwLock;

/// Interface font family. `.SystemUIFont` follows the Windows UI font.
pub const FONT_UI: &str = ".SystemUIFont";
/// Display face used for page titles.
pub const FONT_DISPLAY: &str = ".SystemUIFont";
/// Monospace face used for logs and raw values.
pub const FONT_MONO: &str = "Cascadia Mono";

/// Density presets. `Standard` is the product default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Density {
    Compact,
    Standard,
    Loose,
}

impl Density {
    /// Parse the persisted setting; unknown values fall back to `Standard`.
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "compact" => Self::Compact,
            "loose" => Self::Loose,
            _ => Self::Standard,
        }
    }

    /// The persisted key for this preset.
    pub fn key(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Standard => "standard",
            Self::Loose => "loose",
        }
    }

    /// Body text size in DIP.
    pub fn body_size(self) -> f32 {
        match self {
            Self::Compact => 13.0,
            Self::Standard => 14.0,
            Self::Loose => 15.0,
        }
    }

    /// Row and line height in DIP.
    pub fn line_height(self) -> f32 {
        match self {
            Self::Compact => 30.0,
            Self::Standard => 36.0,
            Self::Loose => 44.0,
        }
    }
}

/// Resolved typography for the running window.
#[derive(Clone, Debug, PartialEq)]
pub struct Typography {
    /// Density preset in use.
    pub density: Density,
    /// Interface font family.
    pub font_family: String,
    /// Monospace font family.
    pub mono_family: String,
    /// Body text size in DIP after the optional override.
    pub body_size: f32,
    /// Row and line height in DIP.
    pub line_height: f32,
    /// Interface scale in percent.
    pub scale_percent: u32,
}

impl Typography {
    /// Row and line height in DIP for the resolved density.
    pub fn line_height(&self) -> f32 {
        self.line_height
    }
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            density: Density::Standard,
            font_family: FONT_UI.to_string(),
            mono_family: FONT_MONO.to_string(),
            body_size: Density::Standard.body_size(),
            line_height: Density::Standard.line_height(),
            scale_percent: 100,
        }
    }
}

impl Typography {
    /// Resolve typography from the persisted settings.
    ///
    /// `font_size` of `0` follows the density preset. The scale is clamped to
    /// a readable range and never multiplies the system DPI factor.
    #[cfg(test)]
    pub fn resolve(
        density: &str,
        font_size: u32,
        scale_percent: u32,
        font_family: &str,
    ) -> Self {
        Self::resolve_with_mono(density, font_size, scale_percent, font_family, FONT_MONO)
    }

    /// Resolve typography from the persisted settings, including the
    /// monospace family.
    ///
    /// The interface family falls back to the system UI font when it is
    /// missing; the monospace family falls back to the platform monospace
    /// default.
    pub fn resolve_with_mono(
        density: &str,
        font_size: u32,
        scale_percent: u32,
        font_family: &str,
        mono_font_family: &str,
    ) -> Self {
        let density = Density::parse(density);
        let body_size = match font_size {
            0 => density.body_size(),
            size => size.clamp(11, 22) as f32,
        };
        // The line height follows the density preset so the row rhythm stays
        // consistent; an explicit size only moves the glyphs.
        let line_height = density.line_height().max(body_size + 14.0);
        let family = font_family.trim();
        let mono = mono_font_family.trim();
        Self {
            density,
            font_family: if family.is_empty() {
                FONT_UI.to_string()
            } else {
                family.to_string()
            },
            mono_family: if mono.is_empty() {
                FONT_MONO.to_string()
            } else {
                mono.to_string()
            },
            body_size,
            line_height,
            scale_percent: scale_percent.clamp(75, 200),
        }
    }

    /// The monospace family in use.
    pub fn mono(&self) -> &str {
        &self.mono_family
    }

    /// Scale factor applied to every text size.
    pub fn scale(&self) -> f32 {
        self.scale_percent as f32 / 100.0
    }

    /// Page title size in DIP.
    pub fn title_size(&self) -> f32 {
        22.0 * self.scale()
    }

    /// Section heading size in DIP.
    pub fn section_size(&self) -> f32 {
        15.0 * self.scale()
    }

    /// Body text size in DIP.
    pub fn body(&self) -> f32 {
        self.body_size * self.scale()
    }

    /// Table text size in DIP.
    pub fn table(&self) -> f32 {
        13.0 * self.scale()
    }

    /// Button label size in DIP.
    pub fn button(&self) -> f32 {
        13.0 * self.scale()
    }

    /// Secondary helper text size in DIP.
    pub fn helper(&self) -> f32 {
        12.0 * self.scale()
    }

    /// Compact control height in DIP.
    pub fn control_height(&self) -> f32 {
        32.0 * self.scale()
    }

    /// Navigation row height in DIP.
    pub fn nav_row_height(&self) -> f32 {
        (self.density.line_height() + 2.0) * self.scale()
    }

    /// Icon size in DIP.
    pub fn icon(&self) -> f32 {
        16.0 * self.scale()
    }
}

static TYPOGRAPHY: RwLock<Option<Typography>> = RwLock::new(None);

/// The typography the shared components use.
///
/// The product shell resolves typography from the settings once at startup and
/// again whenever the user changes them, so shared components never need a
/// reference to the view.
pub fn typography() -> Typography {
    TYPOGRAPHY
        .read()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or_default()
}

/// Publish the typography used by the shared components.
pub fn set_typography(value: Typography) {
    if let Ok(mut guard) = TYPOGRAPHY.write() {
        *guard = Some(value);
    }
}

// Graphite dark palette: lifted from near-black so large surfaces read as
// layers instead of one black field. Body text stays above 12:1, muted above
// 6:1 and dim above 4.5:1 on BG.
#[allow(non_snake_case)]
pub fn BG() -> u32 { crate::ui::palette::effective().bg }
#[allow(non_snake_case)]
pub fn SIDEBAR() -> u32 { crate::ui::palette::effective().sidebar }
#[allow(non_snake_case)]
pub fn TOPBAR() -> u32 { crate::ui::palette::effective().topbar }
#[allow(non_snake_case)]
pub fn SURFACE() -> u32 { crate::ui::palette::effective().surface }
#[allow(non_snake_case)]
pub fn SURFACE_HI() -> u32 { crate::ui::palette::effective().surface_hi }
#[allow(non_snake_case)]
pub fn SURFACE_ACTIVE() -> u32 { crate::ui::palette::effective().surface_active }
#[allow(non_snake_case)]
pub fn BORDER() -> u32 { crate::ui::palette::effective().border }
#[allow(non_snake_case)]
pub fn BORDER_SOFT() -> u32 { crate::ui::palette::effective().border_soft }
#[allow(non_snake_case)]
pub fn TEXT() -> u32 { crate::ui::palette::effective().text }
#[allow(non_snake_case)]
pub fn MUTED() -> u32 { crate::ui::palette::effective().muted }
#[allow(non_snake_case)]
pub fn DIM() -> u32 { crate::ui::palette::effective().dim }
#[allow(non_snake_case)]
pub fn ACCENT() -> u32 { crate::ui::palette::effective().accent }
#[allow(non_snake_case)]
pub fn ACCENT_HOVER() -> u32 { crate::ui::palette::effective().accent_hover }
#[allow(non_snake_case)]
pub fn ACCENT_SOFT() -> u32 { crate::ui::palette::effective().accent_soft }
#[allow(non_snake_case)]
pub fn GOLD() -> u32 { crate::ui::palette::effective().gold }
#[allow(non_snake_case)]
pub fn GOLD_SOFT() -> u32 { crate::ui::palette::effective().gold_soft }
#[allow(non_snake_case)]
pub fn TEAL() -> u32 { crate::ui::palette::effective().teal }
#[allow(non_snake_case)]
pub fn BLUE() -> u32 { crate::ui::palette::effective().blue }
#[allow(non_snake_case)]
pub fn BLUE_SOFT() -> u32 { crate::ui::palette::effective().blue_soft }
#[allow(non_snake_case)]
pub fn GREEN() -> u32 { crate::ui::palette::effective().green }
#[allow(non_snake_case)]
pub fn GREEN_SOFT() -> u32 { crate::ui::palette::effective().green_soft }
#[allow(non_snake_case)]
pub fn RED() -> u32 { crate::ui::palette::effective().red }
#[allow(non_snake_case)]
pub fn RED_SOFT() -> u32 { crate::ui::palette::effective().red_soft }
#[allow(non_snake_case)]
pub fn PURPLE() -> u32 { crate::ui::palette::effective().purple }
#[allow(non_snake_case)]
pub fn PURPLE_SOFT() -> u32 { crate::ui::palette::effective().purple_soft }
#[allow(non_snake_case)]
pub fn SELECTED() -> u32 { crate::ui::palette::effective().selected }

// Overlay, scrim, glass and Home primary-action tokens so pages never embed
// raw hex color literals (`UI-SPEC 0.2`).
#[allow(non_snake_case)]
pub const fn MODAL_BACKDROP() -> u32 { 0x0508_0DCC }
#[allow(dead_code)]
#[allow(non_snake_case)]
pub const fn SCRIM_LIGHT() -> u32 { 0x0000_0033 }
#[allow(non_snake_case)]
pub const fn SCRIM_SOFT() -> u32 { 0x0000_0044 }
#[allow(non_snake_case)]
pub const fn SCRIM_MEDIUM() -> u32 { 0x0000_0066 }
#[allow(non_snake_case)]
pub const fn SCRIM_STRONG() -> u32 { 0x0000_0080 }
#[allow(non_snake_case)]
pub const fn SCRIM_HEAVY() -> u32 { 0x0000_00B8 }
#[allow(non_snake_case)]
pub const fn SCRIM_OPAQUE() -> u32 { 0x0000_00C0 }
#[allow(non_snake_case)]
pub const fn GLASS_SURFACE() -> u32 { 0x0E10_14B8 }
#[allow(non_snake_case)]
pub const fn GLASS_SURFACE_SOFT() -> u32 { 0x0E10_14A6 }
#[allow(non_snake_case)]
pub const fn GLASS_BORDER() -> u32 { 0xFFFF_FF24 }
#[allow(non_snake_case)]
pub const fn OVERLAY_HOVER() -> u32 { 0xFFFF_FF14 }
#[allow(non_snake_case)]
pub const fn OVERLAY_ACTIVE() -> u32 { 0xFFFF_FF1E }
#[allow(non_snake_case)]
pub const fn ON_DARK() -> u32 { 0xFFFF_FFFF >> 8 }
#[allow(non_snake_case)]
pub const fn HOME_PRIMARY_BG() -> u32 { 0xF6F7_F9 }
#[allow(non_snake_case)]
pub const fn HOME_PRIMARY_HOVER() -> u32 { 0xE7E9_ED }
#[allow(non_snake_case)]
pub const fn HOME_PRIMARY_ACTIVE() -> u32 { 0xD7DB_E1 }

// Ink used on light Home artwork. The shell picks these instead of the
// near-white text tokens when the backdrop is bright, so navigation stays
// readable without a dark plate behind it.
