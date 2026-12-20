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
    let mut colors = BTreeMap::new();
    for token in ThemeToken::ALL {
        colors.insert(token.key().to_string(), token.color(theme).to_string());
    }
    palette_from_theme(&colors)
}

/// Rebuild the full runtime palette from the seven user colours.
///
/// Startup has only a decoded `CustomTheme` and no `gpui::Window`, so this
/// pure function is the single conversion path shared by live editing and
/// restart restoration. Unknown tokens are ignored and missing ones fall back
/// to the same editor defaults, keeping both paths byte-identical.
pub(crate) fn palette_from_theme(colors: &BTreeMap<String, String>) -> palette::Palette {
    let color = |token: ThemeToken| {
        colors
            .get(token.key())
            .and_then(|value| parse_theme_color(value))
            .unwrap_or_else(|| parse_theme_color(token.fallback()).unwrap_or(0))
    };
    let background = color(ThemeToken::Background);
    let sidebar = color(ThemeToken::Sidebar);
    let card = color(ThemeToken::Card);
    let text = color(ThemeToken::Text);
    let muted = color(ThemeToken::SecondaryText);
    let accent = color(ThemeToken::Accent);
    let border = color(ThemeToken::Border);
    // Pick the base from the real background so untouched semantic colours
    // (status colours, ink on light artwork) match the theme's brightness.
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
        4.5,
    );
    check(
        ("次要文字 / 卡片", "Secondary text / card"),
        color(ThemeToken::SecondaryText),
        color(ThemeToken::Card),
        4.5,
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

/// Trim and canonicalize the editor draft before it is written.
///
/// Every one of the seven editable colours must parse; an invalid value is
/// rejected instead of being silently written or dropped. Stored colours are
/// normalized to lowercase `#rrggbb`, and the theme mode follows the chosen
/// background brightness.
pub(super) fn normalize_theme_draft(
    mut draft: CustomTheme,
    lang: Lang,
) -> Result<CustomTheme, String> {
    draft.name = draft.name.trim().to_string();
    if draft.name.is_empty() {
        return Err(pick(lang, "主题名称不能为空", "The theme needs a name").to_string());
    }
    for token in ThemeToken::ALL {
        let value = token.color(&draft).to_string();
        let Some(color) = parse_theme_color(&value) else {
            return Err(
                pick(lang, "颜色无效，需为 #hex 格式", "Invalid colour; use #hex").to_string()
            );
        };
        token.set(&mut draft, format!("#{color:06x}"));
    }
    let background = parse_theme_color(ThemeToken::Background.color(&draft)).unwrap_or(0);
    draft.mode = if palette::luminance(opaque(background)) < 0.35 {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Ok(draft)
}

/// Save the editor draft, select it and return the refreshed snapshot.
///
/// Runs on the background executor in the app; kept pure over `ThemeRepo` so
/// the exact save path can be exercised against an isolated SQLite database.
pub(super) fn save_theme_to_repo(
    repo: &ThemeRepo,
    draft: CustomTheme,
    lang: Lang,
) -> Result<ThemeSnapshot, String> {
    let draft = normalize_theme_draft(draft, lang)?;
    let saved = repo.upsert(&draft).map_err(|error| error.to_string())?;
    if !repo
        .select(Some(saved.id.as_str()))
        .map_err(|error| error.to_string())?
    {
        return Err(pick(lang, "主题选择失败", "Could not select the theme").to_string());
    }
    theme_snapshot(
        repo,
        Some((pick(lang, "主题已保存", "Theme saved").to_string(), true)),
    )
}

/// Delete one theme and fall back to the first remaining theme, or to the
/// built-in palette when none remain.
pub(super) fn delete_theme_from_repo(
    repo: &ThemeRepo,
    id: &str,
    lang: Lang,
) -> Result<ThemeSnapshot, String> {
    repo.delete(id).map_err(|error| error.to_string())?;
    let themes = repo.list().map_err(|error| error.to_string())?;
    match themes.first() {
        Some(theme) => {
            repo.select(Some(theme.id.as_str()))
                .map_err(|error| error.to_string())?;
        }
        None => repo.clear_selection().map_err(|error| error.to_string())?,
    }
    theme_snapshot(
        repo,
        Some((pick(lang, "主题已删除", "Theme deleted").to_string(), true)),
    )
}

/// Publish a committed theme to the runtime palette.
///
/// Cancels any unsaved preview first, then installs the saved theme or clears
/// the custom palette when the last theme was deleted. An empty slot therefore
/// never keeps showing a deleted theme until restart.
pub(crate) fn publish_theme(theme: Option<&CustomTheme>) {
    palette::cancel_preview();
    match theme {
        Some(theme) => {
            palette::set_custom(Some(theme_to_palette(theme)));
            palette::set_appearance(PaletteAppearance::Custom);
        }
        None => palette::set_custom(None),
    }
}
