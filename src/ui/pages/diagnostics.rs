//! Diagnostics page: live performance charts, storage, environment and logs.

mod actions;
mod charts;
mod environment;
mod helpers;
mod log_actions;
mod logs;
mod model;
mod prelude;
mod render;
mod runtime;
mod state;
mod storage;
#[cfg(test)]
mod tests;

pub(crate) use state::DiagnosticsView;
