//! Saves & backups page family.

mod actions;
mod analysis;
mod cloud;
mod interactions;
mod preview;
mod render;
mod rows;
mod state;
mod table;

#[cfg(test)]
mod tests;

mod util;

#[cfg(test)]
use crate::ui::shell::AppView;

pub(crate) use render::render;
pub(crate) use state::{Operation, SavesPage};

#[cfg(test)]
pub(super) use rows::Row;
#[cfg(test)]
pub(super) use state::SortKey;

#[cfg(test)]
pub(super) use state::AutoScanGate;

