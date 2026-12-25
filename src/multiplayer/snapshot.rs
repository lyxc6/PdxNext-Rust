//! Save snapshot inspection for host migration, OOS rollback and sharing.
//!
//! Purpose boundary (shown in docs and the page):
//! These helpers compute SHA-256 checksums and report whether the save body is
//! already compressed on disk. They exist ONLY for host-migration continuation,
//! out-of-sync (OOS) rollback and post-session sharing. They do NOT unpack or
//! repack the save and DO NOT skip the game's own in-lobby transfer to players
//! joining a session.

use crate::contracts::{AppError, AppResult, ErrorKind, GameInstallation, SaveEntry};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const SNAPSHOT_PURPOSE_ZH: &str = "换房主续档、OOS 回档、局后共享";
pub const SNAPSHOT_PURPOSE_EN: &str = "Host migration, OOS rollback and post-session sharing";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveCompression {
    /// Header has a SAV0 / SAV010 line and an inner ZIP payload (`PK\x03\x04`).
    CompressedZip,
    /// ZIP container starts directly with `PK\x03\x04` (or self-extracting local header).
    ZipArchive,
    /// Clausewitz binary token stream or plain text payload without ZIP compression.
    Uncompressed,
    /// Colossal Order save format or another unrecognized header.
    Unknown,
}

impl SaveCompression {
    pub fn is_compressed(self) -> bool {
        matches!(self, Self::CompressedZip | Self::ZipArchive)
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::CompressedZip => "已内压（SAV0 + ZIP）",
            Self::ZipArchive => "ZIP 压缩容器",
            Self::Uncompressed => "未内压（原始流）",
            Self::Unknown => "未识别封装",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::CompressedZip => "Compressed (SAV0 + ZIP)",
            Self::ZipArchive => "ZIP archive",
            Self::Uncompressed => "Uncompressed payload",
            Self::Unknown => "Unknown container",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SaveHeaderInfo {
    pub magic: String,
    pub body_offset: usize,
    pub compression: SaveCompression,
    pub compressed: bool,
    /// Shannon entropy of the first up-to-8 KiB body slice (0.0 to 8.0 bits/byte).
    pub body_entropy: f64,
    pub header_preview_hex: String,
}

fn shannon_entropy(bytes: &[u8]) -> f64 {
    if bytes.is_empty() {
        return 0.0;
    }
    let mut counts = [0usize; 256];
    for byte in bytes {
        counts[*byte as usize] += 1;
    }
    let len = bytes.len() as f64;
    let mut entropy = 0.0;
    for count in counts {
        if count == 0 {
            continue;
        }
        let p = count as f64 / len;
        entropy -= p * p.log2();
    }
    entropy
}

/// Public helper used by tests and callers inspecting an in-memory slice.
pub fn header_entropy(bytes: &[u8]) -> f64 {
    shannon_entropy(bytes)
}

/// Pure classification of a save's first bytes. Works without touching disk so
/// CK3 raw token streams, Victoria 3 `SAV0\r\nPK\x03\x04` named saves and EU5
/// zip-embedded saves can be distinguished deterministically in tests.
pub fn classify_save_bytes(prefix: &[u8]) -> SaveHeaderInfo {
    let preview_len = prefix.len().min(32);
    let header_preview_hex = prefix[..preview_len]
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ");

    let starts_sav0 = prefix.starts_with(b"SAV0") || prefix.starts_with(b"SAV010");
    let (body_offset, magic) = if starts_sav0 {
        if let Some(newline) = prefix.iter().position(|byte| *byte == b'\n') {
            let header_line = String::from_utf8_lossy(&prefix[..newline]).trim().to_string();
            (newline + 1, header_line)
        } else {
            (prefix.len(), "SAV0 (未找到换行)".to_string())
        }
    } else if prefix.starts_with(b"PK\x03\x04") {
        (0, "PK\\x03\\x04 (ZIP)".to_string())
    } else {
        let printable: String = prefix
            .iter()
            .take(8)
            .map(|byte| {
                if byte.is_ascii_graphic() || *byte == b' ' {
                    *byte as char
                } else {
                    '.'
                }
            })
            .collect();
        (0, printable)
    };

    let body_slice = &prefix[body_offset.min(prefix.len())..];
    let pk_local = body_slice.starts_with(b"PK\x03\x04");
    let compression = if pk_local && starts_sav0 {
        SaveCompression::CompressedZip
    } else if pk_local || prefix.starts_with(b"PK\x05\x06") {
        SaveCompression::ZipArchive
    } else if starts_sav0 {
        // CK3 and uncompressed Stellaris / Victoria 3 saves carry SAV0 followed
        // by a Jomini token stream (non-ASCII control bytes, zero delimiters) or
        // Clausewitz text. Only call clearly ASCII lines text; high-entropy
        // binary token streams are still uncompressed.
        SaveCompression::Uncompressed
    } else {
        SaveCompression::Unknown
    };

    let sample: &[u8] = if body_slice.len() > 8192 {
        &body_slice[..8192]
    } else {
        body_slice
    };
    SaveHeaderInfo {
        magic,
        body_offset,
        compression,
        compressed: matches!(
            compression,
            SaveCompression::CompressedZip | SaveCompression::ZipArchive
        ),
        body_entropy: shannon_entropy(sample),
        header_preview_hex,
    }
}

pub fn inspect_save_header(path: &Path) -> AppResult<SaveHeaderInfo> {
    let metadata = fs::metadata(path).map_err(|error| AppError::path(path, error))?;
    if !metadata.is_file() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("存档文件不存在: {}", path.display()),
        ));
    }
    let mut file = File::open(path).map_err(|error| AppError::path(path, error))?;
    let mut prefix = vec![0u8; 16 * 1024];
    let mut read_total = 0;
    while read_total < prefix.len() {
        let count = file
            .read(&mut prefix[read_total..])
            .map_err(|error| AppError::path(path, error))?;
        if count == 0 {
            break;
        }
        read_total += count;
    }
    prefix.truncate(read_total);
    Ok(classify_save_bytes(&prefix))
}

pub fn sha256_file(path: &Path) -> AppResult<String> {
    let mut file = File::open(path).map_err(|error| AppError::path(path, error))?;
    file.seek(SeekFrom::Start(0))
        .map_err(|error| AppError::path(path, error))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|error| AppError::path(path, error))?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SnapshotItem {
    pub file_name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub modified: String,
    pub in_game_date: String,
    pub game_version: String,
    pub player: String,
    pub country: String,
    pub sha256: String,
    pub header: SaveHeaderInfo,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SnapshotManifest {
    pub format: String,
    pub purpose_zh: String,
    pub purpose_en: String,
    pub scope_note_zh: String,
    pub scope_note_en: String,
    pub generated_at: String,
    pub game_id: String,
    pub game_version: String,
    pub items: Vec<SnapshotItem>,
}

pub fn build_snapshot_manifest(
    game: &GameInstallation,
    entries: &[SaveEntry],
) -> AppResult<SnapshotManifest> {
    let mut items = Vec::with_capacity(entries.len());
    for entry in entries {
        let metadata = fs::metadata(&entry.path).map_err(|error| AppError::path(&entry.path, error))?;
        let header = inspect_save_header(&entry.path)?;
        let sha256 = sha256_file(&entry.path)?;
        items.push(SnapshotItem {
            file_name: entry.file_name.clone(),
            path: entry.path.clone(),
            size_bytes: metadata.len(),
            modified: entry.modified.clone(),
            in_game_date: entry.in_game_date.clone(),
            game_version: entry.version.clone(),
            player: entry.player.clone(),
            country: entry.country.clone(),
            sha256,
            header,
        });
    }
    Ok(SnapshotManifest {
        format: "pdxnext.multiplayer.snapshot.v1".to_string(),
        purpose_zh: SNAPSHOT_PURPOSE_ZH.to_string(),
        purpose_en: SNAPSHOT_PURPOSE_EN.to_string(),
        scope_note_zh: crate::multiplayer::SNAPSHOT_SCOPE_ZH.to_string(),
        scope_note_en: crate::multiplayer::SNAPSHOT_SCOPE_EN.to_string(),
        generated_at: crate::games::fs_util::now_iso(),
        game_id: game.id.clone(),
        game_version: game.version.clone(),
        items,
    })
}

pub fn snapshot_manifest_to_json(manifest: &SnapshotManifest) -> AppResult<String> {
    serde_json::to_string_pretty(manifest)
        .map_err(|error| AppError::io("序列化快照清单", error))
}

/// Inspect one save file on disk and return its standalone snapshot manifest
/// (purpose metadata + a single SnapshotItem) so per-row actions do not hash
/// every other save file.
pub fn inspect_single_save(game: &GameInstallation, entry: &SaveEntry) -> AppResult<SnapshotManifest> {
    build_snapshot_manifest(game, std::slice::from_ref(entry))
}
