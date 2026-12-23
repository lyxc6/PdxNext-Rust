//! Path-only repair for moved Steam libraries / stale descriptors.
//!
//! Never moves or deletes mod content. It only finds an existing valid
//! directory and updates an in-memory entry and (for legacy `.mod` pointers)
//! rewrites the descriptor's `path=` value.

use super::descriptor;
use crate::contracts::{AppResult, ErrorKind, GameInstallation, ModEntry};
use crate::games::{self, fs_util};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModPathRepair {
    pub mod_id: String,
    pub mod_name: String,
    pub old_path: PathBuf,
    pub new_path: PathBuf,
    pub reason: String,
}

fn content_looks_valid(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    if path.join("descriptor.mod").is_file()
        || path.join(".metadata").join("metadata.json").is_file()
    {
        return true;
    }
    fs::read_dir(path)
        .map(|mut entries| entries.next().is_some())
        .unwrap_or(false)
}

// Auto-recovery is stricter than the user-initiated repair search. Never
// substitute a local directory by name or choose between multiple copies.
pub(crate) fn moved_workshop_dir(
    game: &GameInstallation,
    entry: &ModEntry,
    old: &Path,
    libraries: &[PathBuf],
) -> Option<PathBuf> {
    let app = game.app_id?;
    let id = entry.workshop_id.as_deref()?;
    if id.is_empty()
        || !id.bytes().all(|b| b.is_ascii_digit())
        || entry.archive_path.is_some()
        || !old.is_absolute()
        || !matches!(old.try_exists(), Ok(false))
    {
        return None;
    }
    let tail = format!("steamapps/workshop/content/{app}/{id}");
    if !fs_util::norm_key(old)
        .replace('\\', "/")
        .ends_with(&format!("/{tail}"))
    {
        return None;
    }
    let mut matches = libraries
        .iter()
        .map(|root| root.join(&tail))
        .filter(|path| {
            path.is_dir()
                && (path.join("descriptor.mod").is_file()
                    || path.join(".metadata/metadata.json").is_file())
        });
    let path = matches.next()?;
    matches.next().is_none().then_some(path)
}

fn candidate_paths(game: &GameInstallation, entry: &ModEntry) -> Vec<(PathBuf, String)> {
    let mut candidates = Vec::new();
    let expected_dir = entry.path.clone().filter(|path| path.is_dir());
    if let Some(existing) = expected_dir {
        candidates.push((existing, "路径已有效".to_string()));
    }
    let app_id = game.app_id.or_else(|| games::known_steam_app_id(&game.id));
    let old_tail = entry.path.as_ref().and_then(|path| {
        let text = path.to_string_lossy().replace('\\', "/");
        let marker = "steamapps/workshop/content/";
        let position = text.to_ascii_lowercase().find(marker)?;
        Some(text[position..].to_string())
    });
    for library in games::steam_libraries() {
        if let (Some(app_id), Some(workshop_id)) = (app_id, entry.workshop_id.as_deref()) {
            candidates.push((
                library
                    .join("steamapps")
                    .join("workshop")
                    .join("content")
                    .join(app_id.to_string())
                    .join(workshop_id),
                "按工坊 ID 在 Steam 库中找回".to_string(),
            ));
        }
        if let Some(tail) = old_tail.as_deref() {
            candidates.push((
                library.join(tail),
                "按旧路径的 steamapps 尾段在新库中找回".to_string(),
            ));
        }
    }
    if let Some(old) = entry.path.as_ref() {
        if let Some(name) = old.file_name() {
            candidates.push((
                game.mod_path.join(name),
                "在本地 mod 目录中按目录名找回".to_string(),
            ));
        }
    }
    if let Some(file) = entry.id.strip_prefix("mod/") {
        let folder = file.trim_end_matches(".mod");
        candidates.push((
            game.mod_path.join(folder),
            "在本地 mod 目录中按注册名找回".to_string(),
        ));
    }
    if let Some(archive) = entry.archive_path.as_ref() {
        if let Some(name) = archive.file_name() {
            candidates.push((
                game.mod_path.join(name),
                "在本地 mod 目录中按压缩包名找回".to_string(),
            ));
        }
    }
    candidates
}

/// Plan path-only repairs for entries whose current path is missing.
pub fn repair_mod_paths(game: &GameInstallation, rows: &[ModEntry]) -> Vec<ModPathRepair> {
    let mut repairs = Vec::new();
    for entry in rows {
        let current = entry
            .path
            .clone()
            .or_else(|| entry.archive_path.clone())
            .unwrap_or_default();
        let current_valid = if let Some(archive) = entry.archive_path.as_ref() {
            archive.is_file() || entry.path.as_ref().is_some_and(|path| path.is_dir())
        } else {
            entry.path.as_ref().is_some_and(|path| path.is_dir())
        };
        if current_valid {
            continue;
        }
        for (candidate, reason) in candidate_paths(game, entry) {
            if content_looks_valid(&candidate)
                && !candidate.as_os_str().is_empty()
                && !fs_util::same_path(&candidate, &current)
            {
                repairs.push(ModPathRepair {
                    mod_id: entry.id.clone(),
                    mod_name: entry.name.clone(),
                    old_path: current,
                    new_path: candidate,
                    reason,
                });
                break;
            }
        }
    }
    repairs
}

fn rewrite_descriptor_path(text: &str, new_path: &str) -> Option<String> {
    let new_value = new_path.replace('\\', "/");
    let mut output = Vec::new();
    let mut replaced = false;
    for line in text.split_inclusive('\n') {
        let ending = if line.ends_with("\r\n") {
            "\r\n"
        } else if line.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let body = line.strip_suffix(ending).unwrap_or(line);
        let trimmed = body.trim_start();
        let indent_len = body.len() - trimmed.len();
        let lower = trimmed.to_ascii_lowercase();
        let is_path_line = lower.starts_with("path")
            && lower
                .get(4..)
                .map(|rest| rest.trim_start().starts_with('='))
                .unwrap_or(false);
        if is_path_line && !replaced {
            let equals = body.find('=')?;
            let after = &body[equals + 1..];
            let leading_ws_len = after.len() - after.trim_start().len();
            let leading_ws = &after[..leading_ws_len];
            let value_part = &after[leading_ws_len..];
            if let Some(start_quote) = value_part.find('"') {
                let rest = &value_part[start_quote + 1..];
                let mut escaped = false;
                let mut end_quote = None;
                for (index, ch) in rest.char_indices() {
                    if escaped {
                        escaped = false;
                    } else if ch == '\\' {
                        escaped = true;
                    } else if ch == '"' {
                        end_quote = Some(index);
                        break;
                    }
                }
                let end_quote = end_quote?;
                let tail = &rest[end_quote + 1..];
                output.push(format!(
                    "{}{}={}\"{}\"{}",
                    &body[..indent_len],
                    &body[indent_len..equals].trim_end(),
                    leading_ws,
                    new_value,
                    tail
                ));
                output.push(ending.to_string());
                replaced = true;
                continue;
            }
        }
        output.push(line.to_string());
    }
    let mut result = output.concat();
    if !replaced {
        let line = format!("path=\"{new_value}\"\n");
        if let Some(position) = result.find("\nname") {
            let insert_at = result[position + 1..]
                .find('\n')
                .map(|offset| position + 1 + offset + 1)
                .unwrap_or(result.len());
            result.insert_str(insert_at, &line);
        } else {
            result.insert_str(0, &line);
        }
    }
    Some(result)
}

/// Apply repairs to descriptors and in-memory entries. Content is never moved.
pub fn apply_path_repairs(
    game: &GameInstallation,
    rows: &mut [ModEntry],
    repairs: &[ModPathRepair],
) -> AppResult<usize> {
    let mut applied = 0usize;
    for repair in repairs {
        let Some(entry) = rows.iter_mut().find(|row| row.id == repair.mod_id) else {
            continue;
        };
        if !content_looks_valid(&repair.new_path) {
            continue;
        }
        if let Some(descriptor_path) = super::descriptor_path_for(game, entry) {
            let text = fs_util::read_text(&descriptor_path)?;
            if descriptor::parse(&text).is_ok() {
                if let Some(updated) =
                    rewrite_descriptor_path(&text, &repair.new_path.to_string_lossy())
                {
                    if updated != text {
                        let revision = fs_util::file_revision(&descriptor_path)?;
                        fs_util::atomic_write(
                            &descriptor_path,
                            updated.as_bytes(),
                            Some(&revision),
                            true,
                        )?;
                    }
                }
            }
        }
        entry.path = Some(repair.new_path.clone());
        entry.archive_path = None;
        entry.warning = None;
        applied += 1;
    }
    Ok(applied)
}

pub fn relocate_in_place(game: &GameInstallation, rows: &mut [ModEntry]) -> AppResult<usize> {
    let repairs = repair_mod_paths(game, rows);
    if repairs.is_empty() {
        return Ok(0);
    }
    apply_path_repairs(game, rows, &repairs)
}

pub fn apply_single_repair_to_descriptor(
    game: &GameInstallation,
    entry: &ModEntry,
    new_path: &Path,
) -> AppResult<()> {
    let _ = game;
    let Some(descriptor_path) = super::descriptor_path_for(game, entry) else {
        return Ok(());
    };
    let text = fs_util::read_text(&descriptor_path)?;
    let updated = rewrite_descriptor_path(&text, &new_path.to_string_lossy()).ok_or_else(|| {
        crate::contracts::AppError::new(ErrorKind::InvalidData, "描述符缺少 path 行")
    })?;
    if updated == text {
        return Ok(());
    }
    let revision = fs_util::file_revision(&descriptor_path)?;
    fs_util::atomic_write(&descriptor_path, updated.as_bytes(), Some(&revision), true)?;
    Ok(())
}
