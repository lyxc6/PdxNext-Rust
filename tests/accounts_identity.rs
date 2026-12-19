//! Identity, connection state and session isolation of the account surface.
//!
//! The tests only use the public account API. The Steam probes are read-only,
//! so a test may point `PDXNEXT_STEAM_ROOT` at a fixture install to read a
//! deterministic account hint without touching the real Steam installation.

use pdxnext_rust::accounts;
use pdxnext_rust::store::{migrate, Store};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// The Steam root is read from the environment, so the tests that change it
/// must not run at the same time.
static ENV_LOCK: Mutex<()> = Mutex::new(());

/// Keeps every test directory unique, even when a leftover directory from an
/// earlier run cannot be removed because a database thread still holds it.
static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

/// Installs a Steam root for the lifetime of the guard.
struct SteamRoot {
    previous: Option<OsString>,
}

impl SteamRoot {
    fn install(path: &Path) -> Self {
        let previous = std::env::var_os("PDXNEXT_STEAM_ROOT");
        std::env::set_var("PDXNEXT_STEAM_ROOT", path);
        Self { previous }
    }
}

impl Drop for SteamRoot {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => std::env::set_var("PDXNEXT_STEAM_ROOT", value),
            None => std::env::remove_var("PDXNEXT_STEAM_ROOT"),
        }
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let unique = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "pdxnext-{name}-{}-{stamp}-{unique}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn local_session_marker_is_isolated_and_idempotent() {
    let root = temp_dir("accounts-session");
    let marker = accounts::session_path(&root);
    let settings = root.join("settings.json");
    fs::write(&settings, b"{\"compact_lists\":true}").unwrap();

    let status = accounts::status(&root);
    assert_eq!(status.local_session, accounts::LocalSession::Absent);
    assert!(!status.local_session_present());
    assert_eq!(status.session_path, marker);
    assert!(!marker.exists(), "reading the state must not create a session");

    assert!(!accounts::clear_local_session(&root).unwrap());
    fs::write(&marker, b"{\"opaque\":true}").unwrap();

    let status = accounts::status(&root);
    assert_eq!(status.local_session, accounts::LocalSession::Present);
    assert!(status.local_session_present());

    assert!(accounts::clear_local_session(&root).unwrap());
    assert_eq!(
        accounts::status(&root).local_session,
        accounts::LocalSession::Absent
    );
    assert!(!accounts::clear_local_session(&root).unwrap());
    assert_eq!(
        fs::read(&settings).unwrap(),
        b"{\"compact_lists\":true}",
        "clearing the session must not touch neighbouring data"
    );

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn account_hint_uses_the_configured_steam_root_and_hides_the_login_name() {
    let _guard = ENV_LOCK.lock().unwrap();
    let root = temp_dir("accounts-steam-root");
    let config = root.join("config");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("loginusers.vdf"),
        "\"users\"\n{\n\"111\"\n{\n\"AccountName\" \"private_login\"\n\"PersonaName\" \"Older\"\n\"MostRecent\" \"0\"\n}\n\"222\"\n{\n\"AccountName\" \"private_login_two\"\n\"PersonaName\" \"Configured Root User\"\n\"MostRecent\" \"1\"\n}\n}\n",
    )
    .unwrap();
    let _steam_root = SteamRoot::install(&root);

    let status = accounts::status(&root);
    let hint = status
        .steam_account_hint
        .expect("the account hint must be read from the configured Steam root");
    assert_eq!(hint, "Configured Root User");
    assert!(
        !hint.contains("private_login"),
        "the Steam login name must never be exposed"
    );
    if let Some(persona) = &status.persona {
        assert!(!persona.contains("private_login"));
    }

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn account_state_is_always_readable() {
    let root = temp_dir("accounts-state");
    let status = accounts::status(&root);
    // Whatever the machine looks like, the state must be one of the known
    // variants and the persona must never be empty.
    let known = matches!(
        status.steam,
        accounts::SteamStatus::NotRunning
            | accounts::SteamStatus::SignedOut
            | accounts::SteamStatus::Online
            | accounts::SteamStatus::Offline
            | accounts::SteamStatus::Connecting
            | accounts::SteamStatus::ConnectionUnknown
            | accounts::SteamStatus::Unknown
    );
    assert!(known, "the Steam state must always be one of the known variants");
    if let Some(persona) = &status.persona {
        assert!(!persona.trim().is_empty());
    }
    assert_eq!(status.local_session, accounts::LocalSession::Absent);

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn unreadable_session_marker_is_reported_and_never_deleted() {
    let root = temp_dir("accounts-session-error");
    let marker = accounts::session_path(&root);
    let settings = root.join("settings.json");
    fs::write(&settings, b"{\"language\":\"zh-CN\"}").unwrap();
    // A directory in the marker's place cannot be read as a session and must
    // not be removed by the clear action.
    fs::create_dir(&marker).unwrap();

    let status = accounts::status(&root);
    assert_eq!(status.local_session, accounts::LocalSession::Unknown);
    assert!(!status.local_session_present());

    let error = accounts::clear_local_session(&root).unwrap_err();
    assert_eq!(error.kind, pdxnext_rust::contracts::ErrorKind::Path);
    assert!(marker.is_dir(), "a failed clear must leave the marker alone");
    assert_eq!(
        accounts::status(&root).local_session,
        accounts::LocalSession::Unknown
    );
    assert_eq!(fs::read(&settings).unwrap(), b"{\"language\":\"zh-CN\"}");

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn session_moves_to_the_store_after_the_one_time_import() {
    let root = temp_dir("accounts-store-session");
    let marker = accounts::session_path(&root);
    fs::write(&marker, b"{\"opaque\":true}").unwrap();
    let store = Store::open(&root).unwrap();

    // Before the import the legacy file stays the read-only source.
    assert_eq!(
        accounts::local_session_from_store(&store, &root),
        accounts::LocalSession::Present
    );

    let report = migrate::migrate_legacy_json(&store, &root).unwrap();
    assert!(report.all_done(), "the session import must complete: {report:?}");
    assert_eq!(
        accounts::local_session_from_store(&store, &root),
        accounts::LocalSession::Present
    );

    // Clearing the store entry must not be resurrected from the JSON backup.
    assert!(accounts::clear_local_session_with_store(&store, &root).unwrap());
    assert_eq!(
        accounts::local_session_from_store(&store, &root),
        accounts::LocalSession::Absent
    );
    assert!(!accounts::clear_local_session_with_store(&store, &root).unwrap());
    assert!(marker.exists(), "the JSON file stays as a backup");

    drop(store);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn clearing_before_the_import_removes_the_legacy_marker() {
    let root = temp_dir("accounts-store-clear");
    let marker = accounts::session_path(&root);
    fs::write(&marker, b"opaque").unwrap();
    let store = Store::open(&root).unwrap();

    assert!(accounts::clear_local_session_with_store(&store, &root).unwrap());
    assert!(!marker.exists(), "the future import must find nothing");
    assert!(!accounts::clear_local_session_with_store(&store, &root).unwrap());

    drop(store);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn clearing_reaches_a_store_session_without_an_import_record() {
    let root = temp_dir("accounts-store-direct");
    let marker = accounts::session_path(&root);
    fs::write(&marker, b"opaque").unwrap();
    let store = Store::open(&root).unwrap();
    // A session can reach the store before the one-time import is recorded,
    // for example when a future login writes it directly.
    store
        .repos()
        .documents
        .put(accounts::SESSION_DOCUMENT, "{\"present\":true}")
        .unwrap();

    assert_eq!(
        accounts::local_session_from_store(&store, &root),
        accounts::LocalSession::Present
    );
    assert!(accounts::clear_local_session_with_store(&store, &root).unwrap());
    assert_eq!(
        accounts::local_session_from_store(&store, &root),
        accounts::LocalSession::Absent
    );
    assert!(
        !marker.exists(),
        "the pending import must not bring the marker back"
    );
    assert!(!accounts::clear_local_session_with_store(&store, &root).unwrap());

    drop(store);
    let _ = fs::remove_dir_all(&root);
}
