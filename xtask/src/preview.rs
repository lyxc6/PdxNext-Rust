//! Versioned developer previews.
//!
//! A build is copied to `local-artifacts/preview/pdxnext-rust-preview-<stamp>.exe`
//! instead of overwriting a running executable, then recorded as the current
//! preview. If starting it fails the previous good preview stays current, so a
//! broken build never removes a working one.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::paths::{self, Context};

/// What the preview folder currently points at.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub current: Option<String>,
    pub previous: Option<String>,
    pub history: Vec<String>,
    /// Newest build, not yet confirmed by a successful start.
    pub pending: Option<String>,
}

impl State {
    pub fn load(context: &Context) -> Self {
        let Some(text) = paths::read_text(&context.state_file()) else {
            return Self::default();
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            return Self::default();
        };
        let names = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
        Self {
            current: names("current"),
            previous: names("previous"),
            history: value
                .get("history")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            pending: names("pending"),
        }
    }
}

pub fn save(context: &Context, state: &State) {
    let value = json!({
        "current": state.current,
        "previous": state.previous,
        "history": state.history,
        "pending": state.pending,
    });
    let text = serde_json::to_string_pretty(&value).unwrap_or_default();
    let _ = paths::atomic_write(&context.state_file(), text.as_bytes());
}

/// Copy the freshly built executable into a new versioned preview and make it
/// current, keeping the old one as the rollback target.
pub fn publish(context: &Context, state: &mut State) -> Result<PathBuf, String> {
    let source = context.app_exe();
    if !source.is_file() {
        return Err(format!(
            "built executable missing at {} (run `cargo xtask build` first)",
            source.display()
        ));
    }
    let directory = context.preview_dir();
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("create {}: {error}", directory.display()))?;
    let mut stamp = paths::timestamp();
    let mut name = format!("pdxnext-rust-preview-{stamp}.exe");
    let mut counter = 1;
    while directory.join(&name).exists() {
        stamp = format!("{}-{counter}", paths::timestamp());
        name = format!("pdxnext-rust-preview-{stamp}.exe");
        counter += 1;
    }
    let destination = directory.join(&name);
    paths::atomic_copy(&source, &destination)?;

    // Stage the build as pending. `confirm` promotes it to current only after
    // it starts, so a build that fails to launch never replaces a good one.
    state.pending = Some(name.clone());
    println!("xtask: built preview {name}");
    Ok(destination)
}

/// Promote the pending build to current after it started successfully.
pub fn confirm(state: &mut State) {
    let Some(pending) = state.pending.take() else {
        return;
    };
    if let Some(current) = state.current.replace(pending.clone()) {
        state.previous = Some(current.clone());
        if !state.history.contains(&current) {
            state.history.push(current);
        }
    }
}

/// Start a preview executable with an isolated data root.
pub fn start(
    exe: &Path,
    data_root: Option<&str>,
    app_args: &[String],
) -> Result<std::process::Child, String> {
    let root = data_root
        .map(PathBuf::from)
        .unwrap_or_else(|| paths::repo_root().join("local-artifacts").join("dev-data"));
    std::fs::create_dir_all(&root)
        .map_err(|error| format!("create data root {}: {error}", root.display()))?;
    let mut command = std::process::Command::new(exe);
    command
        .args(app_args)
        .arg("--data-root")
        .arg(&root)
        .current_dir(paths::repo_root())
        .env("PDXNEXT_DATA_ROOT", &root);
    println!(
        "xtask: starting {} (data root {})",
        exe.display(),
        root.display()
    );
    paths::spawn_detached(command, "start preview")
}

/// Repoint the preview at the previous good build.
pub fn rollback(state: &mut State) -> Result<(), String> {
    let previous = state
        .previous
        .clone()
        .ok_or_else(|| "no previous preview to roll back to".to_string())?;
    let old_current = state.current.replace(previous.clone());
    state.previous = old_current;
    println!("xtask: rolled back to {previous}");
    Ok(())
}