//! Read-only adapter for the official `launcher-v2.sqlite`.
//!
//! The official database belongs to Paradox's launcher and is **never
//! written** here: it is opened with `SQLITE_OPEN_READONLY` and only `SELECT`
//! statements run. Editing an official playset is copy-on-write into our own
//! store (`PlaySetRepo::import_official`).
//!
//! The official schema differs per game and launcher version (for example
//! Stellaris has no `playsets_dlcs` table, and `mods`/`playsets` column sets
//! vary). Every query therefore uses `SELECT *` and reads only columns that
//! actually exist.

use super::{now_ms, secret};
use crate::contracts::{AppError, AppResult, ErrorKind};
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags, Row};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Official database file name inside a game's data directory.
pub const OFFICIAL_DB_FILE: &str = "launcher-v2.sqlite";

/// Why a snapshot has no usable official data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfficialDbStatus {
    /// No `launcher-v2.sqlite` on disk.
    Missing,
    /// The file exists but cannot be opened/read.
    Unreadable,
    /// Opened, but the expected tables are absent.
    Empty,
    /// A complete snapshot was read.
    Ready,
}

impl OfficialDbStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Unreadable => "unreadable",
            Self::Empty => "empty",
            Self::Ready => "ready",
        }
    }

    pub fn from_str(value: &str) -> Self {
        match value {
            "missing" => Self::Missing,
            "unreadable" => Self::Unreadable,
            "empty" => Self::Empty,
            _ => Self::Ready,
        }
    }

    /// Whether the snapshot carries usable official content.
    pub fn is_ready(self) -> bool {
        self == Self::Ready
    }
}

/// One mod row from the official `mods` table.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficialMod {
    pub id: String,
    pub display_name: Option<String>,
    pub registry_id: Option<String>,
    pub steam_id: Option<String>,
    pub dir_path: Option<String>,
    pub archive_path: Option<String>,
}

/// One mod reference inside an official playset.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficialPlaySetMod {
    pub mod_id: String,
    pub enabled: bool,
    pub position: i64,
    /// False when `playsets_mods.modId` has no row in `mods`.
    pub present_in_mods: bool,
    pub display_name: Option<String>,
    pub registry_id: Option<String>,
    pub steam_id: Option<String>,
    pub dir_path: Option<String>,
    pub archive_path: Option<String>,
}

/// One DLC switch inside an official playset.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficialPlaySetDlc {
    pub dlc_id: String,
    pub enabled: bool,
}

/// One official playset with its ordered mods and DLC switches.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficialPlaySet {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub load_order: Option<i64>,
    pub created_at: Option<i64>,
    pub updated_at: Option<i64>,
    pub mods: Vec<OfficialPlaySetMod>,
    pub dlcs: Vec<OfficialPlaySetDlc>,
    /// Whether this game's official schema has `playsets_dlcs`.
    pub has_dlc_table: bool,
}

impl OfficialPlaySet {
    /// Stable fingerprint of this playset's content (not of the whole DB).
    pub fn fingerprint(&self) -> String {
        let mut mods: Vec<&OfficialPlaySetMod> = self.mods.iter().collect();
        mods.sort_by(|left, right| {
            left.position
                .cmp(&right.position)
                .then_with(|| left.mod_id.cmp(&right.mod_id))
        });
        let mut dlcs: Vec<&OfficialPlaySetDlc> = self.dlcs.iter().collect();
        dlcs.sort_by(|left, right| left.dlc_id.cmp(&right.dlc_id));
        let canonical = serde_json::json!({
            "id": self.id,
            "name": self.name,
            "active": self.active,
            "mods": mods
                .iter()
                .map(|entry| serde_json::json!([entry.mod_id, entry.enabled, entry.position]))
                .collect::<Vec<_>>(),
            "dlcs": dlcs
                .iter()
                .map(|entry| serde_json::json!([entry.dlc_id, entry.enabled]))
                .collect::<Vec<_>>(),
        });
        hash_json(&canonical)
    }
}

/// A mod reference that the official `mods` table does not know.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficialMissingMod {
    pub playset_id: String,
    pub mod_id: String,
    pub position: i64,
    pub enabled: bool,
}

/// Point-in-time, read-only view of one game's official launcher database.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficialSnapshot {
    pub game_id: String,
    pub path: PathBuf,
    pub status: OfficialDbStatus,
    pub error: Option<String>,
    pub fingerprint: String,
    pub captured_at: i64,
    pub playsets: Vec<OfficialPlaySet>,
    pub mods: Vec<OfficialMod>,
    pub missing_mods: Vec<OfficialMissingMod>,
}

impl Default for OfficialDbStatus {
    fn default() -> Self {
        Self::Missing
    }
}

impl OfficialSnapshot {
    /// Snapshot with no content (missing/unreadable/empty).
    pub fn unavailable(
        game_id: &str,
        path: PathBuf,
        status: OfficialDbStatus,
        error: Option<String>,
        captured_at: i64,
    ) -> Self {
        Self {
            game_id: game_id.to_string(),
            path,
            status,
            error,
            fingerprint: String::new(),
            captured_at,
            playsets: Vec::new(),
            mods: Vec::new(),
            missing_mods: Vec::new(),
        }
    }

    /// The playset marked active by the official launcher.
    pub fn active_playset(&self) -> Option<&OfficialPlaySet> {
        self.playsets.iter().find(|playset| playset.active)
    }

    /// One playset by its stable official id.
    pub fn playset(&self, id: &str) -> Option<&OfficialPlaySet> {
        self.playsets.iter().find(|playset| playset.id == id)
    }

    /// Fingerprint of one playset, or `None` when it is absent.
    pub fn playset_fingerprint(&self, id: &str) -> Option<String> {
        self.playset(id).map(OfficialPlaySet::fingerprint)
    }
}

/// Handle to one game's official database. Only read operations are exposed.
#[derive(Clone, Debug)]
pub struct OfficialDb {
    path: PathBuf,
}

impl OfficialDb {
    /// Bind to `<game_data_dir>/launcher-v2.sqlite`.
    pub fn for_game_data_dir(game_data_dir: impl AsRef<Path>) -> Self {
        Self {
            path: game_data_dir.as_ref().join(OFFICIAL_DB_FILE),
        }
    }

    /// Bind to an explicit path (tests / portable layouts).
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Official database path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Read a snapshot. A missing, locked or empty database is reported in
    /// [`OfficialSnapshot::status`] instead of being mistaken for "no items".
    pub fn snapshot(&self, game_id: &str) -> AppResult<OfficialSnapshot> {
        let captured_at = now_ms();
        if !self.path.is_file() {
            return Ok(OfficialSnapshot::unavailable(
                game_id,
                self.path.clone(),
                OfficialDbStatus::Missing,
                None,
                captured_at,
            ));
        }

        let connection = match Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        ) {
            Ok(connection) => connection,
            Err(error) => {
                return Ok(OfficialSnapshot::unavailable(
                    game_id,
                    self.path.clone(),
                    OfficialDbStatus::Unreadable,
                    Some(error.to_string()),
                    captured_at,
                ))
            }
        };
        let _ = connection.busy_timeout(std::time::Duration::from_millis(5_000));

        match read_snapshot(&connection, game_id, &self.path, captured_at) {
            Ok(snapshot) => Ok(snapshot),
            Err(error) => Ok(OfficialSnapshot::unavailable(
                game_id,
                self.path.clone(),
                OfficialDbStatus::Unreadable,
                Some(error.to_string()),
                captured_at,
            )),
        }
    }
}

fn read_snapshot(
    connection: &Connection,
    game_id: &str,
    path: &Path,
    captured_at: i64,
) -> Result<OfficialSnapshot, rusqlite::Error> {
    let tables = read_tables(connection)?;
    if !tables.contains("playsets") {
        return Ok(OfficialSnapshot::unavailable(
            game_id,
            path.to_path_buf(),
            OfficialDbStatus::Empty,
            Some("没有 playsets 表".to_string()),
            captured_at,
        ));
    }

    let mods = if tables.contains("mods") {
        read_mods(connection)?
    } else {
        Vec::new()
    };
    let mods_by_id: HashMap<&str, &OfficialMod> =
        mods.iter().map(|entry| (entry.id.as_str(), entry)).collect();

    let has_dlc_table = tables.contains("playsets_dlcs");
    let mods_by_playset = if tables.contains("playsets_mods") {
        read_playset_mods(connection, &mods_by_id)?
    } else {
        HashMap::new()
    };
    let dlcs_by_playset = if has_dlc_table {
        read_playset_dlcs(connection)?
    } else {
        HashMap::new()
    };

    let mut playsets = read_playsets(connection)?;
    for playset in &mut playsets {
        playset.mods = mods_by_playset
            .get(&playset.id)
            .cloned()
            .unwrap_or_default();
        playset.dlcs = dlcs_by_playset
            .get(&playset.id)
            .cloned()
            .unwrap_or_default();
        playset.has_dlc_table = has_dlc_table;
    }
    playsets.sort_by(|left, right| {
        left.load_order
            .unwrap_or(0)
            .cmp(&right.load_order.unwrap_or(0))
            .then_with(|| left.created_at.unwrap_or(0).cmp(&right.created_at.unwrap_or(0)))
            .then_with(|| left.id.cmp(&right.id))
    });

    let mut missing_mods = Vec::new();
    for playset in &playsets {
        for entry in &playset.mods {
            if !entry.present_in_mods {
                missing_mods.push(OfficialMissingMod {
                    playset_id: playset.id.clone(),
                    mod_id: entry.mod_id.clone(),
                    position: entry.position,
                    enabled: entry.enabled,
                });
            }
        }
    }

    let fingerprint = snapshot_fingerprint(game_id, &playsets, &mods);
    Ok(OfficialSnapshot {
        game_id: game_id.to_string(),
        path: path.to_path_buf(),
        status: OfficialDbStatus::Ready,
        error: None,
        fingerprint,
        captured_at,
        playsets,
        mods,
        missing_mods,
    })
}

fn read_tables(connection: &Connection) -> Result<HashSet<String>, rusqlite::Error> {
    let mut statement = connection
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    let mut tables = HashSet::new();
    for row in rows {
        tables.insert(row?);
    }
    Ok(tables)
}

type RowMap = HashMap<String, Value>;

fn read_rows(
    connection: &Connection,
    table: &str,
) -> Result<Vec<RowMap>, rusqlite::Error> {
    // Table names are constants chosen by this adapter, never user input.
    let mut statement = connection.prepare(&format!("SELECT * FROM {table}"))?;
    let columns: Vec<String> = statement
        .column_names()
        .map(str::to_string)
        .collect();
    let mut rows = statement.query([])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        result.push(map_row(row, &columns)?);
    }
    Ok(result)
}

fn map_row(row: &Row<'_>, columns: &[String]) -> Result<RowMap, rusqlite::Error> {
    let mut map = HashMap::with_capacity(columns.len());
    for (index, name) in columns.iter().enumerate() {
        map.insert(name.clone(), row.get::<_, Value>(index)?);
    }
    Ok(map)
}

fn read_playsets(connection: &Connection) -> Result<Vec<OfficialPlaySet>, rusqlite::Error> {
    let rows = read_rows(connection, "playsets")?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let id = text(&row, &["id"])?;
            Some(OfficialPlaySet {
                id,
                name: text(&row, &["name"]).unwrap_or_default(),
                active: integer(&row, &["isActive"]).unwrap_or(0) != 0,
                load_order: integer(&row, &["loadOrder"]),
                created_at: integer(&row, &["createdOn", "createdDate"]),
                updated_at: integer(&row, &["updatedOn", "timeUpdated"]),
                mods: Vec::new(),
                dlcs: Vec::new(),
                has_dlc_table: false,
            })
        })
        .collect())
}

fn read_mods(connection: &Connection) -> Result<Vec<OfficialMod>, rusqlite::Error> {
    let rows = read_rows(connection, "mods")?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let id = text(&row, &["id"])?;
            Some(OfficialMod {
                id,
                display_name: text(&row, &["displayName", "name"]),
                registry_id: text(&row, &["gameRegistryId"]),
                steam_id: text(&row, &["steamId", "remoteSteamId"]),
                dir_path: text(&row, &["dirPath", "repositoryPath"]),
                archive_path: text(&row, &["archivePath"]),
            })
        })
        .collect())
}

fn read_playset_mods(
    connection: &Connection,
    mods_by_id: &HashMap<&str, &OfficialMod>,
) -> Result<HashMap<String, Vec<OfficialPlaySetMod>>, rusqlite::Error> {
    let rows = read_rows(connection, "playsets_mods")?;
    let mut result: HashMap<String, Vec<OfficialPlaySetMod>> = HashMap::new();
    for row in rows {
        let Some(playset_id) = text(&row, &["playsetId", "playSetId"]) else {
            continue;
        };
        let mod_id = text(&row, &["modId"]).unwrap_or_default();
        let known = mods_by_id.get(mod_id.as_str());
        let entry = OfficialPlaySetMod {
            mod_id: mod_id.clone(),
            enabled: integer(&row, &["enabled"]).unwrap_or(1) != 0,
            position: integer(&row, &["position"]).unwrap_or(0),
            present_in_mods: known.is_some(),
            display_name: known.and_then(|module| module.display_name.clone()),
            registry_id: known.and_then(|module| module.registry_id.clone()),
            steam_id: known.and_then(|module| module.steam_id.clone()),
            dir_path: known.and_then(|module| module.dir_path.clone()),
            archive_path: known.and_then(|module| module.archive_path.clone()),
        };
        result.entry(playset_id).or_default().push(entry);
    }
    for mods in result.values_mut() {
        mods.sort_by(|left, right| {
            left.position
                .cmp(&right.position)
                .then_with(|| left.mod_id.cmp(&right.mod_id))
        });
    }
    Ok(result)
}

fn read_playset_dlcs(
    connection: &Connection,
) -> Result<HashMap<String, Vec<OfficialPlaySetDlc>>, rusqlite::Error> {
    let rows = read_rows(connection, "playsets_dlcs")?;
    let mut result: HashMap<String, Vec<OfficialPlaySetDlc>> = HashMap::new();
    for row in rows {
        let Some(playset_id) = text(&row, &["playsetId", "playSetId"]) else {
            continue;
        };
        let Some(dlc_id) = text(&row, &["dlcId"]) else {
            continue;
        };
        result.entry(playset_id).or_default().push(OfficialPlaySetDlc {
            dlc_id,
            enabled: integer(&row, &["enabled"]).unwrap_or(1) != 0,
        });
    }
    for dlcs in result.values_mut() {
        dlcs.sort_by(|left, right| left.dlc_id.cmp(&right.dlc_id));
    }
    Ok(result)
}

fn text(row: &RowMap, names: &[&str]) -> Option<String> {
    for name in names {
        match row.get(*name) {
            Some(Value::Text(value)) if !value.is_empty() => return Some(value.clone()),
            Some(Value::Integer(value)) => return Some(value.to_string()),
            _ => {}
        }
    }
    None
}

fn integer(row: &RowMap, names: &[&str]) -> Option<i64> {
    for name in names {
        match row.get(*name) {
            Some(Value::Integer(value)) => return Some(*value),
            Some(Value::Text(value)) => {
                if let Ok(parsed) = value.parse() {
                    return Some(parsed);
                }
            }
            _ => {}
        }
    }
    None
}

fn snapshot_fingerprint(game_id: &str, playsets: &[OfficialPlaySet], mods: &[OfficialMod]) -> String {
    let mut playsets: Vec<&OfficialPlaySet> = playsets.iter().collect();
    playsets.sort_by(|left, right| left.id.cmp(&right.id));
    let mut mods: Vec<&OfficialMod> = mods.iter().collect();
    mods.sort_by(|left, right| left.id.cmp(&right.id));
    let canonical = serde_json::json!({
        "game": game_id,
        "playsets": playsets
            .iter()
            .map(|playset| serde_json::json!({
                "id": playset.id,
                "name": playset.name,
                "active": playset.active,
                "load_order": playset.load_order,
                "mods": playset.mods
                    .iter()
                    .map(|entry| serde_json::json!([entry.mod_id, entry.enabled, entry.position]))
                    .collect::<Vec<_>>(),
                "dlcs": playset.dlcs
                    .iter()
                    .map(|entry| serde_json::json!([entry.dlc_id, entry.enabled]))
                    .collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>(),
        "mods": mods
            .iter()
            .map(|entry| serde_json::json!([
                entry.id,
                entry.display_name,
                entry.registry_id,
                entry.steam_id,
                entry.dir_path,
                entry.archive_path
            ]))
            .collect::<Vec<_>>(),
    });
    hash_json(&canonical)
}

fn hash_json(value: &serde_json::Value) -> String {
    let bytes = serde_json::to_vec(value).unwrap_or_default();
    secret::to_hex(&Sha256::digest(bytes))
}

/// Map a read-only SQLite failure to a product error (used by tests and
/// callers that want to fail loudly instead of using a snapshot status).
pub fn official_error(context: &str, error: impl std::fmt::Display) -> AppError {
    AppError::new(ErrorKind::Io, format!("{context}: {error}"))
}
