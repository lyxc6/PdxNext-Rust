//! Launch file sessions: backup, verified apply and guarded restore.
//!
//! Applying a playset rewrites the file the game actually loads. This module
//! makes that rewrite reversible:
//! - the previous bytes are archived under `<data root>/launch-backups`,
//! - the new content is written atomically against the revision just read and
//!   read back before the launch is allowed to proceed,
//! - the session is recorded in the shared SQLite store (document key
//!   `launch/session/<game>`),
//! - on completion the file is restored only when the process has exited and
//!   the file still holds exactly what we wrote (no external rewrite by the
//!   official launcher or the user).
//!
//! The official `launcher-v2.sqlite` is never written here; this only touches
//! the game's own load file (`content_load.json` / `dlc_load.json` /
//! `playset_config.json` / `playsets.json`).

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::contracts::{AppError, AppResult, ErrorKind, GameInstallation};
use crate::games::{fs_util, loadfile};
use crate::store::repo::documents::DocumentRepo;

/// Prefix of the document keys that hold launch sessions.
pub const SESSION_KEY_PREFIX: &str = "launch/session/";

/// How long an applied load file should stay in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplyMode {
    /// Restore the previous file once the game process exits.
    Manual,
    /// Keep our content after the process exits (the playset stays applied).
    Persistent,
}

/// Where one session stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// Content written and verified, process not started yet.
    Prepared,
    /// Launch recorded with a pid.
    Running,
    /// Previous content restored.
    Restored,
    /// The file changed underneath us; nothing was overwritten.
    Conflict,
    /// Applying or restoring failed.
    Failed,
}

/// One applied load file, persisted so a crash or restart can still restore.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LaunchSession {
    pub game_id: String,
    pub load_file: PathBuf,
    /// Archived copy of the previous file, `None` when it did not exist.
    pub backup: Option<PathBuf>,
    /// Revision before we applied (see [`fs_util::revision_of_bytes`]).
    pub revision_before: String,
    /// Revision we wrote and verified.
    pub revision_after: String,
    pub pid: Option<u32>,
    pub mode: ApplyMode,
    pub state: SessionState,
    pub started_at: String,
    pub note: Option<String>,
}

impl LaunchSession {
    /// Document key in the shared store.
    pub fn key(&self) -> String {
        format!("{SESSION_KEY_PREFIX}{}", self.game_id)
    }
}

/// Result of trying to finish a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionOutcome {
    /// No session was recorded for this game.
    Nothing,
    /// The recorded process is still running; nothing touched.
    StillRunning,
    /// Previous content restored.
    Restored,
    /// Persistent mode: our content stays, the record is cleared.
    Kept,
    /// The file no longer matches what we wrote; left untouched.
    Conflict { current: String },
}

/// A backup taken before applying, not yet recorded as a session.
///
/// Dropping it alone leaves the archive on disk; call [`discard`] when the
/// apply did not happen.
#[derive(Clone, Debug)]
pub struct PendingSession {
    game_id: String,
    load_file: PathBuf,
    backup: Option<PathBuf>,
    revision_before: String,
    mode: ApplyMode,
    started_at: String,
}

/// Archive the current load file before an apply.
///
/// Follow with [`confirm`] once the new content is on disk, or [`discard`]
/// when the apply failed and the file is unchanged.
pub fn prepare(
    game: &GameInstallation,
    data_root: &Path,
    mode: ApplyMode,
) -> AppResult<PendingSession> {
    let path = if crate::mods::cities1::is_cities1(game) {
        crate::mods::cities1::state_path(game)
    } else {
        loadfile::load_file_path(game)
    };
    prepare_at(path, &game.id, data_root, mode)
}

/// [`prepare`] for an explicit load file.
pub fn prepare_at(
    load_file: PathBuf,
    game_id: &str,
    data_root: &Path,
    mode: ApplyMode,
) -> AppResult<PendingSession> {
    let (before_bytes, revision_before) = fs_util::read_bytes_optional(&load_file)?;
    let backup = match before_bytes.as_deref() {
        Some(bytes) => Some(archive(data_root, game_id, &revision_before, bytes)?),
        None => None,
    };
    Ok(PendingSession {
        game_id: game_id.to_string(),
        load_file,
        backup,
        revision_before,
        mode,
        started_at: fs_util::now_iso(),
    })
}

impl PendingSession {
    /// Revision of the file before the apply.
    pub fn revision_before(&self) -> &str {
        &self.revision_before
    }
}

/// Record the applied file as a session after verifying that the bytes on
/// disk still match the revision the caller wrote. A file that an external
/// writer replaced before confirmation is never recorded as ours and its
/// bytes are left untouched. If the session record cannot be stored, our
/// write is rolled back only while the file still holds exactly our bytes.
pub fn confirm(
    repo: &DocumentRepo,
    pending: PendingSession,
    expected_revision: &str,
) -> AppResult<LaunchSession> {
    let (bytes, revision_after) = fs_util::read_bytes_optional(&pending.load_file)?;
    if bytes.is_none() {
        let path = pending.load_file.clone();
        discard(pending);
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("加载文件缺失: {}", path.display()),
        ));
    }
    if revision_after != expected_revision {
        let path = pending.load_file.clone();
        discard(pending);
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!(
                "加载文件在写入确认前被外部修改: {} (expected {expected_revision}, got {revision_after})",
                path.display()
            ),
        ));
    }
    let session = LaunchSession {
        game_id: pending.game_id,
        load_file: pending.load_file,
        backup: pending.backup,
        revision_before: pending.revision_before,
        revision_after,
        pid: None,
        mode: pending.mode,
        state: SessionState::Prepared,
        started_at: pending.started_at,
        note: None,
    };
    if let Err(error) = save(repo, &session) {
        // The write is ours but could not be tracked for restore; put the
        // previous state back only while the file is still exactly our bytes.
        let _ = restore_file(
            &session.load_file,
            session.backup.as_deref(),
            &session.revision_after,
        );
        return Err(error);
    }
    Ok(session)
}

/// Only commit a plan built from the exact revision we archived.
pub(super) fn apply_checked(
    repo: &DocumentRepo,
    pending: PendingSession,
    source: Option<&str>,
    content: &[u8],
) -> AppResult<LaunchSession> {
    if pending.revision_before != source.unwrap_or("missing") {
        discard(pending);
        return Err(AppError::new(ErrorKind::Conflict, "启动配置已变化，请重试"));
    }
    let expected = fs_util::atomic_write(
        &pending.load_file, content, Some(&pending.revision_before), true,
    )?;
    confirm(repo, pending, &expected)
}

/// Drop a prepared-but-unused backup.
pub fn discard(pending: PendingSession) {
    if let Some(backup) = pending.backup {
        let _ = fs::remove_file(backup);
    }
}

/// Directory that archives pre-launch load files.
pub fn backup_root(data_root: &Path) -> PathBuf {
    data_root.join("launch-backups")
}

/// Archive the current load file and apply `content` with read-back
/// verification, then persist the session. Any failure leaves the previous
/// file in place.
pub fn begin(
    game: &GameInstallation,
    data_root: &Path,
    repo: &DocumentRepo,
    content: &[u8],
    mode: ApplyMode,
) -> AppResult<LaunchSession> {
    begin_at(
        loadfile::load_file_path(game),
        &game.id,
        data_root,
        repo,
        content,
        mode,
    )
}

/// [`begin`] for an explicit load file, used by tests and non-game callers.
pub fn begin_at(
    load_file: PathBuf,
    game_id: &str,
    data_root: &Path,
    repo: &DocumentRepo,
    content: &[u8],
    mode: ApplyMode,
) -> AppResult<LaunchSession> {
    let (before_bytes, revision_before) = fs_util::read_bytes_optional(&load_file)?;

    let backup = match before_bytes.as_deref() {
        Some(bytes) => Some(archive(data_root, game_id, &revision_before, bytes)?),
        None => None,
    };

    let revision_after =
        fs_util::atomic_write(&load_file, content, Some(&revision_before), true)?;
    let (after_bytes, read_back) = fs_util::read_bytes_optional(&load_file)?;
    if after_bytes.as_deref() != Some(content) || read_back != revision_after {
        // Never launch on an unverified file. If an external writer replaced
        // the bytes in the meantime, leave them untouched instead of putting
        // the old backup over them.
        if read_back == revision_after {
            let _ = restore_file(&load_file, backup.as_deref(), &read_back);
        }
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!("加载文件回读校验失败: {}", load_file.display()),
        ));
    }

    let session = LaunchSession {
        game_id: game_id.to_string(),
        load_file,
        backup,
        revision_before,
        revision_after,
        pid: None,
        mode,
        state: SessionState::Prepared,
        started_at: fs_util::now_iso(),
        note: None,
    };
    save(repo, &session)?;
    Ok(session)
}

/// Record the spawned process so completion can tell whether it is still up.
pub fn mark_running(repo: &DocumentRepo, session: &mut LaunchSession, pid: u32) -> AppResult<()> {
    session.pid = Some(pid);
    session.state = SessionState::Running;
    save(repo, session)
}

/// Load the recorded session for a game, if any.
pub fn pending(repo: &DocumentRepo, game_id: &str) -> AppResult<Option<LaunchSession>> {
    let Some(json) = repo.get(&format!("{SESSION_KEY_PREFIX}{game_id}"))? else {
        return Ok(None);
    };
    let session = serde_json::from_str(&json).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("launch session {game_id}: {error}"),
        )
    })?;
    Ok(Some(session))
}

/// Finish a session: restore only when the process exited and the file still
/// holds exactly what we wrote. `process_alive` is injected so tests can
/// simulate a running or exited game.
pub fn complete(
    repo: &DocumentRepo,
    session: LaunchSession,
    process_alive: impl Fn(u32) -> bool,
) -> AppResult<SessionOutcome> {
    if let Some(pid) = session.pid {
        if process_alive(pid) {
            return Ok(SessionOutcome::StillRunning);
        }
    }
    let current = fs_util::file_revision(&session.load_file)?;
    if current != session.revision_after {
        let mut conflicting = session.clone();
        conflicting.state = SessionState::Conflict;
        conflicting.note = Some(current.clone());
        save(repo, &conflicting)?;
        return Ok(SessionOutcome::Conflict { current });
    }
    if session.mode == ApplyMode::Persistent {
        repo.delete(&session.key())?;
        return Ok(SessionOutcome::Kept);
    }
    restore_file(&session.load_file, session.backup.as_deref(), &current)?;
    let restored = fs_util::file_revision(&session.load_file)?;
    if restored != session.revision_before {
        let mut failed = session.clone();
        failed.state = SessionState::Failed;
        failed.note = Some(format!("restore read-back {restored}"));
        save(repo, &failed)?;
        return Err(AppError::new(
            ErrorKind::Io,
            format!("恢复加载文件校验失败: {}", session.load_file.display()),
        ));
    }
    repo.delete(&session.key())?;
    Ok(SessionOutcome::Restored)
}

/// Recover every recorded session whose process has exited. Call once at
/// startup, before any new apply, so a crash cannot leave a stale load file.
pub fn recover_all(
    repo: &DocumentRepo,
    process_alive: impl Fn(u32) -> bool,
) -> AppResult<Vec<(String, SessionOutcome)>> {
    let mut outcomes = Vec::new();
    for key in repo.list(SESSION_KEY_PREFIX)? {
        let Some(json) = repo.get(&key)? else {
            continue;
        };
        let Ok(session) = serde_json::from_str::<LaunchSession>(&json) else {
            // Unreadable record: keep it for inspection instead of guessing.
            outcomes.push((key, SessionOutcome::Conflict {
                current: "unreadable-session".to_string(),
            }));
            continue;
        };
        let game_id = session.game_id.clone();
        let outcome = complete(repo, session, &process_alive)?;
        outcomes.push((game_id, outcome));
    }
    Ok(outcomes)
}

fn save(repo: &DocumentRepo, session: &LaunchSession) -> AppResult<()> {
    let json = serde_json::to_string(session).map_err(|error| {
        AppError::new(ErrorKind::InvalidData, format!("encode launch session: {error}"))
    })?;
    repo.put(&session.key(), &json)
}

fn archive(
    data_root: &Path,
    game_id: &str,
    revision: &str,
    bytes: &[u8],
) -> AppResult<PathBuf> {
    let directory = backup_root(data_root).join(game_id);
    fs::create_dir_all(&directory).map_err(|error| AppError::path(&directory, error))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let safe_revision: String = revision
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '-'
            }
        })
        .collect();
    let path = directory.join(format!("{stamp}-{safe_revision}.bak"));
    fs_util::atomic_write(&path, bytes, None, false)?;
    Ok(path)
}

/// Put the archived bytes back (or remove the file when it did not exist).
fn restore_file(target: &Path, backup: Option<&Path>, expected: &str) -> AppResult<()> {
    match backup {
        Some(backup) => {
            let bytes = fs::read(backup).map_err(|error| AppError::path(backup, error))?;
            fs_util::atomic_write(target, &bytes, Some(expected), true)?;
        }
        None => {
            let current = fs_util::file_revision(target)?;
            if current != expected {
                return Err(AppError::new(
                    ErrorKind::Conflict,
                    format!("{} 已被其他程序修改", target.display()),
                ));
            }
            match fs::remove_file(target) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(AppError::path(target, error)),
            }
        }
    }
    Ok(())
}

/// Whether a process with `pid` is still running.
#[cfg(windows)]
pub fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    };
    // A reused pid can only make us too conservative: restoration still
    // requires the file fingerprint to match, so the file is never clobbered.
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let alive = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
        CloseHandle(handle);
        alive
    }
}

#[cfg(not(windows))]
pub fn process_alive(_pid: u32) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    struct Fixture {
        root: PathBuf,
        load_file: PathBuf,
        repo: DocumentRepo,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "pdxnext-launch-{name}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let repo = Store::open(&root).unwrap().repos().documents;
            Self {
                load_file: root.join("content_load.json"),
                root,
                repo,
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn begin(fixture: &Fixture, content: &str, mode: ApplyMode) -> LaunchSession {
        begin_at(
            fixture.load_file.clone(),
            "ck3",
            &fixture.root,
            &fixture.repo,
            content.as_bytes(),
            mode,
        )
        .unwrap()
    }

    #[test]
    fn begin_backs_up_and_manual_completion_restores() {
        let fixture = Fixture::new("restore");
        std::fs::write(&fixture.load_file, b"old").unwrap();
        let session = begin(&fixture, "new", ApplyMode::Manual);
        assert_eq!(std::fs::read(&fixture.load_file).unwrap(), b"new");
        assert!(session.backup.as_deref().is_some_and(|path| path.is_file()));
        assert!(pending(&fixture.repo, "ck3").unwrap().is_some());
        let outcome = complete(&fixture.repo, session, |_| false).unwrap();
        assert_eq!(outcome, SessionOutcome::Restored);
        assert_eq!(std::fs::read(&fixture.load_file).unwrap(), b"old");
        assert!(pending(&fixture.repo, "ck3").unwrap().is_none());
    }

    #[test]
    fn running_process_keeps_the_file() {
        let fixture = Fixture::new("running");
        std::fs::write(&fixture.load_file, b"old").unwrap();
        let mut session = begin(&fixture, "new", ApplyMode::Manual);
        mark_running(&fixture.repo, &mut session, 4242).unwrap();
        let outcome = complete(&fixture.repo, session.clone(), |pid| pid == 4242).unwrap();
        assert_eq!(outcome, SessionOutcome::StillRunning);
        assert_eq!(std::fs::read(&fixture.load_file).unwrap(), b"new");
        let outcome = complete(&fixture.repo, session, |_| false).unwrap();
        assert_eq!(outcome, SessionOutcome::Restored);
    }

    #[test]
    fn external_rewrite_is_never_overwritten() {
        let fixture = Fixture::new("conflict");
        std::fs::write(&fixture.load_file, b"old").unwrap();
        let session = begin(&fixture, "new", ApplyMode::Manual);
        std::fs::write(&fixture.load_file, b"official-launcher").unwrap();
        let outcome = complete(&fixture.repo, session, |_| false).unwrap();
        assert!(matches!(outcome, SessionOutcome::Conflict { .. }));
        assert_eq!(
            std::fs::read(&fixture.load_file).unwrap(),
            b"official-launcher"
        );
        let stored = pending(&fixture.repo, "ck3").unwrap().unwrap();
        assert_eq!(stored.state, SessionState::Conflict);
    }

    #[test]
    fn persistent_mode_keeps_applied_content() {
        let fixture = Fixture::new("persistent");
        std::fs::write(&fixture.load_file, b"old").unwrap();
        let session = begin(&fixture, "new", ApplyMode::Persistent);
        let outcome = complete(&fixture.repo, session, |_| false).unwrap();
        assert_eq!(outcome, SessionOutcome::Kept);
        assert_eq!(std::fs::read(&fixture.load_file).unwrap(), b"new");
        assert!(pending(&fixture.repo, "ck3").unwrap().is_none());
    }

    #[test]
    fn missing_file_is_removed_on_restore() {
        let fixture = Fixture::new("missing");
        let session = begin(&fixture, "new", ApplyMode::Manual);
        assert!(session.backup.is_none());
        let outcome = complete(&fixture.repo, session, |_| false).unwrap();
        assert_eq!(outcome, SessionOutcome::Restored);
        assert!(!fixture.load_file.exists());
    }


    #[test]
    fn confirm_rejects_external_rewrite_without_overwriting_it() {
        let fixture = Fixture::new("confirm-race");
        std::fs::write(&fixture.load_file, b"old").unwrap();
        let prepared_pending = prepare_at(
            fixture.load_file.clone(),
            "ck3",
            &fixture.root,
            ApplyMode::Manual,
        )
        .unwrap();
        std::fs::write(&fixture.load_file, b"written-by-us").unwrap();
        let expected = crate::games::fs_util::revision_of_bytes(Some(b"written-by-us"));
        std::fs::write(&fixture.load_file, b"official-launcher").unwrap();
        let error = confirm(&fixture.repo, prepared_pending, &expected).unwrap_err();
        assert_eq!(error.kind, crate::contracts::ErrorKind::Conflict);
        assert_eq!(
            std::fs::read(&fixture.load_file).unwrap(),
            b"official-launcher"
        );
        assert!(pending(&fixture.repo, "ck3").unwrap().is_none());
    }

    #[test]
    fn failed_spawn_rolls_back_even_when_after_exit_policy_is_persistent() {
        let fixture = Fixture::new("spawn-failure");
        std::fs::write(&fixture.load_file, b"old").unwrap();
        let before = crate::games::fs_util::read_bytes_optional(&fixture.load_file).unwrap().1;
        let prepared_pending = prepare_at(
            fixture.load_file.clone(),
            "ck3",
            &fixture.root,
            ApplyMode::Persistent,
        )
        .unwrap();
        std::fs::write(&fixture.load_file, b"new").unwrap();
        let expected = crate::games::fs_util::revision_of_bytes(Some(b"new"));
        let mut session = confirm(&fixture.repo, prepared_pending, &expected).unwrap();
        // The process failed to start: launch_with_session flips to Manual and
        // calls complete with a dead process, so the previous bytes come back.
        session.mode = ApplyMode::Manual;
        let outcome = complete(&fixture.repo, session, |_| false).unwrap();
        assert_eq!(outcome, SessionOutcome::Restored);
        assert_eq!(std::fs::read(&fixture.load_file).unwrap(), b"old");
        assert_eq!(
            crate::games::fs_util::read_bytes_optional(&fixture.load_file).unwrap().1,
            before
        );
        assert!(pending(&fixture.repo, "ck3").unwrap().is_none());
    }

    #[test]
    fn restart_recovers_prepared_session_once() {
        let fixture = Fixture::new("restart-prepared");
        std::fs::write(&fixture.load_file, b"original").unwrap();
        let prepared_pending = prepare_at(
            fixture.load_file.clone(),
            "ck3",
            &fixture.root,
            ApplyMode::Manual,
        )
        .unwrap();
        std::fs::write(&fixture.load_file, b"prepared-content").unwrap();
        let expected = crate::games::fs_util::revision_of_bytes(Some(b"prepared-content"));
        let prepared = confirm(&fixture.repo, prepared_pending, &expected).unwrap();
        assert_eq!(prepared.state, SessionState::Prepared);
        // A fresh store connection models an app restart reading persisted state.
        let reopened = Store::open(&fixture.root).unwrap().repos().documents;
        let loaded = pending(&reopened, "ck3").unwrap().unwrap();
        assert_eq!(loaded.state, SessionState::Prepared);
        let outcomes = recover_all(&reopened, |_| false).unwrap();
        assert_eq!(
            outcomes,
            vec![("ck3".to_string(), SessionOutcome::Restored)]
        );
        assert_eq!(std::fs::read(&fixture.load_file).unwrap(), b"original");
        assert!(pending(&reopened, "ck3").unwrap().is_none());
        // A second restart is a no-op: nothing is restored twice.
        assert!(recover_all(&reopened, |_| false).unwrap().is_empty());
    }

    #[test]
    fn restart_keeps_externally_rewritten_file_after_game_exit() {
        let fixture = Fixture::new("restart-conflict");
        std::fs::write(&fixture.load_file, b"original").unwrap();
        let mut session = begin(&fixture, "new", ApplyMode::Manual);
        mark_running(&fixture.repo, &mut session, 2024).unwrap();
        // The game ran and exited; an external writer then replaced the file.
        std::fs::write(&fixture.load_file, b"official-launcher").unwrap();
        let reopened = Store::open(&fixture.root).unwrap().repos().documents;
        let outcomes = recover_all(&reopened, |_| false).unwrap();
        assert!(matches!(
            outcomes.as_slice(),
            [(gid, SessionOutcome::Conflict { .. })] if gid == "ck3"
        ));
        assert_eq!(
            std::fs::read(&fixture.load_file).unwrap(),
            b"official-launcher"
        );
    }
    #[test]
    fn recover_all_finishes_exited_sessions() {
        let fixture = Fixture::new("recover");
        std::fs::write(&fixture.load_file, b"old").unwrap();
        let mut session = begin(&fixture, "new", ApplyMode::Manual);
        mark_running(&fixture.repo, &mut session, 777).unwrap();
        let outcomes = recover_all(&fixture.repo, |_| false).unwrap();
        assert_eq!(outcomes, vec![("ck3".to_string(), SessionOutcome::Restored)]);
        assert_eq!(std::fs::read(&fixture.load_file).unwrap(), b"old");
    }
}
