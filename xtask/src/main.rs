//! Developer tasks for PdxNext-Rust.
//!
//! `cargo xtask <command>` runs this crate (see `.cargo/config.toml`). The
//! developer-preview commands build the app, then publish the result as a
//! versioned preview executable and (re)start it against an isolated data root,
//! so a running instance is never overwritten in place.
//!
//! Commands are executed in order, so several can be chained, for example
//! `cargo xtask build run` or `cargo xtask rollback run`.
//!
//! All cargo work is serialized through one lock, one target directory and
//! `-j 2`, because several agents share this checkout.

mod build;
mod clean;
mod package;
mod sdk_bundle;
mod paths;
mod preview;
mod watch;

use std::process::ExitCode;

/// Commands run in this order when several are given.
const ORDER: &[&str] = &[
    "rollback", "clean", "test", "build", "package", "release", "run", "watch", "dev",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Dev,
    Watch,
    Build,
    Run,
    Rollback,
    Clean,
    Test,
    Package,
    Release,
}

impl Command {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "dev" => Self::Dev,
            "watch" => Self::Watch,
            "build" => Self::Build,
            "run" => Self::Run,
            "rollback" => Self::Rollback,
            "clean" => Self::Clean,
            "test" => Self::Test,
            "package" => Self::Package,
            "release" => Self::Release,
            _ => return None,
        })
    }

    fn rank(self) -> usize {
        let name = match self {
            Self::Rollback => "rollback",
            Self::Clean => "clean",
            Self::Test => "test",
            Self::Build => "build",
            Self::Package => "package",
            Self::Release => "release",
            Self::Run => "run",
            Self::Watch => "watch",
            Self::Dev => "dev",
        };
        ORDER.iter().position(|item| *item == name).unwrap_or(usize::MAX)
    }
}

const USAGE: &str = "\
cargo xtask <command> [-- <app args>]

Commands (run in the order given):
  dev        build, publish a versioned preview and start it (watch + restart)
  watch      build and republish on change, without starting the app
  build      cargo build (debug) through the shared build lock
  run        build, publish a preview and start it once
  rollback   repoint the preview to the previous good build
  clean                 list stale preview builds (dry run; preview dir only)
  clean --apply         remove stale preview builds (keeps running/rollback/pending)
  clean --deep          also list deep-clean targets (keeps 3rd-party dep caches)
  clean --all           also list release/xtask/installer/dist build outputs
  clean --deep --apply  remove deep-clean targets (target/debug/build/pdxnext-rust,
                        target/debug/incremental, local-artifacts/{qa,logs,tmp},
                        evidence/screenshots/*)
  clean --all --apply   remove deep + release + xtask/installer/dist outputs
  test       cargo test through the shared build lock
  package    delegate to the installer workstream (xtask/src/package.rs)
  release    cargo build --release through the shared build lock

Options:
  --apply             clean: actually delete instead of listing
  --deep              clean: include project debug caches, qa/logs/tmp and screenshots
  --all               clean: include --deep plus release, xtask/installer/dist outputs
  --data-root <path>  isolated data root for the preview (default: dev-data)
  --release           build/run the release profile
  --debounce <secs>   watch/dev idle delay before rebuilding (default 30)
  --jobs <n>          cargo parallelism (default 2)
  -h, --help          show this help

A dev/watch/run session takes an exclusive lock (local-artifacts/xtask/dev.lock)
and every cargo call waits for the shared build lock (local-artifacts/xtask/build.lock).
";

struct Options {
    commands: Vec<Command>,
    app_args: Vec<String>,
    clean_apply: bool,
    clean_deep: bool,
    clean_all: bool,
    release: bool,
    debounce_secs: u64,
    jobs: u32,
    data_root: Option<String>,
}

fn parse_args() -> Result<Options, String> {
    let mut options = Options {
        commands: Vec::new(),
        app_args: Vec::new(),
        clean_apply: false,
        clean_deep: false,
        clean_all: false,
        release: false,
        debounce_secs: 30,
        jobs: 2,
        data_root: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--" => {
                options.app_args.extend(args.by_ref());
            }
            "--apply" => options.clean_apply = true,
            "--deep" => options.clean_deep = true,
            "--all" => options.clean_all = true,
            "--release" => options.release = true,
            "--debounce" => {
                let value = args.next().ok_or("--debounce needs a number of seconds")?;
                options.debounce_secs = value.parse().map_err(|_| "--debounce must be a number")?;
            }
            "--jobs" | "-j" => {
                let value = args.next().ok_or("--jobs needs a number")?;
                options.jobs = value.parse().map_err(|_| "--jobs must be a number")?;
            }
            "--data-root" => {
                options.data_root = Some(args.next().ok_or("--data-root needs a path")?);
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                std::process::exit(0);
            }
            other => {
                let command =
                    Command::parse(other).ok_or_else(|| format!("unknown command: {other}"))?;
                options.commands.push(command);
            }
        }
    }
    if options.commands.is_empty() {
        return Err("no command given".to_string());
    }
    options.commands.sort_by_key(|command| command.rank());
    options.commands.dedup();
    Ok(options)
}

fn main() -> ExitCode {
    let options = match parse_args() {
        Ok(options) => options,
        Err(error) => {
            eprintln!("xtask: {error}\n\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let root = paths::repo_root();
    let context = paths::Context::new(&root, options.jobs, options.release);
    let data_root = options.data_root.clone();

    // `dev`/`watch` own the foreground: they build, then keep watching.
    if let Some(watch_command) = options
        .commands
        .iter()
        .find(|command| matches!(command, Command::Dev | Command::Watch))
    {
        let start_preview = matches!(watch_command, Command::Dev);
        return match watch::watch(
            &context,
            watch::WatchSettings {
                debounce_secs: options.debounce_secs,
                start_preview,
                data_root,
                app_args: options.app_args,
            },
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("xtask: {error}");
                ExitCode::FAILURE
            }
        };
    }
    for command in &options.commands {
        let result = match command {
            Command::Dev | Command::Watch => Ok(()),
            Command::Build => build::build(&context),
            Command::Test => build::test(&context),
            Command::Release => build::release(&context),
            Command::Run => run_once(&context, data_root.as_deref(), &options.app_args),
            Command::Rollback => rollback_once(&context),
            Command::Clean => {
                let mode = if options.clean_all {
                    clean::Mode::All
                } else if options.clean_deep {
                    clean::Mode::Deep
                } else {
                    clean::Mode::Preview
                };
                clean::clean(&context, mode, options.clean_apply)
            }
            Command::Package => package::package(&context),
        };
        if let Err(error) = result {
            eprintln!("xtask: {error}");
            return ExitCode::FAILURE;
        }
    }

    ExitCode::SUCCESS
}

/// Repoint the preview at the last good build after checking that it is still
/// installed, and persist the swap at most once.
fn rollback_once(context: &paths::Context) -> Result<(), String> {
    let _session = paths::dev_lock(context)?
        .ok_or_else(|| "another dev/watch/run session is active; rollback refused".to_string())?;
    let mut state = preview::State::load(context);
    preview::rollback_installed(context, &mut state)?;
    preview::save(context, &state)
}

/// Build, publish and start one preview. The new build is promoted only after
/// the process survived the startup grace period and the state was saved; any
/// failure keeps the previous good preview as current and rollback target.
fn run_once(
    context: &paths::Context,
    data_root: Option<&str>,
    app_args: &[String],
) -> Result<(), String> {
    let _session = paths::dev_lock(context)?
        .ok_or_else(|| "another dev/watch/run session is active; run refused".to_string())?;
    paths::build_lock(context, || {
        build::build_unlocked(context)?;
        let mut state = preview::State::load(context);
        let exe = preview::publish(context, &mut state)?;
        let mut child = match preview::start(&exe, data_root, app_args) {
            Ok(child) => child,
            Err(error) => {
                let discarded = preview::discard_pending(&mut state);
                println!(
                    "xtask: start failed, keeping the current preview: {error}{}",
                    discarded
                        .map(|name| format!(" (discarded pending {name})"))
                        .unwrap_or_default()
                );
                return Err(error);
            }
        };
        if let Err(error) = preview::await_startup(&mut child, preview::STARTUP_GRACE) {
            let _ = child.kill();
            let _ = child.wait();
            preview::discard_pending(&mut state);
            return Err(format!(
                "start failed, keeping the current preview: {error}"
            ));
        }
        if let Err(error) = preview::commit_pending(&mut state, |candidate| {
            preview::save(context, candidate)
        }) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("could not record the new preview: {error}"));
        }
        println!(
            "xtask: preview {} is now current",
            state.current.as_deref().unwrap_or("?")
        );
        Ok(())
    })
}