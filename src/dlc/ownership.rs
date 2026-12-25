//! Query the signed-in Steam account from a short-lived Steamworks host.

use crate::contracts::{DlcEntry, GameInstallation};
use crate::steam::{self, host};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::path::Path;
use std::time::Duration;

pub const VERB: &str = "dlc-ownership";
const MAX_DLC: i32 = 512;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Listing {
    pub id: u32,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Snapshot {
    pub listing: Vec<Listing>,
    pub owned: BTreeMap<u32, bool>,
    pub account: u64,
    /// Number of entries the client declared for this app.
    #[serde(default)]
    pub total: usize,
    /// Declared entries whose display name was empty.
    #[serde(default)]
    pub unnamed: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CheckError {
    SteamNotRunning,
    NoAccount,
    AccountChanged,
    Unsupported,
    MissingLibrary,
    AccountDataUnavailable,
    Timeout,
    InvalidData,
}

impl CheckError {
    pub(crate) fn is_offline(self) -> bool {
        matches!(
            self,
            Self::SteamNotRunning | Self::NoAccount | Self::Timeout
        )
    }
}

/// A passive ownership snapshot for display and prefetch.
///
/// It reads only files Steam already wrote (`appmanifest` and
/// `loginusers.vdf`) and never loads the game's Steamworks library. Anything
/// the local files cannot prove stays absent from `owned`, which the caller
/// renders as the unknown state.
pub(crate) fn local_query(game: &GameInstallation) -> Option<Snapshot> {
    let libraries = steam::discover_libraries().unwrap_or_default();
    let manifest = steam::find_game_appmanifest(game, &libraries)
        .and_then(|path| steam::parse_appmanifest(&path).ok());
    let account = current_account64();
    let owner_matches = match (&manifest, account) {
        (Some(manifest), Some(account)) => {
            manifest.last_owner.as_deref().and_then(|id| id.parse::<u64>().ok()) == Some(account)
        }
        _ => false,
    };
    if manifest.is_none() && account.is_none() {
        return None;
    }
    let installed = manifest
        .as_ref()
        .map(steam::AppManifest::installed_dlc_app_ids)
        .unwrap_or_default();
    let disabled = manifest
        .as_ref()
        .map(|manifest| manifest.disabled_dlc.as_slice())
        .unwrap_or_default();
    Some(Snapshot {
        listing: Vec::new(),
        owned: local_owned(&installed, disabled, owner_matches),
        account: account.unwrap_or(0),
        total: 0,
        unnamed: 0,
    })
}

/// Verdicts that can be proven from the local Steam manifest. Anything absent
/// stays unknown: not being installed does not prove the account lacks it.
fn local_owned(
    installed: &[u32],
    disabled: &[String],
    owner_matches: bool,
) -> BTreeMap<u32, bool> {
    let mut owned = BTreeMap::new();
    if owner_matches {
        for id in installed {
            owned.insert(*id, true);
        }
        for id in disabled.iter().filter_map(|id| id.parse::<u32>().ok()) {
            owned.insert(id, true);
        }
    }
    owned
}

/// Read the current account's owned DLC from a short-lived Steamworks host.
///
/// The answer is authoritative for the account it names. It must never be
/// merged into an older account's rows; account changes are rejected both
/// before and after Steam answers.
pub(crate) fn live_query(
    game: &GameInstallation,
    requested: &[u32],
) -> Result<Snapshot, CheckError> {
    let app = crate::steam::app_id_for_game(game).ok_or(CheckError::Unsupported)?;
    if !steam::is_steam_running() {
        return Err(CheckError::SteamNotRunning);
    }
    let library = host::locate_steam_api().map_err(|_| CheckError::MissingLibrary)?;
    let mut ids: Vec<u32> = requested.iter().copied().filter(|id| *id != 0).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.truncate(MAX_DLC as usize);
    let joined = ids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let expected_account = current_account64();
    let output = host::run_host_process(VERB, app, &library, &[&joined]).map_err(|error| {
        if error.kind() == std::io::ErrorKind::TimedOut {
            CheckError::Timeout
        } else {
            CheckError::InvalidData
        }
    })?;
    let value = output.result_json().ok_or(CheckError::InvalidData)?;
    if value.get("code").is_some() && value.get("ok").and_then(serde_json::Value::as_bool) == Some(false) {
        return Err(host_error(&value));
    }
    let snapshot: Snapshot =
        serde_json::from_value(value).map_err(|_| CheckError::InvalidData)?;
    if snapshot.account == 0 {
        return Err(CheckError::NoAccount);
    }
    if expected_account.is_some_and(|account| account != snapshot.account)
        || current_account64().is_some_and(|account| account != snapshot.account)
    {
        return Err(CheckError::AccountChanged);
    }
    Ok(with_requested_verdicts(snapshot, &ids))
}

fn host_error(value: &serde_json::Value) -> CheckError {
    match value
        .get("code")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
    {
        "steamNotRunning" => CheckError::SteamNotRunning,
        "noAccount" => CheckError::NoAccount,
        "missingLibrary" => CheckError::MissingLibrary,
        "unsupported" => CheckError::Unsupported,
        "timeout" => CheckError::Timeout,
        "invalidData" | "badRequest" => CheckError::InvalidData,
        _ => CheckError::AccountDataUnavailable,
    }
}

pub(crate) fn account_matches(snapshot_account: u64, registry_account: Option<u32>) -> bool {
    registry_account.is_none_or(|current| {
        crate::achievements::steamworks::account_id_of(snapshot_account) == current
    })
}

fn with_requested_verdicts(mut snapshot: Snapshot, requested: &[u32]) -> Snapshot {
    let requested_set: BTreeSet<u32> = requested.iter().copied().collect();
    snapshot.owned = requested
        .iter()
        .filter_map(|id| snapshot.owned.get(id).map(|owned| (*id, *owned)))
        .collect();
    let known_count = snapshot.owned.len();
    let listing_count = snapshot
        .listing
        .iter()
        .filter(|item| requested_set.contains(&item.id))
        .count();
    snapshot.listing.retain(|item| requested_set.contains(&item.id));
    snapshot.unnamed = snapshot
        .unnamed
        .min(known_count.saturating_sub(listing_count));
    snapshot.total = snapshot.total.min(requested_set.len());
    snapshot.total = snapshot.total.max(listing_count + snapshot.unnamed);
    snapshot
}

/// Combine live-confirmed answers with passive evidence for the requested
/// rows. A live verdict replaces the passive verdict for that app; the
/// passive snapshot fills any ids the live host did not report.
pub(crate) fn merge_owned(
    entries: &mut [DlcEntry],
    local: Option<&Snapshot>,
    confirmed: Option<(u64, &Snapshot)>,
) {
    for entry in entries {
        let Some(id) = entry_app_id(entry) else {
            entry.owned = None;
            continue;
        };
        entry.owned = confirmed
            .and_then(|(_, snapshot)| snapshot.owned.get(&id).copied())
            .or_else(|| local.and_then(|snapshot| snapshot.owned.get(&id).copied()));
    }
}

/// The account Steam last used, from `loginusers.vdf`. This is a passive file
/// read and does not start or attach to Steam.
fn current_account64() -> Option<u64> {
    let root = steam::find_steam_root()?;
    let text = std::fs::read_to_string(root.join("config").join("loginusers.vdf")).ok()?;
    most_recent_account64(&text)
}

/// Pick the auto-login account, or the newest timestamp when none is flagged.
/// Real files use SteamID64 block keys and may omit `AccountID` entirely.
fn most_recent_account64(text: &str) -> Option<u64> {
    let mut current: Option<u64> = None;
    let mut auto_login = false;
    let mut timestamp = 0u64;
    let mut best: Option<(bool, u64, u64)> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == "}" {
            if let Some(id) = current.take() {
                let candidate = (auto_login, timestamp, id);
                let replace = match best {
                    None => true,
                    Some((best_auto, best_time, _)) => {
                        (candidate.0 && !best_auto)
                            || (candidate.0 == best_auto && candidate.1 >= best_time)
                    }
                };
                if replace {
                    best = Some(candidate);
                }
            }
            auto_login = false;
            timestamp = 0;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('"') {
            if let Some((key, value)) = rest.split_once('"') {
                let value = value.trim().trim_start_matches('"').trim_end_matches('"');
                if !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_digit()) {
                    current = key.parse().ok();
                } else if key.eq_ignore_ascii_case("AutoLogin")
                    || key.eq_ignore_ascii_case("MostRecent")
                {
                    auto_login = value == "1";
                } else if key.eq_ignore_ascii_case("timestamp") {
                    timestamp = value.parse().unwrap_or(0);
                }
            }
        }
    }
    best.map(|(_, _, id)| id)
}

pub(crate) fn entry_app_id(entry: &DlcEntry) -> Option<u32> {
    entry.steam_id.as_deref()?.trim().parse().ok()
}

pub fn run_host(args: &[String]) -> (String, bool) {
    start_watchdog();
    let result = (|| {
        let app = args.get(1)?.parse().ok()?;
        let library = Path::new(args.get(2)?.as_str());
        let ids = args.get(3)?.split(',').filter_map(|part| part.parse().ok())
            .take(MAX_DLC as usize).collect();
        let snapshot = read(library, app, ids)?;
        serde_json::to_string(&snapshot).ok()
    })();
    match result {
        Some(json) => (format!("{}{json}", host::RESULT_PREFIX), true),
        None => (host::format_result_line(&host::HostAchievementsResult::failure(
            host::HostErrorCode::AccountDataUnavailable, "Steam DLC ownership unavailable",
        )), false),
    }
}

fn start_watchdog() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(45));
        std::process::exit(host::EXIT_FAILURE);
    });
}

const USER_VERSIONS: &[&str] = &[
    "SteamUser023",
    "SteamUser022",
    "SteamUser021",
    "SteamUser020",
    "STEAMUSER_INTERFACE_VERSION023",
    "STEAMUSER_INTERFACE_VERSION022",
    "STEAMUSER_INTERFACE_VERSION021",
    "STEAMUSER_INTERFACE_VERSION020",
];
const USER_ACCESSORS: &[&str] = &[
    "SteamAPI_SteamUser_v023",
    "SteamAPI_SteamUser_v022",
    "SteamAPI_SteamUser_v021",
    "SteamAPI_SteamUser_v020",
];
/// 008 must come before 009: stock libraries and DLC loaders both answer 008,
/// while 009 is the stock pass-through. The caller validates each candidate.
const APPS_VERSIONS: &[&str] = &["STEAMAPPS_INTERFACE_VERSION008", "STEAMAPPS_INTERFACE_VERSION009"];
const APPS_ACCESSORS: &[&str] = &[
    "SteamAPI_SteamApps_v009",
    "SteamAPI_SteamApps_v008",
    "SteamAPI_SteamApps_v007",
    "SteamAPI_SteamApps_v006",
];

fn find_interface(
    session: &host::SteamSession,
    versions: &[&str],
    accessors: &[&str],
) -> Option<*mut c_void> {
    // Negotiate with the running Steam client first. Game libraries often ship
    // an accessor for a version the client no longer serves.
    if let Some(address) = session.export("SteamInternal_FindOrCreateUserInterface") {
        let find: unsafe extern "system" fn(i32, *const u8) -> *mut c_void =
            unsafe { std::mem::transmute(address) };
        let handle_user = session.steam_user();
        for version in versions {
            let mut text = version.as_bytes().to_vec();
            text.push(0);
            let interface = unsafe { find(handle_user, text.as_ptr()) };
            if !interface.is_null() {
                return Some(interface);
            }
        }
    }
    for accessor in accessors {
        let Some(address) = session.export(accessor) else { continue; };
        let get: unsafe extern "system" fn() -> *mut c_void =
            unsafe { std::mem::transmute(address) };
        let interface = unsafe { get() };
        if !interface.is_null() {
            return Some(interface);
        }
    }
    None
}

/// Pick an `ISteamApps` candidate that returns a plausible DLC listing.
///
/// An unsupported version can still produce a non-null pointer whose count is
/// zero or garbage. Requiring `1..=200` skips that object and continues to the
/// next version. If no candidate has a plausible listing, the first non-null
/// object is returned so the caller can surface a genuine empty table or
/// reject an oversized loader table through the catalogue trust gate.
fn find_apps_interface(
    session: &host::SteamSession,
    count: unsafe extern "system" fn(*mut c_void) -> i32,
) -> Option<*mut c_void> {
    let plausible = |candidate: *mut c_void| -> bool {
        if candidate.is_null() {
            return false;
        }
        let declared = unsafe { count(candidate) };
        declared > 0 && declared <= 200
    };
    let mut first = None;
    let handle_user = session.steam_user();
    if let Some(address) = session.export("SteamInternal_FindOrCreateUserInterface") {
        let find: unsafe extern "system" fn(i32, *const u8) -> *mut c_void =
            unsafe { std::mem::transmute(address) };
        for version in APPS_VERSIONS {
            let mut text = version.as_bytes().to_vec();
            text.push(0);
            let interface = unsafe { find(handle_user, text.as_ptr()) };
            if interface.is_null() {
                continue;
            }
            if plausible(interface) {
                return Some(interface);
            }
            first.get_or_insert(interface);
        }
    }
    for accessor in APPS_ACCESSORS {
        let Some(address) = session.export(accessor) else { continue; };
        let get: unsafe extern "system" fn() -> *mut c_void =
            unsafe { std::mem::transmute(address) };
        let interface = unsafe { get() };
        if interface.is_null() {
            continue;
        }
        if plausible(interface) {
            return Some(interface);
        }
        first.get_or_insert(interface);
    }
    first
}

fn read(library: &Path, app: u32, mut ids: BTreeSet<u32>) -> Option<Snapshot> {
    let session = host::SteamSession::load(library, app).ok()?;
    // Windows C++ `bool` is one byte in both return and out-parameter
    // positions. Passing `u8` avoids relying on Rust's `bool` FFI layout.
    type UserStatus = unsafe extern "system" fn(*mut c_void) -> u8;
    type AccountId = unsafe extern "system" fn(*mut c_void) -> u64;
    type Entitlement = unsafe extern "system" fn(*mut c_void, u32) -> u8;
    type Count = unsafe extern "system" fn(*mut c_void) -> i32;
    type Data = unsafe extern "system" fn(*mut c_void, i32, *mut u32, *mut u8, *mut u8, i32) -> u8;

    let user = find_interface(&session, USER_VERSIONS, USER_ACCESSORS)?;
    let count_export = session.export("SteamAPI_ISteamApps_GetDLCCount")?;
    let data_export = session.export("SteamAPI_ISteamApps_BGetDLCDataByIndex")?;
    let count: Count = unsafe { std::mem::transmute(count_export) };
    let apps = find_apps_interface(&session, count)?;
    // These symbols are Steamworks' flat C ABI. Both interfaces are borrowed
    // from this session and remain valid until it shuts down.
    unsafe {
        let logged_on: UserStatus = std::mem::transmute(session.export("SteamAPI_ISteamUser_BLoggedOn")?);
        let get_account: AccountId = std::mem::transmute(session.export("SteamAPI_ISteamUser_GetSteamID")?);
        let subscribed: Entitlement = std::mem::transmute(
            session.export("SteamAPI_ISteamApps_BIsSubscribedApp")?,
        );
        if logged_on(user) == 0 {
            return None;
        }
        let account = get_account(user);
        if account == 0 {
            return None;
        }
        let mut listing = Vec::new();
        let declared_raw = count(apps);
        if declared_raw < 0 {
            return None;
        }
        let total = declared_raw as usize;
        let mut unnamed = 0usize;
        let data: Data = std::mem::transmute(data_export);
        for index in 0..declared_raw.min(MAX_DLC) {
            let (mut id, mut available, mut name) = (0u32, 0u8, [0u8; 256]);
            if data(apps, index, &mut id, &mut available, name.as_mut_ptr(), name.len() as i32) != 0
                && id != 0
            {
                let end = name.iter().position(|byte| *byte == 0).unwrap_or(name.len());
                let name = String::from_utf8_lossy(&name[..end]).trim().to_owned();
                ids.insert(id);
                if name.is_empty() {
                    unnamed += 1;
                } else {
                    listing.push(Listing { id, name });
                }
            }
        }
        let owned = ids.into_iter().map(|id| {
            (id, subscribed(apps, id) != 0)
        }).collect();
        Some(Snapshot { listing, owned, account, total, unnamed })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(steam_id: Option<&str>) -> DlcEntry {
        DlcEntry {
            id: "ck3_dlc".to_string(),
            name: "DLC".to_string(),
            description: String::new(),
            path: std::path::PathBuf::new(),
            relative_path: "ck3_dlc/ck3_dlc.dlc".to_string(),
            thumbnail_path: None,
            steam_id: steam_id.map(str::to_string),
            pops_id: "ck3_dlc".to_string(),
            owned: None,
            content_state: String::new(),
            enabled: true,
            manageable: true,
            third_party: false,
        }
    }

    #[test]
    fn app_ids_come_only_from_numeric_steam_ids() {
        assert_eq!(entry_app_id(&entry(Some("1158311"))), Some(1158311));
        assert_eq!(entry_app_id(&entry(Some(" 1158311 "))), Some(1158311));
        assert_eq!(entry_app_id(&entry(Some("steam:1158311"))), None);
        assert_eq!(entry_app_id(&entry(None)), None);
    }

    #[test]
    fn host_result_json_round_trips_into_a_snapshot() {
        let snapshot = Snapshot {
            listing: vec![Listing { id: 949231, name: "Beach Properties".to_string() }],
            owned: BTreeMap::from([(949231u32, true), (949232u32, false)]),
            account: 76561198000000000,
            total: 1,
            unnamed: 0,
        };
        let line = format!(
            "{}{}",
            host::RESULT_PREFIX,
            serde_json::to_string(&snapshot).expect("serialize")
        );
        let payload = line.strip_prefix(host::RESULT_PREFIX).expect("prefix");
        let decoded: Snapshot = serde_json::from_str(payload).expect("decode");
        assert_eq!(decoded.listing[0].id, 949231);
        assert_eq!(decoded.owned.get(&949232), Some(&false));
        assert_eq!(decoded.account, 76561198000000000);
    }

    #[test]
    fn most_recent_account_prefers_auto_login_then_the_newest_timestamp() {
        let text = r#"
            "users"
            {
                "76561197960265729"
                {
                    "AccountName" "old"
                    "AutoLogin" "0"
                    "timestamp" "5"
                }
                "76561197960265730"
                {
                    "AccountName" "current"
                    "AutoLogin" "1"
                    "timestamp" "3"
                }
                "76561197960265731"
                {
                    "AccountName" "newer"
                    "AutoLogin" "0"
                    "timestamp" "9"
                }
            }
        "#;
        assert_eq!(most_recent_account64(text), Some(76_561_197_960_265_730));
        let no_auto = text.replace("\"AutoLogin\" \"1\"", "\"AutoLogin\" \"0\"");
        assert_eq!(most_recent_account64(&no_auto), Some(76_561_197_960_265_731));
        assert_eq!(most_recent_account64(""), None);
    }

    #[test]
    fn local_manifest_verdicts_never_invent_unowned_rows() {
        let installed = [10u32, 11];
        let disabled = ["12".to_string(), "not-a-number".to_string()];
        let owned = local_owned(&installed, &disabled, true);
        assert_eq!(owned.get(&10), Some(&true));
        assert_eq!(owned.get(&11), Some(&true));
        assert_eq!(owned.get(&12), Some(&true));
        assert_eq!(owned.get(&13), None, "an absent app stays unknown");
        assert_eq!(owned.len(), 3);

        let without_owner = local_owned(&installed, &disabled, false);
        assert!(without_owner.is_empty(), "another account's install is not ownership");
        assert_eq!(without_owner.get(&12), None, "disabledDLC needs the matching owner");
    }

    #[test]
    fn confirmed_live_answer_replaces_local_evidence_per_app() {
        let mut entries = vec![entry(Some("10")), entry(Some("11")), entry(None)];
        entries[0].owned = Some(true);
        entries[1].owned = Some(true);
        let local = Snapshot {
            listing: Vec::new(),
            owned: BTreeMap::from([(10, true), (11, true)]),
            account: 10,
            total: 0,
            unnamed: 0,
        };
        let live = Snapshot {
            listing: Vec::new(),
            owned: BTreeMap::from([(10, false)]),
            account: 10,
            total: 0,
            unnamed: 0,
        };
        merge_owned(&mut entries, Some(&local), Some((10, &live)));
        assert_eq!(entries[0].owned, Some(false), "live denial replaces local proof");
        assert_eq!(entries[1].owned, Some(true), "local proof remains when live has no verdict");
        assert_eq!(entries[2].owned, None, "no Steam id remains unknown");
    }

    #[test]
    fn account_change_and_offline_errors_are_distinct() {
        assert!(CheckError::SteamNotRunning.is_offline());
        assert!(CheckError::NoAccount.is_offline());
        assert!(CheckError::Timeout.is_offline());
        assert!(!CheckError::AccountChanged.is_offline());
        assert!(!CheckError::InvalidData.is_offline());
    }

    #[test]
    fn live_request_keeps_only_requested_verdicts() {
        let snapshot = Snapshot {
            listing: vec![Listing { id: 10, name: "ten".into() }, Listing { id: 11, name: "eleven".into() }],
            owned: BTreeMap::from([(10, true), (11, false), (12, true)]),
            account: 10,
            total: 3,
            unnamed: 1,
        };
        let filtered = with_requested_verdicts(snapshot, &[10, 11, 12]);
        assert_eq!(filtered.owned, BTreeMap::from([(10, true), (11, false), (12, true)]));
        assert_eq!(filtered.listing.len(), 2);
        let narrowed = with_requested_verdicts(filtered, &[10]);
        assert_eq!(narrowed.owned, BTreeMap::from([(10, true)]));
    }

    #[test]
    fn host_failure_codes_map_to_ownership_states() {
        assert_eq!(
            host_error(&json!({"ok": false, "code": "steamNotRunning"})),
            CheckError::SteamNotRunning
        );
        assert_eq!(
            host_error(&json!({"ok": false, "code": "noAccount"})),
            CheckError::NoAccount
        );
        assert_eq!(
            host_error(&json!({"ok": false, "code": "accountDataUnavailable"})),
            CheckError::AccountDataUnavailable
        );
    }

}
