#[cfg(test)]
mod library_activation_tests {
    use super::super::library_filter_for_index;
    use crate::ui::pages::shared_page::{library_activation, LibraryActivation};

    #[::core::prelude::v1::test]
    fn segmented_index_maps_to_the_three_filters() {
        use crate::ui::shell::LibraryFilter;
        assert_eq!(library_filter_for_index(0), LibraryFilter::All);
        assert_eq!(library_filter_for_index(1), LibraryFilter::Full);
        assert_eq!(library_filter_for_index(2), LibraryFilter::LaunchOnly);
        assert_eq!(library_filter_for_index(3), LibraryFilter::All);
    }

    #[::core::prelude::v1::test]
    fn single_click_previews_without_switching() {
        assert_eq!(
            library_activation(1, false, false),
            LibraryActivation::Preview
        );
    }

    #[::core::prelude::v1::test]
    fn double_click_opens_and_returns_home() {
        assert_eq!(library_activation(2, false, false), LibraryActivation::Open);
        assert_eq!(library_activation(3, false, false), LibraryActivation::Open);
    }

    #[::core::prelude::v1::test]
    fn keyboard_equivalents_cover_launch_and_set_current() {
        assert_eq!(
            library_activation(1, false, false),
            LibraryActivation::Preview
        );
        assert_eq!(
            library_activation(1, true, false),
            LibraryActivation::Launch
        );
        assert_eq!(
            library_activation(1, true, true),
            LibraryActivation::SetCurrent
        );
    }

    #[::core::prelude::v1::test]
    fn control_modifier_wins_over_click_count() {
        assert_eq!(
            library_activation(2, true, false),
            LibraryActivation::Launch
        );
        assert_eq!(
            library_activation(2, true, true),
            LibraryActivation::SetCurrent
        );
    }
}

#[cfg(test)]
mod library_grid_metrics_tests {
    use super::super::super::detail::LIBRARY_DETAIL_WIDTH;
    use super::super::super::grid::library_list_height;
    use super::super::{library_grid_metrics, LIBRARY_BODY_GAP, LIBRARY_TILE_PADDING};

    #[::core::prelude::v1::test]
    fn posters_keep_a_two_by_three_ratio_at_every_width() {
        for width in [480.0_f32, 660.0, 880.0, 1040.0, 1400.0, 1680.0, 2200.0] {
            for narrow in [true, false] {
                let metrics = library_grid_metrics(width, narrow);
                if metrics.cover_width <= 0.0 {
                    continue;
                }
                let ratio = metrics.cover_width / metrics.cover_height;
                assert!(
                    (ratio - 2.0 / 3.0).abs() < 1e-4,
                    "width={width} narrow={narrow} ratio={ratio}"
                );
            }
        }
    }

    #[::core::prelude::v1::test]
    fn wide_windows_add_columns_instead_of_inflating_posters() {
        let compact = library_grid_metrics(660.0, true);
        let wide = library_grid_metrics(1680.0, false);
        assert!(compact.columns >= 2);
        assert!(wide.columns > compact.columns);
        assert!(wide.cover_width < 260.0);
    }

    #[::core::prelude::v1::test]
    fn narrow_list_shows_whole_rows_without_a_fixed_cap() {
        for rows in [0_usize, 1, 2, 3, 7, 40] {
            for tile in [260.0_f32, 420.0] {
                let height = library_list_height(rows, tile);
                assert!((height - rows.max(1) as f32 * tile).abs() < 1e-3);
            }
        }
    }

    #[::core::prelude::v1::test]
    fn library_scroll_owner_matches_the_layout() {
        let grid = include_str!("../grid.rs");
        let page = include_str!("../render.rs");
        let detail = include_str!("../detail.rs");
        assert!(!grid.contains("300.0") && !grid.contains("420.0"));
        assert!(grid.contains(".when(self.narrow, |this| this.h(px(list_height)))"));
        assert!(grid.contains(".when(!self.narrow, |this| this.h_full())"));
        assert!(page.contains(".when(!self.narrow, |this| this.flex_1().min_h_0())"));
        assert!(detail.contains(".h_full()") && detail.contains(".overflow_y_scroll()"));
    }

    #[::core::prelude::v1::test]
    fn spec_windows_keep_posters_inside_the_panel_with_and_without_detail() {
        // 1280x840 with the expanded sidebar: 1280 - 192 = 1088 available,
        // minus the 48 DIP page margin = 1040 content width (wide layout, so
        // the 430 DIP detail column and its 16 DIP gap are subtracted).
        // 900x620 is a narrow window: 900 - 192 - 48 = 660 content width and
        // the grid stacks above the detail panel with no column subtracted.
        for (content_width, narrow) in [(1040.0_f32, false), (660.0_f32, true)] {
            let metrics = library_grid_metrics(content_width, narrow);
            let detail = if narrow {
                0.0
            } else {
                LIBRARY_DETAIL_WIDTH + LIBRARY_BODY_GAP
            };
            let panel_width = content_width - detail;
            let tile_width = metrics.cover_width + LIBRARY_TILE_PADDING * 2.0;
            let used = metrics.columns as f32 * tile_width
                + metrics.gap * metrics.columns.saturating_sub(1) as f32;
            assert!(metrics.columns >= 1, "width={content_width}");
            assert!(
                used <= panel_width + 0.5,
                "grid {used} must fit the {panel_width} DIP panel (width={content_width} narrow={narrow})"
            );
            let ratio = metrics.cover_width / metrics.cover_height;
            assert!(
                (ratio - 2.0 / 3.0).abs() < 1e-4,
                "width={content_width} narrow={narrow} ratio={ratio}"
            );
            assert!(
                metrics.cover_height >= metrics.cover_width,
                "posters are portrait, never landscape"
            );
        }
    }

    #[::core::prelude::v1::test]
    fn the_detail_column_is_excluded_from_the_grid_width() {
        let wide = library_grid_metrics(1040.0, false);
        let narrow = library_grid_metrics(1040.0, true);
        assert!(wide.cover_width < narrow.cover_width);
        assert!(wide.columns <= narrow.columns);
    }
}
