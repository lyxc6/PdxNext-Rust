//! Save discovery, lightweight metadata summaries, and safe local backups.
//!
//! Supported layouts: CK3 (`.ck3`), Victoria 3 (`.v3`), EU5 (`.eu5`),
//! Stellaris (`.sav`), Cities: Skylines (`.crp`) and Cities: Skylines II (`.cok`). All scans are
//! read-only. Backups live under `<data_root>/save-backups/`; restoring never
//! overwrites an existing save and deleting a save moves it into `trash/`.

pub mod analysis;
pub mod backup;
pub mod container;
pub mod playset;
pub mod steam_cloud;
pub(crate) mod zip;

pub use analysis::{analyze_save, AnalysisValue, SaveAnalysis};
pub use backup::{
    backup_dir_for_game, backup_quota_bytes, backup_root, backup_usage, cleanup_backups,
    cleanup_candidate_count, list_backup_records, list_backups, list_trash, restore_backup,
    trash_dir_for_game, BackupQuota, BackupRecord, BackupUsage, DEFAULT_BACKUP_QUOTA_BYTES,
    DEFAULT_CLEANUP_KEEP, MAX_BACKUPS_PER_GAME,
};
pub use container::{
    read_save_mods, SaveContainerKind, SaveModEntry, SaveModList, SaveSummary,
};
pub use steam_cloud::{
    formatted_remote_time, local_cloud_status, SteamCloudState, SteamCloudStatus, SteamSyncOutcome,
};

use crate::contracts::{AppError, AppResult, ErrorKind, GameInstallation, SaveEntry};
use crate::games;
use crate::games::fs_util::norm_key;
use container::{inspect_save_file, read_save_summary};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Result of resolving and listing a game's local save folder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SaveScanState {
    /// No verified directory layout exists for this game.
    #[default]
    Unsupported,
    /// None of the configured save directories exists yet.
    NoDirectory,
    /// A save directory exists, but it contains no matching save files.
    Empty,
    /// At least one matching save file was listed.
    Ready,
    /// The page requested a scan and the filesystem returned an error.
    Failed,
}

pub fn backup_save(
    game: &GameInstallation,
    save_id: &str,
    data_root: &Path,
) -> AppResult<SaveEntry> {
    let rows = scan_save_files(game, data_root)?;
    let entry = rows
        .iter()
        .find(|entry| entry.id == save_id)
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, format!("未找到存档: {save_id}")))?;
    backup::create_backup_from_entry(game, entry, data_root)
}

pub fn trash_save(
    game: &GameInstallation,
    save_id: &str,
    data_root: &Path,
) -> AppResult<SaveEntry> {
    let rows = scan_save_files(game, data_root)?;
    let entry = rows
        .iter()
        .find(|entry| entry.id == save_id)
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, format!("未找到存档: {save_id}")))?;
    backup::trash_save_entry(game, entry, data_root)
}

fn canonical_game_id(game: &GameInstallation) -> String {
    games::canonical_game_id(&game.id).to_ascii_lowercase()
}

fn relative_save_dir(game_id: &str) -> Option<&'static str> {
    match game_id {
        "ck3" | "victoria3" | "eu5" | "stellaris" => Some("save games"),
        "cities_skylines" | "cities_skylines_2" => Some("Saves"),
        _ => None,
    }
}

fn fallback_primary_dir(game_id: &str) -> Option<PathBuf> {
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from)?;
    let documents = std::env::var_os("PDX_DOCUMENTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| profile.join("Documents"));
    Some(match game_id {
        "ck3" => documents
            .join("Paradox Interactive")
            .join("Crusader Kings III")
            .join("save games"),
        "victoria3" => documents
            .join("Paradox Interactive")
            .join("Victoria 3")
            .join("save games"),
        "eu5" => documents
            .join("Paradox Interactive")
            .join("Europa Universalis V")
            .join("save games"),
        "stellaris" => documents
            .join("Paradox Interactive")
            .join("Stellaris")
            .join("save games"),
        "cities_skylines_2" => profile
            .join("AppData")
            .join("LocalLow")
            .join("Colossal Order")
            .join("Cities Skylines II")
            .join("Saves"),
        "cities_skylines" => std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| profile.join("AppData").join("Local"))
            .join("Colossal Order")
            .join("Cities_Skylines")
            .join("Saves"),
        _ => return None,
    })
}

fn ends_with_dir_name(path: &Path, name: &str) -> bool {
    path.file_name()
        .and_then(|value| value.to_str())
        .map(|value| value.eq_ignore_ascii_case(name))
        .unwrap_or(false)
}

/// Resolve existing save directories for a game, honoring the installation's
/// `user_data_dir` first and then the documented Windows fallback location.
pub fn save_dirs(game: &GameInstallation) -> AppResult<Vec<PathBuf>> {
    let game_id = canonical_game_id(game);
    let Some(relative) = relative_save_dir(&game_id) else {
        return Ok(Vec::new());
    };
    let mut primary = Vec::new();
    if ends_with_dir_name(&game.user_data_dir, "save games")
        || ends_with_dir_name(&game.user_data_dir, "Saves")
    {
        primary.push(game.user_data_dir.clone());
    } else if !game.user_data_dir.as_os_str().is_empty() {
        primary.push(game.user_data_dir.join(relative));
    }
    let mut seen = std::collections::HashSet::new();
    let mut dirs = Vec::new();
    for candidate in primary {
        if candidate.is_dir() && seen.insert(norm_key(&candidate)) {
            dirs.push(candidate);
        }
    }
    if !dirs.is_empty() {
        return Ok(dirs);
    }
    if let Some(fallback) = fallback_primary_dir(&game_id) {
        if fallback.is_dir() {
            dirs.push(fallback);
        }
    }
    Ok(dirs)
}

/// Where this game's saves are expected to live, even before the first save
/// creates the folder. The configured installation location wins; an empty
/// configuration falls back to the documented Windows location.
pub fn expected_save_dir(game: &GameInstallation) -> Option<PathBuf> {
    let game_id = canonical_game_id(game);
    let relative = relative_save_dir(&game_id)?;
    if ends_with_dir_name(&game.user_data_dir, "save games")
        || ends_with_dir_name(&game.user_data_dir, "Saves")
    {
        Some(game.user_data_dir.clone())
    } else if !game.user_data_dir.as_os_str().is_empty() {
        Some(game.user_data_dir.join(relative))
    } else {
        fallback_primary_dir(&game_id)
    }
}

pub fn save_location_description(game: &GameInstallation) -> Option<PathBuf> {
    save_dirs(game)
        .ok()
        .and_then(|dirs| dirs.into_iter().next())
        .or_else(|| expected_save_dir(game))
}

pub fn supports_local_saves(game: &GameInstallation) -> bool {
    relative_save_dir(&canonical_game_id(game)).is_some()
}

/// A valid marker means the game has advertised its own resume target.
pub fn has_continue_marker(game: &GameInstallation) -> bool {
    if game.user_data_dir.as_os_str().is_empty() {
        return false;
    }
    let Ok(file) = std::fs::File::open(game.user_data_dir.join("continue_game.json")) else {
        return false;
    };
    const MAX_MARKER_BYTES: u64 = 256 * 1024;
    let mut bytes = Vec::new();
    if file.take(MAX_MARKER_BYTES + 1).read_to_end(&mut bytes).is_err()
        || bytes.len() as u64 > MAX_MARKER_BYTES
    {
        return false;
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    serde_json::from_slice::<serde_json::Value>(bytes).ok().is_some_and(|marker| {
        marker.get("title").and_then(serde_json::Value::as_str)
            .is_some_and(|title| !title.trim().is_empty())
    })
}

pub fn save_id_for_path(path: &Path) -> String {
    let key = norm_key(path);
    format!("save-{:016x}", games::fs_util::fnv1a64(key.as_bytes()))
}

pub fn save_summary(path: &Path) -> AppResult<SaveSummary> {
    read_save_summary(path, None)
}

fn extensions_for_game(game_id: &str) -> &'static [&'static str] {
    match game_id {
        "ck3" => &["ck3"],
        "victoria3" => &["v3"],
        "eu5" => &["eu5"],
        "stellaris" => &["sav"],
        "cities_skylines_2" => &["cok"],
        "cities_skylines" => &["crp"],
        _ => &[],
    }
}

fn max_depth_for_game(game_id: &str) -> usize {
    match game_id {
        "stellaris" => 2,
        "cities_skylines_2" => 1,
        _ => 0,
    }
}

fn walk_save_files(
    directory: &Path,
    depth: usize,
    max_depth: usize,
    extensions: &[&str],
    output: &mut Vec<PathBuf>,
) -> AppResult<()> {
    let entries = std::fs::read_dir(directory).map_err(|error| AppError::path(directory, error))?;
    for entry in entries {
        // A single unreadable entry must not hide the saves next to it.
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_file() {
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if extensions.iter().any(|candidate| *candidate == extension) {
                output.push(path);
            }
        } else if kind.is_dir() && depth < max_depth {
            // Only the root folder decides whether the whole scan failed; a
            // nested folder that cannot be read is skipped.
            let _ = walk_save_files(&path, depth + 1, max_depth, extensions, output);
        }
    }
    Ok(())
}

fn summary_to_entry(
    game_id: &str,
    summary: SaveSummary,
    backup_path: Option<PathBuf>,
) -> SaveEntry {
    let id = save_id_for_path(&summary.path);
    SaveEntry {
        id,
        game_id: game_id.to_string(),
        path: summary.path,
        file_name: summary.file_name,
        size_bytes: summary.size_bytes,
        modified: summary.modified,
        in_game_date: summary.in_game_date,
        version: summary.version,
        player: summary.player,
        country: summary.country,
        is_backup: false,
        backup_path,
    }
}

fn scan_save_files_inner(
    game: &GameInstallation,
    data_root: &Path,
) -> AppResult<(Vec<SaveEntry>, SaveScanState)> {
    let game_id = canonical_game_id(game);
    let extensions = extensions_for_game(&game_id);
    if extensions.is_empty() {
        return Ok((Vec::new(), SaveScanState::Unsupported));
    }
    let dirs = save_dirs(game)?;
    if dirs.is_empty() {
        return Ok((Vec::new(), SaveScanState::NoDirectory));
    }
    let max_depth = max_depth_for_game(&game_id);
    let mut files = Vec::new();
    for dir in dirs {
        walk_save_files(&dir, 0, max_depth, extensions, &mut files)?;
    }
    if files.is_empty() {
        return Ok((Vec::new(), SaveScanState::Empty));
    }
    files.sort();
    files.dedup_by(|left, right| norm_key(left) == norm_key(right));

    let mut latest_backup: HashMap<String, (String, PathBuf)> = HashMap::new();
    if let Ok(records) = backup::scan_backup_records(data_root) {
        for record in records {
            if record.in_trash
                || record.parse_error.is_some()
                || record.original_path.as_os_str().is_empty()
            {
                continue;
            }
            let key = norm_key(&record.original_path);
            match latest_backup.get(&key) {
                Some((created, _)) if created >= &record.created_utc => {}
                _ => {
                    latest_backup.insert(key, (record.created_utc, record.backup_path));
                }
            }
        }
    }

    let mut entries = Vec::new();
    for path in files {
        let Ok(summary) = inspect_save_file(&path) else {
            continue;
        };
        let backup_path = latest_backup
            .get(&norm_key(&path))
            .map(|(_, backup)| backup.clone());
        entries.push(summary_to_entry(&game_id, summary, backup_path));
    }
    entries.sort_by(|left, right| {
        right.modified.cmp(&left.modified).then_with(|| {
            left.file_name
                .to_lowercase()
                .cmp(&right.file_name.to_lowercase())
        })
    });
    let state = if entries.is_empty() {
        SaveScanState::Empty
    } else {
        SaveScanState::Ready
    };
    Ok((entries, state))
}

/// List files newest first without opening any save body.
pub fn scan_save_files(game: &GameInstallation, data_root: &Path) -> AppResult<Vec<SaveEntry>> {
    scan_save_files_inner(game, data_root).map(|(entries, _)| entries)
}

/// List files together with whether the save directory is missing, empty or
/// populated so the page does not show one generic empty state for all three.
pub fn scan_save_files_with_state(
    game: &GameInstallation,
    data_root: &Path,
) -> AppResult<(Vec<SaveEntry>, SaveScanState)> {
    scan_save_files_inner(game, data_root)
}

/// Complete the second stage, retaining file rows even if metadata cannot be read.
pub fn enrich_save_files(entries: &mut [SaveEntry]) {
    for entry in entries {
        if let Ok(summary) = save_summary(&entry.path) {
            entry.in_game_date = summary.in_game_date;
            entry.version = summary.version;
            entry.player = summary.player;
            entry.country = summary.country;
        }
    }
}

pub fn scan_saves(game: &GameInstallation, data_root: &Path) -> AppResult<Vec<SaveEntry>> {
    let mut entries = scan_save_files(game, data_root)?;
    enrich_save_files(&mut entries);
    Ok(entries)
}

/// Convenience wrapper that resolves a discovered installation by game id.
/// Returns an empty list when the game is not installed.
pub fn scan_saves_by_id(game_id: &str, data_root: &Path) -> AppResult<Vec<SaveEntry>> {
    let Some(game) = games::probe_game(game_id)? else {
        return Ok(Vec::new());
    };
    scan_saves(&game, data_root)
}

#[allow(dead_code)]
fn entry_from_summary(game_id: &str, summary: SaveSummary) -> SaveEntry {
    summary_to_entry(game_id, summary, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_stable_and_path_based() {
        let first = save_id_for_path(Path::new(r"G:\Saves\A.ck3"));
        let second = save_id_for_path(Path::new(r"g:/saves/a.ck3"));
        assert_eq!(first, second);
        assert!(first.starts_with("save-"));
        let third = save_id_for_path(Path::new(r"G:\Saves\B.ck3"));
        assert_ne!(first, third);
    }
}
