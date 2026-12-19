//! Imports shared by shell submodules.

pub(super) use std::cell::Cell;
pub(super) use std::collections::{HashMap, HashSet};
pub(super) use std::path::PathBuf;
pub(super) use std::rc::Rc;
pub(super) use std::time::Duration;

pub(super) use gpui_kit::base::StyledExt as _;
pub(super) use gpui_kit::component::input::{InputEvent, InputState};
pub(super) use gpui_kit::component::label::Label;
pub(super) use gpui_kit::prelude::FluentBuilder as _;
pub(super) use gpui_kit::*;

pub(super) use crate::contracts::*;
pub(super) use crate::game;
pub(super) use crate::model::{GameError, LaunchMode, LaunchOptions, ModId, Snapshot};
pub(super) use crate::settings::{AppSettings, SettingsStore};
pub(super) use crate::ui::data;
pub(super) use crate::ui::shared::{
    confirm_modal, pick, toast, ConfirmState, Lang, ToastState, Tone,
};
pub(super) use crate::ui::theme;
pub(super) use super::routes::{
    route_group, route_icon, route_label, ALL_NAV_ROUTES, MAIN_ROUTES,
};
