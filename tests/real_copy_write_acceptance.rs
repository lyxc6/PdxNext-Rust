//! Real-shape write/readback acceptance using isolated copies of local data.
//!
//! The test discovers installed games, copies their mod/load files and DLC
//! descriptors into a temporary directory, and performs all writes there.
//! Original game configuration files are only read and are verified unchanged.

use pdxnext_rust::contracts::{GameInstallation, ModEntry};
use pdxnext_rust::dlc::{self, set_dlc_enabled};
use pdxnext_rust::games;
use pdxnext_rust::games::loadfile::{self, LoadFileKind};
use pdxnext_rust::mods;
use pdxnext_rust::playsets::PlaySetService;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const REQUIRED_GAMES: &[&str] = &[
    "ck3",
    "victoria3",
    "stellaris",
    "hoi4",
    "cities_skylines_2",
    "cities_skylines",
];
const SENTINEL_KEY: &str = "__pdxnextRealCopyQa";
const SENTINEL_VALUE: &[i64] = &[7, 11, 13];
static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new() -> io::Result<Self> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!(
            "pdxnext-real-copy-write-{}-{sequence}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        if env::var_os("PDXNEXT_REAL_COPY_KEEP_TEMP").is_none() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn iso_now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("unix:{seconds}")
}

fn sha256_optional(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let digest = Sha256::digest(&bytes);
    Some(
        digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>(),
    )
}

fn copy_tree(source: &Path, destination: &Path) -> io::Result<usize> {
    if !source.is_dir() {
        fs::create_dir_all(destination)?;
        return Ok(0);
    }
    fs::create_dir_all(destination)?;
    let mut copied = 0usize;
    let mut entries: Vec<_> = fs::read_dir(source)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let kind = entry.file_type()?;
        let target = destination.join(entry.file_name());
        if kind.is_dir() {
            copied += copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(entry.path(), target)?;
            copied += 1;
        }
    }
    Ok(copied)
}

fn copy_file(source: &Path, destination: &Path) -> io::Result<bool> {
    if !source.is_file() {
        return Ok(false);
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(source, destination)?;
    Ok(true)
}

fn safe_relative_path(value: &str) -> Option<PathBuf> {
    let path = Path::new(value);
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!clean.as_os_str().is_empty()).then_some(clean)
}

fn copy_dlc_descriptors(real: &GameInstallation, destination: &Path) -> io::Result<usize> {
    if !real.capabilities.dlc || real.dlc_path.as_os_str().is_empty() || !real.dlc_path.is_dir() {
        return Ok(0);
    }
    let entries = dlc::scan_dlc(real).map_err(|error| io::Error::other(error.message))?;
    let mut copied = 0usize;
    for entry in entries {
        let Some(relative) = safe_relative_path(&entry.relative_path) else {
            continue;
        };
        let target = destination.join(relative);
        let direct = real.dlc_path.join(&entry.relative_path);
        if copy_file(&direct, &target)? || copy_file(&entry.path, &target)? {
            copied += 1;
        }
    }
    Ok(copied)
}

fn write_sentinel_load_file(path: &Path) -> Result<bool, String> {
    let mut document = if path.is_file() {
        let bytes = fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))?;
        serde_json::from_slice::<Value>(&bytes)
            .map_err(|error| format!("parse {}: {error}", path.display()))?
    } else {
        json!({})
    };
    let Some(object) = document.as_object_mut() else {
        return Err(format!("{} 顶层不是 JSON 对象", path.display()));
    };
    object.insert(SENTINEL_KEY.to_string(), json!({ "keep": SENTINEL_VALUE }));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    let mut bytes = serde_json::to_vec_pretty(&document)
        .map_err(|error| format!("serialize {}: {error}", path.display()))?;
    bytes.push(b'\n');
    fs::write(path, bytes).map_err(|error| format!("write {}: {error}", path.display()))?;
    Ok(true)
}

fn sentinel_preserved(path: &Path) -> Result<bool, String> {
    let bytes = fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    let document: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("parse {}: {error}", path.display()))?;
    Ok(document
        .get(SENTINEL_KEY)
        .and_then(|value| value.get("keep"))
        == Some(&json!(SENTINEL_VALUE)))
}

fn eligible_for_activation(game: &GameInstallation, entry: &ModEntry) -> bool {
    match loadfile::format_for_game(game) {
        LoadFileKind::DlcLoadV0 => {
            !entry.unregistered
                && entry.id.len() > 4
                && entry.id.to_ascii_lowercase().starts_with("mod/")
                && entry.id.to_ascii_lowercase().ends_with(".mod")
        }
        LoadFileKind::ContentLoadV1 => entry
            .archive_path
            .as_ref()
            .is_some_and(|path| path.exists()),
        LoadFileKind::ContentLoadV1_1 => {
            entry.path.as_ref().is_some_and(|path| path.exists())
                || entry
                    .archive_path
                    .as_ref()
                    .is_some_and(|path| path.exists())
        }
        LoadFileKind::PlaysetConfigV1 => {
            entry.workshop_id.is_some()
                || ["pdx:", "pdx_mods:", "pdx/", "pdx_mods/"]
                    .iter()
                    .any(|prefix| entry.id.to_ascii_lowercase().starts_with(prefix))
        }
        LoadFileKind::PlaysetsJsonV1 => {
            entry.path.as_ref().is_some_and(|path| path.exists())
                || entry
                    .archive_path
                    .as_ref()
                    .is_some_and(|path| path.exists())
        }
    }
}

fn pick_mods(game: &GameInstallation, rows: &[ModEntry]) -> (Option<ModEntry>, Option<ModEntry>) {
    let eligible: Vec<&ModEntry> = rows
        .iter()
        .filter(|entry| eligible_for_activation(game, entry))
        .collect();
    let primary = eligible
        .iter()
        .copied()
        .find(|entry| !entry.enabled)
        .or_else(|| eligible.first().copied())
        .cloned();
    let secondary = primary.as_ref().and_then(|selected| {
        eligible
            .iter()
            .copied()
            .find(|entry| entry.id != selected.id && entry.enabled)
            .or_else(|| {
                eligible
                    .iter()
                    .copied()
                    .find(|entry| entry.id != selected.id)
            })
            .cloned()
    });
    (primary, secondary)
}

fn copied_game(real: &GameInstallation, root: &Path) -> io::Result<GameInstallation> {
    let user = root.join("user");
    let mod_root = root.join("mod");
    let dlc_root = root.join("dlc");
    let install_root = root.join("install");
    fs::create_dir_all(&user)?;
    fs::create_dir_all(&mod_root)?;
    fs::create_dir_all(&dlc_root)?;
    fs::create_dir_all(&install_root)?;
    copy_tree(&real.mod_path, &mod_root)?;
    let real_settings = &real.launcher_settings_path;
    let launcher_settings_path = root.join("launcher-settings.json");
    if copy_file(real_settings, &launcher_settings_path)? {
        // The copied path is intentional; only its existence is retained.
    }
    let exe_path = install_root.join("not-launched.exe");
    if real.exe_path.is_file() {
        // Never point the isolated copy at a real executable, even though this
        // acceptance test never calls launch APIs.
        let _ = fs::write(&exe_path, b"PDXNEXT_REAL_COPY_ACCEPTANCE_DO_NOT_LAUNCH");
    }
    let mut copy = real.clone();
    copy.user_data_dir = user;
    copy.mod_path = mod_root;
    copy.dlc_path = dlc_root;
    copy.install_root = install_root;
    copy.launcher_settings_path = launcher_settings_path;
    copy.exe_path = exe_path;
    copy.discovery_source = format!("{} (isolated copy)", real.discovery_source);
    copy_dlc_descriptors(real, &copy.dlc_path)?;
    let real_load = loadfile::load_file_path(real);
    let copy_load = loadfile::load_file_path(&copy);
    let _ = copy_file(&real_load, &copy_load)?;
    Ok(copy)
}

fn directory_file_count(path: &Path) -> usize {
    fn visit(path: &Path, count: &mut usize) {
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                visit(&entry.path(), count);
            } else if kind.is_file() {
                *count += 1;
            }
        }
    }
    let mut count = 0;
    visit(path, &mut count);
    count
}

fn test_full_game(real: &GameInstallation, temp: &TempRoot) -> Value {
    let root = temp.path.join(&real.id);
    let mut errors = Vec::new();
    let source_load = loadfile::load_file_path(real);
    let source_hash_before = sha256_optional(&source_load);
    let source_existed_before = source_load.is_file();

    let copy = match copied_game(real, &root) {
        Ok(copy) => copy,
        Err(error) => {
            return json!({
                "gameId": real.id,
                "displayName": real.display_name,
                "ok": false,
                "errors": [format!("copy setup failed: {error}")],
            });
        }
    };
    let copy_load = loadfile::load_file_path(&copy);
    if let Err(error) = write_sentinel_load_file(&copy_load) {
        errors.push(format!("prepare sentinel: {error}"));
    }
    let format_kind = loadfile::format_for_game(&copy);
    let format_label = format_kind.format_label().to_string();
    let copied_mod_files = directory_file_count(&copy.mod_path);
    let copied_dlc_files = directory_file_count(&copy.dlc_path);

    let rows = match mods::scan_mods(&copy, &[]) {
        Ok(rows) => rows,
        Err(error) => {
            errors.push(format!("scan copied mods: {error:?}"));
            Vec::new()
        }
    };
    let (primary, secondary) = pick_mods(&copy, &rows);
    let data_root = root.join("app-data");
    let service = PlaySetService::new(&data_root);
    let mut playset_report = json!({
        "attempted": false,
        "scanCount": rows.len(),
        "format": format_label,
    });
    if let Some(primary) = primary.as_ref() {
        let result = (|| -> Result<Value, String> {
            let playset = service
                .create(&copy.id, "PdxNext real-copy QA")
                .map_err(|error| format!("create playset: {error:?}"))?;
            let mut ids = vec![primary.id.clone()];
            if let Some(secondary) = secondary.as_ref() {
                ids.push(secondary.id.clone());
            }
            service
                .add_mods(&playset.id, &ids)
                .map_err(|error| format!("add mods: {error:?}"))?;
            service
                .set_mod_enabled(&playset.id, &primary.id, true)
                .map_err(|error| format!("enable primary: {error:?}"))?;
            if let Some(secondary) = secondary.as_ref() {
                service
                    .set_mod_enabled(&playset.id, &secondary.id, false)
                    .map_err(|error| format!("disable secondary: {error:?}"))?;
            }
            service
                .activate(&playset.id, &copy, &rows)
                .map_err(|error| format!("activate: {error:?}"))?;

            let reopened_service = PlaySetService::new(&data_root);
            let active = reopened_service
                .get_active_for_game(&copy.id)
                .map_err(|error| format!("reopen active playset: {error:?}"))?
                .ok_or_else(|| "active playset missing after reopen".to_string())?;
            let active_primary = active
                .mods
                .iter()
                .find(|item| item.mod_id == primary.id)
                .ok_or_else(|| "primary mod missing in reopened playset".to_string())?;
            let active_secondary = secondary.as_ref().map(|selected| {
                active
                    .mods
                    .iter()
                    .find(|item| item.mod_id == selected.id)
                    .map(|item| item.enabled)
            });

            let reopened_rows =
                mods::scan_mods(&copy, &[]).map_err(|error| format!("rescan mods: {error:?}"))?;
            let primary_enabled = reopened_rows
                .iter()
                .find(|entry| entry.id == primary.id)
                .map(|entry| entry.enabled);
            let secondary_enabled = secondary.as_ref().and_then(|selected| {
                reopened_rows
                    .iter()
                    .find(|entry| entry.id == selected.id)
                    .map(|entry| entry.enabled)
            });
            let sentinel_ok = sentinel_preserved(&copy_load)
                .map_err(|error| format!("sentinel check: {error}"))?;
            let reopened_active = reopened_service
                .get(&active.id)
                .map_err(|error| format!("reopen playset by id: {error:?}"))?
                .active;

            let mut issues = Vec::new();
            if !reopened_active {
                issues.push("playset is not active after reopen".to_string());
            }
            if !active_primary.enabled {
                issues.push("primary mod is disabled in persisted playset".to_string());
            }
            if active_secondary == Some(Some(true)) {
                issues.push("secondary mod is enabled in persisted playset".to_string());
            }
            if primary_enabled != Some(true) {
                issues.push(format!(
                    "primary mod load-file readback expected true, got {primary_enabled:?}"
                ));
            }
            if secondary.is_some() && secondary_enabled != Some(false) {
                issues.push(format!(
                    "secondary mod load-file readback expected false, got {secondary_enabled:?}"
                ));
            }
            if !sentinel_ok {
                issues.push("unrelated sentinel key was not preserved".to_string());
            }
            if !issues.is_empty() {
                return Err(issues.join("; "));
            }
            Ok(json!({
                "attempted": true,
                "scanCount": rows.len(),
                "format": format_label,
                "playsetId": playset.id,
                "primaryMod": { "id": primary.id, "name": primary.name, "readbackEnabled": primary_enabled },
                "secondaryMod": secondary.as_ref().map(|entry| json!({
                    "id": entry.id,
                    "name": entry.name,
                    "readbackEnabled": secondary_enabled,
                })),
                "reopenedActive": reopened_active,
                "sentinelPreserved": sentinel_ok,
                "loadFile": copy_load,
            }))
        })();
        match result {
            Ok(report) => playset_report = report,
            Err(error) => {
                playset_report = json!({
                    "attempted": true,
                    "scanCount": rows.len(),
                    "format": format_label,
                    "ok": false,
                    "error": error,
                });
                errors.push(error);
            }
        }
    } else {
        errors.push("no eligible mod found for activation".to_string());
    }

    let dlc_entries_before = match dlc::scan_dlc(&copy) {
        Ok(entries) => entries,
        Err(error) => {
            errors.push(format!("scan copied DLC: {error:?}"));
            Vec::new()
        }
    };
    let mut dlc_report = json!({
        "attempted": false,
        "scanned": dlc_entries_before.len(),
        "manageable": dlc_entries_before.iter().filter(|entry| entry.manageable).count(),
    });
    if let Some(target) = dlc_entries_before.iter().find(|entry| entry.manageable) {
        let desired = !target.enabled;
        let result = (|| -> Result<Value, String> {
            set_dlc_enabled(&copy, &target.id, desired)
                .map_err(|error| format!("toggle DLC {} -> {}: {error:?}", target.id, desired))?;
            let reopened =
                dlc::scan_dlc(&copy).map_err(|error| format!("rescan DLC: {error:?}"))?;
            let after = reopened
                .iter()
                .find(|entry| entry.id.eq_ignore_ascii_case(&target.id))
                .ok_or_else(|| format!("DLC {} missing after reopen", target.id))?;
            let sentinel_ok = sentinel_preserved(&copy_load)
                .map_err(|error| format!("DLC sentinel check: {error}"))?;
            let mut issues = Vec::new();
            if after.enabled != desired {
                issues.push(format!(
                    "DLC readback expected {desired}, got {}",
                    after.enabled
                ));
            }
            if !sentinel_ok {
                issues.push("DLC toggle did not preserve sentinel".to_string());
            }
            if !issues.is_empty() {
                return Err(issues.join("; "));
            }
            Ok(json!({
                "attempted": true,
                "scanned": dlc_entries_before.len(),
                "manageable": dlc_entries_before.iter().filter(|entry| entry.manageable).count(),
                "dlcId": target.id,
                "format": format_label,
                "before": target.enabled,
                "desired": desired,
                "afterReopen": after.enabled,
                "sentinelPreserved": sentinel_ok,
            }))
        })();
        match result {
            Ok(report) => dlc_report = report,
            Err(error) => {
                dlc_report = json!({
                    "attempted": true,
                    "scanned": dlc_entries_before.len(),
                    "error": error,
                });
                errors.push(error);
            }
        }
    } else if copy.id != "cities_skylines_2" {
        errors.push("no manageable DLC entry was found".to_string());
    } else {
        dlc_report["note"] = json!("CS2 DLC ownership is Steam-side; no local DLC descriptors");
    }

    let source_hash_after = sha256_optional(&source_load);
    let source_existed_after = source_load.is_file();
    let source_unchanged =
        source_existed_before == source_existed_after && source_hash_before == source_hash_after;
    if !source_unchanged {
        errors.push("source load file changed during isolated acceptance".to_string());
    }
    let ok = errors.is_empty();
    json!({
        "gameId": real.id,
        "displayName": real.display_name,
        "ok": ok,
        "format": format_label,
        "support": real.support.label_zh(),
        "sourceLoadPath": source_load,
        "sourceLoadExisted": source_existed_before,
        "sourceLoadSha256Before": source_hash_before,
        "sourceLoadSha256After": source_hash_after,
        "sourceUnchanged": source_unchanged,
        "isolatedCopy": {
            "root": root,
            "modFilesCopied": copied_mod_files,
            "dlcDescriptorFilesCopied": copied_dlc_files,
            "modCount": rows.len(),
        },
        "playset": playset_report,
        "dlc": dlc_report,
        "errors": errors,
    })
}

fn test_cities1_native(real: &GameInstallation, temp: &TempRoot) -> Value {
    let root = temp.path.join(&real.id);
    let mut errors = Vec::new();
    let source_state = pdxnext_rust::mods::cities1::state_path(real);
    let source_hash_before = sha256_optional(&source_state);
    let copy = match copied_game(real, &root) {
        Ok(copy) => copy,
        Err(error) => {
            return json!({
                "gameId": real.id,
                "displayName": real.display_name,
                "ok": false,
                "format": "cities_skylines_cgsf",
                "errors": [format!("copy setup failed: {error}")],
            });
        }
    };
    let copy_state = pdxnext_rust::mods::cities1::state_path(&copy);
    let inventory = match pdxnext_rust::mods::cities1::discover_inventory_with_libraries(&copy, &[], &[]) {
        Ok(value) => value,
        Err(error) => {
            errors.push(format!("inventory: {error}"));
            pdxnext_rust::mods::cities1::Inventory::default()
        }
    };
    let source_hash_after = sha256_optional(&source_state);
    if source_hash_before != source_hash_after {
        errors.push("cities1 source userGameState.cgs changed".to_string());
    }
    let sentinel = b"CGSF\x03\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00";
    if !copy_state.exists() {
        if let Err(error) = std::fs::write(&copy_state, sentinel) {
            errors.push(format!("prepare sentinel: {error}"));
        }
    }
    let before = std::fs::read(&copy_state).ok();
    let attempt = (|| -> Result<(bool, Option<String>, Option<String>), String> {
        if inventory.packages.is_empty() {
            return Ok((false, None, Some("no cities1 packages in isolated copy".to_string())));
        }
        let target = inventory
            .packages
            .iter()
            .find(|package| package.plugin_key.is_some() && !package.locked && package.conflict.is_none())
            .or_else(|| inventory.packages.iter().find(|package| package.enabled.is_some()))
            .ok_or_else(|| "no togglable cities1 package".to_string())?;
        let enabled = !target.enabled.unwrap_or(false);
        match pdxnext_rust::mods::cities1::direct_save_enabled_with_probe(
            &copy,
            &target.id,
            enabled,
            &[],
            &root.join("app-data"),
            &|| Ok(false),
        ) {
            Ok(_) => Ok((false, None, None)),
            Err(error) => Ok((true, Some(format!("{:?}", error.kind)), Some(error.message))),
        }
    })();
    let mut rejected = false;
    let mut rejection_kind = None;
    let mut rejection_message = None;
    match attempt {
        Ok((value, kind, message)) => {
            rejected = value;
            rejection_kind = kind;
            rejection_message = message;
        }
        Err(error) => errors.push(error),
    }
    let after = std::fs::read(&copy_state).ok();
    let source_unchanged = source_hash_before == source_hash_after;
    json!({
        "gameId": real.id,
        "displayName": real.display_name,
        "ok": errors.is_empty(),
        "format": "cities_skylines_cgsf",
        "support": real.support.label_zh(),
        "capabilities": {
            "playsets": copy.capabilities.playsets,
            "modLibrary": copy.capabilities.mod_library,
            "dlc": copy.capabilities.dlc,
        },
        "sourceLoadPath": source_state,
        "sourceUnchanged": source_unchanged,
        "isolatedLoadPath": copy_state,
        "packages": inventory.packages.len(),
        "writeRejected": rejected,
        "rejectionKind": rejection_kind,
        "rejectionMessage": rejection_message,
        "isolatedStateChanged": before != after,
        "errors": errors,
    })
}

fn test_launch_only(real: &GameInstallation, temp: &TempRoot) -> Value {
    let root = temp.path.join(&real.id);
    let mut errors = Vec::new();
    let source_load = loadfile::load_file_path(real);
    let source_hash_before = sha256_optional(&source_load);
    let copy = match copied_game(real, &root) {
        Ok(copy) => copy,
        Err(error) => {
            return json!({
                "gameId": real.id,
                "displayName": real.display_name,
                "ok": false,
                "errors": [format!("copy setup failed: {error}")],
            });
        }
    };
    let copy_load = loadfile::load_file_path(&copy);
    let load_existed_before = copy_load.exists();
    if let Err(error) = write_sentinel_load_file(&copy_load) {
        errors.push(format!("prepare sentinel: {error}"));
    }
    let capabilities_ok =
        !copy.capabilities.playsets && !copy.capabilities.mod_library && !copy.capabilities.dlc;
    if !capabilities_ok {
        errors.push("launch-only capabilities unexpectedly include write domains".to_string());
    }
    let service = PlaySetService::new(root.join("app-data"));
    let attempt = (|| -> Result<(bool, Option<String>, Option<String>), String> {
        let playset = service
            .create(&copy.id, "Launch-only refusal QA")
            .map_err(|error| format!("create refusal probe: {error:?}"))?;
        match service.activate(&playset.id, &copy, &[]) {
            Err(error) => Ok((true, Some(format!("{:?}", error.kind)), Some(error.message))),
            Ok(_) => Ok((false, None, None)),
        }
    })();
    let mut rejected = false;
    let mut rejection_kind = None;
    let mut rejection_message = None;
    match attempt {
        Ok((value, kind, message)) => {
            rejected = value;
            rejection_kind = kind;
            rejection_message = message;
            if !rejected {
                errors.push("launch-only game activation unexpectedly succeeded".to_string());
            } else if rejection_kind.as_deref() == Some("Unsupported") {
                // Expected error class; other clear errors are retained in evidence.
            }
        }
        Err(error) => errors.push(error),
    }
    let sentinel_after = sentinel_preserved(&copy_load).unwrap_or(false);
    let source_hash_after = sha256_optional(&source_load);
    let source_unchanged = source_hash_before == source_hash_after;
    if !source_unchanged {
        errors.push("launch-only source load file changed".to_string());
    }
    json!({
        "gameId": real.id,
        "displayName": real.display_name,
        "ok": errors.is_empty(),
        "support": real.support.label_zh(),
        "capabilities": {
            "playsets": copy.capabilities.playsets,
            "modLibrary": copy.capabilities.mod_library,
            "dlc": copy.capabilities.dlc,
        },
        "sourceLoadPath": source_load,
        "sourceUnchanged": source_unchanged,
        "isolatedLoadPath": copy_load,
        "isolatedLoadExistedBefore": load_existed_before,
        "writeRejected": rejected,
        "rejectionKind": rejection_kind,
        "rejectionMessage": rejection_message,
        "sentinelPreserved": sentinel_after,
        "errors": errors,
    })
}

#[test]
#[ignore = "reads real installed games read-only and writes only isolated copies"]
fn real_copy_write_readback_and_launch_only_refusal() {
    let output_path = env::var_os("PDXNEXT_REAL_COPY_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("evidence/qa/real-copy-write.json"));
    let temp = TempRoot::new().expect("create isolated temp root");
    let discovered = games::discover_games().expect("discover local games");
    let mut result_rows = Vec::new();
    let mut failures = Vec::new();
    let mut formats = BTreeSet::new();
    let mut launch_only_rejected = None;

    for required in REQUIRED_GAMES {
        let Some(real) = discovered
            .iter()
            .find(|game| game.id.eq_ignore_ascii_case(required))
        else {
            let row = json!({
                "gameId": required,
                "ok": false,
                "errors": ["game was not discovered on this machine"],
            });
            failures.push(format!("{required}: not discovered"));
            result_rows.push(row);
            continue;
        };
        if real.id.eq_ignore_ascii_case("cities_skylines") {
            let row = test_cities1_native(real, &temp);
            if row.get("ok").and_then(Value::as_bool) != Some(true) {
                let detail = row.get("errors").cloned().unwrap_or_else(|| json!([]));
                failures.push(format!("{required}: {detail}"));
            }
            result_rows.push(row);
            continue;
        }
        let row = if real.support == pdxnext_rust::contracts::SupportLevel::LaunchOnly
        {
            let row = test_launch_only(real, &temp);
            launch_only_rejected = row.get("writeRejected").and_then(Value::as_bool);
            row
        } else {
            let row = test_full_game(real, &temp);
            if let Some(format) = row.get("format").and_then(Value::as_str) {
                if row
                    .get("dlc")
                    .and_then(|dlc| dlc.get("attempted"))
                    .and_then(Value::as_bool)
                    == Some(true)
                {
                    formats.insert(format.to_string());
                }
            }
            row
        };
        if row.get("ok").and_then(Value::as_bool) != Some(true) {
            let detail = row.get("errors").cloned().unwrap_or_else(|| json!([]));
            failures.push(format!("{required}: {}", detail));
        }
        result_rows.push(row);
    }
    if formats.len() < 2 {
        failures.push(format!(
            "expected DLC writes across at least two formats, exercised: {formats:?}"
        ));
    }
    if launch_only_rejected != Some(true) {
        failures.push("launch-only game write was not rejected".to_string());
    }
    let temp_path = temp.path.to_string_lossy().into_owned();
    let passed = result_rows
        .iter()
        .filter(|row| row.get("ok").and_then(Value::as_bool) == Some(true))
        .count();
    let report = json!({
        "schemaVersion": 1,
        "mode": "real-copy-write-readback",
        "capturedUtc": iso_now(),
        "sourcePolicy": "Original game/user files are read-only; all writes target isolated temporary copies.",
        "requiredGames": REQUIRED_GAMES,
        "discoveredGameIds": discovered.iter().map(|game| game.id.clone()).collect::<Vec<_>>(),
        "tempRoot": temp_path,
        "tempRootRemovedOnDrop": env::var_os("PDXNEXT_REAL_COPY_KEEP_TEMP").is_none(),
        "summary": {
            "required": REQUIRED_GAMES.len(),
            "executed": result_rows.len(),
            "passed": passed,
            "failed": failures.len(),
            "dlcFormatsExercised": formats.iter().collect::<Vec<_>>(),
            "launchOnlyWriteRejected": launch_only_rejected,
            "ok": failures.is_empty(),
        },
        "failures": failures,
        "games": result_rows,
    });
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent).expect("create output directory");
    }
    let mut text = serde_json::to_string_pretty(&report).expect("serialize report");
    text.push('\n');
    fs::write(&output_path, text).expect("write report");
    eprintln!("REAL_COPY_WRITE_REPORT={}", output_path.display());
    assert!(
        failures.is_empty(),
        "real-copy acceptance failed: {}",
        failures.join(" | ")
    );
}
