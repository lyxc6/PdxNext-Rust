//! Shared domain model: the only contract between the UI and game I/O.

use std::fmt;
use std::path::PathBuf;

/// Stable identifier of a mod descriptor, relative to `<user_dir>/mod`.
///
/// Examples: `ugc_123.mod`, `my_mod.mod`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModId(String);

impl ModId {
    pub fn new(relative: impl Into<String>) -> Self {
        Self(relative.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ModId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Fingerprint of the on-disk `dlc_load.json`: raw bytes plus existence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Revision {
    pub exists: bool,
    pub len: u64,
    pub hash: u64,
}

impl Revision {
    pub fn from_bytes(bytes: Option<&[u8]>) -> Self {
        match bytes {
            None => Self::default(),
            Some(bytes) => Self {
                exists: true,
                len: bytes.len() as u64,
                hash: fnv1a64(bytes),
            },
        }
    }
}

/// Stable 64-bit FNV-1a hash (no external dependency, deterministic).
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// One mod row rendered by the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModRow {
    pub id: ModId,
    pub title: String,
    pub enabled: bool,
    /// Absolute descriptor path, for diagnostics.
    pub descriptor_path: PathBuf,
    /// Per-descriptor problem (e.g. parse failure). The row is still shown.
    pub problem: Option<String>,
}

/// Whole mod list plus the config revision it was read at.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub user_dir: PathBuf,
    pub config_path: PathBuf,
    pub rows: Vec<ModRow>,
    pub revision: Revision,
    /// True when the config must not be written (e.g. missing config in a live dir).
    pub read_only: bool,
    /// Non-fatal issues worth surfacing (unreadable descriptor, odd entries, ...).
    pub warnings: Vec<String>,
}

impl Snapshot {
    pub fn enabled_count(&self) -> usize {
        self.rows.iter().filter(|row| row.enabled).count()
    }
}

/// Mode the app was launched in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchMode {
    Demo,
    UserDir,
}

#[derive(Clone, Debug)]
pub struct LaunchOptions {
    pub user_dir: PathBuf,
    pub mode: LaunchMode,
}

/// Errors surfaced to the UI. Each variant maps to a distinct user message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameError {
    /// User dir / mod dir / descriptor cannot be read.
    Path { path: PathBuf, message: String },
    /// `dlc_load.json` is not valid JSON or has an unexpected shape.
    InvalidConfig { path: PathBuf, message: String },
    /// Config on disk changed since the snapshot revision.
    Conflict { path: PathBuf },
    /// Write / flush / replace failed; the original file was kept.
    SaveFailed { path: PathBuf, message: String },
    /// Id was not produced by the latest scan.
    UnknownMod { id: ModId },
}

impl GameError {
    pub fn path(&self) -> Option<&PathBuf> {
        match self {
            Self::Path { path, .. }
            | Self::InvalidConfig { path, .. }
            | Self::Conflict { path }
            | Self::SaveFailed { path, .. } => Some(path),
            Self::UnknownMod { .. } => None,
        }
    }
}

impl fmt::Display for GameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path { path, message } => {
                write!(f, "路径错误 {}: {message}", path.display())
            }
            Self::InvalidConfig { path, message } => {
                write!(f, "配置无效 {}: {message}", path.display())
            }
            Self::Conflict { path } => {
                write!(f, "配置已被其他程序修改 {}，请重新加载", path.display())
            }
            Self::SaveFailed { path, message } => {
                write!(f, "保存失败 {}: {message}", path.display())
            }
            Self::UnknownMod { id } => write!(f, "未知 Mod: {id}"),
        }
    }
}

impl std::error::Error for GameError {}
