//! Anonymous browsing. HTTP and cache entries are scoped to a Paradox game.

use super::catalog_game_id;
use crate::contracts::{AppError, AppResult, ErrorKind};
use crate::settings::SettingsStore;
use crate::workshop::{atomic_write, build_curl_command, WorkshopSort};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path};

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
    #[serde(default)]
    pub platform_version: String,
    #[serde(default)]
    pub repository_name: String,
    pub required_version: String,
    pub cover: String,
    pub updated: String,
    #[serde(default)]
    pub created: String,
    pub subscriptions: u64,
    #[serde(default)]
    pub ratings_total: u64,
    #[serde(default)]
    pub size: u64,
    pub tags: Vec<String>,
    pub images: Vec<String>,
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub forum_threads: Vec<ForumThread>,
    #[serde(default)]
    pub changelog: Vec<Change>,
    #[serde(default)]
    pub external_links: Vec<ExternalLink>,
    #[serde(default)]
    pub collaborators: Vec<Collaborator>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ForumThread {
    pub url: String,
    pub thread_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Change {
    pub platform_version: String,
    pub version: String,
    pub released: String,
    pub description: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Version {
    pub id: String,
    pub version: String,
    pub created: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExternalLink {
    pub url: String,
    pub kind: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Collaborator {
    pub name: String,
    pub role: String,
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
    detail_url(root, game, id, None)
}

pub fn detail_version(
    root: &Path,
    game: &str,
    id: &str,
    version: &str,
) -> AppResult<Snapshot<Item>> {
    if !valid_platform_id(version) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "Invalid Paradox Mod version",
        ));
    }
    detail_url(root, game, id, Some(version))
}

fn detail_url(
    root: &Path,
    game: &str,
    id: &str,
    version: Option<&str>,
) -> AppResult<Snapshot<Item>> {
    let game = game_namespace(game)?;
    if !valid_id(id) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "Invalid Paradox Mod ID",
        ));
    }
    let key = version.map_or_else(
        || format!("detail:{id}"),
        |version| format!("detail:{id}:version:{version}"),
    );
    cached(root, game, &key, || {
        let mut url = format!("{ENDPOINT}?modId={id}&os=windows&arch=x64");
        if let Some(version) = version {
            url.push_str("&modVersion=");
            url.push_str(version);
        }
        let raw = request(root, &url, None)?;
        parse_item(&raw["modDetail"], game)
            .filter(|item| {
                item.id == id && version.is_none_or(|version| item.platform_version == version)
            })
            .ok_or_else(|| {
                AppError::new(ErrorKind::NotFound, "Paradox Mod not found for this game")
            })
    })
}

pub fn versions(root: &Path, game: &str, id: &str) -> AppResult<Snapshot<Vec<Version>>> {
    let game = game_namespace(game)?;
    if !valid_id(id) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "Invalid Paradox Mod ID",
        ));
    }
    cached(root, game, &format!("versions:{id}"), || {
        let url = format!("{ENDPOINT}/versions?modId={id}");
        let raw = request(root, &url, None)?;
        parse_versions(&raw)
    })
}

pub fn forum_page(
    root: &Path,
    mod_id: i32,
    version: &str,
    thread_id: i32,
    page: u32,
) -> AppResult<super::sdk::ForumPage> {
    if mod_id <= 0 || thread_id <= 0 || page == 0 || !valid_platform_id(version) {
        return Err(invalid_response());
    }
    let limit = super::sdk::FORUM_PAGE_SIZE;
    let url = format!(
        "{ENDPOINT}/{mod_id}/versions/{version}/forums/threads/{thread_id}/posts?page={page}&limit={limit}"
    );
    let value = request_with_header(root, &url, None, Some("x-accept-version: 2"))?;
    serde_json::from_value(value).map_err(|_| invalid_response())
}

pub fn download_source_archive(
    root: &Path,
    game: &str,
    id: &str,
    version: &Version,
    destination: &Path,
) -> AppResult<()> {
    if game != "cities_skylines_2" || version.size == 0 || !destination.is_absolute() {
        return Err(AppError::unsupported("此版本没有可校验的 ZIP 下载"));
    }
    if destination.exists() {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "目标文件已存在，请选择新文件名",
        ));
    }
    let details = detail_version(root, game, id, &version.id)?;
    let name = &details.value.repository_name;
    let url = source_archive_url(name, &version.id).ok_or_else(invalid_response)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let staging = destination.with_file_name(format!(
        ".pdxnext-download-{}-{stamp}.tmp",
        std::process::id()
    ));
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staging)
        .map_err(|error| AppError::path(&staging, error))?;
    let result = (|| {
        let proxy = SettingsStore::new(root).load().effective_proxy();
        let status = build_curl_command("curl.exe", &url, &staging, "900", proxy.as_deref())
            .arg("--max-filesize")
            .arg(version.size.to_string())
            .output()
            .map_err(|error| AppError::io("启动 Paradox 版本下载", error))?;
        if !status.status.success() {
            return Err(AppError::new(
                ErrorKind::Network,
                "无法从 Paradox CDN 下载所选版本",
            ));
        }
        let mut file = fs::File::open(&staging).map_err(|error| AppError::path(&staging, error))?;
        let size = file
            .metadata()
            .map_err(|error| AppError::path(&staging, error))?
            .len();
        let mut signature = [0; 4];
        file.read_exact(&mut signature)
            .map_err(|error| AppError::path(&staging, error))?;
        if size != version.size || signature != *b"PK\x03\x04" {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "文件大小或 ZIP 格式与所选版本不符",
            ));
        }
        drop(file);
        // Publish exclusively after validation so an existing download cannot be replaced.
        fs::hard_link(&staging, destination).map_err(|error| AppError::path(destination, error))
    })();
    let _ = fs::remove_file(&staging);
    result
}

fn source_archive_url(name: &str, version: &str) -> Option<String> {
    let is_guid = name.len() == 36
        && name.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        });
    (is_guid && valid_platform_id(version)).then(|| format!(
        "https://modscontent.paradox-interactive.com/cities_skylines_2/{name}/content/sources/{name}_{version}.zip"
    ))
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

pub(crate) fn cached_download_size(root: &Path, game: &str, id: &str, version: &str) -> Option<u64> {
    let game = catalog_game_id(game)?;
    if !valid_id(id) || !valid_platform_id(version) {
        return None;
    }
    let path = cache_path(root, game, &format!("versions:{id}"));
    let bytes = fs::read(path).ok()?;
    let snapshot: Snapshot<Vec<Version>> = serde_json::from_slice(&bytes).ok()?;
    snapshot.value.into_iter()
        .find(|entry| entry.id == version && entry.size > 0)
        .map(|entry| entry.size)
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
    request_with_header(root, url, body, None)
}

fn request_with_header(
    root: &Path,
    url: &str,
    body: Option<&str>,
    header: Option<&str>,
) -> AppResult<Value> {
    let proxy = SettingsStore::new(root).load().effective_proxy();
    let mut command = build_curl_command("curl.exe", url, Path::new("-"), "12", proxy.as_deref());
    command.args([
        "--max-filesize",
        "8388608",
        "--header",
        "Accept: application/json",
    ]);
    if let Some(header) = header {
        command.args(["--header", header]);
    }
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
    let mut changelog: Vec<Change> = array("changelog").filter_map(parse_change).collect();
    changelog.sort_by_key(|change| {
        std::cmp::Reverse(change.platform_version.parse::<u64>().unwrap_or_default())
    });
    changelog.dedup_by(|a, b| a.platform_version == b.platform_version);
    Some(Item {
        id: id.to_owned(),
        name: if name.is_empty() { id.to_owned() } else { name },
        author: first(&["author"]),
        description: first(&["longDescription", "shortDescription"]),
        version: first(&["userModVersion"]),
        platform_version: ["modVersion", "latestVersion"]
            .into_iter()
            .filter_map(|key| number_text(&row[key]))
            .find(|version| valid_platform_id(version))
            .unwrap_or_default(),
        repository_name: first(&["name"]),
        required_version: first(&["requiredVersion"]),
        cover: first(&["displayImagePath"]),
        updated: first(&["latestUpdate", "updated"]),
        created: first(&["creationDate"]),
        subscriptions: row["installedCount"]
            .as_u64()
            .or_else(|| row["subscriptions"].as_u64())
            .unwrap_or_default(),
        ratings_total: row["ratingsTotal"].as_u64().unwrap_or_default(),
        size: number_text(&row["metadata"]["size_in_memory"])
            .and_then(|size| size.parse().ok())
            .unwrap_or_default(),
        tags: array("tags")
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        images: array("screenshots")
            .filter_map(|shot| shot["image"].as_str())
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(str::to_owned)
            .collect(),
        dependencies: array("requirements")
            .filter_map(|requirement| requirement["id"].as_str())
            .filter(|id| valid_id(id))
            .map(str::to_owned)
            .collect(),
        forum_threads: forum_threads(row),
        changelog,
        external_links: array("externalLinks")
            .filter_map(|link| {
                let url = link["url"]
                    .as_str()
                    .map(str::trim)
                    .filter(|url| !url.is_empty())?;
                Some(ExternalLink {
                    url: url.to_owned(),
                    kind: link["type"].as_str().unwrap_or_default().to_owned(),
                    name: link["displayName"].as_str().unwrap_or_default().to_owned(),
                })
            })
            .collect(),
        collaborators: array("collaborators")
            .filter_map(|person| {
                let name = person["username"].as_str()?.trim();
                (!name.is_empty()).then(|| Collaborator {
                    name: name.to_owned(),
                    role: person["title"].as_str().unwrap_or_default().to_owned(),
                })
            })
            .collect(),
    })
}

fn forum_threads(row: &Value) -> Vec<ForumThread> {
    let mut urls: Vec<&str> = Vec::new();
    if let Some(links) = row["forumLinks"].as_array() {
        urls.extend(links.iter().filter_map(Value::as_str));
    }
    if let Some(link) = row["forumLink"].as_str() {
        urls.push(link);
    }
    let mut seen = std::collections::HashSet::new();
    urls.into_iter()
        .map(str::trim)
        .filter(|url| !url.is_empty() && seen.insert(*url))
        .map(|url| ForumThread {
            url: url.to_owned(),
            thread_id: thread_id(url),
        })
        .collect()
}

fn thread_id(url: &str) -> Option<String> {
    let path = url.strip_prefix("https://forum.paradoxplaza.com/")?;
    let thread = path
        .strip_prefix("forum/threads/")
        .or_else(|| path.strip_prefix("threads/"))?;
    let slug = thread.split(['/', '?', '#']).next()?;
    let id = slug.rsplit_once('.').map_or(slug, |(_, id)| id);
    valid_id(id).then(|| id.to_owned())
}

fn parse_change(row: &Value) -> Option<Change> {
    let description = row["details"].as_str()?.to_owned();
    let platform_version =
        number_text(&row["modVersion"]).filter(|version| valid_platform_id(version))?;
    let version = row["userModVersion"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    Some(Change {
        platform_version,
        version,
        released: row["released"].as_str().unwrap_or_default().to_owned(),
        description,
    })
}

fn parse_version(row: &Value) -> Option<Version> {
    Some(Version {
        id: number_text(&row["id"]).filter(|version| valid_platform_id(version))?,
        version: row["userVersion"].as_str().unwrap_or_default().to_owned(),
        created: row["created"].as_str().unwrap_or_default().to_owned(),
        size: row["size"].as_u64().unwrap_or_default(),
    })
}

fn parse_versions(raw: &Value) -> AppResult<Vec<Version>> {
    let rows = raw["modVersions"].as_array().ok_or_else(invalid_response)?;
    let mut versions: Vec<Version> = rows.iter().filter_map(parse_version).collect();
    versions
        .sort_by_key(|version| std::cmp::Reverse(version.id.parse::<u64>().unwrap_or_default()));
    versions.dedup_by(|a, b| a.id == b.id);
    Ok(versions)
}

fn number_text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|number| number.to_string()))
}

fn valid_id(id: &str) -> bool {
    valid_platform_id(id)
}

fn valid_platform_id(id: &str) -> bool {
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
            "shortDescription": "Short summary",
            "longDescription": "Detailed description",
            "userModVersion": "1.2.3",
            "modVersion": "42",
            "requiredVersion": "1.6.*",
            "author": "Creator",
            "creationDate": "2026-12-01T01:00:00Z",
            "latestUpdate": "2026-12-23T01:00:00Z",
            "rating": 5,
            "ratingsTotal": 72,
            "subscriptions": 900,
            "metadata": {"size_in_memory": "1066208"},
            "requirements": [{"id":"9","productType":"mod"},{"id":"invalid"}],
            "screenshots": [
                {"image":"https://modscontent.paradox-interactive.com/image.jpg",
                 "thumbnail":"https://modscontent.paradox-interactive.com/thumb.jpg"},
                {"image":"", "thumbnail":"ignored"},
                {"image":"https://modscontent.paradox-interactive.com/second.jpg"}
            ],
            "forumLink": "https://forum.paradoxplaza.com/forum/threads/first.123/",
            "forumLinks": [
                "https://forum.paradoxplaza.com/forum/threads/first.123/",
                "https://forum.paradoxplaza.com/forum/threads/title.456/?view=latest#post-1"
            ],
            "changelog": [
                {"modVersion": 2, "userModVersion": "1.1", "released": "2026-12-02 01:02:03",
                 "details": "Older details", "size": 20},
                {"modVersion": 1, "userModVersion": "1.0", "released": "2026-12-01 01:02:03",
                 "details": "First details", "size": 10},
                {"modVersion": 3, "userModVersion": "1.2", "released": "2026-12-03 01:02:03",
                 "details": "Latest details", "size": 30}
            ],
            "externalLinks": [
                {"url":"https://github.com/example/mod", "type":"github", "displayName":null}
            ]
        });
        assert!(parse_item(&row, "ck3").is_none());
        let item = parse_item(&row, "cities_skylines_2").unwrap();
        assert_eq!(item.id, "12");
        assert_eq!(item.version, "1.2.3");
        assert_eq!(item.platform_version, "42");
        assert_eq!(item.description, "Detailed description");
        assert_eq!(item.required_version, "1.6.*");
        assert_eq!(item.created, "2026-12-01T01:00:00Z");
        assert_eq!(item.ratings_total, 72);
        assert_eq!(item.subscriptions, 900);
        assert_eq!(item.size, 1066208);
        assert_eq!(item.dependencies, ["9"]);
        assert_eq!(item.images.len(), 2);
        assert_eq!(item.forum_threads.len(), 2);
        assert_eq!(item.forum_threads[0].thread_id.as_deref(), Some("123"));
        assert_eq!(item.forum_threads[1].thread_id.as_deref(), Some("456"));
        assert_eq!(item.changelog.len(), 3);
        assert_eq!(item.changelog[0].description, "Latest details");
        assert_eq!(item.changelog[2].version, "1.0");
        assert_eq!(item.external_links[0].url, "https://github.com/example/mod");
        assert_eq!(item.external_links[0].kind, "github");
        assert!(item.external_links[0].name.is_empty());
    }

    #[test]
    fn reads_public_version_rows_and_sorts_newest_first() {
        let raw = json!({
            "modVersions": [
                {"created":"2024-03-15T06:44:09+08:00", "size":641530, "userVersion":"0.9", "id":2},
                {"created":"2026-11-16T10:42:55+08:00", "size":1066208, "userVersion":"1.0.15", "id":18},
                {"created":"2024-02-24T08:14:29+08:00", "size":641534, "userVersion":"0.1", "id":1}
            ]
        });
        let versions = parse_versions(&raw).unwrap();
        assert_eq!(versions.len(), 3);
        assert_eq!(versions[0].id, "18");
        assert_eq!(versions[0].version, "1.0.15");
        assert_eq!(versions[0].created, "2026-11-16T10:42:55+08:00");
        assert_eq!(versions[0].size, 1066208);
        assert_eq!(versions[2].id, "1");
        assert!(parse_versions(&json!({})).is_err());
        assert!(parse_versions(&json!({"modVersions":[]}))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn source_archive_url_uses_only_verified_repository_and_version_segments() {
        let name = "45fe8250-2815-4c0a-bb34-1f47918ba0de";
        assert_eq!(source_archive_url(name, "78"), Some(format!(
            "https://modscontent.paradox-interactive.com/cities_skylines_2/{name}/content/sources/{name}_78.zip"
        )));
        assert!(source_archive_url("../other", "78").is_none());
        assert!(source_archive_url(name, "78?x=79").is_none());
    }

    #[test]
    fn handles_missing_or_partial_detail_metadata() {
        let row = json!({
            "modId": "13", "game": "cities_skylines_2",
            "displayName": "Bare mod", "userModVersion": "", "modVersion": 7,
            "changelog": [
                {"modVersion": 7, "details": null},
                {"modVersion": "6", "details": "Kept"}
            ],
            "forumLinks": ["", "https://example.invalid/not-a-thread"]
        });
        let item = parse_item(&row, "cities_skylines_2").unwrap();
        assert_eq!(item.version, "");
        assert_eq!(item.platform_version, "7");
        assert_eq!(item.changelog.len(), 1);
        assert_eq!(item.changelog[0].platform_version, "6");
        assert!(item.changelog[0].version.is_empty());
        assert_eq!(item.forum_threads.len(), 1);
        assert_eq!(item.forum_threads[0].thread_id, None);
        assert!(item.external_links.is_empty());
    }

    #[test]
    fn reads_catalog_cache_written_before_detail_metadata_existed() {
        let item: Item = serde_json::from_value(json!({
            "id": "42", "name": "Saved mod", "author": "A", "description": "Old",
            "version": "1.0", "required_version": "", "cover": "", "updated": "",
            "subscriptions": 1, "tags": [], "images": [], "dependencies": []
        }))
        .unwrap();
        assert_eq!(item.version, "1.0");
        assert!(item.changelog.is_empty());
        assert!(item.forum_threads.is_empty());
        assert!(item.external_links.is_empty());
        assert_eq!(item.platform_version, "");
        assert_eq!(item.size, 0);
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
