//! Cargo wrappers. Every one runs under the single build lock, with one target
//! directory and a fixed job count, so parallel agents never race cargo.

use crate::paths::{self, Context};

pub fn build(context: &Context) -> Result<(), String> {
    cargo(context, &["build"], "cargo build")
}

pub fn release(context: &Context) -> Result<(), String> {
    cargo(context, &["build", "--release"], "cargo build --release")
}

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