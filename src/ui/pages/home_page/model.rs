//! Home page view state, geometry and action metadata.

use super::prelude::*;

/// UI state for the Home page's news row. Owned by `AppView` so every window
/// keeps its own carousel positions and refresh generation.
#[derive(Default)]
pub(crate) struct HomeNewsState {
    /// Width of the real Home content container: window width minus the
    /// sidebar's painted width. The shell paints the opaque title row and
    /// sidebar outside this container, so Home content centers directly here.
    pub(crate) viewport_width: f32,
    /// Window viewport height, used for vertical centering and anchored menus.
    pub(crate) viewport_height: f32,
    /// Last completed feed load. Empty until the first result arrives.
    pub(crate) feed: home_news::HomeNewsFeed,
    /// Game whose feed was loaded. Used to discard results after a game switch.
    pub(crate) game_id: Option<String>,
    /// Generation of the newest request; older results are dropped.
    pub(crate) generation: u64,
    /// Current visible card for each of the three news slots.
    pub(crate) indices: [usize; 3],
    /// Whether a pointer currently hovers each slot. Used to show arrows.
    pub(crate) hovered: [bool; 3],
    /// Whether the 2 second carousel timer is already running.
    pub(crate) ticking: bool,
    /// Whether the Home playset switcher menu is open.
    #[allow(dead_code)]
    pub(crate) playset_menu_open: bool,
    /// Whether the menu is still mounted while its exit animation runs.
    #[allow(dead_code)]
    pub(crate) playset_menu_visible: bool,
    /// Shared motion slot for the menu's enter/exit (interruptible).
    #[allow(dead_code)]
    pub(crate) playset_menu_motion: Option<motion::MotionSlot>,
    /// Bumped on every open/close so a pending unmount timer is discarded.
    #[allow(dead_code)]
    pub(crate) playset_menu_generation: u64,
    /// Window-space bounds of the playset trigger, captured during prepaint
    /// so the menu hangs from the real control instead of the pointer.
    #[allow(dead_code)]
    pub(crate) playset_trigger_bounds: Rc<Cell<Bounds<Pixels>>>,

}


/// Keyboard intent for the Home playset popover trigger.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HomePlaysetMenuKeyAction {
    Open,
    Close,
    Ignore,
}

/// Resolve the keys the Home playset trigger owns, without a window, so
/// opening, Escape and Enter/Space toggling are testable.
#[allow(dead_code)]
pub(super) fn home_playset_menu_key_action(key: &str, open: bool) -> HomePlaysetMenuKeyAction {
    match key {
        "escape" if open => HomePlaysetMenuKeyAction::Close,
        "enter" | "space" if open => HomePlaysetMenuKeyAction::Close,
        "enter" | "space" => HomePlaysetMenuKeyAction::Open,
        _ => HomePlaysetMenuKeyAction::Ignore,
    }
}

impl HomeNewsState {
    /// Open (or reopen) the popover. Returns the new generation so a pending
    /// exit unmount from the previous close can be discarded.
    #[allow(dead_code)]
    pub(super) fn open_playset_menu_state(&mut self) -> u64 {
        self.playset_menu_open = true;
        self.playset_menu_visible = true;
        self.playset_menu_generation = self.playset_menu_generation.wrapping_add(1);
        self.playset_menu_generation
    }

    /// Start closing the popover, bumping the generation. `None` means it was
    /// already closed and unmounted. The caller keeps it mounted until the
    /// exit animation finishes through [`Self::finish_close_playset_menu`].
    #[allow(dead_code)]
    pub(super) fn begin_close_playset_menu(&mut self) -> Option<u64> {
        if !self.playset_menu_open {
            return None;
        }
        self.playset_menu_open = false;
        self.playset_menu_generation = self.playset_menu_generation.wrapping_add(1);
        Some(self.playset_menu_generation)
    }

    /// Unmount only if `generation` is still current and no reopen happened.
    #[allow(dead_code)]
    pub(super) fn finish_close_playset_menu(&mut self, generation: u64) -> bool {
        if self.playset_menu_open || self.playset_menu_generation != generation {
            return false;
        }
        self.playset_menu_visible = false;
        true
    }
}

#[cfg(test)]
mod home_playset_menu_state_tests {
    use super::{home_playset_menu_key_action, HomeNewsState, HomePlaysetMenuKeyAction};

    #[test]
    fn escape_closes_an_open_menu_and_is_ignored_when_closed() {
        assert_eq!(
            home_playset_menu_key_action("escape", true),
            HomePlaysetMenuKeyAction::Close
        );
        assert_eq!(
            home_playset_menu_key_action("escape", false),
            HomePlaysetMenuKeyAction::Ignore
        );
        assert_eq!(
            home_playset_menu_key_action("enter", false),
            HomePlaysetMenuKeyAction::Open
        );
        assert_eq!(
            home_playset_menu_key_action("enter", true),
            HomePlaysetMenuKeyAction::Close
        );
        assert_eq!(
            home_playset_menu_key_action("space", false),
            HomePlaysetMenuKeyAction::Open
        );
        assert_eq!(
            home_playset_menu_key_action("x", true),
            HomePlaysetMenuKeyAction::Ignore
        );
    }

    #[test]
    fn opening_twice_keeps_the_menu_visible_and_advances_generation() {
        let mut state = HomeNewsState::default();
        let first = state.open_playset_menu_state();
        let second = state.open_playset_menu_state();
        assert!(state.playset_menu_open && state.playset_menu_visible);
        assert!(second > first);
    }

    #[test]
    fn rapid_reopen_discards_a_pending_exit_unmount() {
        let mut state = HomeNewsState::default();
        let opened = state.open_playset_menu_state();
        let closing = state.begin_close_playset_menu().unwrap();
        assert!(!state.playset_menu_open && state.playset_menu_visible);
        let reopened = state.open_playset_menu_state();
        assert!(reopened > closing);
        // The first close's timer fires late and must not unmount the reopened menu.
        assert!(!state.finish_close_playset_menu(closing));
        assert!(!state.finish_close_playset_menu(opened));
        assert!(state.playset_menu_open && state.playset_menu_visible);
    }

    #[test]
    fn finish_close_only_unmounts_the_current_close() {
        let mut state = HomeNewsState::default();
        let _ = state.open_playset_menu_state();
        let closing = state.begin_close_playset_menu().unwrap();
        assert!(state.finish_close_playset_menu(closing));
        assert!(!state.playset_menu_visible);
        // A second close on an already-closed menu is a no-op.
        assert!(state.begin_close_playset_menu().is_none());
    }

    #[test]
    fn repeated_close_keeps_the_pending_exit_generation() {
        let mut state = HomeNewsState::default();
        let _ = state.open_playset_menu_state();
        let closing = state.begin_close_playset_menu().unwrap();
        assert!(state.begin_close_playset_menu().is_none());
        assert_eq!(state.playset_menu_generation, closing);
        assert!(state.finish_close_playset_menu(closing));
        assert!(!state.playset_menu_visible);
    }

    #[test]
    fn rapid_close_open_close_only_the_latest_timer_unmounts() {
        let mut state = HomeNewsState::default();
        let _ = state.open_playset_menu_state();
        let first_close = state.begin_close_playset_menu().unwrap();
        let reopened = state.open_playset_menu_state();
        let second_close = state.begin_close_playset_menu().unwrap();
        assert!(second_close > reopened);
        assert!(!state.finish_close_playset_menu(first_close));
        assert!(state.finish_close_playset_menu(second_close));
        assert!(!state.playset_menu_open && !state.playset_menu_visible);
    }
}
/// Horizontal offset that keeps a fixed-width popover menu inside the Home
/// content container (which the shell clips) with an edge margin. All inputs
/// are window coordinates; the content container begins right of the painted
/// sidebar, i.e. at `window_width - viewport_width`.
#[allow(dead_code)]
pub(super) fn home_menu_left_offset(
    trigger_left: f32,
    viewport_width: f32,
    window_width: f32,
    menu_width: f32,
    edge_margin: f32,
) -> f32 {
    let viewport_width = viewport_width.max(1.0);
    let window_width = window_width.max(1.0);
    let content_left = (window_width - viewport_width).max(0.0);
    let min_left = content_left + edge_margin;
    let right_overflow = (trigger_left + menu_width + edge_margin - window_width).max(0.0);
    right_overflow.min((trigger_left - min_left).max(0.0))
}

#[cfg(test)]
mod home_menu_offset_tests {
    use super::home_menu_left_offset;

    #[test]
    fn centered_menu_in_a_wide_window_does_not_move() {
        // 1280px window, 56px sidebar -> 1224 content; trigger centered at 500.
        assert_eq!(home_menu_left_offset(500.0, 1224.0, 1280.0, 240.0, 8.0), 0.0);
    }

    #[test]
    fn menu_near_the_right_edge_shifts_left_inside_the_clipped_container() {
        // Trigger right edge would reach 1288 with a 240px menu in a 1280 window.
        let left = home_menu_left_offset(1040.0, 1224.0, 1280.0, 240.0, 8.0);
        let shifted_left = 1040.0 - left;
        assert_eq!(shifted_left + 240.0 + 8.0, 1280.0);
        assert!(shifted_left >= 56.0 + 8.0);
    }

    #[test]
    fn wide_sidebar_does_not_let_the_menu_slide_under_it() {
        // 700px window, 192px sidebar -> 508 content; trigger at 460 (window coords).
        let left = home_menu_left_offset(460.0, 508.0, 700.0, 240.0, 8.0);
        let shifted_left = 460.0 - left;
        assert!(left > 0.0);
        assert!(shifted_left >= 192.0 + 8.0);
        assert!(shifted_left + 240.0 <= 700.0 - 8.0);
    }

    #[test]
    fn menu_far_right_keeps_both_edges_inside_the_container() {
        // Trigger near the right edge; the menu must not slide under the sidebar.
        let left = home_menu_left_offset(1060.0, 1224.0, 1280.0, 240.0, 8.0);
        let shifted_left = 1060.0 - left;
        assert_eq!(left, 28.0);
        assert!(shifted_left >= 56.0 + 8.0);
        assert_eq!(shifted_left + 240.0 + 8.0, 1280.0);
    }
}
/// Minimum space a menu must be able to show before it prefers hanging
/// below the trigger instead of flipping above it.
#[allow(dead_code)]
pub(super) const HOME_MENU_PREFERRED_SPACE: f32 = 260.0;
/// The popup's own height cap; the available side may shorten it further.
#[allow(dead_code)]
pub(super) const HOME_MENU_MAX_HEIGHT: f32 = 380.0;
#[allow(dead_code)]
pub(super) const HOME_MENU_EDGE_MARGIN: f32 = 8.0;
#[allow(dead_code)]
pub(super) const HOME_MENU_TRIGGER_GAP: f32 = 6.0;
/// The opaque shell title row above the Home content container.
#[allow(dead_code)]
pub(super) const HOME_TITLE_ROW_HEIGHT: f32 = 36.0;

/// Where the anchored playset menu opens from `trigger` (window coordinates,
/// already offset by the shell's scroll position) and how tall it may be.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub(super) struct HomeMenuPlacement {
    pub(super) open_up: bool,
    pub(super) max_height: f32,
}

/// Decide whether the menu hangs below or above the trigger and cap its
/// height to the space actually visible inside the Home content container.
/// The container starts below the 36 DIP title row and ends at the window
/// bottom; `trigger` is the painted bounds, so scrolling moves the anchor but
/// not the container edges. When both sides are too short, the larger side
/// wins and the menu scrolls inside the capped height.
#[allow(dead_code)]
pub(super) fn home_menu_placement(
    window_height: f32,
    trigger_top: f32,
    trigger_bottom: f32,
    edge_margin: f32,
    trigger_gap: f32,
) -> HomeMenuPlacement {
    let window_height = window_height.max(HOME_TITLE_ROW_HEIGHT + 1.0);
    let content_top = HOME_TITLE_ROW_HEIGHT;
    let above = (trigger_top - trigger_gap - edge_margin - content_top).max(0.0);
    let below = (window_height - trigger_bottom - trigger_gap - edge_margin).max(0.0);
    let open_up = below < HOME_MENU_PREFERRED_SPACE && above > below;
    let available = if open_up { above } else { below };
    let max_height = available.min(HOME_MENU_MAX_HEIGHT).max(1.0);
    HomeMenuPlacement {
        open_up,
        max_height,
    }
}

#[cfg(test)]
mod home_menu_placement_tests {
    use super::{
        home_menu_placement, HOME_MENU_EDGE_MARGIN, HOME_MENU_MAX_HEIGHT, HOME_MENU_TRIGGER_GAP,
        HOME_TITLE_ROW_HEIGHT,
    };

    #[test]
    fn flips_up_when_below_is_short_and_above_has_room() {
        let placement = home_menu_placement(
            620.0,
            430.0,
            462.0,
            HOME_MENU_EDGE_MARGIN,
            HOME_MENU_TRIGGER_GAP,
        );
        assert!(placement.open_up);
        let above = 430.0 - HOME_MENU_TRIGGER_GAP - HOME_MENU_EDGE_MARGIN - HOME_TITLE_ROW_HEIGHT;
        assert!((placement.max_height - above.min(HOME_MENU_MAX_HEIGHT)).abs() < 0.01);
    }

    #[test]
    fn stays_down_when_the_trigger_is_near_the_top_after_scroll() {
        let placement = home_menu_placement(
            840.0,
            44.0,
            76.0,
            HOME_MENU_EDGE_MARGIN,
            HOME_MENU_TRIGGER_GAP,
        );
        assert!(!placement.open_up);
        let below = 840.0 - 76.0 - HOME_MENU_TRIGGER_GAP - HOME_MENU_EDGE_MARGIN;
        assert!((placement.max_height - below.min(HOME_MENU_MAX_HEIGHT)).abs() < 0.01);
    }

    #[test]
    fn top_bar_limits_height_when_both_sides_are_short() {
        let placement = home_menu_placement(
            300.0,
            120.0,
            152.0,
            HOME_MENU_EDGE_MARGIN,
            HOME_MENU_TRIGGER_GAP,
        );
        // Below 300-152-6-8=134, above 120-6-8-36=70 -> below wins and is capped.
        assert!(!placement.open_up);
        assert!((placement.max_height - 134.0).abs() < 0.01);
        assert!(placement.max_height < HOME_MENU_MAX_HEIGHT);
    }

    #[test]
    fn larger_side_wins_and_never_exceeds_the_content_container() {
        let placement = home_menu_placement(
            280.0,
            200.0,
            232.0,
            HOME_MENU_EDGE_MARGIN,
            HOME_MENU_TRIGGER_GAP,
        );
        // Above 200-6-8-36=150; below 280-232-6-8=34 -> flips up, capped at 150.
        assert!(placement.open_up);
        assert!((placement.max_height - 150.0).abs() < 0.01);
        assert!(placement.max_height <= HOME_MENU_MAX_HEIGHT);
    }

    #[test]
    fn scrolling_up_moves_the_anchor_into_the_top_bar_limit() {
        let placement = home_menu_placement(
            620.0,
            24.0,
            56.0,
            HOME_MENU_EDGE_MARGIN,
            HOME_MENU_TRIGGER_GAP,
        );
        // The title row hides anything above 36 DIP; the menu must open down.
        assert!(!placement.open_up);
        let below = 620.0 - 56.0 - HOME_MENU_TRIGGER_GAP - HOME_MENU_EDGE_MARGIN;
        assert!((placement.max_height - below.min(HOME_MENU_MAX_HEIGHT)).abs() < 0.01);
    }

    #[test]
    fn clamps_degenerate_windows_to_a_scrollable_minimum() {
        let placement = home_menu_placement(
            0.0,
            10.0,
            40.0,
            HOME_MENU_EDGE_MARGIN,
            HOME_MENU_TRIGGER_GAP,
        );
        assert!(placement.max_height >= 1.0);
    }
}
/// One local playset summarised for the Home switcher.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(super) struct HomeLocalPlayset {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) active: bool,
}

/// Geometry for the wordmark frame.
///
/// The frame is the visible part of the logo. The image is larger than the
/// frame and shifted so transparent margins fall outside the clipped box,
/// which keeps the visible pixels centred on the launch axis.
pub(super) struct HomeLogoGeometry {
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) image_width: f32,
    pub(super) image_height: f32,
    pub(super) image_left: f32,
    pub(super) image_top: f32,
}

pub(super) const NEWS_SLOTS: [home_news::NewsSlot; 3] = [
    home_news::NewsSlot::Main,
    home_news::NewsSlot::Secondary1,
    home_news::NewsSlot::Secondary2,
];

pub(super) fn news_slot_index(slot: home_news::NewsSlot) -> usize {
    match slot {
        home_news::NewsSlot::Main => 0,
        home_news::NewsSlot::Secondary1 => 1,
        home_news::NewsSlot::Secondary2 => 2,
    }
}

pub(super) fn is_http_url(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))
    {
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        !rest[..end].is_empty()
    } else {
        false
    }
}

pub(super) fn news_card_width(slot: home_news::NewsSlot, narrow: bool) -> f32 {
    if narrow {
        240.0
    } else {
        match slot {
            home_news::NewsSlot::Main => 451.0,
            home_news::NewsSlot::Secondary1 | home_news::NewsSlot::Secondary2 => 246.0,
        }
    }
}

pub(super) const NEWS_CARD_HEIGHT: f32 = 230.0;



/// Both Home launch actions share one width so the pair reads as a group.
pub(super) const HOME_ACTION_WIDTH: f32 = 200.0;
const HOME_ACTION_MIN_WIDTH: f32 = 160.0;
const HOME_ACTION_GAP: f32 = 12.0;
const HOME_MORE_SIZE: f32 = 36.0;
const HOME_NARROW_WIDTH: f32 = 1040.0;

/// True when the area actually left of the sidebar is narrow. The shell's
/// `narrow` flag still uses the whole window, so a wide sidebar otherwise
/// leaves Home on its wide layout long after the content became cramped.
pub(super) fn home_is_narrow(viewport_width: f32, fallback: bool) -> bool {
    if viewport_width > 0.0 {
        viewport_width < HOME_NARROW_WIDTH
    } else {
        fallback
    }
}

/// Equal launch-button geometry from the width left after page padding.
/// The ellipsis control sits to the right of the primary action and reserves
/// its own slot. Both buttons keep one width: they shrink together down to
/// the readable minimum, then wrap in the original order with larger text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct HomeActionLayout {
    pub(super) button_width: f32,
    pub(super) more_size: f32,
    pub(super) gap: f32,
    pub(super) wrap: bool,
}

pub(super) fn home_action_layout(available_width: f32, scale_percent: u32) -> HomeActionLayout {
    let scale = (scale_percent as f32 / 100.0).clamp(1.0, 2.0);
    let gap = HOME_ACTION_GAP * scale;
    let more_size = HOME_MORE_SIZE * scale;
    let reserve = more_size * 2.0;
    let available = available_width.max(0.0);
    let min_width = HOME_ACTION_MIN_WIDTH * scale;
    let preferred = HOME_ACTION_WIDTH * scale;
    let shared = ((available - reserve - gap * 3.0) / 2.0).max(0.0);
    if shared >= min_width {
        HomeActionLayout {
            button_width: shared.min(preferred),
            more_size,
            gap,
            wrap: false,
        }
    } else {
        HomeActionLayout {
            button_width: (available - more_size - gap).max(1.0).min(preferred),
            more_size,
            gap,
            wrap: true,
        }
    }
}

#[cfg(test)]
mod home_responsive_tests {
    use super::{home_action_layout, home_is_narrow};

    #[test]
    fn home_narrow_follows_width_left_of_the_sidebar() {
        // 1100 window: 908 content behind a 192 sidebar, 1044 behind a 56 one.
        assert!(home_is_narrow(908.0, false));
        assert!(!home_is_narrow(1044.0, true));
        // 720 window: 528 or 664 content, both narrow regardless of window.
        assert!(home_is_narrow(528.0, false));
        assert!(home_is_narrow(664.0, false));
        // 560 window: 368 or 504 content.
        assert!(home_is_narrow(368.0, false));
        assert!(home_is_narrow(504.0, false));
        assert!(home_is_narrow(0.0, true));
    }

    #[test]
    fn launch_buttons_share_width_and_wrap_inside_560_with_192_sidebar() {
        // 560 window, 192 sidebar, 16 DIP page inset each side.
        let layout = home_action_layout(336.0, 100);
        assert!(layout.wrap);
        assert_eq!(layout.button_width, 200.0);
        assert!(layout.button_width + layout.gap + layout.more_size <= 336.0);
    }

    #[test]
    fn launch_buttons_shrink_together_before_wrapping() {
        // 560 window, 56 sidebar -> 504 content, 472 after page insets.
        let layout = home_action_layout(472.0, 100);
        assert!(!layout.wrap);
        assert_eq!(layout.button_width, 182.0);
        // 1100 window, 192 sidebar -> 908 content, 876 after narrow insets.
        let roomy = home_action_layout(876.0, 100);
        assert!(!roomy.wrap);
        assert_eq!(roomy.button_width, 200.0);
        // A tighter row takes the available share (both buttons use it).
        let shared = home_action_layout(456.0, 100);
        assert!(!shared.wrap);
        assert_eq!(shared.button_width, 174.0);
        assert!(2.0 * shared.button_width + 3.0 * shared.gap + 2.0 * shared.more_size <= 456.0);
    }

    #[test]
    fn large_text_wraps_and_scales_controls_without_overflowing() {
        for (available, expected_width, expected_wrap) in [
            (336.0_f32, 240.0_f32, true),
            (496.0, 400.0, true),
            (876.0, 330.0, false),
        ] {
            let layout = home_action_layout(available, 200);
            assert_eq!(layout.wrap, expected_wrap);
            assert!((layout.button_width - expected_width).abs() < 0.01);
            assert!(layout.gap == 24.0 && layout.more_size == 72.0);
            let width = if layout.wrap {
                layout.button_width + layout.gap + layout.more_size
            } else {
                2.0 * layout.button_width + 3.0 * layout.gap + 2.0 * layout.more_size
            };
            assert!(width <= available + 0.001);
        }
    }
}

/// Readable foreground pair for Home controls painted over key art. The
/// palette's BG can nearly match the near-white primary action, so the action
/// uses a fixed dark ink that keeps >= 4.5:1 contrast on that surface for
/// dark, light and custom palettes alike.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct HomeInk {
    pub(super) primary: u32,
    pub(super) secondary: u32,
    pub(super) action_fg: u32,
    /// Stable neutral for text drawn directly on official game artwork.
    pub(super) wordmark: u32,
}

#[cfg(test)]
const HOME_PRIMARY_BG: u32 = 0xF6F7F9FF;
pub(super) const HOME_SECONDARY_BG: u32 = 0x0E1014B8;
pub(super) const HOME_SECONDARY_BG_DISABLED: u32 = 0x0E1014C0;
pub(super) const HOME_SECONDARY_BORDER: u32 = 0xFFFFFF2E;
pub(super) const HOME_SECONDARY_BORDER_DISABLED: u32 = 0xFFFFFF1F;
pub(super) const HOME_SECONDARY_HOVER: u32 = 0x2A2D36E6;
pub(super) const HOME_SECONDARY_ACTIVE: u32 = 0x22242CE6;
pub(super) const HOME_SECONDARY_FG: u32 = HOME_INK_LIGHT;
pub(super) const HOME_SECONDARY_FG_DISABLED: u32 = 0xD9DCE4FF;
const HOME_INK_LIGHT: u32 = 0xF4F5F7FF;
const HOME_INK_DARK: u32 = 0x14151AFF;

/// Bright artwork takes a dark pair; darker artwork takes a light pair. Both
/// pairs keep main text >= 4.5:1 and secondary text >= 3:1 on their backdrop.

/// Convert an RRGGBBAA readout to the opaque RGB value expected by
/// `gpui::rgb`. Home ink tokens are compared as RRGGBBAA in contrast tests;
/// passing them straight to `gpui::rgb` would keep only the low 24 bits and
/// turn dark neutral ink into saturated blue. This one conversion is the
/// only path from Home ink to a painted colour.
pub(super) fn home_painted(ink: u32) -> u32 {
    (ink >> 8) & 0x00FF_FFFF
}

pub(super) fn home_ink_for(light_backdrop: bool) -> HomeInk {
    let (primary, secondary) = if light_backdrop {
        (HOME_INK_DARK, 0x3A3C45FF)
    } else {
        (HOME_INK_LIGHT, 0xD9DCE4FF)
    };
    HomeInk {
        primary,
        secondary,
        action_fg: HOME_INK_DARK,
        wordmark: if light_backdrop { HOME_INK_DARK } else { HOME_INK_LIGHT },
    }
}

#[cfg(test)]
mod home_ink_tests {
    use super::{home_ink_for, home_painted, HOME_INK_DARK, HOME_INK_LIGHT, HOME_PRIMARY_BG};
    use crate::ui::palette::contrast_ratio;

    #[test]
    fn action_label_stays_readable_on_the_near_white_button() {
        for light in [true, false] {
            let ink = home_ink_for(light);
            assert!(contrast_ratio(home_painted(ink.action_fg), home_painted(HOME_PRIMARY_BG)) >= 4.5);
            assert_eq!(ink.action_fg, HOME_INK_DARK);
        }
    }

    #[test]
    fn painted_home_ink_keeps_every_rgb_channel_and_is_not_blue() {
        for ink in [HOME_INK_DARK, HOME_INK_LIGHT, 0x3A3C45FF, 0xD9DCE4FF] {
            let rgb = super::home_painted(ink);
            assert_eq!(rgb, (ink >> 8) & 0x00FF_FFFF);
            assert_eq!((rgb >> 16) & 0xFF, (ink >> 24) & 0xFF);
            assert_eq!((rgb >> 8) & 0xFF, (ink >> 16) & 0xFF);
            assert_eq!(rgb & 0xFF, (ink >> 8) & 0xFF);
        }
        assert_eq!(super::home_painted(HOME_INK_DARK), 0x14151A);
        assert_eq!(super::home_painted(HOME_INK_LIGHT), 0xF4F5F7);
    }

    #[test]
    fn wordmark_ink_never_uses_the_palette_text_token() {
        assert_eq!(home_ink_for(true).wordmark, HOME_INK_DARK);
        assert_eq!(home_ink_for(false).wordmark, HOME_INK_LIGHT);
        assert!(contrast_ratio(home_painted(home_ink_for(true).wordmark), 0xF4F5F7) >= 4.5);
        assert!(contrast_ratio(home_painted(home_ink_for(false).wordmark), 0x101216) >= 4.5);
    }

    #[test]
    fn light_and_dark_backdrops_get_opposite_ink_pairs() {
        let dark_scene = home_ink_for(false);
        let bright_scene = home_ink_for(true);
        assert_eq!(dark_scene.primary, HOME_INK_LIGHT);
        assert_eq!(bright_scene.primary, HOME_INK_DARK);
        assert!(contrast_ratio(home_painted(dark_scene.primary), 0x101216) >= 4.5);
        assert!(contrast_ratio(home_painted(bright_scene.primary), 0xF4F5F7) >= 4.5);
        assert!(contrast_ratio(home_painted(dark_scene.secondary), 0x101216) >= 3.0);
        assert!(contrast_ratio(home_painted(bright_scene.secondary), 0xF4F5F7) >= 4.5);
    }

    #[test]
    fn secondary_glass_button_stays_readable_on_white_and_black_artwork() {
        fn composite(fg: u32, bg: u32) -> u32 {
            let a = (fg & 0xFF) as f32 / 255.0;
            let mix = |shift: u32| -> u32 {
                let f = ((fg >> shift) & 0xFF) as f32;
                let b = ((bg >> shift) & 0xFF) as f32;
                (f * a + b * (1.0 - a)).round().clamp(0.0, 255.0) as u32
            };
            (mix(24) << 16) | (mix(16) << 8) | mix(8)
        }

        for artwork in [0x0000_00FF, 0xFFFF_FFFF] {
            let enabled_bg = composite(super::HOME_SECONDARY_BG, artwork);
            let hover_bg = composite(super::HOME_SECONDARY_HOVER, artwork);
            let active_bg = composite(super::HOME_SECONDARY_ACTIVE, artwork);
            let disabled_bg = composite(super::HOME_SECONDARY_BG_DISABLED, artwork);
            assert!(contrast_ratio(home_painted(super::HOME_SECONDARY_FG), enabled_bg) >= 4.5);
            assert!(contrast_ratio(home_painted(super::HOME_SECONDARY_FG), hover_bg) >= 4.5);
            assert!(contrast_ratio(home_painted(super::HOME_SECONDARY_FG), active_bg) >= 4.5);
            assert!(contrast_ratio(home_painted(super::HOME_SECONDARY_FG_DISABLED), disabled_bg) >= 4.5);
        }
    }
}
/// Native launcher button artwork stays available for inspection, but the
/// product default is the Kit play button (UI-SPEC 3.3 / 3.5). Set the
/// environment variable to exercise the nine-slice path.
pub(super) fn use_native_button_art() -> bool {
    std::env::var_os("PDXNEXT_HOME_NATIVE_BUTTON").is_some()
}

/// One row of the Home page overflow menu.
#[derive(Clone, Copy)]
pub(super) enum HomeMenuEntry {
    Route(Route, &'static str),
    Folder(&'static str),
    Updates(&'static str),
}

impl HomeMenuEntry {
    pub(super) fn label(self) -> &'static str {
        match self {
            HomeMenuEntry::Route(_, label)
            | HomeMenuEntry::Folder(label)
            | HomeMenuEntry::Updates(label) => label,
        }
    }
}

/// Open an absolute http(s) URL with the registered Windows handler.
pub(super) fn open_news_link(url: &str) -> std::io::Result<()> {
    if !is_http_url(url) {
        return Ok(());
    }
    std::process::Command::new("rundll32.exe")
        .arg("url.dll,FileProtocolHandler")
        .arg(url)
        .spawn()
        .map(|_| ())
}

/// Reveal the game's install folder in Explorer.
pub(super) fn open_install_folder(root: &Path) -> std::io::Result<()> {
    std::process::Command::new("explorer.exe")
        .arg(root)
        .spawn()
        .map(|_| ())
}
