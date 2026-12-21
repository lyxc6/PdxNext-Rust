//! Game library page family.
//!
//! `render` owns the page orchestration and poster metrics, `grid` the virtual
//! poster list, `detail` the selected-game panel, `cover` the portrait artwork
//! resolution. The regression tests remain under `render/tests`.

mod cover;
mod detail;
mod grid;
mod render;

pub(crate) use cover::GameArtCache;
