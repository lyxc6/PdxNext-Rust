//! MCP page: local service, capability keys, client setup and call history.

mod client;
mod editor;
mod history;
mod keys;
mod prelude;
mod render;
mod service;
mod state;
#[cfg(test)]
mod tests;

pub(crate) use render::render;
pub(crate) use state::McpPageState;
