//! Shared imports for Home page submodules.

pub(super) use super::super::*;
pub(super) use super::home_news;
pub(super) use crate::contracts::AppError;
pub(super) use gpui::Window;
pub(super) use gpui_kit::base::StyledExt as _;
pub(super) use gpui_kit::component::button::{Button as KitButton, ButtonCustomVariant, ButtonVariants as _};
pub(super) use gpui_kit::prelude::FluentBuilder as _;
pub(super) use gpui_kit::component::Disableable as _;
pub(super) use gpui_kit::component::IconName;
pub(super) use gpui_kit::component::label::Label;
pub(super) use gpui_kit::StatefulInteractiveElement as _;
pub(super) use std::cell::Cell;
pub(super) use std::path::Path;
pub(super) use std::rc::Rc;

pub(super) use crate::ui::theme;
pub(super) use crate::ui::shell::{AppView, LoadState};
pub(super) use crate::ui::motion;
