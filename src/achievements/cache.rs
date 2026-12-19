use super::*;
use super::icons::normalize_icon_name;
use super::icons::icon_stems;
use super::icons::resolve_icon_with_index;
use super::localization_refs::loc_lookup;
use super::localization_refs::humanize_identifier;
use super::types::Definition;
use super::types::CachedAchievement;


pub fn cache_path(game: &GameInstallation, data_root: &Path) -> PathBuf {
    data_root
        .join("achievement-cache")
        .join(format!("{}.json", game.id.to_ascii_lowercase()))
}

fn cache_candidates(game: &GameInstallation, data_root: &Path) -> Vec<PathBuf> {
    let mut candidates = vec![cache_path(game, data_root)];
    if let Some(app_id) = game.app_id {
        candidates.push(
            data_root
                .join("achievement-cache")
                .join(format!("{app_id}.json")),
        );
    }
    candidates
}

/// The `app_state` key of a game's achievement snapshot.
///
/// The one-time legacy import uses the same `achievement-cache/<file>` keys,
/// so imported JSON and new writes share one namespace.
pub fn snapshot_document_key(game_id: &str) -> String {
    format!(
        "achievement-cache/{}.json",
        game_id.trim().to_ascii_lowercase()
    )
}

/// Read a persisted snapshot through the unified store.
///
/// The game-id document wins; the Steam app-id document is the compatibility
/// alias used by older caches.
pub fn read_achievement_cache_from_store(
    store: &crate::store::Store,
    game_id: &str,
    app_id: Option<u32>,
) -> AppResult<Vec<AchievementEntry>> {
    let documents = store.repos().documents;
    let mut keys = vec![snapshot_document_key(game_id)];
    if let Some(app_id) = app_id {
        keys.push(snapshot_document_key(&app_id.to_string()));
    }
    for key in keys {
        let Some(text) = documents.get(&key)? else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            // A corrupt document is a cache miss, never a page failure.
            continue;
        };
        let entries = parse_cache_entries(&value);
        if !entries.is_empty() {
            return Ok(entries.iter().map(entry_from_cache).collect());
        }
    }
    Ok(Vec::new())
}

/// Write a snapshot through the unified store.
pub fn write_achievement_cache_to_store(
    store: &crate::store::Store,
    game_id: &str,
    entries: &[AchievementEntry],
) -> AppResult<()> {
    let text = serde_json::to_string_pretty(&cache_document(entries)).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("序列化成就缓存失败: {error}"),
        )
    })?;
    store
        .repos()
        .documents
        .put(&snapshot_document_key(game_id), &text)
}

fn value_string(value: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(found) = value.get(*key) {
            if let Some(text) = found.as_str() {
                if !text.trim().is_empty() {
                    return Some(text.trim().to_string());
                }
            }
            if let Some(number) = found.as_i64() {
                return Some(number.to_string());
            }
        }
    }
    None
}

fn value_bool(value: &Value, keys: &[&str]) -> bool {
    value_bool_opt(value, keys).unwrap_or(false)
}

/// A boolean that stays absent when the document has no such field, so a
/// missing unlock state is reported as unknown instead of locked.
fn value_bool_opt(value: &Value, keys: &[&str]) -> Option<bool> {
    for key in keys {
        match value.get(*key) {
            Some(Value::Bool(flag)) => return Some(*flag),
            Some(Value::String(text)) => {
                let text = text.trim().to_ascii_lowercase();
                if matches!(text.as_str(), "true" | "yes" | "1") {
                    return Some(true);
                }
                if matches!(text.as_str(), "false" | "no" | "0") {
                    return Some(false);
                }
            }
            Some(Value::Number(number)) => return Some(number.as_i64().unwrap_or(0) != 0),
            _ => {}
        }
    }
    None
}

fn value_f64(value: &Value, keys: &[&str]) -> Option<f64> {
    for key in keys {
        match value.get(*key) {
            Some(Value::Number(number)) => return number.as_f64(),
            Some(Value::String(text)) => {
                if let Ok(parsed) = text.trim().trim_end_matches('%').parse::<f64>() {
                    return Some(parsed);
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn parse_cache_entries(raw: &Value) -> Vec<CachedAchievement> {
    let items = if let Some(array) = raw.as_array() {
        array.as_slice()
    } else if let Some(array) = raw.get("entries").and_then(Value::as_array) {
        array.as_slice()
    } else if let Some(array) = raw
        .get("snapshot")
        .and_then(|snapshot| snapshot.get("entries"))
        .and_then(Value::as_array)
    {
        array.as_slice()
    } else if let Some(array) = raw.get("achievements").and_then(Value::as_array) {
        array.as_slice()
    } else {
        return Vec::new();
    };
    let mut output = Vec::new();
    for item in items {
        if !item.is_object() {
            continue;
        }
        let api_name = value_string(
            item,
            &[
                "api_name",
                "apiName",
                "id",
                "achievement_id",
                "achievementId",
                "steam_id",
            ],
        )
        .unwrap_or_default();
        if api_name.is_empty() {
            continue;
        }
        let name = value_string(item, &["name", "display_name", "displayName", "title"])
            .unwrap_or_else(|| humanize_identifier(&api_name));
        let description = value_string(
            item,
            &["description", "desc", "detail", "unlock_description"],
        )
        .unwrap_or_default();
        let unlocked = value_bool_opt(
            item,
            &[
                "unlocked",
                "is_unlocked",
                "isUnlocked",
                "achieved",
                "earned",
            ],
        );
        let unlock_time = value_string(
            item,
            &[
                "unlock_time",
                "unlockTime",
                "unlock_time_utc",
                "unlockTimeUtc",
                "unlocked_at",
                "unlockedAt",
                "time",
            ],
        );
        let global_percent = value_f64(
            item,
            &[
                "global_percent",
                "globalPercent",
                "percent",
                "global_unlock_percent",
            ],
        );
        let icon_path = value_string(item, &["icon_path", "iconPath"])
            .map(PathBuf::from);
        let icon_url = value_string(item, &["icon_url", "iconUrl"]);
        let hidden = value_bool(item, &["hidden", "is_hidden", "isHidden"]);
        output.push(CachedAchievement {
            api_name,
            name,
            description,
            unlocked: unlocked.unwrap_or(false),
            state_known: unlocked.is_some(),
            unlock_time,
            global_percent,
            icon_path,
            icon_url,
            hidden,
        });
    }
    output
}

pub(super) fn read_cache(
    game: &GameInstallation,
    data_root: &Path,
) -> (Option<PathBuf>, Vec<CachedAchievement>) {
    // The unified store owns new snapshots. The legacy JSON files below stay
    // a read-only fallback until their one-shot import is complete.
    if let Ok(store) = crate::app_data::shared_store(data_root) {
        let app_id = crate::steam::app_id_for_game(game);
        if let Ok(entries) = read_cached_achievements_from_store(&store, &game.id, app_id) {
            if !entries.is_empty() {
                return (Some(store.path().to_path_buf()), entries);
            }
        }
    }
    for path in cache_candidates(game, data_root) {
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
        let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
            continue;
        };
        let entries = parse_cache_entries(&value);
        if !entries.is_empty() {
            return (Some(path), entries);
        }
    }
    (None, Vec::new())
}

fn read_cached_achievements_from_store(
    store: &crate::store::Store,
    game_id: &str,
    app_id: Option<u32>,
) -> AppResult<Vec<CachedAchievement>> {
    let documents = store.repos().documents;
    let mut keys = vec![snapshot_document_key(game_id)];
    if let Some(app_id) = app_id {
        keys.push(snapshot_document_key(&app_id.to_string()));
    }
    for key in keys {
        let Some(text) = documents.get(&key)? else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let entries = parse_cache_entries(&value);
        if !entries.is_empty() {
            return Ok(entries);
        }
    }
    Ok(Vec::new())
}

pub(super) fn cache_lookup<'a>(
    cache: &'a [CachedAchievement],
    definition: &Definition,
) -> Option<&'a CachedAchievement> {
    let candidates = [
        definition.api_name.to_ascii_lowercase(),
        definition.block_name.to_ascii_lowercase(),
    ];
    cache.iter().find(|entry| {
        let api = entry.api_name.to_ascii_lowercase();
        candidates.iter().any(|candidate| candidate == &api)
            || normalize_icon_name(&api) == normalize_icon_name(&definition.api_name)
    })
}

pub(super) fn entry_from_definition(
    definition: &Definition,
    localization: &HashMap<String, String>,
    cached: Option<&CachedAchievement>,
    icon_directories: &[PathBuf],
    icon_index: &HashMap<String, PathBuf>,
) -> AchievementEntry {
    let unlocked = cached.map(|entry| entry.unlocked).unwrap_or(false);
    let localized_name = definition
        .name_key
        .as_deref()
        .and_then(|key| loc_lookup(localization, key))
        .map(str::to_string);
    let localized_desc = definition
        .description_key
        .as_deref()
        .and_then(|key| loc_lookup(localization, key))
        .map(str::to_string);
    let name = localized_name
        .or_else(|| {
            cached
                .map(|entry| entry.name.trim())
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| humanize_identifier(&definition.api_name));
    let description = localized_desc
        .or_else(|| {
            cached
                .map(|entry| entry.description.trim())
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_default();
    let icon_path = resolve_icon_with_index(
        icon_directories,
        icon_index,
        &icon_stems(&definition.api_name, &definition.block_name),
        unlocked,
    )
    .or_else(|| cached.and_then(|entry| entry.icon_path.clone()));
    AchievementEntry {
        api_name: definition.api_name.clone(),
        name,
        description,
        unlocked,
        unlock_time: cached.and_then(|entry| entry.unlock_time.clone()),
        global_percent: cached.and_then(|entry| entry.global_percent),
        icon_path,
        icon_url: cached.and_then(|entry| entry.icon_url.clone()),
        hidden: definition.hidden || cached.map(|entry| entry.hidden).unwrap_or(false),
    }
}

pub(super) fn entry_from_cache(entry: &CachedAchievement) -> AchievementEntry {
    AchievementEntry {
        api_name: entry.api_name.clone(),
        name: if entry.name.trim().is_empty() {
            humanize_identifier(&entry.api_name)
        } else {
            entry.name.clone()
        },
        description: entry.description.clone(),
        unlocked: entry.unlocked,
        unlock_time: entry.unlock_time.clone(),
        global_percent: entry.global_percent,
        icon_path: entry.icon_path.clone(),
        icon_url: entry.icon_url.clone(),
        hidden: entry.hidden,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CacheEntryOut<'a> {
    api_name: &'a str,
    name: &'a str,
    description: &'a str,
    unlocked: bool,
    unlock_time: &'a Option<String>,
    global_percent: Option<f64>,
    icon_path: Option<String>,
    icon_url: Option<&'a str>,
    hidden: bool,
}

#[derive(Serialize)]
struct CacheDocumentOut<'a> {
    version: u32,
    entries: Vec<CacheEntryOut<'a>>,
}

/// Persist a cache snapshot in the format consumed by `load_achievements`.
/// This is the bridge a Steamworks helper (or tests) can write to.
pub fn write_achievement_cache(
    game: &GameInstallation,
    data_root: &Path,
    entries: &[AchievementEntry],
) -> AppResult<PathBuf> {
    let path = cache_path(game, data_root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| AppError::path(parent, error))?;
    }
    let mut bytes = serde_json::to_vec_pretty(&cache_document(entries)).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("序列化成就缓存失败: {error}"),
        )
    })?;
    bytes.push(b'\n');
    atomic_write(&path, &bytes, None, false)?;
    Ok(path)
}

/// The on-disk and in-store document share one shape, so a migrated file is
/// read exactly like a fresh write.
fn cache_document(entries: &[AchievementEntry]) -> CacheDocumentOut<'_> {
    CacheDocumentOut {
        version: 1,
        entries: entries
            .iter()
            .map(|entry| CacheEntryOut {
                api_name: &entry.api_name,
                name: &entry.name,
                description: &entry.description,
                unlocked: entry.unlocked,
                unlock_time: &entry.unlock_time,
                global_percent: entry.global_percent,
                icon_path: entry
                    .icon_path
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned()),
                icon_url: entry.icon_url.as_deref(),
                hidden: entry.hidden,
            })
            .collect(),
    }
}
