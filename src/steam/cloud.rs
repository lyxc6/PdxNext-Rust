//! Read-only Steam Cloud checks through the short-lived Steamworks host.
//!
//! The host asks the running Steam client only for:
//! - whether Cloud is enabled for the signed-in account and this AppID;
//! - the current account/AppID's RemoteStorage file metadata.
//!
//! It never reads file contents, writes RemoteStorage, changes synchronization,
//! or calls any cloud mutation API. A successful answer describes the client's
//! configuration and file index. It does not prove that every save transfer has
//! completed.

use crate::contracts::GameInstallation;
use crate::steam::host::{
    self, HostErrorCode, HostProcessOutput, SteamSession, RESULT_PREFIX,
};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::path::Path;

pub const VERB: &str = "cloud-status";

const REMOTE_STORAGE_VERSIONS: [&str; 4] = [
    "STEAMREMOTESTORAGE_INTERFACE_VERSION016",
    "STEAMREMOTESTORAGE_INTERFACE_VERSION015",
    "STEAMREMOTESTORAGE_INTERFACE_VERSION014",
    "STEAMREMOTESTORAGE_INTERFACE_VERSION013",
];
const USER_VERSIONS: [&str; 5] = [
    "SteamUser023",
    "SteamUser022",
    "SteamUser021",
    "SteamUser020",
    "SteamUser019",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveCloudSnapshot {
    pub ok: bool,
    pub steam_id: Option<u64>,
    pub account_cloud_enabled: Option<bool>,
    pub app_cloud_enabled: Option<bool>,
    pub file_count: usize,
    pub total_bytes: u64,
    pub latest_unix_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<HostErrorCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl LiveCloudSnapshot {
    fn failure(code: HostErrorCode, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            steam_id: None,
            account_cloud_enabled: None,
            app_cloud_enabled: None,
            file_count: 0,
            total_bytes: 0,
            latest_unix_secs: None,
            code: Some(code),
            error: Some(message.into()),
        }
    }
}

/// Ask the running Steam client for this account/AppID's read-only Cloud
/// configuration and cached RemoteStorage metadata.
pub fn live_status(game: &GameInstallation) -> Result<LiveCloudSnapshot, String> {
    let app_id = crate::steam::app_id_for_game(game)
        .ok_or_else(|| "此游戏没有已知的 Steam AppID".to_string())?;
    if !crate::steam::is_steam_running() {
        return Err("Steam 尚未运行。请打开 Steam 后重试。".to_string());
    }
    let library = host::locate_steam_api()
        .map_err(|error| format!("Steam runtime unavailable: {error}"))?;
    let expected_account = crate::accounts::active_steam_account_id();
    let output = host::run_host_process(VERB, app_id, &library, &[])
        .map_err(|error| format!("Steam Cloud check failed: {error}"))?;
    let snapshot = parse_output(&output)?;
    if !snapshot.ok {
        return Err(snapshot
            .error
            .unwrap_or_else(|| "Steam Cloud check was rejected".to_string()));
    }
    let actual_account = snapshot.steam_id.and_then(account_id_from_steam_id);
    if expected_account.is_some() && actual_account != expected_account {
        return Err("Steam account changed during the Cloud check".to_string());
    }
    if crate::accounts::active_steam_account_id().is_some_and(|id| Some(id) != actual_account) {
        return Err("Steam account changed during the Cloud check".to_string());
    }
    Ok(snapshot)
}

fn parse_output(output: &HostProcessOutput) -> Result<LiveCloudSnapshot, String> {
    let value = output.result_json().ok_or_else(|| {
        "Steam host returned no Cloud status".to_string()
    })?;
    serde_json::from_value(value)
        .map_err(|error| format!("Steam Cloud status could not be decoded: {error}"))
}

fn account_id_from_steam_id(steam_id: u64) -> Option<u32> {
    const INDIVIDUAL_BASE: u64 = 76_561_197_960_265_728;
    if steam_id >= INDIVIDUAL_BASE && steam_id < INDIVIDUAL_BASE + (1u64 << 32) {
        Some((steam_id - INDIVIDUAL_BASE) as u32)
    } else {
        let account = ((steam_id >> 32) & 0xffff_ffff) as u32;
        (account != 0).then_some(account)
    }
}

/// Entry point inside the one-shot host process.
pub fn run_host(args: &[String]) -> (String, bool) {
    let _watchdog = std::thread::Builder::new()
        .name("pdxnext-cloud-watchdog".into())
        .spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(45));
            std::process::exit(1);
        });
    let Some(app_id) = args.get(1).and_then(|value| value.parse::<u32>().ok()) else {
        return host_line(LiveCloudSnapshot::failure(
            HostErrorCode::BadRequest,
            "cloud host verb needs an app id",
        ));
    };
    let Some(library) = args.get(2).map(std::path::PathBuf::from) else {
        return host_line(LiveCloudSnapshot::failure(
            HostErrorCode::BadRequest,
            "cloud host verb needs a steam_api64.dll path",
        ));
    };
    let snapshot = read_in_process(app_id, &library);
    host_line(snapshot)
}

fn host_line(result: LiveCloudSnapshot) -> (String, bool) {
    let payload = serde_json::to_string(&result).unwrap_or_else(|_| {
        "{\"ok\":false,\"error\":\"result serialization failed\",\"code\":\"invalidData\"}"
            .to_string()
    });
    (format!("{RESULT_PREFIX}{payload}"), result.ok)
}

fn read_in_process(app_id: u32, library: &Path) -> LiveCloudSnapshot {
    let session = match SteamSession::load(library, app_id) {
        Ok(session) => session,
        Err((code, message)) => return LiveCloudSnapshot::failure(code, message),
    };
    let Some(steam_id) = current_steam_id(&session) else {
        return LiveCloudSnapshot::failure(
            HostErrorCode::NoAccount,
            "no Steam account is signed in",
        );
    };
    let remote_storage = match interface(
        &session,
        "SteamRemoteStorage",
        &REMOTE_STORAGE_VERSIONS,
        &[16, 15, 14, 13],
    ) {
        Ok(pointer) => pointer,
        Err((code, message)) => return LiveCloudSnapshot::failure(code, message),
    };
    let account_enabled = flag_call(
        &session,
        remote_storage,
        "SteamAPI_ISteamRemoteStorage_IsCloudEnabledForAccount",
    );
    let app_enabled = flag_call(
        &session,
        remote_storage,
        "SteamAPI_ISteamRemoteStorage_IsCloudEnabledForApp",
    );
    let file_count_function = match export_fn::<
        unsafe extern "system" fn(*mut c_void) -> i32,
    >(&session, "SteamAPI_ISteamRemoteStorage_GetFileCount") {
        Ok(function) => function,
        Err((code, message)) => return LiveCloudSnapshot::failure(code, message),
    };
    let count = unsafe { file_count_function(remote_storage) };
    if count < 0 || count > 100_000 {
        return LiveCloudSnapshot::failure(
            HostErrorCode::InvalidData,
            "Steam returned an invalid RemoteStorage file count",
        );
    }
    let name_and_size = match export_fn::<
        unsafe extern "system" fn(*mut c_void, i32, *mut i32) -> *const std::ffi::c_char,
    >(&session, "SteamAPI_ISteamRemoteStorage_GetFileNameAndSize") {
        Ok(function) => function,
        Err((code, message)) => return LiveCloudSnapshot::failure(code, message),
    };
    let timestamp = export_fn::<
        unsafe extern "system" fn(*mut c_void, *const std::ffi::c_char) -> i64,
    >(&session, "SteamAPI_ISteamRemoteStorage_GetFileTimestamp")
    .ok();
    let mut total_bytes = 0u64;
    let mut latest_unix_secs = None;
    for index in 0..count {
        let mut size = 0i32;
        let pointer = unsafe { name_and_size(remote_storage, index, &mut size) };
        if pointer.is_null() {
            continue;
        }
        if size > 0 {
            total_bytes = total_bytes.saturating_add(size as u64);
        }
        if let Some(timestamp) = timestamp {
            let value = unsafe { timestamp(remote_storage, pointer) };
            if value > 0 {
                latest_unix_secs = latest_unix_secs.max(Some(value as u64));
            }
        }
    }
    LiveCloudSnapshot {
        ok: true,
        steam_id: Some(steam_id),
        account_cloud_enabled: account_enabled,
        app_cloud_enabled: app_enabled,
        file_count: count as usize,
        total_bytes,
        latest_unix_secs,
        code: None,
        error: None,
    }
}

fn current_steam_id(session: &SteamSession) -> Option<u64> {
    let user_versions: [u8; 5] = [23, 22, 21, 20, 19];
    let user = interface(session, "SteamUser", &USER_VERSIONS, &user_versions).ok()?;
    let function = export_fn::<unsafe extern "system" fn(*mut c_void) -> u64>(
        session,
        "SteamAPI_ISteamUser_GetSteamID",
    )
    .ok()?;
    let steam_id = unsafe { function(user) };
    (steam_id != 0).then_some(steam_id)
}

fn flag_call(
    session: &SteamSession,
    remote_storage: *mut c_void,
    symbol: &str,
) -> Option<bool> {
    let function = export_fn::<unsafe extern "system" fn(*mut c_void) -> u8>(
        session, symbol,
    )
    .ok()?;
    Some(unsafe { function(remote_storage) } != 0)
}

fn export_fn<T: Copy>(session: &SteamSession, symbol: &str) -> Result<T, (HostErrorCode, String)> {
    let address = session.export(symbol).ok_or_else(|| {
        (
            HostErrorCode::Unsupported,
            format!("Steamworks export {symbol} is unavailable"),
        )
    })?;
    Ok(unsafe { std::mem::transmute_copy(&address) })
}

fn interface(
    session: &SteamSession,
    name: &str,
    versions: &[&str],
    numbers: &[u8],
) -> Result<*mut c_void, (HostErrorCode, String)> {
    for number in numbers {
        let symbol = format!("SteamAPI_{name}_v{number:03}");
        if let Some(address) = session.export(&symbol) {
            let accessor: unsafe extern "system" fn() -> *mut c_void =
                unsafe { std::mem::transmute(address) };
            let handle = unsafe { accessor() };
            if !handle.is_null() {
                return Ok(handle);
            }
        }
    }
    if let Some(address) = session.export("SteamInternal_FindOrCreateUserInterface") {
        let find: unsafe extern "system" fn(i32, *const u8) -> *mut c_void =
            unsafe { std::mem::transmute(address) };
        let user = session.steam_user();
        for version in versions {
            for candidate in [version.to_string(), name.to_string()] {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_id_comes_from_the_individual_steam_id() {
        assert_eq!(account_id_from_steam_id(76_561_198_370_719_182), Some(410_453_454));
    }

    #[test]
    fn host_result_round_trips() {
        let snapshot = LiveCloudSnapshot {
            ok: true,
            steam_id: Some(76_561_198_370_719_182),
            account_cloud_enabled: Some(true),
            app_cloud_enabled: Some(false),
            file_count: 3,
            total_bytes: 12,
            latest_unix_secs: Some(1_733_214_827),
            code: None,
            error: None,
        };
        let value = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(
            serde_json::from_value::<LiveCloudSnapshot>(value).unwrap(),
            snapshot
        );
    }
}
