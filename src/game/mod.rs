//! HOI4 user-directory discovery and `dlc_load.json` read/write.
//!
//! File ownership: game workstream (`src/game/**`).
//!
//! Contract (locked in [`crate::model`]):
//! - [`load`]: scan `<user_dir>/mod/*.mod`, read `dlc_load.json`.
//! - [`set_enabled`]: toggle one mod, verify revision, write atomically, re-read.
//! - [`ensure_demo_user_dir`]: initialize the independent demo directory (mods + config).
//! - All I/O is synchronous; callers schedule it on a background thread.

mod descriptor;
mod windows_atomic;

use crate::model::{GameError, ModId, ModRow, Revision, Snapshot};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const CONFIG_NAME: &str = "dlc_load.json";
const ENABLED_KEY: &str = "enabled_mods";

/// Demo fixture: deterministic, readable, idempotent. Restart does not reset edits.
const DEMO_MODS: &[(&str, &str)] = &[
    ("ugc_1001.mod", "Expanded Shipyards"),
    ("ugc_2002.mod", "更好的界面 · Better UI"),
    ("historical-focus.mod", "Historical Focuses"),
    ("quality-of-life.mod", "Quality of Life"),
    ("broken-descriptor.mod", ""),
];
const DEMO_ENABLED: &[&str] = &["mod/ugc_1001.mod", "mod/historical-focus.mod"];

pub fn load(user_dir: &Path) -> Result<Snapshot, GameError> {
    let metadata = fs::metadata(user_dir).map_err(|error| path_error(user_dir, &error))?;
    if !metadata.is_dir() {
        return Err(path_error(
            user_dir,
            &io::Error::new(io::ErrorKind::InvalidInput, "不是目录"),
        ));
    }

    let config_path = user_dir.join(CONFIG_NAME);
    let raw_config = match fs::read(&config_path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(path_error(&config_path, &error)),
    };
    let revision = Revision::from_bytes(raw_config.as_deref());
    let (enabled, warnings) = parse_enabled(raw_config.as_deref(), &config_path)?;

    let mod_dir = user_dir.join("mod");
    let mut rows = Vec::new();
    let mut warnings = warnings;
    match fs::read_dir(&mod_dir) {
        Ok(entries) => {
            let mut paths = Vec::new();
            for entry in entries {
                let entry = entry.map_err(|error| path_error(&mod_dir, &error))?;
                let path = entry.path();
                let is_descriptor = path
                    .file_name()
                    .and_then(OsStr::to_str)
                    .map(|name| name.to_ascii_lowercase().ends_with(".mod"))
                    .unwrap_or(false);
                let is_file = entry
                    .file_type()
                    .map(|kind| kind.is_file())
                    .unwrap_or(false);
                if is_descriptor && is_file {
                    paths.push(path);
                }
            }
            paths.sort();
            for path in paths {
                let id = path
                    .file_name()
                    .and_then(OsStr::to_str)
                    .map(|name| ModId::new(format!("mod/{name}")))
                    .ok_or_else(|| {
                        path_error(
                            &path,
                            &io::Error::new(io::ErrorKind::InvalidData, "文件名不是 UTF-8"),
                        )
                    })?;
                match descriptor::display_name(&path) {
                    Ok(title) => rows.push(ModRow {
                        id: id.clone(),
                        title,
                        enabled: enabled.contains(&id),
                        descriptor_path: path,
                        problem: None,
                    }),
                    Err(error) => {
                        warnings.push(format!("{}: {error}", id.as_str()));
                        let file_title = path
                            .file_name()
                            .and_then(OsStr::to_str)
                            .unwrap_or(id.as_str())
                            .to_string();
                        rows.push(ModRow {
                            id: id.clone(),
                            title: file_title,
                            enabled: enabled.contains(&id),
                            descriptor_path: path,
                            problem: Some("描述符解析失败，显示文件名".to_string()),
                        });
                    }
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // A user dir with no `mod` directory is valid; there is simply nothing to show.
        }
        Err(error) => return Err(path_error(&mod_dir, &error)),
    }

    for enabled_id in &enabled {
        if !rows.iter().any(|row| &row.id == enabled_id) {
            warnings.push(format!("配置引用了未安装的 Mod: {enabled_id}"));
        }
    }

    Ok(Snapshot {
        user_dir: user_dir.to_path_buf(),
        config_path,
        rows,
        revision,
        read_only: raw_config.is_none(),
        warnings,
    })
}

pub fn set_enabled(
    user_dir: &Path,
    id: &ModId,
    enabled: bool,
    expected_revision: Revision,
) -> Result<Snapshot, GameError> {
    let current = load(user_dir)?;
    if !current.rows.iter().any(|row| &row.id == id) {
        return Err(GameError::UnknownMod { id: id.clone() });
    }
    if current.revision != expected_revision {
        return Err(GameError::Conflict {
            path: current.config_path.clone(),
        });
    }
    if current.read_only {
        return Err(GameError::SaveFailed {
            path: current.config_path.clone(),
            message: "缺少 dlc_load.json，已按只读模式加载；未写入".to_string(),
        });
    }
    if current
        .rows
        .iter()
        .find(|row| &row.id == id)
        .unwrap()
        .enabled
        == enabled
    {
        return Ok(current);
    }

    let raw =
        fs::read(&current.config_path).map_err(|error| path_error(&current.config_path, &error))?;
    if Revision::from_bytes(Some(&raw)) != expected_revision {
        return Err(GameError::Conflict {
            path: current.config_path.clone(),
        });
    }

    let mut value: serde_json::Value =
        serde_json::from_slice(&raw).map_err(|error| GameError::InvalidConfig {
            path: current.config_path.clone(),
            message: error.to_string(),
        })?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| GameError::InvalidConfig {
            path: current.config_path.clone(),
            message: "顶层必须是 JSON 对象".to_string(),
        })?;
    let entries = object
        .get_mut(ENABLED_KEY)
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| GameError::InvalidConfig {
            path: current.config_path.clone(),
            message: "enabled_mods 必须是字符串数组".to_string(),
        })?;
    let wanted = serde_json::Value::String(id.as_str().to_string());
    let matches_target = |entry: &serde_json::Value| {
        entry
            .as_str()
            .map(|text| equivalent_mod_id(text, id.as_str()))
            .unwrap_or(false)
    };
    let existing = entries.iter().position(matches_target);
    match (enabled, existing.is_some()) {
        (true, false) => entries.push(wanted),
        (false, true) => {
            entries.retain(|entry| !matches_target(entry));
        }
        _ => return Ok(current),
    }

    let mut serialized =
        serde_json::to_vec_pretty(&value).map_err(|error| GameError::SaveFailed {
            path: current.config_path.clone(),
            message: error.to_string(),
        })?;
    serialized.push(b'\n');

    let staged = staged_path(&current.config_path);
    write_and_replace(
        &staged,
        &current.config_path,
        &serialized,
        &expected_revision,
    )?;
    load(user_dir)
}

pub fn ensure_demo_user_dir(user_dir: &Path) -> Result<(), GameError> {
    let mod_dir = user_dir.join("mod");
    fs::create_dir_all(&mod_dir).map_err(|error| path_error(&mod_dir, &error))?;
    for (file_name, title) in DEMO_MODS {
        let path = mod_dir.join(file_name);
        if path.exists() {
            continue;
        }
        let content = if title.is_empty() {
            format!("name=\"\"\nversion=\"1.0\"\npath=\"mod/{}\"\n", file_name)
        } else {
            format!(
                "# demo descriptor\nname=\"{title}\"\nversion=\"1.0\"\nsupported_version=\"1.16.*\"\npath=\"mod/{file_name}\"\n"
            )
        };
        fs::write(&path, content).map_err(|error| path_error(&path, &error))?;
    }

    let config_path = user_dir.join(CONFIG_NAME);
    if config_path.exists() {
        return Ok(());
    }
    let mut config = serde_json::Map::new();
    config.insert(
        ENABLED_KEY.to_string(),
        serde_json::Value::Array(
            DEMO_ENABLED
                .iter()
                .map(|id| serde_json::Value::String((*id).to_string()))
                .collect(),
        ),
    );
    config.insert(
        "last_played".to_string(),
        serde_json::Value::String("2026-12-18".to_string()),
    );
    config.insert(
        "display_dlc_load".to_string(),
        serde_json::Value::Bool(true),
    );
    let mut bytes =
        serde_json::to_vec_pretty(&serde_json::Value::Object(config)).map_err(|error| {
            GameError::SaveFailed {
                path: config_path.clone(),
                message: error.to_string(),
            }
        })?;
    bytes.push(b'\n');
    let staged = staged_path(&config_path);
    write_and_replace(&staged, &config_path, &bytes, &Revision::default())
}

fn write_and_replace(
    staged: &Path,
    target: &Path,
    bytes: &[u8],
    expected: &Revision,
) -> Result<(), GameError> {
    let mut file = File::create(staged).map_err(|error| {
        cleanup(staged);
        save_error(target, &error)
    })?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        cleanup(staged);
        return Err(save_error(target, &error));
    }
    drop(file);

    let current = fs::read(target).ok();
    if Revision::from_bytes(current.as_deref()) != *expected {
        cleanup(staged);
        return Err(GameError::Conflict {
            path: target.to_path_buf(),
        });
    }
    if let Err(error) = windows_atomic::replace_file(staged, target) {
        cleanup(staged);
        return Err(save_error(target, &error));
    }
    Ok(())
}

fn staged_path(target: &Path) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let name = format!(
        ".{}.{}-{}.tmp",
        target
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or("config"),
        std::process::id(),
        stamp
    );
    target.with_file_name(name)
}

fn cleanup(path: &Path) {
    let _ = fs::remove_file(path);
}

fn parse_enabled(
    raw: Option<&[u8]>,
    config_path: &Path,
) -> Result<(BTreeSet<ModId>, Vec<String>), GameError> {
    let Some(raw) = raw else {
        return Ok((BTreeSet::new(), Vec::new()));
    };
    let value: serde_json::Value =
        serde_json::from_slice(raw).map_err(|error| GameError::InvalidConfig {
            path: config_path.to_path_buf(),
            message: format!("JSON 解析失败: {error}"),
        })?;
    let object = value.as_object().ok_or_else(|| GameError::InvalidConfig {
        path: config_path.to_path_buf(),
        message: "顶层必须是 JSON 对象".to_string(),
    })?;
    let Some(entries) = object.get(ENABLED_KEY) else {
        return Ok((
            BTreeSet::new(),
            vec!["dlc_load.json 缺少 enabled_mods，按空列表只读加载".to_string()],
        ));
    };
    let array = entries.as_array().ok_or_else(|| GameError::InvalidConfig {
        path: config_path.to_path_buf(),
        message: "enabled_mods 必须是字符串数组".to_string(),
    })?;
    let mut enabled = BTreeSet::new();
    let mut warnings = Vec::new();
    for entry in array {
        match entry.as_str() {
            Some(text) => {
                enabled.insert(ModId::new(canonical_mod_id(text)));
            }
            None => warnings.push("enabled_mods 含非字符串项，已忽略".to_string()),
        }
    }
    Ok((enabled, warnings))
}

fn path_error(path: &Path, error: &io::Error) -> GameError {
    GameError::Path {
        path: path.to_path_buf(),
        message: error.to_string(),
    }
}

fn save_error(path: &Path, error: &io::Error) -> GameError {
    GameError::SaveFailed {
        path: path.to_path_buf(),
        message: error.to_string(),
    }
}

/// Config entries are conventionally `mod/<file>.mod`; accept a bare
/// `<file>.mod` spelling as equivalent while keeping new writes canonical.
fn canonical_mod_id(text: &str) -> String {
    if text.contains('/') || text.contains('\\') {
        text.to_string()
    } else if text.to_ascii_lowercase().ends_with(".mod") {
        format!("mod/{text}")
    } else {
        text.to_string()
    }
}

fn equivalent_mod_id(entry: &str, canonical_id: &str) -> bool {
    entry == canonical_id || canonical_mod_id(entry) == canonical_mod_id(canonical_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("pdxnext-game-{name}-{stamp}"));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn demo_load_toggle_and_read_back() {
        let dir = temp_dir("toggle");
        ensure_demo_user_dir(&dir).unwrap();
        let first = load(&dir).unwrap();
        assert_eq!(first.rows.len(), 5);
        assert_eq!(first.enabled_count(), 2);
        assert!(!first.read_only);
        let id = ModId::new("mod/ugc_2002.mod");
        let second = set_enabled(&dir, &id, true, first.revision).unwrap();
        assert_eq!(second.enabled_count(), 3);
        let third = set_enabled(&dir, &id, false, second.revision).unwrap();
        assert_eq!(third.enabled_count(), 2);
        assert_eq!(load(&dir).unwrap().rows, third.rows);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn preserves_unknown_keys_and_entries() {
        let dir = temp_dir("preserve");
        fs::create_dir_all(dir.join("mod")).unwrap();
        fs::write(dir.join("mod").join("a.mod"), "name=\"A\"\n").unwrap();
        fs::write(
            dir.join(CONFIG_NAME),
            r#"{"enabled_mods":["mod/x.mod","mod/a.mod"],"other":{"keep":[1,2]}}"#,
        )
        .unwrap();
        let first = load(&dir).unwrap();
        let second = set_enabled(&dir, &ModId::new("mod/a.mod"), false, first.revision).unwrap();
        // x.mod is not installed, so it is preserved on disk but not counted as a row.
        assert_eq!(second.enabled_count(), 0);
        let text = fs::read_to_string(dir.join(CONFIG_NAME)).unwrap();
        assert!(text.contains("\"other\""));
        assert!(text.contains("\"mod/x.mod\""));
        assert!(!text.contains("\"mod/a.mod\""));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn malformed_config_is_untouched() {
        let dir = temp_dir("invalid");
        fs::create_dir_all(dir.join("mod")).unwrap();
        let bad = b"{\"enabled_mods\": [}";
        fs::write(dir.join(CONFIG_NAME), bad).unwrap();
        assert!(matches!(load(&dir), Err(GameError::InvalidConfig { .. })));
        assert_eq!(fs::read(dir.join(CONFIG_NAME)).unwrap(), bad);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn external_change_is_conflict() {
        let dir = temp_dir("conflict");
        ensure_demo_user_dir(&dir).unwrap();
        let first = load(&dir).unwrap();
        fs::write(dir.join(CONFIG_NAME), b"{\"enabled_mods\":[]}\n").unwrap();
        let result = set_enabled(&dir, &ModId::new("mod/ugc_1001.mod"), false, first.revision);
        assert!(matches!(result, Err(GameError::Conflict { .. })));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_config_is_read_only() {
        let dir = temp_dir("readonly");
        fs::create_dir_all(dir.join("mod")).unwrap();
        fs::write(dir.join("mod").join("a.mod"), "name=\"A\"\n").unwrap();
        let snapshot = load(&dir).unwrap();
        assert!(snapshot.read_only);
        assert_eq!(snapshot.rows.len(), 1);
        let result = set_enabled(&dir, &ModId::new("mod/a.mod"), true, snapshot.revision);
        assert!(matches!(result, Err(GameError::SaveFailed { .. })));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unknown_mod_is_rejected() {
        let dir = temp_dir("unknown");
        ensure_demo_user_dir(&dir).unwrap();
        let snapshot = load(&dir).unwrap();
        let result = set_enabled(
            &dir,
            &ModId::new("never-scanned.mod"),
            true,
            snapshot.revision,
        );
        assert!(matches!(result, Err(GameError::UnknownMod { .. })));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bare_spelling_is_equivalent_and_new_write_is_canonical() {
        let dir = temp_dir("bare");
        ensure_demo_user_dir(&dir).unwrap();
        fs::write(
            dir.join(CONFIG_NAME),
            r#"{"enabled_mods":["ugc_1001.mod"],"keep":true}"#,
        )
        .unwrap();
        let first = load(&dir).unwrap();
        assert!(
            first
                .rows
                .iter()
                .find(|row| row.id.as_str() == "mod/ugc_1001.mod")
                .unwrap()
                .enabled
        );
        assert!(
            first
                .rows
                .iter()
                .find(|row| row.id.as_str() == "mod/ugc_2002.mod")
                .unwrap()
                .enabled
                == false
        );
        let second =
            set_enabled(&dir, &ModId::new("mod/ugc_2002.mod"), true, first.revision).unwrap();
        assert!(
            second
                .rows
                .iter()
                .find(|row| row.id.as_str() == "mod/ugc_2002.mod")
                .unwrap()
                .enabled
        );
        let text = fs::read_to_string(dir.join(CONFIG_NAME)).unwrap();
        assert!(text.contains("\"mod/ugc_2002.mod\""));
        let third = set_enabled(
            &dir,
            &ModId::new("mod/ugc_1001.mod"),
            false,
            second.revision,
        )
        .unwrap();
        assert!(
            !third
                .rows
                .iter()
                .find(|row| row.id.as_str() == "mod/ugc_1001.mod")
                .unwrap()
                .enabled
        );
        let text = fs::read_to_string(dir.join(CONFIG_NAME)).unwrap();
        assert!(!text.contains("\"ugc_1001.mod\""));
        assert!(text.contains("\"keep\": true") || text.contains("\"keep\":true"));
        fs::remove_dir_all(dir).unwrap();
    }
}
