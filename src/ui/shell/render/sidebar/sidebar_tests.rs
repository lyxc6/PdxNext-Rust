use super::*;

fn row(routes: &[Route], route: Route) -> NavRowPlacement {
    nav_row_placements(routes)
        .into_iter()
        .find(|placement| placement.route == route)
        .expect("navigation route must have a placement")
}

fn assert_group_spacing(placements: &[NavRowPlacement]) {
    let group_break = NAV_GROUP_GAP + NAV_DIVIDER_HEIGHT + NAV_DIVIDER_BOTTOM_GAP;
    for pair in placements.windows(2) {
        let expected = if pair[0].group == pair[1].group {
            pair[0].top + NAV_ROW_HEIGHT
        } else {
            pair[0].top + NAV_ROW_HEIGHT + group_break
        };
        assert_eq!(pair[1].top, expected);
    }
}

#[::core::prelude::v1::test]
fn navigation_rows_follow_the_painted_group_spacing() {
    let main = nav_row_placements(&MAIN_NAV_ROUTES);
    let footer = nav_row_placements(&FOOTER_NAV_ROUTES);
    assert_group_spacing(&main);
    assert_group_spacing(&footer);

    assert_eq!(row(&MAIN_NAV_ROUTES, Route::Home).top, 0.0);
    assert_eq!(row(&MAIN_NAV_ROUTES, Route::ModStudio).top, 204.0);
    assert_eq!(
        row(&MAIN_NAV_ROUTES, Route::Achievements).top + NAV_ROW_HEIGHT,
        372.0
    );
    assert_eq!(row(&FOOTER_NAV_ROUTES, Route::Diagnostics).top, 0.0);
    assert_eq!(row(&FOOTER_NAV_ROUTES, Route::Settings).top, 36.0);
    assert_eq!(
        row(&FOOTER_NAV_ROUTES, Route::Settings).top + NAV_ROW_HEIGHT,
        72.0
    );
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
        for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
            assert!((row_center * scale - indicator_center * scale).abs() < 0.001);
            assert!((row_top * scale - indicator_top * scale).abs() < 0.001);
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
