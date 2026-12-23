//! Anonymous browsing. HTTP and cache entries are scoped to a Paradox game.

use super::catalog_game_id;
use crate::contracts::{AppError, AppResult, ErrorKind};
use crate::settings::SettingsStore;
use crate::workshop::{atomic_write, build_curl_command, WorkshopSort};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

const ENDPOINT: &str = "https://api.paradox-interactive.com/mods";
pub const PAGE_SIZE: u32 = 24;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Query {
    pub game: String,
    pub text: String,
    pub tags: Vec<String>,
    pub sort: WorkshopSort,
    pub page: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub author: String,
    pub description: String,
    pub version: String,
    pub required_version: String,
    pub cover: String,
    pub updated: String,
    pub subscriptions: u64,
    pub tags: Vec<String>,
    pub images: Vec<String>,
    pub dependencies: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Page {
    pub items: Vec<Item>,
    pub total: u64,
}

impl Page {
    pub fn pages(&self) -> u32 {
        u32::try_from(self.total.div_ceil(u64::from(PAGE_SIZE)).max(1)).unwrap_or(u32::MAX)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot<T> {
    pub value: T,
    pub fetched_ms: i64,
    #[serde(skip)]
    pub offline: bool,
}

pub fn browse(root: &Path, query: &Query) -> AppResult<Snapshot<Page>> {
    let game = game_namespace(&query.game)?;
    let sort = match query.sort {
        WorkshopSort::Relevance => "best",
        WorkshopSort::Trending | WorkshopSort::Subscribers => "popularity",
        WorkshopSort::TopRated => "rating",
        WorkshopSort::Recent => "created",
        WorkshopSort::Updated => "updated",
    };
    let mut body = json!({
        "gameNames": [game],
        "orderBy": "desc",
        "sortBy": sort,
        "pageSize": PAGE_SIZE,
        "page": query.page.saturating_sub(1),
        "states": ["published"]
    });
    if !query.text.trim().is_empty() {
        body["searchQuery"] = json!(query.text.trim());
    }
    if !query.tags.is_empty() {
        body["tags"] = json!(query.tags);
    }
    let body = body.to_string();
    cached(root, game, &format!("browse:{body}"), || {
        let raw = request(root, ENDPOINT, Some(&body))?;
        let mods = raw["mods"].as_array().ok_or_else(invalid_response)?;
        let total = raw["totalCount"].as_u64().ok_or_else(invalid_response)?;
        let items = mods
            .iter()
            .filter_map(|row| parse_item(row, game))
            .collect();
        Ok(Page { items, total })
    })
}

pub fn detail(root: &Path, game: &str, id: &str) -> AppResult<Snapshot<Item>> {
    let game = game_namespace(game)?;
    if !valid_id(id) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "Invalid Paradox Mod ID",
        ));
    }
    cached(root, game, &format!("detail:{id}"), || {
        let url = format!("{ENDPOINT}?modId={id}&os=windows&arch=x64");
        let raw = request(root, &url, None)?;
        parse_item(&raw["modDetail"], game)
            .filter(|item| item.id == id)
            .ok_or_else(|| {
                AppError::new(ErrorKind::NotFound, "Paradox Mod not found for this game")
            })
    })
}

pub fn cached_detail(root: &Path, game: &str, id: &str) -> Option<Item> {
    let game = catalog_game_id(game)?;
    if !valid_id(id) {
        return None;
    }
    let path = cache_path(root, game, &format!("detail:{id}"));
    let bytes = fs::read(path).ok()?;
    let entry: Snapshot<Item> = serde_json::from_slice(&bytes).ok()?;
    (entry.value.id == id).then_some(entry.value)
}

pub fn cached_names(root: &Path, game: &str) -> std::collections::HashMap<String, String> {
    let Some(game) = catalog_game_id(game) else {
        return Default::default();
    };
    let mut names = std::collections::HashMap::new();
    let Ok(entries) = fs::read_dir(root.join("paradox-catalog").join(game)) else {
        return Default::default();
    };
    for entry in entries.flatten() {
        let Ok(bytes) = fs::read(entry.path()) else {
            continue;
        };
        if let Ok(page) = serde_json::from_slice::<Snapshot<Page>>(&bytes) {
            for item in page.value.items {
                insert_name(&mut names, item, page.fetched_ms);
            }
        } else if let Ok(item) = serde_json::from_slice::<Snapshot<Item>>(&bytes) {
            insert_name(&mut names, item.value, item.fetched_ms);
        }
    }
    names
        .into_iter()
        .map(|(id, (name, _))| (id, name))
        .collect()
}

fn insert_name(
    names: &mut std::collections::HashMap<String, (String, i64)>,
    item: Item,
    fetched_ms: i64,
) {
    if item.name != item.id
        && names
            .get(&item.id)
            .is_none_or(|(_, date)| *date < fetched_ms)
    {
        names.insert(item.id, (item.name, fetched_ms));
    }
}

fn game_namespace(game: &str) -> AppResult<&'static str> {
    catalog_game_id(game)
        .ok_or_else(|| AppError::new(ErrorKind::Unsupported, "Paradox Mods catalog unavailable"))
}

fn request(root: &Path, url: &str, body: Option<&str>) -> AppResult<Value> {
    let proxy = SettingsStore::new(root).load().effective_proxy();
    let mut command = build_curl_command("curl.exe", url, Path::new("-"), "12", proxy.as_deref());
    command.args([
        "--max-filesize",
        "8388608",
        "--header",
        "Accept: application/json",
    ]);
    if let Some(body) = body {
        command.args([
            "--header",
            "Content-Type: application/json",
            "--data-binary",
            body,
        ]);
    }
    let output = command.output().map_err(|_| {
        AppError::new(
            ErrorKind::Io,
            "Could not start the Paradox Mods network request",
        )
    })?;
    if !output.status.success() {
        return Err(AppError::new(ErrorKind::Io, "Paradox Mods request failed"));
    }
    serde_json::from_slice(&output.stdout).map_err(|_| invalid_response())
}

fn cached<T: Serialize + DeserializeOwned>(
    root: &Path,
    game: &str,
    key: &str,
    fetch: impl FnOnce() -> AppResult<T>,
) -> AppResult<Snapshot<T>> {
    let path = cache_path(root, game, key);
    match fetch() {
        Ok(value) => {
            let entry = Snapshot {
                value,
                fetched_ms: crate::store::now_ms(),
                offline: false,
            };
            if let Ok(bytes) = serde_json::to_vec(&entry) {
                let _ = atomic_write(&path, &bytes);
            }
            Ok(entry)
        }
        Err(error) if error.kind == ErrorKind::Io => {
            let mut entry: Snapshot<T> = fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .ok_or(error)?;
            entry.offline = true;
            Ok(entry)
        }
        Err(error) => Err(error),
    }
}

fn cache_path(root: &Path, game: &str, key: &str) -> std::path::PathBuf {
    let file = format!("{:x}.json", Sha256::digest(key.as_bytes()));
    root.join("paradox-catalog").join(game).join(file)
}

fn parse_item(row: &Value, game: &str) -> Option<Item> {
    let id = row["modId"].as_str()?;
    if !valid_id(id) || row["game"].as_str() != Some(game) {
        return None;
    }
    let first = |keys: &[&str]| {
        keys.iter()
            .filter_map(|key| row[key].as_str())
            .find(|text| !text.trim().is_empty())
            .unwrap_or_default()
            .to_owned()
    };
    let array = |key: &str| row[key].as_array().into_iter().flatten();
    let name = first(&["displayName"]);
    Some(Item {
        id: id.to_owned(),
        name: if name.is_empty() { id.to_owned() } else { name },
        author: first(&["author"]),
        description: first(&["longDescription", "shortDescription"]),
        version: first(&["userModVersion", "latestVersion", "modVersion"]),
        required_version: first(&["requiredVersion"]),
        cover: first(&["displayImagePath"]),
        updated: first(&["latestUpdate", "updated"]),
        subscriptions: row["installedCount"]
            .as_u64()
            .or_else(|| row["subscriptions"].as_u64())
            .unwrap_or_default(),
        tags: array("tags")
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        images: array("screenshots")
            .filter_map(|shot| shot["image"].as_str())
            .map(str::to_owned)
            .collect(),
        dependencies: array("requirements")
            .filter_map(|requirement| requirement["id"].as_str())
            .filter(|id| valid_id(id))
            .map(str::to_owned)
            .collect(),
    })
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit())
}

fn invalid_response() -> AppError {
    AppError::new(ErrorKind::Io, "Invalid Paradox Mods catalog response")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_catalog_game_and_detail_fields() {
        let row = json!({
            "modId": "12",
            "game": "cities_skylines_2",
            "displayName": "A localizable title",
            "userModVersion": "1.2.3",
            "modVersion": "42",
            "latestUpdate": "2026-12-23T01:00:00Z",
            "requirements": [{"id":"9","productType":"mod"},{"id":"invalid"}],
            "screenshots": [{"image":"https://modscontent.paradox-interactive.com/image.jpg"}]
        });
        assert!(parse_item(&row, "ck3").is_none());
        let item = parse_item(&row, "cities_skylines_2").unwrap();
        assert_eq!(item.id, "12");
        assert_eq!(item.version, "1.2.3");
        assert_eq!(item.dependencies, ["9"]);
        assert_eq!(item.images.len(), 1);
    }

    #[test]
    fn disk_cache_is_timestamped_and_scoped_to_the_game_and_request() {
        let root = std::env::temp_dir().join(format!(
            "pdxnext-catalog-test-{}-{}",
            std::process::id(),
            crate::store::now_ms()
        ));
        let online = cached(&root, "ck3", "detail:42", || Ok("CK3".to_string())).unwrap();
        let offline = || Err::<String, _>(AppError::new(ErrorKind::Io, "offline"));
        let cached_item = cached(&root, "ck3", "detail:42", offline).unwrap();
        assert!(cached_item.offline);
        assert_eq!(cached_item.fetched_ms, online.fetched_ms);
        assert_eq!(cached_item.value, "CK3");
        assert!(cached(&root, "hoi4", "detail:42", offline).is_err());
        assert!(cached(&root, "ck3", "detail:43", offline).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
