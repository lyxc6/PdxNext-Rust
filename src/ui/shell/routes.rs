//! Navigation route metadata.

use super::shared::*;

/// Primary navigation, in visual order.
pub(super) const MAIN_ROUTES: [Route; 11] = [
    Route::Home,
    Route::Library,
    Route::Playsets,
    Route::ModLibrary,
    Route::Workshop,
    Route::ModStudio,
    Route::Dlc,
    Route::Saves,
    Route::Achievements,
    Route::Diagnostics,
    Route::Settings,
];

/// Every route reachable from the navigation, used for keyboard cycling.
pub(super) const ALL_NAV_ROUTES: [Route; 11] = [
    Route::Home,
    Route::Library,
    Route::Playsets,
    Route::ModLibrary,
    Route::Workshop,
    Route::ModStudio,
    Route::Dlc,
    Route::Saves,
    Route::Achievements,
    Route::Diagnostics,
    Route::Settings,
];

pub(super) fn route_group(route: Route) -> u8 {
    match route {
        Route::Home | Route::Library => 0,
        Route::Playsets | Route::ModLibrary | Route::Workshop | Route::ModStudio => 1,
        Route::Dlc | Route::Saves | Route::Achievements | Route::Crash => 2,
        Route::Diagnostics | Route::Settings | Route::Accounts | Route::Mcp | Route::Updates => 3,
    }
}

pub(crate) fn route_label(route: Route, lang: Lang) -> &'static str {
    if lang == Lang::Zh {
        return route.label_zh();
    }
    match route {
        Route::Home => "Active Game",
        Route::Library => "Game Library",
        Route::Playsets => "Playsets",
        Route::ModLibrary => "Mod Library",
        Route::Workshop => "Workshop",
        Route::ModStudio => "Mod Studio",
        Route::Dlc => "DLC",
        Route::Saves => "Saves",
        Route::Achievements => "Achievements",
        Route::Crash => "Crash Analysis",
        Route::Diagnostics => "Diagnostics",
        Route::Settings => "Settings",
        Route::Accounts => "Accounts",
        Route::Mcp => "AI / MCP",
        Route::Updates => "Updates",
    }
}

pub(super) fn route_icon(route: Route) -> &'static str {
    match route {
        Route::Home => "\u{e80f}",
        Route::Library => "\u{e8f1}",
        Route::Playsets => "\u{e768}",
        Route::ModLibrary => "\u{e71d}",
        Route::Workshop => "\u{e774}",
        Route::ModStudio => "\u{e70f}",
        Route::Dlc => "\u{e7b8}",
        Route::Saves => "\u{e74e}",
        Route::Achievements => "\u{e735}",
        Route::Crash => "\u{e7ba}",
        Route::Diagnostics => "\u{e9d9}",
        Route::Settings => "\u{e713}",
        Route::Accounts => "\u{e77b}",
        Route::Mcp => "\u{e99a}",
        Route::Updates => "\u{e896}",
    }
}

pub(crate) fn game_monogram(game_id: &str) -> &'static str {
    match game_id {
        "hoi4" => "H4",
        "eu4" => "EU4",
        "eu5" => "EU5",
        "ck3" => "CK3",
        "vic3" | "victoria3" => "V3",
        "stellaris" => "ST",
        "cities_skylines_2" => "CS2",
        _ => "PX",
    }
}
