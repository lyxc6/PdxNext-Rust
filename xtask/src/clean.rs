//! Whitelisted cleanup of this project's own stale artifacts.
//!
//! Only old preview executables and cargo caches are ever candidates. The
//! running preview, the current and previous (last good) previews, every
//! `src-snapshot-*`, backups and the isolated dev data root are protected. The
//! default is a dry run; `--apply` removes only the listed candidates.

use std::path::Path;

use crate::paths::Context;
use crate::preview;

pub fn clean(context: &Context, apply: bool) -> Result<(), String> {
    let state = preview::State::load(context);
    let preview_dir = context.preview_dir();
    // Full paths of previews that must survive: current, previous (last good)
    // and anything currently running.
    let mut protected: Vec<std::path::PathBuf> = [state.current.clone(), state.previous.clone()]
        .into_iter()
        .flatten()
        .map(|name| preview_dir.join(name))
        .collect();
    protected.extend(running_previews().iter().map(|name| preview_dir.join(name.as_str())));
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&preview_dir) {
        let mut previews: Vec<_> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension().and_then(|ext| ext.to_str()) == Some("exe")
                    && path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with("pdxnext-rust-preview-"))
            })
            .collect();
        previews.sort();
        // Keep the newest two even if the state file is lost.
        let keep = previews.len().saturating_sub(2);
        for path in previews.into_iter().take(keep) {
            if !protected.iter().any(|item| item == &path) {
                candidates.push(path);
            }
        }
    }

    // Cargo incremental caches: regenerable, never user data.
    for profile in ["debug", "release"] {
        let incremental = context.target_dir().join(profile).join("incremental");
        if incremental.is_dir() {
            candidates.push(incremental);
        }
    }
    // Crate sources of the standalone xtask build are regenerable too.
    let xtask_target = context.root.join("xtask").join("target");
    if xtask_target.is_dir() {
        candidates.push(xtask_target);
    }

    if candidates.is_empty() {
        println!("xtask: nothing to clean");
        return Ok(());
    }
    println!(
        "xtask: {} (protected: running + last good preview, snapshots, backups, dev data)",
        if apply { "removing" } else { "would remove (dry run; pass --apply)" }
    );
    let mut removed = 0;
    for path in candidates {
        assert_owned(context, &path)?;
        println!("  {}", path.display());
        if apply {
            let result = if path.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            match result {
                Ok(()) => removed += 1,
                Err(error) => println!("    failed: {error}"),
            }
        }
    }
    if apply {
        println!("xtask: removed {removed} item(s)");
    }
    Ok(())
}

/// Refuse to touch anything outside this project's own artifact/target trees.
fn assert_owned(context: &Context, path: &Path) -> Result<(), String> {
    let resolved = path.to_path_buf();
    let allowed = [
        context.preview_dir(),
        context.target_dir(),
        context.root.join("xtask").join("target"),
    ];
    if allowed
        .iter()
        .any(|root| resolved.starts_with(root))
    {
        Ok(())
    } else {
        Err(format!("refusing to clean outside owned dirs: {}", path.display()))
    }
}

/// Names of preview executables that are currently running.
fn running_previews() -> Vec<String> {
    let mut names = Vec::new();
    let tasklist = std::process::Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq pdxnext-rust-preview*", "/FO", "CSV", "/NH"])
        .output();
    if let Ok(output) = tasklist {
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            if let Some(name) = line.split(',').next() {
                let name = name.trim().trim_matches('"');
                if name.to_ascii_lowercase().ends_with(".exe") {
                    names.push(name.to_string());
                }
            }
        }
    }
    names
}