//! Cities: Skylines (255710) native mod-state adapter.
//!
//! The game reads boolean `<folder><Mono legacy hash>.enabled` keys from
//! `userGameState.cgs`. It does not read the other games' JSON load files.
//! Skyve's `ModConfig.xml` ordering and `AssetConfig.xml` asset exclusions
//! require its in-game companion and are deliberately not written here.

use crate::contracts::{
    AppError, AppResult, ErrorKind, GameInstallation, LoadFilePreview, ModEntry, ModSource,
    PlaySet,
};
use crate::games::loadfile::LoadFileWriteReport;
use crate::games::{self, fs_util};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const GAME_ID: &str = "cities_skylines";
pub const BACKUP_ROOT_NAME: &str = "cities1-backups";
const REQUIRED_DLLS: &[&str] = &["citiesharmony.dll", "patchloadermod.dll", "skyvemod.dll"];
static WRITE_LOCK: Mutex<()> = Mutex::new(());
static BACKUP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub fn is_cities1(game: &GameInstallation) -> bool {
    is_supported_id(&game.id)
}

pub fn is_supported_id(game_id: &str) -> bool {
    game_id.trim().eq_ignore_ascii_case(GAME_ID)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageKind {
    CodeMod,
    AssetOnly,
    Mixed,
    RequiredDependency,
    Empty,
}

impl PackageKind {
    pub fn has_plugin(self) -> bool {
        matches!(
            self,
            Self::CodeMod | Self::Mixed | Self::RequiredDependency
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CodeMod => "代码 Mod",
            Self::AssetOnly => "资产",
            Self::Mixed => "代码与资产",
            Self::RequiredDependency => "必需前置插件",
            Self::Empty => "未识别内容",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageOrigin {
    LocalMods,
    LocalAssets,
    Workshop,
    Extra,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetFile {
    pub relative_path: String,
    pub full_path: String,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub folder: PathBuf,
    pub game_path: String,
    pub plugin_key: Option<String>,
    pub kind: PackageKind,
    pub origin: PackageOrigin,
    pub source: ModSource,
    pub workshop_id: Option<String>,
    pub dlls: Vec<String>,
    pub assets: Vec<AssetFile>,
    pub enabled: Option<bool>,
    pub locked: bool,
    pub conflict: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    pub packages: Vec<Package>,
    pub state_path: PathBuf,
    pub state_exists: bool,
    pub state_error: Option<String>,
    pub state_revision: String,
}

impl Inventory {
    pub fn package(&self, id: &str) -> Option<&Package> {
        self.packages
            .iter()
            .find(|package| package.id.eq_ignore_ascii_case(id))
    }

    pub fn has_assets_dll(&self) -> bool {
        self.packages.iter().any(|package| {
            package.origin == PackageOrigin::LocalAssets && package.plugin_key.is_some()
        })
    }
}

pub fn state_path(game: &GameInstallation) -> PathBuf {
    fs_util::clean_path(&game.user_data_dir.join("userGameState.cgs"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CgsValue {
    Int([u8; 4]),
    Bool(u8),
    Float([u8; 4]),
    String(Vec<u8>),
    Input([u8; 4]),
    Long([u8; 8]),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CgsEntry {
    pub key: Vec<u8>,
    pub value: CgsValue,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CgsDocument {
    pub version: u16,
    pub ints: Vec<CgsEntry>,
    pub bools: Vec<CgsEntry>,
    pub floats: Vec<CgsEntry>,
    pub strings: Vec<CgsEntry>,
    pub inputs: Vec<CgsEntry>,
    pub longs: Vec<CgsEntry>,
}

fn bad_state(message: impl Into<String>) -> AppError {
    AppError::new(ErrorKind::InvalidData, message)
}

fn take<'a>(bytes: &'a [u8], cursor: &mut usize, count: usize) -> AppResult<&'a [u8]> {
    let end = cursor
        .checked_add(count)
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| bad_state("userGameState.cgs 已截断或长度溢出"))?;
    let found = &bytes[*cursor..end];
    *cursor = end;
    Ok(found)
}

fn read_u16(bytes: &[u8], cursor: &mut usize) -> AppResult<u16> {
    let raw = take(bytes, cursor, 2)?;
    Ok(u16::from_le_bytes([raw[0], raw[1]]))
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> AppResult<[u8; 4]> {
    let raw = take(bytes, cursor, 4)?;
    Ok([raw[0], raw[1], raw[2], raw[3]])
}

fn read_u64(bytes: &[u8], cursor: &mut usize) -> AppResult<[u8; 8]> {
    let raw = take(bytes, cursor, 8)?;
    Ok([
        raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
    ])
}

fn read_string(bytes: &[u8], cursor: &mut usize) -> AppResult<Vec<u8>> {
    let start = *cursor;
    let mut length = 0usize;
    let mut shift = 0u32;
    loop {
        if shift >= 35 {
            return Err(bad_state("CGSF 字符串长度编码过长"));
        }
        let byte = take(bytes, cursor, 1)?[0];
        length |= usize::from(byte & 0x7f) << shift;
        shift += 7;
        if byte < 0x80 {
            break;
        }
    }
    if length > 16 * 1024 * 1024 {
        return Err(bad_state("CGSF 字符串超过安全上限"));
    }
    let mut encoded = Vec::with_capacity(4);
    let mut count = length as u32;
    loop {
        let low = (count & 0x7f) as u8;
        count >>= 7;
        if count == 0 {
            encoded.push(low);
            break;
        }
        encoded.push(low | 0x80);
    }
    if encoded != bytes[start..*cursor] {
        return Err(bad_state("CGSF 字符串长度使用非规范编码，拒绝改写未知格式"));
    }
    Ok(take(bytes, cursor, length)?.to_vec())
}

fn read_section(
    bytes: &[u8],
    cursor: &mut usize,
    value_kind: u8,
) -> AppResult<Vec<CgsEntry>> {
    let raw_count = read_u32(bytes, cursor)?;
    let count = i32::from_le_bytes(raw_count);
    if count < 0 {
        return Err(bad_state("CGSF 节条目数为负数"));
    }
    let remaining = bytes.len().saturating_sub(*cursor);
    if count as usize > remaining.saturating_add(1) {
        return Err(bad_state("CGSF 节条目数超过文件可容纳范围"));
    }
    let mut entries = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let key = read_string(bytes, cursor)?;
        std::str::from_utf8(&key)
            .map_err(|_| bad_state("CGSF 键不是有效 UTF-8，拒绝改写"))?;
        let value = match value_kind {
            0 => CgsValue::Bool(take(bytes, cursor, 1)?[0]),
            1 => CgsValue::Int(read_u32(bytes, cursor)?),
            2 => CgsValue::Float(read_u32(bytes, cursor)?),
            3 => {
                let text = read_string(bytes, cursor)?;
                std::str::from_utf8(&text)
                    .map_err(|_| bad_state("CGSF 字符串不是有效 UTF-8，拒绝改写"))?;
                CgsValue::String(text)
            }
            4 => CgsValue::Input(read_u32(bytes, cursor)?),
            5 => CgsValue::Long(read_u64(bytes, cursor)?),
            _ => unreachable!(),
        };
        if let CgsValue::Bool(flag) = &value {
            if *flag > 1 {
                return Err(bad_state("CGSF 布尔值不是 0 或 1，拒绝改写未知格式"));
            }
        }
        entries.push(CgsEntry { key, value });
    }
    Ok(entries)
}

pub fn parse_cgs(bytes: &[u8]) -> AppResult<CgsDocument> {
    let mut cursor = 0usize;
    if take(bytes, &mut cursor, 4).map_err(|_| bad_state("userGameState.cgs 过短"))? != b"CGSF" {
        return Err(bad_state("userGameState.cgs 不是 CGSF 格式"));
    }
    let version = read_u16(bytes, &mut cursor)?;
    if !(2..=4).contains(&version) {
        return Err(bad_state(format!(
            "不支持 userGameState.cgs 版本 {version}；已知格式为 2、3、4，拒绝改写"
        )));
    }
    let ints = read_section(bytes, &mut cursor, 1)?;
    let bools = read_section(bytes, &mut cursor, 0)?;
    let floats = read_section(bytes, &mut cursor, 2)?;
    let strings = read_section(bytes, &mut cursor, 3)?;
    let inputs = read_section(bytes, &mut cursor, 4)?;
    let longs = if version >= 4 {
        read_section(bytes, &mut cursor, 5)?
    } else {
        Vec::new()
    };
    if cursor != bytes.len() {
        return Err(bad_state(format!(
            "userGameState.cgs 末尾有 {} 个未识别字节，拒绝改写",
            bytes.len() - cursor
        )));
    }
    Ok(CgsDocument {
        version,
        ints,
        bools,
        floats,
        strings,
        inputs,
        longs,
    })
}

fn append_string(out: &mut Vec<u8>, text: &[u8]) -> AppResult<()> {
    if text.len() > 16 * 1024 * 1024 {
        return Err(bad_state("CGSF 字符串超过安全上限"));
    }
    let mut count = text.len() as u32;
    loop {
        let low = (count & 0x7f) as u8;
        count >>= 7;
        if count == 0 {
            out.push(low);
            break;
        }
        out.push(low | 0x80);
    }
    out.extend_from_slice(text);
    Ok(())
}

fn append_section(out: &mut Vec<u8>, entries: &[CgsEntry]) -> AppResult<()> {
    let count = i32::try_from(entries.len()).map_err(|_| bad_state("CGSF 节过大"))?;
    out.extend_from_slice(&count.to_le_bytes());
    for entry in entries {
        append_string(out, &entry.key)?;
        match &entry.value {
            CgsValue::Int(raw) | CgsValue::Float(raw) | CgsValue::Input(raw) => {
                out.extend_from_slice(raw)
            }
            CgsValue::Bool(raw) => out.push(*raw),
            CgsValue::String(raw) => append_string(out, raw)?,
            CgsValue::Long(raw) => out.extend_from_slice(raw),
        }
    }
    Ok(())
}

pub fn serialize_cgs(document: &CgsDocument) -> AppResult<Vec<u8>> {
    let mut out = Vec::new();
    out.extend_from_slice(b"CGSF");
    out.extend_from_slice(&document.version.to_le_bytes());
    append_section(&mut out, &document.ints)?;
    append_section(&mut out, &document.bools)?;
    append_section(&mut out, &document.floats)?;
    append_section(&mut out, &document.strings)?;
    append_section(&mut out, &document.inputs)?;
    if document.version >= 4 {
        append_section(&mut out, &document.longs)?;
    }
    Ok(out)
}

pub fn set_enabled(document: &mut CgsDocument, key: &str, enabled: bool) -> AppResult<bool> {
    let key_bytes = key.as_bytes();
    let matches: Vec<usize> = document
        .bools
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| (entry.key == key_bytes).then_some(index))
        .collect();
    if matches.len() > 1 {
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!("userGameState.cgs 中插件键 {key} 重复，启用状态有歧义，拒绝写入"),
        ));
    }
    if let Some(index) = matches.first().copied() {
        let wanted = u8::from(enabled);
        if document.bools[index].value == CgsValue::Bool(wanted) {
            return Ok(false);
        }
        document.bools[index].value = CgsValue::Bool(wanted);
        return Ok(true);
    }
    if enabled {
        document.bools.push(CgsEntry {
            key: key_bytes.to_vec(),
            value: CgsValue::Bool(1),
        });
        return Ok(true);
    }
    Ok(false)
}

pub fn validate_enabling(document: &CgsDocument, expected: &[(String, bool)]) -> AppResult<()> {
    let existing_duplicates = document.bools.iter().enumerate().any(|(index, entry)| {
        document.bools[index + 1..].iter().any(|other| other.key == entry.key)
    });
    if existing_duplicates {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "userGameState.cgs 已存在重复布尔键，无法无歧义更新；未改写",
        ));
    }
    let mut seen = HashSet::new();
    for (key, _) in expected {
        if !seen.insert(key.as_str()) {
            return Err(AppError::new(
                ErrorKind::Conflict,
                format!("同一插件键被映射了多次: {key}"),
            ));
        }
    }
    Ok(())
}

pub fn owned_backup_roots(app_data_root: &Path) -> Vec<PathBuf> {
    match fs::read_dir(backup_root(app_data_root)) {
        Ok(entries) => entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir() && manifest_path(path).is_file())
            .collect(),
        Err(_) => Vec::new(),
    }
}

pub fn legacy_hash(text: &str) -> i32 {
    text.encode_utf16().fold(0i32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

pub fn plugin_key(game_path: &str) -> AppResult<String> {
    if game_path.is_empty()
        || game_path.ends_with(['\\', '/'])
        || game_path.contains('\0')
        || game_path.contains('\u{fffd}')
    {
        return Err(bad_state(format!("一代 Mod 游戏路径无效: {game_path}")));
    }
    let folder = game_path
        .rsplit(['\\', '/'])
        .next()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| bad_state(format!("一代 Mod 路径缺少目录名: {game_path}")))?;
    Ok(format!("{folder}{}.enabled", legacy_hash(game_path)))
}

fn game_path(path: &Path) -> AppResult<String> {
    if path
        .to_string_lossy()
        .chars()
        .any(|ch| ch == '\u{fffd}' || ch == '\0')
    {
        return Err(AppError::new(
            ErrorKind::Path,
            format!("路径含有无法表示的字符: {}", path.display()),
        ));
    }
    let clean = fs_util::clean_path(path);
    let mut text = clean.to_string_lossy().replace('/', "\\");
    while text.len() > 3 && text.ends_with('\\') && !text.as_bytes().get(2).is_some_and(|byte| *byte == b':') {
        text.pop();
    }
    if text.is_empty() {
        return Err(AppError::new(ErrorKind::Path, "游戏路径为空"));
    }
    Ok(text)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut text = String::with_capacity(64);
    for byte in digest {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

fn fs_revision(bytes: Option<&[u8]>) -> String {
    fs_util::revision_of_bytes(bytes)
}

fn read_optional(path: &Path) -> AppResult<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(AppError::path(path, error)),
    }
}

fn collect_files(root: &Path, base: &Path, files: &mut Vec<PathBuf>) -> AppResult<()> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<_> = fs::read_dir(&dir)
            .map_err(|error| AppError::path(&dir, error))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| AppError::path(&dir, error))?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let kind = entry
                .file_type()
                .map_err(|error| AppError::path(&path, error))?;
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file() {
                let relative = path
                    .strip_prefix(base)
                    .map_err(|_| AppError::new(ErrorKind::Path, "包内相对路径越界"))?;
                files.push(relative.to_path_buf());
            }
        }
    }
    files.sort_by_key(|path| path.to_string_lossy().to_ascii_lowercase());
    Ok(())
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn ascii_digits(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|ch| ch.is_ascii_digit())
}

fn workshop_id_from_root(root: &Path, folder: &str) -> Option<String> {
    if !ascii_digits(folder) {
        return None;
    }
    let components: Vec<String> = root
        .components()
        .map(|part| part.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    components
        .windows(3)
        .any(|window| window[0] == "workshop" && window[1] == "content" && window[2] == "255710")
        .then(|| folder.to_string())
}

fn thumbnail(folder: &Path) -> Option<PathBuf> {
    ["thumbnail.png", "thumbnail.jpg", "thumbnail.jpeg", "thumbnail.webp"]
        .into_iter()
        .map(|name| folder.join(name))
        .find(|path| path.is_file())
}

#[derive(Clone)]
struct RawPackage {
    folder: PathBuf,
    origin: PackageOrigin,
    source: ModSource,
    workshop_id: Option<String>,
    id: String,
}

pub fn package_from_folder(folder: &Path, origin: PackageOrigin, source: ModSource, workshop_id: Option<String>, id: String) -> AppResult<Package> {
    let raw = RawPackage { folder: folder.to_path_buf(), origin, source, workshop_id, id };
    if !raw.folder.is_dir() {
        if !raw.folder.is_file()
            || !raw
                .folder
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("crp"))
        {
            return Err(AppError::new(
                ErrorKind::Path,
                format!("资产文件不存在或类型不受支持: {}", raw.folder.display()),
            ));
        }
        let full_path = game_path(&raw.folder)?;
        let relative_path = folder_name(&raw.folder);
        let size_bytes = fs::metadata(&raw.folder)
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        return Ok(Package {
            id: raw.id.clone(),
            name: Path::new(&relative_path)
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| relative_path.clone()),
            folder: raw.folder.clone(),
            game_path: full_path.clone(),
            plugin_key: None,
            kind: PackageKind::AssetOnly,
            origin: raw.origin,
            source: raw.source,
            workshop_id: raw.workshop_id.clone(),
            dlls: Vec::new(),
            assets: vec![AssetFile {
                relative_path,
                full_path,
                size_bytes,
            }],
            enabled: None,
            locked: false,
            conflict: None,
            warnings: vec![
                "散装 .crp 资产仅识别与分类；一代 AssetConfig.xml 依赖 Skyve 伴随 Mod，本适配器不写入"
                    .to_string(),
            ],
        });
    }
    let mut relative_files = Vec::new();
    collect_files(&raw.folder, &raw.folder, &mut relative_files)?;
    let mut dlls = Vec::new();
    let mut assets = Vec::new();
    for relative in relative_files {
        let name = folder_name(&relative).to_ascii_lowercase();
        let text = relative.to_string_lossy().replace('\\', "/");
        if name.ends_with(".dll") {
            dlls.push(text);
        } else if name.ends_with(".crp") {
            let full = raw.folder.join(&relative);
            let size = fs::metadata(&full).map(|meta| meta.len()).unwrap_or(0);
            let full_path = game_path(&full)?;
            assets.push(AssetFile {
                relative_path: text,
                full_path,
                size_bytes: size,
            });
        }
    }
    dlls.sort();
    assets.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    let required = dlls.iter().any(|dll| {
        REQUIRED_DLLS.contains(&folder_name(Path::new(dll)).to_ascii_lowercase().as_str())
    });
    let kind = if required {
        PackageKind::RequiredDependency
    } else if !dlls.is_empty() && !assets.is_empty() {
        PackageKind::Mixed
    } else if !dlls.is_empty() {
        PackageKind::CodeMod
    } else if !assets.is_empty() {
        PackageKind::AssetOnly
    } else {
        PackageKind::Empty
    };
    let path_text = game_path(&raw.folder)?;
    let folder = folder_name(&raw.folder);
    let name = package_title(&raw.folder, &folder, &dlls, &assets);
    let mut warnings = Vec::new();
    if kind == PackageKind::AssetOnly {
        warnings.push(
            "一代资产仅识别与分类；启停或排除需要 Skyve 伴随 Mod 的 AssetConfig.xml，本适配器不写入"
                .to_string(),
        );
    } else if kind == PackageKind::Mixed {
        warnings.push("包内资产仅识别；可切换的是该包的代码插件启用键".to_string());
    } else if kind == PackageKind::Empty {
        warnings.push("目录内未发现 .dll 插件或 .crp 资产，不参与启停".to_string());
    }
    if required {
        warnings.push("必需前置插件不可禁用；应用时保持启用".to_string());
    }
    let plugin_key = if kind.has_plugin() {
        Some(plugin_key(&path_text)?)
    } else {
        None
    };
    Ok(Package {
        id: raw.id.clone(),
        name,
        folder: raw.folder.clone(),
        game_path: path_text,
        plugin_key,
        kind,
        origin: raw.origin,
        source: raw.source,
        workshop_id: raw.workshop_id.clone(),
        dlls,
        assets,
        enabled: None,
        locked: required,
        conflict: None,
        warnings,
    })
}


/// Human title from the same local metadata the Workshop/launcher sees.
/// Falls back to the folder or first non-dependency DLL only when no title
/// exists, so 0Harmony/Painter.dll/common-dependency names never become the
/// package identity of a real Workshop mod.
fn package_title(folder_path: &Path, folder_name: &str, dlls: &[String], assets: &[AssetFile]) -> String {
    let metadata_path = folder_path.join(".metadata").join("metadata.json");
    if let Ok(raw) = fs::read_to_string(&metadata_path) {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(title) = value
                .get("title")
                .and_then(|value| value.as_str())
                .map(str::trim)
                .filter(|text| !text.is_empty())
            {
                return title.to_string();
            }
        }
    }
    let descriptor = folder_path.join("descriptor.mod");
    if let Ok(raw) = fs::read_to_string(&descriptor) {
        for line in raw.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("name") {
                if let Some((_, value)) = rest.split_once('=') {
                    let title = value.trim().trim_matches('"').trim();
                    if !title.is_empty() {
                        return title.to_string();
                    }
                }
            }
        }
    }
    dlls.iter()
        .filter(|dll| {
            let lower = Path::new(dll).file_name().map(|name| name.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            !REQUIRED_DLLS.contains(&lower.as_str()) && lower != "0harmony.dll"
        })
        .filter_map(|dll| Path::new(dll).file_stem())
        .map(|stem| stem.to_string_lossy().into_owned())
        .find(|stem| !stem.is_empty())
        .or_else(|| {
            assets
                .first()
                .and_then(|asset| Path::new(&asset.relative_path).file_stem())
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| folder_name.to_string())
}fn add_raw_folder(
    raw_packages: &mut Vec<RawPackage>,
    folder: &Path,
    origin: PackageOrigin,
    source: ModSource,
    workshop_id: Option<String>,
    id: String,
) {
    raw_packages.push(RawPackage {
        folder: fs_util::clean_path(folder),
        origin,
        source,
        workshop_id,
        id,
    });
}

pub fn add_asset_root(
    root: &Path,
    raw_packages: &mut Vec<RawPackage>,
) -> AppResult<()> {
    if !root.is_dir() {
        return Ok(());
    }
    let mut entries: Vec<_> = fs::read_dir(root)
        .map_err(|error| AppError::path(root, error))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| AppError::path(root, error))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let kind = entry
            .file_type()
            .map_err(|error| AppError::path(&path, error))?;
        let name = folder_name(&path);
        if kind.is_dir() {
            add_raw_folder(
                raw_packages,
                &path,
                PackageOrigin::LocalAssets,
                ModSource::Local,
                None,
                format!("cities1:asset:local:{name}"),
            );
        } else if kind.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("crp"))
        {
            raw_packages.push(RawPackage {
                folder: path.clone(),
                origin: PackageOrigin::LocalAssets,
                source: ModSource::Local,
                workshop_id: None,
                id: format!("cities1:asset:local:file:{name}"),
            });
        }
    }
    Ok(())
}

pub fn add_package_or_children(
    root: &Path,
    origin: PackageOrigin,
    raw_packages: &mut Vec<RawPackage>,
) -> AppResult<()> {
    if !root.is_dir() {
        return Ok(());
    }
    let is_loose_asset = root
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("crp"));
    if is_loose_asset {
        return add_asset_root(root.parent().unwrap_or(root), raw_packages);
    }
    let mut entries: Vec<_> = fs::read_dir(root)
        .map_err(|error| AppError::path(root, error))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| AppError::path(root, error))?;
    entries.sort_by_key(|entry| entry.file_name());
    let mut children = Vec::new();
    for entry in entries {
        let path = entry.path();
        if entry
            .file_type()
            .map_err(|error| AppError::path(&path, error))?
            .is_dir()
        {
            children.push(path);
        }
    }
    if children.is_empty() {
        return Ok(());
    }
    for folder in children {
        if origin == PackageOrigin::LocalAssets {
            add_raw_folder(
                raw_packages,
                &folder,
                origin,
                ModSource::Local,
                None,
                format!("cities1:asset:local:{}", folder_name(&folder)),
            );
            continue;
        }
        let name = folder_name(&folder);
        let workshop = workshop_id_from_root(root, &name);
        if workshop.is_none()
            && matches!(origin, PackageOrigin::Workshop | PackageOrigin::Extra)
        {
            continue;
        }
        let (source, id) = if let Some(workshop_id) = workshop.clone() {
            (
                ModSource::Workshop,
                format!("mod/ugc_{workshop_id}.mod"),
            )
        } else {
            (ModSource::Local, format!("local:cities_skylines:{name}"))
        };
        add_raw_folder(raw_packages, &folder, origin, source, workshop, id);
    }
    Ok(())
}

pub fn discover_inventory(
    game: &GameInstallation,
    extra_roots: &[PathBuf],
) -> AppResult<Inventory> {
    discover_inventory_with_libraries(game, extra_roots, &games::steam_libraries())
}

/// Inventory scan with explicit Steam library roots. Tests use an empty
/// slice so isolated fixtures never read the machine's real Workshop content.
pub fn discover_inventory_with_libraries(
    game: &GameInstallation,
    extra_roots: &[PathBuf],
    libraries: &[PathBuf],
) -> AppResult<Inventory> {
    if !is_cities1(game) {
        return Err(AppError::unsupported("一代适配器不能扫描其他游戏"));
    }
    let mut raw_packages = Vec::new();
    let local_mods = game.user_data_dir.join("Addons").join("Mods");
    let local_assets = game.user_data_dir.join("Addons").join("Assets");
    add_package_or_children(&local_mods, PackageOrigin::LocalMods, &mut raw_packages)?;
    add_asset_root(&local_assets, &mut raw_packages)?;
    let mut seen_roots = HashSet::new();
    for root in extra_roots {
        let key = fs_util::norm_key(root);
        if !seen_roots.insert(key) {
            continue;
        }
        // Callers such as MCP pass Steam library roots or scan-library roots.
        // Only a Cities: Skylines Workshop content directory is an extra CS1
        // package source; unrelated roots must never become fake packages.
        let workshop_root = root
            .file_name()
            .is_some_and(|name| name == "255710")
            && root
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name == "content")
            && root
                .parent()
                .and_then(Path::parent)
                .and_then(Path::file_name)
                .is_some_and(|name| name.eq_ignore_ascii_case("workshop"));
        if workshop_root {
            add_package_or_children(root, PackageOrigin::Extra, &mut raw_packages)?;
        }
    }
    for library in libraries {
        let root = library
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join("255710");
        let key = fs_util::norm_key(&root);
        if seen_roots.insert(key) {
            add_package_or_children(&root, PackageOrigin::Workshop, &mut raw_packages)?;
        }
    }
    let mut packages: Vec<Package> = Vec::new();
    let mut by_path: HashMap<String, usize> = HashMap::new();
    for raw in &raw_packages {
        let normalized = fs_util::norm_key(&raw.folder);
        if let Some(index) = by_path.get(&normalized).copied() {
            if packages[index].source != raw.source || packages[index].origin != raw.origin {
                packages[index].conflict = Some(format!(
                    "同一路径被识别为多个来源: {}",
                    packages[index].folder.display()
                ));
            }
            continue;
        }
        let package = package_from_folder(
            &raw.folder,
            raw.origin,
            raw.source,
            raw.workshop_id.clone(),
            raw.id.clone(),
        )?;
        by_path.insert(normalized, packages.len());
        packages.push(package);
    }
    let mut ids: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, package) in packages.iter().enumerate() {
        ids.entry(package.id.to_ascii_lowercase())
            .or_default()
            .push(index);
    }
    for (_, indices) in ids {
        if indices.len() > 1 {
            let mut paths: Vec<String> = indices
                .iter()
                .map(|index| packages[*index].game_path.clone())
                .collect();
            paths.sort();
            let reason = format!("检测到多个安装副本，身份有歧义: {}", paths.join(" | "));
            for index in indices {
                packages[index].conflict = Some(reason.clone());
            }
        }
    }
    let path = state_path(game);
    let bytes = read_optional(&path)?;
    let mut state_error = None;
    let mut document = None;
    match bytes.as_deref() {
        None => {}
        Some(raw) => match parse_cgs(raw) {
            Ok(parsed) if serialize_cgs(&parsed)? == raw => document = Some(parsed),
            Ok(_) => {
                state_error = Some(
                    "userGameState.cgs 无法逐字节无损往返；写操作已禁用".to_string(),
                )
            }
            Err(error) => state_error = Some(format!("{}；写操作已禁用", error.message)),
        },
    }
    if state_error.is_some() {
        for package in packages.iter_mut() {
            if !package.warnings.iter().any(|w| w.contains("写操作已禁用")) {
                package.warnings.push("userGameState.cgs 无法读取；写操作已禁用".to_string());
            }
        }
    }
    for package in packages.iter_mut() {
        let Some(key) = package.plugin_key.as_deref() else {
            continue;
        };
        if let Some(document) = document.as_ref() {
            let matches: Vec<u8> = document
                .bools
                .iter()
                .filter(|entry| entry.key == key.as_bytes())
                .filter_map(|entry| match &entry.value {
                    CgsValue::Bool(flag) => Some(*flag),
                    _ => None,
                })
                .collect();
            if matches.len() > 1 {
                package.conflict = Some(format!("启用键重复: {key}"));
            } else {
                package.enabled = Some(matches.first().copied().unwrap_or(0) != 0);
            }
        } else if state_error.is_none() {
            package.enabled = Some(false);
        } else {
            package.warnings.push("无法读取实际启用状态".to_string());
        }
    }
    packages.sort_by(|left, right| {
        left.name
            .to_ascii_lowercase()
            .cmp(&right.name.to_ascii_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(Inventory {
        packages,
        state_path: path,
        state_exists: bytes.is_some(),
        state_error,
        state_revision: fs_revision(bytes.as_deref()),
    })
}

pub fn to_mod_entry(package: &Package) -> ModEntry {
    let mut tags = vec!["cities1".to_string()];
    if package.kind.has_plugin() {
        tags.push("plugin".to_string());
    }
    if !package.assets.is_empty() {
        tags.push("asset".to_string());
    }
    if package.locked {
        tags.push("required".to_string());
    }
    if package.conflict.as_deref().is_some_and(|conflict| {
        conflict.contains("启用键") || conflict.contains("多个安装副本")
    }) {
        tags.push("state-conflict".to_string());
    }
    if package
        .warnings
        .iter()
        .any(|warning| warning.contains("写操作已禁用") || warning.contains("无法读取实际启用状态"))
    {
        tags.push("state-error".to_string());
    }
    tags.push(
        serde_json::to_value(package.kind)
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_else(|| "empty".to_string()),
    );
    let mut warnings = package.warnings.clone();
    if let Some(conflict) = &package.conflict {
        warnings.push(conflict.clone());
    }
    let mut description = format!(
        "Cities: Skylines 一代 · {} · {}",
        package.kind.label(),
        package.origin_label()
    );
    if !package.dlls.is_empty() {
        description.push_str(&format!(" · 插件 {}", package.dlls.join(", ")));
    }
    if !package.assets.is_empty() {
        let names: Vec<&str> = package
            .assets
            .iter()
            .take(4)
            .map(|asset| asset.relative_path.as_str())
            .collect();
        description.push_str(&format!(
            " · 资产 {}{}",
            names.join(", "),
            if package.assets.len() > names.len() { " …" } else { "" }
        ));
    }
    ModEntry {
        id: package.id.clone(),
        game_id: GAME_ID.to_string(),
        name: package.name.clone(),
        version: String::new(),
        supported_version: String::new(),
        path: Some(package.folder.clone()),
        archive_path: None,
        thumbnail_path: thumbnail(&package.folder),
        size_bytes: fs_util::size_of_path(&package.folder),
        workshop_id: package.workshop_id.clone(),
        source: package.source,
        description,
        tags,
        enabled: package.enabled.unwrap_or(false),
        in_playset: false,
        unregistered: false,
        warning: (!warnings.is_empty()).then(|| warnings.join("；")),
    }
}

impl Package {
    fn origin_label(&self) -> &'static str {
        match self.origin {
            PackageOrigin::LocalMods => "本地 Mod",
            PackageOrigin::LocalAssets => "本地资产",
            PackageOrigin::Workshop => "Steam 工坊 255710",
            PackageOrigin::Extra => {
                if self.source == ModSource::Workshop {
                    "Steam 工坊 255710"
                } else {
                    "本地扩展目录"
                }
            }
        }
    }

    pub fn asset_count(&self) -> usize {
        self.assets.len()
    }

    pub fn is_assignable(&self) -> bool {
        self.plugin_key.is_some() && !self.locked && self.conflict.is_none()
    }
}

pub fn scan_mods(game: &GameInstallation, extra_roots: &[PathBuf]) -> AppResult<Vec<ModEntry>> {
    if !is_cities1(game) {
        return Ok(Vec::new());
    }
    let inventory = discover_inventory(game, extra_roots)?;
    Ok(inventory.packages.iter().map(to_mod_entry).collect())
}
pub fn scan_mods_with_libraries(
    game: &GameInstallation,
    extra_roots: &[PathBuf],
    libraries: &[PathBuf],
) -> AppResult<Vec<ModEntry>> {
    if !is_cities1(game) {
        return Ok(Vec::new());
    }
    let inventory = discover_inventory_with_libraries(game, extra_roots, libraries)?;
    Ok(inventory.packages.iter().map(to_mod_entry).collect())
}

fn internal_empty_cgs() -> CgsDocument {
    CgsDocument {
        version: 3, ints: Vec::new(), bools: Vec::new(), floats: Vec::new(),
        strings: Vec::new(), inputs: Vec::new(), longs: Vec::new(),
    }
}

pub fn read_state_preview(game: &GameInstallation) -> AppResult<LoadFilePreview> {
    let inventory = discover_inventory(game, &[])?;
    let bytes = read_optional(&inventory.state_path)?;
    Ok(LoadFilePreview {
        path: inventory.state_path,
        format: "cities_skylines_cgsf".to_string(),
        content: match (&inventory.state_error, bytes.as_deref()) {
            (Some(error), _) => format!("未解析: {error}"),
            (None, None) => "尚无 userGameState.cgs；游戏将全部插件视为禁用".to_string(),
            (None, Some(raw)) => match parse_cgs(raw) {
                Ok(document) => format!(
                    "CGSF v{} · {} 个布尔键 · {} 个已安装包（{} 个含插件或资产）",
                    document.version,
                    document.bools.len(),
                    inventory.packages.len(),
                    inventory
                        .packages
                        .iter()
                        .filter(|package| package.asset_count() > 0 || package.plugin_key.is_some())
                        .count()
                ),
                Err(error) => format!("未解析: {}", error.message),
            },
        },
        revision: Some(fs_revision(bytes.as_deref())),
    })
}

pub fn restore_latest_with_probe(
    game: &GameInstallation,
    app_data_root: &Path,
    probe: &dyn Probe,
) -> AppResult<Option<LoadFilePreview>> {
    let Some(backup) = latest_backup(game, app_data_root) else {
        return Ok(None);
    };
    restore_backup_with_probe(game, &backup, app_data_root, probe).map(Some)
}

#[cfg(windows)]
fn process_running(game: &GameInstallation) -> AppResult<bool> {
    let mut names = HashSet::new();
    names.insert("cities.exe".to_string());
    let configured = game
        .exe_path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase());
    if let Some(name) = configured {
        if name.ends_with(".exe") {
            names.insert(name);
        }
    }
    for name in names {
        let mut command = std::process::Command::new("tasklist");
        command.args(["/FI", &format!("IMAGENAME eq {name}"), "/FO", "CSV", "/NH"]);
        crate::updates::hide_console(&mut command);
        let output = command
            .output()
            .map_err(|error| AppError::io("检查 Cities.exe 进程状态", error))?;
        if !output.status.success() {
            return Err(AppError::new(
                ErrorKind::Io,
                "无法确认 Cities.exe 是否正在运行，拒绝写入",
            ));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        if stdout.lines().any(|line| {
            line.split(',')
                .next()
                .map(|image| image.trim().trim_matches('"'))
                .is_some_and(|image| image.eq_ignore_ascii_case(&name))
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn process_is_running(game: &GameInstallation) -> AppResult<bool> {
    process_running(game)
}

fn guard_not_running(game: &GameInstallation, probe: &dyn Probe) -> AppResult<()> {
    if probe.check().map_err(|error| {
        AppError::new(
            error.kind,
            format!("{}；游戏运行状态未能安全确认，未写入", error.message),
        )
    })? {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "Cities.exe 正在运行；请退出游戏后再应用或恢复 Mod 配置",
        ));
    }
    let _ = game;
    Ok(())
}

#[cfg(not(windows))]
fn process_running(_game: &GameInstallation) -> AppResult<bool> {
    Ok(false)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct BackupRecord {
    version: u32,
    target: PathBuf,
    backup: Option<PathBuf>,
    original_sha256: Option<String>,
    written_sha256: String,
    created_at: String,
    state: String,
}

#[derive(Clone, Debug)]
pub struct ApplyReceipt {
    pub changed: bool,
    pub backup: Option<PathBuf>,
    pub preview: LoadFilePreview,
    pub warnings: Vec<String>,
    pub skipped_mods: Vec<String>,
    original: Option<Vec<u8>>,
    written: Option<Vec<u8>>,
}

fn backup_root(app_data_root: &Path) -> PathBuf {
    fs_util::clean_path(&app_data_root.join(BACKUP_ROOT_NAME))
}

fn make_backup(
    target: &Path,
    original: Option<&[u8]>,
    written: &[u8],
    app_data_root: &Path,
) -> AppResult<(PathBuf, BackupRecord)> {
    let root = backup_root(app_data_root);
    fs::create_dir_all(&root).map_err(|error| AppError::path(&root, error))?;
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let sequence = BACKUP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let dir = root.join(format!(
        "{millis}-{}-{sequence}",
        std::process::id()
    ));
    fs::create_dir(&dir).map_err(|error| AppError::path(&dir, error))?;
    let backup = if let Some(bytes) = original {
        let path = dir.join("userGameState.cgs");
        write_fresh(&path, bytes)?;
        Some(path)
    } else {
        None
    };
    let record = BackupRecord {
        version: 1,
        target: target.to_path_buf(),
        backup,
        original_sha256: original.map(sha256_hex),
        written_sha256: sha256_hex(written),
        created_at: fs_util::now_iso(),
        state: "prepared".to_string(),
    };
    write_manifest(&dir, &record)?;
    Ok((dir, record))
}

fn write_fresh(path: &Path, bytes: &[u8]) -> AppResult<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    let mut file = options
        .open(path)
        .map_err(|error| AppError::path(path, error))?;
    file.write_all(bytes).map_err(|error| AppError::path(path, error))?;
    file.sync_all().map_err(|error| AppError::path(path, error))?;
    Ok(())
}

fn manifest_path(dir: &Path) -> PathBuf {
    dir.join("receipt.json")
}

fn write_manifest(dir: &Path, record: &BackupRecord) -> AppResult<()> {
    let path = manifest_path(dir);
    let bytes = serde_json::to_vec_pretty(record)
        .map_err(|error| AppError::new(ErrorKind::Io, format!("无法保存恢复记录: {error}")))?;
    fs_util::atomic_write(&path, &bytes, None, false)?;
    Ok(())
}

fn verify_written_document(
    document: &CgsDocument,
    expected: &[(String, bool)],
) -> AppResult<()> {
    for (key, enabled) in expected {
        let matches: Vec<u8> = document
            .bools
            .iter()
            .filter(|entry| entry.key == key.as_bytes())
            .filter_map(|entry| match &entry.value {
                CgsValue::Bool(flag) => Some(*flag),
                _ => None,
            })
            .collect();
        if matches.len() > 1 || (*enabled && matches.is_empty()) || (!*enabled && matches.first().copied().unwrap_or(0) != 0) {
            return Err(AppError::new(
                ErrorKind::Conflict,
                format!("读回验证失败：插件键 {key} 的期望状态为 {enabled}"),
            ));
        }
    }
    Ok(())
}

fn rollback_to_original(
    target: &Path,
    original: Option<&[u8]>,
    written: &[u8],
    backup: Option<&Path>,
) -> AppResult<()> {
    let current = read_optional(target)?;
    if current.as_deref() != Some(written) {
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!(
                "目标在失败回滚前已被外部修改，未覆盖；原件备份: {}",
                backup.map(|path| path.display().to_string()).unwrap_or_else(|| "无（原先不存在）".to_string())
            ),
        ));
    }
    match original {
        Some(bytes) => {
            fs_util::atomic_write(target, bytes, Some(&fs_revision(Some(written))), false)?;
            let readback = read_optional(target)?;
            if readback.as_deref() != Some(bytes) {
                return Err(AppError::new(
                    ErrorKind::Conflict,
                    format!(
                        "回滚读回校验失败；原件备份: {}",
                        backup.map(|path| path.display().to_string()).unwrap_or_default()
                    ),
                ));
            }
        }
        None => {
            fs::remove_file(target).map_err(|error| AppError::path(target, error))?;
            if read_optional(target)?.is_some() {
                return Err(AppError::new(ErrorKind::Conflict, "回滚后文件仍存在"));
            }
        }
    }
    Ok(())
}

fn apply_inner(
    game: &GameInstallation,
    playset: &PlaySet,
    _mods: &[ModEntry],
    app_data_root: &Path,
    probe: &dyn Probe,
) -> AppResult<ApplyReceipt> {
    if !is_cities1(game) || !playset.game_id.eq_ignore_ascii_case(GAME_ID) {
        return Err(AppError::new(
            ErrorKind::Unsupported,
            "一代适配器拒绝处理其他游戏的播放集",
        ));
    }
    let _guard = WRITE_LOCK
        .lock()
        .map_err(|_| AppError::new(ErrorKind::Io, "一代 Mod 写锁已损坏"))?;
    guard_not_running(game, probe)?;
    let inventory = discover_inventory(game, &[])?;
    if inventory.has_assets_dll() {
        return Err(AppError::new(ErrorKind::Unsupported, "Addons/Assets 中发现 DLL；该目录只承载资产，拒绝猜测其为激活插件"));
    }
    if let Some(error) = &inventory.state_error {
        return Err(bad_state(format!(
            "{}；为保护未知或损坏的原文件，未写入",
            error
        )));
    }
    for package in &inventory.packages {
        if package.conflict.is_some() && package.origin != PackageOrigin::LocalAssets {
            return Err(AppError::new(
                ErrorKind::Conflict,
                format!(
                    "{}（{}）；无法无歧义映射插件键，未写入",
                    package.conflict.as_deref().unwrap_or("库存冲突"),
                    package.folder.display()
                ),
            ));
        }
        if let Some(conflict) = &package.conflict {
            return Err(AppError::new(
                ErrorKind::Conflict,
                format!(
                    "{}（{}）；无法无歧义映射插件键，未写入",
                    conflict, package.folder.display()
                ),
            ));
        }
    }
    let mut id_counts: HashMap<String, usize> = HashMap::new();
    for package in &inventory.packages {
        *id_counts.entry(package.id.to_ascii_lowercase()).or_default() += 1;
    }
    let ambiguous: Vec<String> = id_counts
        .iter()
        .filter_map(|(id, count)| (*count > 1).then(|| id.clone()))
        .collect();
    if !ambiguous.is_empty() {
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!("一代库存存在重复身份，无法无歧义匹配播放集: {}", ambiguous.join(", ")),
        ));
    }
    let known_ids: HashSet<String> = inventory
        .packages
        .iter()
        .map(|package| package.id.to_ascii_lowercase())
        .collect();
    let mut seen_members = HashSet::new();
    for item in &playset.mods {
        let member = item.mod_id.trim().to_ascii_lowercase();
        if !seen_members.insert(member) {
            return Err(AppError::new(
                ErrorKind::Conflict,
                format!(
                    "播放集成员重复: {}；启用状态有歧义，未写入",
                    item.mod_id
                ),
            ));
        }
    }
    let mut warnings = Vec::new();
    let mut skipped_mods = Vec::new();
    let mut desired: Vec<(String, bool, bool)> = Vec::new();
    for package in &inventory.packages {
        let id = package.id.to_ascii_lowercase();
        let member = playset
            .mods
            .iter()
            .find(|item| item.mod_id.eq_ignore_ascii_case(&package.id));
        if package.origin == PackageOrigin::LocalAssets && package.plugin_key.is_some() {
            return Err(AppError::new(
                ErrorKind::Unsupported,
                "Addons/Assets 目录用于资产，不应承载激活插件；拒绝把其中的 DLL 写入启用键",
            ));
        }
        let _ = id;
        let Some(member) = member else {
            if package.locked {
                if let Some(key) = package.plugin_key.clone() {
                    desired.push((key, true, true));
                }
            }
            continue;
        };
        if !package.kind.has_plugin() {
            if member.enabled {
                skipped_mods.push(package.id.clone());
                warnings.push(format!(
                    "{} 是资产或未识别包，原生启用键不适用，未启用",
                    package.name
                ));
            }
            continue;
        }
        if package.locked {
            if !member.enabled {
                warnings.push(format!("{} 是必需前置插件，保持启用", package.name));
            }
            if let Some(key) = package.plugin_key.clone() {
                desired.push((key, true, true));
            }
            continue;
        }
        if let Some(key) = package.plugin_key.clone() {
            desired.push((key, member.enabled, false));
        }
    }
    for item in &playset.mods {
        if item.enabled && !known_ids.contains(&item.mod_id.to_ascii_lowercase()) {
            skipped_mods.push(item.mod_id.clone());
            warnings.push(format!(
                "播放集成员未在已安装的一代库存中匹配: {}",
                item.mod_id
            ));
        }
    }
    if playset.mods.iter().any(|item| item.enabled) {
        warnings.push(
            "一代原版只应用启用状态，不读取播放集顺序；手动/自动排序不保证游戏加载先后。排序需单独支持 Skyve ModConfig.xml 与伴随 Mod"
                .to_string(),
        );
    }
    let target = state_path(game);
    let original = read_optional(&target)?;
    let mut document = match original.as_deref() {
        Some(bytes) => parse_cgs(bytes)?,
        None => CgsDocument {
            version: 3,
            ints: Vec::new(),
            bools: Vec::new(),
            floats: Vec::new(),
            strings: Vec::new(),
            inputs: Vec::new(),
            longs: Vec::new(),
        },
    };
    let mut changed = false;
    for (key, enabled, _forced) in &desired {
        changed |= set_enabled(&mut document, key, *enabled)?;
    }
    let expected: Vec<(String, bool)> = desired
        .iter()
        .map(|(key, enabled, _)| (key.clone(), *enabled))
        .collect();
    validate_enabling(&document, &expected)?;
    let written = serialize_cgs(&document)?;
    let before_revision = fs_revision(original.as_deref());
    if !changed {
        let parsed = parse_cgs(&written)?;
        verify_written_document(&parsed, &expected)?;
        let revision = if original.is_some() {
            before_revision
        } else {
            fs_revision(None)
        };
        return Ok(ApplyReceipt {
            changed: false,
            backup: None,
            preview: LoadFilePreview {
                path: target,
                format: "cities_skylines_cgsf".to_string(),
                content: format!(
                    "CGSF v{} · {} 个已安装插件键 · 文件未改变",
                    document.version,
                    expected.len()
                ),
                revision: Some(revision),
            },
            warnings,
            skipped_mods,
            original: original.clone(),
            written: original,
        });
    }
    let (backup_dir, mut record) =
        make_backup(&target, original.as_deref(), &written, app_data_root)?;
    if let Err(error) = fs_util::atomic_write(&target, &written, Some(&before_revision), false) {
        if read_optional(&target)?.as_deref() == Some(written.as_slice()) {
            let rollback = rollback_to_original(
                &target,
                original.as_deref(),
                &written,
                record.backup.as_deref(),
            );
            if let Err(rollback_error) = rollback {
                return Err(AppError::new(
                    rollback_error.kind,
                    format!(
                        "{}；写入失败后的自动回滚未完成: {}；原件备份保留于 {}",
                        error.message, rollback_error.message, backup_dir.display()
                    ),
                ));
            }
        }
        return Err(error);
    }
    let readback = read_optional(&target)?;
    let valid = readback.as_deref() == Some(written.as_slice())
        && parse_cgs(readback.as_deref().unwrap_or(&[]))
            .and_then(|parsed| verify_written_document(&parsed, &expected))
            .is_ok();
    if !valid {
        let reason = match rollback_to_original(
            &target,
            original.as_deref(),
            &written,
            record.backup.as_deref(),
        ) {
            Ok(()) => format!("写入后读回验证失败，已恢复原字节；备份保留于 {}", backup_dir.display()),
            Err(error) => format!(
                "写入后读回验证失败，回滚未完成: {}；可手动恢复 {}",
                error.message,
                backup_dir.display()
            ),
        };
        return Err(AppError::new(ErrorKind::Conflict, reason));
    }
    record.state = "committed".to_string();
    if let Err(error) = write_manifest(&backup_dir, &record) {
        let rollback = match rollback_to_original(
            &target,
            original.as_deref(),
            &written,
            record.backup.as_deref(),
        ) {
            Ok(()) => "已回滚原字节".to_string(),
            Err(error) => format!("回滚未完成: {}", error.message),
        };
        return Err(AppError::new(
            ErrorKind::Io,
            format!(
                "{}；{}；原件备份保留于 {}",
                error.message,
                rollback,
                backup_dir.display()
            ),
        ));
    }
    Ok(ApplyReceipt {
        changed: true,
        backup: Some(backup_dir),
        preview: LoadFilePreview {
            path: target,
            format: "cities_skylines_cgsf".to_string(),
            content: format!(
                "CGSF v{} · {} 个已安装插件键 · {} 个键已更新",
                document.version, expected.len(), desired.len()
            ),
            revision: Some(fs_revision(Some(&written))),
        },
        warnings,
        skipped_mods,
        original,
        written: Some(written),
    })
}

pub trait Probe {
    fn check(&self) -> AppResult<bool>;
}

struct DefaultProbe<'a>(&'a GameInstallation);
impl Probe for DefaultProbe<'_> {
    fn check(&self) -> AppResult<bool> {
        process_running(self.0)
    }
}

pub fn apply_playset(
    game: &GameInstallation,
    playset: &PlaySet,
    mods: &[ModEntry],
    app_data_root: &Path,
) -> AppResult<ApplyReceipt> {
    apply_inner(game, playset, mods, app_data_root, &DefaultProbe(game))
}

impl<F: Fn() -> AppResult<bool>> Probe for F {
    fn check(&self) -> AppResult<bool> {
        self()
    }
}

pub fn apply_playset_verified(
    game: &GameInstallation,
    playset: &PlaySet,
    mods: &[ModEntry],
    app_data_root: &Path,
) -> AppResult<LoadFileWriteReport> {
    let receipt =
        apply_playset_with_probe(game, playset, mods, app_data_root, &DefaultProbe(game))?;
    let on_disk = fs_revision(read_optional(&receipt.preview.path)?.as_deref());
    let expected = receipt.preview.revision.as_deref();
    if expected.is_none() || expected != Some(on_disk.as_str()) {
        let restored = if receipt.changed {
            match receipt.backup.as_deref() {
                Some(path) => restore_backup(game, path, app_data_root)
                    .map(|_| "已恢复原字节".to_string())
                    .unwrap_or_else(|error| format!("自动回滚未完成: {}", error.message)),
                None => "缺少备份记录".to_string(),
            }
        } else {
            "文件未修改".to_string()
        };
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!("一代 userGameState.cgs 回读 revision 不一致；{restored}"),
        ));
    }
    Ok(LoadFileWriteReport {
        preview: receipt.preview,
        warnings: receipt.warnings,
        skipped_mods: receipt.skipped_mods,
    })
}

pub fn sync_verified(
    game: &GameInstallation,
    active: &PlaySet,
    mods: &[ModEntry],
    app_data_root: &Path,
) -> AppResult<LoadFilePreview> {
    apply_playset_verified(game, active, mods, app_data_root).map(|report| report.preview)
}

pub fn apply_playset_with_probe(
    game: &GameInstallation,
    playset: &PlaySet,
    mods: &[ModEntry],
    app_data_root: &Path,
    probe: &dyn Probe,
) -> AppResult<ApplyReceipt> {
    apply_inner(game, playset, mods, app_data_root, probe)
}

pub fn apply_playset_report(
    game: &GameInstallation,
    playset: &PlaySet,
    mods: &[ModEntry],
    app_data_root: &Path,
) -> AppResult<LoadFileWriteReport> {
    let receipt = apply_playset(game, playset, mods, app_data_root)?;
    Ok(LoadFileWriteReport {
        preview: receipt.preview,
        warnings: receipt.warnings,
        skipped_mods: receipt.skipped_mods,
    })
}

pub fn restore_backup(
    game: &GameInstallation,
    backup_dir: &Path,
    app_data_root: &Path,
) -> AppResult<LoadFilePreview> {
    restore_backup_with_probe(game, backup_dir, app_data_root, &DefaultProbe(game))
}

pub fn restore_backup_with_probe(
    game: &GameInstallation,
    backup_dir: &Path,
    _app_data_root: &Path,
    probe: &dyn Probe,
) -> AppResult<LoadFilePreview> {
    if !is_cities1(game) {
        return Err(AppError::unsupported("恢复记录只能用于 Cities: Skylines 一代"));
    }
    let _guard = WRITE_LOCK
        .lock()
        .map_err(|_| AppError::new(ErrorKind::Io, "一代 Mod 写锁已损坏"))?;
    guard_not_running(game, probe)?;
    let manifest = manifest_path(backup_dir);
    let record: BackupRecord = serde_json::from_slice(
        &fs::read(&manifest).map_err(|error| AppError::path(&manifest, error))?,
    )
    .map_err(|error| bad_state(format!("恢复记录无法解析: {error}")))?;
    if record.version != 1 {
        return Err(bad_state("恢复记录版本不受支持"));
    }
    let target = state_path(game);
    if fs_util::norm_key(&record.target) != fs_util::norm_key(&target) {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "恢复记录的目标不是当前游戏的一代 userGameState.cgs，拒绝恢复",
        ));
    }
    let original = match (&record.backup, &record.original_sha256) {
        (Some(path), Some(hash)) => {
            let bytes = fs::read(path).map_err(|error| AppError::path(path, error))?;
            if sha256_hex(&bytes) != *hash {
                return Err(AppError::new(
                    ErrorKind::Conflict,
                    "备份文件哈希与恢复记录不符，拒绝恢复",
                ));
            }
            let _ = parse_cgs(&bytes)?;
            Some(bytes)
        }
        (None, None) => None,
        _ => return Err(bad_state("恢复记录的原件字段不完整")),
    };
    let written_bytes = read_optional(&target)?;
    if let Some(bytes) = written_bytes.as_deref() {
        if sha256_hex(bytes) != record.written_sha256 {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "userGameState.cgs 在应用后已被游戏或第三方修改；未覆盖，避免丢失新存档或设置",
            ));
        }
    } else {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "userGameState.cgs 已不存在，无法证明它仍是 PDXNext 写入的版本，未恢复",
        ));
    }
    let current = written_bytes.as_deref().expect("checked above");
    let expected_revision = fs_revision(Some(current));
    match original.as_deref() {
        Some(bytes) => {
            fs_util::atomic_write(&target, bytes, Some(&expected_revision), false)?;
            if read_optional(&target)?.as_deref() != Some(bytes) {
                let _ = fs_util::atomic_write(&target, current, Some(&fs_revision(Some(bytes))), false);
                return Err(AppError::new(
                    ErrorKind::Conflict,
                    "恢复后读回校验失败，已尝试还原恢复前版本",
                ));
            }
        }
        None => {
            fs::remove_file(&target).map_err(|error| AppError::path(&target, error))?;
            if read_optional(&target)?.is_some() {
                return Err(AppError::new(ErrorKind::Conflict, "删除新建配置后文件仍存在"));
            }
        }
    }
    Ok(LoadFilePreview {
        path: target,
        format: "cities_skylines_cgsf".to_string(),
        content: format!("已恢复原字节；恢复记录 {}", backup_dir.display()),
        revision: original.as_deref().map(|bytes| fs_revision(Some(bytes))),
    })
}

pub fn write_enabled(
    game: &GameInstallation,
    mod_id: &str,
    enabled: bool,
    mods: &[ModEntry],
) -> AppResult<LoadFilePreview> {
    direct_save_enabled(game, mod_id, enabled, mods)
}
pub fn direct_save_enabled(
    game: &GameInstallation,
    mod_id: &str,
    enabled: bool,
    mods: &[ModEntry],
) -> AppResult<LoadFilePreview> {
    let data_root = crate::platform::paths::data_root();
    direct_save_enabled_with_probe(
        game,
        mod_id,
        enabled,
        mods,
        &data_root,
        &DefaultProbe(game),
    )
}

pub fn direct_save_enabled_with_probe(
    game: &GameInstallation,
    mod_id: &str,
    enabled: bool,
    _mods: &[ModEntry],
    app_data_root: &Path,
    probe: &dyn Probe,
) -> AppResult<LoadFilePreview> {
    let service = crate::playsets::PlaySetService::new(app_data_root);
    direct_save_enabled_with_service(game, mod_id, enabled, app_data_root, &service, probe)
}

pub fn direct_save_enabled_with_service(
    game: &GameInstallation,
    mod_id: &str,
    enabled: bool,
    app_data_root: &Path,
    service: &crate::playsets::PlaySetService,
    probe: &dyn Probe,
) -> AppResult<LoadFilePreview> {
    let _guard = WRITE_LOCK
        .lock()
        .map_err(|_| AppError::new(ErrorKind::Io, "一代 Mod 写锁已损坏"))?;
    guard_not_running(game, probe)?;
    let inventory = discover_inventory(game, &[])?;
    if inventory.has_assets_dll() {
        return Err(AppError::new(
            ErrorKind::Unsupported,
            "Addons/Assets 中发现 DLL；该目录只承载资产，拒绝猜测其为激活插件",
        ));
    }
    if let Some(error) = inventory.state_error {
        return Err(bad_state(format!("{error}；未写入")));
    }
    if let Some(conflict) = inventory.packages.iter().find_map(|package| package.conflict.as_ref()) {
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!("{conflict}；无法无歧义切换 Mod，未写入"),
        ));
    }
    let package = inventory.package(mod_id).ok_or_else(|| {
        AppError::new(
            ErrorKind::NotFound,
            format!("一代库存找不到 Mod: {mod_id}"),
        )
    })?;
    if package.locked {
        return Err(AppError::unsupported("必需前置插件不可禁用"));
    }
    let key = package.plugin_key.as_deref().ok_or_else(|| {
        AppError::unsupported(
            "一代资产不是代码插件，不能切换 userGameState.cgs 启用键；资产排除需要独立 Skyve AssetConfig 支持",
        )
    })?;
    if package.conflict.is_some() {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "目标包的来源或启用键存在冲突，拒绝猜测写入",
        ));
    }
    let active_playset = service.get_active_for_game(&game.id)?;
    let path = state_path(game);
    let original = read_optional(&path)?;
    let mut document = match original.as_deref() {
        Some(bytes) => parse_cgs(bytes)?,
        None => internal_empty_cgs(),
    };
    validate_enabling(&document, &[(key.to_string(), enabled)])?;
    let wrote = set_enabled(&mut document, key, enabled)?;
    let written = serialize_cgs(&document)?;
    if !wrote {
        if let Some(active) = active_playset.as_ref() {
            let updates = [(package.id.clone(), enabled)];
            if let Some(synced) = service.reconcile_active_mods(&game.id, &updates)? {
                if active.mods != synced.mods {
                    service.restore_active_set(active)?;
                    return Err(AppError::new(
                        ErrorKind::Conflict,
                        "激活播放集与游戏实际启用状态不一致，未改写配置或播放集",
                    ));
                }
            }
        }
        return read_state_preview(game);
    }
    let (backup_dir, mut record) = make_backup(
        &path,
        original.as_deref(),
        &written,
        app_data_root,
    )?;
    let before_revision = fs_revision(original.as_deref());
    if let Err(error) = fs_util::atomic_write(
        &path,
        &written,
        Some(&before_revision),
        false,
    ) {
        if read_optional(&path)?.as_deref() == Some(written.as_slice()) {
            let rollback = rollback_to_original(
                &path,
                original.as_deref(),
                &written,
                record.backup.as_deref(),
            );
            if let Err(rollback_error) = rollback {
                return Err(AppError::new(
                    rollback_error.kind,
                    format!(
                        "{}；写入失败后的自动回滚未完成: {}；原件备份保留于 {}",
                        error.message,
                        rollback_error.message,
                        backup_dir.display()
                    ),
                ));
            }
        }
        return Err(error);
    }
    let readback = read_optional(&path)?;
    let valid = readback.as_deref() == Some(written.as_slice())
        && readback
            .as_deref()
            .and_then(|bytes| parse_cgs(bytes).ok())
            .and_then(|parsed| {
                verify_written_document(&parsed, &[(key.to_string(), enabled)]).ok()
            })
            .is_some();
    if !valid {
        let rollback = rollback_to_original(
            &path,
            original.as_deref(),
            &written,
            record.backup.as_deref(),
        );
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!(
                "启用键读回验证失败；回滚: {}；备份 {}",
                rollback
                    .map(|_| "成功".to_string())
                    .unwrap_or_else(|error| error.message),
                backup_dir.display()
            ),
        ));
    }
    record.state = "committed".to_string();
    if write_manifest(&backup_dir, &record).is_err() {
        return match rollback_to_original(
            &path,
            original.as_deref(),
            &written,
            record.backup.as_deref(),
        ) {
            Ok(()) => Err(AppError::new(
                ErrorKind::Io,
                "恢复账本无法写入，启用键已回滚",
            )),
            Err(rollback) => Err(AppError::new(
                rollback.kind,
                format!(
                    "恢复账本无法写入且自动回滚未完成: {}；原件备份保留于 {}",
                    rollback.message,
                    backup_dir.display()
                ),
            )),
        };
    }
    if let Some(active) = active_playset.as_ref() {
        let updates = [(package.id.clone(), enabled)];
        let sync = match service.reconcile_active_mods(&game.id, &updates) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(AppError::new(
                ErrorKind::Conflict,
                "激活播放集在写入期间被移除，无法同步启用状态",
            )),
            Err(error) => Err(error),
        };
        if let Err(error) = sync {
            let rolled_back = rollback_to_original(
                &path,
                original.as_deref(),
                &written,
                record.backup.as_deref(),
            );
            if rolled_back.is_ok() {
                return Err(AppError::new(
                    error.kind,
                    format!("激活播放集同步失败，原生配置已恢复原字节: {}", error.message),
                ));
            }
            return Err(AppError::new(
                ErrorKind::Conflict,
                format!(
                    "激活播放集同步失败且原生配置回滚未完成: {}；原件备份: {}",
                    error.message,
                    backup_dir.display()
                ),
            ));
        }

    }
    Ok(LoadFilePreview {
        path: path.clone(),
        format: "cities_skylines_cgsf".to_string(),
        content: format!(
            "CGSF v{} · 启用键已更新（{}）",
            document.version,
            if enabled { "启用" } else { "禁用" }
        ),
        revision: Some(fs_revision(Some(&written))),
    })
}
pub fn read_bytes_for_cgs(game: &GameInstallation) -> AppResult<Option<Vec<u8>>> {
    if !is_cities1(game) {
        return Err(AppError::unsupported("CGSF 读取仅适用于一代"));
    }
    read_optional(&state_path(game))
}

pub fn undo_receipt(
    game: &GameInstallation,
    app_data_root: &Path,
    receipt: &ApplyReceipt,
    probe: &dyn Probe,
) -> AppResult<()> {
    if !receipt.changed {
        return Ok(());
    }
    let Some(backup) = receipt.backup.as_deref() else {
        return Err(bad_state("变更凭据缺少备份目录"));
    };
    restore_backup_with_probe(game, backup, app_data_root, probe)?;
    Ok(())
}

pub fn latest_backup(game: &GameInstallation, app_data_root: &Path) -> Option<PathBuf> {
    let root = backup_root(app_data_root);
    let target = state_path(game);
    let mut candidates: Vec<(u128, PathBuf)> = Vec::new();
    for entry in fs::read_dir(root).ok()?.flatten() {
        let path = entry.path();
        let Ok(bytes) = fs::read(manifest_path(&path)) else {
            continue;
        };
        let Ok(record) = serde_json::from_slice::<BackupRecord>(&bytes) else {
            continue;
        };
        if fs_util::norm_key(&record.target) != fs_util::norm_key(&target) {
            continue;
        }
        let stamp = entry
            .file_name()
            .to_string_lossy()
            .split('-')
            .next()
            .and_then(|text| text.parse::<u128>().ok())
            .unwrap_or(0);
        candidates.push((stamp, path));
    }
    candidates.sort_by(|left, right| left.0.cmp(&right.0));
    candidates.pop().map(|(_, path)| path)
}
