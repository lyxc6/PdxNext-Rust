//! Shared imports for Updates submodules.

pub(super) use std::path::{Path, PathBuf};
pub(super) use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
pub(super) use std::sync::{Arc, Mutex};
pub(super) use std::time::{Duration, Instant};

pub(super) use gpui_kit::base::Disableable as _;
pub(super) use gpui_kit::component::alert::Alert;
pub(super) use gpui_kit::component::button::{Button, ButtonVariants as _};
pub(super) use gpui_kit::component::progress::Progress;
pub(super) use gpui_kit::component::spinner::Spinner;
pub(super) use gpui_kit::component::WindowExt as _;
pub(super) use gpui_kit::prelude::FluentBuilder as _;
pub(super) use crate::ui::pages::shared_page::format_size;
pub(super) use crate::ui::theme;
pub(super) use gpui_kit::*;

pub(super) use crate::contracts::AppResult;
pub(super) use crate::updates::{self, DownloadProgress, InstallMode, Installation};
pub(super) use crate::ui::motion::{self, MotionResolution, MotionSlot, MotionSpec};

pub(super) use super::super::*;
pub(super) use crate::ui::pages::settings::SettingsSection;
