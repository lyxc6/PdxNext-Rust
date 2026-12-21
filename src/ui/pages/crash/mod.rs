//! Crash Analysis page: record list, evidence detail, suspects and file actions.

mod actions;
mod detail;
mod helpers;
mod lifecycle;
mod list;
mod logs;
mod model;
mod prelude;
mod render;
mod suspects;

pub(crate) use model::CrashPageState;

#[cfg(test)]
mod tests;
