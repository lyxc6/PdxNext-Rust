//! Settings page: stable section order, Fluent form controls and theme editor.

mod actions;
mod controls;
mod form;
mod helpers;
mod inputs;
mod launch_args_ui;
mod model;
mod prelude;
mod performance_controls;
mod render;
mod sections;
mod shortcuts;
mod theme_actions;
mod theme_model;
#[cfg(test)]
mod tests;

pub(crate) use inputs::SettingsInputs;
pub(crate) use model::{background_layer, background_object_fit, SettingsSection};
pub(crate) use theme_model::palette_from_theme;
