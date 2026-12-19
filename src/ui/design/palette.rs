//! Runtime semantic palette: system / light / dark / custom.
//!
//! Pages must read [`effective`] (or a `Palette` handed down by the shell)
//! instead of hard-coded colour values. Built-in palettes are theme
//! resources here; custom themes are user data stored by the settings line.
//! Preview is transactional: [`preview`] shows a candidate, and either
//! [`commit_preview`] or [`cancel_preview`] ends it, so cancelling always
//! restores the previous palette.

use std::sync::{OnceLock, RwLock};

use gpui_kit::gpui;

/// Selected appearance source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    System,
    Light,
    Dark,
    Custom,
}

impl Appearance {
    pub fn parse(value: &str) -> Self {
        match value {
            "light" => Self::Light,
            "dark" => Self::Dark,
            "custom" => Self::Custom,
            _ => Self::System,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Custom => "custom",
        }
    }
}

/// Semantic colours (0xRRGGBBAA).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    pub bg: u32,
    pub sidebar: u32,
    pub topbar: u32,
    pub surface: u32,
    pub surface_hi: u32,
    pub surface_active: u32,
    pub selected: u32,
    pub border: u32,
    pub border_soft: u32,
    pub text: u32,
    pub muted: u32,
    pub dim: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_soft: u32,
    pub gold: u32,
    pub gold_soft: u32,
    pub teal: u32,
    pub teal_soft: u32,
    pub blue: u32,
    pub blue_soft: u32,
    pub green: u32,
    pub green_soft: u32,
    pub red: u32,
    pub red_soft: u32,
    pub purple: u32,
    pub purple_soft: u32,
    pub overlay: u32,
    pub on_light: u32,
    pub on_light_muted: u32,
}

impl Palette {
    /// The current graphite product palette (literal theme resources).
    pub fn dark() -> Self {
        Self {
            bg: 0x25272C,
            sidebar: 0x2B2D33,
            topbar: 0x282A30,
            surface: 0x32353C,
            surface_hi: 0x3A3D45,
            surface_active: 0x42454E,
            selected: 0x3A3D4A,
            border: 0x4A4D57,
            border_soft: 0x393C44,
            text: 0xF4F5F7,
            muted: 0xB4B7C0,
            dim: 0x8A8E98,
            accent: 0x6F7BDD,
            accent_hover: 0x8490EB,
            accent_soft: 0x343850,
            gold: 0xA9AFCB,
            gold_soft: 0x34313A,
            teal: 0x70B8AB,
            teal_soft: 0x2A3D3A,
            blue: 0x6F7BDD,
            blue_soft: 0x343850,
            green: 0x73C991,
            green_soft: 0x2A4034,
            red: 0xE5787F,
            red_soft: 0x472B30,
            purple: 0x9B8EE0,
            purple_soft: 0x3A3550,
            overlay: 0x000000,
            on_light: 0x14151A,
            on_light_muted: 0x3A3C45,
        }
    }

    /// Light counterpart with the same semantics and accent identity.
    pub fn light() -> Self {
        Self {
            bg: 0xF4F5F7FF,
            sidebar: 0xECEEF2FF,
            topbar: 0xFAFBFCFF,
            surface: 0xFFFFFFFF,
            surface_hi: 0xE7E9EEFF,
            surface_active: 0xDDE0E6FF,
            selected: 0xF3E7CCFF,
            border: 0xCBD0D8FF,
            border_soft: 0xDDE1E7FF,
            text: 0x14151AFF,
            muted: 0x4A4D57FF,
            dim: 0x6B6F79FF,
            accent: 0x9A6B12FF,
            accent_hover: 0x7A5207FF,
            accent_soft: 0xF6ECD8FF,
            gold: 0x8A6414FF,
            gold_soft: 0xF3E9D4FF,
            teal: 0x1F6F63FF,
            teal_soft: 0xDDF1EDFF,
            blue: 0x2E5FBFFF,
            blue_soft: 0xE2EAF8FF,
            green: 0x1F6F3DFF,
            green_soft: 0xDFF1E6FF,
            red: 0xB42318FF,
            red_soft: 0xFBE7E4FF,
            purple: 0x5B4AA8FF,
            purple_soft: 0xECE8F7FF,
            overlay: 0x000000FF,
            on_light: 0x14151AFF,
            on_light_muted: 0x3A3C45FF,
        }
    }

    /// Whether light text is needed on this background.
    pub fn prefers_light_text(&self) -> bool {
        contrast_ratio(self.text, self.bg) >= contrast_ratio(0xFFFFFFFF, self.bg)
    }

    /// Apply `token -> #hex` custom theme entries. Unknown tokens are ignored;
    /// returns how many were applied.
    pub fn apply_tokens(&mut self, tokens: &[(String, String)]) -> usize {
        let mut applied = 0;
        for (token, value) in tokens {
            let Some(color) = parse_hex_color(value) else {
                continue;
            };
            let slot = match token.to_ascii_lowercase().as_str() {
                "bg" => &mut self.bg,
                "sidebar" => &mut self.sidebar,
                "topbar" => &mut self.topbar,
                "surface" => &mut self.surface,
                "surface_hi" => &mut self.surface_hi,
                "surface_active" => &mut self.surface_active,
                "selected" => &mut self.selected,
                "border" => &mut self.border,
                "border_soft" => &mut self.border_soft,
                "text" => &mut self.text,
                "muted" => &mut self.muted,
                "dim" => &mut self.dim,
                "accent" => &mut self.accent,
                "accent_hover" => &mut self.accent_hover,
                "accent_soft" => &mut self.accent_soft,
                "gold" => &mut self.gold,
                "gold_soft" => &mut self.gold_soft,
                "teal" => &mut self.teal,
                "teal_soft" => &mut self.teal_soft,
                "blue" => &mut self.blue,
                "blue_soft" => &mut self.blue_soft,
                "green" => &mut self.green,
                "green_soft" => &mut self.green_soft,
                "red" => &mut self.red,
                "red_soft" => &mut self.red_soft,
                "purple" => &mut self.purple,
                "purple_soft" => &mut self.purple_soft,
                "overlay" => &mut self.overlay,
                "on_light" => &mut self.on_light,
                "on_light_muted" => &mut self.on_light_muted,
                _ => continue,
            };
            *slot = color;
            applied += 1;
        }
        applied
    }
}

/// Parse `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa` into `0xRRGGBBAA`.
pub fn parse_hex_color(value: &str) -> Option<u32> {
    let hex = value.trim().strip_prefix('#')?;
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |index: usize| u32::from_str_radix(&hex[index..index + 1], 16).ok();
    let pair = |index: usize| u32::from_str_radix(&hex[index..index + 2], 16).ok();
    let (red, green, blue, alpha) = match hex.len() {
        3 | 4 => (
            digit(0)? * 17,
            digit(1)? * 17,
            digit(2)? * 17,
            if hex.len() == 4 { digit(3)? * 17 } else { 255 },
        ),
        6 => (pair(0)?, pair(2)?, pair(4)?, 255),
        8 => (pair(0)?, pair(2)?, pair(4)?, pair(6)?),
        _ => return None,
    };
    Some((red << 24) | (green << 16) | (blue << 8) | alpha)
}

struct State {
    appearance: Appearance,
    system_light: bool,
    custom: Option<Palette>,
    preview: Option<Palette>,
    /// Bumped on every mutation so the shell can push Kit exactly once.
    generation: u64,
}

fn state() -> &'static RwLock<State> {
    static STATE: OnceLock<RwLock<State>> = OnceLock::new();
    STATE.get_or_init(|| {
        RwLock::new(State {
            appearance: Appearance::System,
            system_light: false,
            custom: None,
            preview: None,
            generation: 0,
        })
    })
}

/// Monotonic identity of the current palette state.
pub fn generation() -> u64 {
    state()
        .read()
        .unwrap_or_else(|error| error.into_inner())
        .generation
}

/// Palette currently shown (preview wins over the saved choice).
pub fn effective() -> Palette {
    let state = state().read().unwrap_or_else(|error| error.into_inner());
    if let Some(preview) = state.preview.clone() {
        return preview;
    }
    base(&state)
}

fn base(state: &State) -> Palette {
    match state.appearance {
        Appearance::Light => Palette::light(),
        Appearance::Dark => Palette::dark(),
        Appearance::Custom => state.custom.clone().unwrap_or_else(Palette::dark),
        Appearance::System => {
            if state.system_light {
                Palette::light()
            } else {
                Palette::dark()
            }
        }
    }
}

/// Select the appearance source (persisted by the settings line).
pub fn set_appearance(appearance: Appearance) {
    let mut state = state().write().unwrap_or_else(|error| error.into_inner());
    state.appearance = appearance;
    state.generation = state.generation.wrapping_add(1);
}

pub fn appearance() -> Appearance {
    state().read().unwrap_or_else(|error| error.into_inner()).appearance
}

/// Feed the Windows light/dark state while in `System` mode.
pub fn set_system_light(light: bool) {
    let mut state = state().write().unwrap_or_else(|error| error.into_inner());
    state.system_light = light;
    state.generation = state.generation.wrapping_add(1);
}

/// Install or clear the user's custom palette.
pub fn set_custom(palette: Option<Palette>) {
    let mut state = state().write().unwrap_or_else(|error| error.into_inner());
    state.custom = palette;
    state.generation = state.generation.wrapping_add(1);
}

/// Show a candidate palette without saving it.
pub fn preview(palette: Palette) {
    let mut state = state().write().unwrap_or_else(|error| error.into_inner());
    state.preview = Some(palette);
    state.generation = state.generation.wrapping_add(1);
}

/// Keep the previewed palette as the custom theme.
pub fn commit_preview() {
    let mut state = state().write().unwrap_or_else(|error| error.into_inner());
    if let Some(palette) = state.preview.take() {
        state.custom = Some(palette);
        state.appearance = Appearance::Custom;
        state.generation = state.generation.wrapping_add(1);
    }
}

/// Drop the preview; the previous palette is shown again.
pub fn cancel_preview() {
    let mut state = state().write().unwrap_or_else(|error| error.into_inner());
    if state.preview.take().is_some() {
        state.generation = state.generation.wrapping_add(1);
    }
}

/// Push the effective palette into the shared Kit component theme.
///
/// Kit keeps its own global theme for official controls; the shell calls this
/// whenever [`generation`] changes so a preview, cancel, appearance switch or
/// Windows follow repaints official widgets together with the product UI.
pub fn apply_kit_theme(cx: &mut gpui::App) {
    let palette = effective();
    let mode = if luminance(palette.bg) > 0.5 {
        gpui_kit::component::ThemeMode::Light
    } else {
        gpui_kit::component::ThemeMode::Dark
    };
    gpui_kit::component::Theme::change(mode, None, cx);
    let color = |value: u32| gpui::Hsla::from(gpui::rgb(value));
    gpui_kit::component::Theme::update(cx, |theme| {
        let colors = &mut theme.colors;
        colors.background = color(palette.bg);
        colors.foreground = color(palette.text);
        colors.border = color(palette.border);
        colors.accent = color(palette.accent_soft);
        colors.accent_foreground = color(palette.text);
        colors.muted = color(palette.surface);
        colors.muted_foreground = color(palette.muted);
        colors.primary = color(palette.accent);
        colors.primary_foreground = color(palette.bg);
        colors.primary_hover = color(palette.accent_hover);
        colors.primary_active = color(palette.accent_hover);
        colors.secondary = color(palette.surface);
        colors.secondary_foreground = color(palette.text);
        colors.secondary_hover = color(palette.surface_hi);
        colors.secondary_active = color(palette.surface_active);
        colors.button = color(palette.surface);
        colors.button_foreground = color(palette.text);
        colors.button_hover = color(palette.surface_hi);
        colors.button_active = color(palette.surface_active);
        colors.input = color(palette.surface);
        colors.popover = color(palette.surface);
        colors.popover_foreground = color(palette.text);
        colors.sidebar = color(palette.sidebar);
        colors.sidebar_foreground = color(palette.text);
        colors.sidebar_border = color(palette.border_soft);
        colors.title_bar = color(palette.topbar);
        colors.title_bar_border = color(palette.border_soft);
        colors.status_bar = color(palette.surface);
        colors.status_bar_border = color(palette.border_soft);
        colors.selection = color(palette.selected);
        colors.link = color(palette.blue);
        colors.link_hover = color(palette.blue);
        colors.danger = color(palette.red);
        colors.success = color(palette.green);
        colors.warning = color(palette.gold);
        colors.info = color(palette.blue);
        colors.overlay = color(palette.overlay);
        colors.ring = color(palette.accent);
        colors.caret = color(palette.accent);
        colors.switch = color(palette.surface_hi);
        colors.switch_thumb = color(palette.text);
        colors.progress_bar = color(palette.accent);
        colors.slider_bar = color(palette.accent);
        colors.slider_thumb = color(palette.text);
        colors.scrollbar = color(palette.bg);
        colors.scrollbar_thumb = color(palette.border);
        colors.scrollbar_thumb_hover = color(palette.muted);
        colors.table = color(palette.bg);
        colors.table_even = color(palette.surface);
        colors.table_head = color(palette.surface);
        colors.table_head_foreground = color(palette.muted);
        colors.table_hover = color(palette.surface_hi);
        colors.table_active = color(palette.selected);
        colors.table_row_border = color(palette.border_soft);
        colors.tab = color(palette.surface);
        colors.tab_active = color(palette.selected);
        colors.tab_active_foreground = color(palette.text);
        colors.tab_foreground = color(palette.muted);
        colors.tab_bar = color(palette.bg);
        colors.tab_bar_segmented = color(palette.surface);
    });
}

/// WCAG relative luminance of an 0xRRGGBBAA colour.
pub fn luminance(color: u32) -> f32 {
    let channel = |value: u32| {
        let scaled = (value & 0xFF) as f32 / 255.0;
        if scaled <= 0.03928 {
            scaled / 12.92
        } else {
            ((scaled + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color >> 24)
        + 0.7152 * channel(color >> 16)
        + 0.0722 * channel(color >> 8)
}

/// WCAG contrast ratio between two opaque colours.
pub fn contrast_ratio(left: u32, right: u32) -> f32 {
    let (a, b) = (luminance(left), luminance(right));
    let (high, low) = if a > b { (a, b) } else { (b, a) };
    (high + 0.05) / (low + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_builtin_palettes_meet_body_contrast() {
        for palette in [Palette::dark(), Palette::light()] {
            assert!(contrast_ratio(palette.text, palette.bg) >= 4.5);
            assert!(contrast_ratio(palette.text, palette.surface) >= 4.5);
            assert!(contrast_ratio(palette.muted, palette.bg) >= 3.0);
        }
    }

    #[test]
    fn preview_rolls_back_and_commit_keeps_the_choice() {
        let original = effective();
        let candidate = Palette::light();
        preview(candidate.clone());
        assert_eq!(effective(), candidate);
        cancel_preview();
        assert_eq!(effective(), original);
        preview(candidate.clone());
        commit_preview();
        assert_eq!(effective(), candidate);
        assert_eq!(appearance(), Appearance::Custom);
        // Leave the global state as the product default for other tests.
        set_appearance(Appearance::System);
        set_system_light(false);
        set_custom(None);
    }

    #[test]
    fn system_mode_follows_the_windows_flag() {
        set_appearance(Appearance::System);
        set_system_light(true);
        assert_eq!(effective(), Palette::light());
        set_system_light(false);
        assert_eq!(effective(), Palette::dark());
    }
}
