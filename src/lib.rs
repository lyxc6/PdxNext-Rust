//! PdxNext-Rust: Paradox game launcher, playset, mod and library manager core.
//!
//! Modules:
//! - [`contracts`]: shared product DTOs, errors and routes.
//! - [`games`], [`playsets`], [`mods`]: multi-game discovery, load files and mod catalogs.
//! - [`ui`]: GPUI product shell and legacy regression workspace.
//! - [`game`], [`model`]: legacy HOI4 workspace retained for regression coverage.

pub mod accounts;
pub mod achievements;
pub mod conditions;
pub mod contracts;
pub mod crash;
pub mod data;
pub mod diagnostics;
pub mod dlc;
pub mod game;
pub mod games;
pub mod launch;
pub mod legacy;
pub mod mcp;
pub mod mod_studio;
pub mod mods;
pub mod multiplayer;
pub mod paradox_mods;
pub mod platform;
pub mod playsets;
pub mod saves;
pub mod settings;
pub mod steam;
pub mod store;
pub mod ui;
pub mod updates;
pub mod workshop;

pub use data::app_data;
pub use legacy::hoi4::model;
pub use platform::paths;
