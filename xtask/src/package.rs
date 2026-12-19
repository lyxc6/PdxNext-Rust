//! Packaging task - owned by the installer workstream.
//!
//! This file is written by the Inno/installer line (see team order in the
//! delegation). This xtask line keeps the module wired so `cargo xtask package`
//! resolves; the installer line replaces the body with the real packaging run
//! (building the setup executable from the release binary).

use crate::paths::Context;

pub fn package(context: &Context) -> Result<(), String> {
    let _ = context;
    Err(
        "`cargo xtask package` is not implemented yet (owned by the installer workstream)"
            .to_string(),
    )
}