//! Reversible write/readback smoke test against the real HOI4 load file.
//!
//! The test always attempts to restore the exact original bytes in a Rust
//! drop guard. It refuses to overwrite the file if it detects an external
//! change during the test. It never launches a game or touches other games.

use pdxnext_rust::games;
use pdxnext_rust::games::loadfile;
use pdxnext_rust::mods;
use pdxnext_rust::playsets::PlaySetService;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const GAME_ID: &str = "hoi4";
fn default_hoi4_user_dir() -> PathBuf {
    let documents = env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .map(|home| home.join("Documents"))
        .unwrap_or_default();
    documents.join("Paradox Interactive").join("Hearts of Iron IV")
}
const DEFAULT_OUT: &str = r"evidence\qa\real-machine-write.json";
static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> io::Result<Self> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!(
            "pdxnext-real-machine-write-{}-{sequence}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RestoreReport {
    attempted: bool,
    state: String,
    original_sha256: String,
    sha256_before_restore: Option<String>,
    sha256_after_restore: Option<String>,
    original_size: usize,
    size_after_restore: Option<usize>,
    restore_write_performed: bool,
    exact_bytes_equal_original: bool,
    original_intact: bool,
    external_change_detected: bool,
    error: Option<String>,
}

struct RealLoadFileGuard {
    path: PathBuf,
    original_bytes: Vec<u8>,
    original_sha256: String,
    written_bytes: Option<Vec<u8>>,
    written_sha256: Option<String>,
    state_file: Option<PathBuf>,
    restore: Option<RestoreReport>,
}

impl RealLoadFileGuard {
    fn capture(path: &Path, state_file: Option<PathBuf>) -> io::Result<Self> {
        let original_bytes = fs::read(path)?;
        let original_sha256 = sha256_hex(&original_bytes);
        let guard = Self {
            path: path.to_path_buf(),
            original_bytes,
            original_sha256,
            written_bytes: None,
            written_sha256: None,
            state_file,
            restore: None,
        };
        guard.write_state("captured")?;
        Ok(guard)
    }

    fn original_sha256(&self) -> &str {
        &self.original_sha256
    }

    fn original_bytes(&self) -> &[u8] {
        &self.original_bytes
    }

    fn confirm_original_unchanged(&self, stage: &str) -> Result<(), String> {
        let current =
            fs::read(&self.path).map_err(|error| format!("read before {stage}: {error}"))?;
        if current == self.original_bytes {
            Ok(())
        } else {
            Err(format!(
                "external change detected before {stage}: original={} current={}",
                self.original_sha256,
                sha256_hex(&current)
            ))
        }
    }

    fn record_post_write(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        let digest = sha256_hex(&bytes);
        self.written_bytes = Some(bytes);
        self.written_sha256 = Some(digest);
        self.write_state("post_write")
            .map_err(|error| format!("write guard state: {error}"))
    }

    fn restore_if_safe(&mut self) -> RestoreReport {
        if let Some(report) = &self.restore {
            return report.clone();
        }
        let original_size = self.original_bytes.len();
        let mut report = RestoreReport {
            attempted: true,
            state: "UNCLASSIFIED".to_string(),
            original_sha256: self.original_sha256.clone(),
            sha256_before_restore: None,
            sha256_after_restore: None,
            original_size,
            size_after_restore: None,
            restore_write_performed: false,
            exact_bytes_equal_original: false,
            original_intact: false,
            external_change_detected: false,
            error: None,
        };
        let current = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) => {
                report.state = "READ_BEFORE_RESTORE_FAILED".to_string();
                report.error = Some(error.to_string());
                self.restore = Some(report.clone());
                return report;
            }
        };
        report.sha256_before_restore = Some(sha256_hex(&current));
        report.size_after_restore = Some(current.len());

        if current == self.original_bytes {
            report.state = if self.written_bytes.is_some() {
                "ORIGINAL_ALREADY_PRESENT".to_string()
            } else {
                "ORIGINAL_UNCHANGED".to_string()
            };
            report.exact_bytes_equal_original = true;
            report.original_intact = true;
            report.sha256_after_restore = Some(self.original_sha256.clone());
            self.restore = Some(report.clone());
            let _ = self.write_state("restore_verified_original");
            return report;
        }

        let current_is_our_write = self
            .written_bytes
            .as_deref()
            .map(|written| current == written)
            .unwrap_or(false);
        if !current_is_our_write {
            report.state = "EXTERNAL_CHANGE_ABORTED_RESTORE".to_string();
            report.external_change_detected = true;
            report.error = Some(
                "file changed externally after PdxNext write; original was not re-applied"
                    .to_string(),
            );
            self.restore = Some(report.clone());
            let _ = self.write_state("external_change_aborted_restore");
            return report;
        }

        report.restore_write_performed = true;
        if let Err(error) = write_all_synced(&self.path, &self.original_bytes) {
            report.state = "RESTORE_WRITE_FAILED".to_string();
            report.error = Some(error.to_string());
            self.restore = Some(report.clone());
            let _ = self.write_state("restore_write_failed");
            return report;
        }
        match fs::read(&self.path) {
            Ok(after) => {
                report.sha256_after_restore = Some(sha256_hex(&after));
                report.size_after_restore = Some(after.len());
                report.exact_bytes_equal_original = after == self.original_bytes;
                report.original_intact = report.exact_bytes_equal_original;
                if report.exact_bytes_equal_original {
                    report.state = "RESTORED".to_string();
                } else {
                    report.state = "RESTORE_VERIFY_MISMATCH".to_string();
                    report.error = Some("restored bytes do not match original".to_string());
                }
            }
            Err(error) => {
                report.state = "READ_AFTER_RESTORE_FAILED".to_string();
                report.error = Some(error.to_string());
            }
        }
        self.restore = Some(report.clone());
        let _ = self.write_state("restore_complete");
        report
    }

    fn write_state(&self, stage: &str) -> io::Result<()> {
        let Some(path) = &self.state_file else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let state = json!({
            "stage": stage,
            "loadFile": self.path,
            "originalSha256": self.original_sha256,
            "originalSize": self.original_bytes.len(),
            "postWriteSha256": self.written_sha256,
            "updatedAtUnixMs": now_unix_ms(),
        });
        let bytes = serde_json::to_vec_pretty(&state)
            .map_err(|error| io::Error::other(error.to_string()))?;
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, bytes)?;
        fs::rename(&temp, path)?;
        Ok(())
    }
}

impl Drop for RealLoadFileGuard {
    fn drop(&mut self) {
        let _ = self.restore_if_safe();
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn write_all_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).truncate(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn string_array(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn run_flow(
    guard: &mut RealLoadFileGuard,
    game: &pdxnext_rust::contracts::GameInstallation,
    data_root: &Path,
) -> Result<Value, String> {
    guard.confirm_original_unchanged("mod_scan")?;
    let rows = mods::scan_mods(game, &[]).map_err(|error| format!("scan HOI4 mods: {error:?}"))?;
    let (mod_id, mod_name) = select_eligible_mod(game, &rows)
        .ok_or_else(|| "no eligible real HOI4 mod descriptor was found".to_string())?;
    let original_json: Value = serde_json::from_slice(guard.original_bytes()).map_err(|error| {
        format!(
            "original dlc_load.json is not valid JSON: {error} (size={})",
            guard.original_bytes().len()
        )
    })?;
    let original_enabled = string_array(&original_json, "enabled_mods");

    guard.confirm_original_unchanged("activate")?;
    let service = PlaySetService::new(data_root);
    let playset = service
        .create(GAME_ID, "PdxNext real reversible write QA")
        .map_err(|error| format!("create playset: {error:?}"))?;
    service
        .add_mod(&playset.id, &mod_id)
        .map_err(|error| format!("add real mod: {error:?}"))?;
    service
        .set_mod_enabled(&playset.id, &mod_id, true)
        .map_err(|error| format!("enable real mod in playset: {error:?}"))?;
    let activation = service.activate(&playset.id, game, &rows);
    let post_write_bytes = match fs::read(&guard.path) {
        Ok(bytes) => bytes,
        Err(error) => {
            return Err(format!(
                "activation returned {activation:?}, then reading load file failed: {error}"
            ));
        }
    };
    if post_write_bytes != guard.original_bytes() {
        guard.record_post_write(post_write_bytes.clone())?;
    }
    activation.map_err(|error| format!("activate real HOI4 playset: {error:?}"))?;
    if post_write_bytes == guard.original_bytes() {
        return Err("activation returned Ok but dlc_load.json did not change".to_string());
    }
    let post_write_sha = sha256_hex(&post_write_bytes);
    let post_json: Value = serde_json::from_slice(&post_write_bytes)
        .map_err(|error| format!("parse written dlc_load.json: {error}"))?;
    let post_enabled = string_array(&post_json, "enabled_mods");
    if !post_enabled.iter().any(|value| value == &mod_id) {
        return Err(format!(
            "written dlc_load.json lacks selected mod {mod_id}; enabled_mods={post_enabled:?}"
        ));
    }

    let reopened_service = PlaySetService::new(data_root);
    let active = reopened_service
        .get_active_for_game(GAME_ID)
        .map_err(|error| format!("reopen active playset: {error:?}"))?
        .ok_or_else(|| "active playset unavailable after reopening PlaySetService".to_string())?;
    if active.id != playset.id || !active.active {
        return Err(format!(
            "reopened active playset mismatch: expected {} active=true, got {} active={}",
            playset.id, active.id, active.active
        ));
    }
    let active_mod = active
        .mods
        .iter()
        .find(|item| item.mod_id == mod_id)
        .ok_or_else(|| format!("selected mod {mod_id} missing from reopened playset"))?;
    if !active_mod.enabled {
        return Err(format!("selected mod {mod_id} is disabled after reopen"));
    }
    let reopened_rows =
        mods::scan_mods(game, &[]).map_err(|error| format!("rescan HOI4 mods: {error:?}"))?;
    let reopened_row = reopened_rows
        .iter()
        .find(|entry| entry.id == mod_id)
        .ok_or_else(|| format!("selected mod {mod_id} missing from rescan"))?;
    if !reopened_row.enabled {
        return Err(format!(
            "mods::scan_mods did not read back {mod_id} as enabled"
        ));
    }
    let current_before_restore =
        fs::read(&guard.path).map_err(|error| format!("read before restore: {error}"))?;
    if current_before_restore != post_write_bytes {
        return Err(format!(
            "external change detected after readback: expected post-write sha {}, got {}",
            post_write_sha,
            sha256_hex(&current_before_restore)
        ));
    }

    Ok(json!({
        "apiSequence": [
            "mods::scan_mods",
            "PlaySetService::create",
            "PlaySetService::add_mod",
            "PlaySetService::set_mod_enabled",
            "PlaySetService::activate",
            "PlaySetService::new + get_active_for_game",
            "mods::scan_mods"
        ],
        "playsetId": playset.id,
        "playsetName": playset.name,
        "selectedMod": {
            "id": mod_id,
            "name": mod_name,
        },
        "originalEnabledMods": original_enabled,
        "beforeSha256": guard.original_sha256(),
        "beforeSize": guard.original_bytes().len(),
        "afterSha256": post_write_sha,
        "afterSize": post_write_bytes.len(),
        "diskChanged": true,
        "postWriteEnabledMods": post_enabled,
        "readback": {
            "reopenedServiceActive": active.active,
            "reopenedServiceActiveId": active.id,
            "reopenedServiceModEnabled": active_mod.enabled,
            "scanModsEnabled": reopened_row.enabled,
        }
    }))
}

fn select_eligible_mod(
    game: &pdxnext_rust::contracts::GameInstallation,
    rows: &[pdxnext_rust::contracts::ModEntry],
) -> Option<(String, String)> {
    rows.iter()
        .filter(|entry| !entry.unregistered)
        .filter_map(|entry| {
            let file = entry.id.strip_prefix("mod/")?;
            if !file.to_ascii_lowercase().ends_with(".mod") {
                return None;
            }
            game.mod_path
                .join(file)
                .is_file()
                .then(|| (entry.id.clone(), entry.name.clone()))
        })
        .next()
}

fn paths_match(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left
            .to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy()),
    }
}

#[test]
#[ignore = "reversibly writes the real HOI4 dlc_load.json and restores exact original bytes"]
fn reversible_real_hoi4_write_and_restore() {
    let output_path = env::var_os("PDXNEXT_REAL_MACHINE_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_OUT));
    let expected_user_dir = env::var_os("PDXNEXT_REAL_MACHINE_HOI4_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(default_hoi4_user_dir);
    let state_file = env::var_os("PDXNEXT_REAL_MACHINE_STATE").map(PathBuf::from);
    let expected_load_file = expected_user_dir.join("dlc_load.json");
    let temp = TempDir::new().expect("create temporary root");
    let data_root = temp.path.join("app-data");
    let mut errors = Vec::new();
    let mut game_report = Value::Null;
    let mut flow_report = Value::Null;
    let mut original_sha = None;
    let mut original_size = None;
    let mut restore_report = None;
    let mut guard_for_drop = None;

    let discovered = games::discover_games();
    match discovered {
        Ok(games) => {
            match games
                .into_iter()
                .find(|game| game.id.eq_ignore_ascii_case(GAME_ID))
            {
                Some(game) => {
                    let derived_load = loadfile::load_file_path(&game);
                    if !paths_match(&derived_load, &expected_load_file) {
                        errors.push(format!(
                            "HOI4 load path mismatch: expected {}, discovered {}",
                            expected_load_file.display(),
                            derived_load.display()
                        ));
                    }
                    match RealLoadFileGuard::capture(&derived_load, state_file.clone()) {
                        Ok(mut guard) => {
                            original_sha = Some(guard.original_sha256().to_string());
                            original_size = Some(guard.original_bytes().len());
                            game_report = json!({
                                "gameId": game.id,
                                "displayName": game.display_name,
                                "userDataDir": game.user_data_dir,
                                "modPath": game.mod_path,
                                "loadFile": derived_load,
                                "loadFileMatchesExpected": paths_match(&derived_load, &expected_load_file),
                            });
                            match run_flow(&mut guard, &game, &data_root) {
                                Ok(report) => flow_report = report,
                                Err(error) => errors.push(error),
                            }
                            restore_report = Some(guard.restore_if_safe());
                            guard_for_drop = Some(guard);
                        }
                        Err(error) => errors.push(format!(
                            "capture original {}: {error}",
                            derived_load.display()
                        )),
                    }
                }
                None => errors.push("HOI4 installation was not discovered".to_string()),
            }
        }
        Err(error) => errors.push(format!("game discovery failed: {error:?}")),
    }
    let restore = restore_report.unwrap_or_else(|| RestoreReport {
        attempted: false,
        state: "NOT_STARTED".to_string(),
        original_sha256: original_sha.clone().unwrap_or_default(),
        sha256_before_restore: None,
        sha256_after_restore: None,
        original_size: original_size.unwrap_or_default(),
        size_after_restore: None,
        restore_write_performed: false,
        exact_bytes_equal_original: false,
        original_intact: false,
        external_change_detected: false,
        error: Some("guard was not initialized".to_string()),
    });
    if !restore.exact_bytes_equal_original || !restore.original_intact {
        errors.push(format!(
            "original bytes were not confirmed restored: state={} error={:?}",
            restore.state, restore.error
        ));
    }
    if restore.external_change_detected {
        errors
            .push("external change blocked restoration; original was not overwritten".to_string());
    }
    let passed = errors.is_empty()
        && restore.exact_bytes_equal_original
        && restore.original_intact
        && !restore.external_change_detected;
    let report = json!({
        "schemaVersion": 1,
        "mode": "real-machine-reversible-write",
        "capturedUtcUnixMs": now_unix_ms(),
        "scope": {
            "gameId": GAME_ID,
            "onlyTargetFile": expected_load_file,
            "restoreGuarantee": "Rust Drop guard restores exact original bytes only when the file still matches PdxNext's observed post-write bytes; PowerShell finally independently verifies/restores.",
            "gameLaunched": false,
            "otherGameFilesTouched": false,
        },
        "game": game_report,
        "original": {
            "sha256": original_sha,
            "size": original_size,
        },
        "writeAndReadback": flow_report,
        "restore": restore,
        "errors": errors,
        "result": if passed { "PASS" } else { "FAIL" },
    });
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent).expect("create evidence directory");
    }
    let mut text = serde_json::to_string_pretty(&report).expect("serialize result");
    text.push('\n');
    fs::write(&output_path, text).expect("write result");
    eprintln!("REAL_MACHINE_WRITE_REPORT={}", output_path.display());
    drop(guard_for_drop);
    assert!(
        passed,
        "real-machine HOI4 smoke failed: {}",
        errors.join(" | ")
    );
}
