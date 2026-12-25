//! PdxNext product UI. File ownership: UI workstream (`src/ui/**`).

mod data;
mod design;
mod home;
mod pages;
mod shared;
mod shell;


pub(crate) use design::{motion, theme};
pub use design::palette;
pub use shell::{UnloadedPreviewConfig, UnloadedPreviewState};

use crate::contracts::Route;
use crate::model::LaunchOptions;

/// Launch the product shell. `Some(options)` keeps the demo and explicit
/// `--user-dir` test entries; `None` enters product discovery.
pub fn run_app(options: LaunchOptions) {
    shell::open_product_window(Some(options));
}

/// No-argument product entry. Discovers installed games (currently the
/// bootstrap adapter discovers HOI4; full multi-game discovery is wired as the
/// games module lands) and opens the complete product shell.
pub fn run_product() {
    shell::open_product_window(None);
}

/// Dedicated unloaded-state viewer launcher. Opens the real product shell
/// frozen in the requested unloaded state without scanning games or writing
/// back route/settings changes.
pub fn run_unloaded_preview(config: UnloadedPreviewConfig) {
    shell::open_product_window_with_preview(None, Some(config));
}

/// Parse a route key (including secondary routes such as `crash`, `accounts`,
/// `mcp`, `updates`) for the unloaded-state preview launcher.
pub fn parse_preview_route(key: &str) -> Option<Route> {
    shell::smoke_routes(key).into_iter().next()
}