//! Game discovery and launcher-settings parsing.
//!
//! Discovers Steam libraries (registry + libraryfolders.vdf + defaults), the
//! official Paradox independent library, and recognizes standard
//! `launcher-settings.json` layouts. Supports real installations of CK3,
//! Victoria 3, Stellaris, HOI4, CS2, CS1 and every other discovered Paradox
//! title, with capability levels derived from the baseline support matrix.

pub mod fs_util;
pub mod loadfile;
pub mod cities1_support;

use crate::contracts::{
    AppError, AppResult, Capabilities, ErrorKind, GameInstallation, SupportLevel,
};
use fs_util::{
    clean_path, expand_environment_variables, find_child_ci, read_dir_sorted, read_text,
    resolve_relative, same_path,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownGame {
    pub id: String,
    pub display_name: String,
    pub support: SupportLevel,
    pub capabilities: Capabilities,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutableOption {
    pub path: PathBuf,
    pub args: Vec<String>,
    pub label: String,
}

const FULL_SUPPORT: &[&str] = &[
    "ck3",
    "victoria3",
    "stellaris",
    "eu4",
    "eu5",
    "hoi4",
    "imperator_rome",
    "cities_skylines_2",
    "millenia",
    "aow4",
];

const LAUNCH_ONLY: &[&str] = &["prison_architect_pc_console", "cities_skylines"];

const DISPLAY_NAMES: &[(&str, &str)] = &[
    ("ck3", "Crusader Kings III"),
    ("victoria3", "Victoria 3"),
    ("stellaris", "Stellaris"),
    ("eu4", "Europa Universalis IV"),
    ("eu5", "Europa Universalis V"),
    ("hoi4", "Hearts of Iron IV"),
    ("imperator_rome", "Imperator: Rome"),
    ("cities_skylines_2", "Cities: Skylines II"),
    ("cities_skylines", "Cities: Skylines"),
    ("millenia", "Millennia"),
    ("aow4", "Age of Wonders 4"),
    ("aow_planetfall", "Age of Wonders: Planetfall"),
    ("prison_architect_pc_console", "Prison Architect"),
    ("surviving_mars", "Surviving Mars"),
    ("surviving_the_aftermath", "Surviving the Aftermath"),
    ("battletech", "BattleTech"),
    ("stardeus", "Stardeus"),
    ("across_the_obelisk", "Across the Obelisk"),
    ("star_trek_infinite", "Star Trek: Infinite"),
    ("the_lamplighters_league", "The Lamplighters League"),
    ("empire_of_sin", "Empire of Sin"),
    ("foundry", "Foundry"),
    ("moto_gp", "MotoGP"),
    ("infinite", "Star Trek: Infinite"),
    ("prison_architect", "Prison Architect"),
    ("surviving_aftermath", "Surviving the Aftermath"),
    ("surviving_mars_relaunched", "Surviving Mars: Relaunched"),
    ("pillars_of_eternity", "Pillars of Eternity"),
    ("tyranny", "Tyranny"),
    ("magicka2", "Magicka 2"),
    ("steel_division", "Steel Division"),
    ("ck2", "Crusader Kings II"),
    ("eu3", "Europa Universalis III"),
    ("hoi3", "Hearts of Iron III"),
    ("victoria2", "Victoria II"),
    ("cities_v2", "Cities: Skylines"),
];

const KNOWN_STEAM_APPS: &[(&str, u32)] = &[
    ("ck3", 1158310),
    ("victoria3", 529340),
    ("stellaris", 281990),
    ("eu4", 236850),
    ("eu5", 3450310),
    ("hoi4", 394360),
    ("imperator_rome", 859580),
    ("cities_skylines_2", 949230),
    ("cities_skylines", 255710),
    ("millenia", 1981410),
    ("aow4", 1669000),
    ("aow_planetfall", 718850),
    ("prison_architect_pc_console", 233450),
    ("surviving_mars", 464920),
    ("battletech", 637090),
    ("stardeus", 1380910),
    ("star_trek_infinite", 1281630),
    ("empire_of_sin", 1389490),
    ("foundry", 1385250),
];

pub fn canonical_game_id(game_id: &str) -> String {
    let trimmed = game_id.trim();
    if trimmed.eq_ignore_ascii_case("cities_v2") {
        "cities_skylines".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn known_display_name(game_id: &str) -> Option<&'static str> {
    let canonical = canonical_game_id(game_id);
    DISPLAY_NAMES
        .iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(&canonical))
        .map(|(_, name)| *name)
}

pub fn known_support(game_id: &str) -> SupportLevel {
    let canonical = canonical_game_id(game_id);
    if LAUNCH_ONLY
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(&canonical))
    {
        SupportLevel::LaunchOnly
    } else if FULL_SUPPORT
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(&canonical))
    {
        SupportLevel::Full
    } else if crate::mods::cities1::is_supported_id(&canonical) {
        SupportLevel::LaunchOnly
    } else {
        SupportLevel::Unsupported
    }
}

pub fn known_steam_app_id(game_id: &str) -> Option<u32> {
    let canonical = canonical_game_id(game_id);
    KNOWN_STEAM_APPS
        .iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(&canonical))
        .map(|(_, app_id)| *app_id)
}

pub fn known_games() -> Vec<KnownGame> {
    let mut seen = HashSet::new();
    let mut games = Vec::new();
    for (raw_id, display_name) in DISPLAY_NAMES {
        let id = canonical_game_id(raw_id);
        if !seen.insert(id.to_ascii_lowercase()) {
            continue;
        }
        let support = known_support(&id);
        games.push(KnownGame {
            capabilities: Capabilities::for_game(&id, support),
            id,
            display_name: (*display_name).to_string(),
            support,
        });
    }
    games.sort_by(|left, right| left.id.cmp(&right.id));
    games
}

pub fn expand_env(path: &str) -> String {
    expand_environment_variables(path)
}

pub fn find_launcher_settings(install_root: &Path) -> Option<PathBuf> {
    if !install_root.is_dir() {
        return None;
    }
    if let Some(found) = find_child_ci(install_root, "launcher-settings.json") {
        if found.is_file() {
            return Some(found);
        }
    }
    for folder in ["launcher", "Launcher"] {
        if let Some(dir) = find_child_ci(install_root, folder) {
            if let Some(found) = find_child_ci(&dir, "launcher-settings.json") {
                if found.is_file() {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn parse_relaxed_json(text: &str) -> serde_json::Result<Value> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match serde_json::from_str::<Value>(text) {
        Ok(value) => Ok(value),
        Err(first_error) => {
            let stripped = strip_json_comments(text);
            let stripped = strip_trailing_commas(&stripped);
            serde_json::from_str::<Value>(&stripped).map_err(|_| first_error)
        }
    }
}

fn strip_json_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut output = String::with_capacity(text.len());
    let mut index = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    while index < chars.len() {
        let ch = chars[index];
        if in_string {
            output.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        if ch == '"' {
            in_string = true;
            output.push(ch);
            index += 1;
        } else if ch == '/' && index + 1 < chars.len() && chars[index + 1] == '/' {
            index += 2;
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
        } else if ch == '/' && index + 1 < chars.len() && chars[index + 1] == '*' {
            index += 2;
            while index + 1 < chars.len() && !(chars[index] == '*' && chars[index + 1] == '/') {
                index += 1;
            }
            index = (index + 2).min(chars.len());
        } else {
            output.push(ch);
            index += 1;
        }
    }
    output
}

fn strip_trailing_commas(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut output = String::with_capacity(text.len());
    let mut index = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    while index < chars.len() {
        let ch = chars[index];
        if in_string {
            output.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        if ch == '"' {
            in_string = true;
            output.push(ch);
            index += 1;
            continue;
        }
        if ch == ',' {
            let mut look = index + 1;
            while look < chars.len() && chars[look].is_whitespace() {
                look += 1;
            }
            if look < chars.len() && (chars[look] == '}' || chars[look] == ']') {
                index += 1;
                continue;
            }
        }
        output.push(ch);
        index += 1;
    }
    output
}

fn value_string(root: &Value, key: &str) -> Option<String> {
    root.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn value_string_vec(root: &Value, key: &str) -> Vec<String> {
    root.get(key)
        .and_then(Value::as_array)
        .map(|array| {
            array
                .iter()
                .filter_map(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn format_version_text(root: &Value) -> String {
    match root.get("formatVersion") {
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::String(text)) if !text.trim().is_empty() => text.trim().to_string(),
        _ => "0".to_string(),
    }
}

fn resolve_mod_path(root: &Value, settings_dir: &Path, game_data_dir: &Path) -> PathBuf {
    if let Some(standard) = root
        .get("modsCompatibilityStandardConfig")
        .and_then(Value::as_object)
    {
        let enabled = standard
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if enabled {
            if let Some(path) = standard.get("path").and_then(Value::as_str) {
                if !path.trim().is_empty() {
                    return resolve_relative(settings_dir, path.trim());
                }
            }
        }
    }
    match value_string(root, "modPath") {
        Some(raw) => {
            let expanded = expand_environment_variables(&raw).replace('/', "\\");
            let path = PathBuf::from(expanded);
            if path.is_absolute() {
                clean_path(&path)
            } else {
                clean_path(&game_data_dir.join(path))
            }
        }
        None => clean_path(&game_data_dir.join("mod")),
    }
}

fn build_installation(
    root: &Value,
    settings_path: &Path,
    app_id: Option<u32>,
    discovery_source: &str,
) -> AppResult<GameInstallation> {
    let raw_game_id = value_string(root, "gameId").ok_or_else(|| {
        AppError::new(ErrorKind::InvalidData, "launcher-settings.json 缺少 gameId")
    })?;
    let id = canonical_game_id(&raw_game_id);
    let settings_dir = settings_path
        .parent()
        .ok_or_else(|| AppError::new(ErrorKind::Path, "launcher-settings.json 没有父目录"))?;
    let settings_folder_name = settings_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let install_root = if settings_folder_name.eq_ignore_ascii_case("launcher") {
        settings_dir.parent().unwrap_or(settings_dir).to_path_buf()
    } else {
        settings_dir.to_path_buf()
    };
    let install_root = clean_path(&install_root);
    let settings_dir = clean_path(settings_dir);
    let settings_path = clean_path(settings_path);

    let display_name = value_string(root, "displayName")
        .or_else(|| known_display_name(&id).map(str::to_string))
        .unwrap_or_else(|| {
            install_root
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(&id)
                .to_string()
        });
    let version = value_string(root, "version").unwrap_or_default();
    let raw_version = value_string(root, "rawVersion").unwrap_or_else(|| version.clone());
    let format_version = format_version_text(root);
    let user_data_dir = value_string(root, "gameDataPath")
        .map(|raw| resolve_relative(&install_root, &raw))
        .unwrap_or_else(|| install_root.clone());
    let dlc_path = resolve_relative(
        &settings_dir,
        value_string(root, "dlcPath").as_deref().unwrap_or("./"),
    );
    let mod_path = resolve_mod_path(root, &settings_dir, &user_data_dir);
    let exe_raw = value_string(root, "exePath").unwrap_or_default();
    let exe_path = if exe_raw.is_empty() {
        PathBuf::new()
    } else {
        resolve_relative(&settings_dir, &exe_raw)
    };
    let theme_file =
        value_string(root, "themeFile").map(|raw| resolve_relative(&settings_dir, &raw));
    let support = known_support(&id);
    let missing = exe_path.as_os_str().is_empty() || !exe_path.is_file();
    Ok(GameInstallation {
        raw_game_id,
        display_name,
        version,
        raw_version,
        install_root,
        launcher_settings_path: settings_path,
        user_data_dir,
        exe_path,
        exe_args: value_string_vec(root, "exeArgs"),
        format_version,
        support,
        capabilities: Capabilities::for_game(&id, support),
        app_id,
        theme_file,
        dlc_path,
        mod_path,
        discovery_source: discovery_source.to_string(),
        missing,
        id,
    })
}

pub fn probe_game_path(path: &Path) -> AppResult<GameInstallation> {
    let root = if path.is_file() {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    if let Some(settings_path) = find_launcher_settings(root) {
        let text = read_text(&settings_path)?;
        let json = parse_relaxed_json(&text).map_err(|error| {
            AppError::new(
                ErrorKind::InvalidData,
                format!("{}: {error}", settings_path.display()),
            )
        })?;
        return build_installation(&json, &settings_path, None, "probe");
    }
    if let Some(detected) = detect_by_signature(root) {
        return Ok(detected);
    }
    Err(AppError::new(
        ErrorKind::NotFound,
        format!("{} 下未找到 launcher-settings.json", root.display()),
    ))
}

pub fn parse_launcher_settings(settings_path: &Path) -> AppResult<GameInstallation> {
    let text = read_text(settings_path)?;
    let json = parse_relaxed_json(&text).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("{}: {error}", settings_path.display()),
        )
    })?;
    build_installation(&json, settings_path, None, "settings")
}

fn detect_by_signature(install_root: &Path) -> Option<GameInstallation> {
    let eu5_exe = install_root.join("binaries").join("eu5.exe");
    if !eu5_exe.is_file() {
        return None;
    }
    let user_data_dir = Path::new(&expand_environment_variables(
        "%USER_DOCUMENTS%/Paradox Interactive/Europa Universalis V",
    ))
    .to_path_buf();
    let support = SupportLevel::Full;
    Some(GameInstallation {
        id: "eu5".to_string(),
        raw_game_id: "eu5".to_string(),
        display_name: "Europa Universalis V".to_string(),
        version: String::new(),
        raw_version: String::new(),
        install_root: clean_path(install_root),
        launcher_settings_path: PathBuf::new(),
        user_data_dir: clean_path(&user_data_dir),
        exe_path: clean_path(&eu5_exe),
        exe_args: Vec::new(),
        format_version: "2".to_string(),
        support,
        capabilities: Capabilities::for_game("eu5", support),
        app_id: known_steam_app_id("eu5"),
        theme_file: None,
        dlc_path: clean_path(&install_root.join("game").join("dlc")),
        mod_path: clean_path(&user_data_dir.join("mod")),
        discovery_source: "signature".to_string(),
        missing: false,
    })
}

pub fn alternative_executables(game: &GameInstallation) -> Vec<ExecutableOption> {
    if game.launcher_settings_path.as_os_str().is_empty() {
        return Vec::new();
    }
    let Ok(text) = read_text(&game.launcher_settings_path) else {
        return Vec::new();
    };
    let Ok(root) = parse_relaxed_json(&text) else {
        return Vec::new();
    };
    let Some(settings_dir) = game.launcher_settings_path.parent() else {
        return Vec::new();
    };
    let Some(array) = root.get("alternativeExecutables").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for item in array {
        let Some(exe) = item.get("exePath").and_then(Value::as_str) else {
            continue;
        };
        let mut label = String::new();
        if let Some(labels) = item.get("label").and_then(Value::as_object) {
            for preferred in ["zh-hans", "en"] {
                if let Some(found) = labels
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(preferred))
                    .and_then(|(_, value)| value.as_str())
                {
                    label = found.to_string();
                    break;
                }
            }
            if label.is_empty() {
                label = labels
                    .values()
                    .find_map(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
            }
        }
        result.push(ExecutableOption {
            path: resolve_relative(settings_dir, exe),
            args: value_string_vec(item, "exeArgs"),
            label,
        });
    }
    result
}

fn registry_steam_paths() -> Vec<PathBuf> {
    let mut result = Vec::new();
    for (key, value_name) in [
        (r"HKCU\Software\Valve\Steam", "SteamPath"),
        (r"HKLM\SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
        (r"HKLM\SOFTWARE\Valve\Steam", "InstallPath"),
    ] {
        let mut command = Command::new("reg");
        command.args(["query", key, "/v", value_name]);
        crate::updates::hide_console(&mut command);
        let output = command.output();
        let Ok(output) = output else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            if let Some(pos) = line.find("REG_SZ") {
                let path = line[pos + "REG_SZ".len()..].trim();
                if !path.is_empty() {
                    result.push(clean_path(Path::new(path)));
                }
            }
        }
    }
    result
}

fn default_steam_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(program_files_x86) = env::var("ProgramFiles(x86)") {
        paths.push(PathBuf::from(program_files_x86).join("Steam"));
    }
    if let Ok(program_files) = env::var("ProgramFiles") {
        paths.push(PathBuf::from(program_files).join("Steam"));
    }
    if let Ok(local) = env::var("LOCALAPPDATA") {
        paths.push(PathBuf::from(local).join("Steam"));
    }
    paths
}

fn vdf_unescape(value: &str) -> String {
    value.replace("\\\\", "\\").replace("\\/", "/")
}

fn quoted_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] != '"' {
            index += 1;
            continue;
        }
        index += 1;
        let mut token = String::new();
        while index < chars.len() {
            if chars[index] == '\\' && index + 1 < chars.len() {
                token.push(chars[index]);
                token.push(chars[index + 1]);
                index += 2;
            } else if chars[index] == '"' {
                index += 1;
                break;
            } else {
                token.push(chars[index]);
                index += 1;
            }
        }
        tokens.push(vdf_unescape(&token));
    }
    tokens
}

fn looks_like_library_path(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.len() >= 3
        && (trimmed.as_bytes().get(1) == Some(&b':')
            || trimmed.starts_with("\\\\")
            || Path::new(trimmed).is_absolute())
}

fn parse_library_folders(vdf_path: &Path) -> Vec<PathBuf> {
    let Ok(text) = fs::read_to_string(vdf_path) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for line in text.lines() {
        let tokens = quoted_tokens(line);
        if tokens.len() < 2 {
            continue;
        }
        let key = tokens[0].to_ascii_lowercase();
        let value = &tokens[1];
        if !looks_like_library_path(value) {
            continue;
        }
        if key == "path" || key.chars().all(|ch| ch.is_ascii_digit()) || key == "libraryfolder" {
            result.push(clean_path(Path::new(value)));
        }
    }
    result
}

/// All Steam library roots reachable from the registry, defaults, and every
/// discovered `libraryfolders.vdf` (new `"path"` format and old numeric keys).
pub fn steam_libraries() -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut libraries = Vec::new();
    let mut queue: Vec<PathBuf> = registry_steam_paths()
        .into_iter()
        .chain(default_steam_paths())
        .collect();
    while let Some(root) = queue.pop() {
        let root = clean_path(&root);
        let key = root.to_string_lossy().to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }
        if !root.is_dir() {
            continue;
        }
        libraries.push(root.clone());
        let candidates = [
            root.join("steamapps").join("libraryfolders.vdf"),
            root.join("config").join("libraryfolders.vdf"),
        ];
        for candidate in candidates {
            for library in parse_library_folders(&candidate) {
                queue.push(library);
            }
        }
    }
    libraries.sort_by(|left, right| {
        left.to_string_lossy()
            .to_lowercase()
            .cmp(&right.to_string_lossy().to_lowercase())
    });
    libraries.dedup_by(|left, right| same_path(left, right));
    libraries
}

fn paradox_launcher_libraries() -> Vec<PathBuf> {
    let local = env::var("LOCALAPPDATA").unwrap_or_default();
    let appdata = env::var("APPDATA").unwrap_or_default();
    if local.is_empty() && appdata.is_empty() {
        return Vec::new();
    }
    let launcher_root = PathBuf::from(&local)
        .join("Programs")
        .join("Paradox Interactive")
        .join("launcher");
    let user_settings = PathBuf::from(&appdata)
        .join("Paradox Interactive")
        .join("launcher-v2")
        .join("userSettings.json");
    let mut result = Vec::new();
    let push_if_dir = |candidate: PathBuf, result: &mut Vec<PathBuf>| {
        let candidate = clean_path(&candidate);
        if candidate.is_dir()
            && !result
                .iter()
                .any(|existing| same_path(existing, &candidate))
        {
            result.push(candidate);
        }
    };
    if let Ok(text) = fs::read_to_string(&user_settings) {
        if let Ok(root) = parse_relaxed_json(&text) {
            if let Some(paths) = root.get("gameLibraryPaths").and_then(Value::as_array) {
                for entry in paths {
                    let raw = match entry {
                        Value::String(text) => Some(text.as_str()),
                        Value::Object(object) => {
                            object.get("installationPath").and_then(Value::as_str)
                        }
                        _ => None,
                    };
                    let Some(raw) = raw.map(str::trim).filter(|text| !text.is_empty()) else {
                        continue;
                    };
                    let expanded = expand_environment_variables(raw);
                    let path = PathBuf::from(expanded.replace('/', "\\"));
                    let resolved = if path.is_absolute() {
                        path
                    } else {
                        launcher_root.join(path)
                    };
                    push_if_dir(resolved, &mut result);
                }
            }
        }
    }
    push_if_dir(
        launcher_root
            .parent()
            .unwrap_or(&launcher_root)
            .join("games"),
        &mut result,
    );
    result
}

pub fn paradox_libraries() -> Vec<PathBuf> {
    paradox_launcher_libraries()
}

#[derive(Clone, Debug)]
struct ManifestInfo {
    app_id: u32,
    install_dir: String,
}

fn field_after(text: &str, key: &str) -> Option<String> {
    let key_lower = key.to_ascii_lowercase();
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        let Some(position) = lower.find(&format!("\"{key_lower}\"")) else {
            continue;
        };
        let rest = &line[position + key_lower.len() + 2..];
        let mut chars = rest.chars();
        let Some(first_quote) = chars.position(|ch| ch == '"') else {
            continue;
        };
        let after = rest[first_quote + 1..].to_string();
        let Some(end_quote) = after.find('"') else {
            continue;
        };
        return Some(after[..end_quote].to_string());
    }
    None
}

fn read_manifest(path: &Path) -> Option<ManifestInfo> {
    let text = read_text(path).ok()?;
    let app_id = field_after(&text, "appid")?.parse::<u32>().ok()?;
    let install_dir = field_after(&text, "installdir")?;
    Some(ManifestInfo {
        app_id,
        install_dir,
    })
}

fn manifest_index(steamapps: &Path) -> HashMap<String, u32> {
    let mut map = HashMap::new();
    if !steamapps.is_dir() {
        return map;
    }
    for entry in read_dir_sorted(steamapps) {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !name.starts_with("appmanifest_") || !name.ends_with(".acf") {
            continue;
        }
        if let Some(info) = read_manifest(&entry.path()) {
            map.entry(info.install_dir.to_ascii_lowercase())
                .or_insert(info.app_id);
        }
    }
    map
}

fn discover_from_root(
    install_root: &Path,
    app_id: Option<u32>,
    source: &str,
) -> Option<GameInstallation> {
    if !install_root.is_dir() {
        return None;
    }
    if let Some(settings_path) = find_launcher_settings(install_root) {
        let text = read_text(&settings_path).ok()?;
        let json = parse_relaxed_json(&text).ok()?;
        return build_installation(&json, &settings_path, app_id, source).ok();
    }
    detect_by_signature(install_root)
}

// A moved Steam game can leave launcher-settings.json in the old library.
fn remember_installation(found: &mut Vec<GameInstallation>, game: GameInstallation) {
    if let Some(old) = found
        .iter_mut()
        .find(|old| old.id.eq_ignore_ascii_case(&game.id))
    {
        if (old.missing && !game.missing)
            || (!game.missing && old.app_id.is_none() && game.app_id.is_some())
        {
            *old = game;
        }
    } else {
        found.push(game);
    }
}

pub fn discover_games() -> AppResult<Vec<GameInstallation>> {
    let mut found = Vec::new();


    for library in steam_libraries() {
        let common = library.join("steamapps").join("common");
        if !common.is_dir() {
            continue;
        }
        let manifests = manifest_index(&library.join("steamapps"));
        for entry in read_dir_sorted(&common) {
            let install_root = entry.path();
            if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                continue;
            }
            let dir_name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let app_id = manifests.get(&dir_name).copied();
            if let Some(game) = discover_from_root(&install_root, app_id, "steam") {
                remember_installation(&mut found, game);
            }
        }
    }

    for root in paradox_launcher_libraries() {
        if let Some(game) = discover_from_root(&root, None, "pdx_standalone") {
            remember_installation(&mut found, game);
        }
        for entry in read_dir_sorted(&root) {
            if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                continue;
            }
            if let Some(game) = discover_from_root(&entry.path(), None, "pdx_standalone") {
                remember_installation(&mut found, game);
            }
        }
    }

    if let Some(cities1) = cities1_support::discover() {
        remember_installation(&mut found, cities1);
    }

    // Only infer the workshop ID after preferring a manifest-backed install.
    for game in &mut found {
        if game.discovery_source == "steam" && game.app_id.is_none() {
            game.app_id = known_steam_app_id(&game.id);
        }
    }
    found.sort_by(|left, right| {
        left.id
            .to_ascii_lowercase()
            .cmp(&right.id.to_ascii_lowercase())
    });
    Ok(found)
}

pub fn probe_game(game_id: &str) -> AppResult<Option<GameInstallation>> {
    let wanted = canonical_game_id(game_id);
    let games = discover_games()?;
    Ok(games
        .into_iter()
        .find(|game| game.id.eq_ignore_ascii_case(&wanted)))
}
