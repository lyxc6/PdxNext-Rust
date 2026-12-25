#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::path::PathBuf;

use pdxnext_rust::model::{LaunchMode, LaunchOptions};

const USAGE: &str = "\
PdxNext-Rust - Paradox game launcher, mod and library manager

Usage:
  pdxnext-rust                Start the full product and discover installed games
  pdxnext-rust --demo         Legacy HOI4 demo workspace (regression fixture)
  pdxnext-rust --user-dir <path>
                              Legacy HOI4-only workspace for a real user directory
  pdxnext-rust --preview-unloaded [--preview-state discovering|loading|empty] [--route <key>]
                              Open the dedicated unloaded-state preview launcher
  pdxnext-rust --probe-paradox-sdk <host.exe> <game-id> --data-root <isolated-path>
                              Run the anonymous Paradox SDK diagnostic

Options:
  --data-root <path>          Override the new application's data directory
  -h, --help                  Show this help
";

fn main() {
    set_app_user_model_id();
    // The Steam host verbs run before anything else: the child process must
    // never open the product UI or touch the application data root.
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(verb) = raw_args.first() {
        if verb == pdxnext_rust::achievements::steamworks::HOST_VERB {
            let code = run_steam_host(&raw_args[1..]);
            std::process::exit(code);
        }
    }
    let mut user_dir: Option<PathBuf> = None;
    let mut demo = false;
    let mut data_root: Option<PathBuf> = None;
    let mut paradox_probe = None;
    let mut preview_unloaded = false;
    let mut preview_state = pdxnext_rust::ui::UnloadedPreviewState::Loading;
    let mut preview_route = pdxnext_rust::contracts::Route::Home;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--demo" => demo = true,
            "--preview-unloaded" => preview_unloaded = true,
            "--preview-state" => match args.next() {
                Some(value) => {
                    preview_state = pdxnext_rust::ui::UnloadedPreviewState::parse(&value)
                        .unwrap_or_else(|| {
                            fail_cli(&format!(
                                "invalid --preview-state value '{value}' (expected discovering, loading, or empty)"
                            ))
                        });
                }
                None => fail_cli("--preview-state requires a value"),
            },
            "--route" => match args.next() {
                Some(value) => {
                    preview_route = pdxnext_rust::ui::parse_preview_route(&value)
                        .unwrap_or_else(|| {
                            fail_cli(&format!("unknown --route value '{value}'"))
                        });
                }
                None => fail_cli("--route requires a route key"),
            },
            "--user-dir" => match args.next() {
                Some(value) => user_dir = Some(PathBuf::from(value)),
                None => {
                    fail_cli("--user-dir requires a path");
                }
            },
            "--data-root" => match args.next() {
                Some(value) => data_root = Some(PathBuf::from(value)),
                None => {
                    fail_cli("--data-root requires a path");
                }
            },
            "--probe-paradox-sdk" => {
                paradox_probe = Some((
                    args.next().unwrap_or_else(|| fail_cli("Missing Paradox SDK host path")),
                    args.next().unwrap_or_else(|| fail_cli("Missing Paradox Mods game ID")),
                ));
            }
            "-h" | "--help" => {
                emit_cli(USAGE);
                return;
            }
            other => {
                fail_cli(&format!("unknown argument: {other}\n\n{USAGE}"));
            }
        }
    }

    if let Some((host, game)) = paradox_probe {
        let root = data_root.unwrap_or_else(|| fail_cli("Use --data-root with an isolated directory"));
        match pdxnext_rust::paradox_mods::host::probe(&PathBuf::from(host), &game, &root) {
            Ok(report) => {
                emit_cli(&serde_json::to_string(&report).expect("probe report is serializable"));
                std::process::exit(i32::from(!report.catalog || !report.shutdown));
            }
            Err(error) => fail_cli(&error.to_string()),
        }
    }
    if let Some(data_root) = data_root {
        std::env::set_var("PDXNEXT_DATA_ROOT", data_root);
    } else if preview_unloaded && std::env::var_os("PDXNEXT_DATA_ROOT").is_none() {
        let isolated = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("PdxNext-Rust")
            .join("unloaded-preview");
        std::env::set_var("PDXNEXT_DATA_ROOT", isolated);
    }
    if preview_unloaded {
        pdxnext_rust::ui::run_unloaded_preview(pdxnext_rust::ui::UnloadedPreviewConfig {
            state: preview_state,
            initial_route: preview_route,
        });
    } else if demo || user_dir.is_some() {
        let (user_dir, mode) = match user_dir {
            Some(path) => (path, LaunchMode::UserDir),
            None => (demo_user_dir(), LaunchMode::Demo),
        };
        if mode == LaunchMode::Demo {
            if let Err(error) = pdxnext_rust::game::ensure_demo_user_dir(&user_dir) {
                eprintln!("demo init failed: {error}");
            }
        }
        pdxnext_rust::ui::run_app(LaunchOptions { user_dir, mode });
    } else {
        pdxnext_rust::ui::run_product();
    }
}

/// Stable application identity shared with installer shortcuts and the
/// taskbar. Windows groups windows and pins by this id, so it must not change
/// between runs or install locations.
#[cfg(target_os = "windows")]
fn set_app_user_model_id() {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
    }

    let wide: Vec<u16> = OsStr::new("PdxNext.Launcher")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        SetCurrentProcessExplicitAppUserModelID(wide.as_ptr());
    }
}

#[cfg(not(target_os = "windows"))]
fn set_app_user_model_id() {}

/// Run one Steam host verb.
///
/// Every verb shares the same argument order: the verb name, the app id,
/// the `steam_api64.dll` path and any verb specific trailing arguments.
fn run_steam_host(args: &[String]) -> i32 {
    let Some(verb) = args.first() else {
        return pdxnext_rust::achievements::steamworks::run_host(Vec::new());
    };
    match verb.as_str() {
        pdxnext_rust::steam::cloud::VERB => {
            let (line, ok) = pdxnext_rust::steam::cloud::run_host(args);
            println!("{line}");
            if ok { 0 } else { 1 }
        }
        pdxnext_rust::dlc::ownership::VERB => {
            let (line, ok) = pdxnext_rust::dlc::ownership::run_host(args);
            println!("{line}");
            if ok { 0 } else { 1 }
        }
        pdxnext_rust::workshop::subscription::DAEMON_VERB => {
            let app_id = args.get(1).and_then(|value| value.parse::<u32>().ok());
            let library = args.get(2).map(std::path::PathBuf::from);
            match (app_id, library) {
                (Some(app_id), Some(library)) => {
                    pdxnext_rust::workshop::subscription::run_daemon_host_verb(&library, app_id)
                }
                _ => {
                    println!(
                        "{}",
                        pdxnext_rust::steam::host::format_result_line(
                            &pdxnext_rust::steam::host::HostAchievementsResult::failure(
                                pdxnext_rust::steam::host::HostErrorCode::BadRequest,
                                "workshop daemon host verb needs an app id and a library path",
                            ),
                        )
                    );
                    1
                }
            }
        }
        pdxnext_rust::workshop::subscription::STATUS_VERB
        | pdxnext_rust::workshop::subscription::SUBSCRIBE_VERB
        | pdxnext_rust::workshop::subscription::UNSUBSCRIBE_VERB => {
            let app_id = args.get(1).and_then(|value| value.parse::<u32>().ok());
            let library = args.get(2).map(std::path::PathBuf::from);
            let item_id = args.get(3).and_then(|value| value.parse::<u64>().ok());
            match (app_id, library, item_id) {
                (Some(app_id), Some(library), Some(item_id)) => {
                    let line = pdxnext_rust::workshop::subscription::run_host_verb(
                        verb, &library, app_id, item_id,
                    );
                    println!("{line}");
                    if line.contains("\"ok\":true") {
                        0
                    } else {
                        1
                    }
                }
                _ => {
                    println!(
                        "{}",
                        pdxnext_rust::steam::host::format_result_line(
                            &pdxnext_rust::steam::host::HostAchievementsResult::failure(
                                pdxnext_rust::steam::host::HostErrorCode::BadRequest,
                                "workshop host verb needs an app id, a library path and an item id",
                            ),
                        )
                    );
                    1
                }
            }
        }
        pdxnext_rust::mod_studio::publish::PUBLISH_VERB => {
            // The upload request carries the app id and every payload field in
            // its own file, so the child only needs the library path and the
            // request file.
            let library = args.get(2).map(std::path::PathBuf::from);
            let request_path = args.get(3).map(std::path::PathBuf::from);
            match (library, request_path) {
                (Some(library), Some(request_path)) => {
                    let line = pdxnext_rust::mod_studio::publish::run_publish_host_verb(
                        &library,
                        &request_path,
                    );
                    println!("{line}");
                    if line.contains("\"ok\":true") {
                        0
                    } else {
                        1
                    }
                }
                _ => {
                    println!(
                        "{}",
                        pdxnext_rust::steam::host::format_result_line(
                            &pdxnext_rust::steam::host::HostAchievementsResult::failure(
                                pdxnext_rust::steam::host::HostErrorCode::BadRequest,
                                "workshop publish host verb needs a library path and a request file",
                            ),
                        )
                    );
                    1
                }
            }
        }
        _ => pdxnext_rust::achievements::steamworks::run_host(args.to_vec()),
    }
}

/// Stable demo directory: survives restarts so enable/disable state reads back.
fn demo_user_dir() -> PathBuf {
    std::env::temp_dir().join("pdxnext-rust-demo")
}

fn emit_cli(text: &str) {
    ensure_parent_console();
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
}

fn fail_cli(message: &str) -> ! {
    ensure_parent_console();
    use std::io::Write;
    let mut stderr = std::io::stderr().lock();
    let _ = writeln!(stderr, "{message}");
    let _ = stderr.flush();
    std::process::exit(2);
}

#[cfg(target_os = "windows")]
fn ensure_parent_console() {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(std_handle: u32) -> *mut c_void;
        fn GetFileType(file: *mut c_void) -> u32;
        fn AttachConsole(process_id: u32) -> i32;
    }

    const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
    const STD_ERROR_HANDLE: u32 = (-12i32) as u32;
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
    const FILE_TYPE_UNKNOWN: u32 = 0;
    const INVALID_HANDLE_VALUE: isize = -1;

    let usable = |handle: *mut c_void| -> bool {
        !handle.is_null()
            && handle as isize != INVALID_HANDLE_VALUE
            && unsafe { GetFileType(handle) } != FILE_TYPE_UNKNOWN
    };

    let stdout = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    let stderr = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
    if !usable(stdout) && !usable(stderr) {
        // Only reuses an existing parent console. It never allocates a new one.
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn ensure_parent_console() {}
