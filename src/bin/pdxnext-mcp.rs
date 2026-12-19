use pdxnext_rust::mcp::{authorize_with_store, handle_request};
use pdxnext_rust::settings::SettingsStore;
use serde_json::Value;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

const ACCESS_KEY_ENV: &str = "PDXNEXT_MCP_ACCESS_KEY";

fn usage() -> &'static str {
    "pdxnext-mcp --data-root <dir> [--enabled true|false] [--legacy-read-only true|false] [--access-key <token>]\n\n\
The --access-key value takes precedence. When it is omitted or remains a client-template env placeholder, PDXNEXT_MCP_ACCESS_KEY is used."
}

fn is_env_placeholder(value: &str) -> bool {
    matches!(
        value.trim(),
        "${PDXNEXT_MCP_ACCESS_KEY}" | "$PDXNEXT_MCP_ACCESS_KEY" | "%PDXNEXT_MCP_ACCESS_KEY%"
    )
}

fn resolve_access_token(cli_token: Option<String>) -> Option<String> {
    if let Some(value) = cli_token.as_deref().map(str::trim) {
        if value.is_empty() {
            return None;
        }
        if !is_env_placeholder(value) {
            return Some(value.to_string());
        }
    }
    let env_value = std::env::var(ACCESS_KEY_ENV).ok()?;
    let trimmed = env_value.trim();
    if trimmed.is_empty() || is_env_placeholder(trimmed) {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// The Steamworks host verbs live in the desktop launcher binary. The workshop
/// subscription code starts `current_exe()` as the host, which is this MCP
/// helper when the tool is called over MCP, so forward those verbs to the
/// sibling launcher instead of silently ignoring them.
fn forward_steam_host(args: &[String]) -> i32 {
    let Ok(current) = std::env::current_exe() else {
        return 1;
    };
    let launcher = current.with_file_name("pdxnext-rust.exe");
    if !launcher.is_file() {
        eprintln!("Steam host unavailable: {} is missing", launcher.display());
        return 1;
    }
    match std::process::Command::new(launcher).args(args).status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            eprintln!("Steam host failed to start: {error}");
            1
        }
    }
}

fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if raw_args.first().map(String::as_str) == Some("--steam-host") {
        std::process::exit(forward_steam_host(&raw_args));
    }
    let mut data_root: Option<PathBuf> = None;
    let mut enabled = true;
    let mut legacy_read_only = true;
    let mut token: Option<String> = None;
    let mut args = raw_args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{}", usage());
                return;
            }
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--enabled" => {
                enabled = args.next().map(|value| value != "false").unwrap_or(true);
            }
            "--legacy-read-only" => {
                legacy_read_only = args.next().map(|value| value != "false").unwrap_or(true);
            }
            "--access-key" => token = args.next(),
            other if other.starts_with("--data-root=") => {
                data_root = Some(PathBuf::from(&other["--data-root=".len()..]));
            }
            other if other.starts_with("--access-key=") => {
                token = Some(other["--access-key=".len()..].to_string());
            }
            _ => {
                eprintln!("Ignored an unrecognized argument.\n{}", usage());
            }
        }
    }
    let data_root = data_root.unwrap_or_else(pdxnext_rust::paths::data_root);
    let token = resolve_access_token(token);
    // Open the same unified store as the GUI. This also runs the one-time
    // legacy import (idempotent, per-domain transactions) before any request
    // is answered, so a read never races a half-imported data root.
    let _app_data = pdxnext_rust::app_data::AppData::open(&data_root).ok();
    let store = SettingsStore::new(&data_root);
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(error) => {
                let response = serde_json::json!({
                    "jsonrpc": "2.0", "id": Value::Null,
                    "error": {"code": -32700, "message": format!("Parse error: {error}")}
                });
                let _ = writeln!(out, "{response}");
                let _ = out.flush();
                continue;
            }
        };
        // Long-lived clients must observe revocation and permission changes on
        // their next request without restarting the child process.
        let mut settings = store.load();
        settings.mcp_legacy_read_only &= legacy_read_only;
        let mut ctx = authorize_with_store(&settings, token.as_deref(), enabled, &data_root);
        ctx.data_root.clone_from(&data_root);
        if let Some(response) = handle_request(&ctx, &request) {
            let _ = writeln!(out, "{response}");
            let _ = out.flush();
        }
    }
}
