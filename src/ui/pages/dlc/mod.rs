//! DLC page family.

mod actions;
mod cover;
mod details;
mod render;
mod state;

#[cfg(test)]
mod tests;

pub(crate) use render::render;
pub(crate) use state::DlcPage;

