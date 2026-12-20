//! Cargo wrappers. Every one runs under the single build lock, with one target
//! directory and a fixed job count, so parallel agents never race cargo.

use crate::paths::{self, Context};

/// Arguments of a developer build for the selected profile. `--release` has to
/// produce `target/release/pdxnext-rust.exe`, because that is the executable
/// `preview::publish` picks up from `Context::app_exe`.
pub fn build_args(context: &Context) -> Vec<&'static str> {
    let mut args = vec!["build"];
    if context.release {
        args.push("--release");
    }
    args
}

/// Human-readable label of the developer build for the selected profile.
pub fn build_label(context: &Context) -> &'static str {
    if context.release {
        "cargo build --release"
    } else {
        "cargo build"
    }
}

pub fn build(context: &Context) -> Result<(), String> {
    cargo(context, &build_args(context), build_label(context))
}

/// Developer build while the caller already holds the shared build lock.
pub fn build_unlocked(context: &Context) -> Result<(), String> {
    cargo_unlocked(context, &build_args(context), build_label(context))
}

pub fn release(context: &Context) -> Result<(), String> {
    cargo(context, &["build", "--release"], "cargo build --release")
}

/// Runs the test suite in the debug profile, whatever `--release` selects for
/// the preview executable.
pub fn test(context: &Context) -> Result<(), String> {
    cargo(context, &["test"], "cargo test")
}

/// Run `cargo <args>` (plus `-j N --locked`) under the shared lock.
pub fn cargo(context: &Context, args: &[&str], label: &str) -> Result<(), String> {
    paths::build_lock(context, || cargo_unlocked(context, args, label))
}

/// The actual cargo invocation; the caller already holds the build lock.
pub fn cargo_unlocked(context: &Context, args: &[&str], label: &str) -> Result<(), String> {
        let jobs = context.jobs.to_string();
        let mut all: Vec<&str> = args.to_vec();
        all.extend(["-j", jobs.as_str(), "--locked"]);
        let mut command = std::process::Command::new(context.cargo());
        command
            .args(&all)
            .current_dir(&context.root)
            .env("CARGO_TARGET_DIR", context.target_dir())
            .env("CARGO_NET_OFFLINE", "true")
            .env("PDXNEXT_DATA_ROOT", context.dev_data_root());
        println!("xtask: {label} ({})", all.join(" "));
        paths::run_status(command, label)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn debug_is_the_default_profile() {
        let context = Context::new(Path::new("unused"), 2, false);
        assert_eq!(build_args(&context), vec!["build"]);
        assert_eq!(build_label(&context), "cargo build");
        assert!(build_args(&context).iter().all(|arg| *arg != "--release"));
    }

    #[test]
    fn release_flag_selects_the_release_profile_and_executable() {
        let context = Context::new(Path::new("unused"), 2, true);
        assert_eq!(build_args(&context), vec!["build", "--release"]);
        assert_eq!(build_label(&context), "cargo build --release");
        assert!(context.app_exe().ends_with(Path::new("release").join("pdxnext-rust.exe")));
    }
}