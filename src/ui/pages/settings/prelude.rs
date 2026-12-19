//! Shared imports for settings submodules.

pub(super) use std::cell::Cell;
pub(super) use std::collections::BTreeMap;
pub(super) use std::path::PathBuf;
pub(super) use std::rc::Rc;

pub(super) use gpui_kit::base::StyledExt as _;
pub(super) use gpui_kit::component::button::Button;
pub(super) use gpui_kit::component::color_picker::{ColorPickerEvent, ColorPickerState, ColorSelect};
pub(super) use gpui_kit::component::input::{Input, InputEvent, InputState, NumberInput};
pub(super) use gpui_kit::component::label::Label;
pub(super) use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
pub(super) use gpui_kit::component::searchable_list::{SearchableListItem, SearchableVec};
pub(super) use gpui_kit::component::select::{Select, SelectEvent, SelectState};
pub(super) use gpui_kit::component::switch::Switch;
pub(super) use gpui_kit::prelude::FluentBuilder as _;
pub(super) use gpui_kit::*;

pub(super) use crate::ui::pages::shared_page::{page_motion, segmented_choice};
pub(super) use crate::ui::shared::{
    action_button, pick, styled_text, ButtonKind, Lang, TextKind, Tone,
};
pub(super) use crate::ui::shell::AppView;
pub(super) use crate::ui::theme;
pub(super) use crate::contracts::Route;
pub(super) use crate::ui::motion::{
    self, Easing, MotionMode, MotionPreset, MotionResolution, MotionSpec,
};
pub(super) use crate::ui::palette::{self, Appearance as PaletteAppearance};
pub(super) use crate::settings::{
    apply_always_on_top, clear_workshop_cache, expired_workshop_images, family_installed,
    redact_proxy, resolve_family, resolve_mono_family, validate_background_image,
    validate_backup_directory, validate_proxy, valid_translation_base, AppSettings, BackgroundFit,
    PerformancePreset,
};
pub(super) use crate::store::{normalize_color, normalize_token, CustomTheme, ThemeMode, ThemeRepo};
