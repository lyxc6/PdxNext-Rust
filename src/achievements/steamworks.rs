//! Achievement reads through a short-lived Steamworks host process.
//!
//! The launcher never links Steamworks. Every read spawns the current
//! executable with the internal host verb, the child loads exactly one
//! `steam_api64.dll`, reads the account's achievement state and exits. That
//! keeps the launcher process out of the Steam client's "game process" list
//! and keeps account data isolated in a process that is gone afterwards.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::contracts::GameInstallation;
use crate::steam::host::{
    format_result_line, locate_steam_api, HostAchievement, HostAchievementsResult, HostErrorCode,
    SteamSession, ACHIEVEMENTS_VERB, EXIT_FAILURE, EXIT_OK,
};

/// Verb that switches the executable into host mode.
pub const HOST_VERB: &str = "--steam-host";

/// Upper bound on the number of achievements a single read accepts.
const MAX_ACHIEVEMENTS: u32 = 4096;

/// Interface version strings for `ISteamUserStats`, newest first.
const USER_STATS_VERSIONS: [&str; 3] = [
    "STEAMUSERSTATS_INTERFACE_VERSION012",
    "STEAMUSERSTATS_INTERFACE_VERSION011",
    "STEAMUSERSTATS_INTERFACE_VERSION013",
];

/// Interface version strings for `ISteamUser`, newest first.
const USER_VERSIONS: [&str; 4] = [
    "SteamUser023",
    "SteamUser022",
    "SteamUser021",
    "SteamUser020",
];

/// `UserStatsReceived_t::k_iCallback`.
const CALLBACK_USER_STATS_RECEIVED: i32 = 1101;

/// `GlobalAchievementPercentagesReady_t::k_iCallback`.
const CALLBACK_GLOBAL_PERCENTAGES_READY: i32 = 1110;

/// `SteamAPICallCompleted_t::k_iCallback`.
const CALLBACK_API_CALL_COMPLETED: i32 = 703;

/// `EResult::k_EResultOK`.
const RESULT_OK: i32 = 1;

/// One achievement as read from the Steam client.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamworksEntry {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub hidden: bool,
    pub unlocked: Option<bool>,
    pub unlocked_at_unix_secs: Option<u64>,
    pub global_percent: Option<f64>,
    /// Hash of the unlocked icon, used to build the CDN url.
    pub icon_hash: Option<String>,
    /// Hash of the locked icon.
    pub icon_gray_hash: Option<String>,
}

/// A completed achievement read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamworksSnapshot {
    pub entries: Vec<SteamworksEntry>,
    /// The 32 bit account id the data belongs to.
    pub account_id: Option<u32>,
    /// The 64 bit Steam id the data belongs to.
    pub steam_id: Option<u64>,
}

/// Why a read failed. Each variant maps to a distinct product state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SteamworksError {
    /// The Steam client is not running.
    SteamNotRunning(String),
    /// Steam is running but no account is signed in.
    NoAccount(String),
    /// The signed in account has no data for this game.
    AccountDataUnavailable(String),
    /// No `steam_api64.dll` could be located.
    MissingLibrary(String),
    /// The library loaded but `SteamAPI_Init` failed.
    InitFailed(String),
    /// The library does not expose the achievement interfaces.
    Unsupported(String),
    /// The host child did not answer in time.
    Timeout,
    /// The host answered with something that could not be decoded.
    InvalidData(String),
}

impl SteamworksError {
    /// The machine readable class used by the host protocol.
    pub fn code(&self) -> HostErrorCode {
        match self {
            Self::SteamNotRunning(_) => HostErrorCode::SteamNotRunning,
            Self::NoAccount(_) => HostErrorCode::NoAccount,
            Self::AccountDataUnavailable(_) => HostErrorCode::AccountDataUnavailable,
            Self::MissingLibrary(_) => HostErrorCode::MissingLibrary,
            Self::InitFailed(_) => HostErrorCode::InitFailed,
            Self::Unsupported(_) => HostErrorCode::Unsupported,
            Self::Timeout => HostErrorCode::Timeout,
            Self::InvalidData(_) => HostErrorCode::InvalidData,
        }
    }

    /// The human readable detail.
    pub fn message(&self) -> String {
        match self {
            Self::SteamNotRunning(message)
            | Self::NoAccount(message)
            | Self::AccountDataUnavailable(message)
            | Self::MissingLibrary(message)
            | Self::InitFailed(message)
            | Self::Unsupported(message)
            | Self::InvalidData(message) => message.clone(),
            Self::Timeout => "Steam host did not answer in time".to_string(),
        }
    }
}

/// Read the current account's achievements for a game.
///
/// The read happens in a child process; this function only decides where the
/// library lives, starts the child and decodes its single result line.
pub fn read(game: &GameInstallation) -> Result<SteamworksSnapshot, SteamworksError> {
    let app_id = crate::steam::app_id_for_game(game)
        .ok_or_else(|| SteamworksError::Unsupported(format!("no Steam app id for {}", game.id)))?;
    let steam_root = crate::steam::find_steam_root();
    let library = locate_steam_api(&game.install_root, steam_root.as_deref()).ok_or_else(|| {
        SteamworksError::MissingLibrary(format!(
            "no steam_api64.dll found for {}",
            game.install_root.display()
        ))
    })?;
    let account_id = active_account_id();
    let result = run_host_child(app_id, &library)?;
    match result {
        HostAchievementsResult {
            ok: true,
            items: Some(items),
            steam_id,
            ..
        } => {
            let steam_id = steam_id.filter(|id| *id != 0);
            if let (Some(expected), Some(actual)) = (account_id, steam_id.map(account_id_of)) {
                if expected != actual {
                    return Err(SteamworksError::AccountDataUnavailable(format!(
                        "Steam host answered for account {actual}, active account is {expected}"
                    )));
                }
            }
            Ok(SteamworksSnapshot {
                entries: items.into_iter().map(entry_from_host).collect(),
                account_id,
                steam_id,
            })
        }
        HostAchievementsResult {
            ok: false,
            code,
            error,
            detail,
            ..
        } => {
            let message = error
                .or(detail)
                .unwrap_or_else(|| "Steam host failed".to_string());
            Err(match code {
                Some(HostErrorCode::SteamNotRunning) => SteamworksError::SteamNotRunning(message),
                Some(HostErrorCode::NoAccount) => SteamworksError::NoAccount(message),
                Some(HostErrorCode::AccountDataUnavailable) => {
                    SteamworksError::AccountDataUnavailable(message)
                }
                Some(HostErrorCode::MissingLibrary) => SteamworksError::MissingLibrary(message),
                Some(HostErrorCode::Unsupported) => SteamworksError::Unsupported(message),
                Some(HostErrorCode::Timeout) => SteamworksError::Timeout,
                _ => SteamworksError::InitFailed(message),
            })
        }
        HostAchievementsResult { ok: true, items: None, .. } => {
            Err(SteamworksError::InvalidData(
                "Steam host returned success without items".to_string(),
            ))
        }
    }
}

fn entry_from_host(entry: HostAchievement) -> SteamworksEntry {
    SteamworksEntry {
        id: entry.id,
        name: entry.name,
        description: entry.description,
        hidden: entry.hidden,
        unlocked: entry.unlocked,
        unlocked_at_unix_secs: entry.unlock_time,
        global_percent: entry.global_percent,
        icon_hash: entry.icon_hash,
        icon_gray_hash: entry.icon_gray_hash,
    }
}

/// The 32 bit account id of the currently signed in Steam account.
pub fn active_account_id() -> Option<u32> {
    // The registry prints the account id as a hexadecimal DWORD.
    crate::achievements::steam_cache::registry_active_account().filter(|id| *id != 0)
}

/// The account id encoded in a 64 bit Steam id.
pub fn account_id_of(steam_id: u64) -> u32 {
    // Individual accounts are the base offset plus the 32 bit account id.
    const INDIVIDUAL_BASE: u64 = 76_561_197_960_265_728;
    if steam_id >= INDIVIDUAL_BASE && steam_id < INDIVIDUAL_BASE + (1u64 << 32) {
        (steam_id - INDIVIDUAL_BASE) as u32
    } else {
        ((steam_id >> 32) & 0xffff_ffff) as u32
    }
}

fn run_host_child(app_id: u32, library: &Path) -> Result<HostAchievementsResult, SteamworksError> {
    let output = crate::steam::host::run_host_process(ACHIEVEMENTS_VERB, app_id, library, &[])
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::TimedOut => SteamworksError::Timeout,
            _ => SteamworksError::InvalidData(format!("cannot start Steam host: {error}")),
        })?;
    match output.result_json() {
        Some(value) => serde_json::from_value(value).map_err(|error| {
            SteamworksError::InvalidData(format!("Steam host result could not be decoded: {error}"))
        }),
        None => {
            let detail = output.stderr.trim();
            Err(SteamworksError::InvalidData(if detail.is_empty() {
                "Steam host produced no result".to_string()
            } else {
                detail.to_string()
            }))
        }
    }
}

/// Run the host child for the achievement verb.
///
/// Returns the process exit code; the result line is written to stdout.
pub fn run_host(args: Vec<String>) -> i32 {
    // The Steam client can block inside `SteamAPI_Init` when another process
    // already owns the app id. The watchdog makes sure the child can never
    // outlive its usefulness and stay behind as an orphan.
    start_watchdog();
    let mut iter = args.into_iter();
    let verb = iter.next().unwrap_or_default();
    if verb != ACHIEVEMENTS_VERB {
        let result = HostAchievementsResult::failure(
            HostErrorCode::BadRequest,
            format!("unknown host verb: {verb}"),
        );
        println!("{}", format_result_line(&result));
        return EXIT_FAILURE;
    }
    let Some(app_id) = iter.next().and_then(|value| value.parse::<u32>().ok()) else {
        let result = HostAchievementsResult::failure(
            HostErrorCode::BadRequest,
            "host verb needs an app id",
        );
        println!("{}", format_result_line(&result));
        return EXIT_FAILURE;
    };
    let Some(library) = iter.next().map(PathBuf::from) else {
        let result = HostAchievementsResult::failure(
            HostErrorCode::BadRequest,
            "host verb needs a steam_api64.dll path",
        );
        println!("{}", format_result_line(&result));
        return EXIT_FAILURE;
    };
    let result = read_in_process(app_id, &library);
    println!("{}", format_result_line(&result));
    if result.ok {
        EXIT_OK
    } else {
        EXIT_FAILURE
    }
}

/// Hard limit on the host child's lifetime.
const HOST_WATCHDOG_SECONDS: u64 = 45;

/// Exit the host process when it outlives its deadline.
fn start_watchdog() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(HOST_WATCHDOG_SECONDS));
        // The parent already stopped waiting; leaving no result behind is
        // better than keeping a process registered with the Steam client.
        std::process::exit(EXIT_FAILURE);
    });
}

fn read_in_process(app_id: u32, library: &Path) -> HostAchievementsResult {
    let session = match SteamSession::load(library, app_id) {
        Ok(session) => session,
        Err((code, message)) => return HostAchievementsResult::failure(code, message),
    };
    let user_stats = match find_user_stats(&session) {
        Some(pointer) => pointer,
        None => {
            return HostAchievementsResult::failure(
                HostErrorCode::Unsupported,
                "steam_api64.dll does not expose a usable ISteamUserStats interface",
            )
        }
    };
    // The manual dispatch pipeline is initialised once per session.
    if let Some(dispatch_init) = session.export("SteamAPI_ManualDispatch_Init") {
        let init: unsafe extern "system" fn() = unsafe { std::mem::transmute(dispatch_init) };
        unsafe { init() };
    }
    let steam_id = read_steam_id(&session);
    let count = match count_achievements(&session, user_stats) {
        Some(count) => count,
        None => {
            return HostAchievementsResult::failure(
                HostErrorCode::Unsupported,
                "cannot read the achievement count",
            )
        }
    };
    if count == 0 {
        return HostAchievementsResult::empty(steam_id);
    }
    if steam_id.is_none() {
        return HostAchievementsResult::failure(
            HostErrorCode::NoAccount,
            "no Steam account is signed in",
        );
    }
    // Unlock state is only trustworthy after the client answered the stats
    // request for this account.
    match request_user_stats(&session, user_stats, steam_id.unwrap_or_default()) {
        Ok(()) => {}
        Err(error) => return HostAchievementsResult::failure(error.code(), error.message()),
    }
    let percentages = match request_global_percentages(&session, user_stats) {
        Some(percentages) => percentages,
        None => Vec::new(),
    };
    let items = read_items(&session, user_stats, count, &percentages);
    HostAchievementsResult::success(items, steam_id)
}

/// Ask the client for this account's stats and wait for the answer.
fn request_user_stats(
    session: &SteamSession,
    user_stats: *mut std::ffi::c_void,
    steam_id: u64,
) -> Result<(), SteamworksError> {
    let export = session
        .export("SteamAPI_ISteamUserStats_RequestUserStats")
        .ok_or_else(|| {
            SteamworksError::Unsupported(
                "steam_api64.dll does not expose RequestUserStats".to_string(),
            )
        })?;
    // The flat export returns the async call handle, not a success flag.
    let request: unsafe extern "system" fn(*mut std::ffi::c_void, u64) -> u64 =
        unsafe { std::mem::transmute(export) };
    if unsafe { request(user_stats, steam_id) } == 0 {
        return Err(SteamworksError::AccountDataUnavailable(
            "Steam client refused the user stats request".to_string(),
        ));
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    // Older libraries ship no manual dispatch API. There the classic
    // callback pump runs and the readiness of the account data is probed
    // through the achievement query itself.
    let manual_dispatch = session.export("SteamAPI_ManualDispatch_RunFrame").is_some();
    let run_callbacks = session.export("SteamAPI_RunCallbacks").map(|export| {
        unsafe {
            std::mem::transmute::<*mut std::ffi::c_void, unsafe extern "system" fn()>(export)
        }
    });
    while Instant::now() < deadline {
        if manual_dispatch {
            match pump_once(session) {
                // `k_EResultOK` is 1; anything else means the client refused
                // the request or the account has no data for this game.
                Some(PumpEvent::UserStatsReceived(RESULT_OK)) => return Ok(()),
                Some(PumpEvent::UserStatsReceived(result)) => {
                    return Err(SteamworksError::AccountDataUnavailable(format!(
                        "Steam answered the user stats request with EResult {result}"
                    )));
                }
                _ => {}
            }
        } else {
            if let Some(run_callbacks) = run_callbacks {
                unsafe { run_callbacks() };
            }
            if user_stats_ready(session, user_stats) {
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(SteamworksError::AccountDataUnavailable(
        "Steam client did not answer the user stats request in time".to_string(),
    ))
}

/// Whether the account's achievement data is readable.
///
/// `GetAchievementAndUnlockTime` only answers once the stats request has been
/// served, so a successful call means the account data arrived.
fn user_stats_ready(session: &SteamSession, user_stats: *mut std::ffi::c_void) -> bool {
    let Some(export) =
        session.export("SteamAPI_ISteamUserStats_GetAchievementAndUnlockTime")
    else {
        return false;
    };
    let function: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *const u8,
        *mut bool,
        *mut u32,
    ) -> bool = unsafe { std::mem::transmute(export) };
    let Some(name_export) = session.export("SteamAPI_ISteamUserStats_GetAchievementName") else {
        return false;
    };
    let get_name: unsafe extern "system" fn(*mut std::ffi::c_void, u32) -> *const u8 =
        unsafe { std::mem::transmute(name_export) };
    let pointer = unsafe { get_name(user_stats, 0) };
    if pointer.is_null() {
        return false;
    }
    let mut achieved = false;
    let mut seconds = 0u32;
    unsafe { function(user_stats, pointer, &mut achieved, &mut seconds) }
}

fn find_user_stats(session: &SteamSession) -> Option<*mut std::ffi::c_void> {
    let finder = session.export("SteamInternal_FindOrCreateUserInterface")?;
    let find: unsafe extern "system" fn(i32, *const u8) -> *mut std::ffi::c_void =
        unsafe { std::mem::transmute(finder) };
    let user = session.steam_user();
    for version in USER_STATS_VERSIONS {
        let mut name = version.to_string();
        name.push('\0');
        let pointer = unsafe { find(user, name.as_ptr()) };
        if pointer.is_null() {
            continue;
        }
        // A count of zero means the version string was accepted but the
        // object behind it does not match; such a pointer is not trusted.
        match count_achievements(session, pointer) {
            Some(count) if count > 0 => {
                debug_log(&format!("ISteamUserStats {version} -> {count} achievements"));
                return Some(pointer);
            }
            Some(count) => {
                debug_log(&format!("ISteamUserStats {version} -> {count} achievements"));
            }
            None => {
                debug_log(&format!("ISteamUserStats {version} -> unreadable count"));
            }
        }
    }
    // A pointer that failed the count check points at an object whose layout
    // does not match; calling into it would be undefined behaviour.
    None
}

/// Write a diagnostic line to stderr when `PDXNEXT_STEAM_DEBUG` is set.
fn debug_log(message: &str) {
    if std::env::var_os("PDXNEXT_STEAM_DEBUG").is_some() {
        eprintln!("[pdxnext-steam] {message}");
    }
}

fn count_achievements(
    session: &SteamSession,
    user_stats: *mut std::ffi::c_void,
) -> Option<u32> {
    let export = session.export("SteamAPI_ISteamUserStats_GetNumAchievements")?;
    let function: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32 =
        unsafe { std::mem::transmute(export) };
    let count = unsafe { function(user_stats) };
    debug_log(&format!("GetNumAchievements -> {count}"));
    if count <= MAX_ACHIEVEMENTS {
        Some(count)
    } else {
        None
    }
}

fn read_steam_id(session: &SteamSession) -> Option<u64> {
    let export = session.export("SteamAPI_ISteamUser_GetSteamID")?;
    // The flat export takes the `ISteamUser` interface pointer and returns
    // the 64 bit Steam id directly.
    let function: unsafe extern "system" fn(*mut std::ffi::c_void) -> u64 =
        unsafe { std::mem::transmute(export) };
    let user = find_user_interface(session, &USER_VERSIONS)?;
    let steam_id = unsafe { function(user) };
    (steam_id != 0).then_some(steam_id)
}

/// Find an interface pointer by its version strings.
fn find_user_interface(session: &SteamSession, versions: &[&str]) -> Option<*mut std::ffi::c_void> {
    let finder = session.export("SteamInternal_FindOrCreateUserInterface")?;
    let find: unsafe extern "system" fn(i32, *const u8) -> *mut std::ffi::c_void =
        unsafe { std::mem::transmute(finder) };
    let user = session.steam_user();
    for version in versions {
        let mut name = version.to_string();
        name.push('\0');
        let pointer = unsafe { find(user, name.as_ptr()) };
        if !pointer.is_null() {
            return Some(pointer);
        }
    }
    None
}

fn read_items(
    session: &SteamSession,
    user_stats: *mut std::ffi::c_void,
    count: u32,
    percentages: &[(String, f64)],
) -> Vec<HostAchievement> {
    let total = count.min(MAX_ACHIEVEMENTS);
    let name_export = match session.export("SteamAPI_ISteamUserStats_GetAchievementName") {
        Some(export) => export,
        None => return Vec::new(),
    };
    let get_name: unsafe extern "system" fn(*mut std::ffi::c_void, u32) -> *const u8 =
        unsafe { std::mem::transmute(name_export) };
    let attribute_export = session.export("SteamAPI_ISteamUserStats_GetAchievementDisplayAttribute");
    let get_attribute: Option<
        unsafe extern "system" fn(*mut std::ffi::c_void, *const u8, *const u8) -> *const u8,
    > = attribute_export.map(|export| unsafe { std::mem::transmute(export) });
    let unlock_export = session.export("SteamAPI_ISteamUserStats_GetAchievementAndUnlockTime");
    let get_unlock: Option<
        unsafe extern "system" fn(*mut std::ffi::c_void, *const u8, *mut bool, *mut u32) -> bool,
    > = unlock_export.map(|export| unsafe { std::mem::transmute(export) });
    let percent_export = session.export("SteamAPI_ISteamUserStats_GetAchievementAchievedPercent");
    let get_percent: Option<
        unsafe extern "system" fn(*mut std::ffi::c_void, *const u8, *mut f32) -> bool,
    > = percent_export.map(|export| unsafe { std::mem::transmute(export) });

    let mut items = Vec::with_capacity(total as usize);
    for index in 0..total {
        let name_pointer = unsafe { get_name(user_stats, index) };
        if name_pointer.is_null() {
            continue;
        }
        let api_name = unsafe { std::ffi::CStr::from_ptr(name_pointer.cast()) }
            .to_string_lossy()
            .into_owned();
        if api_name.trim().is_empty() {
            continue;
        }
        let mut c_api_name = api_name.clone();
        c_api_name.push('\0');
        let attribute = |key: &str| -> Option<String> {
            let get = get_attribute?;
            let mut c_key = key.to_string();
            c_key.push('\0');
            let pointer = unsafe { get(user_stats, c_api_name.as_ptr(), c_key.as_ptr()) };
            if pointer.is_null() {
                None
            } else {
                let text = unsafe { std::ffi::CStr::from_ptr(pointer.cast()) }
                    .to_string_lossy()
                    .into_owned();
                if text.trim().is_empty() {
                    None
                } else {
                    Some(text)
                }
            }
        };
        let mut unlocked = None;
        let mut unlock_time = None;
        if let Some(get_unlock) = get_unlock {
            let mut achieved = false;
            let mut seconds = 0u32;
            if unsafe { get_unlock(user_stats, c_api_name.as_ptr(), &mut achieved, &mut seconds) } {
                unlocked = Some(achieved);
                if achieved && seconds != 0 {
                    unlock_time = Some(seconds as u64);
                }
            }
        }
        let global_percent = percentages
            .iter()
            .find(|(id, _)| id.eq_ignore_ascii_case(&api_name))
            .map(|(_, percent)| *percent)
            .or_else(|| {
                let get = get_percent?;
                let mut value = 0f32;
                if unsafe { get(user_stats, c_api_name.as_ptr(), &mut value) } {
                    Some((value as f64).clamp(0.0, 100.0))
                } else {
                    None
                }
            });
        items.push(HostAchievement {
            id: api_name,
            name: attribute("name"),
            description: attribute("desc"),
            hidden: attribute("hidden").as_deref() == Some("1"),
            unlocked,
            unlock_time,
            global_percent,
            icon_hash: attribute("icon"),
            icon_gray_hash: attribute("icon_gray"),
        });
    }
    items
}

/// Request the global unlock percentages and wait for the callback.
///
/// Returns an empty list when the client does not answer in time; the page
/// then shows the value as unavailable instead of inventing a number.
fn request_global_percentages(
    session: &SteamSession,
    user_stats: *mut std::ffi::c_void,
) -> Option<Vec<(String, f64)>> {
    let export = session.export("SteamAPI_ISteamUserStats_RequestGlobalAchievementPercentages")?;
    let request: unsafe extern "system" fn(*mut std::ffi::c_void) -> u64 =
        unsafe { std::mem::transmute(export) };
    let call = unsafe { request(user_stats) };
    if call == 0 {
        return None;
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let PumpEvent::ApiCallCompleted { call: done, callback } = pump_once(session)? {
            if done != call {
                continue;
            }
            if callback == CALLBACK_GLOBAL_PERCENTAGES_READY {
                return Some(Vec::new());
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

/// What a single callback pump observed.
enum PumpEvent {
    /// `UserStatsReceived_t` with the given `EResult`.
    UserStatsReceived(i32),
    /// `SteamAPICallCompleted_t` for the given async call and callback id.
    ApiCallCompleted { call: u64, callback: i32 },
    /// Something else arrived.
    Other,
}

/// Pump Steam callbacks once and report the interesting ones.
fn pump_once(session: &SteamSession) -> Option<PumpEvent> {
    let pipe_export = session.export("SteamAPI_GetHSteamPipe")?;
    let get_pipe: unsafe extern "system" fn() -> i32 = unsafe { std::mem::transmute(pipe_export) };
    let pipe = unsafe { get_pipe() };
    let run_frame_export = session.export("SteamAPI_ManualDispatch_RunFrame")?;
    let run_frame: unsafe extern "system" fn(i32) = unsafe { std::mem::transmute(run_frame_export) };
    let next_export = session.export("SteamAPI_ManualDispatch_GetNextCallback")?;
    let next: unsafe extern "system" fn(i32, *mut CallbackMessage) -> bool =
        unsafe { std::mem::transmute(next_export) };
    let free_export = session.export("SteamAPI_ManualDispatch_FreeLastCallback")?;
    let free: unsafe extern "system" fn(i32) = unsafe { std::mem::transmute(free_export) };
    let result_export = session.export("SteamAPI_ManualDispatch_GetAPICallResult")?;
    let get_result: unsafe extern "system" fn(
        i32,
        u64,
        *mut std::ffi::c_void,
        u32,
        i32,
        *mut bool,
    ) -> bool = unsafe { std::mem::transmute(result_export) };
    let mut message = CallbackMessage::default();
    unsafe { run_frame(pipe) };
    while unsafe { next(pipe, &mut message) } {
        let callback_id = message.callback_id;
        let param = message.param;
        let mut event = PumpEvent::Other;
        if callback_id == CALLBACK_USER_STATS_RECEIVED && !param.is_null() {
            let received = unsafe { &*(param as *const UserStatsReceived) };
            event = PumpEvent::UserStatsReceived(received.result);
        } else if callback_id == CALLBACK_API_CALL_COMPLETED && !param.is_null() {
            let completed = unsafe { &*(param as *const ApiCallCompleted) };
            if completed.callback == CALLBACK_GLOBAL_PERCENTAGES_READY {
                let mut buffer = [0u8; 16];
                let mut io_failure = false;
                let ok = unsafe {
                    get_result(
                        pipe,
                        completed.async_call,
                        buffer.as_mut_ptr() as *mut std::ffi::c_void,
                        buffer.len() as u32,
                        CALLBACK_GLOBAL_PERCENTAGES_READY,
                        &mut io_failure,
                    )
                };
                if ok && !io_failure {
                    let ready = unsafe { &*(buffer.as_ptr() as *const GlobalPercentagesReady) };
                    if ready.result == RESULT_OK {
                        event = PumpEvent::ApiCallCompleted {
                            call: completed.async_call,
                            callback: CALLBACK_GLOBAL_PERCENTAGES_READY,
                        };
                    }
                }
            }
        }
        unsafe { free(pipe) };
        if !matches!(event, PumpEvent::Other) {
            return Some(event);
        }
    }
    None
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CallbackMessage {
    steam_user: i32,
    callback_id: i32,
    param: *mut std::ffi::c_void,
    param_size: i32,
}

#[repr(C)]
struct ApiCallCompleted {
    async_call: u64,
    callback: i32,
    param_size: u32,
}

#[repr(C)]
struct UserStatsReceived {
    game_id: u64,
    result: i32,
    steam_id_user: u64,
}

#[repr(C)]
struct GlobalPercentagesReady {
    game_id: u64,
    result: i32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_id_is_extracted_from_steam_id() {
        assert_eq!(account_id_of(76561198370719182), 410_453_454);
    }

    #[test]
    fn error_codes_map_to_product_states() {
        assert_eq!(
            SteamworksError::SteamNotRunning("x".into()).code(),
            HostErrorCode::SteamNotRunning
        );
        assert_eq!(
            SteamworksError::AccountDataUnavailable("x".into()).code(),
            HostErrorCode::AccountDataUnavailable
        );
        assert_eq!(SteamworksError::Timeout.code(), HostErrorCode::Timeout);
    }
}
