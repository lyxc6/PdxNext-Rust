//! Product shell: routing, sidebar, window chrome, async actions and overlays.

mod actions;
mod home;
mod home_preview;
mod init;
mod render;
mod routes;
mod prelude;
mod state;
mod unloaded_preview;
mod window;
pub(crate) mod workshop_downloads;
mod downloads;

pub(crate) use routes::game_monogram;
pub(crate) use routes::smoke_routes;
pub use state::{
    AppView, DiagnosticsTab, LibraryFilter, LoadState, ModFilter, ModSort,
    PendingConfirmAction, PlaysetAction,
};
pub use unloaded_preview::{UnloadedPreviewConfig, UnloadedPreviewState};
pub(crate) use window::{open_product_window, open_product_window_with_preview};
