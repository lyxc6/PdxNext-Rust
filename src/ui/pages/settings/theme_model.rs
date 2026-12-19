//! Custom theme parsing, conversion and contrast checks.

use super::prelude::*;

/// One editable colour of a user theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum ThemeToken {
    Background,
    Sidebar,
    Card,
    Text,
    SecondaryText,
    Accent,
    Border,
}

impl ThemeToken {
    pub(super) const ALL: [Self; 7] = [
        Self::Background,
        Self::Sidebar,
        Self::Card,
        Self::Text,
        Self::SecondaryText,
        Self::Accent,
        Self::Border,
    ];

    /// Store token name, already in the lowercase form `normalize_token`
    /// accepts.
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Background => "bg",
            Self::Sidebar => "sidebar",
            Self::Card => "surface",
            Self::Text => "text",
            Self::SecondaryText => "muted",
            Self::Accent => "accent",
            Self::Border => "border",
        }
    }

    pub(super) fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::Background => pick(lang, "背景", "Background"),
            Self::Sidebar => pick(lang, "侧栏", "Sidebar"),
            Self::Card => pick(lang, "卡片", "Card"),
            Self::Text => pick(lang, "文字", "Text"),
            Self::SecondaryText => pick(lang, "次要文字", "Secondary text"),
            Self::Accent => pick(lang, "强调", "Accent"),
            Self::Border => pick(lang, "边框", "Border"),
        }
    }

    pub(super) fn fallback(self) -> &'static str {
        match self {
            Self::Background => "#1e1f24",
            Self::Sidebar => "#24252b",
            Self::Card => "#2b2d33",
            Self::Text => "#f2f3f5",
            Self::SecondaryText => "#b6b9c2",
            Self::Accent => "#7c8cf8",
            Self::Border => "#3c3f47",
        }
    }

    pub(super) fn color<'a>(self, theme: &'a CustomTheme) -> &'a str {
        theme.color(self.key()).unwrap_or(self.fallback())
    }

    pub(super) fn set(self, theme: &mut CustomTheme, value: impl Into<String>) {
        if let Ok(key) = normalize_token(self.key()) {
            theme.colors.insert(key, value.into());
        }
    }
}

/// One low-contrast pair in the theme editor.
#[derive(Clone, Copy, Debug)]
pub(super) struct ThemeContrastWarning {
    pub(super) pair: (&'static str, &'static str),
    pub(super) ratio: f32,
    pub(super) minimum: f32,
}

/// Parse a stored `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa` value into
/// `0xRRGGBB`.
pub(super) fn parse_theme_color(value: &str) -> Option<u32> {
    let normalized = normalize_color(value).ok()?;
    let hex = normalized.trim_start_matches('#');
    let rgb = match hex.len() {
        3 | 4 => {
            let mut expanded = String::with_capacity(6);
            for character in hex.chars().take(3) {
                expanded.push(character);
                expanded.push(character);
            }
            expanded
        }
        6 | 8 => hex[..6].to_string(),
        _ => return None,
    };
    u32::from_str_radix(&rgb, 16).ok()
}

/// Convert a picker colour to the lowercase hex stored by `ThemeRepo`.
pub(super) fn hsla_hex(color: gpui::Hsla) -> String {
    let rgba: gpui::Rgba = color.into();
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(rgba.r),
        channel(rgba.g),
        channel(rgba.b)
    )
}

/// Seed a picker from a stored hex value.
pub(super) fn theme_hsla(value: &str) -> gpui::Hsla {
    gpui::Hsla::from(gpui::rgb(parse_theme_color(value).unwrap_or(0)))
}

/// Add an opaque alpha channel to `0xRRGGBB`.
pub(super) fn opaque(color: u32) -> u32 {
    (color << 8) | 0xFF
}

/// Blend two `0xRRGGBB` colours.
pub(super) fn mix(left: u32, right: u32, amount: f32) -> u32 {
    let amount = amount.clamp(0.0, 1.0);
    let channel = |shift: u32| {
        let left = ((left >> shift) & 0xFF) as f32;
        let right = ((right >> shift) & 0xFF) as f32;
        ((left + (right - left) * amount).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// Map the seven user colours onto the full runtime palette.
pub(super) fn theme_to_palette(theme: &CustomTheme) -> palette::Palette {
    let color = |token: ThemeToken| parse_theme_color(token.color(theme)).unwrap_or(0);
    let background = color(ThemeToken::Background);
    let sidebar = color(ThemeToken::Sidebar);
    let card = color(ThemeToken::Card);
    let text = color(ThemeToken::Text);
    let muted = color(ThemeToken::SecondaryText);
    let accent = color(ThemeToken::Accent);
    let border = color(ThemeToken::Border);
    let mut result = if palette::luminance(opaque(background)) < 0.35 {
        palette::Palette::dark()
    } else {
        palette::Palette::light()
    };
    result.bg = opaque(background);
    result.sidebar = opaque(sidebar);
    result.surface = opaque(card);
    result.surface_hi = opaque(mix(card, text, 0.08));
    result.surface_active = opaque(mix(card, accent, 0.18));
    result.selected = opaque(mix(card, accent, 0.28));
    result.border = opaque(border);
    result.border_soft = opaque(mix(border, background, 0.35));
    result.text = opaque(text);
    result.muted = opaque(muted);
    result.dim = opaque(mix(muted, background, 0.30));
    result.accent = opaque(accent);
    result.accent_hover = opaque(mix(accent, text, 0.18));
    result.accent_soft = opaque(mix(accent, background, 0.75));
    result.topbar = opaque(sidebar);
    result
}

/// The seven semantic colours of a runtime palette, ready for `ThemeRepo`.
pub(super) fn palette_theme_colors(value: &palette::Palette) -> BTreeMap<String, String> {
    let hex = |color: u32| format!("#{:06x}", (color >> 8) & 0x00FF_FFFF);
    let mut colors = BTreeMap::new();
    for (token, color) in [
        (ThemeToken::Background, value.bg),
        (ThemeToken::Sidebar, value.sidebar),
        (ThemeToken::Card, value.surface),
        (ThemeToken::Text, value.text),
        (ThemeToken::SecondaryText, value.muted),
        (ThemeToken::Accent, value.accent),
        (ThemeToken::Border, value.border),
    ] {
        if let Ok(key) = normalize_token(token.key()) {
            colors.insert(key, hex(color));
        }
    }
    colors
}

pub(super) fn theme_mode(value: &palette::Palette) -> ThemeMode {
    if palette::luminance(value.bg) < 0.35 {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    }
}

pub(super) fn theme_contrast_warnings(theme: &CustomTheme) -> Vec<ThemeContrastWarning> {
    let color = |token: ThemeToken| parse_theme_color(token.color(theme)).unwrap_or(0);
    let background = color(ThemeToken::Background);
    let mut warnings = Vec::new();
    let mut check = |pair: (&'static str, &'static str),
                     foreground: u32,
                     background: u32,
                     minimum: f32| {
        let ratio = palette::contrast_ratio(opaque(foreground), opaque(background));
        if ratio + 0.05 < minimum {
            warnings.push(ThemeContrastWarning {
                pair,
                ratio,
                minimum,
            });
        }
    };
    check(
        ("文字 / 背景", "Text / background"),
        color(ThemeToken::Text),
        background,
        4.5,
    );
    check(
        ("文字 / 卡片", "Text / card"),
        color(ThemeToken::Text),
        color(ThemeToken::Card),
        4.5,
    );
    check(
        ("次要文字 / 背景", "Secondary text / background"),
        color(ThemeToken::SecondaryText),
        background,
        3.0,
    );
    check(
        ("强调 / 背景", "Accent / background"),
        color(ThemeToken::Accent),
        background,
        3.0,
    );
    check(
        ("边框 / 背景", "Border / background"),
        color(ThemeToken::Border),
        background,
        1.4,
    );
    warnings
}

/// A display name that does not collide with an existing theme.
pub(super) fn unique_theme_name(themes: &[CustomTheme], base: &str) -> String {
    let base = base.trim();
    let base = if base.is_empty() { "自定义主题" } else { base };
    if themes.iter().all(|theme| theme.name != base) {
        return base.to_string();
    }
    let mut index = 2u32;
    loop {
        let candidate = format!("{base} {index}");
        if themes.iter().all(|theme| theme.name != candidate) {
            return candidate;
        }
        index = index.saturating_add(1);
    }
}

/// Result of one background theme operation.
pub(super) struct ThemeSnapshot {
    pub(super) themes: Vec<CustomTheme>,
    pub(super) selected: Option<String>,
    pub(super) notice: Option<(String, bool)>,
}

pub(super) fn theme_snapshot(
    repo: &ThemeRepo,
    notice: Option<(String, bool)>,
) -> Result<ThemeSnapshot, String> {
    Ok(ThemeSnapshot {
        themes: repo.list().map_err(|error| error.to_string())?,
        selected: repo.selected_id().map_err(|error| error.to_string())?,
        notice,
    })
}
