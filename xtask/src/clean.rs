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

use std::path::{Path, PathBuf};

use crate::paths::{self, Context};
use policy::{Report, RunningPreviews};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Preview,
    Deep,
    All,
}

#[derive(Clone, Copy, Debug)]
struct ExtraTarget {
    rel: &'static str,
    contents_only: bool,
    label: &'static str,
}

const DEEP_TARGETS: &[ExtraTarget] = &[
    ExtraTarget {
        rel: "target/debug/build/pdxnext-rust",
        contents_only: false,
        label: "旧主包 debug 构建/PDB",
    },
    ExtraTarget {
        rel: "target/debug/incremental",
        contents_only: false,
        label: "debug 增量编译缓存",
    },
    ExtraTarget {
        rel: "local-artifacts/qa",
        contents_only: true,
        label: "临时 QA 目录内容",
    },
    ExtraTarget {
        rel: "local-artifacts/logs",
        contents_only: true,
        label: "临时日志目录内容",
    },
    ExtraTarget {
        rel: "local-artifacts/tmp",
        contents_only: true,
        label: "临时文件目录内容",
    },
    ExtraTarget {
        rel: "evidence/screenshots",
        contents_only: true,
        label: "未入库验收截图内容",
    },
];

const ALL_EXTRA_TARGETS: &[ExtraTarget] = &[
    ExtraTarget {
        rel: "target/release",
        contents_only: false,
        label: "release 构建产物",
    },
    ExtraTarget {
        rel: "xtask/target",
        contents_only: true,
        label: "xtask 构建产物（自动跳过自身）",
    },
    ExtraTarget {
        rel: "installer/target",
        contents_only: false,
        label: "installer 构建产物",
    },
    ExtraTarget {
        rel: "dist",
        contents_only: false,
        label: "dist 发布包输出",
    },
];

pub fn clean(context: &Context, mode: Mode, apply: bool) -> Result<(), String> {
    if !apply {
        return run(context, mode, false);
    }
    // Deletion holds the same OS lock as xtask-launched cargo, so it waits for an active
    // build and prevents a new build or second --apply overlapping the pass.
    paths::build_lock(context, || run(context, mode, true))
}

fn run(context: &Context, mode: Mode, apply: bool) -> Result<(), String> {
    let state = policy::load_state(context)?;
    let probe = probe_running;
    let plan = policy::plan(context, &state, &probe())?;
    let report = policy::execute(context, &plan, apply, probe)?;
    print_report(&report);
    let mut failures = report.failures.len();

    if matches!(mode, Mode::Deep | Mode::All) {
        let current_exe = std::env::current_exe().ok().and_then(|p| std::fs::canonicalize(p).ok());
        let targets: Vec<ExtraTarget> = match mode {
            Mode::Preview => Vec::new(),
            Mode::Deep => DEEP_TARGETS.to_vec(),
            Mode::All => DEEP_TARGETS
                .iter()
                .chain(ALL_EXTRA_TARGETS.iter())
                .copied()
                .collect(),
        };
        failures += run_extra_targets(&context.root, &targets, apply, current_exe.as_deref());
    }

    if failures == 0 {
        Ok(())
    } else {
        Err(format!("{failures} item(s) could not be removed"))
    }
}

fn run_extra_targets(
    root: &Path,
    targets: &[ExtraTarget],
    apply: bool,
    current_exe: Option<&Path>,
) -> usize {
    let mut found_any = false;
    let mut total_bytes: u64 = 0;
    let mut failures = 0usize;
    let mut skipped = 0usize;

    let heading = if apply {
        "xtask: extra clean (applying; protected: dev-data, sdk, reference, backups, scripts, 3rd-party dep caches, evidence/qa)"
    } else {
        "xtask: extra clean (dry run; pass --apply to delete; protected: dev-data, sdk, reference, backups, scripts, 3rd-party dep caches, evidence/qa)"
    };
    let mut printed_heading = false;

    for target in targets {
        let path = root.join(target.rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            println!("  skipped (symlink): {}", path.display());
            skipped += 1;
            continue;
        }
        let entries: Vec<PathBuf> = if target.contents_only {
            if !meta.is_dir() {
                continue;
            }
            match std::fs::read_dir(&path) {
                Ok(rd) => rd.filter_map(Result::ok).map(|e| e.path()).collect(),
                Err(error) => {
                    println!("    failed: {}: {error}", path.display());
                    failures += 1;
                    continue;
                }
            }
        } else {
            vec![path.clone()]
        };

        if entries.is_empty() {
            continue;
        }
        if !printed_heading {
            println!("{heading}");
            printed_heading = true;
        }
        found_any = true;
        let bytes: u64 = entries.iter().map(|p| path_size_bytes(p)).sum();
        total_bytes = total_bytes.saturating_add(bytes);
        println!(
            "  {}  {}  ({} MB)",
            target.rel,
            target.label,
            format_mb(bytes)
        );
        if apply {
            for entry in entries {
                if let Err(error) = remove_entry_skipping_exe(&entry, current_exe) {
                    println!("    failed: {}: {error}", entry.display());
                    failures += 1;
                }
            }
        }
    }

    if found_any {
        println!(
            "xtask: extra clean {} {} MB (failures: {failures}, skipped: {skipped})",
            if apply { "processed" } else { "would free ~" },
            format_mb(total_bytes)
        );
    } else {
        println!("xtask: extra clean: nothing to clean");
    }
    failures
}

fn remove_entry_skipping_exe(path: &Path, current_exe: Option<&Path>) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|error| format!("inspect: {error}"))?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if meta.is_file() {
        if let Some(exe) = current_exe {
            if let Ok(canon) = std::fs::canonicalize(path) {
                if paths_equal(&canon, exe) {
                    return Ok(());
                }
            }
        }
        return std::fs::remove_file(path).map_err(|error| error.to_string());
    }
    if meta.is_dir() {
        let mut contains_current_exe = false;
        if let Some(exe) = current_exe {
            if let Ok(canon_dir) = std::fs::canonicalize(path) {
                contains_current_exe = policy::is_strict_descendant(exe, &canon_dir);
            }
        }
        if !contains_current_exe {
            return std::fs::remove_dir_all(path).map_err(|error| error.to_string());
        }
        let rd = std::fs::read_dir(path).map_err(|error| error.to_string())?;
        for entry in rd.filter_map(Result::ok) {
            remove_entry_skipping_exe(&entry.path(), current_exe)?;
        }
    }
    Ok(())
}

fn path_size_bytes(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    let mut sum = 0u64;
    if let Ok(rd) = std::fs::read_dir(path) {
        for entry in rd.filter_map(Result::ok) {
            sum = sum.saturating_add(path_size_bytes(&entry.path()));
        }
    }
    sum
}

fn format_mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / (1024.0 * 1024.0))
}

fn paths_equal(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        left == right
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