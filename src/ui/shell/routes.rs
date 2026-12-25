//! Navigation route metadata.

use super::prelude::*;

/// Every route reachable from the navigation, used for keyboard cycling.
pub(super) const ALL_NAV_ROUTES: [Route; 13] = [
    Route::Home,
    Route::Library,
    Route::Playsets,
    Route::ModLibrary,
    Route::Workshop,
    Route::Downloads,
    Route::Multiplayer,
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
        Route::Playsets
        | Route::ModLibrary
        | Route::Workshop
        | Route::Downloads
        | Route::Multiplayer
        | Route::ModStudio => 1,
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
        Route::Downloads => "Downloads",
        Route::Multiplayer => "Multiplayer",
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
        Route::Downloads => "\u{e896}",
        Route::Multiplayer => "\u{e716}",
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

pub(crate) fn route_key(route: Route) -> Option<&'static str> {
    Some(match route {
        Route::Home => "home",
        Route::Library => "library",
        Route::Playsets => "playsets",
        Route::ModLibrary => "mod_library",
        Route::Workshop => "workshop",
        Route::Downloads => "downloads",
        Route::Multiplayer => "multiplayer",
        Route::ModStudio => "mod_studio",
        Route::Dlc => "dlc",
        Route::Saves => "saves",
        Route::Achievements => "achievements",
        Route::Diagnostics => "diagnostics",
        Route::Settings => "settings",
        _ => return None,
    })
}

/// Routes for the env-gated in-app page smoke run (`PDXNEXT_PAGE_SMOKE`).
///
/// `all` (or `1`) walks every route in navigation order; a comma list of
/// route keys (`home,library,mod_library,...`, plus `crash`, `accounts`,
/// `mcp`, `updates`) walks only those. Anything else yields no routes.
pub(crate) fn smoke_routes(spec: &str) -> Vec<Route> {
    let all = [
        Route::Home,
        Route::Library,
        Route::Playsets,
        Route::ModLibrary,
        Route::Workshop,
        Route::Downloads,
        Route::Multiplayer,
        Route::ModStudio,
        Route::Dlc,
        Route::Saves,
        Route::Achievements,
        Route::Crash,
        Route::Diagnostics,
        Route::Settings,
        Route::Accounts,
        Route::Mcp,
        Route::Updates,
    ];
    let spec = spec.trim().to_ascii_lowercase();
    if spec == "all" || spec == "1" {
        return all.to_vec();
    }
    spec.split(',')
        .filter_map(|key| {
            let key = key.trim();
            all.iter().copied().find(|route| match route {
                Route::Crash => key == "crash",
                Route::Accounts => key == "accounts",
                Route::Mcp => key == "mcp",
                Route::Updates => key == "updates",
                Route::Multiplayer => key == "multiplayer",
                _ => route_key(*route) == Some(key),
            })
        })
        .collect()
}

pub(crate) fn parse_restorable_route(key: &str) -> Route {
    match key.trim().to_ascii_lowercase().as_str() {
        "library" => Route::Library,
        "playsets" => Route::Playsets,
        "mod_library" => Route::ModLibrary,
        "workshop" => Route::Workshop,
        "downloads" => Route::Downloads,
        "multiplayer" => Route::Multiplayer,
        "mod_studio" => Route::ModStudio,
        "dlc" => Route::Dlc,
        "saves" => Route::Saves,
        "achievements" => Route::Achievements,
        "diagnostics" => Route::Diagnostics,
        "settings" => Route::Settings,
        _ => Route::Home,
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

#[cfg(test)]
mod tests {
    use super::{parse_restorable_route, route_key, ALL_NAV_ROUTES};
    use crate::contracts::Route;

    #[::core::prelude::v1::test]
    fn restorable_route_roundtrips_and_falls_back_to_home() {
        for route in ALL_NAV_ROUTES {
            let key = route_key(route).expect("main nav route has key");
            assert_eq!(parse_restorable_route(key), route);
        }
        assert_eq!(parse_restorable_route("unknown"), Route::Home);
        assert_eq!(parse_restorable_route("crash"), Route::Home);
    }
}
