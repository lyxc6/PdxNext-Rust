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
  clean      list stale preview builds and cargo caches (dry run)
  clean --apply         remove them (keeps the running and last good preview)
  test       cargo test through the shared build lock
  package    delegate to the installer workstream (xtask/src/package.rs)
  release    cargo build --release through the shared build lock

Options:
  --apply             clean: actually delete instead of listing
  --data-root <path>  isolated data root for the preview (default: dev-data)
  --release           build/run the release profile
  --debounce <secs>   watch/dev idle delay before rebuilding (default 30)
  --jobs <n>          cargo parallelism (default 2)
  -h, --help          show this help
";

struct Options {
    commands: Vec<Command>,
    app_args: Vec<String>,
    clean_apply: bool,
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
            Command::Rollback => {
                let mut state = preview::State::load(&context);
                preview::rollback(&mut state).and_then(|()| {
                    preview::State::save(&context, &state);
                    Ok(())
                })
            }
            Command::Clean => clean::clean(&context, options.clean_apply),
            Command::Package => package::package(&context),
        };
        if let Err(error) = result {
            eprintln!("xtask: {error}");
            return ExitCode::FAILURE;
        }
    }

    ExitCode::SUCCESS
}

/// Build, publish and start one preview; save the state only on success.
fn run_once(
    context: &paths::Context,
    data_root: Option<&str>,
    app_args: &[String],
) -> Result<(), String> {
    paths::build_lock(context, || {
        build::cargo_unlocked(context, &["build"], "cargo build")?;
        let mut state = preview::State::load(context);
        let exe = preview::publish(context, &mut state)?;
        let _child = preview::start(&exe, data_root, app_args)?;
        preview::confirm(&mut state);
        preview::State::save(context, &state);
        Ok(())
    })
}