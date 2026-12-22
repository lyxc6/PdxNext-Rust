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

/// Semantic colours (0x00RRGGBB).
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
            gold: 0xE5B84B,
            gold_soft: 0x423822,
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

    /// Light counterpart with neutral cool greys and matching indigo accent.
    pub fn light() -> Self {
        Self {
            bg: 0xF6F7F9,
            sidebar: 0xEFF1F4,
            topbar: 0xF8F9FB,
            surface: 0xFFFFFF,
            surface_hi: 0xECEEF2,
            surface_active: 0xE2E5EB,
            selected: 0xE6E9FB,
            border: 0xD0D5DD,
            border_soft: 0xE3E6EC,
            text: 0x181A20,
            muted: 0x555B66,
            dim: 0x8A909C,
            accent: 0x4F5BD5,
            accent_hover: 0x3F4BC0,
            accent_soft: 0xEAEFFB,
            gold: 0x9A6B12,
            gold_soft: 0xFBF3DF,
            teal: 0x1F6F63,
            teal_soft: 0xDDF1ED,
            blue: 0x2E5FBF,
            blue_soft: 0xE2EAF8,
            green: 0x1F6F3D,
            green_soft: 0xDFF1E6,
            red: 0xB42318,
            red_soft: 0xFBE7E4,
            purple: 0x5B4AA8,
            purple_soft: 0xECE8F7,
            overlay: 0x000000,
            on_light: 0x14151A,
            on_light_muted: 0x3A3C45,
        }
    }

    /// Whether light text is needed on this background.
    pub fn prefers_light_text(&self) -> bool {
        contrast_ratio(self.text, self.bg) >= contrast_ratio(0xFFFFFF, self.bg)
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

/// Parse `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa` into `0x00RRGGBB`.
pub fn parse_hex_color(value: &str) -> Option<u32> {
    let hex = value.trim().strip_prefix('#')?;
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |index: usize| u32::from_str_radix(&hex[index..index + 1], 16).ok();
    let pair = |index: usize| u32::from_str_radix(&hex[index..index + 2], 16).ok();
    let (red, green, blue) = match hex.len() {
        3 | 4 => (digit(0)? * 17, digit(1)? * 17, digit(2)? * 17),
        6 | 8 => (pair(0)?, pair(2)?, pair(4)?),
        _ => return None,
    };
    Some((red << 16) | (green << 8) | blue)
}

struct State {
    appearance: Appearance,
    system_light: bool,
    custom: Option<Palette>,
    preview: Option<Palette>,
    accent_override: Option<u32>,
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
            accent_override: None,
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
    let mut palette = match state.appearance {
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
    };
    if let Some(accent) = state.accent_override {
        apply_accent_override(&mut palette, accent);
    }
    palette
}

fn mix(left: u32, right: u32, amount: f32) -> u32 {
    let amount = amount.clamp(0.0, 1.0);
    let channel = |shift: u32| {
        let left = ((left >> shift) & 0xFF) as f32;
        let right = ((right >> shift) & 0xFF) as f32;
        ((left + (right - left) * amount).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

fn apply_accent_override(palette: &mut Palette, accent: u32) {
    palette.accent = accent & 0x00FF_FFFF;
    palette.accent_hover = mix(palette.accent, palette.text, 0.18);
    palette.accent_soft = mix(palette.accent, palette.bg, 0.75);
}

/// Known per-game accent RGB colours, shared by the Home artwork and the global
/// accent setting so a game keeps one consistent identity across the shell.
pub fn game_accent_rgb(game_id: &str) -> Option<u32> {
    match game_id {
        "victoria3" => Some(0xE9C58A),
        "cities_skylines" => Some(0x4FD2E0),
        "cities_skylines_2" => Some(0x86C7F5),
        "ck3" => Some(0xE8C06A),
        "hoi4" => Some(0xB9C7D6),
        "stellaris" => Some(0x7FD4C6),
        _ => None,
    }
}

/// Resolve the global accent override for the current settings, game and
/// appearance. Custom themes keep their own accent while following the game,
/// while an explicit custom accent overrides every appearance.
pub fn resolve_accent_override(
    settings: &crate::settings::AppSettings,
    active_game_id: Option<&str>,
    appearance: Appearance,
) -> Option<u32> {
    if settings.accent_mode == "custom" {
        return parse_hex_color(&settings.accent_color);
    }
    if appearance == Appearance::Custom {
        return None;
    }
    active_game_id.and_then(game_accent_rgb)
}

/// Apply an optional `0x00RRGGBB` accent override globally.
pub fn set_accent_override(accent: Option<u32>) -> bool {
    let mut state = state().write().unwrap_or_else(|error| error.into_inner());
    let next = accent.map(|value| value & 0x00FF_FFFF);
    if state.accent_override != next {
        state.accent_override = next;
        state.generation = state.generation.wrapping_add(1);
        true
    } else {
        false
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
    let is_light = luminance(palette.bg) > 0.5;
    let mode = if is_light {
        gpui_kit::component::ThemeMode::Light
    } else {
        gpui_kit::component::ThemeMode::Dark
    };
    let on_accent = if contrast_ratio(0xFFFFFF, palette.accent)
        >= contrast_ratio(0x14151A, palette.accent)
    {
        0xFFFFFF
    } else {
        0x14151A
    };
    let switch_track = if is_light { 0xCBD0D8 } else { palette.surface_hi };
    let control_thumb = if is_light { 0xFFFFFF } else { palette.text };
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
        colors.primary_foreground = color(on_accent);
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
        colors.overlay = color(palette.overlay).opacity(if palette.prefers_light_text() {
            0.42
        } else {
            0.28
        });
        colors.ring = color(palette.accent);
        colors.caret = color(palette.accent);
        colors.switch = color(switch_track);
        colors.switch_thumb = color(control_thumb);
        colors.progress_bar = color(palette.accent);
        colors.slider_bar = color(palette.accent);
        colors.slider_thumb = color(control_thumb);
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

/// WCAG relative luminance of an 0x00RRGGBB colour.
pub fn luminance(color: u32) -> f32 {
    let channel = |value: u32| {
        let scaled = (value & 0xFF) as f32 / 255.0;
        if scaled <= 0.03928 {
            scaled / 12.92
        } else {
            ((scaled + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color >> 16)
        + 0.7152 * channel(color >> 8)
        + 0.0722 * channel(color)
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
    use std::sync::Mutex;

    static PALETTE_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn lock_palette_state() -> std::sync::MutexGuard<'static, ()> {
        PALETTE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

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
        let _guard = lock_palette_state();
        set_accent_override(None);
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
        let _guard = lock_palette_state();
        set_accent_override(None);
        set_appearance(Appearance::System);
        set_system_light(true);
        assert_eq!(effective(), Palette::light());
        set_system_light(false);
        assert_eq!(effective(), Palette::dark());
    }

    #[test]
    fn game_accents_share_the_home_mapping_and_resolution_rules() {
        assert_eq!(game_accent_rgb("ck3"), Some(0xE8C06A));
        assert_eq!(game_accent_rgb("hoi4"), Some(0xB9C7D6));
        assert_eq!(game_accent_rgb("unknown"), None);

        let mut settings = crate::settings::AppSettings::default();
        assert_eq!(settings.accent_mode, "follow_game");
        assert_eq!(
            resolve_accent_override(&settings, Some("stellaris"), Appearance::Dark),
            Some(0x7FD4C6)
        );
        assert_eq!(
            resolve_accent_override(&settings, Some("stellaris"), Appearance::Custom),
            None
        );
        assert_eq!(resolve_accent_override(&settings, None, Appearance::Dark), None);

        settings.accent_mode = "custom".to_string();
        settings.accent_color = "#E9B44C".to_string();
        assert_eq!(
            resolve_accent_override(&settings, Some("stellaris"), Appearance::Custom),
            Some(0xE9B44C)
        );
    }

    #[test]
    fn accent_override_updates_effective_palette_and_derived_tokens() {
        let _guard = lock_palette_state();
        set_accent_override(None);
        set_appearance(Appearance::Dark);
        set_custom(None);
        assert!(set_accent_override(Some(0xFF8800)));
        let palette = effective();
        assert_eq!(palette.accent, 0xFF8800);
        assert_ne!(palette.accent_hover, 0xFF8800);
        assert_ne!(palette.accent_soft, 0xFF8800);

        let custom = Palette {
            accent: 0x112233,
            ..Palette::dark()
        };
        set_custom(Some(custom));
        set_appearance(Appearance::Custom);
        assert_eq!(effective().accent, 0xFF8800);
        assert!(set_accent_override(None));
        assert_eq!(effective().accent, 0x112233);
        assert!(!set_accent_override(None));

        set_appearance(Appearance::System);
        set_custom(None);
        set_system_light(false);
    }
}
