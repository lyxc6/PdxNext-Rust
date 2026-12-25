//! Local Mod Studio: create and edit drafts, preview publish payloads, package
//! local archives, and bind Workshop ids without pretending to publish.

mod descriptor;
pub mod paradox_publish;
pub mod publish;
pub mod projects;
pub mod recovery;
mod zip;

pub use descriptor::{
    family_for_game, folder_slug, validate_folder_name, ModDescriptorFamily,
};
pub use publish::check_workshop_ownership as verify_workshop_ownership;
pub use publish::{
    build_request as build_publish_request, check_workshop_ownership, publish_draft_to_steam,
    PublishOutcome, WorkshopOwnership,
};
pub use projects::{project_state, snapshot_draft, ProjectState};
pub use recovery::{
    cache_own_items, cached_download_items, create_snapshot, detect_missing, project_health,
    project_recoveries, refresh_own_items, restore_snapshot, verify_snapshot, DownloadCandidate,
    MissingReason, MissingSnapshot, ProjectHealth, ProjectRecovery,
};

const MAX_MEDIA_ATTACHMENTS: usize = 16;
const MAX_PREVIEW_BYTES: u64 = 1024 * 1024;
const MAX_EXTRA_PREVIEWS: usize = 8;

fn is_preview_image(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
            )
        })
}

fn validate_preview_image(source: &Path) -> AppResult<u64> {
    let bytes = fs::metadata(source).map_err(|error| AppError::path(source, error))?.len();
    if !is_preview_image(source) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "主封面必须是 PNG、JPG、JPEG、GIF、WebP 或 BMP 图片",
        ));
    }
    if bytes == 0 || bytes >= MAX_PREVIEW_BYTES {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "主封面必须是 1 MB 以下的非空图片",
        ));
    }
    Ok(bytes)
}

/// A media attachment as the form shows it, with the problems Steam would
/// otherwise silently ignore.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioMedia {
    pub path: PathBuf,
    pub file_name: String,
    pub bytes: u64,
    /// Uploaded as an additional Steam preview image.
    pub is_preview: bool,
    /// `Some(reason)` when the file can never be uploaded.
    pub problem: Option<String>,
}

/// Describe attachments from the saved draft, resolving each one inside the
/// draft folder. Missing files are reported instead of silently dropped.
pub fn describe_media(draft: &ModDraft) -> Vec<StudioMedia> {
    let target = absolute_path(&draft.path);
    draft
        .attachments
        .iter()
        .map(|attachment| {
            let resolved = resolve_attachment(&target, attachment);
            let display = resolved.as_deref().unwrap_or(attachment.as_path());
            let file_name = display
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("attachment")
                .to_string();
            match resolved {
                None => StudioMedia {
                    path: attachment.clone(),
                    file_name,
                    bytes: 0,
                    is_preview: false,
                    problem: Some("附件不存在或不在草稿目录内".to_string()),
                },
                Some(path) => {
                    let bytes = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
                    let is_preview = is_preview_image(&path);
                    let problem = if is_preview && (bytes == 0 || bytes >= MAX_PREVIEW_BYTES) {
                        Some("预览图必须是 1 MB 以下的非空图片".to_string())
                    } else {
                        None
                    };
                    StudioMedia {
                        path: attachment.clone(),
                        file_name,
                        bytes,
                        is_preview,
                        problem,
                    }
                }
            }
        })
        .collect()
}

/// Describe externally chosen media before they are imported into the draft.
pub fn describe_media_paths(paths: &[PathBuf]) -> Vec<StudioMedia> {
    paths
        .iter()
        .map(|path| {
            let absolute = absolute_path(path);
            let file_name = absolute
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("attachment")
                .to_string();
            let bytes = fs::metadata(&absolute).map(|meta| meta.len()).unwrap_or(0);
            let is_preview = is_preview_image(&absolute);
            let problem = if !absolute.is_file() {
                Some("文件不存在".to_string())
            } else if is_preview && (bytes == 0 || bytes >= MAX_PREVIEW_BYTES) {
                Some("预览图必须是 1 MB 以下的非空图片".to_string())
            } else {
                None
            };
            StudioMedia {
                path: absolute,
                file_name,
                bytes,
                is_preview,
                problem,
            }
        })
        .collect()
}

/// Whether an attachment can be sent as an extra Steam preview.
///
/// Steam accepts only images under 1 MB and at most eight extra previews.
pub fn preview_slots(media: &[StudioMedia]) -> AppResult<Vec<PathBuf>> {
    let mut previews = Vec::new();
    for entry in media.iter().filter(|entry| entry.is_preview) {
        if entry.bytes == 0 || entry.bytes >= MAX_PREVIEW_BYTES {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("预览图必须是 1 MB 以下的非空图片: {}", entry.file_name),
            ));
        }
        if previews.len() == MAX_EXTRA_PREVIEWS {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("附加预览最多 {MAX_EXTRA_PREVIEWS} 个"),
            ));
        }
        previews.push(entry.path.clone());
    }
    Ok(previews)
}

const COMMON_TAGS: &[&str] = &[
    "Balance", "Events", "Expansion", "Fixes", "Gameplay", "Graphics", "Historical", "Map",
    "Sound", "Total Conversion", "Translation", "Utilities", "Warfare",
];
const VICTORIA3_TAGS: &[&str] = &[
    "Alternative History", "Balance", "Cultures And Religions", "Diplomacy",
    "Economy And Buildings", "Events", "Expansion", "Fixes", "Flags", "Gameplay", "Graphics",
    "Historical", "Interest Groups", "Journal Entries", "Map", "New Nations", "Pops", "Sound",
    "Technologies", "Total Conversion", "Trade", "Translation", "Utilities", "Warfare",
];
const CK3_TAGS: &[&str] = &[
    "Alternative History", "Balance", "Characters", "Culture", "Events", "Expansion", "Fixes",
    "Gameplay", "Graphics", "Historical", "Interface", "Map", "Religion", "Sound",
    "Total Conversion", "Translation", "Utilities", "Warfare",
];
const STELLARIS_TAGS: &[&str] = &[
    "Balance", "Events", "Expansion", "Fixes", "Gameplay", "Graphics", "Historical", "Interface",
    "Map", "Megastructures", "Ships", "Sound", "Species", "Technologies", "Total Conversion",
    "Translation", "Utilities", "Warfare",
];
const EU4_TAGS: &[&str] = &[
    "Balance", "Events", "Expansion", "Fixes", "Gameplay", "Graphics", "Historical", "Interface",
    "Map", "Missions", "Sound", "Total Conversion", "Trade", "Translation", "Utilities", "Warfare",
];
const HOI4_TAGS: &[&str] = &[
    "Balance", "Events", "Expansion", "Fixes", "Gameplay", "Graphics", "Historical", "Interface",
    "Map", "Sound", "Technologies", "Total Conversion", "Translation", "Units", "Utilities",
    "Warfare",
];
const IMPERATOR_TAGS: &[&str] = &[
    "Balance", "Events", "Expansion", "Fixes", "Gameplay", "Graphics", "Historical", "Interface",
    "Map", "Religion", "Sound", "Total Conversion", "Translation", "Utilities", "Warfare",
];

fn workshop_tag_catalog(game_id: &str) -> &'static [&'static str] {
    match steam::canonical_game_id(game_id).as_str() {
        "victoria3" => VICTORIA3_TAGS,
        "ck3" => CK3_TAGS,
        "stellaris" => STELLARIS_TAGS,
        "eu4" | "eu5" => EU4_TAGS,
        "hoi4" => HOI4_TAGS,
        "imperator_rome" => IMPERATOR_TAGS,
        _ => COMMON_TAGS,
    }
}

/// Candidate tags for a game, with the draft's own tags kept even when they
/// are not in the catalog.
pub fn tag_options(game_id: &str, selected: &[String]) -> Vec<String> {
    let mut options: Vec<String> = workshop_tag_catalog(game_id)
        .iter()
        .map(|tag| (*tag).to_string())
        .collect();
    for tag in clean_tags(selected) {
        if !options
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&tag))
        {
            options.push(tag);
        }
    }
    options
}

/// Toggle one candidate tag in a tag list.
pub fn toggle_tag(tags: &mut Vec<String>, tag: &str) {
    if let Some(index) = tags
        .iter()
        .position(|existing| existing.eq_ignore_ascii_case(tag))
    {
        tags.remove(index);
    } else {
        tags.push(tag.to_string());
    }
    *tags = clean_tags(tags);
}

fn fallback_tag_label_zh(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "alternative history" => Some("架空历史"),
        "balance" => Some("平衡性"),
        "character focuses" => Some("角色重心"),
        "character interactions" => Some("角色互动"),
        "characters" => Some("角色"),
        "culture" => Some("文化"),
        "cultures and religions" => Some("文化与宗教"),
        "decisions" => Some("决议"),
        "diplomacy" => Some("外交"),
        "economy and buildings" => Some("经济与建筑"),
        "events" => Some("事件"),
        "expansion" => Some("扩展"),
        "fixes" => Some("修复"),
        "flags" => Some("旗帜"),
        "gameplay" => Some("游戏玩法"),
        "graphics" => Some("图形"),
        "historical" => Some("历史"),
        "interest groups" => Some("利益集团"),
        "interface" => Some("界面"),
        "journal entries" => Some("日志条目"),
        "map" => Some("地图"),
        "megastructures" => Some("巨型结构"),
        "missions" => Some("任务树"),
        "new nations" => Some("新国家"),
        "pops" => Some("人口"),
        "religion" => Some("宗教"),
        "ships" => Some("舰船"),
        "sound" => Some("音效"),
        "species" => Some("物种"),
        "submod" => Some("子模组"),
        "technologies" => Some("科技"),
        "total conversion" | "total conversions" => Some("完全转换"),
        "trade" => Some("贸易"),
        "translation" => Some("翻译"),
        "units" => Some("兵种"),
        "utilities" => Some("实用工具"),
        "warfare" => Some("战争"),
        _ => None,
    }
}

/// Display label for a canonical Workshop tag value. Reuses the verified
/// `workshop::catalog` mapping first so Studio stays aligned with the browser.
pub fn tag_label(app_id: Option<u32>, value: &str, zh: bool) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(app_id) = app_id {
        if let Some(game) = crate::workshop::catalog::game(app_id) {
            for group in game.groups {
                for option in group.options {
                    if option.value.eq_ignore_ascii_case(trimmed) {
                        let candidate = if zh { option.label_zh } else { option.label_en };
                        if !zh || candidate != option.value {
                            return candidate.to_string();
                        }
                    }
                }
            }
        }
    }
    if zh {
        if let Some(label) = fallback_tag_label_zh(trimmed) {
            return label.to_string();
        }
    }
    trimmed.to_string()
}

/// Resolve user input (Chinese display label or English value) back to the
/// canonical English Workshop tag value. Unknown custom tags are kept as-is.
pub fn resolve_tag_value(game_id: &str, app_id: Option<u32>, input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    for value in workshop_tag_catalog(game_id) {
        if value.eq_ignore_ascii_case(trimmed) {
            return (*value).to_string();
        }
        let zh = tag_label(app_id, value, true);
        if zh == trimmed {
            return (*value).to_string();
        }
    }
    if let Some(app_id) = app_id {
        if let Some(game) = crate::workshop::catalog::game(app_id) {
            for group in game.groups {
                for option in group.options {
                    if option.value.eq_ignore_ascii_case(trimmed) || option.label_zh == trimmed {
                        return option.value.to_string();
                    }
                }
            }
        }
    }
    trimmed.to_string()
}


use crate::contracts::{
    AppError, AppResult, ErrorKind, GameInstallation, ModDraft, ModLocalization, PublishPreview,
};
use crate::steam;
use descriptor::{
    absolute_path, atomic_write, clean_tags, edit_legacy_descriptor,
    edit_legacy_descriptor_picture, edit_metadata_json, edit_metadata_json_picture,
    legacy_common_descriptor, legacy_outer_descriptor, metadata_payload, parse_legacy_descriptor,
    placeholder_png, pretty_json, validate_safe_component,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

const SIDECAR_NAME: &str = ".pdxnext-studio.json";
const DEFAULT_VERSION: &str = "0.1.0";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateModDraftRequest {
    pub folder_name: String,
    pub name: String,
    pub version: String,
    pub supported_version: String,
    pub tags: Vec<String>,
    pub description: String,
    pub thumbnail_source: Option<PathBuf>,
    pub visibility: String,
    pub languages: Vec<ModLocalization>,
    pub attachments: Vec<PathBuf>,
    pub youtube_url: String,
}

impl Default for CreateModDraftRequest {
    fn default() -> Self {
        Self {
            folder_name: String::new(),
            name: String::new(),
            version: DEFAULT_VERSION.to_string(),
            supported_version: String::new(),
            tags: Vec::new(),
            description: String::new(),
            thumbnail_source: None,
            visibility: "public".to_string(),
            languages: Vec::new(),
            attachments: Vec::new(),
            youtube_url: String::new(),
        }
    }
}

impl CreateModDraftRequest {
    pub fn new(folder_name: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            folder_name: folder_name.into(),
            name: name.into(),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct StudioSidecar {
    #[serde(default = "default_sidecar_version")]
    version: u32,
    #[serde(default)]
    description: String,
    #[serde(default = "default_visibility")]
    visibility: String,
    #[serde(default)]
    languages: Vec<ModLocalization>,
    #[serde(default)]
    attachments: Vec<PathBuf>,
    #[serde(default)]
    youtube_url: String,
    #[serde(default)]
    published: bool,
    #[serde(default)]
    workshop_id: Option<String>,
}

fn default_sidecar_version() -> u32 {
    1
}

fn default_visibility() -> String {
    "public".to_string()
}

impl StudioSidecar {
    fn from_draft(draft: &ModDraft) -> Self {
        Self {
            version: 1,
            description: draft.description.clone(),
            visibility: draft.visibility.clone(),
            languages: draft.languages.clone(),
            attachments: draft.attachments.clone(),
            youtube_url: draft.youtube_url.clone(),
            published: draft.published,
            workshop_id: draft.workshop_id.clone(),
        }
    }
}

pub fn descriptor_family(game: &GameInstallation) -> ModDescriptorFamily {
    family_for_game(game)
}

fn mod_root(game: &GameInstallation) -> PathBuf {
    absolute_path(&game.mod_path)
}

fn draft_path(game: &GameInstallation, folder_name: &str) -> PathBuf {
    mod_root(game).join(folder_name)
}

fn sidecar_path(target: &Path) -> PathBuf {
    target.join(SIDECAR_NAME)
}

fn outer_descriptor_path(game: &GameInstallation, folder_name: &str) -> PathBuf {
    mod_root(game).join(format!("{folder_name}.mod"))
}

fn metadata_descriptor_path(target: &Path) -> PathBuf {
    target.join(".metadata").join("metadata.json")
}

fn inner_descriptor_path(target: &Path) -> PathBuf {
    target.join("descriptor.mod")
}

fn normalize_visibility(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "" | "public" | "0" => Some("public"),
        "friends" | "friend" | "1" => Some("friends"),
        "private" | "2" => Some("private"),
        "unlisted" | "3" => Some("unlisted"),
        _ => None,
    }
}

fn visibility_number(value: &str) -> Option<u32> {
    match normalize_visibility(value)? {
        "public" => Some(0),
        "friends" => Some(1),
        "private" => Some(2),
        "unlisted" => Some(3),
        _ => None,
    }
}

fn clean_languages(languages: &[ModLocalization]) -> Vec<ModLocalization> {
    let mut cleaned: Vec<ModLocalization> = Vec::new();
    for language in languages {
        let code = language.language.trim();
        if code.is_empty() {
            continue;
        }
        let normalized = ModLocalization {
            language: code.to_string(),
            title: language.title.trim().to_string(),
            description: language.description.trim().to_string(),
        };
        if let Some(existing) = cleaned
            .iter_mut()
            .find(|item| item.language.eq_ignore_ascii_case(code))
        {
            *existing = normalized;
        } else {
            cleaned.push(normalized);
        }
    }
    cleaned
}

fn stored_attachment(target: &Path, path: &Path) -> Option<PathBuf> {
    let root = absolute_path(target).canonicalize().ok()?;
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let resolved = candidate.canonicalize().ok()?;
    if !resolved.is_file() || !resolved.starts_with(&root) {
        return None;
    }
    resolved
        .strip_prefix(&root)
        .ok()
        .filter(|relative| !relative.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

fn resolve_attachment(target: &Path, path: &Path) -> Option<PathBuf> {
    let relative = stored_attachment(target, path)?;
    absolute_path(target).canonicalize().ok()?.join(relative).canonicalize().ok()
}

fn import_external_attachment(target: &Path, source: &Path) -> AppResult<PathBuf> {
    let source = absolute_path(source);
    if !source.is_file() {
        return Err(AppError::new(
            ErrorKind::Path,
            format!("附件不存在或不是文件: {}", source.display()),
        ));
    }
    let attachment_dir = target.join("_attachments");
    fs::create_dir_all(&attachment_dir).map_err(|error| AppError::path(&attachment_dir, error))?;
    let file_name = source
        .file_name()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| std::ffi::OsStr::new("attachment"));
    let mut candidate = attachment_dir.join(file_name);
    let mut suffix = 1usize;
    while candidate.exists() {
        let stem = Path::new(file_name)
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("attachment");
        let extension = Path::new(file_name)
            .extension()
            .and_then(|value| value.to_str());
        let name = match extension {
            Some(extension) if !extension.is_empty() => {
                format!("{stem}_{suffix}.{extension}")
            }
            _ => format!("{stem}_{suffix}"),
        };
        candidate = attachment_dir.join(name);
        suffix += 1;
    }
    fs::copy(&source, &candidate).map_err(|error| AppError::path(&source, error))?;
    stored_attachment(target, &candidate).ok_or_else(|| {
        AppError::new(
            ErrorKind::Path,
            format!("无法保存附件: {}", source.display()),
        )
    })
}

fn validate_attachments(target: &Path, attachments: &[PathBuf]) -> AppResult<Vec<PathBuf>> {
    if attachments.len() > MAX_MEDIA_ATTACHMENTS {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!("媒体附件最多 {MAX_MEDIA_ATTACHMENTS} 个"),
        ));
    }
    let mut resolved = Vec::new();
    for attachment in attachments {
        let stored = stored_attachment(target, attachment).unwrap_or_else(|| {
            if attachment.is_absolute()
                || attachment
                    .components()
                    .any(|component| !matches!(component, Component::Normal(_)))
            {
                import_external_attachment(target, attachment).unwrap_or_default()
            } else {
                PathBuf::new()
            }
        });
        if stored.as_os_str().is_empty() {
            return Err(AppError::new(
                ErrorKind::Path,
                format!("附件不存在或不在草稿目录内: {}", attachment.display()),
            ));
        }
        if !resolved.iter().any(|existing: &PathBuf| existing == &stored) {
            resolved.push(stored);
        }
    }
    Ok(resolved)
}

fn loaded_attachments(target: &Path, attachments: &[PathBuf]) -> Vec<PathBuf> {
    attachments
        .iter()
        .filter_map(|attachment| stored_attachment(target, attachment))
        .collect()
}

/// Create a new local Mod draft under the game's `mod` directory.
pub fn create_draft(
    game: &GameInstallation,
    request: &CreateModDraftRequest,
) -> AppResult<ModDraft> {
    let family = family_for_game(game);
    if !family.can_create() {
        return Err(AppError::unsupported(format!(
            "游戏 {} 当前不支持本地 Mod 描述符",
            game.id
        )));
    }
    if game.mod_path.as_os_str().is_empty() {
        return Err(AppError::new(
            ErrorKind::Path,
            format!("游戏 {} 未配置 Mod 目录", game.id),
        ));
    }
    let name = request.name.trim();
    if name.is_empty() {
        return Err(AppError::new(ErrorKind::InvalidData, "Mod 名称不能为空"));
    }
    let version = if request.version.trim().is_empty() {
        DEFAULT_VERSION
    } else {
        request.version.trim()
    };
    let supported_version = request.supported_version.trim();
    let description = request.description.trim();
    let tags = clean_tags(&request.tags);
    let visibility = normalize_visibility(&request.visibility).ok_or_else(|| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("无效可见性 '{}'", request.visibility),
        )
    })?;
    let languages = clean_languages(&request.languages);
    let youtube_url = request.youtube_url.trim().to_string();
    let root = mod_root(game);
    fs::create_dir_all(&root).map_err(|error| AppError::path(&root, error))?;
    let target = descriptor::new_folder_target(&root, &request.folder_name)?;
    let outer = outer_descriptor_path(game, &request.folder_name);
    if outer.exists() {
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!("Mod 目录或描述符已存在: {}", target.display()),
        ));
    }
    if steam::canonical_game_id(&game.id) == "victoria3" && !target.to_string_lossy().is_ascii() {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "Victoria 3 不支持包含非 ASCII 字符的 Mod 路径",
        ));
    }
    let thumbnail_bytes = match &request.thumbnail_source {
        Some(source) => {
            let path = absolute_path(source);
            validate_preview_image(&path)?;
            fs::read(&path).map_err(|error| AppError::path(&path, error))?
        }
        None => placeholder_png(96, 96),
    };

    fs::create_dir_all(&target).map_err(|error| AppError::path(&target, error))?;
    let mut attachments = Vec::new();
    let creation = (|| -> AppResult<()> {
        attachments = validate_attachments(&target, &request.attachments)?;
        match family {
            ModDescriptorFamily::Legacy => {
                atomic_write(&target.join("thumbnail.png"), &thumbnail_bytes)?;
                atomic_write(
                    &inner_descriptor_path(&target),
                    legacy_common_descriptor(name, version, supported_version, &tags).as_bytes(),
                )?;
                atomic_write(
                    &outer,
                    legacy_outer_descriptor(name, version, supported_version, &tags, &target)
                        .as_bytes(),
                )?;
            }
            ModDescriptorFamily::Metadata => {
                let metadata_dir = target.join(".metadata");
                fs::create_dir_all(&metadata_dir)
                    .map_err(|error| AppError::path(&metadata_dir, error))?;
                atomic_write(&metadata_dir.join("thumbnail.png"), &thumbnail_bytes)?;
                let payload =
                    metadata_payload(name, version, supported_version, &tags, description);
                atomic_write(
                    &metadata_descriptor_path(&target),
                    pretty_json(&payload)?.as_bytes(),
                )?;
            }
            ModDescriptorFamily::Unsupported => unreachable!(),
        }
        let sidecar = StudioSidecar {
            version: 1,
            description: description.to_string(),
            visibility: visibility.to_string(),
            languages: languages.clone(),
            attachments: attachments.clone(),
            youtube_url: youtube_url.clone(),
            published: false,
            workshop_id: None,
        };
        atomic_write(&sidecar_path(&target), sidecar_bytes(&sidecar)?.as_slice())?;
        Ok(())
    })();
    if let Err(error) = creation {
        let _ = fs::remove_dir_all(&target);
        let _ = fs::remove_file(&outer);
        return Err(error);
    }
    Ok(ModDraft {
        game_id: game.id.clone(),
        folder_name: request.folder_name.clone(),
        name: name.to_string(),
        version: version.to_string(),
        supported_version: supported_version.to_string(),
        tags,
        description: description.to_string(),
        path: target,
        picture: Some("thumbnail.png".to_string()),
        workshop_id: None,
        visibility: visibility.to_string(),
        languages,
        attachments,
        youtube_url,
        published: false,
    })
}

/// List editable local drafts for a game.
pub fn list_drafts(game: &GameInstallation) -> AppResult<Vec<ModDraft>> {
    if !family_for_game(game).can_create() {
        return Ok(Vec::new());
    }
    let root = mod_root(game);
    let entries = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(AppError::path(&root, error)),
    };
    let mut drafts = Vec::new();
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if !path.is_dir() {
            continue;
        }
        let Some(folder_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let sidecar_exists = sidecar_path(&path).is_file();
        if !sidecar_exists && is_workshop_like(game, &path, folder_name) {
            continue;
        }
        if let Ok(draft) = load_draft(game, folder_name) {
            drafts.push(draft);
        }
    }
    drafts.sort_by(|left, right| {
        left.name
            .to_ascii_lowercase()
            .cmp(&right.name.to_ascii_lowercase())
            .then_with(|| left.folder_name.cmp(&right.folder_name))
    });
    Ok(drafts)
}

fn is_workshop_like(game: &GameInstallation, target: &Path, folder_name: &str) -> bool {
    if folder_name.to_ascii_lowercase().starts_with("ugc_") {
        return true;
    }
    match family_for_game(game) {
        ModDescriptorFamily::Legacy => {
            let outer = outer_descriptor_path(game, folder_name);
            let text = fs::read_to_string(outer)
                .or_else(|_| fs::read_to_string(inner_descriptor_path(target)));
            text.ok()
                .map(|text| {
                    parse_legacy_descriptor(&text)
                        .remote_file_id
                        .is_some_and(|id| !id.trim().is_empty())
                })
                .unwrap_or(false)
        }
        ModDescriptorFamily::Metadata => fs::read_to_string(metadata_descriptor_path(target))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| {
                value
                    .get("id")
                    .and_then(Value::as_str)
                    .map(|id| !id.trim().is_empty())
            })
            .unwrap_or(false),
        ModDescriptorFamily::Unsupported => false,
    }
}

/// Load one draft from the game's `mod/<folder_name>` directory.
pub fn load_draft(game: &GameInstallation, folder_name: &str) -> AppResult<ModDraft> {
    validate_safe_component(folder_name)?;
    let family = family_for_game(game);
    if !family.can_create() {
        return Err(AppError::unsupported(format!(
            "游戏 {} 当前不支持本地 Mod 描述符",
            game.id
        )));
    }
    let target = draft_path(game, folder_name);
    if !target.is_dir() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("Mod 目录不存在: {}", target.display()),
        ));
    }
    let sidecar = read_sidecar(&target)?;
    match family {
        ModDescriptorFamily::Legacy => {
            let inner = inner_descriptor_path(&target);
            let outer = outer_descriptor_path(game, folder_name);
            let text = fs::read_to_string(&inner)
                .or_else(|_| fs::read_to_string(&outer))
                .map_err(|error| AppError::path(&inner, error))?;
            let parsed = parse_legacy_descriptor(&text);
            let name = parsed.name.unwrap_or_else(|| folder_name.to_string());
            Ok(ModDraft {
                game_id: game.id.clone(),
                folder_name: folder_name.to_string(),
                name,
                version: parsed.version.unwrap_or_default(),
                supported_version: parsed.supported_version.unwrap_or_default(),
                tags: parsed.tags,
                description: sidecar.description,
                path: target.clone(),
                picture: parsed.picture,
                workshop_id: sidecar.workshop_id,
                visibility: normalize_visibility(&sidecar.visibility)
                    .unwrap_or("public")
                    .to_string(),
                languages: sidecar.languages,
                attachments: loaded_attachments(&target, &sidecar.attachments),
                youtube_url: sidecar.youtube_url,
                published: sidecar.published,
            })
        }
        ModDescriptorFamily::Metadata => {
            let metadata_path = metadata_descriptor_path(&target);
            let text = fs::read_to_string(&metadata_path)
                .map_err(|error| AppError::path(&metadata_path, error))?;
            let stripped = text.strip_prefix('\u{feff}').unwrap_or(&text);
            let value: Value = serde_json::from_str(stripped).map_err(|error| {
                AppError::new(
                    ErrorKind::InvalidData,
                    format!("{} 解析失败: {error}", metadata_path.display()),
                )
            })?;
            let object = value.as_object().ok_or_else(|| {
                AppError::new(
                    ErrorKind::InvalidData,
                    format!("{} 顶层必须是 JSON 对象", metadata_path.display()),
                )
            })?;
            let string_field = |key: &str| -> Option<String> {
                object
                    .get(key)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .map(str::to_string)
            };
            let tags = object
                .get("tags")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|tag| !tag.is_empty())
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let metadata_description = string_field("short_description").unwrap_or_default();
            let description = if metadata_description.is_empty() {
                sidecar.description
            } else {
                metadata_description
            };
            Ok(ModDraft {
                game_id: game.id.clone(),
                folder_name: folder_name.to_string(),
                name: string_field("name").unwrap_or_else(|| folder_name.to_string()),
                version: string_field("version").unwrap_or_default(),
                supported_version: string_field("supported_game_version").unwrap_or_default(),
                tags,
                description,
                path: target.clone(),
                picture: string_field("picture").or_else(|| string_field("thumbnail")),
                workshop_id: sidecar.workshop_id,
                visibility: normalize_visibility(&sidecar.visibility)
                    .unwrap_or("public")
                    .to_string(),
                languages: sidecar.languages,
                attachments: loaded_attachments(&target, &sidecar.attachments),
                youtube_url: sidecar.youtube_url,
                published: sidecar.published,
            })
        }
        ModDescriptorFamily::Unsupported => unreachable!(),
    }
}

/// Save edits to a draft, preserving legacy comments/unknown keys and V3/EU5
/// unknown JSON fields. Writes are atomic and rolled back if a later file fails.
pub fn save_draft(game: &GameInstallation, draft: &ModDraft) -> AppResult<ModDraft> {
    validate_safe_component(&draft.folder_name)?;
    let family = family_for_game(game);
    if !family.can_create() {
        return Err(AppError::unsupported(format!(
            "游戏 {} 当前不支持本地 Mod 描述符",
            game.id
        )));
    }
    let target = draft_path(game, &draft.folder_name);
    if !target.is_dir() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("Mod 目录不存在: {}", target.display()),
        ));
    }
    let name = draft.name.trim();
    if name.is_empty() {
        return Err(AppError::new(ErrorKind::InvalidData, "Mod 名称不能为空"));
    }
    let version = draft.version.trim();
    let supported_version = draft.supported_version.trim();
    let description = draft.description.trim();
    let tags = clean_tags(&draft.tags);
    let visibility = normalize_visibility(&draft.visibility).ok_or_else(|| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("无效可见性 '{}'", draft.visibility),
        )
    })?;
    let languages = clean_languages(&draft.languages);
    let attachments = validate_attachments(&target, &draft.attachments)?;
    let mut preview_count = 0usize;
    for attachment in &attachments {
        let Some(path) = resolve_attachment(&target, attachment) else {
            continue;
        };
        if !is_preview_image(&path) {
            continue;
        }
        let size = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        if size == 0 || size >= MAX_PREVIEW_BYTES {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!(
                    "预览图 {} 必须是 1 MB 以下的非空图片",
                    path.display()
                ),
            ));
        }
        preview_count += 1;
        if preview_count > MAX_EXTRA_PREVIEWS {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("附加预览最多 {MAX_EXTRA_PREVIEWS} 张"),
            ));
        }
    }
    let youtube_url = draft.youtube_url.trim().to_string();
    let sidecar = StudioSidecar {
        version: 1,
        description: description.to_string(),
        visibility: visibility.to_string(),
        languages: languages.clone(),
        attachments: attachments.clone(),
        youtube_url: youtube_url.clone(),
        published: draft.published,
        workshop_id: draft.workshop_id.clone(),
    };

    match family {
        ModDescriptorFamily::Legacy => {
            let outer = outer_descriptor_path(game, &draft.folder_name);
            let inner = inner_descriptor_path(&target);
            let original_inner = fs::read(&inner).ok();
            let original_outer = fs::read(&outer).ok();
            if original_inner.is_none() && original_outer.is_none() {
                return Err(AppError::new(
                    ErrorKind::NotFound,
                    format!("未找到 Mod 描述符: {}", inner.display()),
                ));
            }
            let new_inner = match original_inner.as_deref() {
                Some(bytes) => edit_legacy_descriptor(
                    &String::from_utf8_lossy(bytes),
                    name,
                    version,
                    supported_version,
                    &tags,
                ),
                None => legacy_common_descriptor(name, version, supported_version, &tags),
            };
            let new_outer = match original_outer.as_deref() {
                Some(bytes) => edit_legacy_descriptor(
                    &String::from_utf8_lossy(bytes),
                    name,
                    version,
                    supported_version,
                    &tags,
                ),
                None => legacy_outer_descriptor(name, version, supported_version, &tags, &target),
            };
            let rollback_inner = || restore_file(&inner, original_inner.as_deref());
            atomic_write(&inner, new_inner.as_bytes())?;
            if let Err(error) = atomic_write(&outer, new_outer.as_bytes()) {
                let _ = rollback_inner();
                return Err(error);
            }
            if let Err(error) =
                atomic_write(&sidecar_path(&target), sidecar_bytes(&sidecar)?.as_slice())
            {
                let _ = restore_file(&outer, original_outer.as_deref());
                let _ = rollback_inner();
                return Err(error);
            }
        }
        ModDescriptorFamily::Metadata => {
            let metadata_path = metadata_descriptor_path(&target);
            let original = fs::read(&metadata_path).ok().ok_or_else(|| {
                AppError::new(
                    ErrorKind::NotFound,
                    format!("未找到 metadata.json: {}", metadata_path.display()),
                )
            })?;
            let updated = edit_metadata_json(
                &String::from_utf8_lossy(&original),
                name,
                version,
                supported_version,
                &tags,
                description,
            )?;
            atomic_write(&metadata_path, updated.as_bytes())?;
            if let Err(error) =
                atomic_write(&sidecar_path(&target), sidecar_bytes(&sidecar)?.as_slice())
            {
                let _ = restore_file(&metadata_path, Some(&original));
                return Err(error);
            }
        }
        ModDescriptorFamily::Unsupported => unreachable!(),
    }
    load_draft(game, &draft.folder_name)
}

fn restore_file(path: &Path, original: Option<&[u8]>) -> AppResult<()> {
    match original {
        Some(bytes) => atomic_write(path, bytes),
        None => match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(AppError::path(path, error)),
        },
    }
}

fn sidecar_bytes(sidecar: &StudioSidecar) -> AppResult<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(sidecar).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("serialize studio sidecar: {error}"),
        )
    })?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn read_sidecar(target: &Path) -> AppResult<StudioSidecar> {
    let path = sidecar_path(target);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(StudioSidecar {
                version: 1,
                visibility: default_visibility(),
                ..StudioSidecar::default()
            });
        }
        Err(error) => return Err(AppError::path(&path, error)),
    };
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    if stripped.iter().all(|byte| byte.is_ascii_whitespace()) {
        return Ok(StudioSidecar {
            version: 1,
            visibility: default_visibility(),
            ..StudioSidecar::default()
        });
    }
    serde_json::from_slice(stripped).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("本地 Mod 编辑元数据损坏 {}: {error}", path.display()),
        )
    })
}

fn quote_descriptor_path(target: &Path) -> String {
    let path = absolute_path(target).to_string_lossy().replace('\\', "/");
    format!("\"{}\"", path.replace('"', "\\\""))
}

/// Replace the main cover without rewriting unrelated descriptor fields.
///
/// The source is copied to the descriptor family's canonical thumbnail name
/// first, then the descriptor's `picture` field is updated to that file and
/// read back. The path keeps its ASCII folder and is never moved.
pub fn replace_draft_cover(
    game: &GameInstallation,
    draft: &ModDraft,
    source: &Path,
) -> AppResult<ModDraft> {
    validate_safe_component(&draft.folder_name)?;
    let family = family_for_game(game);
    if !family.can_create() {
        return Err(AppError::unsupported(format!(
            "游戏 {} 当前不支持本地 Mod 描述符",
            game.id
        )));
    }
    let target = draft_path(game, &draft.folder_name);
    if !target.is_dir() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("Mod 目录不存在: {}", target.display()),
        ));
    }
    let source = absolute_path(source);
    validate_preview_image(&source)?;
    let thumbnail_bytes = fs::read(&source).map_err(|error| AppError::path(&source, error))?;
    match family {
        ModDescriptorFamily::Legacy => {
            let inner = inner_descriptor_path(&target);
            let outer = outer_descriptor_path(game, &draft.folder_name);
            let original_inner = fs::read(&inner).ok();
            let original_outer = fs::read(&outer).ok();
            let thumbnail = target.join("thumbnail.png");
            let original_thumbnail = fs::read(&thumbnail).ok();
            if original_inner.is_none() && original_outer.is_none() {
                return Err(AppError::new(
                    ErrorKind::NotFound,
                    format!("未找到 Mod 描述符: {}", inner.display()),
                ));
            }
            let new_inner = match original_inner.as_deref() {
                Some(bytes) => edit_legacy_descriptor_picture(
                    &String::from_utf8_lossy(bytes),
                    "thumbnail.png",
                ),
                None => {
                    let mut text = legacy_common_descriptor(
                        draft.name.trim(),
                        draft.version.trim(),
                        draft.supported_version.trim(),
                        &clean_tags(&draft.tags),
                    );
                    text.push_str("path=");
                    text.push_str(&quote_descriptor_path(&target));
                    text.push('\n');
                    text
                }
            };
            let new_outer = match original_outer.as_deref() {
                Some(bytes) => Some(edit_legacy_descriptor_picture(
                    &String::from_utf8_lossy(bytes),
                    "thumbnail.png",
                )),
                None => None,
            };
            atomic_write(&thumbnail, &thumbnail_bytes)?;
            if let Err(error) = atomic_write(&inner, new_inner.as_bytes()) {
                let _ = restore_file(&thumbnail, original_thumbnail.as_deref());
                return Err(error);
            }
            if let Some(new_outer) = new_outer {
                if let Err(error) = atomic_write(&outer, new_outer.as_bytes()) {
                    let _ = restore_file(&inner, original_inner.as_deref());
                    let _ = restore_file(&thumbnail, original_thumbnail.as_deref());
                    return Err(error);
                }
            }
            load_draft(game, &draft.folder_name)
        }
        ModDescriptorFamily::Metadata => {
            let metadata_path = metadata_descriptor_path(&target);
            let original = fs::read(&metadata_path)
                .map_err(|error| AppError::path(&metadata_path, error))?;
            let metadata_dir = target.join(".metadata");
            fs::create_dir_all(&metadata_dir)
                .map_err(|error| AppError::path(&metadata_dir, error))?;
            let thumbnail = metadata_dir.join("thumbnail.png");
            let original_thumbnail = fs::read(&thumbnail).ok();
            let updated = edit_metadata_json_picture(
                &String::from_utf8_lossy(&original),
                "thumbnail.png",
            )?;
            atomic_write(&thumbnail, &thumbnail_bytes)?;
            if let Err(error) = atomic_write(&metadata_path, updated.as_bytes()) {
                let _ = restore_file(&thumbnail, original_thumbnail.as_deref());
                return Err(error);
            }
            load_draft(game, &draft.folder_name)
        }
        ModDescriptorFamily::Unsupported => unreachable!(),
    }
}

/// Build the exact publish payload and validation warnings for review.
pub fn preview_publish(draft: &ModDraft) -> AppResult<PublishPreview> {
    let title = draft.name.trim().to_string();
    let description = draft.description.trim().to_string();
    let tags = clean_tags(&draft.tags);
    let visibility = normalize_visibility(&draft.visibility).unwrap_or("");
    let visibility_num = visibility_number(&draft.visibility);
    let app_id = steam::known_app_id(&draft.game_id);
    let target = absolute_path(&draft.path);
    let mut warnings = Vec::new();
    let mut blocking = false;

    if title.is_empty() {
        warnings.push("标题不能为空".to_string());
        blocking = true;
    }
    if title.len() > 128 {
        warnings.push(format!(
            "标题为 {} 个 UTF-8 字节，超过 Steam 上限 128（一个汉字按 3 字节计）",
            title.len()
        ));
        blocking = true;
    }
    if description.len() > 8_000 {
        warnings.push(format!(
            "描述为 {} 个 UTF-8 字节，超过 Steam 上限 8000",
            description.len()
        ));
        blocking = true;
    }
    if description.is_empty() {
        warnings.push("描述为空；Steam 工坊条目通常需要填写描述".to_string());
    }
    if app_id.is_none() {
        warnings.push(format!("未知游戏 {} 的 Steam appId", draft.game_id));
        blocking = true;
    }
    if visibility.is_empty() || visibility_num.is_none() {
        warnings.push(format!("无效可见性 '{}'", draft.visibility));
        blocking = true;
    }
    if !target.is_dir() {
        warnings.push(format!("Mod 内容目录不存在: {}", target.display()));
        blocking = true;
    }
    let preview_path = draft
        .picture
        .as_deref()
        .and_then(|picture| resolve_picture(&target, picture));
    if draft
        .picture
        .as_deref()
        .is_none_or(|value| value.trim().is_empty())
    {
        warnings.push("未设置主封面 previewPath".to_string());
        blocking = true;
    } else if preview_path.is_none() {
        warnings.push(format!(
            "主封面文件不存在: {}",
            draft.picture.as_deref().unwrap_or("")
        ));
        blocking = true;
    }
    let mut attachment_paths = Vec::new();
    let mut preview_paths = Vec::new();
    for attachment in &draft.attachments {
        let Some(path) = resolve_attachment(&target, attachment) else {
            warnings.push(format!("附件不存在或不在草稿目录内: {}", attachment.display()));
            blocking = true;
            continue;
        };
        attachment_paths.push(path.clone());
        if !is_preview_image(&path) {
            continue;
        }
        let bytes = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        if bytes == 0 || bytes >= MAX_PREVIEW_BYTES {
            warnings.push(format!(
                "预览图必须是 1 MB 以下的非空图片: {}",
                path.display()
            ));
            blocking = true;
            continue;
        }
        if preview_paths.len() >= MAX_EXTRA_PREVIEWS {
            warnings.push(format!(
                "附加预览超过 {MAX_EXTRA_PREVIEWS} 个，请移除多余图片: {}",
                path.display()
            ));
            blocking = true;
            continue;
        }
        preview_paths.push(path.to_string_lossy().to_string());
    }
    let mut localized_payload = Vec::new();
    let languages = clean_languages(&draft.languages);
    if languages.len() > 12 {
        warnings.push(format!(
            "多语言条目 {} 个，超过上限 12；载荷仅包含前 12 个",
            languages.len()
        ));
    }
    for language in languages.iter().take(12) {
        if language.language.eq_ignore_ascii_case("english") {
            continue;
        }
        if language.title.is_empty() {
            warnings.push(format!(
                "语言 {} 缺少标题，未写入本地化载荷",
                language.language
            ));
            continue;
        }
        if language.title.len() > 128 {
            warnings.push(format!(
                "语言 {} 标题超过 128 UTF-8 字节",
                language.language
            ));
            blocking = true;
        }
        if language.description.len() > 8_000 {
            warnings.push(format!(
                "语言 {} 描述超过 8000 UTF-8 字节",
                language.language
            ));
            blocking = true;
        }
        localized_payload.push(serde_json::json!({
            "language": language.language,
            "title": language.title,
            "description": language.description,
        }));
    }
    let mut preview_video_ids = Vec::new();
    if !draft.youtube_url.trim().is_empty() {
        match youtube_video_id(&draft.youtube_url) {
            Some(id) => preview_video_ids.push(id),
            None => warnings.push(format!(
                "无法从 YouTube 链接解析视频 ID: {}",
                draft.youtube_url
            )),
        }
    }
    let asset_count = if target.is_dir() {
        count_files_recursive(&target, 0)
    } else {
        0
    };
    if let Some(path) = preview_path.as_ref() {
        let bytes = fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
        if bytes == 0 || bytes >= MAX_PREVIEW_BYTES {
            warnings.push("主封面必须是 1 MB 以下的非空图片".to_string());
            blocking = true;
        }
    }
    let preview_path_string = preview_path
        .as_ref()
        .map(|path| path.to_string_lossy().to_string());
    let content_path = target.to_string_lossy().to_string();
    let attachment_strings: Vec<String> = attachment_paths
        .iter()
        .map(|path| path.to_string_lossy().to_string())
        .collect();
    let payload = serde_json::json!({
        "appId": app_id,
        "publishedFileId": draft.workshop_id.clone(),
        "contentPath": content_path,
        "previewPath": preview_path_string,
        "title": title.clone(),
        "description": description.clone(),
        "visibility": visibility_num,
        "tags": tags.clone(),
        "previewPaths": preview_paths,
        "previewVideoIds": preview_video_ids,
        "localizations": localized_payload,
        "attachmentPaths": attachment_strings,
        "assetCount": asset_count,
    });
    let payload_json = serde_json::to_string_pretty(&payload).map_err(|error| {
        AppError::new(
            ErrorKind::InvalidData,
            format!("serialize publish preview: {error}"),
        )
    })?;
    Ok(PublishPreview {
        title,
        description,
        visibility: visibility.to_string(),
        tags,
        attachment_count: attachment_paths.len(),
        asset_count,
        payload_json,
        warnings,
        can_publish: !blocking,
    })
}

fn resolve_picture(target: &Path, picture: &str) -> Option<PathBuf> {
    let picture = picture.trim();
    if picture.is_empty() {
        return None;
    }
    let root = absolute_path(target).canonicalize().ok()?;
    let raw = Path::new(picture);
    let within_target = |candidate: &Path| -> Option<PathBuf> {
        let resolved = candidate.canonicalize().ok()?;
        (resolved.is_file() && resolved.starts_with(&root)).then_some(resolved)
    };
    if raw.is_absolute() {
        return within_target(raw);
    }
    let basename = raw.file_name();
    let candidates = [
        target.join(raw),
        target.join(".metadata").join(raw),
        basename
            .map(|name| target.join(name))
            .unwrap_or_else(|| target.join(raw)),
        basename
            .map(|name| target.join(".metadata").join(name))
            .unwrap_or_else(|| target.join(raw)),
    ];
    candidates
        .into_iter()
        .find_map(|candidate| within_target(&candidate))
}

fn youtube_video_id(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.len() == 11
        && trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
    {
        return Some(trimmed.to_string());
    }
    for prefix in [
        "youtu.be/",
        "youtube.com/watch?v=",
        "youtube.com/embed/",
        "youtube.com/shorts/",
        "youtube.com/live/",
    ] {
        if let Some(index) = trimmed.find(prefix) {
            let rest = &trimmed[index + prefix.len()..];
            let id: String = rest
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
                .take(11)
                .collect();
            if id.len() == 11 {
                return Some(id);
            }
        }
    }
    None
}

fn count_files_recursive(root: &Path, depth: usize) -> usize {
    if depth > 12 {
        return 0;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            count += count_files_recursive(&entry.path(), depth + 1);
        } else if file_type.is_file() {
            count += 1;
        }
    }
    count
}

/// Build a local `.zip` archive (stored entries) containing the draft folder
/// and any external attachments under `_attachments/`. No network is involved.
pub fn package_draft(draft: &ModDraft, output_zip: &Path) -> AppResult<PathBuf> {
    validate_safe_component(&draft.folder_name)?;
    let target = absolute_path(&draft.path);
    if !target.is_dir() {
        return Err(AppError::new(
            ErrorKind::Path,
            format!("Mod 内容目录不存在: {}", target.display()),
        ));
    }
    let output = absolute_path(output_zip);
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    collect_package_files(&target, &target, &output, 0, &mut entries)?;
    for (name, _) in &mut entries {
        *name = format!("{}/{}", draft.folder_name, name);
    }
    if let Some(mod_root) = target.parent() {
        let outer = mod_root.join(format!("{}.mod", draft.folder_name));
        if outer.is_file() && absolute_path(&outer) != output {
            let bytes = fs::read(&outer).map_err(|error| AppError::path(&outer, error))?;
            entries.push((format!("{}.mod", draft.folder_name), bytes));
        }
    }
    let mut used_names: HashSet<String> = entries.iter().map(|(name, _)| name.clone()).collect();
    let mut attachment_index = 1usize;
    for attachment in &draft.attachments {
        let Some(path_abs) = resolve_attachment(&target, attachment) else {
            return Err(AppError::new(
                ErrorKind::Path,
                format!("附件不存在或不在草稿目录内: {}", attachment.display()),
            ));
        };
        let file_name = path_abs
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("attachment");
        let mut zip_name = format!("_attachments/{file_name}");
        while used_names.contains(&zip_name) {
            zip_name = format!("_attachments/{attachment_index}_{file_name}");
            attachment_index += 1;
        }
        used_names.insert(zip_name.clone());
        let bytes = fs::read(&path_abs).map_err(|error| AppError::path(&path_abs, error))?;
        entries.push((zip_name, bytes));
    }
    entries.sort_by(|(left, _), (right, _)| left.cmp(right));
    if entries.is_empty() {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "Mod 目录为空，无法打包",
        ));
    }
    let bytes = zip::build_store_zip(&entries)?;
    atomic_write(&output, &bytes)?;
    Ok(output)
}

fn collect_package_files(
    root: &Path,
    current: &Path,
    output: &Path,
    depth: usize,
    entries: &mut Vec<(String, Vec<u8>)>,
) -> AppResult<()> {
    if depth > 12 {
        return Ok(());
    }
    let mut children: Vec<PathBuf> = fs::read_dir(current)
        .map_err(|error| AppError::path(current, error))?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    children.sort();
    for path in children {
        if depth == 0
            && path
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("_attachments"))
        {
            continue;
        }
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        if metadata.is_dir() {
            collect_package_files(root, &path, output, depth + 1, entries)?;
        } else if metadata.is_file() {
            if absolute_path(&path) == output
                || path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(".pdxnext-package-"))
            {
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .components()
                .map(|component| component.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            let bytes = fs::read(&path).map_err(|error| AppError::path(&path, error))?;
            entries.push((relative, bytes));
        }
    }
    Ok(())
}

/// Bind a draft to an existing numeric Workshop id and mark it published in the
/// local sidecar. This does not contact Steam and does not rewrite descriptors.
pub fn bind_workshop_id(
    game: &GameInstallation,
    folder_name: &str,
    workshop_id: &str,
) -> AppResult<ModDraft> {
    let workshop_id = workshop_id.trim();
    if workshop_id.is_empty()
        || !workshop_id.chars().all(|ch| ch.is_ascii_digit())
        || workshop_id
            .parse::<u64>()
            .ok()
            .filter(|id| *id > 0)
            .is_none()
    {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!("无效 Workshop id '{workshop_id}'，必须是正整数"),
        ));
    }
    let mut draft = load_draft(game, folder_name)?;
    draft.workshop_id = Some(workshop_id.to_string());
    draft.published = true;
    let sidecar = StudioSidecar::from_draft(&draft);
    atomic_write(
        &sidecar_path(&draft.path),
        sidecar_bytes(&sidecar)?.as_slice(),
    )?;
    Ok(draft)
}

/// Publishing to Steam requires a signed-in account and an explicit user
/// confirmation, so it is not performed by this unattended entry point.
///
/// The Mod Studio page calls [`publish::publish_draft_to_steam`] after the
/// user confirms the upload; the payload is validated here first so an
/// unattended caller never reaches Steam.
pub fn publish_draft(_draft: &ModDraft) -> AppResult<()> {
    Err(AppError::unsupported(
        "Steam 发布需要在 Mod 创建页确认后执行。请使用 preview_publish 检查载荷、package_draft 本地打包；本入口未向 Steam 提交任何内容。",
    ))
}
