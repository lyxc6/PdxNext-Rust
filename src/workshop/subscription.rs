//! Subscription state reported by the current Steam account.

use crate::contracts::{AppError, AppResult, ErrorKind};
use crate::steam;
use crate::steam::host::{self, HostErrorCode, SteamSession, RESULT_PREFIX};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

pub const STATUS_VERB: &str = "workshop_status";
pub const SUBSCRIBE_VERB: &str = "workshop_subscribe";
pub const UNSUBSCRIBE_VERB: &str = "workshop_unsubscribe";
pub const DAEMON_VERB: &str = "workshop_daemon";

const SUBSCRIBED: u32 = 1 << 0;
const DOWNLOADING: u32 = 1 << 4;
const DOWNLOAD_PENDING: u32 = 1 << 5;
const NEEDS_UPDATE: u32 = 1 << 3;
const CHANGE_TIMEOUT: Duration = Duration::from_secs(12);
const POLL_INTERVAL: Duration = Duration::from_millis(75);
const DAEMON_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SubscriptionState {
    pub subscribed: bool,
    pub installed: bool,
    pub needs_update: bool,
    pub downloading: bool,
    pub download_pending: bool,
    pub disabled_locally: bool,
}

impl SubscriptionState {
    pub fn from_bits(bits: u32) -> Self {
        Self {
            subscribed: bits & SUBSCRIBED != 0,
            installed: bits & (1 << 2) != 0,
            needs_update: bits & NEEDS_UPDATE != 0,
            downloading: bits & DOWNLOADING != 0,
            download_pending: bits & DOWNLOAD_PENDING != 0,
            disabled_locally: bits & (1 << 6) != 0,
        }
    }
}

/// Live download progress reported by Steamworks or local filesystem sampling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub bytes_downloaded: u64,
    pub bytes_total: u64,
}

impl DownloadProgress {
    /// Progress fraction clamped to `[0.0, 1.0]`, or `None` when total is unknown.
    pub fn fraction(self) -> Option<f32> {
        (self.bytes_total > 0).then(|| {
            (self.bytes_downloaded as f64 / self.bytes_total as f64).clamp(0.0, 1.0) as f32
        })
    }
}

/// Combined state and optional live download progress for one Workshop item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemStatus {
    pub item_id: u64,
    pub state: SubscriptionState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download: Option<DownloadProgress>,
}

fn state_document_key(app_id: u32, item_id: u64) -> String {
    format!("workshop-subscription/{app_id}/{item_id}")
}

/// Last confirmed readback for this account and item.
///
/// Reading it never starts Steamworks, so a page can show the previous
/// answer while the public Workshop data loads.
pub(crate) fn cached_state(
    cache_root: &Path,
    app_id: u32,
    item_id: u64,
) -> Option<SubscriptionState> {
    let documents = super::persistence::store_for_cache_root(cache_root)
        .ok()?
        .repos()
        .documents;
    let json = documents
        .get(&state_document_key(app_id, item_id))
        .ok()
        .flatten()?;
    serde_json::from_str(&json).ok()
}

/// Persist a readback that Steam itself confirmed.
pub(crate) fn remember_state(
    cache_root: &Path,
    app_id: u32,
    item_id: u64,
    state: SubscriptionState,
) {
    let Ok(store) = super::persistence::store_for_cache_root(cache_root) else {
        return;
    };
    let Ok(json) = serde_json::to_string(&state) else {
        return;
    };
    let _ = store
        .repos()
        .documents
        .put(&state_document_key(app_id, item_id), &json);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Status,
    Subscribe,
    Unsubscribe,
}

impl Operation {
    fn verb(self) -> &'static str {
        match self {
            Self::Status => STATUS_VERB,
            Self::Subscribe => SUBSCRIBE_VERB,
            Self::Unsubscribe => UNSUBSCRIBE_VERB,
        }
    }

    fn from_verb(verb: &str) -> Option<Self> {
        match verb {
            STATUS_VERB => Some(Self::Status),
            SUBSCRIBE_VERB => Some(Self::Subscribe),
            UNSUBSCRIBE_VERB => Some(Self::Unsubscribe),
            _ => None,
        }
    }
}

/// Read the current Steam account's state for the item.
pub fn status(app_id: u32, item_id: u64) -> AppResult<SubscriptionState> {
    run(Operation::Status, app_id, item_id, invoke_host)
}

/// Subscribe and return the Steam account state after confirmation.
pub fn subscribe(app_id: u32, item_id: u64) -> AppResult<SubscriptionState> {
    run(Operation::Subscribe, app_id, item_id, invoke_host)
}

/// Unsubscribe and return the Steam account state after confirmation.
pub fn unsubscribe(app_id: u32, item_id: u64) -> AppResult<SubscriptionState> {
    run(Operation::Unsubscribe, app_id, item_id, invoke_host)
}

fn run(
    operation: Operation,
    app_id: u32,
    item_id: u64,
    host: impl FnOnce(Operation, u32, u64) -> AppResult<u32>,
) -> AppResult<SubscriptionState> {
    if app_id == 0 || item_id == 0 {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "Steam Workshop requires a nonzero app ID and published file ID",
        ));
    }

    let bits = host(operation, app_id, item_id)?;
    let state = SubscriptionState::from_bits(bits);
    let confirmed = match operation {
        Operation::Status => true,
        Operation::Subscribe => state.subscribed,
        Operation::Unsubscribe => !state.subscribed,
    };
    if !confirmed {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "Steam has not confirmed the requested subscription state. Refresh the item before retrying.",
        ));
    }
    Ok(state)
}

fn invoke_host(operation: Operation, app_id: u32, item_id: u64) -> AppResult<u32> {
    let libraries = steam::discover_libraries()?;
    let install_root = steam::find_appmanifest(&libraries, app_id)
        .map(|path| steam::parse_appmanifest(&path))
        .transpose()?
        .map(|manifest| manifest.install_path)
        .unwrap_or_default();
    let steam_root = steam::find_steam_root();
    let library =
        host::locate_steam_api(&install_root, steam_root.as_deref()).ok_or_else(|| {
            AppError::new(
                ErrorKind::NotFound,
                format!("Could not find steam_api64.dll for Steam app {app_id}"),
            )
        })?;
    let output =
        host::run_host_process(operation.verb(), app_id, &library, &[&item_id.to_string()])
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::TimedOut {
                    AppError::new(
                        ErrorKind::Io,
                        "The Steam host timed out. Refresh the item before retrying.",
                    )
                } else {
                    AppError::io("Run the Steam host", error)
                }
            })?;
    let payload = output.result_json().ok_or_else(|| {
        AppError::new(ErrorKind::InvalidData, "Missing Steam Workshop host result")
    })?;
    parse_host_report(payload, app_id, item_id)
}

fn parse_host_report(payload: serde_json::Value, app_id: u32, item_id: u64) -> AppResult<u32> {
    let invalid = || {
        AppError::new(
            ErrorKind::InvalidData,
            "Invalid Steam Workshop host response",
        )
    };
    let report: HostReport = serde_json::from_value(payload).map_err(|_| invalid())?;
    if (report.app_id, report.item_id) != (app_id, item_id) {
        return Err(invalid());
    }
    match (report.ok, report.state_bits, report.code, report.error) {
        (true, Some(bits), None, None) => Ok(bits),
        (false, None, Some(code), Some(message)) => {
            let kind = match code {
                HostErrorCode::NoAccount => ErrorKind::Permission,
                HostErrorCode::MissingLibrary => ErrorKind::NotFound,
                HostErrorCode::Unsupported => ErrorKind::Unsupported,
                HostErrorCode::BadRequest | HostErrorCode::InvalidData => ErrorKind::InvalidData,
                HostErrorCode::SteamNotRunning
                | HostErrorCode::InitFailed
                | HostErrorCode::Timeout => ErrorKind::Io,
                HostErrorCode::AccountDataUnavailable => ErrorKind::Network,
            };
            Err(AppError::new(kind, message))
        }
        _ => Err(invalid()),
    }
}

type HostFailure = (HostErrorCode, String);
type HostResult<T> = Result<T, HostFailure>;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct HostReport {
    ok: bool,
    app_id: u32,
    item_id: u64,
    state_bits: Option<u32>,
    code: Option<HostErrorCode>,
    error: Option<String>,
}

/// Execute a Workshop verb in the one-shot Steamworks child process.
pub fn run_host_verb(verb: &str, library_path: &Path, app_id: u32, item_id: u64) -> String {
    let result = match Operation::from_verb(verb) {
        Some(operation) if app_id != 0 && item_id != 0 => SteamSession::load(library_path, app_id)
            .and_then(|session| workshop_operation(&session, operation, item_id)),
        _ => Err((
            HostErrorCode::BadRequest,
            "Invalid Steam Workshop operation or ID".into(),
        )),
    };
    let (state_bits, code, error) = match result {
        Ok(bits) => (Some(bits), None, None),
        Err((code, error)) => (None, Some(code), Some(error)),
    };
    let report = HostReport {
        ok: state_bits.is_some(),
        app_id,
        item_id,
        state_bits,
        code,
        error,
    };
    format!(
        "{RESULT_PREFIX}{}",
        serde_json::to_string(&report).expect("Workshop host report is serializable")
    )
}

// Each flat export is cast to its declared Steamworks C ABI at the call site.
macro_rules! export {
    ($session:expr, $name:expr, $signature:ty) => {{
        let address = $session.export($name).ok_or_else(|| {
            (
                HostErrorCode::Unsupported,
                format!("Steamworks export {} is unavailable", $name),
            )
        })?;
        unsafe { std::mem::transmute::<*mut c_void, $signature>(address) }
    }};
}

fn interface(session: &SteamSession, name: &str, versions: &[u8]) -> HostResult<*mut c_void> {
    // Versioned accessors come first: proxy loaders can leave their forward
    // slot at zero, and `SteamSession::export` refuses to call those shells.
    for version in versions {
        if let Some(address) = session.export(&format!("SteamAPI_{name}_v{version:03}")) {
            let accessor: unsafe extern "C" fn() -> *mut c_void =
                unsafe { std::mem::transmute(address) };
            let handle = unsafe { accessor() };
            if !handle.is_null() {
                return Ok(handle);
            }
        }
    }
    // The internal lookup negotiates with the running Steam client. Both the
    // short name and the canonical version string are tried because loaders
    // usually only know the canonical one.
    if let Some(address) = session.export("SteamInternal_FindOrCreateUserInterface") {
        let find: unsafe extern "system" fn(i32, *const u8) -> *mut c_void =
            unsafe { std::mem::transmute(address) };
        let user = session.steam_user();
        for version in versions {
            for candidate in [
                format!("{name}{version:03}"),
                format!(
                    "STEAM{}_INTERFACE_VERSION{version:03}",
                    name.to_ascii_uppercase()
                ),
            ] {
                let mut text = candidate;
                text.push('\0');
                let handle = unsafe { find(user, text.as_ptr()) };
                if !handle.is_null() {
                    return Ok(handle);
                }
            }
        }
    }
    Err((
        HostErrorCode::Unsupported,
        format!("Steamworks interface {name} is unavailable"),
    ))
}

fn workshop_operation(
    session: &SteamSession,
    operation: Operation,
    item_id: u64,
) -> HostResult<u32> {
    let user = interface(session, "SteamUser", &[23, 22, 21, 20, 19])?;
    let get_steam_id = export!(
        session,
        "SteamAPI_ISteamUser_GetSteamID",
        unsafe extern "C" fn(*mut c_void) -> u64
    );
    let logged_on = export!(
        session,
        "SteamAPI_ISteamUser_BLoggedOn",
        unsafe extern "C" fn(*mut c_void) -> bool
    );
    let account = unsafe { get_steam_id(user) };
    if account == 0 || account as u32 == 0 {
        return Err((
            HostErrorCode::NoAccount,
            "Sign in to Steam to use Workshop subscriptions".into(),
        ));
    }
    if !unsafe { logged_on(user) } {
        return Err((
            HostErrorCode::AccountDataUnavailable,
            "Connect Steam to read or change the current account's Workshop subscriptions".into(),
        ));
    }
    let ugc = interface(
        session,
        "SteamUGC",
        &[22, 21, 20, 19, 18, 17, 16, 15, 14, 13, 12],
    )?;
    let get_state = export!(
        session,
        "SteamAPI_ISteamUGC_GetItemState",
        unsafe extern "C" fn(*mut c_void, u64) -> u32
    );
    let read_state = || {
        let bits = unsafe { get_state(ugc, item_id) };
        if unsafe { get_steam_id(user) } != account || !unsafe { logged_on(user) } {
            return Err((
                HostErrorCode::AccountDataUnavailable,
                "The Steam session changed while checking the Workshop item".into(),
            ));
        }
        Ok(bits)
    };
    let desired = match operation {
        Operation::Status => return read_state(),
        Operation::Subscribe => true,
        Operation::Unsubscribe => false,
    };
    let bits = read_state()?;
    if (bits & SUBSCRIBED != 0) == desired {
        return Ok(bits);
    }
    change_subscription(session, ugc, item_id, desired, read_state)
}

// Steamworks uses 8-byte callback packing on Windows x64. The EResult field
// is followed by four bytes of padding and then the published file ID.
#[repr(C)]
#[derive(Default)]
struct ChangeResult {
    result: i32,
    item_id: u64,
}

fn change_subscription(
    session: &SteamSession,
    ugc: *mut c_void,
    item_id: u64,
    desired: bool,
    read_state: impl Fn() -> HostResult<u32>,
) -> HostResult<u32> {
    let utils = interface(session, "SteamUtils", &[10, 9, 8, 7])?;
    let (symbol, callback_id) = if desired {
        ("SteamAPI_ISteamUGC_SubscribeItem", 1313)
    } else {
        ("SteamAPI_ISteamUGC_UnsubscribeItem", 1315)
    };
    let change = export!(
        session,
        symbol,
        unsafe extern "C" fn(*mut c_void, u64) -> u64
    );
    let is_complete = export!(
        session,
        "SteamAPI_ISteamUtils_IsAPICallCompleted",
        unsafe extern "C" fn(*mut c_void, u64, *mut bool) -> bool
    );
    let get_result = export!(
        session,
        "SteamAPI_ISteamUtils_GetAPICallResult",
        unsafe extern "C" fn(*mut c_void, u64, *mut c_void, i32, i32, *mut bool) -> bool
    );
    let run_callbacks = export!(session, "SteamAPI_RunCallbacks", unsafe extern "C" fn());

    let deadline = Instant::now() + CHANGE_TIMEOUT;
    let call = unsafe { change(ugc, item_id) };
    if call == 0 {
        return Err((
            HostErrorCode::AccountDataUnavailable,
            "Steam rejected the Workshop request".into(),
        ));
    }
    loop {
        unsafe { run_callbacks() };
        let mut failed = false;
        let complete = unsafe { is_complete(utils, call, &mut failed) };
        if failed {
            return Err((
                HostErrorCode::AccountDataUnavailable,
                "Steam lost the Workshop request result".into(),
            ));
        }
        if complete {
            let mut result = ChangeResult::default();
            let received = unsafe {
                get_result(
                    utils,
                    call,
                    (&mut result as *mut ChangeResult).cast(),
                    std::mem::size_of::<ChangeResult>() as i32,
                    callback_id,
                    &mut failed,
                )
            };
            if !received || failed || result.item_id != item_id {
                return Err((
                    HostErrorCode::InvalidData,
                    "Steam did not return a matching Workshop request result".into(),
                ));
            }
            if result.result != 1 {
                return Err((
                    HostErrorCode::AccountDataUnavailable,
                    format!(
                        "Steam rejected the Workshop change (EResult {})",
                        result.result
                    ),
                ));
            }
            break;
        }
        wait_for_next_poll(deadline)?;
    }
    loop {
        unsafe { run_callbacks() };
        let bits = read_state()?;
        if (bits & SUBSCRIBED != 0) == desired {
            return Ok(bits);
        }
        wait_for_next_poll(deadline)?;
    }
}

fn wait_for_next_poll(deadline: Instant) -> HostResult<()> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err((
            HostErrorCode::Timeout,
            "Steam did not confirm the Workshop change in time. Refresh the item before retrying."
                .into(),
        ));
    }
    std::thread::sleep(POLL_INTERVAL.min(remaining));
    Ok(())
}

// ---------------------------------------------------------------------------
// Persistent per-app Steamworks daemon (Route B)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum DaemonCommand {
    Subscribe { item_id: u64 },
    Unsubscribe { item_id: u64 },
    Progress { item_ids: Vec<u64> },
    Shutdown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DaemonRequest {
    id: u64,
    #[serde(flatten)]
    command: DaemonCommand,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DaemonResponse {
    id: u64,
    ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    items: Option<Vec<ItemStatus>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    code: Option<HostErrorCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl DaemonResponse {
    fn ok(id: u64, items: Vec<ItemStatus>) -> Self {
        Self {
            id,
            ok: true,
            items: Some(items),
            code: None,
            error: None,
        }
    }

    fn err(id: u64, code: HostErrorCode, error: impl Into<String>) -> Self {
        Self {
            id,
            ok: false,
            items: None,
            code: Some(code),
            error: Some(error.into()),
        }
    }
}

fn host_error_to_app(code: HostErrorCode, message: String) -> AppError {
    let kind = match code {
        HostErrorCode::NoAccount => ErrorKind::Permission,
        HostErrorCode::MissingLibrary => ErrorKind::NotFound,
        HostErrorCode::Unsupported => ErrorKind::Unsupported,
        HostErrorCode::BadRequest | HostErrorCode::InvalidData => ErrorKind::InvalidData,
        HostErrorCode::SteamNotRunning | HostErrorCode::InitFailed | HostErrorCode::Timeout => {
            ErrorKind::Io
        }
        HostErrorCode::AccountDataUnavailable => ErrorKind::Network,
    };
    AppError::new(kind, message)
}

/// Parent-side handle to a persistent `--steam-host workshop_daemon` child.
///
/// The child exits automatically when this handle is dropped so no orphan
/// process can keep marking the game as running in Steam.
pub struct DaemonHandle {
    app_id: u32,
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    alive: bool,
}

impl DaemonHandle {
    pub fn app_id(&self) -> u32 {
        self.app_id
    }

    pub fn is_alive(&mut self) -> bool {
        if !self.alive {
            return false;
        }
        match self.child.try_wait() {
            Ok(Some(_)) | Err(_) => {
                self.alive = false;
                false
            }
            Ok(None) => true,
        }
    }

    pub fn spawn(app_id: u32) -> AppResult<Self> {
        let libraries = steam::discover_libraries()?;
        let install_root = steam::find_appmanifest(&libraries, app_id)
            .map(|path| steam::parse_appmanifest(&path))
            .transpose()?
            .map(|manifest| manifest.install_path)
            .unwrap_or_default();
        let steam_root = steam::find_steam_root();
        let library =
            host::locate_steam_api(&install_root, steam_root.as_deref()).ok_or_else(|| {
                AppError::new(
                    ErrorKind::NotFound,
                    format!("Could not find steam_api64.dll for Steam app {app_id}"),
                )
            })?;
        let executable = std::env::current_exe().map_err(|e| AppError::io("Current exe", e))?;
        let mut child = Command::new(executable)
            .arg("--steam-host")
            .arg(DAEMON_VERB)
            .arg(app_id.to_string())
            .arg(&library)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| AppError::io("Spawn Steam Workshop daemon", e))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AppError::new(ErrorKind::Io, "Missing daemon stdin pipe"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppError::new(ErrorKind::Io, "Missing daemon stdout pipe"))?;
        let mut handle = Self {
            app_id,
            child,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
            next_id: 1,
            alive: true,
        };
        let ready = handle.read_response()?;
        if ready.id != 0 || !ready.ok {
            let code = ready.code.unwrap_or(HostErrorCode::InitFailed);
            let msg = ready
                .error
                .unwrap_or_else(|| "Steam Workshop daemon failed to initialize".to_string());
            return Err(host_error_to_app(code, msg));
        }
        Ok(handle)
    }

    pub fn subscribe(&mut self, item_id: u64) -> AppResult<ItemStatus> {
        let items = self.send(DaemonCommand::Subscribe { item_id })?;
        items.into_iter().next().ok_or_else(|| {
            AppError::new(
                ErrorKind::InvalidData,
                "Steam Workshop daemon returned no item status",
            )
        })
    }

    pub fn unsubscribe(&mut self, item_id: u64) -> AppResult<ItemStatus> {
        let items = self.send(DaemonCommand::Unsubscribe { item_id })?;
        items.into_iter().next().ok_or_else(|| {
            AppError::new(
                ErrorKind::InvalidData,
                "Steam Workshop daemon returned no item status",
            )
        })
    }

    pub fn progress(&mut self, item_ids: &[u64]) -> AppResult<Vec<ItemStatus>> {
        if item_ids.is_empty() {
            return Ok(Vec::new());
        }
        self.send(DaemonCommand::Progress {
            item_ids: item_ids.to_vec(),
        })
    }

    fn send(&mut self, command: DaemonCommand) -> AppResult<Vec<ItemStatus>> {
        if !self.is_alive() {
            return Err(AppError::new(
                ErrorKind::Io,
                "Steam Workshop daemon is no longer running",
            ));
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let request = DaemonRequest { id, command };
        let line = serde_json::to_string(&request)
            .map_err(|e| AppError::new(ErrorKind::InvalidData, e.to_string()))?;
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| AppError::new(ErrorKind::Io, "Daemon stdin closed"))?;
        if let Err(err) = writeln!(stdin, "{line}").and_then(|_| stdin.flush()) {
            self.alive = false;
            return Err(AppError::new(
                ErrorKind::Io,
                format!("Steam Workshop daemon closed: {err}"),
            ));
        }
        let response = self.read_response()?;
        if response.id != id {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "Steam Workshop daemon returned a mismatched response ID",
            ));
        }
        if response.ok {
            Ok(response.items.unwrap_or_default())
        } else {
            let code = response.code.unwrap_or(HostErrorCode::InvalidData);
            let msg = response
                .error
                .unwrap_or_else(|| "Steam Workshop daemon error".to_string());
            Err(host_error_to_app(code, msg))
        }
    }

    fn read_response(&mut self) -> AppResult<DaemonResponse> {
        let mut buf = String::new();
        loop {
            buf.clear();
            let read = self.stdout.read_line(&mut buf).map_err(|e| {
                self.alive = false;
                AppError::new(ErrorKind::Io, format!("Read Steam daemon failed: {e}"))
            })?;
            if read == 0 {
                self.alive = false;
                return Err(AppError::new(
                    ErrorKind::Io,
                    "Steam Workshop daemon exited unexpectedly (for example, stopped from Steam)",
                ));
            }
            let trimmed = buf.trim();
            let Some(payload) = trimmed.strip_prefix(RESULT_PREFIX) else {
                continue;
            };
            return serde_json::from_str(payload).map_err(|_| {
                AppError::new(
                    ErrorKind::InvalidData,
                    "Invalid Steam Workshop daemon response",
                )
            });
        }
    }
}

impl Drop for DaemonHandle {
    fn drop(&mut self) {
        if let Some(mut stdin) = self.stdin.take() {
            let req = DaemonRequest {
                id: 0,
                command: DaemonCommand::Shutdown,
            };
            if let Ok(line) = serde_json::to_string(&req) {
                let _ = writeln!(stdin, "{line}");
                let _ = stdin.flush();
            }
            drop(stdin);
        }
        let deadline = Instant::now() + DAEMON_SHUTDOWN_TIMEOUT;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    return;
                }
            }
        }
    }
}

fn read_item_status(
    session: &SteamSession,
    ugc: *mut c_void,
    user: *mut c_void,
    account: u64,
    item_id: u64,
) -> HostResult<ItemStatus> {
    let get_steam_id = export!(
        session,
        "SteamAPI_ISteamUser_GetSteamID",
        unsafe extern "C" fn(*mut c_void) -> u64
    );
    let logged_on = export!(
        session,
        "SteamAPI_ISteamUser_BLoggedOn",
        unsafe extern "C" fn(*mut c_void) -> bool
    );
    let get_state = export!(
        session,
        "SteamAPI_ISteamUGC_GetItemState",
        unsafe extern "C" fn(*mut c_void, u64) -> u32
    );
    let bits = unsafe { get_state(ugc, item_id) };
    if unsafe { get_steam_id(user) } != account || !unsafe { logged_on(user) } {
        return Err((
            HostErrorCode::AccountDataUnavailable,
            "The Steam session changed while checking the Workshop item".into(),
        ));
    }
    let state = SubscriptionState::from_bits(bits);
    let download = if state.downloading || state.download_pending || state.needs_update {
        session.export("SteamAPI_ISteamUGC_GetItemDownloadInfo").and_then(|addr| {
            let get_info: unsafe extern "C" fn(*mut c_void, u64, *mut u64, *mut u64) -> bool =
                unsafe { std::mem::transmute(addr) };
            let mut downloaded: u64 = 0;
            let mut total: u64 = 0;
            let ok = unsafe { get_info(ugc, item_id, &mut downloaded, &mut total) };
            (ok && (total > 0 || downloaded > 0)).then_some(DownloadProgress {
                bytes_downloaded: downloaded,
                bytes_total: total,
            })
        })
    } else {
        None
    };
    Ok(ItemStatus {
        item_id,
        state,
        download,
    })
}

fn write_daemon_response(response: &DaemonResponse) {
    if let Ok(json) = serde_json::to_string(response) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{RESULT_PREFIX}{json}");
        let _ = out.flush();
    }
}

/// Entry point for the persistent `--steam-host workshop_daemon` child process.
///
/// Serves JSONL commands on stdin/stdout until a `shutdown` command or EOF.
pub fn run_daemon_host_verb(library_path: &Path, app_id: u32) -> i32 {
    if app_id == 0 {
        write_daemon_response(&DaemonResponse::err(
            0,
            HostErrorCode::BadRequest,
            "Invalid Steam app ID",
        ));
        return host::EXIT_FAILURE;
    }
    let session = match SteamSession::load(library_path, app_id) {
        Ok(session) => session,
        Err((code, msg)) => {
            write_daemon_response(&DaemonResponse::err(0, code, msg));
            return host::EXIT_FAILURE;
        }
    };
    let (user, account, ugc) = match (|| -> HostResult<(*mut c_void, u64, *mut c_void)> {
        let user = interface(&session, "SteamUser", &[23, 22, 21, 20, 19])?;
        let get_steam_id = export!(
            &session,
            "SteamAPI_ISteamUser_GetSteamID",
            unsafe extern "C" fn(*mut c_void) -> u64
        );
        let logged_on = export!(
            &session,
            "SteamAPI_ISteamUser_BLoggedOn",
            unsafe extern "C" fn(*mut c_void) -> bool
        );
        let account = unsafe { get_steam_id(user) };
        if account == 0 || account as u32 == 0 {
            return Err((
                HostErrorCode::NoAccount,
                "Sign in to Steam to use Workshop subscriptions".into(),
            ));
        }
        if !unsafe { logged_on(user) } {
            return Err((
                HostErrorCode::AccountDataUnavailable,
                "Connect Steam to use Workshop subscriptions".into(),
            ));
        }
        let ugc = interface(
            &session,
            "SteamUGC",
            &[22, 21, 20, 19, 18, 17, 16, 15, 14, 13, 12],
        )?;
        Ok((user, account, ugc))
    })() {
        Ok(handles) => handles,
        Err((code, msg)) => {
            write_daemon_response(&DaemonResponse::err(0, code, msg));
            return host::EXIT_FAILURE;
        }
    };

    write_daemon_response(&DaemonResponse::ok(0, Vec::new()));

    let stdin = std::io::stdin();
    let mut line = String::new();
    let mut reader = BufReader::new(stdin.lock());
    loop {
        line.clear();
        let Ok(read) = reader.read_line(&mut line) else {
            break;
        };
        if read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: DaemonRequest = match serde_json::from_str(trimmed) {
            Ok(req) => req,
            Err(_) => {
                write_daemon_response(&DaemonResponse::err(
                    0,
                    HostErrorCode::BadRequest,
                    "Invalid daemon request JSON",
                ));
                continue;
            }
        };
        match req.command {
            DaemonCommand::Shutdown => {
                write_daemon_response(&DaemonResponse::ok(req.id, Vec::new()));
                break;
            }
            DaemonCommand::Progress { item_ids } => {
                if let Some(addr) = session.export("SteamAPI_RunCallbacks") {
                    let run_callbacks: unsafe extern "C" fn() =
                        unsafe { std::mem::transmute(addr) };
                    unsafe { run_callbacks() };
                }
                let mut items = Vec::with_capacity(item_ids.len());
                let mut failed = None;
                for item_id in item_ids {
                    if item_id == 0 {
                        continue;
                    }
                    match read_item_status(&session, ugc, user, account, item_id) {
                        Ok(status) => items.push(status),
                        Err(err) => {
                            failed = Some(err);
                            break;
                        }
                    }
                }
                match failed {
                    None => write_daemon_response(&DaemonResponse::ok(req.id, items)),
                    Some((code, msg)) => {
                        write_daemon_response(&DaemonResponse::err(req.id, code, msg));
                    }
                }
            }
            DaemonCommand::Subscribe { item_id } | DaemonCommand::Unsubscribe { item_id } => {
                let desired = matches!(req.command, DaemonCommand::Subscribe { .. });
                if item_id == 0 {
                    write_daemon_response(&DaemonResponse::err(
                        req.id,
                        HostErrorCode::BadRequest,
                        "Workshop item ID must be nonzero",
                    ));
                    continue;
                }
                let result = (|| -> HostResult<ItemStatus> {
                    let current = read_item_status(&session, ugc, user, account, item_id)?;
                    if current.state.subscribed == desired {
                        return Ok(current);
                    }
                    let get_state = export!(
                        &session,
                        "SteamAPI_ISteamUGC_GetItemState",
                        unsafe extern "C" fn(*mut c_void, u64) -> u32
                    );
                    let _ = change_subscription(&session, ugc, item_id, desired, || {
                        Ok(unsafe { get_state(ugc, item_id) })
                    })?;
                    read_item_status(&session, ugc, user, account, item_id)
                })();
                match result {
                    Ok(status) => {
                        write_daemon_response(&DaemonResponse::ok(req.id, vec![status]));
                    }
                    Err((code, msg)) => {
                        write_daemon_response(&DaemonResponse::err(req.id, code, msg));
                    }
                }
            }
        }
    }
    host::EXIT_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    const CITIES_SKYLINES: u32 = 255710;
    const ITEM_ID: u64 = u32::MAX as u64 + 123;

    #[test]
    fn status_preserves_full_ids_and_independent_steam_flags() {
        let state = run(
            Operation::Status,
            CITIES_SKYLINES,
            ITEM_ID,
            |op, app, item| {
                assert_eq!(
                    (op, app, item),
                    (Operation::Status, CITIES_SKYLINES, ITEM_ID)
                );
                Ok(0b110_1111)
            },
        )
        .unwrap();
        assert_eq!(
            state,
            SubscriptionState {
                subscribed: true,
                installed: true,
                needs_update: true,
                downloading: false,
                download_pending: true,
                disabled_locally: true,
            }
        );
    }

    #[test]
    fn status_distinguishes_empty_state_from_unavailable_steam() {
        let state = run(Operation::Status, CITIES_SKYLINES, ITEM_ID, |_, _, _| Ok(0)).unwrap();
        assert!(!state.subscribed);
        assert!(!state.installed);

        let unavailable = AppError::new(ErrorKind::Io, "Steam is unavailable");
        let result = run(Operation::Status, CITIES_SKYLINES, ITEM_ID, |_, _, _| {
            Err(unavailable.clone())
        });
        assert_eq!(result, Err(unavailable));
    }

    #[test]
    fn changes_require_matching_readback_and_do_not_imply_installation() {
        let subscribed = run(
            Operation::Subscribe,
            CITIES_SKYLINES,
            ITEM_ID,
            |op, _, _| {
                assert_eq!(op, Operation::Subscribe);
                Ok(0b01_0001)
            },
        )
        .unwrap();
        assert!(subscribed.subscribed && subscribed.downloading);
        assert!(!subscribed.installed);

        let unsubscribed = run(
            Operation::Unsubscribe,
            CITIES_SKYLINES,
            ITEM_ID,
            |op, _, _| {
                assert_eq!(op, Operation::Unsubscribe);
                Ok(0b00_0100)
            },
        )
        .unwrap();
        assert!(!unsubscribed.subscribed);
        assert!(unsubscribed.installed);

        for (op, bits) in [(Operation::Subscribe, 0), (Operation::Unsubscribe, 1)] {
            let error = run(op, CITIES_SKYLINES, ITEM_ID, |_, _, _| Ok(bits)).unwrap_err();
            assert_eq!(error.kind, ErrorKind::Conflict);
        }
    }

    #[test]
    fn invalid_ids_never_reach_the_host() {
        for (app, item) in [(0, ITEM_ID), (CITIES_SKYLINES, 0)] {
            let error = run(Operation::Subscribe, app, item, |_, _, _| {
                panic!("invalid request reached the Steam host");
            })
            .unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidData);
        }
    }

    #[test]
    fn host_report_preserves_errors_and_rejects_wrong_item_or_missing_state() {
        let report = |ok, item_id, state_bits, code, error| {
            serde_json::to_value(HostReport {
                ok,
                app_id: CITIES_SKYLINES,
                item_id,
                state_bits,
                code,
                error,
            })
            .unwrap()
        };
        let empty = report(true, ITEM_ID, Some(0), None, None);
        assert_eq!(parse_host_report(empty, CITIES_SKYLINES, ITEM_ID), Ok(0));
        let signed_out = report(
            false,
            ITEM_ID,
            None,
            Some(HostErrorCode::NoAccount),
            Some("Sign in to Steam".into()),
        );
        assert_eq!(
            parse_host_report(signed_out, CITIES_SKYLINES, ITEM_ID),
            Err(AppError::new(ErrorKind::Permission, "Sign in to Steam"))
        );
        for payload in [
            report(true, ITEM_ID + 1, Some(1), None, None),
            report(true, ITEM_ID, None, None, None),
        ] {
            let error = parse_host_report(payload, CITIES_SKYLINES, ITEM_ID).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidData);
        }
    }

    #[test]
    fn child_rejects_bad_input_before_loading_steamworks() {
        let line = run_host_verb(SUBSCRIBE_VERB, Path::new("unused.dll"), CITIES_SKYLINES, 0);
        let payload = line.strip_prefix(RESULT_PREFIX).unwrap();
        let report: HostReport = serde_json::from_str(payload).unwrap();
        assert_eq!(report.code, Some(HostErrorCode::BadRequest));
        assert!(report.state_bits.is_none());
    }
}
