//! Saves table rows and presentation helpers.

use std::path::PathBuf;


use crate::ui::shared::{pick, Lang};
use crate::ui::theme;
use crate::contracts::{SaveEntry};
use crate::saves::{BackupRecord, SaveContainerKind};
use super::state::*;
use super::util::*;


/// One row of the inventory, either a local save or a backup record.
#[derive(Clone)]
pub(in crate::ui::pages) struct Row {
    pub(super) id: String,
    pub(super) name: String,
    /// File system timestamp of the save or the moment the backup was taken.
    pub(super) time: String,
    pub(super) size: u64,
    /// In-game date, when the container exposes one.
    pub(super) date: String,
    pub(super) version: String,
    pub(super) player: String,
    pub(super) country: String,
    pub(super) path: PathBuf,
    /// Latest backup for a local save, or the backup body of a record.
    pub(super) backup_path: Option<PathBuf>,
    pub(super) backed_up: bool,
    pub(super) damaged: bool,
    pub(super) damaged_reason: Option<String>,
}

impl From<&SaveEntry> for Row {
    fn from(save: &SaveEntry) -> Self {
        Self {
            id: save.id.clone(),
            name: save.file_name.clone(),
            time: save.modified.clone(),
            size: save.size_bytes,
            date: save.in_game_date.clone(),
            version: save.version.clone(),
            player: save.player.clone(),
            country: save.country.clone(),
            path: save.path.clone(),
            backup_path: save.backup_path.clone(),
            backed_up: save.backup_path.is_some(),
            damaged: false,
            damaged_reason: None,
        }
    }
}

impl From<&BackupRecord> for Row {
    fn from(backup: &BackupRecord) -> Self {
        Self {
            id: backup.id.clone(),
            name: backup.original_file_name.clone(),
            time: backup.created_utc.clone(),
            size: backup.size_bytes,
            date: backup.game_date.clone().unwrap_or_default(),
            version: backup.game_version.clone().unwrap_or_default(),
            player: String::new(),
            country: String::new(),
            path: backup.original_path.clone(),
            backup_path: Some(backup.backup_path.clone()),
            backed_up: false,
            damaged: backup.parse_error.is_some(),
            damaged_reason: backup.parse_error.clone(),
        }
    }
}

impl Row {
    pub(super) fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        query.split_whitespace().all(|word| {
            [
                self.name.as_str(),
                self.date.as_str(),
                self.version.as_str(),
                self.player.as_str(),
                self.country.as_str(),
            ]
            .iter()
            .any(|field| field.to_lowercase().contains(word))
        })
    }

    /// The value shown in the date column.
    pub(super) fn date_column(&self, section: Section) -> String {
        match section {
            // The local column is the in-game date only. The file timestamp
            // has its own place in the preview, so an unparsed save must not
            // look like a game date or push the version column aside.
            Section::Local => date_or_dash(&self.date),
            Section::Backups | Section::Trash => compact_time(&self.time),
        }
    }

    /// Who the save belongs to: player and country, or a dash when the record
    /// has no owner metadata.
    pub(super) fn owner(&self) -> String {
        let mut parts = Vec::new();
        if !self.player.trim().is_empty() {
            parts.push(self.player.trim().to_string());
        }
        if !self.country.trim().is_empty() {
            parts.push(self.country.trim().to_string());
        }
        if parts.is_empty() {
            "—".to_string()
        } else {
            parts.join(" · ")
        }
    }
}

pub(super) fn date_or_dash(date: &str) -> String {
    let date = date.trim();
    if date.is_empty() {
        "—".to_string()
    } else {
        date.to_string()
    }
}

pub(super) fn known_or_unknown(value: &str, lang: Lang) -> String {
    let value = value.trim();
    if value.is_empty() {
        pick(lang, "未知", "Unknown").to_string()
    } else {
        value.to_string()
    }
}

pub(super) fn search_placeholder(lang: Lang) -> &'static str {
    pick(lang, "搜索存档…", "Filter saves…")
}

/// The state shown in the state column: the label color and the dot color.
pub(super) fn row_state(row: &Row, section: Section, lang: Lang) -> (&'static str, u32, u32) {
    match section {
        Section::Local => {
            if row.backed_up {
                (
                    pick(lang, "已备份", "Backed up"),
                    theme::GREEN(),
                    theme::GREEN(),
                )
            } else {
                (
                    pick(lang, "未备份", "Not backed up"),
                    theme::MUTED(),
                    theme::DIM(),
                )
            }
        }
        Section::Backups => {
            if row.damaged {
                (
                    pick(lang, "不可恢复", "Not restorable"),
                    theme::RED(),
                    theme::RED(),
                )
            } else {
                (
                    pick(lang, "可恢复", "Restorable"),
                    theme::GREEN(),
                    theme::GREEN(),
                )
            }
        }
        Section::Trash => {
            if row.damaged {
                (
                    pick(lang, "不可恢复", "Not restorable"),
                    theme::RED(),
                    theme::RED(),
                )
            } else {
                (
                    pick(lang, "已回收", "In Trash"),
                    theme::GOLD(),
                    theme::GOLD(),
                )
            }
        }
    }
}

/// Human-readable file type: extension, container shape and where the copy
/// lives. Unknown extensions still show the container that was detected.
pub(super) fn row_type(row: &Row, section: Section, lang: Lang) -> String {
    let extension = std::path::Path::new(&row.name)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_uppercase());
    let container = match crate::saves::container::container_for_path(std::path::Path::new(
        &row.name,
    )) {
        SaveContainerKind::TextMeta => pick(lang, "文本元数据", "text metadata"),
        SaveContainerKind::BinaryToken => pick(lang, "二进制令牌", "binary token"),
        SaveContainerKind::ZipMeta => pick(lang, "ZIP 元数据", "ZIP metadata"),
        SaveContainerKind::Colossal => pick(lang, "Colossal JSON", "Colossal JSON"),
    };
    let origin = match section {
        Section::Local => pick(lang, "本地存档", "local save"),
        Section::Backups => pick(lang, "备份", "backup"),
        Section::Trash => pick(lang, "回收站", "trash"),
    };
    match extension {
        Some(extension) => format!(".{extension} · {container} · {origin}"),
        None => format!("{container} · {origin}"),
    }
}
