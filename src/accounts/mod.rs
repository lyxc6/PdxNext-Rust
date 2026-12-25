//! Steam identity, the live connection state of the Steam client and the
//! session marker PdxNext keeps for itself.
//!
//! Paradox account login is not part of this build: game ownership, workshop
//! access and entitlements are owned by Steam. Everything on the account page
//! is read from Steam's own local files and the Windows registry, and nothing
//! here contains a credential. Steam's login name (`AccountName`) is parsed
//! but never handed out, only the public persona is.

mod steam_client;

use crate::contracts::{AppError, AppResult};
use crate::store::{migrate, Store};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// State of the Steam client and of its connection to Steam.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum SteamStatus {
    /// The Steam client is not running.
    NotRunning,
    /// The client runs, but no account is signed in.
    SignedOut,
    /// Signed in and connected to Steam.
    Online,
    /// Signed in, but the connection to Steam is down.
    Offline,
    /// The client is between states: connecting, logging on or logging off.
    Connecting,
    /// The client runs, but its connection state could not be read.
    ConnectionUnknown,
    /// The state of the client itself could not be read.
    Unknown,
}

/// Whether PdxNext keeps a session marker of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalSession {
    /// The marker exists.
    Present,
    /// The marker does not exist.
    Absent,
    /// The marker could not be read.
    Unknown,
}

/// Everything the account page shows, read once from the local system.
#[derive(Clone, Debug)]
pub struct AccountStatus {
    /// Live state of the Steam client and of its connection.
    pub steam: SteamStatus,
    /// Public persona of the signed in Steam account.
    pub persona: Option<String>,
    /// Best effort account hint from Steam's local login cache.
    ///
    /// This is compatibility metadata for callers of the local account API and
    /// is never used as the signed-in identity on the account page.
    pub steam_account_hint: Option<String>,
    /// Whether PdxNext keeps a session marker of its own.
    pub local_session: LocalSession,
    /// Whether a Steam client process was confirmed running.
    pub steam_running: bool,
    /// Where PdxNext would keep its own session marker.
    pub session_path: PathBuf,
}

impl AccountStatus {
    /// Whether PdxNext currently keeps a session marker.
    pub fn local_session_present(&self) -> bool {
        self.local_session == LocalSession::Present
    }
}

/// Path of PdxNext's own session marker inside the application data root.
pub fn session_path(data_root: &Path) -> PathBuf {
    data_root.join("account-session.json")
}

/// Key of the presence document the unified store keeps for this app's session.
pub const SESSION_DOCUMENT: &str = "account-session";

/// Reads the current account state. Never fails: unreadable parts become
/// [`SteamStatus::Unknown`] or [`LocalSession::Unknown`] instead of an error.
pub fn status(data_root: &Path) -> AccountStatus {
    let client = steam_client::client();
    let root = crate::steam::find_steam_root();
    let users = root
        .as_deref()
        .map(steam_client::login_users)
        .unwrap_or_default();

    let active = client.account.filter(|account| *account != 0);
    let persona = client
        .running
        .then(|| active.and_then(|account| steam_client::persona_for(&users, account)))
        .flatten();

    AccountStatus {
        steam: steam_state(&client, root.as_deref()),
        persona: persona.clone(),
        steam_account_hint: persona.or_else(|| steam_client::most_recent_persona(&users)),
        local_session: local_session(data_root),
        steam_running: client.running,
        session_path: session_path(data_root),
    }
}

/// The account id of a confirmed running Steam client, when signed in.
///
/// Account-scoped cache readers must not infer an account from a "most
/// recent" login entry or another user's userdata directory.
pub fn active_steam_account_id() -> Option<u32> {
    let client = steam_client::client();
    client
        .running
        .then_some(client.account)
        .flatten()
        .filter(|account| *account != 0)
}

/// Decides what the page shows about the Steam client.
fn steam_state(client: &steam_client::Client, root: Option<&Path>) -> SteamStatus {
    if !client.registry_ok {
        // No Steam installation at all: the client is simply not there.
        return if root.is_none() {
            SteamStatus::NotRunning
        } else {
            SteamStatus::Unknown
        };
    }
    if client.process_unreadable {
        // The registry pid exists but the process cannot be inspected.
        return SteamStatus::Unknown;
    }
    if !client.running {
        return SteamStatus::NotRunning;
    }
    match client.account {
        Some(0) => SteamStatus::SignedOut,
        Some(account) => match (root, client.started_at.as_deref()) {
            (Some(root), Some(started)) => {
                let state = steam_client::connection_status(root, started, account);
                state.unwrap_or(SteamStatus::ConnectionUnknown)
            }
            _ => SteamStatus::ConnectionUnknown,
        },
        None => SteamStatus::Unknown,
    }
}

/// Whether PdxNext keeps a session marker in the given data root.
///
/// This is the legacy JSON view used by the one-time import and as a
/// read-only fallback. The account page reads the unified store through
/// [`local_session_from_store`].
pub fn local_session(data_root: &Path) -> LocalSession {
    match fs::symlink_metadata(session_path(data_root)) {
        Ok(metadata) if metadata.is_file() || metadata.is_symlink() => LocalSession::Present,
        Err(error) if error.kind() == ErrorKind::NotFound => LocalSession::Absent,
        _ => LocalSession::Unknown,
    }
}

/// Clears the application marker without opening it or touching Steam.
///
/// Returns whether a marker was removed. Steam's own state is never changed.
/// This clears the legacy JSON file; the account page uses
/// [`clear_local_session_with_store`].
pub fn clear_local_session(data_root: &Path) -> AppResult<bool> {
    let path = session_path(data_root);
    match fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(AppError::path(&path, error)),
    }
}

/// Whether the unified store holds a session marker.
///
/// Until the one-time import of `account-session.json` succeeds, the legacy
/// file stays the read-only source so a failed migration can never hide a
/// session. Once the import is recorded as done, the store is the only source
/// and the JSON file is just a backup.
pub fn local_session_from_store(store: &Store, data_root: &Path) -> LocalSession {
    match migrate::account_session_present(store) {
        Ok(true) => LocalSession::Present,
        Ok(false) if session_migrated(store) => LocalSession::Absent,
        Ok(false) => local_session(data_root),
        // The store opened but the read failed: do not claim there is no
        // session when the database may still hold one.
        Err(_) => LocalSession::Unknown,
    }
}

/// Account status with the local session read from the unified store.
pub fn status_with_store(store: &Store, data_root: &Path) -> AccountStatus {
    let mut status = status(data_root);
    status.local_session = local_session_from_store(store, data_root);
    status
}

/// Clears the session marker in the unified store.
///
/// The store entry is cleared first, because it may already hold a session
/// even when the one-time import has no bookkeeping yet. Before the import
/// succeeds the legacy JSON marker is cleared as well, so a later import
/// cannot resurrect a session that was just removed. Returns whether
/// something was removed.
pub fn clear_local_session_with_store(store: &Store, data_root: &Path) -> AppResult<bool> {
    let migrated = session_migrated(store);
    let present = migrate::account_session_present(store)?;
    if present {
        store.repos().documents.delete(SESSION_DOCUMENT)?;
    }
    if migrated {
        return Ok(present);
    }
    // The JSON marker is still a live source until the import is recorded,
    // so it must not survive a clear. A failure here is reported and the next
    // attempt converges: the store entry is already gone.
    let legacy = clear_local_session(data_root)?;
    Ok(present || legacy)
}

/// Whether the one-time import of the session domain completed.
fn session_migrated(store: &Store) -> bool {
    migrate::migration_records(store)
        .map(|records| {
            records
                .iter()
                .any(|record| record.domain == SESSION_DOCUMENT && record.status == "done")
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_is_idempotent_and_leaves_sibling_settings_and_steam_data_intact() {
        let root = std::env::temp_dir().join(format!("pdxnext-accounts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let steam = root.join("loginusers.vdf");
        let settings = root.join("settings.json");
        fs::write(&steam, b"fixture steam data").unwrap();
        fs::write(&settings, b"fixture settings data").unwrap();
        fs::write(session_path(&root), b"opaque fixture session").unwrap();

        assert_eq!(local_session(&root), LocalSession::Present);
        assert_eq!(clear_local_session(&root), Ok(true));
        assert_eq!(local_session(&root), LocalSession::Absent);
        assert_eq!(clear_local_session(&root), Ok(false));
        assert_eq!(fs::read(&steam).unwrap(), b"fixture steam data");
        assert_eq!(fs::read(&settings).unwrap(), b"fixture settings data");
        fs::create_dir(session_path(&root)).unwrap();
        assert_eq!(local_session(&root), LocalSession::Unknown);
        assert!(clear_local_session(&root).is_err());
        fs::remove_dir(session_path(&root)).unwrap();
        fs::remove_file(steam).unwrap();
        fs::remove_file(settings).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn maps_client_state_to_one_steam_status() {
        fn client(
            registry_ok: bool,
            running: bool,
            process_unreadable: bool,
            account: Option<u32>,
        ) -> steam_client::Client {
            steam_client::Client {
                registry_ok,
                running,
                process_unreadable,
                account,
                started_at: None,
            }
        }

        let root = Path::new("C:/Steam");
        assert_eq!(
            steam_state(&client(false, false, false, None), None),
            SteamStatus::NotRunning,
            "no registry key and no Steam root is the normal 'not installed' state"
        );
        assert_eq!(
            steam_state(&client(false, false, false, None), Some(root)),
            SteamStatus::Unknown,
            "a Steam root with an unreadable registry key is unknown, not stopped"
        );
        assert_eq!(
            steam_state(&client(true, false, true, Some(7)), Some(root)),
            SteamStatus::Unknown,
            "a pid that cannot be inspected must not read as stopped"
        );
        assert_eq!(
            steam_state(&client(true, false, false, Some(7)), Some(root)),
            SteamStatus::NotRunning
        );
        assert_eq!(
            steam_state(&client(true, true, false, Some(0)), Some(root)),
            SteamStatus::SignedOut
        );
        assert_eq!(
            steam_state(&client(true, true, false, None), Some(root)),
            SteamStatus::Unknown
        );
        assert_eq!(
            steam_state(&client(true, true, false, Some(7)), None),
            SteamStatus::ConnectionUnknown
        );
        assert_eq!(
            steam_state(&client(true, true, false, Some(7)), Some(root)),
            SteamStatus::ConnectionUnknown,
            "without a readable start time the connection state stays unknown"
        );
    }
}
