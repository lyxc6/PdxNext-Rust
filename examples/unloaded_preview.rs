//! Dedicated unloaded-state viewer launcher.
//!
//! Run with:
//!   cargo run --example unloaded_preview
//! Optional env overrides:
//!   PDXNEXT_PREVIEW_STATE=discovering|loading|empty
//!   PDXNEXT_PREVIEW_ROUTE=home|library|playsets|mod_library|workshop|downloads|mod_studio|dlc|saves|achievements|crash|diagnostics|settings|accounts|mcp|updates

use std::path::PathBuf;

use pdxnext_rust::contracts::Route;
use pdxnext_rust::ui::{
    parse_preview_route, run_unloaded_preview, UnloadedPreviewConfig, UnloadedPreviewState,
};

fn main() {
    if std::env::var_os("PDXNEXT_DATA_ROOT").is_none() {
        let isolated = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("PdxNext-Rust")
            .join("unloaded-preview");
        std::env::set_var("PDXNEXT_DATA_ROOT", isolated);
    }

    let state = std::env::var("PDXNEXT_PREVIEW_STATE")
        .ok()
        .and_then(|value| UnloadedPreviewState::parse(&value))
        .unwrap_or(UnloadedPreviewState::Loading);

    let initial_route = std::env::var("PDXNEXT_PREVIEW_ROUTE")
        .ok()
        .and_then(|value| parse_preview_route(&value))
        .unwrap_or(Route::Home);

    run_unloaded_preview(UnloadedPreviewConfig {
        state,
        initial_route,
    });
}
