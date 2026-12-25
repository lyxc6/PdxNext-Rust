//! Update check results, transfers, ready packages and one-shot install
//! results. Package binaries stay on disk; only metadata is stored.

use super::super::error::StoreError;
use super::super::secret;
use super::super::{now_ms, Store};
use crate::contracts::AppResult;
use rusqlite::{params, OptionalExtension};

/// Prefix of DPAPI-protected manifest URLs in the `secrets` table.
const MANIFEST_SECRET_PREFIX: &str = "updates.manifest.";

fn protect_manifest(
    transaction: &rusqlite::Transaction<'_>,
    key: &str,
    url: &str,
) -> Result<(), StoreError> {
    if key == url {
        return Ok(());
    }
    let cipher = secret::protect(url.as_bytes())?;
    transaction.execute(
        "INSERT INTO secrets (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value,
                                       updated_at = excluded.updated_at",
        params![format!("{MANIFEST_SECRET_PREFIX}{key}"), cipher, now_ms()],
    )?;
    Ok(())
}

fn resolve_manifest(
    connection: &rusqlite::Connection,
    stored: &str,
) -> Result<String, StoreError> {
    if !stored.starts_with("sha256:") {
        return Ok(stored.to_string());
    }
    let cipher: Option<Vec<u8>> = connection
        .query_row(
            "SELECT value FROM secrets WHERE key = ?1",
            params![format!("{MANIFEST_SECRET_PREFIX}{stored}")],
            |row| row.get(0),
        )
        .optional()?;
    let Some(cipher) = cipher else {
        return Ok(stored.to_string());
    };
    // A different Windows user (or a copied database) cannot decrypt the URL;
    // keep the stable key instead of failing the whole page.
    match secret::unprotect(&cipher) {
        Ok(plain) => Ok(String::from_utf8(plain).unwrap_or_else(|_| stored.to_string())),
        Err(_) => Ok(stored.to_string()),
    }
}

/// Last known update check for one manifest URL.
///
/// A failed check keeps the fields of the last successful one and only sets
/// `status = "failed"` plus `last_error`, so the page can still show what it
/// knew before the failure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateCheck {
    pub manifest_url: String,
    pub channel: Option<String>,
    pub current_version: Option<String>,
    pub available_version: Option<String>,
    pub notes: Option<String>,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
    pub portable_download_url: Option<String>,
    pub portable_sha256: Option<String>,
    /// `never`, `latest`, `available` or `failed`.
    pub status: String,
    pub checked_at: i64,
    pub last_error: Option<String>,
}

/// One download/verify/ready record. Only `download` and `verify` are active.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateTransfer {
    pub id: String,
    pub manifest_url: String,
    pub target_sha256: String,
    pub version: Option<String>,
    pub temp_path: Option<String>,
    pub target_path: Option<String>,
    pub received: i64,
    pub total: Option<i64>,
    pub stage: String,
    pub error: Option<String>,
    pub started_at: i64,
    pub updated_at: i64,
}

/// A downloaded package registered after SHA-256 validation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdatePackage {
    pub sha256: String,
    pub manifest_url: String,
    pub version: Option<String>,
    pub path: String,
    pub bytes: i64,
    pub ready_at: i64,
    pub validated_at: i64,
    pub invalid: bool,
    pub invalid_reason: Option<String>,
}

/// Update state persistence.
#[derive(Clone)]
pub struct UpdateRepo {
    store: Store,
}

impl UpdateRepo {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }

    /// Save a check result.
    ///
    /// When the manifest SHA changes (including from "never checked"), every
    /// ready package for that manifest with a different SHA is invalidated in
    /// the same transaction. A failed check preserves the previous successful
    /// fields and stores the error in `last_error`.
    pub fn save_check(&self, check: &UpdateCheck) -> AppResult<()> {
        let check = check.clone();
        let key = secret::manifest_key(&check.manifest_url);
        self.store.write_tx(move |transaction| {
            protect_manifest(transaction, &key, &check.manifest_url)?;
            transaction.execute(
                "INSERT INTO update_checks
                    (manifest_url, channel, current_version, available_version, notes,
                     download_url, sha256, portable_download_url, portable_sha256,
                     status, checked_at, last_error)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?11, ?12, ?8, ?9, ?10)
                 ON CONFLICT(manifest_url) DO UPDATE SET
                    channel = CASE WHEN excluded.status = 'failed'
                        THEN update_checks.channel ELSE excluded.channel END,
                    current_version = CASE WHEN excluded.status = 'failed'
                        THEN update_checks.current_version ELSE excluded.current_version END,
                    available_version = CASE WHEN excluded.status = 'failed'
                        THEN update_checks.available_version ELSE excluded.available_version END,
                    notes = CASE WHEN excluded.status = 'failed'
                        THEN update_checks.notes ELSE excluded.notes END,
                    download_url = CASE WHEN excluded.status = 'failed'
                        THEN update_checks.download_url ELSE excluded.download_url END,
                    sha256 = CASE WHEN excluded.status = 'failed'
                        THEN update_checks.sha256 ELSE excluded.sha256 END,
                    portable_download_url = CASE WHEN excluded.status = 'failed'
                        THEN update_checks.portable_download_url ELSE excluded.portable_download_url END,
                    portable_sha256 = CASE WHEN excluded.status = 'failed'
                        THEN update_checks.portable_sha256 ELSE excluded.portable_sha256 END,
                    status = excluded.status,
                    checked_at = excluded.checked_at,
                    last_error = CASE WHEN excluded.status = 'failed'
                        THEN COALESCE(excluded.last_error, excluded.notes)
                        ELSE NULL END",
                params![
                    key,
                    check.channel,
                    check.current_version,
                    check.available_version,
                    check.notes,
                    check.download_url,
                    check.sha256,
                    check.status,
                    check.checked_at,
                    check.last_error,
                    check.portable_download_url,
                    check.portable_sha256
                ],
            )?;
            if let Some(sha256) = check.sha256.as_deref() {
                transaction.execute(
                    "UPDATE update_packages
                     SET invalid = 1, invalid_reason = 'manifest changed'
                     WHERE manifest_url = ?1 AND sha256 <> ?2
                       AND sha256 <> COALESCE(?3, '') AND invalid = 0",
                    params![key, sha256, check.portable_sha256],
                )?;
            }
            Ok(())
        })
    }

    /// Most recent check for a manifest URL.
    pub fn latest_check(&self, manifest_url: &str) -> AppResult<Option<UpdateCheck>> {
        let manifest_url = secret::manifest_key(manifest_url);
        self.store.read(move |connection| {
            let mut check = connection
                .query_row(
                    "SELECT manifest_url, channel, current_version, available_version, notes,
                            download_url, sha256, portable_download_url, portable_sha256,
                            status, checked_at, last_error
                     FROM update_checks WHERE manifest_url = ?1",
                    params![manifest_url],
                    |row| {
                        Ok(UpdateCheck {
                            manifest_url: row.get(0)?,
                            channel: row.get(1)?,
                            current_version: row.get(2)?,
                            available_version: row.get(3)?,
                            notes: row.get(4)?,
                            download_url: row.get(5)?,
                            sha256: row.get(6)?,
                            portable_download_url: row.get(7)?,
                            portable_sha256: row.get(8)?,
                            status: row.get(9)?,
                            checked_at: row.get::<_, Option<i64>>(10)?.unwrap_or(0),
                            last_error: row.get(11)?,
                        })
                    },
                )
                .optional()?;
            if let Some(check) = &mut check {
                check.manifest_url = resolve_manifest(connection, &check.manifest_url)?;
            }
            Ok(check)
        })
    }

    /// Register the single active transfer. Fails when another one is still
    /// downloading or verifying.
    pub fn begin_transfer(
        &self,
        id: &str,
        manifest_url: &str,
        target_sha256: &str,
        version: Option<&str>,
        temp_path: &str,
        target_path: &str,
        total: Option<i64>,
    ) -> AppResult<()> {
        let id = id.to_string();
        let manifest_url = manifest_url.to_string();
        let key = secret::manifest_key(&manifest_url);
        let target_sha256 = target_sha256.to_string();
        let version = version.map(str::to_string);
        let temp_path = temp_path.to_string();
        let target_path = target_path.to_string();
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            protect_manifest(transaction, &key, &manifest_url)?;
            let active: i64 = transaction.query_row(
                "SELECT COUNT(*) FROM update_transfers WHERE stage IN ('download', 'verify')",
                [],
                |row| row.get(0),
            )?;
            if active > 0 {
                return Err(StoreError::Invalid(
                    "已有进行中的更新传输".to_string(),
                ));
            }
            transaction.execute(
                "INSERT INTO update_transfers
                    (id, manifest_url, target_sha256, version, temp_path, target_path,
                     received, total, stage, started_at, updated_at, error)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, 'download', ?8, ?8, NULL)
                 ON CONFLICT(id) DO UPDATE SET
                    manifest_url = excluded.manifest_url,
                    target_sha256 = excluded.target_sha256,
                    version = excluded.version,
                    temp_path = excluded.temp_path,
                    target_path = excluded.target_path,
                    received = 0,
                    total = excluded.total,
                    stage = 'download',
                    updated_at = excluded.updated_at,
                    error = NULL",
                params![
                    id, key, target_sha256, version, temp_path, target_path, total, now
                ],
            )?;
            Ok(())
        })
    }

    /// The transfer currently downloading or verifying, if any.
    pub fn active_transfer(&self) -> AppResult<Option<UpdateTransfer>> {
        self.store.read(|connection| {
            let mut transfer = connection
                .query_row(
                    "SELECT id, manifest_url, target_sha256, version, temp_path, target_path,
                            received, total, stage, error, started_at, updated_at
                     FROM update_transfers
                     WHERE stage IN ('download', 'verify')
                     ORDER BY started_at DESC, id DESC LIMIT 1",
                    [],
                    map_transfer,
                )
                .optional()?;
            if let Some(transfer) = &mut transfer {
                transfer.manifest_url = resolve_manifest(connection, &transfer.manifest_url)?;
            }
            Ok(transfer)
        })
    }

    /// Advance a transfer's progress and stage.
    pub fn update_transfer(
        &self,
        id: &str,
        received: i64,
        total: Option<i64>,
        stage: &str,
    ) -> AppResult<()> {
        let id = id.to_string();
        let stage = stage.to_string();
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "UPDATE update_transfers SET received = ?1,
                    total = COALESCE(?2, total), stage = ?3, updated_at = ?4
                 WHERE id = ?5",
                params![received, total, stage, now, id],
            )?;
            Ok(())
        })
    }

    /// Close a transfer as failed or cancelled, with a diagnostic detail.
    ///
    /// Closed transfers are no longer returned by [`UpdateRepo::active_transfer`].
    pub fn fail_transfer(&self, id: &str, stage: &str, error_detail: &str) -> AppResult<()> {
        if stage != "failed" && stage != "cancelled" {
            return Err(StoreError::Invalid(
                "传输结束状态只能是 failed 或 cancelled".to_string(),
            )
            .into_app());
        }
        let id = id.to_string();
        let stage = stage.to_string();
        let error_detail = error_detail.to_string();
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "UPDATE update_transfers
                 SET stage = ?1, error = ?2, updated_at = ?3 WHERE id = ?4",
                params![stage, error_detail, now, id],
            )?;
            Ok(())
        })
    }

    /// Mark a verified package ready. Only call after the SHA-256 matched.
    pub fn mark_ready(
        &self,
        sha256: &str,
        manifest_url: &str,
        version: Option<&str>,
        path: &str,
        bytes: i64,
    ) -> AppResult<()> {
        let sha256 = sha256.to_string();
        let manifest_url = manifest_url.to_string();
        let key = secret::manifest_key(&manifest_url);
        let version = version.map(str::to_string);
        let path = path.to_string();
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            protect_manifest(transaction, &key, &manifest_url)?;
            transaction.execute(
                "INSERT INTO update_packages
                    (sha256, manifest_url, version, path, bytes, ready_at, validated_at,
                     invalid, invalid_reason)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, 0, NULL)
                 ON CONFLICT(sha256) DO UPDATE SET
                    manifest_url = excluded.manifest_url,
                    version = excluded.version,
                    path = excluded.path,
                    bytes = excluded.bytes,
                    validated_at = excluded.validated_at,
                    invalid = 0,
                    invalid_reason = NULL",
                params![sha256, key, version, path, bytes, now],
            )?;
            transaction.execute(
                "UPDATE update_transfers SET stage = 'ready', updated_at = ?1
                 WHERE target_sha256 = ?2 AND stage IN ('download', 'verify')",
                params![now, sha256],
            )?;
            Ok(())
        })
    }

    /// Ready package path for a SHA-256, if still valid.
    pub fn find_ready(&self, sha256: &str) -> AppResult<Option<String>> {
        let sha256 = sha256.to_string();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT path FROM update_packages WHERE sha256 = ?1 AND invalid = 0",
                    params![sha256],
                    |row| row.get(0),
                )
                .optional()?)
        })
    }

    /// Every registered package, newest first (valid and invalid).
    pub fn list_packages(&self) -> AppResult<Vec<UpdatePackage>> {
        self.store.read(|connection| {
            let mut packages = {
                let mut statement = connection.prepare(
                    "SELECT sha256, manifest_url, version, path, bytes, ready_at,
                            validated_at, invalid, invalid_reason
                     FROM update_packages ORDER BY ready_at DESC, sha256",
                )?;
                let rows = statement.query_map([], map_package)?;
                let mut packages = Vec::new();
                for row in rows {
                    packages.push(row?);
                }
                packages
            };
            for package in &mut packages {
                package.manifest_url = resolve_manifest(connection, &package.manifest_url)?;
            }
            Ok(packages)
        })
    }

    /// Packages belonging to one manifest URL.
    pub fn packages_for(&self, manifest_url: &str) -> AppResult<Vec<UpdatePackage>> {
        let manifest_url = secret::manifest_key(manifest_url);
        self.store.read(move |connection| {
            let mut packages = {
                let mut statement = connection.prepare(
                    "SELECT sha256, manifest_url, version, path, bytes, ready_at,
                            validated_at, invalid, invalid_reason
                     FROM update_packages WHERE manifest_url = ?1
                     ORDER BY ready_at DESC, sha256",
                )?;
                let rows = statement.query_map(params![manifest_url], map_package)?;
                let mut packages = Vec::new();
                for row in rows {
                    packages.push(row?);
                }
                packages
            };
            for package in &mut packages {
                package.manifest_url = resolve_manifest(connection, &package.manifest_url)?;
            }
            Ok(packages)
        })
    }

    /// Mark a package unusable (missing file, hash mismatch, cancelled) and
    /// return its path so the caller can delete the file.
    pub fn invalidate_package(&self, sha256: &str, reason: &str) -> AppResult<Option<String>> {
        let sha256 = sha256.to_string();
        let reason = reason.to_string();
        self.store.write_tx(move |transaction| {
            let path: Option<String> = transaction
                .query_row(
                    "SELECT path FROM update_packages WHERE sha256 = ?1",
                    params![sha256],
                    |row| row.get(0),
                )
                .optional()?;
            transaction.execute(
                "UPDATE update_packages SET invalid = 1, invalid_reason = ?1
                 WHERE sha256 = ?2",
                params![reason, sha256],
            )?;
            Ok(path)
        })
    }

    /// Delete a package record and return its path for file cleanup.
    pub fn remove_package(&self, sha256: &str) -> AppResult<Option<String>> {
        let sha256 = sha256.to_string();
        self.store.write_tx(move |transaction| {
            let path: Option<String> = transaction
                .query_row(
                    "SELECT path FROM update_packages WHERE sha256 = ?1",
                    params![sha256],
                    |row| row.get(0),
                )
                .optional()?;
            transaction.execute(
                "DELETE FROM update_packages WHERE sha256 = ?1",
                params![sha256],
            )?;
            Ok(path)
        })
    }

    /// Record that the installer helper was started.
    pub fn record_handoff(
        &self,
        sha256: &str,
        install_mode: &str,
        helper_ready: bool,
    ) -> AppResult<i64> {
        let sha256 = sha256.to_string();
        let install_mode = install_mode.to_string();
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO update_handoffs (sha256, install_mode, started_at, helper_ready)
                 VALUES (?1, ?2, ?3, ?4)",
                params![sha256, install_mode, now, i64::from(helper_ready)],
            )?;
            Ok(transaction.last_insert_rowid())
        })
    }

    /// Append an install result written by the installer.
    pub fn push_result(&self, ok: bool, detail: &str) -> AppResult<()> {
        let detail = detail.to_string();
        let now = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO update_results (ok, detail, created_at, consumed_at)
                 VALUES (?1, ?2, ?3, NULL)",
                params![i64::from(ok), detail, now],
            )?;
            Ok(())
        })
    }

    /// Read-only preview of the oldest unconsumed result.
    pub fn latest_unconsumed_result(&self) -> AppResult<Option<(bool, String)>> {
        self.store.read(|connection| {
            Ok(connection
                .query_row(
                    "SELECT ok, detail FROM update_results
                     WHERE consumed_at IS NULL ORDER BY id LIMIT 1",
                    [],
                    |row| Ok((row.get::<_, i64>(0)? != 0, row.get::<_, String>(1)?)),
                )
                .optional()?)
        })
    }

    /// Atomically take the oldest unconsumed install result exactly once.
    pub fn consume_result(&self) -> AppResult<Option<(bool, String)>> {
        self.store.write_tx(|transaction| {
            let row = transaction
                .query_row(
                    "SELECT id, ok, detail FROM update_results
                     WHERE consumed_at IS NULL ORDER BY id LIMIT 1",
                    [],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, i64>(1)? != 0,
                            row.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()?;
            let Some((id, ok, detail)) = row else {
                return Ok(None);
            };
            transaction.execute(
                "UPDATE update_results SET consumed_at = ?1 WHERE id = ?2",
                params![now_ms(), id],
            )?;
            Ok(Some((ok, detail)))
        })
    }
}

fn map_transfer(row: &rusqlite::Row<'_>) -> rusqlite::Result<UpdateTransfer> {
    Ok(UpdateTransfer {
        id: row.get(0)?,
        manifest_url: row.get(1)?,
        target_sha256: row.get(2)?,
        version: row.get(3)?,
        temp_path: row.get(4)?,
        target_path: row.get(5)?,
        received: row.get::<_, Option<i64>>(6)?.unwrap_or(0),
        total: row.get(7)?,
        stage: row.get(8)?,
        error: row.get(9)?,
        started_at: row.get::<_, Option<i64>>(10)?.unwrap_or(0),
        updated_at: row.get::<_, Option<i64>>(11)?.unwrap_or(0),
    })
}

fn map_package(row: &rusqlite::Row<'_>) -> rusqlite::Result<UpdatePackage> {
    Ok(UpdatePackage {
        sha256: row.get(0)?,
        manifest_url: row.get(1)?,
        version: row.get(2)?,
        path: row.get(3)?,
        bytes: row.get::<_, Option<i64>>(4)?.unwrap_or(0),
        ready_at: row.get::<_, Option<i64>>(5)?.unwrap_or(0),
        validated_at: row.get::<_, Option<i64>>(6)?.unwrap_or(0),
        invalid: row.get::<_, i64>(7)? != 0,
        invalid_reason: row.get(8)?,
    })
}
