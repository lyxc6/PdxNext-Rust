//! Local-first achievement discovery.
//!
//! Definitions come from the installed game's achievement scripts, display
//! names/descriptions from the game's own localization files, and icons from
//! the game's artwork (including `_locked`/`_grey`/`_notachieved` variants).
//! Unlock state, time and global percentage come from the Steam client: the
//! live session through a short-lived Steamworks host process, or the
//! client's own local cache. A successful Steam read is saved through the
//! unified SQLite store so the page still works offline; the old
//! `<data_root>/achievement-cache/` JSON files remain a one-shot import and a
//! read-only fallback.
//! When no account data is available those fields stay unknown instead of
//! being reported as locked.

use crate::contracts::{AchievementEntry, AppError, AppResult, ErrorKind, GameInstallation};
use crate::games::fs_util::{atomic_write, read_dir_sorted};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

mod steam_cache;
pub mod steamworks;

pub const ENGLISH_LANGUAGE: &str = "english";
pub const LOCKED_SUFFIXES: [&str; 3] = ["_notachieved", "_locked", "_grey"];
const ICON_EXTENSIONS: [&str; 3] = [".jpg", ".png", ".dds"];
const ICON_LAYOUTS: [&[&str]; 6] = [
    &["game", "gfx", "interface", "icons", "achievements"],
    &[
        "game",
        "main_menu",
        "gfx",
        "interface",
        "icons",
        "achievements",
    ],
    &["gfx", "interface", "icons", "achievements"],
    &["gfx", "interface", "achievements"],
    &["gfx", "achievements"],
    &[
        "Cities2_Data",
        "Content",
        "Game",
        "UI",
        "Media",
        "Game",
        "Achievements",
    ],
];
const MAX_LOCALIZATION_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SCRIPT_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_LOCALIZATION_KEYS: usize = 120_000;
const MAX_DEFINITIONS: usize = 4_000;



mod cache;

mod conditions;

mod definitions;

mod filters;

mod icons;

mod language;

mod localization;

mod localization_refs;

mod state;

mod tests;

mod time;

mod types;

pub use types::*;

pub use cache::{cache_path, read_achievement_cache_from_store, snapshot_document_key, write_achievement_cache, write_achievement_cache_to_store};

pub use conditions::evaluate_achievement;

pub use definitions::availability;

pub use filters::{achievement_masked, filter_achievements, filter_achievements_with_unknown, load_achievements, matching_indices, matching_indices_with_options, search_achievements, sort_achievement_indices, sort_name, summarize_achievements, summarize_achievements_with_unknown};

pub use icons::resolve_icon;

pub use language::detect_language;

pub use state::{load_achievements_cached_preview, load_achievements_state};

pub use time::format_unlock_time_local;
