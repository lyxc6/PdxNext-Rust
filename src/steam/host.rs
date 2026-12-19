//! Short-lived Steamworks host session.
//!
//! Any process that calls `SteamAPI_Init` with a game's app id is registered
//! by the Steam client as that app's game process, and only *process exit*
//! removes that registration (`SteamAPI_Shutdown` does not). A launcher that
//! stays alive would therefore be killable by the client's "stop game"
//! action. Every native Steamworks call in PdxNext therefore runs in a
//! one-shot child process that loads exactly one `steam_api64.dll`, reads what
//! it needs, shuts down and exits.
//!
//! The child speaks a single line of JSON on stdout. The parent never links
//! or calls Steamworks itself.

use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Result line prefix, mirroring the legacy host protocol.
pub const RESULT_PREFIX: &str = "PDXNEXT-STEAM-HOST ";

/// Verb that selects achievement reads inside the host process.
pub const ACHIEVEMENTS_VERB: &str = "achievements";

/// How long a parent waits for a host child before giving up.
pub const HOST_TIMEOUT: Duration = Duration::from_secs(20);

/// Exit code for a host run that produced a valid result line.
pub const EXIT_OK: i32 = 0;

/// Exit code for a host run that failed before producing a result line.
pub const EXIT_FAILURE: i32 = 1;

/// Machine readable failure classes shared by every host verb.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HostErrorCode {
    /// The Steam client is not running or the IPC pipe is unavailable.
    SteamNotRunning,
    /// Steam is running but no account is signed in.
    NoAccount,
    /// Steam answered, but the account data for this app is not available.
    AccountDataUnavailable,
    /// The required `steam_api64.dll` could not be located.
    MissingLibrary,
    /// `SteamAPI_Init` failed for another reason.
    InitFailed,
    /// The requested interface is missing from the loaded library.
    Unsupported,
    /// The host ran too long and was stopped.
    Timeout,
    /// The host produced output that could not be decoded.
    InvalidData,
    /// The verb or its arguments were not understood.
    BadRequest,
}

impl HostErrorCode {
    /// Whether the failure means the Steam client itself is unreachable.
    pub fn is_steam_unavailable(self) -> bool {
        matches!(self, Self::SteamNotRunning)
    }
}

/// One achievement as reported by the Steam client.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostAchievement {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unlocked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unlock_time: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_gray_hash: Option<String>,
}

/// Successful achievement read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostAchievementsResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<HostAchievement>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<HostErrorCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl HostAchievementsResult {
    /// A successful read with entries.
    pub fn success(items: Vec<HostAchievement>, steam_id: Option<u64>) -> Self {
        Self {
            ok: true,
            items: Some(items),
            steam_id,
            error: None,
            code: None,
            detail: None,
        }
    }

    /// A successful read that found no achievements for this app.
    pub fn empty(steam_id: Option<u64>) -> Self {
        Self {
            ok: true,
            items: Some(Vec::new()),
            steam_id,
            error: None,
            code: None,
            detail: None,
        }
    }

    /// A failure with a machine readable class.
    pub fn failure(code: HostErrorCode, error: impl Into<String>) -> Self {
        Self {
            ok: false,
            items: None,
            steam_id: None,
            error: Some(error.into()),
            code: Some(code),
            detail: None,
        }
    }
}

/// Parse the single result line a host child wrote to stdout.
pub fn parse_result_line(line: &str) -> Option<HostAchievementsResult> {
    let payload = line.trim().strip_prefix(RESULT_PREFIX).unwrap_or(line.trim());
    serde_json::from_str(payload).ok()
}

/// Render a result as the single line the host writes to stdout.
pub fn format_result_line(result: &HostAchievementsResult) -> String {
    let payload = serde_json::to_string(result).unwrap_or_else(|_| {
        "{\"ok\":false,\"error\":\"result serialization failed\",\"code\":\"invalidData\"}".to_string()
    });
    format!("{RESULT_PREFIX}{payload}")
}

/// Output of a host child process.
pub struct HostProcessOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl HostProcessOutput {
    /// The single result line the child wrote, if any.
    pub fn result_line(&self) -> Option<&str> {
        self.stdout
            .lines()
            .find(|line| line.trim_start().starts_with(RESULT_PREFIX))
    }

    /// The JSON payload of the result line.
    pub fn result_json(&self) -> Option<serde_json::Value> {
        let line = self.result_line()?;
        let payload = line.trim().strip_prefix(RESULT_PREFIX).unwrap_or(line.trim());
        serde_json::from_str(payload).ok()
    }
}

/// Start the current executable as a host child and wait for its result.
///
/// The child receives the verb, the app id and the library path, plus any
/// extra arguments the verb needs.
pub fn run_host_process(
    verb: &str,
    app_id: u32,
    library: &Path,
    extra: &[&str],
) -> std::io::Result<HostProcessOutput> {
    let executable = std::env::current_exe()?;
    let mut command = Command::new(executable);
    command
        .arg("--steam-host")
        .arg(verb)
        .arg(app_id.to_string())
        .arg(library);
    for value in extra {
        command.arg(value);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let deadline = Instant::now() + HOST_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "Steam host did not answer in time",
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => return Err(error),
        }
    }
    let output = child.wait_with_output()?;
    Ok(HostProcessOutput {
        exit_code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Locate a `steam_api64.dll` for the given game.
///
/// The game's own copy is preferred: it matches the app id the client will
/// validate against. Steam's own runtime copy is the fallback when the game
/// ships without one.
pub fn locate_steam_api(game_root: &Path, steam_root: Option<&Path>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    let mut stack = vec![game_root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        if candidates.len() > 64 {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy().to_ascii_lowercase();
            if name == "steam_api64.dll" {
                candidates.push(path);
            } else if name == "steam_api.dll" || name == "binaries" || name == "game" {
                // Game folders inside a Steam library still hold the game's
                // own DLL, so the library root itself is the only path that
                // must be skipped.
                if path.is_dir()
                    && !path
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .ends_with("steamapps")
                {
                    stack.push(path);
                }
            }
        }
    }
    candidates.sort();
    if let Some(found) = candidates.into_iter().next() {
        return Some(found);
    }
    let root = steam_root?;
    for relative in ["steam_api64.dll", "bin/steam_api64.dll", "bin64/steam_api64.dll"] {
        let path = root.join(relative);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

/// A loaded Steamworks library inside the host child.
///
/// Holds the module handle plus the bound exports. Dropping it shuts Steam
/// down; the caller still has to exit the process to clear the client's game
/// process registration.
pub struct SteamSession {
    module: *mut c_void,
    shutdown: Option<unsafe extern "system" fn()>,
    initialized: bool,
    previous_app_id: Option<std::ffi::OsString>,
}

// The library handle is only used inside the host child, which is single
// threaded and exits right after the read.
unsafe impl Send for SteamSession {}

impl SteamSession {
    /// Load `steam_api64.dll` and initialise the Steamworks session.
    ///
    /// `app_id` is written to the `SteamAppId` environment variable first,
    /// because the client validates the session against it.
    pub fn load(library_path: &Path, app_id: u32) -> Result<Self, (HostErrorCode, String)> {
        let previous = std::env::var_os("SteamAppId");
        std::env::set_var("SteamAppId", app_id.to_string());
        let module = unsafe { load_library(library_path) };
        if module.is_null() {
            restore_app_id(previous);
            return Err((
                HostErrorCode::MissingLibrary,
                format!(
                    "load steam_api64.dll failed: {}",
                    library_path.display()
                ),
            ));
        }
        let mut session = Self {
            module,
            shutdown: None,
            initialized: false,
            previous_app_id: previous,
        };
        match session.init(app_id) {
            Ok(()) => {
                session.shutdown = session
                    .export("SteamAPI_Shutdown")
                    .map(|export| unsafe { std::mem::transmute::<*mut c_void, unsafe extern "system" fn()>(export) });
                Ok(session)
            }
            Err(error) => {
                // The session is dropped here, which frees the module exactly
                // once and restores the environment variable.
                Err(error)
            }
        }
    }

    fn init(&mut self, app_id: u32) -> Result<(), (HostErrorCode, String)> {
        let init_flat = self.export("SteamAPI_InitFlat");
        let mut message = vec![0u8; 1024];
        let mut ok = false;
        if let Some(init_flat) = init_flat {
            let function: unsafe extern "system" fn(*mut u8) -> i32 = unsafe {
                std::mem::transmute(init_flat)
            };
            // `SteamAPI_InitFlat` returns an ESteamAPIInitResult enum whose
            // zero value is `k_ESteamAPIInitResult_OK`.
            ok = unsafe { function(message.as_mut_ptr()) } == 0;
        }
        if !ok {
            if let Some(init) = self.export("SteamAPI_Init") {
                let function: unsafe extern "system" fn() -> bool = unsafe { std::mem::transmute(init) };
                ok = unsafe { function() };
            }
        }
        if !ok {
            let detail = message
                .iter()
                .take_while(|byte| **byte != 0)
                .map(|byte| *byte as char)
                .collect::<String>();
            let detail = detail.trim().to_string();
            let code = if detail.contains("not running") || detail.contains("Steam is probably")
            {
                HostErrorCode::SteamNotRunning
            } else {
                HostErrorCode::InitFailed
            };
            return Err((
                code,
                if detail.is_empty() {
                    format!("SteamAPI_Init failed for app {app_id}")
                } else {
                    detail
                },
            ));
        }
        self.initialized = true;
        Ok(())
    }

    /// Resolve an export by name.
    ///
    /// Patched loader libraries implement some exports as a forwarding shell
    /// (`call [rip+disp32]`) whose slot is still zero. Calling such an export
    /// would be an access violation, so it is treated as missing.
    pub fn export(&self, name: &str) -> Option<*mut c_void> {
        let address = unsafe { get_export(self.module, name) }?;
        is_safe_to_invoke(address).then_some(address)
    }

    /// Whether the session is initialised and usable.
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// The current Steam user handle, defaulting to `1` like Valve's accessors.
    pub fn steam_user(&self) -> i32 {
        let Some(export) = self.export("SteamAPI_GetHSteamUser") else {
            return 1;
        };
        let function: unsafe extern "system" fn() -> i32 = unsafe { std::mem::transmute(export) };
        unsafe { function() }
    }
}

impl Drop for SteamSession {
    fn drop(&mut self) {
        if self.initialized {
            if let Some(shutdown) = self.shutdown {
                unsafe { shutdown() };
            }
            self.initialized = false;
        }
        if !self.module.is_null() {
            unsafe { free_library(self.module) };
            self.module = std::ptr::null_mut();
        }
        restore_app_id(self.previous_app_id.take());
    }
}

fn restore_app_id(previous: Option<std::ffi::OsString>) {
    match previous {
        Some(value) => std::env::set_var("SteamAppId", value),
        None => std::env::remove_var("SteamAppId"),
    }
}

/// Whether an export entry point can be called.
///
/// Patched loader libraries forward some exports through a slot that is only
/// filled in later. When the slot is still zero the call would jump to
/// address zero, so the export counts as missing.
fn is_safe_to_invoke(address: *mut c_void) -> bool {
    const SCAN_WINDOW_BYTES: usize = 32;
    let Some(slot) = find_forward_slot(address) else {
        // The entry point is real code, not a forwarding shell.
        return true;
    };
    unsafe { std::ptr::read_volatile(slot) != std::ptr::null_mut() }
}

/// Find the address of a forwarding slot behind an export entry point.
fn find_forward_slot(address: *mut c_void) -> Option<*mut *mut c_void> {
    if address.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(address as *const u8, SCAN_WINDOW_BYTES) };
    for index in 0..bytes.len().saturating_sub(5) {
        // `call [rip+disp32]` and `jmp [rip+disp32]`.
        if bytes[index] != 0xff || !matches!(bytes[index + 1], 0x15 | 0x25) {
            continue;
        }
        let displacement = i32::from_le_bytes([
            bytes[index + 2],
            bytes[index + 3],
            bytes[index + 4],
            bytes[index + 5],
        ]);
        let instruction_end = (address as usize) + index + 6;
        let slot = instruction_end.wrapping_add(displacement as usize) as *mut *mut c_void;
        return Some(slot);
    }
    None
}

const SCAN_WINDOW_BYTES: usize = 32;

#[cfg(windows)]
mod platform {
    use super::c_void;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        pub fn LoadLibraryW(name: *const u16) -> *mut c_void;
        pub fn FreeLibrary(module: *mut c_void) -> i32;
        pub fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }

    pub unsafe fn load_library(path: &std::path::Path) -> *mut c_void {
        // The wide variant keeps non-ASCII game install paths intact.
        let text: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        LoadLibraryW(text.as_ptr())
    }

    pub unsafe fn free_library(module: *mut c_void) {
        if !module.is_null() {
            FreeLibrary(module);
        }
    }

    pub unsafe fn get_export(module: *mut c_void, name: &str) -> Option<*mut c_void> {
        if module.is_null() {
            return None;
        }
        let mut text = name.to_string();
        text.push('\0');
        let address = GetProcAddress(module, text.as_ptr());
        if address.is_null() {
            None
        } else {
            Some(address)
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::c_void;

    pub unsafe fn load_library(_path: &std::path::Path) -> *mut c_void {
        std::ptr::null_mut()
    }

    pub unsafe fn free_library(_module: *mut c_void) {}

    pub unsafe fn get_export(_module: *mut c_void, _name: &str) -> Option<*mut c_void> {
        None
    }
}

use platform::{free_library, get_export, load_library};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_line_round_trips() {
        let result = HostAchievementsResult::success(
            vec![HostAchievement {
                id: "ACH_ONE".into(),
                name: Some("One".into()),
                description: None,
                hidden: false,
                unlocked: Some(true),
                unlock_time: Some(1_700_000_000),
                global_percent: None,
                icon_hash: None,
                icon_gray_hash: None,
            }],
            Some(42),
        );
        let line = format_result_line(&result);
        assert!(line.starts_with(RESULT_PREFIX));
        let parsed = parse_result_line(&line).expect("decode");
        assert_eq!(parsed, result);
    }

    #[test]
    fn failure_result_round_trips_with_code() {
        let result = HostAchievementsResult::failure(HostErrorCode::SteamNotRunning, "no client");
        let parsed = parse_result_line(&format_result_line(&result)).expect("decode");
        assert!(!parsed.ok);
        assert_eq!(parsed.code, Some(HostErrorCode::SteamNotRunning));
        assert!(parsed.code.unwrap().is_steam_unavailable());
    }

    #[test]
    fn library_lookup_prefers_game_copy() {
        let root = std::env::temp_dir().join("pdxnext-host-lookup-test");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("binaries")).expect("mkdir");
        std::fs::write(root.join("binaries/steam_api64.dll"), b"x").expect("write");
        let found = locate_steam_api(&root, None).expect("found");
        assert!(found.ends_with("steam_api64.dll"));
        assert!(found.starts_with(&root));
        let _ = std::fs::remove_dir_all(&root);
    }
}
