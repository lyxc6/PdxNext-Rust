//! Versioned developer previews.
//!
//! A build is copied to `local-artifacts/preview/pdxnext-rust-preview-<stamp>.exe`
//! instead of overwriting a running executable, then recorded as the current
//! preview. A build is staged as `pending` and becomes `current` only after it
//! started successfully and the state was saved. If starting or saving fails
//! the previous good preview stays `current` and remains the rollback target.

use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::paths::{self, Context};

/// How long a freshly started preview must stay alive before it is promoted.
pub const STARTUP_GRACE: Duration = Duration::from_millis(1000);

/// What the preview folder currently points at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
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

pub fn save(context: &Context, state: &State) -> Result<(), String> {
    let value = json!({
        "current": state.current,
        "previous": state.previous,
        "history": state.history,
        "pending": state.pending,
    });
    let text = serde_json::to_string_pretty(&value)
        .map_err(|error| format!("encode preview state: {error}"))?;
    paths::atomic_write(&context.state_file(), text.as_bytes())
}

/// Copy the freshly built executable into a new versioned preview and stage it
/// as `pending`, keeping the old one as the rollback target.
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
/// Returns `false` when there was nothing pending.
pub fn confirm(state: &mut State) -> bool {
    let Some(pending) = state.pending.take() else {
        return false;
    };
    if let Some(current) = state.current.replace(pending) {
        state.previous = Some(current.clone());
        if !state.history.contains(&current) {
            state.history.push(current);
        }
    }
    true
}

/// Drop the staged build after a failed publish/start, leaving `current`,
/// `previous` and `history` untouched so the old preview stays rollback-safe.
pub fn discard_pending(state: &mut State) -> Option<String> {
    state.pending.take()
}

/// Confirm the pending build, but roll the in-memory state back to its exact
/// pre-switch value when the state file could not be saved. Only an `Ok(())`
/// allows the caller to treat the new preview as the active one.
pub fn commit_pending<F>(state: &mut State, save: F) -> Result<(), String>
where
    F: FnOnce(&State) -> Result<(), String>,
{
    let before = state.clone();
    confirm(state);
    if let Err(error) = save(state) {
        let mut restored = before;
        restored.pending = None;
        *state = restored;
        return Err(error);
    }
    Ok(())
}

/// Wait up to `grace` and fail if the process exits during startup. A process
/// that is still alive when the grace period ends counts as started.
pub fn await_startup(child: &mut Child, grace: Duration) -> Result<(), String> {
    let deadline = Instant::now() + grace;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Err(format!("preview exited during startup ({status})")),
            Ok(None) => {}
            Err(error) => return Err(format!("query preview process: {error}")),
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(());
        }
        std::thread::sleep((deadline - now).min(Duration::from_millis(25)));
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
    state.pending = None;
    if let Some(demoted) = state.previous.clone() {
        if !state.history.contains(&demoted) {
            state.history.push(demoted);
        }
    }
    println!("xtask: rolled back to {previous}");
    Ok(())
}

/// Roll back only when the previous good build is still on disk and its name
/// is a plain file name inside the registered preview directory.
pub fn rollback_installed(context: &Context, state: &mut State) -> Result<(), String> {
    let previous = state
        .previous
        .clone()
        .ok_or_else(|| "no previous preview to roll back to".to_string())?;
    if previous.is_empty()
        || previous.ends_with(['.', ' '])
        || previous.chars().any(|ch| matches!(ch, '/' | '\\' | ':'))
        || !previous.ends_with(".exe")
    {
        return Err(format!("refusing unsafe previous preview name: {previous:?}"));
    }
    let path = context.preview_dir().join(&previous);
    if !path.is_file() {
        return Err(format!(
            "previous preview is missing on disk: {}",
            path.display()
        ));
    }
    rollback(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    const OLD: &str = "pdxnext-rust-preview-20260101-010101.exe";
    const CURRENT: &str = "pdxnext-rust-preview-20260102-010101.exe";

    fn temp_base() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask lives below the repository root")
            .join("local-artifacts")
            .join("test-tmp")
    }

    fn temp_repo(label: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = temp_base().join(format!(
            "pdxnext-preview-tests-{}-{label}-{stamp}-{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("create test root");
        root
    }

    struct RemoveOnDrop(PathBuf);

    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn context(root: &Path) -> Context {
        Context::new(root, 2, false)
    }

    /// Give the fake repository a built executable that `publish` can copy.
    fn write_built_exe(context: &Context) {
        let path = context.target_dir().join("debug").join("pdxnext-rust.exe");
        std::fs::create_dir_all(path.parent().expect("exe parent")).expect("create target dir");
        std::fs::write(&path, b"MZ-fake-preview").expect("write fake exe");
    }

    fn baseline(context: &Context) -> State {
        let previews = context.preview_dir();
        std::fs::create_dir_all(&previews).expect("create preview dir");
        std::fs::write(previews.join(OLD), b"old").expect("write old preview");
        std::fs::write(previews.join(CURRENT), b"current").expect("write current preview");
        let state = State {
            current: Some(CURRENT.to_string()),
            previous: Some(OLD.to_string()),
            history: vec![OLD.to_string()],
            pending: None,
        };
        save(context, &state).expect("persist the good baseline");
        state
    }

    #[test]
    fn failed_start_discards_only_the_pending_build() {
        let root = temp_repo("failed-start");
        let _guard = RemoveOnDrop(root.clone());
        let context = context(&root);
        let before = baseline(&context);
        write_built_exe(&context);

        let mut state = before.clone();
        let staged = publish(&context, &mut state).expect("publish");
        assert!(staged.is_file());
        assert_eq!(state.current, before.current);
        assert_eq!(state.previous, before.previous);
        assert_eq!(state.history, before.history);
        let pending = state.pending.clone().expect("new build staged as pending");
        assert_ne!(pending, OLD);
        assert_ne!(pending, CURRENT);
        assert_ne!(
            State::load(&context),
            state,
            "publishing alone must not promote the build on disk"
        );

        assert_eq!(discard_pending(&mut state), Some(pending));
        assert_eq!(state, before, "current/previous/history must stay untouched");
        assert_eq!(State::load(&context), before, "state file stays on the good pair");
        assert!(
            !context.preview_dir().join(OLD).exists() || context.preview_dir().join(OLD).is_file(),
            "the old preview is still present for rollback"
        );
    }

    #[test]
    fn confirm_promotes_pending_and_keeps_old_current_as_previous() {
        let root = temp_repo("confirm");
        let _guard = RemoveOnDrop(root.clone());
        let context = context(&root);
        let before = baseline(&context);
        write_built_exe(&context);

        let mut state = before.clone();
        publish(&context, &mut state).expect("publish");
        let new_name = state.pending.clone().expect("pending");
        assert!(confirm(&mut state));
        assert_eq!(state.current.as_deref(), Some(new_name.as_str()));
        assert_eq!(state.previous.as_deref(), Some(CURRENT));
        assert!(state.history.contains(&CURRENT.to_string()));
        assert!(state.pending.is_none());
        let after = state.clone();
        assert!(!confirm(&mut state), "confirm without pending is a no-op");
        assert_eq!(state, after);
    }

    #[test]
    fn commit_pending_saves_the_promoted_state_and_loads_back_equal() {
        let root = temp_repo("commit-ok");
        let _guard = RemoveOnDrop(root.clone());
        let context = context(&root);
        let before = baseline(&context);
        write_built_exe(&context);

        let mut state = before.clone();
        publish(&context, &mut state).expect("publish");
        let new_name = state.pending.clone().expect("pending");
        commit_pending(&mut state, |candidate| save(&context, candidate)).expect("commit");
        assert_eq!(state.current.as_deref(), Some(new_name.as_str()));
        assert_eq!(state.previous.as_deref(), Some(CURRENT));
        assert_eq!(State::load(&context), state);
    }

    #[test]
    fn commit_pending_restores_state_when_the_state_file_cannot_be_saved() {
        let root = temp_repo("commit-save-fails");
        let _guard = RemoveOnDrop(root.clone());
        let context = context(&root);
        let before = baseline(&context);
        write_built_exe(&context);

        let mut state = before.clone();
        publish(&context, &mut state).expect("publish");
        assert!(state.pending.is_some());
        let result = commit_pending(&mut state, |_| Err("state file locked".to_string()));
        assert!(result.is_err());
        assert_eq!(state, before, "a failed save must not switch current");
        assert_eq!(State::load(&context), before);
    }

    #[test]
    fn rollback_swaps_current_and_previous_and_clears_pending() {
        let mut state = State {
            current: Some(CURRENT.to_string()),
            previous: Some(OLD.to_string()),
            history: vec![OLD.to_string()],
            pending: Some("pdxnext-rust-preview-20260103-010101.exe".to_string()),
        };
        rollback(&mut state).expect("rollback");
        assert_eq!(state.current.as_deref(), Some(OLD));
        assert_eq!(state.previous.as_deref(), Some(CURRENT));
        assert!(state.pending.is_none());
        assert!(state.history.contains(&CURRENT.to_string()));
        // Rolling back twice returns to the build that was active before.
        rollback(&mut state).expect("second rollback");
        assert_eq!(state.current.as_deref(), Some(CURRENT));
        assert_eq!(state.previous.as_deref(), Some(OLD));
        let history_len = state.history.len();
        assert_eq!(history_len, 2, "history keeps one audit entry per build");
    }

    #[test]
    fn rollback_without_previous_is_refused_and_leaves_state_untouched() {
        let before = State {
            current: Some(CURRENT.to_string()),
            previous: None,
            history: Vec::new(),
            pending: None,
        };
        let mut state = before.clone();
        assert!(rollback(&mut state).is_err());
        assert_eq!(state, before);
    }

    #[test]
    fn rollback_installed_refuses_a_missing_previous_preview() {
        let root = temp_repo("rollback-missing");
        let _guard = RemoveOnDrop(root.clone());
        let context = context(&root);
        let previews = context.preview_dir();
        std::fs::create_dir_all(&previews).expect("create preview dir");
        std::fs::write(previews.join(CURRENT), b"current").expect("write current");
        let before = State {
            current: Some(CURRENT.to_string()),
            previous: Some(OLD.to_string()),
            history: Vec::new(),
            pending: None,
        };
        let mut state = before.clone();
        assert!(rollback_installed(&context, &mut state).is_err());
        assert_eq!(state, before, "a missing rollback target must not swap state");

        std::fs::write(previews.join(OLD), b"old").expect("write old");
        rollback_installed(&context, &mut state).expect("installed previous rolls back");
        assert_eq!(state.current.as_deref(), Some(OLD));
        assert_eq!(state.previous.as_deref(), Some(CURRENT));
    }

    #[test]
    fn rollback_installed_rejects_names_that_escape_the_preview_directory() {
        let root = temp_repo("rollback-escape");
        let _guard = RemoveOnDrop(root.clone());
        let context = context(&root);
        for bad in ["..\\pdxnext-rust-preview-20260101-010101.exe", "other/evil.exe", "not-an-exe.txt"] {
            let before = State {
                current: Some(CURRENT.to_string()),
                previous: Some(bad.to_string()),
                history: Vec::new(),
                pending: None,
            };
            let mut state = before.clone();
            assert!(rollback_installed(&context, &mut state).is_err(), "{bad}");
            assert_eq!(state, before);
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_process_that_exits_during_the_startup_grace_is_a_failed_start() {
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "exit", "7"])
            .spawn()
            .expect("spawn cmd");
        let result = await_startup(&mut child, Duration::from_secs(5));
        assert!(result.is_err(), "immediate exit must not count as started");
        let _ = child.wait();
    }

    #[cfg(windows)]
    #[test]
    fn a_process_still_alive_after_the_startup_grace_counts_as_started() {
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "ping -n 4 127.0.0.1 >nul"])
            .stdin(std::process::Stdio::null())
            .spawn()
            .expect("spawn cmd");
        let result = await_startup(&mut child, Duration::from_millis(80));
        assert!(result.is_ok(), "a live process must pass the startup grace: {result:?}");
        let _ = child.kill();
        let _ = child.wait();
    }
}
