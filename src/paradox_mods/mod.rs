//! Paradox Mods catalog and playset integration.

pub mod account;
pub mod catalog;
pub mod download_runner;
pub mod download_service;
pub mod downloads;
pub mod host;
mod install;
pub mod sdk;
pub mod service;
pub mod sync;
pub mod sync_store;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Steam,
    Paradox,
    Manual,
}

pub fn source_id(id: &str) -> Option<&str> {
    let lower = id.to_ascii_lowercase();
    for prefix in ["pdx:", "pdx_mods:", "pdx/", "pdx_mods/", "paradox:"] {
        if lower.starts_with(prefix) {
            let suffix = &id[prefix.len()..];
            return (!suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit()))
                .then_some(suffix);
        }
    }
    None
}

/// Namespaces confirmed by a nonempty anonymous Paradox catalog response.
pub fn catalog_game_id(game_id: &str) -> Option<&'static str> {
    Some(match game_id {
        "ck3" => "ck3",
        "victoria3" => "victoria3",
        "stellaris" => "stellaris",
        "eu4" => "eu4",
        "hoi4" => "hoi4",
        "imperator_rome" => "imperator_rome",
        "cities_skylines" | "cities_v2" => "cities_skylines",
        "cities_skylines_2" => "cities_skylines_2",
        "aow4" => "aow4",
        "aow_planetfall" => "aow_planetfall",
        "surviving_mars" => "surviving_mars",
        "surviving_mars_relaunched" => "surviving_mars_relaunched",
        "surviving_the_aftermath" | "surviving_aftermath" => "surviving_aftermath",
        "star_trek_infinite" | "infinite" => "infinite",
        "empire_of_sin" => "empire_of_sin",
        _ => return None,
    })
}
