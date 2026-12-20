//! Whitelisted cleanup of this project's own stale developer artifacts.
//!
//! The policy lives in `clean/policy.rs`; this adapter owns process probing,
//! the shared build lock, and console output. The default is a read-only dry
//! run. `--apply` holds the same OS lock as xtask-launched cargo work, so removal
//! waits for an active xtask build and blocks new ones until the pass ends.
//! Only exact stale preview executables in the registered `local-artifacts/preview`
//! directory can be removed. Cargo caches, target trees, source snapshots,
//! backups, user data, the rollback (current/previous), pending and running
//! previews, and the dev data root are never candidates.

mod policy;
#[cfg(test)]
mod tests;

use crate::paths::{self, Context};
use policy::{Report, RunningPreviews};

pub fn clean(context: &Context, apply: bool) -> Result<(), String> {
    if !apply {
        return run(context, false);
    }
    // Deletion holds the same OS lock as xtask-launched cargo, so it waits for an active
    // build and prevents a new build or second --apply overlapping the pass.
    paths::build_lock(context, || run(context, true))
}

fn run(context: &Context, apply: bool) -> Result<(), String> {
    let state = policy::load_state(context)?;
    let probe = probe_running;
    let plan = policy::plan(context, &state, &probe())?;
    let report = policy::execute(context, &plan, apply, probe)?;
    print_report(&report);
    if report.failures.is_empty() {
        Ok(())
    } else {
        Err(format!("{} item(s) could not be removed", report.failures.len()))
    }
}

fn print_report(report: &Report) {
    if report.planned.is_empty() {
        println!("xtask: nothing to clean");
        return;
    }

    println!(
        "xtask: {} (protected: running, rollback current/previous, pending previews, snapshots, backups, dev data; preview dir only)",
        if report.apply {
            "removing"
        } else {
            "would remove (dry run; pass --apply)"
        }
    );
    for path in &report.planned {
        println!("  {}", path.display());
    }
    for path in &report.skipped {
        println!("  skipped (became protected): {}", path.display());
    }
    for (path, error) in &report.failures {
        println!("    failed: {}: {error}", path.display());
    }
    if report.apply {
        println!(
            "xtask: removed {} item(s), skipped {}, failed {}",
            report.removed.len(),
            report.skipped.len(),
            report.failures.len()
        );
    }
}

/// Ask Windows for the complete process table, then parse it strictly. The
/// process table is consulted both before planning and again immediately
/// before any deletion so a preview that starts concurrently is not removed.
fn probe_running() -> RunningPreviews {
    let output = std::process::Command::new("tasklist")
        .args(["/FO", "CSV", "/NH"])
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => return RunningPreviews::Unavailable(format!("tasklist failed to start: {error}")),
    };
    if !output.status.success() {
        return RunningPreviews::Unavailable(format!("tasklist exited with {}", output.status));
    }
    if !output.stderr.is_empty() {
        return RunningPreviews::Unavailable("tasklist wrote to stderr".to_string());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    match policy::parse_tasklist(&text) {
        Ok(names) => RunningPreviews::Names(names),
        Err(error) => RunningPreviews::Unavailable(error),
    }
}