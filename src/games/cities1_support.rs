//! Native directory discovery for Cities: Skylines (Steam 255710).
//! The modern Paradox launcher is not required by this game.

use super::fs_util::clean_path;
use super::{
    build_installation, canonical_game_id, discover_from_root, find_launcher_settings,
    parse_relaxed_json, read_text, GameInstallation,
};
use crate::contracts::{AppError, AppResult, ErrorKind};
use serde_json::json;
use std::path::{Path, PathBuf};

fn steam_roots() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("PDXNEXT_STEAM_PATH") {
        if !path.is_empty() {
            candidates.push(PathBuf::from(path));
        }
    }
    candidates.extend(super::registry_steam_paths());
    candidates.extend(super::default_steam_paths());
    candidates
}

pub fn default_game_data_dir() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    if local.is_empty() {
        return None;
    }
    Some(clean_path(
        &PathBuf::from(local)
            .join("Colossal Order")
            .join("Cities_Skylines"),
    ))
}

fn installation(install_root: &Path, app_id: Option<u32>) -> AppResult<GameInstallation> {
    if let Some(settings) = find_launcher_settings(install_root) {
        if let Ok(text) = read_text(&settings) {
            if let Ok(json) = parse_relaxed_json(&text) {
                if let Ok(mut game) = build_installation(&json, &settings, app_id, "steam") {
                    if canonical_game_id(&game.id) == "cities_skylines" {
                        if let Some(default_dir) = default_game_data_dir() {
                            if !game.missing && default_dir.is_dir() {
                                game.user_data_dir = default_dir;
                            }
                        }
                        return Ok(game);
                    }
                }
            }
        }
    }
    let exe = install_root.join("Cities.exe");
    if !exe.is_file() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            "未找到 Cities.exe 或有效启动器配置",
        ));
    }
    let root = json!({
        "gameId": "cities_v2",
        "displayName": "Cities: Skylines",
        "exePath": exe.to_string_lossy().into_owned(),
        "gameDataPath": default_game_data_dir()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| clean_path(&install_root.join("Cities_Skylines_Data")).to_string_lossy().into_owned()),
        "formatVersion": 0,
    });
    // build_installation needs an existing launcher-settings path only to
    // derive its parent; a synthetic in-memory settings path must not be
    // written to the game install.
    let settings_path = install_root.join("launcher").join("launcher-settings.json");
    let game = build_installation(&root, &settings_path, app_id, "steam")?;
    Ok(game)
}

/// Returns None when neither a known install nor the user-data directory
/// exists, so this never manufactures a library entry for a machine without
/// Cities: Skylines 1. It probes paths and metadata only; it never launches.
pub fn discover() -> Option<GameInstallation> {
    let mut roots: Vec<PathBuf> = steam_roots()
        .into_iter()
        .map(|root| root.join("steamapps").join("common").join("Cities_Skylines"))
        .collect();
    for root in roots {
        if root.is_dir() {
            if let Ok(game) = installation(&root, Some(255710)) {
                return Some(game);
            }
            if let Some(game) = discover_from_root(&root, Some(255710), "steam") {
                if canonical_game_id(&game.id) == "cities_skylines" {
                    return Some(game);
                }
            }
        }
    }
    let game_data = default_game_data_dir()?;
    if !game_data.is_dir() {
        return None;
    }
    let root = steam_roots()
        .into_iter()
        .map(|root| root.join("steamapps").join("common").join("Cities_Skylines"))
        .find(|root| root.join("Cities.exe").is_file())?;
    installation(&root, Some(255710)).ok()
}
