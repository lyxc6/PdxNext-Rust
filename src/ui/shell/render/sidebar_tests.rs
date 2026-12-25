use super::*;

fn row(routes: &[Route], route: Route) -> NavRowPlacement {
    nav_row_placements(routes)
        .into_iter()
        .find(|placement| placement.route == route)
        .expect("navigation route must have a placement")
}

fn assert_group_spacing(placements: &[NavRowPlacement]) {
    let group_break = NAV_GROUP_GAP + NAV_DIVIDER_HEIGHT + NAV_DIVIDER_BOTTOM_GAP;
    for (index, pair) in placements.windows(2).enumerate() {
        let expected = if pair[0].group == pair[1].group {
            pair[0].top + NAV_ROW_HEIGHT + NAV_ROW_GAP
        } else {
            // The group break replaces the sibling gap; it is not stacked on it.
            pair[0].top + NAV_ROW_HEIGHT + group_break
        };
        assert_eq!(pair[1].top, expected, "pair {index} gap");
        assert_eq!(pair[0].height, NAV_ROW_HEIGHT, "row height must not shrink");
        let actual_gap = pair[1].top - (pair[0].top + pair[0].height);
        if pair[0].group == pair[1].group {
            assert_eq!(actual_gap, 4.0, "same-group gap");
        } else {
            assert_eq!(actual_gap, group_break, "cross-group gap must not grow");
        }
    }
}

#[::core::prelude::v1::test]
fn navigation_rows_follow_the_painted_group_spacing() {
    let main = nav_row_placements(&MAIN_NAV_ROUTES);
    let footer = nav_row_placements(&FOOTER_NAV_ROUTES);
    assert_group_spacing(&main);
    assert_group_spacing(&footer);

    assert_eq!(row(&MAIN_NAV_ROUTES, Route::Home).top, 0.0, "no top gap");
    assert_eq!(row(&MAIN_NAV_ROUTES, Route::Library).top, 40.0);
    assert_eq!(row(&MAIN_NAV_ROUTES, Route::Playsets).top, 100.0);
    assert_eq!(row(&MAIN_NAV_ROUTES, Route::ModLibrary).top, 140.0);
    assert_eq!(row(&MAIN_NAV_ROUTES, Route::Workshop).top, 180.0);
    assert_eq!(row(&MAIN_NAV_ROUTES, Route::Downloads).top, 220.0);
    assert_eq!(row(&MAIN_NAV_ROUTES, Route::Multiplayer).top, 260.0);
    assert_eq!(row(&MAIN_NAV_ROUTES, Route::ModStudio).top, 300.0);
    assert_eq!(row(&MAIN_NAV_ROUTES, Route::Dlc).top, 360.0);
    assert_eq!(row(&MAIN_NAV_ROUTES, Route::Saves).top, 400.0);
    assert_eq!(row(&MAIN_NAV_ROUTES, Route::Achievements).top, 440.0);
    assert_eq!(
        row(&MAIN_NAV_ROUTES, Route::Achievements).top + NAV_ROW_HEIGHT,
        476.0,
        "no bottom gap on the last row"
    );
    assert_eq!(row(&FOOTER_NAV_ROUTES, Route::Diagnostics).top, 0.0);
    assert_eq!(row(&FOOTER_NAV_ROUTES, Route::Settings).top, 40.0);
    assert_eq!(
        row(&FOOTER_NAV_ROUTES, Route::Settings).top + NAV_ROW_HEIGHT,
        76.0
    );
    assert_eq!(row(&FOOTER_NAV_ROUTES, Route::Settings).top
        - (row(&FOOTER_NAV_ROUTES, Route::Diagnostics).top + NAV_ROW_HEIGHT), 4.0);
    assert_eq!(NAV_ROW_GAP, 4.0);
    assert_eq!(NAV_GROUP_GAP + NAV_DIVIDER_HEIGHT + NAV_DIVIDER_BOTTOM_GAP, 24.0);
    assert!(MAIN_NAV_ROUTES.iter().all(|route| !route_is_footer(*route)));
    assert!(FOOTER_NAV_ROUTES.iter().all(|route| route_is_footer(*route)));
}

#[::core::prelude::v1::test]
fn indicator_stays_centered_on_main_and_footer_rows_at_supported_scales() {
    for row_top in [
        row(&MAIN_NAV_ROUTES, Route::ModStudio).top,
        row(&FOOTER_NAV_ROUTES, Route::Settings).top,
    ] {
        let indicator_top = indicator_top_for_row(row_top);
        let row_center = row_top + NAV_ROW_HEIGHT * 0.5;
        let indicator_center = indicator_top + NAV_INDICATOR_HEIGHT * 0.5;
        assert_eq!(NAV_INDICATOR_HEIGHT, 16.0);
        assert!(indicator_top >= row_top);
        assert!(indicator_top + NAV_INDICATOR_HEIGHT <= row_top + NAV_ROW_HEIGHT);
        for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
            assert!((row_center * scale - indicator_center * scale).abs() < 0.001);
        }
    }
}

#[::core::prelude::v1::test]
fn cross_group_reversal_starts_at_the_painted_top_and_ends_on_the_row() {
    let mod_studio = indicator_top_for_row(row(&MAIN_NAV_ROUTES, Route::ModStudio).top);
    let dlc = indicator_top_for_row(row(&MAIN_NAV_ROUTES, Route::Dlc).top);
    let painted = indicator_animation_top(mod_studio, dlc, 0.35);
    assert!(painted > mod_studio && painted < dlc);

    let workshop = indicator_top_for_row(row(&MAIN_NAV_ROUTES, Route::Workshop).top);
    let reversed_start = indicator_animation_top(painted, workshop, 0.0);
    let reversed_end = indicator_animation_top(painted, workshop, 1.0);
    assert_eq!(reversed_start, painted);
    assert!((reversed_end - workshop).abs() < 0.001);
}

#[::core::prelude::v1::test]
fn width_animation_starts_from_the_painted_value_and_reverses_mid_flight() {
    assert!(sidebar_width_animates(false, 192.0, 56.0));
    assert!(!sidebar_width_animates(true, 192.0, 56.0), "reduced motion snaps");
    assert!(!sidebar_width_animates(false, 192.0, 191.8), "sub-pixel change snaps");

    let painted = sidebar_animation_width(56.0, 192.0, 0.4);
    assert!(painted > 56.0 && painted < 192.0);
    let reversed_start = sidebar_animation_width(painted, 56.0, 0.0);
    let reversed_end = sidebar_animation_width(painted, 56.0, 1.0);
    assert_eq!(reversed_start, painted);
    assert!((reversed_end - 56.0).abs() < 0.001);
    let reversed_again = sidebar_animation_width(reversed_end, 192.0, 0.5);
    assert!((reversed_again - 124.0).abs() < 0.001);
}

#[::core::prelude::v1::test]
fn hover_bounce_lifts_then_settles_with_a_small_rebound() {
    assert_eq!(hover_bounce_offset(0.0), 0.0);
    let peak = (0..=100)
        .map(|step| hover_bounce_offset(step as f32 / 100.0))
        .fold(0.0_f32, f32::min);
    assert!(peak < -1.9 && peak > -2.2, "peak lift {peak}");
    assert!(hover_bounce_offset(0.5).abs() < 0.0001);
    let rebound = (0..=100)
        .map(|step| hover_bounce_offset(step as f32 / 100.0))
        .fold(0.0_f32, f32::max);
    assert!(rebound > 0.0 && rebound < 0.8, "rebound {rebound}");
    assert!(hover_bounce_offset(1.0).abs() < 0.0001);
}

#[::core::prelude::v1::test]
fn hover_transition_starts_one_bounce_per_entered_row() {
    assert_eq!(sidebar_hover_transition(None, Route::Home, true), (Some(Route::Home), true));
    assert_eq!(
        sidebar_hover_transition(Some(Route::Home), Route::Home, true),
        (Some(Route::Home), false),
        "repeated hover events do not replay"
    );
    assert_eq!(
        sidebar_hover_transition(Some(Route::Home), Route::Library, true),
        (Some(Route::Library), true)
    );
    assert_eq!(sidebar_hover_transition(Some(Route::Library), Route::Library, false), (None, false));
    assert_eq!(
        sidebar_hover_transition(None, Route::Home, false),
        (None, false),
        "leaving a row that is not hovered changes nothing"
    );
}
