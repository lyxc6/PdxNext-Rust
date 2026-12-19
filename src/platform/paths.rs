//! Application data-root resolution shared by the UI and MCP helper.

use std::env;
use std::fs;
use std::path::PathBuf;

pub const DATA_ROOT_ENV: &str = "PDXNEXT_DATA_ROOT";

/// Resolve the new application's data directory.
///
/// Priority: explicit environment override → installed data mode marker →
/// `%LOCALAPPDATA%\PdxNext-Rust\data` for source builds and portable runs.
pub fn data_root() -> PathBuf {
    if let Some(value) = env::var_os(DATA_ROOT_ENV) {
        if !value.is_empty() {
            return PathBuf::from(value);
        }
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            if let Ok(marker) = fs::read_to_string(dir.join("install-mode.txt")) {
                let marker = marker.trim().to_ascii_lowercase();
                if marker == "permachine" {
                    if let Some(local) = env::var_os("LOCALAPPDATA") {
                        return PathBuf::from(local).join("PdxNext-Data");
                    }
                } else if marker == "peruser" {
                    return dir.join("data");
                }
            }
        }
    }
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::temp_dir())
        .join("PdxNext-Rust")
        .join("data")
}

pub fn ensure_data_root() -> std::io::Result<PathBuf> {
    let root = data_root();
    fs::create_dir_all(&root)?;
    Ok(root)
}
