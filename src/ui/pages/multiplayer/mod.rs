//! Multiplayer page: read-only backend guidance, environment consistency
//! preflight, network health and save snapshot checksums.

mod actions;
mod render;
mod state;

#[cfg(test)]
mod tests;

pub(crate) use render::render;
pub(crate) use state::MultiplayerPage;
