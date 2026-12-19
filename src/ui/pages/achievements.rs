//! Achievements page.
//!
//! docs/design/UI-SPEC.md §4.1 (A+B+C): a compact progress toolbar, a virtual
//! icon list that can switch to a collection wall, and a detail sidebar that
//! becomes a bottom drawer in a narrow window. Rows are Linear-flat: one rail,
//! one 56 DIP icon, a layered title/description/state block and an aligned
//! time/global-rate column. Filtering, rarity, anti-spoiler search and sorting
//! all go through `crate::achievements` so the visible list and keyboard
//! navigation always agree. Translation uses the shared bilingual service and
//! keeps the original above the translation.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _, Toggle, ToggleGroup};
use gpui_kit::component::input::Input;
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use super::*;
use crate::achievements::{
    achievement_masked, matching_indices_with_options, AchievementSort, Rarity, RarityFilter,
};
use crate::contracts::AchievementEntry;
use crate::settings::{BilingualText, TranslationPreferences};

use super::super::shell::AppView;
use super::super::motion;
use super::super::theme;

/// Width of the achievement icon in the list.
const COLUMN_ICON: f32 = 56.0;
/// Width of the unlock time column.
const COLUMN_TIME: f32 = 124.0;
/// Width of the global unlock rate column.
const COLUMN_GLOBAL: f32 = 72.0;
/// Maximum number of description characters shown in a row.
const DESCRIPTION_LIMIT: usize = 140;
/// `app_state` key of the persisted page preferences.
const PREFERENCES_DOCUMENT_KEY: &str = "achievements/page-preferences";
/// Shared duration for the detail enter/exit motion. UI-SPEC §1.5 asks for
/// 140…60 ms for a detail expansion; Standard is the 160 ms rung.
const DETAIL_MOTION: motion::MotionPreset = motion::MotionPreset::Standard;



mod controls;

mod detail;

mod detail_conditions;

mod header;

mod icons;

mod keyboard;

mod navigation;

mod preferences;

mod render;

mod rows;

mod state;

mod tests;

mod text;

mod translation;

pub(crate) use preferences::{icon_prewarm_enabled, icon_warm_epoch, refresh_after_exit, refresh_interval_minutes};

pub(crate) use render::render;

pub(crate) use state::ensure_page_state;
