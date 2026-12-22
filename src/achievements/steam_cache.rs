//! Read-only Steam client achievement cache.
//!
//! The signed in account's own Steam client data is the source of truth:
//!
//! - `querycache/achievements` holds the localized achievement schema, the
//!   account's unlock state with unlock times, and the global unlock
//!   percentages.
//! - `appcache/stats/UserGameStatsSchema_<appid>.bin` holds the same schema in
//!   Valve's binary key-value format and is the fallback when the query cache
//!   is absent.
//! - `appcache/stats/UserGameStats_<account>_<appid>.bin` holds the account's
//!   per-group unlock mask and unlock timestamps.
//!
//! The account is identified by the signed in Steam id, so data of other
//! accounts on the same machine is never mixed in. Nothing here writes to
//! Steam or changes achievement state.

use crate::contracts::GameInstallation;
use crate::steam::{app_id_for_game, find_steam_root, is_steam_running};
use flate2::read::GzDecoder;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Whether the account data behind the cache can be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SteamAccountState {
    /// The signed in account has data for this game.
    Available,
    /// Steam is not running, so no fresh data is expected.
    Offline,
    /// Steam is running but no account is signed in.
    NoAccount,
    /// An account is signed in but it has no data for this game.
    MissingData,
}

/// One achievement as reported by the Steam client's cache.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SteamCacheEntry {
    /// Steam's api name, for example `Pioneer`.
    pub id: String,
    /// Display name in the account's language.
    pub name: String,
    /// Display description in the account's language.
    pub description: String,
    /// `None` when the account state is unknown.
    pub unlocked: Option<bool>,
    /// Unlock time as Unix seconds.
    pub unlocked_at_unix_secs: Option<u64>,
    /// Percentage of all players that unlocked it.
    pub global_percent: Option<f64>,
    /// Local icon file, when Steam cached one on disk.
    pub icon: Option<PathBuf>,
    /// Remote icon published by Steam.
    pub icon_url: Option<String>,
    /// Whether the achievement stays hidden until it is unlocked.
    pub hidden: bool,
}

/// The complete achievement data set for one game.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SteamCacheSnapshot {
    pub entries: Vec<SteamCacheEntry>,
    pub account_available: bool,
    pub account_state: SteamAccountState,
    pub steam_running: bool,
    pub account_id: Option<u32>,
    pub steam_id: Option<u64>,
    pub schema_source: PathBuf,
    pub state_source: Option<PathBuf>,
    pub percent_source: Option<PathBuf>,
    pub updated_unix_secs: Option<u64>,
    pub language: String,
}

/// Why the Steam client cache could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SteamCacheError {
    /// No Steam installation was found.
    NoSteam,
    /// The game has no achievement schema in the cache.
    MissingSchema,
    /// The cache exists but could not be decoded.
    InvalidSchema(String),
}

/// Read the Steam client cache for a game.
pub(super) fn read(
    game: &GameInstallation,
    language: &str,
) -> Result<SteamCacheSnapshot, SteamCacheError> {
    let steam_root = find_steam_root().ok_or(SteamCacheError::NoSteam)?;
    let app_id = app_id_for_game(game).ok_or(SteamCacheError::MissingSchema)?;
    let account_id = active_account_id(&steam_root);
    let steam_running = is_steam_running();

    let binary_schema = read_binary_schema(&steam_root, app_id)?;
    let binary_state = account_id.and_then(|account| {
        read_binary_account_state(&steam_root, account, app_id)
    });

    let query_dir = account_id.map(|id| {
        steam_root
            .join("userdata")
            .join(id.to_string())
            .join("querycache/achievements")
    });
    let query_schema = query_dir
        .as_deref()
        .and_then(|dir| read_query_message(dir, app_id, "schema"));
    let query_state = query_dir
        .as_deref()
        .and_then(|dir| read_query_message(dir, app_id, "user_achievements"));
    // The unlock state is written per account. A message that belongs to a
    // different account must not be used for the signed in one.
    let query_state = match (query_state, account_id) {
        (Some(message), Some(account)) => {
            let owner = message
                .data
                .get("steamid")
                .and_then(Value::as_str)
                .and_then(|value| value.parse::<u64>().ok());
            match owner {
                Some(owner) if steam_id_belongs_to_account(owner, account) => Some(message),
                Some(_) => None,
                None => Some(message),
            }
        }
        (message, _) => message,
    };
    let query_percent = query_dir
        .as_deref()
        .and_then(|dir| read_query_message(dir, app_id, "globalpercentages"));

    // The query cache holds the account's language; the binary schema only
    // knows the languages the developer published.
    let used_language = query_schema
        .as_ref()
        .and_then(|message| message.data.get("language"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| language.to_string());
    let preferred = preferred_languages(&used_language);

    let query_rows = query_schema
        .as_ref()
        .map(|message| parse_query_schema(&message.data))
        .unwrap_or_default();
    let query_state_rows = query_state
        .as_ref()
        .map(|message| parse_query_state(&message.data))
        .unwrap_or_default();
    let percentages = query_percent
        .as_ref()
        .map(|message| parse_query_percent(&message.data))
        .unwrap_or_default();

    let schema_source = query_schema
        .as_ref()
        .map(|message| message.path.clone())
        .or_else(|| {
            Some(
                steam_root
                    .join("appcache/stats")
                    .join(format!("UserGameStatsSchema_{app_id}.bin")),
            )
        })
        .unwrap_or_default();

    let account_state = match account_id {
        None => SteamAccountState::NoAccount,
        Some(_) => {
            if binary_state.is_some() || !query_state_rows.is_empty() {
                SteamAccountState::Available
            } else if !steam_running {
                SteamAccountState::Offline
            } else {
                SteamAccountState::MissingData
            }
        }
    };

    // The complete data set is the union of both sources: the query cache
    // carries the account's language, the binary schema carries every row
    // the developer published.
    let mut rows: Vec<(u64, String)> = binary_schema
        .iter()
        .map(|row| (row.internal_key, row.api_name.clone()))
        .collect();
    for (internal_key, row) in &query_rows {
        if !rows.iter().any(|(key, _)| key == internal_key) {
            rows.push((*internal_key, row.api_name.clone()));
        }
    }

    let mut entries = Vec::with_capacity(rows.len());
    for (internal_key, api_name) in &rows {
        let row = binary_schema
            .iter()
            .find(|row| row.internal_key == *internal_key);
        let query = query_rows.get(internal_key);
        let query_state = query_state_rows
            .get(internal_key)
            .map(|value| (value.unlocked, value.unlock_time));
        let binary_unlocked = binary_state
            .as_ref()
            .and_then(|state| state.unlocked.get(internal_key).copied());
        let binary_time = binary_state
            .as_ref()
            .and_then(|state| state.unlock_times.get(internal_key).copied());
        let state: Option<(bool, Option<u64>)> = match (query_state, binary_unlocked) {
            (Some(value), _) => Some(value),
            (None, Some(unlocked)) => Some((unlocked, binary_time)),
            (None, None) => None,
        };
        let unlocked = match &state {
            Some((unlocked, _)) => Some(*unlocked),
            None => {
                if query_state_rows.is_empty() && binary_state.is_none() {
                    None
                } else {
                    Some(false)
                }
            }
        };
        let name = query
            .and_then(|row| row.name.clone())
            .filter(|value| !value.is_empty())
            .or_else(|| row.and_then(|row| row.localized_name(&preferred)))
            .unwrap_or_else(|| api_name.clone());
        let description = query
            .and_then(|row| row.description.clone())
            .filter(|value| !value.is_empty())
            .or_else(|| row.and_then(|row| row.localized_description(&preferred)))
            .unwrap_or_default();
        let hidden = query
            .map(|row| row.hidden)
            .or_else(|| row.map(|row| row.hidden))
            .unwrap_or(false);
        let icon_hash = if unlocked.unwrap_or(false) {
            query
                .and_then(|row| row.icon_achieved.as_deref())
                .and_then(hash_from_url)
                .or_else(|| row.and_then(|row| row.icon.clone()))
        } else {
            query
                .and_then(|row| row.icon_unachieved.as_deref())
                .and_then(hash_from_url)
                .or_else(|| row.and_then(|row| row.icon_gray.clone()))
        };
        let icon_url = if unlocked.unwrap_or(false) {
            query
                .and_then(|row| row.icon_achieved.clone())
                .or_else(|| {
                    row.as_ref()
                        .and_then(|row| row.icon.as_ref())
                        .map(|hash| icon_url_for(app_id, hash))
                })
        } else {
            query
                .and_then(|row| row.icon_unachieved.clone())
                .or_else(|| {
                    row.as_ref()
                        .and_then(|row| row.icon_gray.as_ref())
                        .map(|hash| icon_url_for(app_id, hash))
                })
        };
        entries.push(SteamCacheEntry {
            id: api_name.clone(),
            name,
            description,
            unlocked,
            unlocked_at_unix_secs: state.and_then(|(_, seconds)| seconds),
            global_percent: percentages.get(internal_key).copied(),
            icon: icon_hash
                .as_deref()
                .and_then(|hash| find_local_icon(&steam_root, app_id, hash)),
            icon_url,
            hidden,
        });
    }

    let updated = [
        query_state.as_ref().map(|message| message.rtime),
        query_percent.as_ref().map(|message| message.rtime),
        query_schema.as_ref().map(|message| message.rtime),
    ]
    .into_iter()
    .flatten()
    .max();

    Ok(SteamCacheSnapshot {
        entries,
        account_available: account_state == SteamAccountState::Available,
        account_state,
        steam_running,
        account_id,
        steam_id: query_state
            .as_ref()
            .and_then(|message| message.data.get("steamid"))
            .and_then(Value::as_str)
            .and_then(|value| value.parse::<u64>().ok()),
        schema_source,
        state_source: query_state
            .as_ref()
            .map(|message| message.path.clone())
            .or_else(|| {
                account_id.map(|account| {
                    steam_root
                        .join("appcache/stats")
                        .join(format!("UserGameStats_{account}_{app_id}.bin"))
                })
            }),
        percent_source: query_percent.as_ref().map(|message| message.path.clone()),
        updated_unix_secs: updated,
        language: used_language,
    })
}

/// The languages to try, most preferred first.
fn preferred_languages(language: &str) -> Vec<String> {
    let normalized = language.trim().to_ascii_lowercase().replace('-', "_");
    let primary = match normalized.as_str() {
        "schinese" | "simp_chinese" | "zh" | "zh_cn" | "zh_hans" | "chinese" => "schinese",
        "english" | "en" | "en_us" => "english",
        other => other,
    };
    vec![primary.to_string(), "schinese".to_string(), "english".to_string()]
}

/// Whether a 64 bit Steam id belongs to the given 32 bit account.
fn steam_id_belongs_to_account(steam_id: u64, account_id: u32) -> bool {
    const INDIVIDUAL_BASE: u64 = 76_561_197_960_265_728;
    if steam_id >= INDIVIDUAL_BASE && steam_id < INDIVIDUAL_BASE + (1u64 << 32) {
        (steam_id - INDIVIDUAL_BASE) as u32 == account_id
    } else {
        ((steam_id >> 32) & 0xffff_ffff) as u32 == account_id
    }
}

/// A decoded cache message.
struct CachedMessage {
    path: PathBuf,
    rtime: u64,
    data: Value,
}

/// Find and decode one query cache message for an app.
fn read_query_message(dir: &Path, app_id: u32, kind: &str) -> Option<CachedMessage> {
    let prefix = format!("achievements_{app_id}_{kind}");
    let mut candidates: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(&prefix))
        })
        .collect();
    candidates.sort();
    // Several cache generations can share the prefix. The newest message
    // wins, so a stale file never shadows a fresh one.
    candidates.reverse();
    let mut best: Option<CachedMessage> = None;
    for path in candidates {
        let Some(bytes) = fs::read(&path).ok() else {
            continue;
        };
        let Some(text) = decode_message(&bytes) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let data = value.get("data").cloned().unwrap_or(Value::Null);
        if data.is_null() {
            continue;
        }
        let rtime = value.get("rtime").and_then(Value::as_u64).unwrap_or(0);
        let message = CachedMessage {
            path,
            rtime,
            data,
        };
        let better = best
            .as_ref()
            .is_none_or(|current| message.rtime > current.rtime);
        if better {
            best = Some(message);
        }
    }
    best
}

/// Decode a cached message, which is gzip compressed JSON.
fn decode_message(bytes: &[u8]) -> Option<String> {
    if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        let mut decoder = GzDecoder::new(bytes);
        let mut text = String::new();
        decoder.read_to_string(&mut text).ok()?;
        Some(text)
    } else {
        Some(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// One achievement row of the binary schema.
struct BinaryRow {
    /// Steam's internal key, `group * 256 + bit`.
    internal_key: u64,
    api_name: String,
    names: BTreeMap<String, String>,
    descriptions: BTreeMap<String, String>,
    hidden: bool,
    icon: Option<String>,
    icon_gray: Option<String>,
}

impl BinaryRow {
    fn localized_name(&self, languages: &[String]) -> Option<String> {
        languages
            .iter()
            .find_map(|language| self.names.get(language).cloned())
    }

    fn localized_description(&self, languages: &[String]) -> Option<String> {
        languages
            .iter()
            .find_map(|language| self.descriptions.get(language).cloned())
    }
}

/// One achievement row of the query cache schema.
struct QueryRow {
    api_name: String,
    name: Option<String>,
    description: Option<String>,
    hidden: bool,
    icon_achieved: Option<String>,
    icon_unachieved: Option<String>,
}

/// The account's unlock state for one achievement.
struct StateRow {
    unlocked: bool,
    unlock_time: Option<u64>,
}

/// Parse the query cache schema, keyed by Steam's internal key.
fn parse_query_schema(data: &Value) -> HashMap<u64, QueryRow> {
    let mut output = HashMap::new();
    let Some(groups) = data.get("groups").and_then(Value::as_array) else {
        return output;
    };
    for group in groups {
        let Some(items) = group.get("achievements").and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            let Some(api_name) = item.get("api_name").and_then(Value::as_str) else {
                continue;
            };
            let Some(internal_key) = item.get("internal_key").and_then(Value::as_u64) else {
                continue;
            };
            output.insert(
                internal_key,
                QueryRow {
                    api_name: api_name.to_string(),
                    name: item
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty())
                        .map(str::to_string),
                    description: item
                        .get("description")
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty())
                        .map(str::to_string),
                    hidden: item
                        .get("hidden")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    icon_achieved: item
                        .get("icon_achieved")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    icon_unachieved: item
                        .get("icon_unachieved")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                },
            );
        }
    }
    output
}

/// Parse the account's unlock state from the query cache.
fn parse_query_state(data: &Value) -> HashMap<u64, StateRow> {
    let mut output = HashMap::new();
    let Some(items) = data.get("achievements").and_then(Value::as_object) else {
        return output;
    };
    for (key, item) in items {
        let Ok(internal_key) = key.parse::<u64>() else {
            continue;
        };
        output.insert(
            internal_key,
            StateRow {
                unlocked: item.get("unlocked").and_then(Value::as_bool).unwrap_or(false),
                unlock_time: item
                    .get("unlock_time")
                    .and_then(Value::as_u64)
                    .filter(|value| *value > 0),
            },
        );
    }
    output
}

/// Parse the global unlock percentages, keyed by Steam's internal key.
fn parse_query_percent(data: &Value) -> HashMap<u64, f64> {
    let mut output = HashMap::new();
    let Some(items) = data.get("percentages").and_then(Value::as_object) else {
        return output;
    };
    for (key, value) in items {
        let Ok(internal_key) = key.parse::<u64>() else {
            continue;
        };
        if let Some(percent) = value.as_f64().filter(|percent| percent.is_finite()) {
            output.insert(internal_key, percent.clamp(0.0, 100.0));
        }
    }
    output
}

/// The file name part of a Steam community asset URL.
fn hash_from_url(url: &str) -> Option<String> {
    url.rsplit('/').next().filter(|name| !name.is_empty()).map(str::to_string)
}

/// The public URL of an achievement icon.
fn icon_url_for(app_id: u32, hash: &str) -> String {
    format!(
        "https://shared.steamstatic.com/community_assets/images/apps/{app_id}/{hash}"
    )
}

/// Find an icon file Steam cached on disk.
fn find_local_icon(steam_root: &Path, app_id: u32, hash: &str) -> Option<PathBuf> {
    let directories = [
        steam_root
            .join("appcache/librarycache")
            .join(app_id.to_string()),
        steam_root.join("appcache/librarycache"),
    ];
    for directory in directories {
        let candidate = directory.join(hash);
        if candidate.is_file() {
            return Some(candidate);
        }
        // Steam stores cached art with an image extension even when the
        // schema only carries the bare hash.
        for extension in ["jpg", "png"] {
            let candidate = directory.join(format!("{hash}.{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
/// The account's unlock mask and timestamps from the binary stats cache.
struct BinaryState {
    unlocked: HashMap<u64, bool>,
    unlock_times: HashMap<u64, u64>,
}

/// Read the binary achievement schema of an app.
fn read_binary_schema(steam_root: &Path, app_id: u32) -> Result<Vec<BinaryRow>, SteamCacheError> {
    let path = steam_root
        .join("appcache/stats")
        .join(format!("UserGameStatsSchema_{app_id}.bin"));
    let bytes = fs::read(&path).map_err(|_| SteamCacheError::MissingSchema)?;
    let root = parse_key_values(&bytes)
        .ok_or_else(|| SteamCacheError::InvalidSchema("成就结构无法解析".to_string()))?;
    let Some(stats) = root
        .children
        .values()
        .find_map(|node| node.children.get("stats"))
    else {
        return Err(SteamCacheError::MissingSchema);
    };
    let mut rows = Vec::new();
    for (group_name, group) in &stats.children {
        let Ok(group_index) = group_name.parse::<u64>() else {
            continue;
        };
        let Some(bits) = group.children.get("bits") else {
            continue;
        };
        for (bit_name, bit) in &bits.children {
            let Ok(bit_index) = bit_name.parse::<u64>() else {
                continue;
            };
            let Some(api_name) = bit.children.get("name").and_then(|node| node.text()) else {
                continue;
            };
            let display = bit.children.get("display");
            let names = language_map(display, "name");
            let descriptions = language_map(display, "desc");
            let hidden = display
                .and_then(|node| node.children.get("hidden"))
                .and_then(|node| node.number())
                .map(|value| value != 0)
                .unwrap_or(false);
            rows.push(BinaryRow {
                internal_key: group_index * 256 + bit_index,
                api_name,
                names,
                descriptions,
                hidden,
                icon: display
                    .and_then(|node| node.children.get("icon"))
                    .and_then(|node| node.text()),
                icon_gray: display
                    .and_then(|node| node.children.get("icon_gray"))
                    .and_then(|node| node.text()),
            });
        }
    }
    if rows.is_empty() {
        return Err(SteamCacheError::MissingSchema);
    }
    Ok(rows)
}

/// The localized strings of one display field.
fn language_map(display: Option<&KvNode>, field: &str) -> BTreeMap<String, String> {
    let mut output = BTreeMap::new();
    let Some(node) = display.and_then(|node| node.children.get(field)) else {
        return output;
    };
    for (language, value) in &node.children {
        if let Some(text) = value.text() {
            output.insert(language.clone(), text);
        }
    }
    output
}

/// Read the account's unlock mask and timestamps from the binary stats cache.
fn read_binary_account_state(
    steam_root: &Path,
    account_id: u32,
    app_id: u32,
) -> Option<BinaryState> {
    let path = steam_root
        .join("appcache/stats")
        .join(format!("UserGameStats_{account_id}_{app_id}.bin"));
    let bytes = fs::read(&path).ok()?;
    let root = parse_key_values(&bytes)?;
    let cache = root.children.get("cache").unwrap_or(&root);
    let mut state = BinaryState {
        unlocked: HashMap::new(),
        unlock_times: HashMap::new(),
    };
    for (group_name, group) in &cache.children {
        let Ok(group_index) = group_name.parse::<u64>() else {
            continue;
        };
        let Some(mask) = group.children.get("data").and_then(|node| node.number()) else {
            continue;
        };
        let mask = mask as u32;
        let times = group.children.get("AchievementTimes");
        for bit in 0..32u64 {
            let internal_key = group_index * 256 + bit;
            state
                .unlocked
                .insert(internal_key, mask & (1u32 << bit) != 0);
            if let Some(seconds) = times
                .and_then(|node| node.children.get(&bit.to_string()))
                .and_then(|node| node.number())
            {
                state.unlock_times.insert(internal_key, seconds as u64);
            }
        }
    }
    Some(state)
}

/// A node of Valve's binary key-value format.
#[derive(Default, Debug)]
struct KvNode {
    values: Vec<Vec<u8>>,
    children: BTreeMap<String, KvNode>,
}

impl KvNode {
    fn text(&self) -> Option<String> {
        self.values.first().and_then(|value| {
            std::str::from_utf8(value)
                .ok()
                .map(|text| text.trim_end_matches('\0').to_string())
                .filter(|text| !text.is_empty())
        })
    }

    fn number(&self) -> Option<i64> {
        self.values.first().and_then(|value| {
            if value.len() == 4 {
                let bytes: [u8; 4] = value.clone().try_into().ok()?;
                Some(i64::from(i32::from_le_bytes(bytes)))
            } else {
                self.text().and_then(|text| text.parse().ok())
            }
        })
    }
}

fn parse_key_values(bytes: &[u8]) -> Option<KvNode> {
    KvCursor::new(bytes).node()
}

struct KvCursor<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> KvCursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn node(&mut self) -> Option<KvNode> {
        let mut node = KvNode::default();
        while self.position < self.bytes.len() {
            let kind = *self.bytes.get(self.position)?;
            if kind == 0x08 {
                return Some(node);
            }
            self.position += 1;
            let name = self.cstring()?;
            if name.is_empty() {
                return Some(node);
            }
            let name = String::from_utf8_lossy(&name).into_owned();
            match kind {
                0x00 => {
                    let child = self.node()?;
                    node.children.insert(name, child);
                }
                0x01 => {
                    let value = self.cstring()?;
                    node.children.insert(
                        name,
                        KvNode {
                            values: vec![value],
                            ..KvNode::default()
                        },
                    );
                }
                0x02 => {
                    // Valve's binary key-values store 32 bit integers as four
                    // little endian bytes.
                    let value = self.read_u32()?.to_le_bytes().to_vec();
                    node.children.insert(
                        name,
                        KvNode {
                            values: vec![value],
                            ..KvNode::default()
                        },
                    );
                }
                _ => return None,
            }
        }
        Some(node)
    }

    fn cstring(&mut self) -> Option<Vec<u8>> {
        let rest = self.bytes.get(self.position..)?;
        let end = rest.iter().position(|byte| *byte == 0)?;
        let value = rest[..end].to_vec();
        self.position += end + 1;
        Some(value)
    }

    fn read_u32(&mut self) -> Option<u32> {
        let bytes = self.bytes.get(self.position..self.position + 4)?;
        self.position += 4;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    }
}

/// The account id of the signed in Steam account.
fn active_account_id(steam_root: &Path) -> Option<u32> {
    // The registry stores the account id as a DWORD, which `reg query` prints
    // in hexadecimal. A zero value means no account is signed in, and no
    // other user directory may stand in for it.
    if let Some(value) = registry_active_account() {
        if value != 0 {
            return Some(value);
        }
        return None;
    }
    // An unknown or missing account id must never fall back to another user
    // directory: that would attribute another account's data to this one.
    let _ = steam_root;
    None
}

/// Read the signed in account id from the registry.
pub(super) fn registry_active_account() -> Option<u32> {
    let mut command = Command::new("reg");
    command.args([
        "query",
        r"HKCU\Software\Valve\Steam\ActiveProcess",
        "/v",
        "ActiveUser",
    ]);
    crate::updates::hide_console(&mut command);
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().find_map(|line| {
        let (_, tail) = line.split_once("REG_DWORD")?;
        let value = tail.trim();
        if let Some(hex) = value.strip_prefix("0x").or_else(|| value.strip_prefix("0X")) {
            return u32::from_str_radix(hex, 16).ok();
        }
        value.parse::<u32>().ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::{Capabilities, SupportLevel};

    fn game(id: &str, app_id: Option<u32>) -> GameInstallation {
        GameInstallation {
            id: id.to_string(),
            raw_game_id: id.to_string(),
            display_name: id.to_string(),
            version: String::new(),
            raw_version: String::new(),
            install_root: PathBuf::new(),
            app_id,
            launcher_settings_path: PathBuf::new(),
            user_data_dir: PathBuf::new(),
            exe_path: PathBuf::new(),
            exe_args: Vec::new(),
            format_version: String::new(),
            support: SupportLevel::Full,
            capabilities: Capabilities::for_game(id, SupportLevel::Full),
            theme_file: None,
            dlc_path: PathBuf::new(),
            mod_path: PathBuf::new(),
            discovery_source: "test".to_string(),
            missing: false,
        }
    }

    /// The expected counts come from the installed games themselves.
    const EXPECTED: [(&str, usize, usize); 3] = [
        ("cities_skylines", 135, 22),
        ("victoria3", 152, 27),
        ("ck3", 218, 55),
    ];

    #[test]
    #[ignore = "reads the signed in Steam account; counts change with account progress"]
    fn reads_real_steam_achievement_cache() {
        for (id, total, unlocked) in EXPECTED {
            let snapshot = match read(&game(id, None), "english") {
                Ok(value) => value,
                Err(error) => {
                    eprintln!("{id}: unavailable: {error:?}");
                    continue;
                }
            };
            let unlocked_count = snapshot
                .entries
                .iter()
                .filter(|entry| entry.unlocked == Some(true))
                .count();
            eprintln!(
                "{id}: total={} unlocked={} account={:?} language={} schema={}",
                snapshot.entries.len(),
                unlocked_count,
                snapshot.account_state,
                snapshot.language,
                snapshot.schema_source.display()
            );
            assert_eq!(snapshot.entries.len(), total);
            assert_eq!(unlocked_count, unlocked);
            assert!(snapshot.account_available);
            let stamped = snapshot
                .entries
                .iter()
                .filter(|entry| entry.unlocked_at_unix_secs.is_some())
                .count();
            assert_eq!(stamped, unlocked);
        }
    }

    #[test]
    #[ignore = "reads the signed in Steam account; values change with account progress"]
    fn steam_cache_entries_carry_names_percentages_and_times() {
        let Ok(snapshot) = read(&game("cities_skylines", None), "english") else {
            return;
        };
        let pioneer = snapshot
            .entries
            .iter()
            .find(|entry| entry.id == "Pioneer")
            .expect("Pioneer achievement");
        assert_eq!(pioneer.name, "先锋");
        assert_eq!(pioneer.description, "创建您的第一座城市。");
        assert_eq!(pioneer.unlocked, Some(true));
        assert_eq!(
            pioneer.unlocked_at_unix_secs,
            Some(1_601_791_547),
            "unlock time must match the Steam account data"
        );
        assert!(
            pioneer.global_percent.is_some(),
            "global percentage must come from the client cache"
        );
    }

    #[test]
    fn binary_key_values_parse_masks_and_times() {
        // Valve's binary key-values: `0x00` opens a compound, `0x01` a
        // string and `0x02` a 32 bit little endian integer.
        let bytes = b"\x00cache\x00\x02crc\x00\x04\x00\x00\x00\x00group1\x00\x02data\x00\x01\x00\x00\x00\x00AchievementTimes\x00\x021\x00\x05\x00\x00\x00\x08\x08";
        let root = parse_key_values(bytes).unwrap();
        assert!(root.children.contains_key("cache"));
        let cache = root.children.get("cache").unwrap();
        let mask = cache.children.get("group1").unwrap().children.get("data").unwrap();
        assert_eq!(mask.number(), Some(1));
        let times = cache
            .children
            .get("group1")
            .unwrap()
            .children
            .get("AchievementTimes")
            .unwrap();
        assert_eq!(times.children.get("1").unwrap().number(), Some(5));
    }

    #[test]
    fn missing_game_reports_missing_schema() {
        let mut installation = game("cities_skylines", Some(4_294_000_000));
        installation.app_id = Some(4_294_000_000);
        let expected = if find_steam_root().is_some() {
            SteamCacheError::MissingSchema
        } else {
            SteamCacheError::NoSteam
        };
        assert_eq!(read(&installation, "english").unwrap_err(), expected);
        let temp = std::env::temp_dir().join(format!(
            "pdxnext-missing-schema-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(&temp).unwrap();
        assert_eq!(
            read_binary_schema(&temp, 4_294_000_000).err(),
            Some(SteamCacheError::MissingSchema)
        );
        let _ = fs::remove_dir_all(&temp);
    }
}
