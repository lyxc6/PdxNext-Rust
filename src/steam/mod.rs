//! Local-first Steam discovery.
//!
//! Reads the Windows Steam install location, `libraryfolders.vdf`, and
//! `appmanifest_<appid>.acf` files. No network or Steamworks session is needed.

pub mod host;
pub mod cloud;

use crate::contracts::{AppError, AppResult, ErrorKind, GameInstallation};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const STEAM_APP_IDS: &[(&str, u32)] = &[
    ("ck3", 1158310),
    ("stellaris", 281990),
    ("hoi4", 394360),
    ("eu4", 236850),
    ("victoria3", 529340),
    ("cities_skylines_2", 949230),
    ("cities_skylines", 255710),
    ("eu5", 3450310),
    ("prison_architect_pc_console", 233450),
    ("prison_architect", 233450),
    ("imperator_rome", 859580),
    ("ck2", 203770),
    ("victoria2", 42960),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepotRecord {
    pub depot_id: u32,
    pub dlc_app_id: Option<u32>,
    pub size: u64,
    pub manifest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppManifest {
    pub app_id: u32,
    pub name: String,
    pub install_dir: String,
    pub install_path: PathBuf,
    pub state_flags: u32,
    pub size_on_disk: u64,
    pub last_owner: Option<String>,
    pub disabled_dlc: Vec<String>,
    pub installed_depots: Option<Vec<DepotRecord>>,
    pub knows_dlc_depots: bool,
    pub build_id: Option<String>,
    pub source_path: PathBuf,
}

impl AppManifest {
    pub fn is_installed(&self) -> bool {
        self.state_flags & 4 == 4
    }

    pub fn installed_dlc_app_ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self
            .installed_depots
            .iter()
            .flatten()
            .filter_map(|depot| depot.dlc_app_id)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    pub fn disabled_dlc_contains(&self, id: &str) -> bool {
        self.disabled_dlc.iter().any(|item| item == id)
    }
}

/// Canonical game id aliases used by the launcher and Steam mappings.
pub fn canonical_game_id(game_id: &str) -> String {
    let lowered = game_id.trim().to_ascii_lowercase();
    match lowered.as_str() {
        "cities_v2" | "cities-skylines" | "cities_skylines" => "cities_skylines".to_string(),
        "prison-architect" | "prison_architect" => "prison_architect_pc_console".to_string(),
        "imperator" | "imperator-rome" | "imperator_rome" => "imperator_rome".to_string(),
        _ => lowered,
    }
}

/// Known Steam app id for a canonical or alias game id.
pub fn known_app_id(game_id: &str) -> Option<u32> {
    let canonical = canonical_game_id(game_id);
    STEAM_APP_IDS
        .iter()
        .find_map(|(name, app_id)| (*name == canonical).then_some(*app_id))
}

/// Resolve the Steam app id for a game: installation metadata first, then the
/// product's known-game table, then an appmanifest next to the install root.
pub fn app_id_for_game(game: &GameInstallation) -> Option<u32> {
    if let Some(app_id) = game.app_id.filter(|id| *id > 0) {
        return Some(app_id);
    }
    for key in [&game.id, &game.raw_game_id] {
        if let Some(app_id) = known_app_id(key) {
            return Some(app_id);
        }
    }
    let lowered = game
        .install_root
        .file_name()?
        .to_string_lossy()
        .to_ascii_lowercase();
    if lowered.contains("victoria 3") {
        Some(529340)
    } else if lowered.contains("hearts of iron iv") {
        Some(394360)
    } else if lowered.contains("crusader kings iii") {
        Some(1158310)
    } else if lowered.contains("stellaris") {
        Some(281990)
    } else if lowered.contains("europa universalis iv") {
        Some(236850)
    } else if lowered.contains("europa universalis v") {
        Some(3450310)
    } else {
        None
    }
}

/// Find the game's `appmanifest_<appid>.acf` in any discovered Steam library.
pub fn find_appmanifest(libraries: &[PathBuf], app_id: u32) -> Option<PathBuf> {
    libraries
        .iter()
        .map(|root| {
            root.join("steamapps")
                .join(format!("appmanifest_{app_id}.acf"))
        })
        .find(|path| path.is_file())
}

pub fn find_game_appmanifest(game: &GameInstallation, libraries: &[PathBuf]) -> Option<PathBuf> {
    let app_id = app_id_for_game(game)?;
    if let Some(library_root) = game
        .install_root
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
    {
        let direct = library_root
            .join("steamapps")
            .join(format!("appmanifest_{app_id}.acf"));
        if direct.is_file() {
            return Some(direct);
        }
    }
    find_appmanifest(libraries, app_id)
}

/// Read the Windows Steam install root from the registry, with environment
/// overrides and default install locations as offline fallbacks.
///
/// Environment overrides are always read live so tests and portable runs can
/// swap roots safely. The registry and default-path probe is memoized per
/// process to avoid spawning `reg.exe` repeatedly on UI or asset paths.
pub fn find_steam_root() -> Option<PathBuf> {
    if let Some(override_root) = std::env::var_os("PDXNEXT_STEAM_ROOT") {
        let path = PathBuf::from(override_root);
        if path.is_dir() {
            return Some(path);
        }
    }
    static CACHED_STEAM_ROOT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    CACHED_STEAM_ROOT.get_or_init(probe_steam_root).clone()
}

fn probe_steam_root() -> Option<PathBuf> {
    for (key, value) in [
        (r"HKCU\Software\Valve\Steam", "SteamPath"),
        (r"HKLM\SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
        (r"HKLM\SOFTWARE\Valve\Steam", "InstallPath"),
    ] {
        if let Some(path) = read_registry_string(key, value) {
            let normalized = normalize_windows_path(&path);
            if normalized.is_dir() {
                return Some(normalized);
            }
        }
    }
    let mut defaults = Vec::new();
    if let Some(value) = std::env::var_os("ProgramFiles(x86)") {
        defaults.push(PathBuf::from(value).join("Steam"));
    }
    if let Some(value) = std::env::var_os("ProgramFiles") {
        defaults.push(PathBuf::from(value).join("Steam"));
    }
    if let Some(value) = std::env::var_os("LOCALAPPDATA") {
        defaults.push(PathBuf::from(value).join("Steam"));
    }
    defaults.into_iter().find(|path| path.is_dir())
}

fn read_registry_string(key: &str, value: &str) -> Option<String> {
    let mut command = Command::new("reg");
    command.args(["query", key, "/v", value]);
    crate::updates::hide_console(&mut command);
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().find_map(|line| {
        let (_, tail) = line.split_once("REG_SZ")?;
        let value = tail.trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}

fn normalize_windows_path(text: &str) -> PathBuf {
    let trimmed = text.trim().trim_end_matches(['\\', '/']);
    let converted = if cfg!(windows) {
        trimmed.replace('/', "\\")
    } else {
        trimmed.to_string()
    };
    PathBuf::from(converted)
}

/// Discover all existing Steam library roots in a stable, de-duplicated order.
///
/// Sources: registry (`libraryfolders.vdf` + Steam root), the
/// `PDXNEXT_STEAM_ROOT`/`PDXNEXT_STEAM_LIBRARIES` test overrides, and default
/// Steam install locations. Missing registry entries are normal offline states.
pub fn discover_libraries() -> AppResult<Vec<PathBuf>> {
    let mut candidates = Vec::new();
    if let Some(root) = find_steam_root() {
        let vdf = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = fs::read_to_string(&vdf) {
            candidates.extend(parse_library_folders_vdf(&text));
        }
        candidates.push(root);
    }
    if let Some(extra) = std::env::var_os("PDXNEXT_STEAM_LIBRARIES") {
        candidates.extend(std::env::split_paths(&extra));
    }
    let resolved = resolve_libraries(candidates);
    if resolved.is_empty() {
        // No Steam installation is an expected empty state, not a hard error.
        return Ok(Vec::new());
    }
    Ok(resolved)
}

/// Filter candidates to existing directories, normalize separators, and
/// de-duplicate case-insensitively on Windows while preserving first spelling.
pub fn resolve_libraries(candidates: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for candidate in candidates {
        let cleaned = normalize_windows_path(&candidate.to_string_lossy());
        if !cleaned.is_dir() {
            continue;
        }
        let key = cleaned
            .to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase();
        if seen.insert(key) {
            result.push(cleaned);
        }
    }
    result
}

/// Parse `steamapps/libraryfolders.vdf`, covering both the modern nested
/// schema (`"0" { "path" "..." }`) and the legacy `"1" "D:\Steam"` schema.
pub fn parse_library_folders_vdf(text: &str) -> Vec<PathBuf> {
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let root = match parse_key_values(stripped) {
        Ok(value) => value,
        Err(_) => return Vec::new(),
    };
    let mut folders = Vec::new();
    let Some(table) = root.first_object("LibraryFolders") else {
        return folders;
    };
    let Kv::Object(entries) = table else {
        return folders;
    };
    for (_, value) in entries {
        match value {
            Kv::Object(children) => {
                let path = children.iter().find_map(|(key, value)| match value {
                    Kv::String(text) if key.eq_ignore_ascii_case("path") => Some(text.as_str()),
                    _ => None,
                });
                if let Some(path) = path {
                    folders.push(normalize_windows_path(path));
                }
            }
            Kv::String(path) => folders.push(normalize_windows_path(path)),
        }
    }
    folders.retain(|path| !path.as_os_str().is_empty());
    folders
}

pub fn parse_appmanifest(path: &Path) -> AppResult<AppManifest> {
    let bytes = fs::read(path).map_err(|error| AppError::path(path, error))?;
    let text = String::from_utf8_lossy(&bytes);
    parse_appmanifest_text(&text, path)
}

pub fn parse_appmanifest_text(text: &str, source_path: &Path) -> AppResult<AppManifest> {
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let root = parse_key_values(stripped).map_err(|message| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("appmanifest {}: {message}", source_path.display()),
        )
    })?;
    let app_state = root
        .first_object("AppState")
        .or(Some(&root))
        .ok_or_else(|| {
            AppError::new(
                ErrorKind::InvalidData,
                format!("appmanifest {} missing AppState", source_path.display()),
            )
        })?;
    let app_id: u32 = app_state
        .string("appid")
        .and_then(|value| value.trim().parse().ok())
        .filter(|id| *id > 0)
        .ok_or_else(|| {
            AppError::new(
                ErrorKind::InvalidData,
                format!("appmanifest {} missing appid", source_path.display()),
            )
        })?;
    let install_dir = app_state
        .string("installdir")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            AppError::new(
                ErrorKind::InvalidData,
                format!("appmanifest {} missing installdir", source_path.display()),
            )
        })?
        .to_string();
    let library_root = source_path
        .parent()
        .and_then(Path::parent)
        .unwrap_or(Path::new(""));
    let install_path = if library_root.as_os_str().is_empty() {
        PathBuf::from(&install_dir)
    } else {
        library_root
            .join("steamapps")
            .join("common")
            .join(&install_dir)
    };
    let name = app_state
        .string("name")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(&install_dir)
        .to_string();
    let last_owner = app_state
        .string("lastowner")
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.chars().all(|ch| ch.is_ascii_digit()))
        .map(str::to_string);
    let disabled_dlc = app_state
        .string("disableddlc")
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let installed_depots = match app_state.first_object("InstalledDepots") {
        None => None,
        Some(depot_block) => Some(parse_installed_depots(depot_block)),
    };
    Ok(AppManifest {
        app_id,
        name,
        install_dir,
        install_path,
        state_flags: app_state.parse_u32("stateflags").unwrap_or(0),
        size_on_disk: app_state.parse_u64("sizeondisk").unwrap_or(0),
        last_owner,
        disabled_dlc,
        knows_dlc_depots: installed_depots.is_some(),
        installed_depots,
        build_id: app_state
            .string("buildid")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        source_path: source_path.to_path_buf(),
    })
}

fn parse_installed_depots(block: &Kv) -> Vec<DepotRecord> {
    let Kv::Object(entries) = block else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|(key, value)| {
            let depot_id: u32 = key.trim().parse().ok().filter(|id| *id > 0)?;
            let Kv::Object(_) = value else {
                return None;
            };
            Some(DepotRecord {
                depot_id,
                dlc_app_id: value
                    .string("dlcappid")
                    .and_then(|text| text.trim().parse::<u32>().ok())
                    .filter(|id| *id > 0),
                size: value.parse_u64("size").unwrap_or(0),
                manifest: value.string("manifest").unwrap_or("").to_string(),
            })
        })
        .collect()
}

/// Best-effort local Steam process check. Returns false if the query fails; UI
/// treats false as "not confirmed running" and can still use local caches.
pub fn is_steam_running() -> bool {
    let mut command = Command::new("tasklist");
    command.args(["/FI", "IMAGENAME eq steam.exe", "/NH"]);
    crate::updates::hide_console(&mut command);
    let output = command.output();
    match output {
        Ok(output) if output.status.success() => {
            process_list_contains_steam(&String::from_utf8_lossy(&output.stdout))
        }
        _ => false,
    }
}

pub fn process_list_contains_steam(output: &str) -> bool {
    output.lines().any(|line| {
        line.split_whitespace()
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("steam.exe"))
    })
}

/// Read the persona of the signed in account from `loginusers.vdf`.
///
/// The file lists every account Steam knows about, each with a 32 bit
/// account id. Only the entry matching `account` is returned, so a machine
/// with several accounts never shows the wrong name.
pub fn active_login_persona(text: &str, account: u32) -> Option<String> {
    if account == 0 {
        return None;
    }
    let mut current: Option<u32> = None;
    let mut persona: Option<String> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix('"') {
            let (key, value) = rest.split_once('"')?;
            if key.eq_ignore_ascii_case("AccountID") {
                current = value
                    .trim()
                    .trim_start_matches('"')
                    .trim_matches('"')
                    .parse::<u32>()
                    .ok();
            } else if key.eq_ignore_ascii_case("PersonaName") {
                persona = Some(value.trim().trim_matches('"').to_string());
            }
        }
        if trimmed == "}" {
            if current == Some(account) {
                return persona.filter(|name| !name.is_empty());
            }
            current = None;
            persona = None;
        }
    }
    None
}

/// Stable Steam Community Workshop URL for a game item.
pub fn workshop_item_url(app_id: u32, workshop_id: &str) -> String {
    format!(
        "https://steamcommunity.com/sharedfiles/filedetails/?id={}&appid={}",
        workshop_id.trim(),
        app_id
    )
}

/// Steam client deep link that opens a Workshop item inside Steam.
pub fn workshop_item_steam_url(workshop_id: &str) -> String {
    format!("steam://url/CommunityFilePage/{}", workshop_id.trim())
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kv {
    String(String),
    Object(Vec<(String, Kv)>),
}

impl Kv {
    fn first_object(&self, key: &str) -> Option<&Kv> {
        let Kv::Object(entries) = self else {
            return None;
        };
        entries
            .iter()
            .find(|(candidate, value)| {
                candidate.eq_ignore_ascii_case(key) && matches!(value, Kv::Object(_))
            })
            .map(|(_, value)| value)
    }

    fn string(&self, key: &str) -> Option<&str> {
        let Kv::Object(entries) = self else {
            return None;
        };
        entries.iter().find_map(|(candidate, value)| match value {
            Kv::String(text) if candidate.eq_ignore_ascii_case(key) => Some(text.as_str()),
            _ => None,
        })
    }

    fn parse_u64(&self, key: &str) -> Option<u64> {
        self.string(key).and_then(|text| text.trim().parse().ok())
    }

    fn parse_u32(&self, key: &str) -> Option<u32> {
        self.string(key).and_then(|text| text.trim().parse().ok())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Text(String),
    Open,
    Close,
}

fn tokenize_key_values(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() {
            index += 1;
            continue;
        }
        if ch == '/' && index + 1 < chars.len() && chars[index + 1] == '/' {
            index += 2;
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        match ch {
            '{' => {
                tokens.push(Token::Open);
                index += 1;
            }
            '}' => {
                tokens.push(Token::Close);
                index += 1;
            }
            '"' => {
                index += 1;
                let mut value = String::new();
                let mut closed = false;
                while index < chars.len() {
                    let current = chars[index];
                    if current == '\\' && index + 1 < chars.len() {
                        let next = chars[index + 1];
                        value.push(match next {
                            'n' => '\n',
                            't' => '\t',
                            other => other,
                        });
                        index += 2;
                        continue;
                    }
                    if current == '"' {
                        index += 1;
                        closed = true;
                        break;
                    }
                    value.push(current);
                    index += 1;
                }
                if !closed {
                    return Err("unterminated quoted string".to_string());
                }
                tokens.push(Token::Text(value));
            }
            _ => {
                let mut value = String::new();
                while index < chars.len()
                    && !chars[index].is_whitespace()
                    && chars[index] != '{'
                    && chars[index] != '}'
                {
                    value.push(chars[index]);
                    index += 1;
                }
                tokens.push(Token::Text(value));
            }
        }
    }
    Ok(tokens)
}

fn parse_key_values(text: &str) -> Result<Kv, String> {
    let tokens = tokenize_key_values(text)?;
    let mut position = 0usize;
    let entries = parse_object(&tokens, &mut position, false)?;
    if position != tokens.len() {
        return Err("unexpected tokens after root object".to_string());
    }
    Ok(Kv::Object(entries))
}

fn parse_object(
    tokens: &[Token],
    position: &mut usize,
    expect_close: bool,
) -> Result<Vec<(String, Kv)>, String> {
    let mut entries = Vec::new();
    while *position < tokens.len() {
        match &tokens[*position] {
            Token::Close => {
                if !expect_close {
                    return Err("unexpected closing brace".to_string());
                }
                *position += 1;
                return Ok(entries);
            }
            Token::Open => return Err("missing key before opening brace".to_string()),
            Token::Text(key) => {
                let key = key.clone();
                *position += 1;
                if *position >= tokens.len() {
                    return Err(format!("missing value for key '{key}'"));
                }
                let value = match &tokens[*position] {
                    Token::Text(value) => {
                        *position += 1;
                        Kv::String(value.clone())
                    }
                    Token::Open => {
                        *position += 1;
                        let children = parse_object(tokens, position, true)?;
                        Kv::Object(children)
                    }
                    Token::Close => return Err(format!("missing value for key '{key}'")),
                };
                entries.push((key, value));
            }
        }
    }
    if expect_close {
        return Err("unterminated block".to_string());
    }
    Ok(entries)
}

pub fn manifest_app_ids_by_library(library: &Path) -> BTreeMap<u32, PathBuf> {
    let mut found = BTreeMap::new();
    let steamapps = library.join("steamapps");
    let Ok(entries) = fs::read_dir(steamapps) else {
        return found;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if let Some(rest) = name.strip_prefix("appmanifest_") {
            if let Some(id) = rest
                .strip_suffix(".acf")
                .and_then(|id| id.parse::<u32>().ok())
            {
                if entry.path().is_file() {
                    found.insert(id, entry.path());
                }
            }
        }
    }
    found
}
