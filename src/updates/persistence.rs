//! Bridge between update state and the unified [`crate::store`].
//!
//! The page still owns transient UI state, but check results, ready packages
//! and one-shot install results are persisted through `UpdateRepo`. Keeping
//! the mapping here avoids a second storage implementation in the page.

use std::fs;
use std::path::{Path, PathBuf};

use crate::contracts::{AppResult, UpdateChannel};
use crate::store::{now_ms, UpdateCheck, UpdateRepo};

use super::{check_for_update, valid_sha256, verify_sha256, CURRENT_VERSION};

/// Persisted status for a successful check.
pub fn check_status(channel: &UpdateChannel) -> &'static str {
    if channel.available_version.is_some() {
        "available"
    } else if channel.checked_at.is_some() {
        "latest"
    } else {
        "never"
    }
}

/// Convert the in-memory channel into the Store row.
pub fn check_record(channel: &UpdateChannel, status: &str) -> UpdateCheck {
    UpdateCheck {
        manifest_url: channel.manifest_url.clone(),
        channel: filled(&channel.channel),
        current_version: filled(&channel.current_version),
        available_version: channel.available_version.clone(),
        notes: filled(&channel.notes),
        download_url: channel.download_url.clone(),
        sha256: channel.sha256.clone(),
        status: status.to_string(),
        checked_at: checked_at_ms(channel.checked_at.as_deref()),
        last_error: None,
    }
}

/// Convert a Store row back into the shape the page already consumes.
pub fn channel_from_check(check: &UpdateCheck) -> UpdateChannel {
    UpdateChannel {
        channel: check
            .channel
            .clone()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "stable".to_string()),
        manifest_url: check.manifest_url.clone(),
        current_version: check
            .current_version
            .clone()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| CURRENT_VERSION.to_string()),
        available_version: check.available_version.clone(),
        checked_at: (check.checked_at > 0).then(|| (check.checked_at / 1000).to_string()),
        notes: check.notes.clone().unwrap_or_default(),
        download_url: check.download_url.clone(),
        sha256: check.sha256.clone(),
    }
}

/// Persist a check result. `save_check` invalidates ready packages for the
/// same manifest when the SHA-256 changes.
pub fn save_check(
    repo: &UpdateRepo,
    channel: &UpdateChannel,
    status: &str,
) -> AppResult<()> {
    repo.save_check(&check_record(channel, status))
}

/// Save a failed check without losing the previous successful fields. The
/// repository keeps them and stores the message in `last_error`.
pub fn save_failure(
    repo: &UpdateRepo,
    manifest_url: &str,
    error: &str,
) -> AppResult<()> {
    repo.save_check(&UpdateCheck {
        manifest_url: manifest_url.to_string(),
        status: "failed".to_string(),
        checked_at: now_ms(),
        last_error: Some(error.to_string()),
        ..UpdateCheck::default()
    })
}

/// Shared entry point for every page that checks for updates.
///
/// It performs the network/filesystem check and, when a Store is attached,
/// records either the new result or a failure that keeps the previous fields.
pub fn check_and_record(
    source: &str,
    repo: Option<&UpdateRepo>,
) -> AppResult<UpdateChannel> {
    let result = check_for_update(source);
    if let Some(repo) = repo {
        let _ = match &result {
            Ok(channel) => save_check(repo, channel, check_status(channel)),
            Err(error) => save_failure(repo, source, &error.to_string()),
        };
    }
    result
}

/// Restore the last check for a manifest URL, if one was stored.
pub fn load_check(repo: &UpdateRepo, manifest_url: &str) -> AppResult<Option<UpdateChannel>> {
    Ok(load_check_state(repo, manifest_url)?.map(|restored| restored.channel))
}

/// Restored check plus its persisted status and error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoredCheck {
    pub channel: UpdateChannel,
    pub status: String,
    pub last_error: Option<String>,
}

pub fn load_check_state(
    repo: &UpdateRepo,
    manifest_url: &str,
) -> AppResult<Option<RestoredCheck>> {
    Ok(repo.latest_check(manifest_url)?.map(|check| RestoredCheck {
        channel: channel_from_check(&check),
        status: check.status,
        last_error: check.last_error,
    }))
}

/// Find a stored ready package and re-verify it before trusting it.
///
/// Existence alone is not enough: a package can be deleted, truncated or
/// replaced between sessions. The Store row is only returned after the file's
/// SHA-256 matches the recorded hash.
pub fn recover_ready_package(
    repo: &UpdateRepo,
    channel: &UpdateChannel,
    data_root: &Path,
) -> AppResult<Option<PathBuf>> {
    let Some(sha256) = channel.sha256.as_deref().filter(|sha| valid_sha256(sha)) else {
        return Ok(None);
    };
    let Some(path) = repo.find_ready(sha256)? else {
        return Ok(None);
    };
    let path = PathBuf::from(path);
    if !path.is_file() {
        repo.invalidate_package(sha256, "package file missing")?;
        return Ok(None);
    }
    match verify_sha256(&path, sha256) {
        Ok(()) => Ok(Some(path)),
        Err(_) => {
            repo.invalidate_package(sha256, "sha256 mismatch")?;
            remove_package_file(data_root, &path);
            Ok(None)
        }
    }
}

/// Outcome of inspecting a transfer left over from a previous process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferRecovery {
    /// A file matched the target hash and is now registered as ready.
    Ready(PathBuf),
    /// Nothing matched; the transfer was closed and its partial files removed.
    Discarded,
}

/// Recover an interrupted download/verify record.
///
/// A file is trusted only after its SHA-256 matches the recorded target. If
/// nothing matches, the transfer is closed as cancelled and partial files are
/// deleted so the page can offer a clean retry.
pub fn recover_transfer(
    repo: &UpdateRepo,
    data_root: &Path,
) -> AppResult<Option<TransferRecovery>> {
    let Some(transfer) = repo.active_transfer()? else {
        return Ok(None);
    };
    let sha256 = transfer.target_sha256.trim().to_string();
    let mut verified = None;
    if valid_sha256(&sha256) {
        for raw in [transfer.target_path.as_deref(), transfer.temp_path.as_deref()]
            .into_iter()
            .flatten()
        {
            let path = PathBuf::from(raw);
            if path.is_file() && verify_sha256(&path, &sha256).is_ok() {
                verified = Some(path);
                break;
            }
        }
    }
    if let Some(path) = verified {
        let bytes = fs::metadata(&path).map(|meta| meta.len() as i64).unwrap_or(0);
        repo.mark_ready(
            &sha256,
            &transfer.manifest_url,
            transfer.version.as_deref(),
            &path.to_string_lossy(),
            bytes,
        )?;
        for raw in [transfer.temp_path.as_deref(), transfer.target_path.as_deref()]
            .into_iter()
            .flatten()
        {
            let candidate = PathBuf::from(raw);
            if candidate != path {
                remove_package_file(data_root, &candidate);
            }
        }
        return Ok(Some(TransferRecovery::Ready(path)));
    }
    repo.fail_transfer(
        &transfer.id,
        "cancelled",
        "interrupted; package discarded after restart",
    )?;
    for raw in [transfer.temp_path.as_deref(), transfer.target_path.as_deref()]
        .into_iter()
        .flatten()
    {
        remove_package_file(data_root, Path::new(raw));
    }
    Ok(Some(TransferRecovery::Discarded))
}

/// Atomically consume the oldest install result exactly once.
pub fn consume_install_result(repo: &UpdateRepo) -> AppResult<Option<(bool, String)>> {
    repo.consume_result()
}

fn remove_package_file(data_root: &Path, path: &Path) {
    let updates_root = data_root.join("updates");
    if !path.starts_with(updates_root.as_path()) {
        return;
    }
    let _ = fs::remove_file(path);
    if let Some(parent) = path.parent() {
        if parent != updates_root.as_path() && parent.starts_with(updates_root.as_path()) {
            let _ = fs::remove_dir(parent);
        }
    }
}

fn filled(value: &str) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.to_string())
}

fn checked_at_ms(value: Option<&str>) -> i64 {
    value
        .and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|seconds| *seconds > 0)
        .map(|seconds| seconds.saturating_mul(1000))
        .unwrap_or_else(now_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(label: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pdxnext-update-{label}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn channel() -> UpdateChannel {
        UpdateChannel {
            channel: "stable".to_string(),
            manifest_url: "https://example.invalid/update.json".to_string(),
            current_version: "0.1.0".to_string(),
            available_version: Some("0.2.0".to_string()),
            checked_at: Some("1700000000".to_string()),
            notes: "notes".to_string(),
            download_url: Some("https://example.invalid/setup.exe".to_string()),
            sha256: Some("a".repeat(64)),
        }
    }

    #[test]
    fn channel_round_trips_through_the_store_row() {
        let original = channel();
        let record = check_record(&original, check_status(&original));
        assert_eq!(record.status, "available");
        assert_eq!(record.checked_at, 1_700_000_000_000);
        let restored = channel_from_check(&record);
        assert_eq!(restored.channel, original.channel);
        assert_eq!(restored.manifest_url, original.manifest_url);
        assert_eq!(restored.current_version, original.current_version);
        assert_eq!(restored.available_version, original.available_version);
        assert_eq!(restored.checked_at, original.checked_at);
        assert_eq!(restored.notes, original.notes);
        assert_eq!(restored.download_url, original.download_url);
        assert_eq!(restored.sha256, original.sha256);
    }

    #[test]
    fn status_distinguishes_never_latest_and_available() {
        let mut value = channel();
        value.available_version = None;
        value.checked_at = None;
        assert_eq!(check_status(&value), "never");
        value.checked_at = Some("1".to_string());
        assert_eq!(check_status(&value), "latest");
        value.available_version = Some("0.2.0".to_string());
        assert_eq!(check_status(&value), "available");
    }

    #[test]
    fn empty_or_missing_fields_get_stable_defaults() {
        let record = UpdateCheck {
            manifest_url: "local.json".to_string(),
            status: "failed".to_string(),
            ..UpdateCheck::default()
        };
        let channel = channel_from_check(&record);
        assert_eq!(channel.channel, "stable");
        assert_eq!(channel.current_version, CURRENT_VERSION);
        assert_eq!(channel.checked_at, None);
        assert_eq!(channel.notes, "");
        assert!(channel.available_version.is_none());
    }

    #[test]
    fn store_round_trip_revalidates_packages_and_consumes_results_once() {
        let dir = temp_root("store");
        let package = dir
            .join("updates")
            .join("package-test")
            .join("PdxNext-Update.exe");
        std::fs::create_dir_all(package.parent().unwrap()).unwrap();
        std::fs::write(&package, b"verified update fixture").unwrap();
        let package_bytes = std::fs::metadata(&package).unwrap().len() as i64;
        let hash = crate::updates::sha256_file(&package).unwrap();
        {
            let store = crate::store::Store::open(&dir).unwrap();
            let repo = store.repos().updates;
            let mut value = channel();
            value.manifest_url = "local-update.json".to_string();
            value.sha256 = Some(hash.clone());
            save_check(&repo, &value, "available").unwrap();
            let restored = load_check(&repo, &value.manifest_url).unwrap().unwrap();
            assert_eq!(restored.sha256.as_deref(), Some(hash.as_str()));

            repo.mark_ready(
                &hash,
                &value.manifest_url,
                Some("0.2.0"),
                &package.to_string_lossy(),
                package_bytes,
            )
            .unwrap();
            assert_eq!(
                recover_ready_package(&repo, &restored, &dir).unwrap(),
                Some(package.clone())
            );

            std::fs::write(&package, b"tampered update fixture").unwrap();
            assert!(recover_ready_package(&repo, &restored, &dir).unwrap().is_none());
            assert!(repo.find_ready(&hash).unwrap().is_none());
            assert!(!package.exists());

            repo.push_result(false, "installer exit code 5").unwrap();
            assert_eq!(
                consume_install_result(&repo).unwrap(),
                Some((false, "installer exit code 5".to_string()))
            );
            assert!(consume_install_result(&repo).unwrap().is_none());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn interrupted_transfer_recovers_verified_file_and_discards_tampered_one() {
        let dir = temp_root("transfer");
        let updates = dir.join("updates");
        std::fs::create_dir_all(&updates).unwrap();
        let good = updates.join("package-good").join("PdxNext-Update.exe");
        std::fs::create_dir_all(good.parent().unwrap()).unwrap();
        std::fs::write(&good, b"verified package").unwrap();
        let hash = crate::updates::sha256_file(&good).unwrap();
        {
            let store = crate::store::Store::open(&dir).unwrap();
            let repo = store.repos().updates;
            repo.begin_transfer(
                "t-good",
                "manifest.json",
                &hash,
                Some("0.2.0"),
                &good.with_extension("part").to_string_lossy(),
                &good.to_string_lossy(),
                Some(16),
            )
            .unwrap();
            repo.update_transfer("t-good", 10, Some(16), "download")
                .unwrap();
            let active = repo.active_transfer().unwrap().unwrap();
            assert_eq!(active.received, 10);
            assert_eq!(active.total, Some(16));
            assert_eq!(
                recover_transfer(&repo, &dir).unwrap(),
                Some(TransferRecovery::Ready(good.clone()))
            );
            assert!(repo.find_ready(&hash).unwrap().is_some());
            assert!(repo.active_transfer().unwrap().is_none());

            let bad = updates.join("package-bad").join("PdxNext-Update.exe.part");
            std::fs::create_dir_all(bad.parent().unwrap()).unwrap();
            std::fs::write(&bad, b"tampered package").unwrap();
            repo.begin_transfer(
                "t-bad",
                "manifest.json",
                &hash,
                None,
                &bad.to_string_lossy(),
                &updates.join("package-bad").join("target.exe").to_string_lossy(),
                None,
            )
            .unwrap();
            assert_eq!(
                recover_transfer(&repo, &dir).unwrap(),
                Some(TransferRecovery::Discarded)
            );
            assert!(repo.active_transfer().unwrap().is_none());
            assert!(!bad.exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_check_keeps_previous_values_and_records_the_error() {
        let dir = temp_root("failed-check");
        let hash = "b".repeat(64);
        {
            let store = crate::store::Store::open(&dir).unwrap();
            let repo = store.repos().updates;
            let mut value = channel();
            value.manifest_url = "manifest.json".to_string();
            value.sha256 = Some(hash.clone());
            value.available_version = Some("0.3.0".to_string());
            save_check(&repo, &value, "available").unwrap();
            save_failure(&repo, "manifest.json", "offline: timeout").unwrap();
            let check = repo.latest_check("manifest.json").unwrap().unwrap();
            assert_eq!(check.status, "failed");
            assert_eq!(check.last_error.as_deref(), Some("offline: timeout"));
            assert_eq!(check.sha256.as_deref(), Some(hash.as_str()));
            assert_eq!(check.available_version.as_deref(), Some("0.3.0"));
            let restored = load_check_state(&repo, "manifest.json").unwrap().unwrap();
            assert_eq!(restored.status, "failed");
            assert_eq!(restored.last_error.as_deref(), Some("offline: timeout"));
            assert_eq!(restored.channel.available_version.as_deref(), Some("0.3.0"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shared_check_records_success_and_failure() {
        let dir = temp_root("check-record");
        let package = dir.join("PdxNext-Update.exe");
        std::fs::write(&package, b"shared check fixture").unwrap();
        let hash = crate::updates::sha256_file(&package).unwrap();
        let manifest = dir.join("update.json");
        std::fs::write(
            &manifest,
            format!(
                r#"{{"product":"pdxnext-rust","version":"99.0.0","url":"{}","sha256":"{}"}}"#,
                package.display().to_string().replace('\\', "\\\\"),
                hash
            ),
        )
        .unwrap();
        let manifest_url = manifest.to_string_lossy().to_string();
        {
            let store = crate::store::Store::open(&dir).unwrap();
            let repo = store.repos().updates;
            let channel = check_and_record(&manifest_url, Some(&repo)).unwrap();
            assert_eq!(channel.available_version.as_deref(), Some("99.0.0"));
            let saved = repo.latest_check(&manifest_url).unwrap().unwrap();
            assert_eq!(saved.status, "available");
            assert_eq!(saved.sha256.as_deref(), Some(hash.as_str()));

            let missing = dir.join("missing.json").to_string_lossy().to_string();
            assert!(check_and_record(&missing, Some(&repo)).is_err());
            let failed = repo.latest_check(&missing).unwrap().unwrap();
            assert_eq!(failed.status, "failed");
            assert!(failed.last_error.is_some());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
