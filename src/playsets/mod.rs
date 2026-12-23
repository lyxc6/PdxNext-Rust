//! Product-owned playset store (`<data_root>/playsets.json`).
//!
//! All user data lives under the new application data root. The official
//! launcher's `launcher-v2.sqlite` is never modified in this pass. Active
//! playsets are projected into each game's own load file via
//! `games::loadfile::apply_playset`.

use crate::contracts::{
    AppError, AppResult, ErrorKind, GameInstallation, LoadFilePreview, ModEntry, PlaySet,
    PlaySetMod,
};
use crate::games::{self, fs_util, loadfile};
use crate::mods::{self, AutoSortMode};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rusqlite::{params, OptionalExtension};

pub mod membership;
mod native;
pub mod mod_diff;

pub use mod_diff::{
    diff_playset, matching_mods, ModDiffEntry, ModDiffOptions, ModDiffState, ModDiffSummary,
};
pub use membership::{stable_mod_key, AppendModsOutcome, PlaysetMembership};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaySetSnapshot {
    pub revision: Option<String>,
    pub playsets: Vec<PlaySet>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaySetExportResult {
    pub path: PathBuf,
    pub exported_mods: usize,
    pub excluded_local: usize,
    pub unsupported: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaySetMissingMod {
    pub display_name: String,
    pub steam_id: Option<String>,
    pub pdx_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaySetImportResult {
    pub play_set_id: String,
    pub play_set_name: String,
    pub merged: bool,
    pub imported_mods: usize,
    pub added_mods: usize,
    pub missing: Vec<PlaySetMissingMod>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OfficialImportSummary {
    /// Official database status that produced this run (`ready`, `missing`,
    /// `unreadable`, `empty`, or `done` when it was already imported).
    pub status: String,
    /// Playsets copied into the local store this run.
    pub imported: usize,
    /// Playsets left untouched (already present, or a name collision).
    pub skipped: usize,
    /// Local playset id that became active because the game had none.
    pub activated: Option<String>,
    /// True when a previous run already finished (`ready` once).
    pub already_done: bool,
    /// Official references rewritten to scanned library identities this run.
    pub repaired: usize,
}
#[derive(Clone, Debug)]
struct LoadedStore {
    raw: Value,
    playsets: Vec<PlaySet>,
    revision: Option<String>,
    exists: bool,
}

#[derive(Clone)]
pub struct PlaySetService {
    data_root: PathBuf,
    store_path: PathBuf,
    /// Shared SQLite store. When present every read and write goes through the
    /// `playsets` tables and `playsets.json` is no longer written.
    store: Option<crate::store::Store>,
    lock: Arc<Mutex<()>>,
}

impl std::fmt::Debug for PlaySetService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PlaySetService")
            .field("data_root", &self.data_root)
            .field("store_path", &self.store_path)
            .field("store_backed", &self.store.is_some())
            .finish()
    }
}

/// Normalize an official mod reference or filesystem path for identity
/// comparison. Official data mixes `/`, `\`, case and trailing separators.
fn official_identity_key(value: &str) -> String {
    let mut key = value
        .trim()
        .trim_matches('"')
        .replace('/', "\\")
        .to_lowercase();
    while key.len() > 3 && key.ends_with('\\') {
        key.pop();
    }
    key
}

/// Lookup of the scanned library keyed by every identity an official
/// `launcher-v2.sqlite` may reference: mod id, workshop id and on-disk path.
struct OfficialLibraryIndex<'a> {
    by_id: HashMap<String, &'a ModEntry>,
    by_workshop: HashMap<String, &'a ModEntry>,
    by_path: HashMap<String, &'a ModEntry>,
}

impl<'a> OfficialLibraryIndex<'a> {
    fn build(library: &'a [ModEntry]) -> Self {
        let mut index = Self {
            by_id: HashMap::new(),
            by_workshop: HashMap::new(),
            by_path: HashMap::new(),
        };
        for entry in library {
            let id_key = official_identity_key(&entry.id);
            if !id_key.is_empty() {
                index.by_id.entry(id_key.clone()).or_insert(entry);
                if let Some(stripped) = id_key.strip_prefix("mod\\") {
                    index.by_id.entry(stripped.to_string()).or_insert(entry);
                    if let Some(stem) = stripped.strip_suffix(".mod") {
                        index.by_id.entry(stem.to_string()).or_insert(entry);
                    }
                }
            }
            if let Some(workshop) = entry.workshop_id.as_deref() {
                let digits = workshop.trim().to_lowercase();
                if !digits.is_empty() {
                    index.by_workshop.entry(digits.clone()).or_insert(entry);
                    let trimmed = digits.trim_start_matches('0');
                    if !trimmed.is_empty() && trimmed != digits {
                        index.by_workshop.entry(trimmed.to_string()).or_insert(entry);
                    }
                }
            }
            for path in [entry.path.as_deref(), entry.archive_path.as_deref()]
                .into_iter()
                .flatten()
            {
                let key = official_identity_key(&path.to_string_lossy());
                if !key.is_empty() {
                    index.by_path.entry(key).or_insert(entry);
                }
            }
        }
        index
    }

    fn resolve(&self, item: &crate::store::official::OfficialPlaySetMod) -> Option<&'a ModEntry> {
        let mut references = vec![official_identity_key(&item.mod_id)];
        if let Some(registry_id) = item.registry_id.as_deref() {
            references.push(official_identity_key(registry_id));
        }
        for reference in &references {
            if reference.is_empty() {
                continue;
            }
            if let Some(entry) = self.by_id.get(reference) {
                return Some(*entry);
            }
            if reference.chars().all(|ch| ch.is_ascii_digit()) {
                if let Some(entry) = self.by_workshop.get(reference) {
                    return Some(*entry);
                }
            }
        }
        if let Some(steam_id) = item.steam_id.as_deref() {
            let key = steam_id.trim().to_lowercase();
            if let Some(entry) = self.by_workshop.get(&key) {
                return Some(*entry);
            }
        }
        for value in [item.dir_path.as_deref(), item.archive_path.as_deref()]
            .into_iter()
            .flatten()
        {
            let key = official_identity_key(value);
            if key.is_empty() {
                continue;
            }
            if let Some(entry) = self.by_path.get(&key) {
                return Some(*entry);
            }
            if let Some(folder) = key.rsplit('\\').next() {
                if !folder.is_empty() && folder.chars().all(|ch| ch.is_ascii_digit()) {
                    if let Some(entry) = self.by_workshop.get(folder) {
                        return Some(*entry);
                    }
                }
            }
        }
        None
    }
}

/// Translate official mod references (usually bare registry UUIDs) into the
/// identities of the same installed copies in the scanned library. Only
/// unambiguous links are returned; unresolved references keep their official
/// id so no member is ever dropped.
pub fn resolve_official_mod_ids(
    snapshot: &crate::store::official::OfficialSnapshot,
    library: &[ModEntry],
) -> HashMap<String, String> {
    let index = OfficialLibraryIndex::build(library);
    let mut mapping = HashMap::new();
    for playset in &snapshot.playsets {
        for item in &playset.mods {
            if mapping.contains_key(&item.mod_id) {
                continue;
            }
            if let Some(entry) = index.resolve(item) {
                if !item.mod_id.eq_ignore_ascii_case(&entry.id) {
                    mapping.insert(item.mod_id.clone(), entry.id.clone());
                }
            }
        }
    }
    mapping
}

impl PlaySetService {
    pub fn new(data_root: impl Into<PathBuf>) -> Self {
        let data_root = fs_util::clean_path(&data_root.into());
        // Once the application shell has opened its database, every caller -
        // pages, startup and the MCP server - shares it, so the runtime stops
        // reading or writing playsets.json. A fresh directory (tests, or the
        // first run before the shell opens the store) keeps the legacy JSON
        // path; the shared store's one-time migration imports it on first open.
        if data_root.join(crate::store::DB_FILE_NAME).is_file() {
            if let Ok(store) = crate::app_data::shared_store(&data_root) {
                return Self::from_store(data_root, store);
            }
        }
        Self::with_optional_store(data_root, None)
    }

    /// Use the shared SQLite store owned by the application shell.
    ///
    /// The legacy JSON file is only a migration source in this mode: the
    /// `Store` migration imports it once and this service never writes it
    /// again. Call sites that already hold a `Store` should use this
    /// constructor instead of [`Self::new`]. Run
    /// [`crate::store::migrate::migrate_legacy_json`] once before the switch so
    /// any JSON written after the original migration is not lost.
    pub fn from_store(data_root: impl Into<PathBuf>, store: crate::store::Store) -> Self {
        Self::with_optional_store(data_root, Some(store))
    }

    fn with_optional_store(
        data_root: impl Into<PathBuf>,
        store: Option<crate::store::Store>,
    ) -> Self {
        let data_root = fs_util::clean_path(&data_root.into());
        let store_path = data_root.join("playsets.json");
        Self {
            data_root,
            store_path,
            store,
            lock: Arc::new(Mutex::new(())),
        }
    }

    /// Whether this service reads and writes the shared SQLite store.
    pub fn is_store_backed(&self) -> bool {
        self.store.is_some()
    }

    /// Shared document repository for launch-session records when this
    /// service is backed by the application store.
    pub fn document_repo(&self) -> Option<crate::store::DocumentRepo> {
        self.store.as_ref().map(|store| store.repos().documents)
    }

    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    pub fn store_path(&self) -> &Path {
        &self.store_path
    }

    fn load_store(&self) -> AppResult<LoadedStore> {
        if let Some(store) = &self.store {
            return self.load_store_from_db(store);
        }
        let (bytes, revision) = fs_util::read_bytes_optional(&self.store_path)?;
        let Some(bytes) = bytes else {
            return Ok(LoadedStore {
                raw: serde_json::json!({ "version": 1, "playsets": [] }),
                playsets: Vec::new(),
                revision: None,
                exists: false,
            });
        };
        let text = String::from_utf8(bytes).map_err(|error| {
            AppError::new(ErrorKind::InvalidData, format!("playsets.json: {error}"))
        })?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let raw: Value = serde_json::from_str(text).map_err(|error| {
            AppError::new(
                ErrorKind::InvalidData,
                format!("{}: JSON 解析失败: {error}", self.store_path.display()),
            )
        })?;
        let object = raw
            .as_object()
            .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "playsets.json 顶层必须是对象"))?;
        let playsets = match object.get("playsets") {
            Some(Value::Array(array)) => {
                let mut result = Vec::with_capacity(array.len());
                for item in array {
                    let playset: PlaySet =
                        serde_json::from_value(item.clone()).map_err(|error| {
                            AppError::new(
                                ErrorKind::InvalidData,
                                format!("playsets.json 含无效播放集: {error}"),
                            )
                        })?;
                    result.push(playset);
                }
                result
            }
            Some(_) => {
                return Err(AppError::new(ErrorKind::InvalidData, "playsets 必须是数组"));
            }
            None => Vec::new(),
        };
        Ok(LoadedStore {
            raw,
            playsets,
            revision: Some(revision),
            exists: true,
        })
    }

    /// Read every playset from the Store. The JSON revision is replaced by a
    /// deterministic content hash so `snapshot` / `commit_snapshot` keep their
    /// optimistic concurrency check without a file revision.
    fn load_store_from_db(&self, store: &crate::store::Store) -> AppResult<LoadedStore> {
        let game_ids: Vec<String> = store.read(|connection| {
            let mut statement =
                connection.prepare("SELECT DISTINCT game_id FROM playsets ORDER BY game_id")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            let mut ids = Vec::new();
            for row in rows {
                ids.push(row?);
            }
            Ok(ids)
        })?;
        let repo = store.repos().playsets;
        let mut playsets = Vec::new();
        for game_id in game_ids {
            playsets.extend(repo.list(&game_id)?);
        }
        Ok(LoadedStore {
            raw: serde_json::json!({ "version": 2 }),
            revision: Some(playsets_revision(&playsets)),
            exists: true,
            playsets,
        })
    }

    fn serialize_store(&self, raw: &Value, playsets: &[PlaySet]) -> AppResult<Vec<u8>> {
        let mut object = raw.as_object().cloned().unwrap_or_else(Map::new);
        object
            .entry("version".to_string())
            .or_insert_with(|| Value::from(1u64));
        let values =
            serde_json::to_value(playsets).map_err(|error| AppError::io("序列化播放集", error))?;
        object.insert("playsets".to_string(), values);
        let mut bytes = serde_json::to_vec_pretty(&Value::Object(object))
            .map_err(|error| AppError::io("序列化 playsets.json", error))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    fn write_store(&self, loaded: &LoadedStore, playsets: &[PlaySet]) -> AppResult<String> {
        if let Some(store) = &self.store {
            return self.write_store_to_db(store, loaded, playsets);
        }
        let bytes = self.serialize_store(&loaded.raw, playsets)?;
        let expected = loaded
            .exists
            .then_some(loaded.revision.as_deref())
            .flatten();
        fs_util::atomic_write(&self.store_path, &bytes, expected, true)
    }

    /// Persist the full playset list through the Store repositories.
    ///
    /// Every row is upserted with its desired active flag, so a single active
    /// set per game is written without a second `set_active` pass. Removed
    /// sets are deactivated before deletion because the repository protects
    /// the active row. A failure attempts to restore the previous rows.
    fn write_store_to_db(
        &self,
        store: &crate::store::Store,
        loaded: &LoadedStore,
        playsets: &[PlaySet],
    ) -> AppResult<String> {
        let repo = store.repos().playsets;
        let next_ids: HashSet<&str> = playsets.iter().map(|set| set.id.as_str()).collect();
        let removed: Vec<PlaySet> = loaded
            .playsets
            .iter()
            .filter(|set| !next_ids.contains(set.id.as_str()))
            .cloned()
            .collect();
        let previous: HashMap<&str, &PlaySet> = loaded
            .playsets
            .iter()
            .map(|set| (set.id.as_str(), set))
            .collect();
        let apply = || -> AppResult<()> {
            for playset in playsets {
                if previous.get(playset.id.as_str()) != Some(&playset) {
                    repo.save(playset)?;
                }
            }
            for playset in &removed {
                if playset.active {
                    let mut inactive = playset.clone();
                    inactive.active = false;
                    repo.save(&inactive)?;
                }
                repo.delete(&playset.game_id, &playset.id)?;
            }
            Ok(())
        };
        if let Err(error) = apply() {
            // Best effort: put the previous rows back. The original error is
            // still returned so the caller can surface the failed write.
            for playset in &loaded.playsets {
                let _ = repo.save(playset);
            }
            for playset in &removed {
                let _ = repo.save(playset);
            }
            return Err(error);
        }
        Ok(playsets_revision(playsets))
    }

    fn mutate<T>(
        &self,
        expected_revision: Option<&str>,
        mutate: impl FnOnce(&mut Vec<PlaySet>) -> AppResult<T>,
    ) -> AppResult<T> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| AppError::new(ErrorKind::Io, "播放集锁已损坏"))?;
        let loaded = self.load_store()?;
        if let Some(expected) = expected_revision {
            if Some(expected) != loaded.revision.as_deref() {
                return Err(AppError::new(
                    ErrorKind::Conflict,
                    "播放集数据已被其他程序修改，请重新加载",
                ));
            }
        }
        let mut playsets = loaded.playsets.clone();
        let result = mutate(&mut playsets)?;
        validate_playsets(&playsets)?;
        if loaded.playsets != playsets || !loaded.exists {
            // The JSON path gets this from the file revision. The Store path
            // re-reads the content hash before writing so a concurrent writer
            // is still reported as a conflict instead of being overwritten.
            if self.store.is_some() && self.load_store()?.revision != loaded.revision {
                return Err(AppError::new(
                    ErrorKind::Conflict,
                    "播放集数据已被其他程序修改，请重新加载",
                ));
            }
            self.write_store(&loaded, &playsets)?;
        }
        Ok(result)
    }

    pub fn snapshot(&self) -> AppResult<PlaySetSnapshot> {
        let loaded = self.load_store()?;
        Ok(PlaySetSnapshot {
            revision: loaded.revision,
            playsets: loaded.playsets,
        })
    }

    /// Write a complete snapshot only if the store revision is still `snapshot.revision`.
    pub fn commit_snapshot(&self, snapshot: &PlaySetSnapshot) -> AppResult<()> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| AppError::new(ErrorKind::Io, "播放集锁已损坏"))?;
        let loaded = self.load_store()?;
        if loaded.revision != snapshot.revision {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "播放集数据已被其他程序修改，请重新加载",
            ));
        }
        validate_playsets(&snapshot.playsets)?;
        self.write_store(&loaded, &snapshot.playsets)?;
        Ok(())
    }

    pub fn list(&self) -> AppResult<Vec<PlaySet>> {
        Ok(self.load_store()?.playsets)
    }

    pub fn list_for_game(&self, game_id: &str) -> AppResult<Vec<PlaySet>> {
        Ok(self
            .load_store()?
            .playsets
            .into_iter()
            .filter(|playset| playset.game_id.eq_ignore_ascii_case(game_id))
            .collect())
    }

    pub fn get(&self, id: &str) -> AppResult<PlaySet> {
        self.load_store()?
            .playsets
            .into_iter()
            .find(|playset| playset.id.eq_ignore_ascii_case(id))
            .ok_or_else(|| AppError::new(ErrorKind::NotFound, format!("找不到播放集: {id}")))
    }

    pub fn get_active_for_game(&self, game_id: &str) -> AppResult<Option<PlaySet>> {
        Ok(self
            .load_store()?
            .playsets
            .into_iter()
            .find(|playset| playset.game_id.eq_ignore_ascii_case(game_id) && playset.active))
    }

    pub fn create(&self, game_id: &str, name: &str) -> AppResult<PlaySet> {
        self.create_checked(game_id, name, None)
    }

    pub fn create_checked(
        &self,
        game_id: &str,
        name: &str,
        expected_revision: Option<&str>,
    ) -> AppResult<PlaySet> {
        let game_id = game_id.trim();
        let name = validate_name(name)?;
        if game_id.is_empty() {
            return Err(AppError::new(ErrorKind::InvalidData, "game_id 不能为空"));
        }
        let mut created = None;
        self.mutate(expected_revision, |playsets| {
            ensure_unique_name(playsets, game_id, &name, None)?;
            let playset = PlaySet {
                id: fs_util::new_uuid(),
                game_id: game_id.to_string(),
                name: name.clone(),
                active: false,
                mods: Vec::new(),
                disabled_dlcs: Vec::new(),
                updated_at: fs_util::now_iso(),
            };
            created = Some(playset.clone());
            playsets.push(playset);
            Ok(())
        })?;
        Ok(created.expect("create closure sets result"))
    }

    /// Create a playset from a reconciled plan without touching the source
    /// playset, the game load file or Workshop subscriptions.
    ///
    /// `plan` carries only locally resolved Mod ids and their enabled flags;
    /// positions are renumbered in plan order.
    pub fn create_from_plan(
        &self,
        game_id: &str,
        name: &str,
        plan: Vec<PlaySetMod>,
    ) -> AppResult<PlaySet> {
        let game_id = game_id.trim();
        let name = validate_name(name)?;
        if game_id.is_empty() {
            return Err(AppError::new(ErrorKind::InvalidData, "game_id 不能为空"));
        }
        let mut created = None;
        self.mutate(None, |playsets| {
            ensure_unique_name(playsets, game_id, &name, None)?;
            let mut mods = plan;
            renumber(&mut mods);
            let playset = PlaySet {
                id: fs_util::new_uuid(),
                game_id: game_id.to_string(),
                name: name.clone(),
                active: false,
                mods,
                disabled_dlcs: Vec::new(),
                updated_at: fs_util::now_iso(),
            };
            created = Some(playset.clone());
            playsets.push(playset);
            Ok(())
        })?;
        Ok(created.expect("create_from_plan closure sets result"))
    }

    pub fn rename(&self, id: &str, new_name: &str) -> AppResult<PlaySet> {
        self.rename_checked(id, new_name, None)
    }

    pub fn rename_checked(
        &self,
        id: &str,
        new_name: &str,
        expected_revision: Option<&str>,
    ) -> AppResult<PlaySet> {
        let name = validate_name(new_name)?;
        let mut updated = None;
        self.mutate(expected_revision, |playsets| {
            let index = find_index(playsets, id)?;
            let game_id = playsets[index].game_id.clone();
            ensure_unique_name(playsets, &game_id, &name, Some(id))?;
            playsets[index].name = name.clone();
            playsets[index].updated_at = fs_util::now_iso();
            updated = Some(playsets[index].clone());
            Ok(())
        })?;
        Ok(updated.expect("rename closure sets result"))
    }

    pub fn delete(&self, id: &str) -> AppResult<PlaySet> {
        self.delete_checked(id, None)
    }

    pub fn delete_checked(&self, id: &str, expected_revision: Option<&str>) -> AppResult<PlaySet> {
        let mut removed = None;
        self.mutate(expected_revision, |playsets| {
            let index = find_index(playsets, id)?;
            let deleted = playsets.remove(index);
            if deleted.active {
                if let Some(next) = playsets
                    .iter_mut()
                    .find(|playset| playset.game_id.eq_ignore_ascii_case(&deleted.game_id))
                {
                    next.active = true;
                    next.updated_at = fs_util::now_iso();
                }
            }
            removed = Some(deleted);
            Ok(())
        })?;
        Ok(removed.expect("delete closure sets result"))
    }

    pub fn duplicate(&self, id: &str) -> AppResult<PlaySet> {
        let mut created = None;
        self.mutate(None, |playsets| {
            let source = playsets
                .iter()
                .find(|playset| playset.id.eq_ignore_ascii_case(id))
                .cloned()
                .ok_or_else(|| AppError::new(ErrorKind::NotFound, format!("找不到播放集: {id}")))?;
            let name = unique_copy_name(&source.name, playsets, &source.game_id);
            let mut mods = source.mods.clone();
            renumber(&mut mods);
            let copy = PlaySet {
                id: fs_util::new_uuid(),
                game_id: source.game_id,
                name,
                active: false,
                mods,
                disabled_dlcs: source.disabled_dlcs,
                updated_at: fs_util::now_iso(),
            };
            created = Some(copy.clone());
            playsets.push(copy);
            Ok(())
        })?;
        Ok(created.expect("duplicate closure sets result"))
    }

    pub fn add_mod(&self, id: &str, mod_id: &str) -> AppResult<PlaySet> {
        self.add_mods(id, &[mod_id.to_string()])
    }

    pub fn add_mods(&self, id: &str, mod_ids: &[String]) -> AppResult<PlaySet> {
        let mut updated = None;
        self.mutate(None, |playsets| {
            let index = find_index(playsets, id)?;
            let playset = &mut playsets[index];
            for mod_id in mod_ids {
                let mod_id = mod_id.trim();
                if mod_id.is_empty()
                    || playset
                        .mods
                        .iter()
                        .any(|item| item.mod_id.eq_ignore_ascii_case(mod_id))
                {
                    continue;
                }
                let position = playset.mods.len();
                playset.mods.push(PlaySetMod {
                    mod_id: mod_id.to_string(),
                    enabled: true,
                    position,
                });
            }
            renumber(&mut playset.mods);
            playset.updated_at = fs_util::now_iso();
            updated = Some(playset.clone());
            Ok(())
        })?;
        Ok(updated.expect("add closure sets result"))
    }

    pub fn remove_mod(&self, id: &str, mod_id: &str) -> AppResult<PlaySet> {
        let mut updated = None;
        self.mutate(None, |playsets| {
            let index = find_index(playsets, id)?;
            let playset = &mut playsets[index];
            playset
                .mods
                .retain(|item| !item.mod_id.eq_ignore_ascii_case(mod_id));
            renumber(&mut playset.mods);
            playset.updated_at = fs_util::now_iso();
            updated = Some(playset.clone());
            Ok(())
        })?;
        Ok(updated.expect("remove closure sets result"))
    }

    pub fn set_mod_enabled(&self, id: &str, mod_id: &str, enabled: bool) -> AppResult<PlaySet> {
        let mut updated = None;
        self.mutate(None, |playsets| {
            let index = find_index(playsets, id)?;
            let playset = &mut playsets[index];
            let item = playset
                .mods
                .iter_mut()
                .find(|item| item.mod_id.eq_ignore_ascii_case(mod_id))
                .ok_or_else(|| {
                    AppError::new(ErrorKind::NotFound, format!("播放集不含 mod: {mod_id}"))
                })?;
            item.enabled = enabled;
            playset.updated_at = fs_util::now_iso();
            updated = Some(playset.clone());
            Ok(())
        })?;
        Ok(updated.expect("toggle closure sets result"))
    }

    pub fn set_all_enabled(&self, id: &str, enabled: bool) -> AppResult<PlaySet> {
        let mut updated = None;
        self.mutate(None, |playsets| {
            let index = find_index(playsets, id)?;
            let playset = &mut playsets[index];
            for item in playset.mods.iter_mut() {
                item.enabled = enabled;
            }
            playset.updated_at = fs_util::now_iso();
            updated = Some(playset.clone());
            Ok(())
        })?;
        Ok(updated.expect("bulk closure sets result"))
    }

    /// Keep an existing active playset authoritative when enabled states are
    /// changed from the Mod library. Returns the updated set, or `None` when
    /// the game has no active playset to reconcile.
    pub fn reconcile_active_mods(
        &self,
        game_id: &str,
        updates: &[(String, bool)],
    ) -> AppResult<Option<PlaySet>> {
        let mut updated = None;
        self.mutate(None, |playsets| {
            let Some(index) = playsets
                .iter()
                .position(|playset| playset.game_id == game_id && playset.active)
            else {
                return Ok(());
            };
            let playset = &mut playsets[index];
            for (mod_id, enabled) in updates {
                if let Some(item) = playset
                    .mods
                    .iter_mut()
                    .find(|item| item.mod_id.eq_ignore_ascii_case(mod_id))
                {
                    item.enabled = *enabled;
                } else if *enabled {
                    let position = playset.mods.len();
                    playset.mods.push(PlaySetMod {
                        mod_id: mod_id.clone(),
                        enabled: true,
                        position,
                    });
                }
            }
            renumber(&mut playset.mods);
            playset.updated_at = fs_util::now_iso();
            updated = Some(playset.clone());
            Ok(())
        })?;
        Ok(updated)
    }

    /// Restore a previously active playset after a failed load-file write.
    pub fn restore_active_set(&self, previous: &PlaySet) -> AppResult<()> {
        self.mutate(None, |playsets| {
            let Some(target) = playsets
                .iter_mut()
                .find(|playset| playset.id.eq_ignore_ascii_case(&previous.id))
            else {
                return Err(AppError::new(
                    ErrorKind::NotFound,
                    format!("找不到播放集: {}", previous.id),
                ));
            };
            *target = previous.clone();
            Ok(())
        })
    }

    pub fn reorder(&self, id: &str, ordered_mod_ids: &[String]) -> AppResult<PlaySet> {
        let mut updated = None;
        self.mutate(None, |playsets| {
            let index = find_index(playsets, id)?;
            let playset = &mut playsets[index];
            if ordered_mod_ids.len() != playset.mods.len() {
                return Err(AppError::new(
                    ErrorKind::InvalidData,
                    "重排列表必须包含播放集中的全部 mod",
                ));
            }
            let mut by_id: HashMap<String, PlaySetMod> = playset
                .mods
                .drain(..)
                .map(|item| (item.mod_id.to_ascii_lowercase(), item))
                .collect();
            let mut new_mods = Vec::with_capacity(ordered_mod_ids.len());
            for (position, mod_id) in ordered_mod_ids.iter().enumerate() {
                let mut item = by_id.remove(&mod_id.to_ascii_lowercase()).ok_or_else(|| {
                    AppError::new(
                        ErrorKind::InvalidData,
                        format!("重排列表包含未知 mod: {mod_id}"),
                    )
                })?;
                item.position = position;
                new_mods.push(item);
            }
            if !by_id.is_empty() {
                return Err(AppError::new(ErrorKind::InvalidData, "重排列表缺少 mod"));
            }
            playset.mods = new_mods;
            playset.updated_at = fs_util::now_iso();
            updated = Some(playset.clone());
            Ok(())
        })?;
        Ok(updated.expect("reorder closure sets result"))
    }

    pub fn move_mod(&self, id: &str, mod_id: &str, offset: isize) -> AppResult<PlaySet> {
        let mut updated = None;
        self.mutate(None, |playsets| {
            let index = find_index(playsets, id)?;
            let playset = &mut playsets[index];
            let current = playset
                .mods
                .iter()
                .position(|item| item.mod_id.eq_ignore_ascii_case(mod_id))
                .ok_or_else(|| {
                    AppError::new(ErrorKind::NotFound, format!("播放集不含 mod: {mod_id}"))
                })?;
            let target = (current as isize + offset)
                .clamp(0, playset.mods.len().saturating_sub(1) as isize)
                as usize;
            if target != current {
                let item = playset.mods.remove(current);
                playset.mods.insert(target, item);
                renumber(&mut playset.mods);
                playset.updated_at = fs_util::now_iso();
            }
            updated = Some(playset.clone());
            Ok(())
        })?;
        Ok(updated.expect("move closure sets result"))
    }

    /// Move a mod to a zero-based target position.
    pub fn move_mod_to(&self, id: &str, mod_id: &str, position: usize) -> AppResult<PlaySet> {
        let mut updated = None;
        self.mutate(None, |playsets| {
            let index = find_index(playsets, id)?;
            let playset = &mut playsets[index];
            let current = playset
                .mods
                .iter()
                .position(|item| item.mod_id.eq_ignore_ascii_case(mod_id))
                .ok_or_else(|| {
                    AppError::new(ErrorKind::NotFound, format!("播放集不含 mod: {mod_id}"))
                })?;
            let target = position.min(playset.mods.len().saturating_sub(1));
            if target != current {
                let item = playset.mods.remove(current);
                playset.mods.insert(target, item);
                renumber(&mut playset.mods);
                playset.updated_at = fs_util::now_iso();
            }
            updated = Some(playset.clone());
            Ok(())
        })?;
        Ok(updated.expect("move_to closure sets result"))
    }

    pub fn auto_sort(&self, id: &str, mods: &[ModEntry], mode: AutoSortMode) -> AppResult<PlaySet> {
        let mut updated = None;
        self.mutate(None, |playsets| {
            let index = find_index(playsets, id)?;
            let playset = &mut playsets[index];
            let by_id: HashMap<&str, &ModEntry> = mods
                .iter()
                .map(|entry| (entry.id.as_str(), entry))
                .collect();
            let enabled_entries: Vec<ModEntry> = playset
                .mods
                .iter()
                .filter(|item| item.enabled)
                .filter_map(|item| {
                    by_id
                        .get(item.mod_id.as_str())
                        .map(|entry| (*entry).clone())
                })
                .collect();
            let sorted = mods::compute_auto_sort(&enabled_entries, mode);
            let mut order: Vec<String> = sorted.into_iter().map(|entry| entry.id).collect();
            for item in playset.mods.iter().filter(|item| item.enabled) {
                if !by_id.contains_key(item.mod_id.as_str())
                    && !order.iter().any(|id| id.eq_ignore_ascii_case(&item.mod_id))
                {
                    order.push(item.mod_id.clone());
                }
            }
            let mut order_iter = order.into_iter();
            for item in playset.mods.iter_mut() {
                if item.enabled {
                    if let Some(next_id) = order_iter.next() {
                        item.mod_id = next_id;
                    }
                }
            }
            renumber(&mut playset.mods);
            playset.updated_at = fs_util::now_iso();
            updated = Some(playset.clone());
            Ok(())
        })?;
        Ok(updated.expect("sort closure sets result"))
    }

    pub fn set_dlc_disabled(&self, id: &str, dlc_ids: &[String]) -> AppResult<PlaySet> {
        let mut updated = None;
        self.mutate(None, |playsets| {
            let index = find_index(playsets, id)?;
            let playset = &mut playsets[index];
            let mut seen = HashSet::new();
            let mut disabled = Vec::new();
            for dlc_id in dlc_ids {
                let trimmed = dlc_id.trim();
                let key = trimmed.to_ascii_lowercase();
                if !trimmed.is_empty() && seen.insert(key) {
                    disabled.push(trimmed.to_string());
                }
            }
            playset.disabled_dlcs = disabled;
            playset.updated_at = fs_util::now_iso();
            updated = Some(playset.clone());
            Ok(())
        })?;
        Ok(updated.expect("dlc closure sets result"))
    }

    pub fn toggle_dlc_state(&self, id: &str, dlc_id: &str, disabled: bool) -> AppResult<PlaySet> {
        let mut updated = None;
        self.mutate(None, |playsets| {
            let index = find_index(playsets, id)?;
            let playset = &mut playsets[index];
            playset
                .disabled_dlcs
                .retain(|item| !item.eq_ignore_ascii_case(dlc_id));
            if disabled && !dlc_id.trim().is_empty() {
                playset.disabled_dlcs.push(dlc_id.trim().to_string());
            }
            playset.updated_at = fs_util::now_iso();
            updated = Some(playset.clone());
            Ok(())
        })?;
        Ok(updated.expect("dlc closure sets result"))
    }

    pub fn set_dlc_enabled(&self, id: &str, dlc_id: &str, enabled: bool) -> AppResult<PlaySet> {
        self.toggle_dlc_state(id, dlc_id, !enabled)
    }

    /// Mark every playset inactive for the game, apply its load file, then
    /// persist the active flag. A load-file failure leaves the previous active
    /// playset untouched in the store.
    pub fn activate(
        &self,
        id: &str,
        game: &GameInstallation,
        mods: &[ModEntry],
    ) -> AppResult<PlaySet> {
        if crate::mods::cities1::is_cities1(game) {
            return self.activate_cities1(id, game, mods);
        }
        if !game.capabilities.playsets {
            return Err(AppError::new(
                ErrorKind::Unsupported,
                "该游戏仅支持启动，不能激活播放集或写入加载文件",
            ));
        }
        let _guard = self
            .lock
            .lock()
            .map_err(|_| AppError::new(ErrorKind::Io, "播放集锁已损坏"))?;
        let loaded = self.load_store()?;
        let index = find_index(&loaded.playsets, id)?;
        if !loaded.playsets[index]
            .game_id
            .eq_ignore_ascii_case(&game.id)
        {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "播放集不属于当前游戏",
            ));
        }
        let previous_active = loaded
            .playsets
            .iter()
            .find(|playset| playset.game_id.eq_ignore_ascii_case(&game.id) && playset.active)
            .cloned();
        let load_path = loadfile::load_file_path(game);
        let previous_document = loadfile::read_load_file(&load_path).ok();
        let safe_recovery = loadfile::needs_safe_recovery(&load_path)?;
        if self.store.is_some() && self.load_store()?.revision != loaded.revision {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "播放集数据已被其他程序修改，请重新加载",
            ));
        }
        let mut candidate = loaded.playsets[index].clone();
        candidate.active = true;
        candidate.updated_at = fs_util::now_iso();
        let report = loadfile::apply_playset_with_report(game, &candidate, mods)?;
        let expected_revision = report.preview.revision.as_deref();
        let read_back = fs_util::file_revision(&load_path).ok();
        if loadfile::needs_safe_recovery(&load_path)?
            || expected_revision.is_none()
            || read_back.as_deref() != expected_revision
        {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "加载文件写入后立即被外部程序改写，请重试",
            ));
        }
        let mut playsets = loaded.playsets.clone();
        for playset in playsets.iter_mut() {
            if playset.game_id.eq_ignore_ascii_case(&game.id) {
                playset.active = playset.id == candidate.id;
                if playset.id == candidate.id {
                    playset.updated_at = candidate.updated_at.clone();
                }
            }
        }
        // The load file is already written at this point. If persisting the
        // active flag fails, restore the previous load file so the game and
        // the store cannot disagree about which playset is active.
        if let Err(error) = self.write_store(&loaded, &playsets) {
            if let Some(previous) = previous_active.as_ref() {
                let _ = loadfile::apply_playset(game, previous, mods);
            } else if safe_recovery {
                let _ = fs::remove_file(&load_path);
            } else if let Some(document) = previous_document
                .as_ref()
                .filter(|document| document.exists)
            {
                let _ = loadfile::write_load_content(
                    &document.path,
                    document.kind,
                    document.raw.clone(),
                    None,
                );
            }
            return Err(error);
        }
        Ok(candidate)
    }

    pub fn sync_active(
        &self,
        game: &GameInstallation,
        mods: &[ModEntry],
    ) -> AppResult<LoadFilePreview> {
        if crate::mods::cities1::is_cities1(game) {
            let active = self
                .get_active_for_game(&game.id)?
                .ok_or_else(|| AppError::new(ErrorKind::NotFound, "当前游戏没有激活的播放集"))?;
            return crate::mods::cities1::apply_playset_verified(
                game,
                &active,
                mods,
                self.data_root(),
            )
            .map(|report| report.preview);
        }
        if !game.capabilities.playsets {
            return Err(AppError::new(
                ErrorKind::Unsupported,
                "该游戏仅支持启动，不能同步播放集加载文件",
            ));
        }
        let active = self
            .get_active_for_game(&game.id)?
            .ok_or_else(|| AppError::new(ErrorKind::NotFound, "当前游戏没有激活的播放集"))?;
        loadfile::apply_playset_verified(game, &active, mods).map(|report| report.preview)
    }

    fn activate_cities1(
        &self,
        id: &str,
        game: &GameInstallation,
        mods: &[ModEntry],
    ) -> AppResult<PlaySet> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| AppError::new(ErrorKind::Io, "播放集锁已损坏"))?;
        let loaded = self.load_store()?;
        let index = find_index(&loaded.playsets, id)?;
        if !loaded.playsets[index]
            .game_id
            .eq_ignore_ascii_case(&game.id)
        {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "播放集不属于当前游戏",
            ));
        }
        if self.store.is_some() && self.load_store()?.revision != loaded.revision {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "播放集数据已被其他程序修改，请重新加载",
            ));
        }
        let mut candidate = loaded.playsets[index].clone();
        candidate.active = true;
        candidate.updated_at = fs_util::now_iso();
        let receipt = crate::mods::cities1::apply_playset(
            game,
            &candidate,
            mods,
            self.data_root(),
        )?;
        let on_disk = fs_util::file_revision(&receipt.preview.path)?;
        if receipt.preview.revision.as_deref() != Some(on_disk.as_str()) {
            if let Some(backup) = receipt.backup.as_deref() {
                crate::mods::cities1::restore_backup(game, backup, self.data_root())?;
            }
            return Err(AppError::new(
                ErrorKind::Conflict,
                "一代配置写入后立即被外部程序改写，已恢复原字节",
            ));
        }
        let mut playsets = loaded.playsets.clone();
        for playset in playsets.iter_mut() {
            if playset.game_id.eq_ignore_ascii_case(&game.id) {
                playset.active = playset.id == candidate.id;
                if playset.id == candidate.id {
                    playset.updated_at = candidate.updated_at.clone();
                }
            }
        }
        if let Err(error) = self.write_store(&loaded, &playsets) {
            if receipt.changed {
                if let Some(backup) = receipt.backup.as_deref() {
                    if let Err(rollback) =
                        crate::mods::cities1::restore_backup(game, backup, self.data_root())
                    {
                        return Err(AppError::new(
                            error.kind,
                            format!(
                                "{}；一代配置回滚失败: {}；原件备份: {}",
                                error.message, rollback.message, backup.display()
                            ),
                        ));
                    }
                }
            }
            return Err(error);
        }
        Ok(candidate)
    }

    /// Import the official launcher's playsets into the local store exactly
    /// once per game.
    ///
    /// The official `launcher-v2.sqlite` is only ever read. On the first
    /// successful read every official playset is copied into our own SQLite
    /// store (an independent copy) keyed by its stable official id, preserving
    /// name, order, enabled flags and even mod references the official `mods`
    /// table does not know about. A per-game marker records completion so a
    /// later refresh/restart never re-imports, resurrects a deleted set or
    /// overwrites local edits. A missing/unreadable/empty database leaves the
    /// marker unset so a later ready read can still import (never a false
    /// "complete"). Only when the game has no active local playset does the
    /// official active set become active locally.
    ///
    /// Official references are stored with the identity of the installed copy
    /// found by the library scan; anything unresolved keeps its official id.
    /// Sets imported before that translation existed are repaired in place
    /// once, without re-importing or touching order, flags or local additions.
    pub fn import_official_once(
        &self,
        game: &GameInstallation,
    ) -> AppResult<OfficialImportSummary> {
        let Some(store) = self.store.as_ref() else {
            // Legacy JSON-mode service: there is no shared store to import into.
            return Ok(OfficialImportSummary::default());
        };
        if matches!(game.id.as_str(), "eu5" | "cities_skylines_2") {
            return self.import_native_once(game);
        }
        let marker_key = format!("playset_official_import:{}", game.id);
        let repair_key = format!("playset_official_id_repair:v1:{}", game.id);
        // A marker means a previous run finished. A transient read error
        // falls through to a (harmless, idempotent) re-import rather than
        // surfacing an error on a page refresh.
        let imported_before = matches!(self.meta_get(&marker_key), Ok(Some(_)));
        let repaired_before = matches!(self.meta_get(&repair_key), Ok(Some(_)));
        if imported_before && repaired_before {
            return Ok(OfficialImportSummary {
                status: "done".to_string(),
                already_done: true,
                ..Default::default()
            });
        }

        if imported_before {
            // Older imports kept the bare official UUID. Repair them once, in
            // place, as soon as the official database can be read again.
            let Ok(snapshot) =
                crate::store::official::OfficialDb::for_game_data_dir(&game.user_data_dir)
                    .snapshot(&game.id)
            else {
                return Ok(OfficialImportSummary {
                    status: "done".to_string(),
                    already_done: true,
                    ..Default::default()
                });
            };
            if !snapshot.status.is_ready() {
                return Ok(OfficialImportSummary {
                    status: "done".to_string(),
                    already_done: true,
                    ..Default::default()
                });
            }
            let repaired = self.repair_imported_official_ids(game, &snapshot);
            self.meta_put(
                &repair_key,
                &serde_json::json!({
                    "at": crate::store::now_ms(),
                    "repaired": repaired,
                })
                .to_string(),
            )?;
            return Ok(OfficialImportSummary {
                status: "done".to_string(),
                already_done: true,
                repaired,
                ..Default::default()
            });
        }

        let snapshot =
            crate::store::official::OfficialDb::for_game_data_dir(&game.user_data_dir)
                .snapshot(&game.id)?;
        if !snapshot.status.is_ready() || snapshot.playsets.is_empty() {
            // Do not mark done: an empty/failed read must be retried later.
            return Ok(OfficialImportSummary {
                status: snapshot.status.as_str().to_string(),
                ..Default::default()
            });
        }

        let library = mods::scan_mods(game, &[]).unwrap_or_default();
        let mapping = resolve_official_mod_ids(&snapshot, &library);

        let repo = store.repos().playsets;
        let existing = repo.list(&game.id)?;
        let mut names: HashSet<String> =
            existing.iter().map(|set| set.name.to_ascii_lowercase()).collect();
        let mut imported = 0usize;
        let mut skipped = 0usize;
        let mut imported_by_official: HashMap<String, String> = HashMap::new();
        for official in &snapshot.playsets {
            // A name already taken (by a local set or an earlier official set)
            // is never duplicated. A same-named existing set is still a valid
            // target for the official active set below.
            let name_taken = names.contains(&official.name.to_ascii_lowercase());
            if !name_taken {
                if let Some(result) =
                    repo.import_official_with_ids(&snapshot, &official.id, None, &mapping)?
                {
                    if result.outcome == crate::store::OfficialImportOutcome::Imported {
                        imported += 1;
                        names.insert(official.name.to_ascii_lowercase());
                        imported_by_official
                            .insert(official.id.clone(), result.playset.id.clone());
                        continue;
                    }
                }
            }
            skipped += 1;
        }

        // Covers sets copied by an interrupted earlier run before the marker
        // was written: only their member identities change.
        let repaired = repo.repair_official_mod_ids(&game.id, &mapping)?;

        let mut activated = None;
        if repo.active(&game.id)?.is_none() {
            if let Some(official_active) = snapshot.active_playset() {
                let local_id = imported_by_official
                    .get(&official_active.id)
                    .cloned()
                    .or_else(|| {
                        repo.list(&game.id).ok().and_then(|sets| {
                            sets.into_iter()
                                .find(|set| set.name.eq_ignore_ascii_case(&official_active.name))
                                .map(|set| set.id)
                        })
                    });
                if let Some(id) = local_id {
                    if repo.set_active(&game.id, &id)? {
                        activated = Some(id);
                    }
                }
            }
        }

        let summary = OfficialImportSummary {
            status: "ready".to_string(),
            imported,
            skipped,
            activated: activated.clone(),
            already_done: false,
            repaired,
        };
        self.meta_put(
            &marker_key,
            &serde_json::json!({
                "at": crate::store::now_ms(),
                "imported": imported,
                "skipped": skipped,
                "activated": activated,
                "repaired": repaired,
            })
            .to_string(),
        )?;
        self.meta_put(
            &repair_key,
            &serde_json::json!({
                "at": crate::store::now_ms(),
                "repaired": repaired,
            })
            .to_string(),
        )?;
        Ok(summary)
    }

    /// Resolve official UUID references in already imported sets and rewrite
    /// only `playset_mods.mod_id`. Order, enabled flags, local additions and
    /// playset metadata stay untouched; the rewrite is idempotent.
    fn repair_imported_official_ids(
        &self,
        game: &GameInstallation,
        snapshot: &crate::store::official::OfficialSnapshot,
    ) -> usize {
        let Some(store) = self.store.as_ref() else {
            return 0;
        };
        let Ok(library) = mods::scan_mods(game, &[]) else {
            return 0;
        };
        let mapping = resolve_official_mod_ids(snapshot, &library);
        if mapping.is_empty() {
            return 0;
        }
        store
            .repos()
            .playsets
            .repair_official_mod_ids(&game.id, &mapping)
            .unwrap_or(0)
    }

    /// Clear the active local playset for a game, honouring a deliberate
    /// "no playset" choice. The game's own load file is left untouched.
    pub fn clear_active(&self, game_id: &str) -> AppResult<()> {
        self.mutate(None, |playsets| {
            for set in playsets.iter_mut() {
                if set.game_id.eq_ignore_ascii_case(game_id) {
                    set.active = false;
                }
            }
            Ok(())
        })
    }

    fn meta_get(&self, key: &str) -> AppResult<Option<String>> {
        let Some(store) = self.store.as_ref() else {
            return Ok(None);
        };
        let key = key.to_string();
        store.read(move |connection| {
            Ok(connection
                .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |row| {
                    row.get::<_, String>(0)
                })
                .optional()?)
        })
    }

    fn meta_put(&self, key: &str, value: &str) -> AppResult<()> {
        let Some(store) = self.store.as_ref() else {
            return Ok(());
        };
        let key = key.to_string();
        let value = value.to_string();
        store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?;
            Ok(())
        })
    }
    pub fn annotate_mods(&self, game_id: &str, rows: &mut [ModEntry]) -> AppResult<()> {
        let playsets = self.list_for_game(game_id)?;
        mods::annotate_mods_with_playsets(rows, &playsets);
        Ok(())
    }

    fn build_export_json(
        &self,
        id: &str,
        mods: &[ModEntry],
    ) -> AppResult<(String, usize, Vec<String>)> {
        let playset = self.get(id)?;
        let by_id: HashMap<&str, &ModEntry> = mods
            .iter()
            .map(|entry| (entry.id.as_str(), entry))
            .collect();
        let mut ordered = playset.mods.clone();
        ordered.sort_by_key(|item| item.position);
        let mut exported = Vec::new();
        let mut excluded_local = 0usize;
        let mut unsupported = Vec::new();
        for item in ordered {
            let Some(entry) = by_id.get(item.mod_id.as_str()) else {
                unsupported.push(item.mod_id.clone());
                continue;
            };
            if entry.source == crate::contracts::ModSource::Local
                || (entry.workshop_id.is_none()
                    && !entry.id.to_ascii_lowercase().starts_with("pdx:"))
            {
                excluded_local += 1;
                continue;
            }
            let mut object = Map::new();
            object.insert("displayName".to_string(), Value::String(entry.name.clone()));
            object.insert("enabled".to_string(), Value::Bool(item.enabled));
            object.insert("position".to_string(), Value::from(item.position));
            if let Some(pdx_id) = pdx_id_from_entry(entry) {
                object.insert("pdxId".to_string(), Value::String(pdx_id));
            } else if let Some(steam_id) =
                entry.workshop_id.clone().filter(|id| is_ascii_digits(id))
            {
                object.insert("steamId".to_string(), Value::String(steam_id));
            } else {
                unsupported.push(entry.name.clone());
                continue;
            }
            exported.push(Value::Object(object));
        }
        let document = serde_json::json!({
            "game": playset.game_id,
            "name": playset.name,
            "mods": exported
        });
        let json =
            serde_json::to_string(&document).map_err(|error| AppError::io("导出播放集", error))?;
        Ok((json, excluded_local, unsupported))
    }

    pub fn export_json(&self, id: &str, mods: &[ModEntry]) -> AppResult<String> {
        self.build_export_json(id, mods).map(|(json, _, _)| json)
    }

    pub fn export(
        &self,
        id: &str,
        destination: &Path,
        mods: &[ModEntry],
    ) -> AppResult<PlaySetExportResult> {
        let (json, excluded_local, unsupported) = self.build_export_json(id, mods)?;
        let parsed: Value = serde_json::from_str(&json)
            .map_err(|error| AppError::new(ErrorKind::InvalidData, error.to_string()))?;
        let exported_mods = parsed
            .get("mods")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        let parent = destination.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|error| AppError::path(parent, error))?;
        let revision = fs_util::file_revision(destination)?;
        let expected = (revision != "missing").then_some(revision.as_str());
        fs_util::atomic_write(destination, json.as_bytes(), expected, true)?;
        Ok(PlaySetExportResult {
            path: destination.to_path_buf(),
            exported_mods,
            excluded_local,
            unsupported,
        })
    }

    pub fn import(
        &self,
        source: &Path,
        mods: &[ModEntry],
        merge_into: Option<&str>,
    ) -> AppResult<PlaySetImportResult> {
        self.import_checked(source, mods, merge_into, None)
    }

    pub(crate) fn import_for_game(
        &self,
        source: &Path,
        mods: &[ModEntry],
        game_id: &str,
    ) -> AppResult<PlaySetImportResult> {
        self.import_checked(source, mods, None, Some(game_id))
    }

    fn import_checked(
        &self,
        source: &Path,
        mods: &[ModEntry],
        merge_into: Option<&str>,
        expected_game: Option<&str>,
    ) -> AppResult<PlaySetImportResult> {
        let text = fs_util::read_text(source)?;
        let root: Value = serde_json::from_str(&text).map_err(|error| {
            AppError::new(
                ErrorKind::InvalidData,
                format!("分享文件 JSON 解析失败: {error}"),
            )
        })?;
        let object = root
            .as_object()
            .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "分享文件顶层必须是对象"))?;
        let game_id = object
            .get("game")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "分享文件缺少 game"))?;
        if expected_game.is_some_and(|expected| !expected.eq_ignore_ascii_case(game_id)) {
            return Err(AppError::new(ErrorKind::InvalidData, "分享文件属于其他游戏"));
        }
        let cities = crate::mods::cities1::is_supported_id(game_id);
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "分享文件缺少 name"))?;
        let mods_array = object
            .get("mods")
            .and_then(Value::as_array)
            .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "分享文件缺少 mods 数组"))?;

        #[derive(Clone)]
        struct SharedMod {
            display_name: String,
            enabled: bool,
            position: Option<usize>,
            steam_id: Option<String>,
            pdx_id: Option<String>,
        }
        let mut shared = Vec::new();
        let mut seen_keys = HashSet::new();
        for (index, item) in mods_array.iter().enumerate() {
            let Some(entry) = item.as_object() else {
                return Err(AppError::new(
                    ErrorKind::InvalidData,
                    format!("mods[{index}] 必须是对象"),
                ));
            };
            let read_id = |key: &str| {
                entry.get(key).and_then(|value| match value {
                    Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
                    Value::Number(number) => Some(number.to_string()),
                    _ => None,
                })
            };
            let steam_id = read_id("steamId").filter(|id| is_ascii_digits(id));
            let pdx_id = read_id("pdxId").filter(|id| !id.trim().is_empty());
            if steam_id.is_none() && pdx_id.is_none() {
                return Err(AppError::new(
                    ErrorKind::InvalidData,
                    format!("mods[{index}] 缺少 steamId 或 pdxId"),
                ));
            }
            let key = steam_id
                .clone()
                .map(|id| format!("steam:{id}"))
                .unwrap_or_else(|| format!("pdx:{}", pdx_id.clone().unwrap_or_default()));
            if !seen_keys.insert(key.clone()) {
                return Err(AppError::new(
                    ErrorKind::InvalidData,
                    format!("分享文件含重复 mod: {key}"),
                ));
            }
            let display_name = entry
                .get("displayName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .or_else(|| steam_id.clone())
                .or_else(|| pdx_id.clone())
                .unwrap_or_default();
            let enabled = entry
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let position = entry
                .get("position")
                .and_then(Value::as_u64)
                .map(|value| value as usize);
            shared.push(SharedMod {
                display_name,
                enabled,
                position,
                steam_id,
                pdx_id,
            });
        }
        shared.sort_by_key(|item| item.position.unwrap_or(usize::MAX));

        let mut resolved: Vec<(String, bool)> = Vec::new();
        let mut missing = Vec::new();
        for item in shared {
            let matched = mods.iter().find(|entry| {
                if cities && (!entry.game_id.eq_ignore_ascii_case(game_id)
                    || !entry.tags.iter().any(|tag| tag == "plugin")) {
                    return false;
                }
                item.steam_id.as_deref().is_some_and(|id| {
                    entry
                        .workshop_id
                        .as_deref()
                        .map(|candidate| candidate.eq_ignore_ascii_case(id))
                        .unwrap_or(false)
                }) || item.pdx_id.as_deref().is_some_and(|id| {
                    pdx_id_from_entry(entry)
                        .map(|candidate| candidate.eq_ignore_ascii_case(id))
                        .unwrap_or(false)
                }) || (!cities && item.display_name != ""
                    && entry.name.eq_ignore_ascii_case(&item.display_name))
            });
            if let Some(entry) = matched {
                if !resolved
                    .iter()
                    .any(|(existing_id, _)| existing_id.eq_ignore_ascii_case(&entry.id))
                {
                    let required = cities && entry.tags.iter().any(|tag| tag == "required");
                    resolved.push((entry.id.clone(), item.enabled || required));
                }
            } else {
                missing.push(PlaySetMissingMod {
                    display_name: item.display_name,
                    steam_id: item.steam_id,
                    pdx_id: item.pdx_id,
                });
            }
        }

        let mut result = None;
        self.mutate(None, |playsets| {
            let (play_set_id, play_set_name, merged, added) = if let Some(target_id) = merge_into {
                let index = find_index(playsets, target_id)?;
                if !playsets[index].game_id.eq_ignore_ascii_case(game_id) {
                    return Err(AppError::new(
                        ErrorKind::InvalidData,
                        "分享文件属于其他游戏",
                    ));
                }
                let playset = &mut playsets[index];
                let mut added = 0usize;
                for (mod_id, enabled) in &resolved {
                    if let Some(existing) = playset
                        .mods
                        .iter_mut()
                        .find(|item| item.mod_id.eq_ignore_ascii_case(mod_id))
                    {
                        existing.enabled = *enabled;
                    } else {
                        let position = playset.mods.len();
                        playset.mods.push(PlaySetMod {
                            mod_id: mod_id.clone(),
                            enabled: *enabled,
                            position,
                        });
                        added += 1;
                    }
                }
                renumber(&mut playset.mods);
                playset.updated_at = fs_util::now_iso();
                (playset.id.clone(), playset.name.clone(), true, added)
            } else {
                let play_set_name = unique_import_name(name, playsets, game_id);
                let id = fs_util::new_uuid();
                let new_mods = resolved
                    .iter()
                    .enumerate()
                    .map(|(position, (mod_id, enabled))| PlaySetMod {
                        mod_id: mod_id.clone(),
                        enabled: *enabled,
                        position,
                    })
                    .collect::<Vec<_>>();
                let added = new_mods.len();
                playsets.push(PlaySet {
                    id: id.clone(),
                    game_id: game_id.to_string(),
                    name: play_set_name.clone(),
                    active: false,
                    mods: new_mods,
                    disabled_dlcs: Vec::new(),
                    updated_at: fs_util::now_iso(),
                });
                (id, play_set_name, false, added)
            };
            result = Some(PlaySetImportResult {
                play_set_id,
                play_set_name,
                merged,
                imported_mods: resolved.len(),
                added_mods: added,
                missing: missing.clone(),
            });
            Ok(())
        })?;
        Ok(result.expect("import closure sets result"))
    }
}

fn validate_name(name: &str) -> AppResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AppError::new(ErrorKind::InvalidData, "播放集名称不能为空"));
    }
    if trimmed.len() > 200 {
        return Err(AppError::new(ErrorKind::InvalidData, "播放集名称过长"));
    }
    Ok(trimmed.to_string())
}

fn ensure_unique_name(
    playsets: &[PlaySet],
    game_id: &str,
    name: &str,
    ignore_id: Option<&str>,
) -> AppResult<()> {
    let conflict = playsets.iter().any(|playset| {
        playset.game_id.eq_ignore_ascii_case(game_id)
            && playset.name.eq_ignore_ascii_case(name)
            && !ignore_id
                .map(|id| playset.id.eq_ignore_ascii_case(id))
                .unwrap_or(false)
    });
    if conflict {
        Err(AppError::new(
            ErrorKind::Conflict,
            format!("同名播放集已存在: {name}"),
        ))
    } else {
        Ok(())
    }
}

fn unique_copy_name(source: &str, playsets: &[PlaySet], game_id: &str) -> String {
    let base = format!("{source} (副本)");
    if ensure_unique_name(playsets, game_id, &base, None).is_ok() {
        return base;
    }
    for index in 2..1000 {
        let candidate = format!("{base} {index}");
        if ensure_unique_name(playsets, game_id, &candidate, None).is_ok() {
            return candidate;
        }
    }
    format!("{base} {}", fs_util::new_uuid())
}

fn unique_import_name(name: &str, playsets: &[PlaySet], game_id: &str) -> String {
    if ensure_unique_name(playsets, game_id, name, None).is_ok() {
        return name.to_string();
    }
    for index in 2..1000 {
        let candidate = format!("{name} ({index})");
        if ensure_unique_name(playsets, game_id, &candidate, None).is_ok() {
            return candidate;
        }
    }
    format!("{name} ({})", fs_util::new_uuid())
}

fn find_index(playsets: &[PlaySet], id: &str) -> AppResult<usize> {
    playsets
        .iter()
        .position(|playset| playset.id.eq_ignore_ascii_case(id))
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, format!("找不到播放集: {id}")))
}

fn renumber(mods: &mut [PlaySetMod]) {
    for (position, item) in mods.iter_mut().enumerate() {
        item.position = position;
    }
}

/// Deterministic content revision for the Store-backed path. It replaces the
/// JSON file revision so snapshot / commit keeps detecting concurrent edits.
fn playsets_revision(playsets: &[PlaySet]) -> String {
    let bytes = serde_json::to_vec(playsets).unwrap_or_default();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn validate_playsets(playsets: &[PlaySet]) -> AppResult<()> {
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    let mut active_games = HashSet::new();
    for playset in playsets {
        if playset.id.trim().is_empty() || playset.game_id.trim().is_empty() {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "播放集缺少 id 或 game_id",
            ));
        }
        if !ids.insert(playset.id.to_ascii_lowercase()) {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("重复的播放集 id: {}", playset.id),
            ));
        }
        let name_key = format!(
            "{}|{}",
            playset.game_id.to_ascii_lowercase(),
            playset.name.to_ascii_lowercase()
        );
        if !names.insert(name_key) {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("同一游戏下存在同名播放集: {}", playset.name),
            ));
        }
        if playset.active && !active_games.insert(playset.game_id.to_ascii_lowercase()) {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "同一游戏同时存在多个激活播放集",
            ));
        }
        let mut mod_ids = HashSet::new();
        for item in &playset.mods {
            if !mod_ids.insert(item.mod_id.to_ascii_lowercase()) {
                return Err(AppError::new(
                    ErrorKind::InvalidData,
                    format!("播放集 {} 含重复 mod: {}", playset.name, item.mod_id),
                ));
            }
        }
    }
    Ok(())
}

fn is_ascii_digits(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|ch| ch.is_ascii_digit())
}

fn pdx_id_from_entry(entry: &ModEntry) -> Option<String> {
    let id = entry.id.trim();
    for prefix in ["pdx:", "pdx_mods:", "pdx/", "pdx_mods/", "paradox:"] {
        if id.to_ascii_lowercase().starts_with(prefix) {
            let value = &id[prefix.len()..];
            if !value.is_empty() && value.chars().all(|ch| ch.is_ascii_digit()) {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// Resolve an active playset for a game in a convenient UI-friendly shape.
pub fn active_for_game(service: &PlaySetService, game_id: &str) -> AppResult<Option<PlaySet>> {
    service.get_active_for_game(game_id)
}

#[allow(dead_code)]
fn _games_used(_: &GameInstallation) {
    let _ = games::canonical_game_id("hoi4");
}
