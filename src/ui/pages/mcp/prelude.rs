//! Shared imports for MCP page submodules.

pub(super) use super::super::*;
pub(super) use crate::mcp;
pub(super) use crate::mcp::keys::{Capability, KeyGrant, KeyInfo};
pub(super) use crate::store::McpRepo;
pub(super) use std::path::PathBuf;
pub(super) use std::rc::Rc;
pub(super) use gpui_kit::prelude::FluentBuilder as _;
pub(super) use gpui_kit::component::button::{
    Button, ButtonVariant, ButtonVariants as _, Toggle, ToggleGroup,
};
pub(super) use gpui_kit::component::collapsible::Collapsible;
pub(super) use gpui_kit::component::label::Label;
pub(super) use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
pub(super) use gpui_kit::component::switch::Switch;
pub(super) use gpui_kit::component::WindowExt as _;

pub(super) use crate::ui::theme;
pub(super) use crate::ui::motion;
pub(super) use crate::ui::pages::settings::SettingsSection;
