//! Local mod discovery and catalog merge.
//!
//! Scans legacy `.mod` descriptors, `.metadata/metadata.json` directories and
//! Steam Workshop content directories, merges the views into deterministic
//! `ModEntry` rows, and reads enabled state from the game's active load file.

pub mod descriptor;
pub mod repair;
pub mod sorting;

pub use sorting::{
    compute_auto_sort, compute_auto_sort_for_game, compute_auto_sort_report, AutoSortMode,
    AutoSortMove, AutoSortReport,
};

use crate::contracts::{AppError, AppResult, ErrorKind, GameInstallation, ModEntry, ModSource};
use crate::games::loadfile::{self, LoadFileKind};
use crate::games::{self, fs_util};
use descriptor::DescriptorData;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
struct ModDraft {
    id: String,
    name: String,
    version: String,
    supported_version: String,
    path: Option<PathBuf>,
    archive_path: Option<PathBuf>,
    thumbnail_path: Option<PathBuf>,
    workshop_id: Option<String>,
    source: ModSource,
    description: String,
    tags: Vec<String>,
    unregistered: bool,
    warning: Option<String>,
    has_registry_descriptor: bool,
}

impl Default for ModDraft {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            version: String::new(),
            supported_version: String::new(),
            path: None,
            archive_path: None,
            thumbnail_path: None,
            workshop_id: None,
            source: ModSource::Local,
            description: String::new(),
            tags: Vec::new(),
            unregistered: false,
            warning: None,
            has_registry_descriptor: false,
        }
    }
}

fn is_ascii_digits(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|ch| ch.is_ascii_digit())
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn workshop_id_from_path(path: &Path) -> Option<String> {
    let components: Vec<String> = path
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    for window in components.windows(4) {
        if window[0].eq_ignore_ascii_case("workshop")
            && window[1].eq_ignore_ascii_case("content")
            && is_ascii_digits(&window[2])
            && is_ascii_digits(&window[3])
        {
            return Some(window[3].clone());
        }
    }
    None
}

fn picture_candidate(base: &Path, picture: &str) -> Option<PathBuf> {
    let picture_path = Path::new(picture);
    let file_name = picture_path.file_name().map(PathBuf::from);
    let mut candidates = vec![base.join(picture_path)];
    if let Some(name) = file_name.as_ref() {
        candidates.push(base.join(name));
    }
    let metadata_dir = base.join(".metadata");
    candidates.push(metadata_dir.join(picture_path));
    if let Some(name) = file_name {
        candidates.push(metadata_dir.join(name));
    }
    candidates.into_iter().find(|path| path.is_file())
}

fn find_thumbnail(
    path: Option<&Path>,
    archive: Option<&Path>,
    picture: Option<&str>,
) -> Option<PathBuf> {
    if let Some(dir) = path.filter(|path| path.is_dir()) {
        if let Some(picture) = picture {
            if let Some(found) = picture_candidate(dir, picture) {
                return Some(found);
            }
        }
        for base in [dir.to_path_buf(), dir.join(".metadata")] {
            for filename in [
                "thumbnail.png",
                "thumbnail.jpg",
                "thumbnail.jpeg",
                "thumbnail.bmp",
                "thumbnail.webp",
                "thumbnail.dds",
            ] {
                let candidate = base.join(filename);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
            if let Ok(entries) = fs::read_dir(&base) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    if name.starts_with("thumbnail.")
                        && !name.ends_with(".pdn")
                        && !name.ends_with(".psd")
                        && !name.ends_with(".xcf")
                        && entry.path().is_file()
                    {
                        return Some(entry.path());
                    }
                }
            }
        }
    }
    if let Some(archive) = archive {
        if let Some(parent) = archive.parent() {
            if let Some(picture) = picture {
                if let Some(found) = picture_candidate(parent, picture) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn add_descriptor_file(
    game: &GameInstallation,
    path: &Path,
    drafts: &mut Vec<ModDraft>,
) -> AppResult<()> {
    let file_name = folder_name(path);
    let id = format!("mod/{file_name}");
    let parsed = fs_util::read_text(path).and_then(|text| {
        descriptor::parse(&text).map_err(|error| {
            AppError::new(
                ErrorKind::InvalidData,
                format!("{}: {error}", path.display()),
            )
        })
    });
    let mut warning = None;
    let data = match parsed {
        Ok(data)
            if data
                .name
                .as_deref()
                .map(str::trim)
                .is_some_and(|name| !name.is_empty()) =>
        {
            data
        }
        Ok(data) => {
            warning = Some("描述符缺少 name，显示文件名".to_string());
            data
        }
        Err(error) => {
            warning = Some(format!("描述符解析失败：{error}"));
            DescriptorData::default()
        }
    };
    let dir_path = data
        .path
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .map(|raw| fs_util::resolve_relative(&game.user_data_dir, raw));
    let archive_path = data
        .archive
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .map(|raw| fs_util::resolve_relative(&game.user_data_dir, raw));
    let workshop_id = data
        .remote_file_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .or_else(|| dir_path.as_deref().and_then(workshop_id_from_path));
    if warning.is_none() && dir_path.is_none() && archive_path.is_none() {
        warning = Some("描述符未声明 path 或 archive".to_string());
    } else if warning.is_none() {
        if let Some(dir) = dir_path.as_ref() {
            if !dir.exists()
                && archive_path
                    .as_ref()
                    .is_none_or(|archive| !archive.exists())
            {
                warning = Some(format!("Mod 路径不存在: {}", dir.display()));
            }
        } else if let Some(archive) = archive_path.as_ref() {
            if !archive.exists() {
                warning = Some(format!("Mod 压缩包不存在: {}", archive.display()));
            }
        }
    }
    let title = data
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| file_name.clone());
    let source = if data
        .remote_file_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|id| !id.is_empty())
    {
        ModSource::Workshop
    } else {
        ModSource::Local
    };
    let thumbnail_path = find_thumbnail(
        dir_path.as_deref(),
        archive_path.as_deref(),
        data.picture.as_deref(),
    );
    drafts.push(ModDraft {
        id,
        name: title,
        version: data.version.unwrap_or_default(),
        supported_version: data.supported_version.unwrap_or_default(),
        path: dir_path,
        archive_path,
        thumbnail_path,
        workshop_id,
        source,
        description: data.description.unwrap_or_default(),
        tags: data.tags,
        unregistered: false,
        warning,
        has_registry_descriptor: true,
    });
    Ok(())
}

fn parse_metadata_file(path: &Path) -> Result<DescriptorData, String> {
    let text = fs_util::read_text(path).map_err(|error| error.message)?;
    let root: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let object = root
        .as_object()
        .ok_or_else(|| "metadata.json 顶层不是对象".to_string())?;
    let get_str = |key: &str| {
        object
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let mut data = DescriptorData::default();
    data.name = get_str("name");
    data.version = get_str("version");
    data.supported_version = get_str("supported_game_version");
    data.picture = get_str("picture").or_else(|| get_str("thumbnail"));
    data.description = get_str("short_description").or_else(|| get_str("description"));
    data.remote_file_id = get_str("id");
    data.tags = object
        .get("tags")
        .and_then(Value::as_array)
        .map(|array| {
            array
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if let Some(relationships) = object.get("relationships").and_then(Value::as_array) {
        for relationship in relationships {
            let rel_type = relationship
                .get("rel_type")
                .and_then(Value::as_str)
                .unwrap_or("");
            if rel_type.eq_ignore_ascii_case("dependency") {
                if let Some(id) = relationship.get("id").and_then(Value::as_str) {
                    data.dependencies.push(id.to_string());
                }
            }
        }
    }
    Ok(data)
}

fn add_metadata_mod(
    _game: &GameInstallation,
    mod_dir: &Path,
    metadata_path: &Path,
    is_workshop: bool,
    drafts: &mut Vec<ModDraft>,
) {
    let mut warning = None;
    let data = match parse_metadata_file(metadata_path) {
        Ok(data) => data,
        Err(error) => {
            warning = Some(format!("metadata.json 解析失败：{error}"));
            DescriptorData::default()
        }
    };
    let folder = folder_name(mod_dir);
    let from_folder = if is_workshop && is_ascii_digits(&folder) {
        Some(folder.clone())
    } else {
        None
    };
    let workshop_id = data
        .remote_file_id
        .as_deref()
        .filter(|value| is_ascii_digits(value))
        .map(str::to_string)
        .or(from_folder);
    let id = if let Some(steam_id) = workshop_id.as_ref() {
        format!("mod/ugc_{steam_id}.mod")
    } else if is_workshop {
        format!("workshop:{}:{folder}", _game.id)
    } else {
        format!("local:{}:{folder}", _game.id)
    };
    let name = data.name.unwrap_or_else(|| folder.clone());
    let thumbnail_path = find_thumbnail(Some(mod_dir), None, data.picture.as_deref());
    drafts.push(ModDraft {
        id,
        name,
        version: data.version.unwrap_or_default(),
        supported_version: data.supported_version.unwrap_or_default(),
        path: Some(mod_dir.to_path_buf()),
        archive_path: None,
        thumbnail_path,
        workshop_id,
        source: if is_workshop {
            ModSource::Workshop
        } else {
            ModSource::Local
        },
        description: data.description.unwrap_or_default(),
        tags: data.tags,
        unregistered: is_workshop,
        warning,
        has_registry_descriptor: false,
    });
}

fn add_standalone_descriptor_dir(
    game: &GameInstallation,
    mod_dir: &Path,
    is_workshop: bool,
    drafts: &mut Vec<ModDraft>,
) {
    let descriptor_path = mod_dir.join("descriptor.mod");
    let folder = folder_name(mod_dir);
    let parsed = fs_util::read_text(&descriptor_path).and_then(|text| {
        descriptor::parse(&text).map_err(|error| {
            AppError::new(
                ErrorKind::InvalidData,
                format!("{}: {error}", descriptor_path.display()),
            )
        })
    });
    let mut warning = None;
    let data = match parsed {
        Ok(data) => data,
        Err(error) => {
            warning = Some(format!("descriptor.mod 解析失败：{error}"));
            DescriptorData::default()
        }
    };
    let workshop_id = workshop_id_from_path(mod_dir)
        .or_else(|| {
            if is_workshop && is_ascii_digits(&folder) {
                Some(folder.clone())
            } else {
                None
            }
        })
        .or(data.remote_file_id.filter(|id| is_ascii_digits(id)));
    let id = match workshop_id.as_ref() {
        Some(steam_id) => format!("mod/ugc_{steam_id}.mod"),
        None if is_workshop => format!("mod/{folder}.mod"),
        None => format!("mod/{folder}.mod"),
    };
    let name_was_empty = data.name.as_deref().map(str::trim).unwrap_or("").is_empty();
    let name = data
        .name
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| folder.clone());
    if warning.is_none() && name_was_empty {
        warning = Some("descriptor.mod 缺少 name，显示目录名".to_string());
    }
    let thumbnail_path = find_thumbnail(Some(mod_dir), None, data.picture.as_deref());
    drafts.push(ModDraft {
        id,
        name,
        version: data.version.unwrap_or_default(),
        supported_version: data.supported_version.unwrap_or_default(),
        path: Some(mod_dir.to_path_buf()),
        archive_path: None,
        thumbnail_path,
        workshop_id,
        source: if is_workshop {
            ModSource::Workshop
        } else {
            ModSource::Local
        },
        description: data.description.unwrap_or_default(),
        tags: data.tags,
        unregistered: true,
        warning,
        has_registry_descriptor: false,
    });
    let _ = game;
}

fn scan_root(root: &Path, game: &GameInstallation, drafts: &mut Vec<ModDraft>) -> AppResult<()> {
    if !root.exists() {
        return Ok(());
    }
    if root.is_file() {
        if root
            .extension()
            .map(|ext| ext.to_string_lossy().eq_ignore_ascii_case("mod"))
            .unwrap_or(false)
        {
            add_descriptor_file(game, root, drafts)?;
        }
        return Ok(());
    }
    let metadata = root.join(".metadata").join("metadata.json");
    if metadata.is_file() {
        add_metadata_mod(
            game,
            root,
            &metadata,
            workshop_id_from_path(root).is_some(),
            drafts,
        );
        return Ok(());
    }
    if root.join("descriptor.mod").is_file() {
        add_standalone_descriptor_dir(game, root, workshop_id_from_path(root).is_some(), drafts);
        return Ok(());
    }

    let entries = fs_util::read_dir_sorted(root);
    for entry in &entries {
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .map(|ext| ext.to_string_lossy().eq_ignore_ascii_case("mod"))
                .unwrap_or(false)
        {
            add_descriptor_file(game, &path, drafts)?;
        }
    }
    for entry in &entries {
        let path = entry.path();
        if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            continue;
        }
        let metadata = path.join(".metadata").join("metadata.json");
        if metadata.is_file() {
            add_metadata_mod(
                game,
                &path,
                &metadata,
                workshop_id_from_path(&path).is_some(),
                drafts,
            );
        } else if path.join("descriptor.mod").is_file() {
            add_standalone_descriptor_dir(
                game,
                &path,
                workshop_id_from_path(&path).is_some(),
                drafts,
            );
        }
    }
    Ok(())
}

fn scan_workshop(game: &GameInstallation, drafts: &mut Vec<ModDraft>) {
    let app_id = game.app_id;
    let Some(app_id) = app_id else {
        return;
    };
    for library in games::steam_libraries() {
        let content = library
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join(app_id.to_string());
        if !content.is_dir() {
            continue;
        }
        for entry in fs_util::read_dir_sorted(&content) {
            if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                continue;
            }
            let mod_dir = entry.path();
            let metadata = mod_dir.join(".metadata").join("metadata.json");
            if metadata.is_file() {
                add_metadata_mod(game, &mod_dir, &metadata, true, drafts);
            } else if mod_dir.join("descriptor.mod").is_file() {
                add_standalone_descriptor_dir(game, &mod_dir, true, drafts);
            }
        }
    }
}

fn scan_cs2(game: &GameInstallation, drafts: &mut Vec<ModDraft>) {
    if !game.id.eq_ignore_ascii_case("cities_skylines_2") {
        return;
    }
    let pdx_root = game.mod_path.join("pdx_mods");
    if pdx_root.is_dir() {
        for entry in fs_util::read_dir_sorted(&pdx_root) {
            if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                continue;
            }
            let path = entry.path();
            let folder = folder_name(&path);
            let source_id = folder.split('_').next().unwrap_or(&folder).to_string();
            let id = if is_ascii_digits(&source_id) {
                format!("pdx:{source_id}")
            } else {
                format!("local:{}:{folder}", game.id)
            };
            let workshop_id = is_ascii_digits(&source_id).then_some(source_id);
            drafts.push(ModDraft {
                id,
                name: folder,
                path: Some(path),
                workshop_id,
                source: ModSource::Workshop,
                unregistered: false,
                warning: None,
                ..ModDraft::default()
            });
        }
    }
}

fn merge_drafts(drafts: Vec<ModDraft>, game: &GameInstallation) -> Vec<ModEntry> {
    let mut merged: Vec<ModDraft> = Vec::new();
    for draft in drafts {
        let mut match_index = None;
        for (index, existing) in merged.iter().enumerate() {
            let same_path = match (existing.path.as_ref(), draft.path.as_ref()) {
                (Some(left), Some(right)) => fs_util::same_path(left, right),
                _ => false,
            };
            let same_workshop = existing.workshop_id.is_some()
                && draft.workshop_id.is_some()
                && existing.workshop_id == draft.workshop_id;
            let same_id = existing.id == draft.id;
            if same_path || same_workshop || same_id {
                match_index = Some(index);
                break;
            }
        }
        if let Some(index) = match_index {
            let existing = &mut merged[index];
            if !draft.has_registry_descriptor && existing.has_registry_descriptor {
                merge_missing_fields(existing, &draft);
            } else if draft.has_registry_descriptor && !existing.has_registry_descriptor {
                let mut replacement = draft;
                merge_missing_fields(&mut replacement, existing);
                replacement.unregistered = false;
                if replacement.warning.is_none() {
                    replacement.warning = existing.warning.clone();
                }
                *existing = replacement;
            } else {
                if existing.name.trim().is_empty()
                    || existing.name.starts_with("ugc_")
                    || existing.name
                        == folder_name(existing.path.as_deref().unwrap_or(Path::new("")))
                {
                    if !draft.name.trim().is_empty() {
                        existing.name = draft.name.clone();
                    }
                }
                if draft.has_registry_descriptor || existing.has_registry_descriptor {
                    existing.unregistered = false;
                }
                merge_missing_fields(existing, &draft);
            }
        } else {
            merged.push(draft);
        }
    }

    let mut rows: Vec<ModEntry> = merged
        .into_iter()
        .map(|draft| {
            let size_source = draft.archive_path.as_ref().or(draft.path.as_ref());
            let size_bytes = size_source
                .map(|path| fs_util::size_of_path(path))
                .unwrap_or(0);
            let mut warning = draft.warning;
            if warning.is_none()
                && game.id.eq_ignore_ascii_case("victoria3")
                && draft
                    .path
                    .as_ref()
                    .is_some_and(|path| fs_util::contains_non_ascii(&path.to_string_lossy()))
            {
                warning = Some("Victoria 3 无法加载含非 ASCII 字符的 mod 路径".to_string());
            }
            ModEntry {
                id: draft.id,
                game_id: game.id.clone(),
                name: draft.name,
                version: draft.version,
                supported_version: draft.supported_version,
                path: draft.path,
                archive_path: draft.archive_path,
                thumbnail_path: draft.thumbnail_path,
                size_bytes,
                workshop_id: draft.workshop_id,
                source: draft.source,
                description: draft.description,
                tags: draft.tags,
                enabled: false,
                in_playset: false,
                unregistered: draft.unregistered,
                warning,
            }
        })
        .collect();
    rows.sort_by(|left, right| {
        left.name
            .to_ascii_lowercase()
            .cmp(&right.name.to_ascii_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });
    rows
}

fn merge_missing_fields(target: &mut ModDraft, source: &ModDraft) {
    if target.version.is_empty() {
        target.version = source.version.clone();
    }
    if target.supported_version.is_empty() {
        target.supported_version = source.supported_version.clone();
    }
    if target.path.is_none() {
        target.path = source.path.clone();
    }
    if target.archive_path.is_none() {
        target.archive_path = source.archive_path.clone();
    }
    if target.thumbnail_path.is_none() {
        target.thumbnail_path = source.thumbnail_path.clone();
    }
    if target.workshop_id.is_none() {
        target.workshop_id = source.workshop_id.clone();
    }
    if target.description.is_empty() {
        target.description = source.description.clone();
    }
    if target.tags.is_empty() {
        target.tags = source.tags.clone();
    }
    if target.warning.is_none() {
        target.warning = source.warning.clone();
    }
}

fn v0_key(value: &str) -> String {
    let trimmed = value.trim().replace('\\', "/");
    if trimmed.contains('/') {
        trimmed.to_ascii_lowercase()
    } else if trimmed.to_ascii_lowercase().ends_with(".mod") {
        format!("mod/{}", trimmed.to_ascii_lowercase())
    } else {
        trimmed.to_ascii_lowercase()
    }
}

fn path_match_keys(entry: &ModEntry) -> Vec<String> {
    let mut keys = Vec::new();
    for path in [entry.path.as_ref(), entry.archive_path.as_ref()]
        .into_iter()
        .flatten()
    {
        keys.push(fs_util::norm_key(path));
        if let Some(name) = path.file_name() {
            keys.push(format!(
                "leaf:{}",
                name.to_string_lossy().to_ascii_lowercase()
            ));
        }
    }
    keys
}

fn add_playlist_enabled_state(
    game: &GameInstallation,
    document: &loadfile::LoadFileContent,
    kind: LoadFileKind,
    rows: &mut [ModEntry],
) {
    match kind {
        LoadFileKind::DlcLoadV0 => {
            let enabled: HashSet<String> =
                document.enabled_mods.iter().map(|id| v0_key(id)).collect();
            for row in rows.iter_mut() {
                let key = v0_key(&row.id);
                if !row.unregistered && enabled.contains(&key) {
                    row.enabled = true;
                }
            }
        }
        LoadFileKind::ContentLoadV1 | LoadFileKind::ContentLoadV1_1 => {
            let enabled: HashSet<String> = document
                .enabled_mods
                .iter()
                .chain(document.enabled_ugc.iter())
                .flat_map(|path| {
                    let path = Path::new(path);
                    let mut keys = vec![fs_util::norm_key(path)];
                    if let Some(name) = path.file_name() {
                        keys.push(format!(
                            "leaf:{}",
                            name.to_string_lossy().to_ascii_lowercase()
                        ));
                    }
                    keys
                })
                .collect();
            for row in rows.iter_mut() {
                if path_match_keys(row).iter().any(|key| enabled.contains(key)) {
                    row.enabled = true;
                }
            }
        }
        LoadFileKind::PlaysetConfigV1 => {
            let active_id = document
                .raw
                .get("activePlaysetId")
                .and_then(Value::as_str)
                .unwrap_or("");
            let Some(playsets) = document.raw.get("playsets").and_then(Value::as_array) else {
                return;
            };
            let active = playsets
                .iter()
                .find(|node| {
                    node.get("id")
                        .and_then(Value::as_str)
                        .map(|id| id.eq_ignore_ascii_case(active_id))
                        .unwrap_or(false)
                })
                .or_else(|| playsets.first());
            if let Some(mods) = active
                .and_then(|node| node.get("mods"))
                .and_then(Value::as_array)
            {
                let enabled_ids: HashSet<String> = mods
                    .iter()
                    .filter(|item| {
                        item.get("isEnabled")
                            .and_then(Value::as_bool)
                            .unwrap_or(true)
                    })
                    .filter_map(|item| item.get("sourceId").and_then(Value::as_str))
                    .map(|id| id.to_ascii_lowercase())
                    .collect();
                for row in rows.iter_mut() {
                    let id_key = row
                        .workshop_id
                        .clone()
                        .or_else(|| row.id.strip_prefix("pdx:").map(str::to_string))
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if !id_key.is_empty() && enabled_ids.contains(&id_key) {
                        row.enabled = true;
                    }
                }
            }
        }
        LoadFileKind::PlaysetsJsonV1 => {
            let Some(playsets) = document.raw.get("playsets").and_then(Value::as_array) else {
                return;
            };
            let active = playsets
                .iter()
                .find(|node| {
                    node.get("isActive")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                })
                .or_else(|| playsets.iter().find(|node| node.get("isActive").is_none()));
            if let Some(entries) = active
                .and_then(|node| node.get("orderedListMods"))
                .and_then(Value::as_array)
            {
                let enabled_paths: HashSet<String> = entries
                    .iter()
                    .filter(|entry| {
                        entry
                            .get("isEnabled")
                            .and_then(Value::as_bool)
                            .unwrap_or(true)
                    })
                    .filter_map(|entry| entry.get("path").and_then(Value::as_str))
                    .map(|path| fs_util::norm_key(Path::new(path)))
                    .collect();
                for row in rows.iter_mut() {
                    if path_match_keys(row)
                        .iter()
                        .any(|key| enabled_paths.contains(key))
                    {
                        row.enabled = true;
                    }
                }
            }
        }
    }
    let _ = game;
}

/// Scan all local mods for `game`, merging extra roots when supplied.
pub fn scan_mods(game: &GameInstallation, extra_paths: &[PathBuf]) -> AppResult<Vec<ModEntry>> {
    let mut drafts = Vec::new();
    if game.id.eq_ignore_ascii_case("cities_skylines_2") {
        scan_cs2(game, &mut drafts);
    }
    scan_root(&game.mod_path, game, &mut drafts)?;
    scan_workshop(game, &mut drafts);
    for extra in extra_paths {
        scan_root(extra, game, &mut drafts)?;
    }
    let mut rows = merge_drafts(drafts, game);

    let path = loadfile::load_file_path(game);
    let document = loadfile::read_load_file(&path)?;
    let kind = loadfile::format_for_game(game);
    add_playlist_enabled_state(game, &document, kind, &mut rows);
    for row in rows.iter_mut() {
        row.in_playset = row.enabled;
    }
    Ok(rows)
}

pub fn annotate_mods_with_playsets(rows: &mut [ModEntry], playsets: &[crate::contracts::PlaySet]) {
    for row in rows.iter_mut() {
        row.in_playset = playsets.iter().any(|playset| {
            playset.game_id.eq_ignore_ascii_case(&row.game_id)
                && playset.mods.iter().any(|item| item.mod_id == row.id)
        });
    }
}

pub fn descriptor_path_for(game: &GameInstallation, entry: &ModEntry) -> Option<PathBuf> {
    let file = entry.id.strip_prefix("mod/")?;
    if !file.to_ascii_lowercase().ends_with(".mod") {
        return None;
    }
    let candidate = game.mod_path.join(file);
    if candidate.is_file() {
        return Some(candidate);
    }
    None
}

pub fn dependencies_for(game: &GameInstallation, entry: &ModEntry) -> Vec<String> {
    if let Some(path) = descriptor_path_for(game, entry) {
        if let Ok(text) = fs_util::read_text(&path) {
            if let Ok(data) = descriptor::parse(&text) {
                return data.dependencies;
            }
        }
    }
    if let Some(dir) = entry.path.as_deref() {
        let metadata = dir.join(".metadata").join("metadata.json");
        if metadata.is_file() {
            if let Ok(data) = parse_metadata_file(&metadata) {
                return data.dependencies;
            }
        }
        let descriptor = dir.join("descriptor.mod");
        if descriptor.is_file() {
            if let Ok(text) = fs_util::read_text(&descriptor) {
                if let Ok(data) = descriptor::parse(&text) {
                    return data.dependencies;
                }
            }
        }
    }
    let _ = game;
    Vec::new()
}

pub fn find_mod<'a>(rows: &'a [ModEntry], id: &str) -> Option<&'a ModEntry> {
    rows.iter().find(|row| row.id.eq_ignore_ascii_case(id))
}

pub fn duplicate_id_check(rows: &[ModEntry]) -> AppResult<()> {
    let mut seen = HashMap::new();
    for row in rows {
        if let Some(existing) = seen.insert(row.id.to_ascii_lowercase(), &row.id) {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("重复的 mod id: {existing} / {}", row.id),
            ));
        }
    }
    Ok(())
}
