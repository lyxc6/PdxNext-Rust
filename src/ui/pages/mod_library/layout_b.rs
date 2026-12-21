//! Mod library Plan B geometry: where the detail column docks and the one
//! set of column widths shared by the table header and every row.

use super::helpers::ModListMetrics;

/// Gap between the inventory card and the docked detail column.
pub(crate) const MOD_DETAIL_GAP: f32 = 16.0;
/// The detail column never gets narrower than this when docked inline.
pub(crate) const MOD_DETAIL_MIN_WIDTH: f32 = 320.0;
/// ...and never wider than this, so it stays a side glance, not a page.
pub(crate) const MOD_DETAIL_MAX_WIDTH: f32 = 380.0;
/// Share of the body the detail column aims for on a wide window.
pub(crate) const MOD_DETAIL_PREFERRED_RATIO: f32 = 0.30;
/// The inventory keeps at least this width before the detail stays inline.
pub(crate) const MOD_LIST_MIN_INLINE_WIDTH: f32 = 360.0;
/// Margin left visible around the floating drawer.
pub(crate) const MOD_DETAIL_OVERLAY_MARGIN: f32 = 24.0;
/// A drawer narrower than this stops being usable; it never shrinks below.
pub(crate) const MOD_DETAIL_OVERLAY_MIN_WIDTH: f32 = 240.0;

/// How the detail area is attached to the body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ModDetailDock {
    /// Docked at the right edge, the inventory narrows beside it.
    Inline(f32),
    /// Floats above the inventory (narrow window or too little room);
    /// the user can close it and open it again from the toolbar.
    Overlay(f32),
    /// No usable width at all; only the reopening control remains.
    None,
}

impl ModDetailDock {
    pub(crate) fn width(self) -> f32 {
        match self {
            Self::Inline(width) | Self::Overlay(width) => width,
            Self::None => 0.0,
        }
    }

    pub(crate) fn is_overlay(self) -> bool {
        matches!(self, Self::Overlay(_))
    }
}

/// About a third of the body on a wide window, clamped to a readable
/// 320-380 DIP range instead of a fixed pixel width.
pub(crate) fn modlib_preferred_detail_width(available: f32) -> f32 {
    if !(available.is_finite() && available > 0.0) {
        return MOD_DETAIL_MIN_WIDTH;
    }
    (available * MOD_DETAIL_PREFERRED_RATIO).clamp(MOD_DETAIL_MIN_WIDTH, MOD_DETAIL_MAX_WIDTH)
}

/// Decide where the detail column goes for a body of `available` width.
/// Narrow windows always float it: the inventory keeps the full width and
/// the detail becomes a closable drawer.
pub(crate) fn modlib_detail_dock(available: f32, narrow: bool) -> ModDetailDock {
    if narrow {
        // A narrow window always floats the detail, even before the real
        // width is known: the inventory keeps the full width.
        if !(available.is_finite() && available > 0.0) {
            return ModDetailDock::Overlay(MOD_DETAIL_MIN_WIDTH);
        }
        let preferred = modlib_preferred_detail_width(available);
        return ModDetailDock::Overlay(preferred.min(available));
    }
    if !(available.is_finite() && available > 0.0) {
        return ModDetailDock::Inline(MOD_DETAIL_MIN_WIDTH);
    }
    let preferred = modlib_preferred_detail_width(available);
    let needed = MOD_LIST_MIN_INLINE_WIDTH + MOD_DETAIL_GAP + MOD_DETAIL_MIN_WIDTH;
    if available >= needed {
        return ModDetailDock::Inline(preferred);
    }
    let cap = (available - MOD_DETAIL_OVERLAY_MARGIN).max(MOD_DETAIL_OVERLAY_MIN_WIDTH);
    let overlay = preferred.min(cap).min(available.max(MOD_DETAIL_OVERLAY_MIN_WIDTH));
    if overlay < MOD_DETAIL_OVERLAY_MIN_WIDTH {
        ModDetailDock::None
    } else {
        ModDetailDock::Overlay(overlay)
    }
}

/// Column widths shared by the table header and its rows. The name column is
/// the only flexible one, so both must derive every other width from here or
/// a header would drift away from its data as the typography scale changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ModRowColumns {
    pub(crate) thumb: f32,
    /// Reserved supported-version column; zero on compact rows.
    pub(crate) supported: f32,
    /// Reserved size column; zero on compact rows.
    pub(crate) size: f32,
    pub(crate) action: f32,
    pub(crate) gap: f32,
    pub(crate) pad: f32,
    /// Number of gaps between visible cells (name flexes between them).
    pub(crate) gaps: f32,
}

/// Horizontal padding inside the table rows and header.
pub(crate) const MOD_ROW_PAD: f32 = 8.0;
/// Gap between cells in a row and in the header.
pub(crate) const MOD_ROW_GAP: f32 = 8.0;
/// The join button column; wide enough for "＋ 加入" / "✓ 已加入".
pub(crate) const MOD_ROW_ACTION_WIDTH: f32 = 86.0;
/// The size column, wide enough for "558.4 KB".
pub(crate) const MOD_ROW_SIZE_WIDTH: f32 = 94.0;

pub(crate) fn mod_row_columns(metrics: &ModListMetrics, compact: bool) -> ModRowColumns {
    ModRowColumns {
        thumb: metrics.thumb,
        supported: if compact { 0.0 } else { metrics.supported },
        size: if compact { 0.0 } else { MOD_ROW_SIZE_WIDTH },
        action: MOD_ROW_ACTION_WIDTH,
        gap: MOD_ROW_GAP,
        pad: MOD_ROW_PAD,
        gaps: if compact { 2.0 } else { 4.0 },
    }
}

impl ModRowColumns {
    /// Width consumed by everything except the flexible name column.
    #[cfg(test)]
    pub(crate) fn fixed_width(&self) -> f32 {
        self.pad * 2.0
            + self.gap * self.gaps
            + self.thumb
            + self.supported
            + self.size
            + self.action
    }
}

#[cfg(test)]
mod mod_library_plan_b_layout_tests {
    use super::*;
    use crate::ui::pages::mod_library::helpers::mod_list_metrics_for;

    #[test]
    fn detail_dock_is_about_a_third_but_clamped_to_320_380() {
        assert_eq!(modlib_detail_dock(1200.0, false), ModDetailDock::Inline(360.0));
        assert_eq!(modlib_detail_dock(1400.0, false), ModDetailDock::Inline(380.0));
        assert_eq!(modlib_detail_dock(1000.0, false), ModDetailDock::Inline(320.0));
        let ratio = modlib_preferred_detail_width(1250.0);
        assert!((ratio - 375.0).abs() < 0.01, "a third of 1250 is 375, got {ratio}");
        assert!(ratio >= MOD_DETAIL_MIN_WIDTH && ratio <= MOD_DETAIL_MAX_WIDTH);
        for width in [200.0_f32, 480.0, 700.0, 900.0, 1200.0, 1600.0, 2400.0, f32::NAN] {
            let w = modlib_preferred_detail_width(width);
            assert!((MOD_DETAIL_MIN_WIDTH..=MOD_DETAIL_MAX_WIDTH).contains(&w), "{width} -> {w}");
        }
    }

    #[test]
    fn detail_falls_back_to_a_drawer_when_remaining_width_is_insufficient() {
        // The inline threshold is derived from the layout constants: the list
        // keeps MOD_LIST_MIN_INLINE_WIDTH, the gap stays, and the detail gets
        // at least MOD_DETAIL_MIN_WIDTH. Never hard-code the sum here again.
        let inline_threshold =
            MOD_LIST_MIN_INLINE_WIDTH + MOD_DETAIL_GAP + MOD_DETAIL_MIN_WIDTH;
        assert_eq!(
            modlib_detail_dock(inline_threshold, false),
            ModDetailDock::Inline(MOD_DETAIL_MIN_WIDTH),
            "at exactly {inline_threshold} the detail still docks inline"
        );
        let below = modlib_detail_dock(inline_threshold - 1.0, false);
        assert!(
            below.is_overlay(),
            "{} must float, got {below:?}",
            inline_threshold - 1.0
        );
        assert_eq!(below.width(), MOD_DETAIL_MIN_WIDTH);
        // Narrow windows never dock inline even when wide enough.
        assert_eq!(modlib_detail_dock(1200.0, true), ModDetailDock::Overlay(360.0));
        assert!(matches!(modlib_detail_dock(900.0, true), ModDetailDock::Overlay(_)));
        // ...and stay a drawer even before the content width is measured, or
        // when it is not a number yet: narrow never turns into a column.
        assert_eq!(modlib_detail_dock(0.0, true), ModDetailDock::Overlay(MOD_DETAIL_MIN_WIDTH));
        assert_eq!(
            modlib_detail_dock(f32::NAN, true),
            ModDetailDock::Overlay(MOD_DETAIL_MIN_WIDTH)
        );
        // A wide window whose width is not measured yet keeps the classic
        // inline column; it has never shown the drawer in a wide layout.
        assert_eq!(modlib_detail_dock(0.0, false), ModDetailDock::Inline(MOD_DETAIL_MIN_WIDTH));
        assert_eq!(
            modlib_detail_dock(f32::NAN, false),
            ModDetailDock::Inline(MOD_DETAIL_MIN_WIDTH)
        );
    }

    #[test]
    fn inline_dock_keeps_the_inventory_at_least_list_min_wide() {
        let inline_threshold =
            MOD_LIST_MIN_INLINE_WIDTH + MOD_DETAIL_GAP + MOD_DETAIL_MIN_WIDTH;
        for available in [inline_threshold, 720.0_f32, 800.0, 900.0, 1024.0, 1280.0, 1440.0, 1920.0] {
            match modlib_detail_dock(available, false) {
                ModDetailDock::Inline(width) => {
                    let list = available - MOD_DETAIL_GAP - width;
                    assert!(
                        list >= MOD_LIST_MIN_INLINE_WIDTH - 0.01,
                        "at {available} the list would only get {list}"
                    );
                    assert!(width >= MOD_DETAIL_MIN_WIDTH && width <= MOD_DETAIL_MAX_WIDTH);
                }
                other => panic!("{available} should dock inline, got {other:?}"),
            }
        }
    }

    #[test]
    fn overlay_never_exceeds_the_available_width() {
        let inline_threshold =
            MOD_LIST_MIN_INLINE_WIDTH + MOD_DETAIL_GAP + MOD_DETAIL_MIN_WIDTH;
        for available in [240.0_f32, 300.0, 420.0, 640.0, inline_threshold - 1.0] {
            match modlib_detail_dock(available, false) {
                ModDetailDock::Overlay(width) => {
                    assert!(width <= available, "drawer {width} wider than body {available}");
                    assert!(width >= MOD_DETAIL_OVERLAY_MIN_WIDTH);
                }
                other => panic!("{available} should float, got {other:?}"),
            }
        }
        // Extreme narrow: the drawer takes the width it has, still usable.
        let tiny = modlib_detail_dock(220.0, true);
        assert!(tiny.is_overlay());
        assert!(tiny.width() <= 220.0);
    }

    #[test]
    fn header_and_row_columns_share_one_geometry() {
        for compact in [false, true] {
            for translation in [false, true] {
                for dense in [true, false] {
                    let metrics = mod_list_metrics_for(dense, translation);
                    let columns = mod_row_columns(&metrics, compact);
                    // Every width the header paints must equal the row's.
                    assert_eq!(columns.thumb, metrics.thumb);
                    assert_eq!(columns.action, MOD_ROW_ACTION_WIDTH);
                    assert_eq!(columns.size, if compact { 0.0 } else { MOD_ROW_SIZE_WIDTH });
                    assert_eq!(columns.supported, if compact { 0.0 } else { metrics.supported });
                }
            }
        }
    }

    #[test]
    fn a_bilingual_row_fits_the_thumbnail_and_two_text_lines() {
        let typography = crate::ui::theme::typography();
        let metrics = mod_list_metrics_for(true, true);
        assert!(
            metrics.row_height >= metrics.thumb + 2.0,
            "row {} must not clip the {} thumbnail",
            metrics.row_height,
            metrics.thumb
        );
        assert!(metrics.row_height >= typography.table() + typography.helper() + 8.0);
        assert!(metrics.header_height >= typography.helper() + 4.0);
        // Scale up: the metrics follow the typography so nothing clips at 150-200%.
        let columns = mod_row_columns(&metrics, false);
        assert!(columns.fixed_width() < 800.0, "fixed columns {} leave room for names", columns.fixed_width());
    }

    /// The page fills the remaining height through the flex chain; it must
    /// not go back to guessing a row count from the viewport. This guards
    /// the removal of the old content_height - chrome_height arithmetic.
    #[test]
    fn page_sizes_the_list_from_the_flex_chain_not_from_the_viewport() {
        let page = include_str!("page_b.rs");
        let panel = include_str!("panel_b.rs");
        let helpers = include_str!("helpers.rs");
        for forbidden in ["content_height", "mod_library_list_height", "mod_library_chrome_height"] {
            assert!(
                !page.contains(forbidden),
                "page_b must not estimate heights from {forbidden}"
            );
        }
        assert!(!panel.contains("list_height"), "the list takes flex space, not a height argument");
        assert!(!helpers.contains("fn mod_library_list_height"), "the viewport estimator stays removed");
        assert!(!helpers.contains("fn mod_library_chrome_height"), "the chrome estimator stays removed");
        // The chain itself: a full-height flex column root, a flex body, a
        // flex-filled list and a scrolling detail column.
        assert!(page.contains(".h_full()"), "root takes the shell's definite height");
        assert!(page.contains(".flex_1()"), "body takes the remaining height");
        assert!(panel.contains(".flex_1()"), "list fills the card");
        assert!(panel.contains(".min_h_0()"), "list can shrink below its content");
        assert!(page.contains(".overflow_y_scrollbar()"), "detail scrolls on its own");
    }
}
