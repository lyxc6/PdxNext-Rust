//! Read-only probe of real installations using the same backend functions as
//! the product. `cargo run --release --example real_probe -- <temp-data-root>`.

use pdxnext_rust::contracts::GameInstallation;
use pdxnext_rust::games;
use pdxnext_rust::{achievements, crash, dlc, mods, saves, steam, workshop};
use serde_json::json;
use std::path::PathBuf;

fn main() {
    let data_root = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("pdxnext-real-probe-{}", std::process::id()))
        });
    let _ = std::fs::create_dir_all(&data_root);
    let discovered = match games::discover_games() {
        Ok(games) => games,
        Err(error) => {
            eprintln!("discovery failed: {error}");
            std::process::exit(1);
        }
    };
    let libraries = steam::discover_libraries().unwrap_or_default();
    let mut reports = Vec::new();
    for game in &discovered {
        reports.push(probe_game(game, &libraries, &data_root));
    }
    let document = json!({
        "data_root": data_root,
        "discovered": discovered.len(),
        "libraries": libraries,
        "games": reports,
    });
    println!("{}", serde_json::to_string_pretty(&document).unwrap());
}

fn probe_game(
    game: &GameInstallation,
    libraries: &[PathBuf],
    data_root: &std::path::Path,
) -> serde_json::Value {
    let mod_result = mods::scan_mods(game, libraries);
    let workshop_result = workshop::scan_workshop(game, libraries);
    let dlc_result = dlc::scan_dlc(game);
    let save_result = saves::scan_saves(game, data_root);
    let achievement_state = achievements::load_achievements_state(game, data_root);
    let crash_result = crash::analyze_crash(game, data_root);
    let log_result = crash::list_logs(game);
    let enabled_mods = mod_result
        .as_ref()
        .map(|rows| rows.iter().filter(|row| row.enabled).count())
        .ok();
    json!({
        "id": game.id,
        "name": game.display_name,
        "version": game.version,
        "support": game.support,
        "app_id": game.app_id,
        "format_version": game.format_version,
        "install_root": game.install_root,
        "user_data_dir": game.user_data_dir,
        "mods": mod_result.as_ref().map(|rows| rows.len()).ok(),
        "enabled_mods": enabled_mods,
        "mods_error": mod_result.err().map(|error| error.to_string()),
        "workshop": workshop_result.as_ref().map(|rows| rows.len()).ok(),
        "workshop_error": workshop_result.err().map(|error| error.to_string()),
        "dlc": dlc_result.as_ref().map(|rows| rows.len()).ok(),
        "dlc_error": dlc_result.err().map(|error| error.to_string()),
        "saves": save_result.as_ref().map(|rows| rows.len()).ok(),
        "saves_error": save_result.err().map(|error| error.to_string()),
        "achievements": achievement_state.as_ref().map(|state| state.entries.len()).ok(),
        "achievements_unlocked": achievement_state.as_ref().map(|state| state.entries.iter().filter(|row| row.unlocked).count()).ok(),
        "achievements_warning": achievement_state.as_ref().ok().and_then(|state| state.warning.clone()),
        "achievements_error": achievement_state.err().map(|error| error.to_string()),
        "crash_findings": crash_result.as_ref().map(|rows| rows.len()).ok(),
        "crash_error": crash_result.err().map(|error| error.to_string()),
        "logs": log_result.as_ref().map(|rows| rows.len()).ok(),
        "logs_error": log_result.err().map(|error| error.to_string()),
    })
}
