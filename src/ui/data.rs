//! Temporary UI bootstrap adapter around the existing HOI4 game module.
//! Product-wide discovery and domain services replace these calls as they land.

use std::path::{Path, PathBuf};

use crate::contracts::*;
use crate::model::{LaunchMode, LaunchOptions, ModRow, Snapshot};

pub fn discover_hoi4_user_dir() -> Option<PathBuf> {
    if let Ok(value) = std::env::var("PDXNEXT_USER_DIR") {
        let path = PathBuf::from(value);
        if path.is_dir() {
            return Some(path);
        }
    }
    let profile = std::env::var_os("USERPROFILE")?;
    let base = PathBuf::from(profile);
    let relative = Path::new("Paradox Interactive").join("Hearts of Iron IV");
    [
        base.join("Documents").join(&relative),
        base.join("OneDrive").join("Documents").join(&relative),
    ]
    .into_iter()
    .find(|candidate| candidate.is_dir())
}

pub fn effective_options(options: &Option<LaunchOptions>) -> Option<LaunchOptions> {
    if let Some(options) = options {
        return Some(options.clone());
    }
    discover_hoi4_user_dir().map(|user_dir| LaunchOptions {
        user_dir,
        mode: LaunchMode::UserDir,
    })
}

pub fn app_data_root(options: &Option<LaunchOptions>) -> PathBuf {
    if let Some(options) = options {
        if options.mode == LaunchMode::Demo {
            return options.user_dir.join(".pdxnext-data");
        }
    }
    crate::paths::data_root()
}

pub fn game_installation(options: &LaunchOptions, snapshot: Option<&Snapshot>) -> GameInstallation {
    let user_dir = &options.user_dir;
    let version = snapshot
        .and_then(|snapshot| {
            snapshot
                .rows
                .iter()
                .find_map(|row| descriptor_field(&row.descriptor_path, "supported_version"))
        })
        .unwrap_or_else(|| "版本待识别".to_string());
    let source = match options.mode {
        LaunchMode::Demo => "demo",
        LaunchMode::UserDir => "local",
    };
    let name = match options.mode {
        LaunchMode::Demo => "DEMO · 独立工作区",
        LaunchMode::UserDir => "本地安装",
    };
    GameInstallation {
        id: "hoi4".to_string(),
        raw_game_id: "hoi4".to_string(),
        display_name: "Hearts of Iron IV".to_string(),
        version: version.clone(),
        raw_version: version,
        install_root: user_dir.clone(),
        launcher_settings_path: user_dir.join("launcher-settings.json"),
        user_data_dir: user_dir.clone(),
        exe_path: PathBuf::new(),
        exe_args: Vec::new(),
        format_version: "dlc_load.json".to_string(),
        support: SupportLevel::Full,
        capabilities: Capabilities::for_game("hoi4", SupportLevel::Full),
        app_id: Some(394_360),
        theme_file: None,
        dlc_path: user_dir.join("dlc"),
        mod_path: user_dir.join("mod"),
        discovery_source: name.to_string(),
        missing: false,
    }
}

pub fn descriptor_field(path: &Path, key: &str) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let prefix = format!("{key}=\"");
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(&prefix) {
            if let Some(value) = rest.strip_suffix('"') {
                return Some(value.to_string());
            }
        }
    }
    None
}

pub fn mod_entry_from_row(row: &ModRow) -> ModEntry {
    let path = row.descriptor_path.clone();
    let version = descriptor_field(&path, "version").unwrap_or_else(|| "—".to_string());
    let supported_version =
        descriptor_field(&path, "supported_version").unwrap_or_else(|| "—".to_string());
    let size_bytes = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    let source = if row.id.as_str().contains("ugc_") {
        ModSource::Registered
    } else {
        ModSource::Local
    };
    ModEntry {
        id: row.id.as_str().to_string(),
        game_id: "hoi4".to_string(),
        name: row.title.clone(),
        version,
        supported_version,
        path: Some(path),
        archive_path: None,
        thumbnail_path: None,
        size_bytes,
        workshop_id: extract_ugc_id(row.id.as_str()),
        source,
        description: if let Some(problem) = &row.problem {
            problem.clone()
        } else {
            "本地 HOI4 Mod 描述符".to_string()
        },
        tags: Vec::new(),
        enabled: row.enabled,
        in_playset: row.enabled,
        unregistered: false,
        warning: row.problem.clone(),
    }
}

fn extract_ugc_id(id: &str) -> Option<String> {
    let file = id.rsplit('/').next()?;
    let digits: String = file
        .trim_start_matches("ugc_")
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        Some(digits)
    }
}

pub fn playsets_from_snapshot(snapshot: &Snapshot, mods: &[ModEntry]) -> Vec<PlaySet> {
    let enabled: Vec<_> = mods
        .iter()
        .filter(|entry| entry.enabled)
        .enumerate()
        .map(|(index, entry)| PlaySetMod {
            mod_id: entry.id.clone(),
            enabled: true,
            position: index,
        })
        .collect();
    vec![PlaySet {
        id: "current".to_string(),
        game_id: "hoi4".to_string(),
        name: "当前启用集合".to_string(),
        active: true,
        mods: enabled,
        disabled_dlcs: Vec::new(),
        updated_at: format!("{} 个 Mod", snapshot.enabled_count()),
    }]
}

pub fn current_playset(game_id: &str, mods: &[ModEntry]) -> PlaySet {
    let enabled: Vec<_> = mods
        .iter()
        .filter(|entry| entry.enabled)
        .enumerate()
        .map(|(index, entry)| PlaySetMod {
            mod_id: entry.id.clone(),
            enabled: true,
            position: index,
        })
        .collect();
    PlaySet {
        id: format!("current-{game_id}"),
        game_id: game_id.to_string(),
        name: "当前启用集合".to_string(),
        active: true,
        mods: enabled,
        disabled_dlcs: Vec::new(),
        updated_at: "live".to_string(),
    }
}

pub fn update_channel() -> UpdateChannel {
    UpdateChannel {
        channel: "stable".to_string(),
        manifest_url: "待更新服务配置".to_string(),
        current_version: env!("CARGO_PKG_VERSION").to_string(),
        available_version: None,
        checked_at: None,
        notes: "自动更新清单服务接入后显示发布说明。".to_string(),
        download_url: None,
        sha256: None,
    }
}
