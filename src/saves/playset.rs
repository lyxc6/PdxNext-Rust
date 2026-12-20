//! Save-to-playset association.
//!
//! Mod references embedded in a save are matched against the local mod
//! library, compared with a playset and turned into a new local playset. The
//! official launcher database is never opened here: the page only reads the
//! product-owned playsets through [`PlaySetService`].

use super::container::{SaveModEntry, SaveModList};
use crate::contracts::{AppError, AppResult, ErrorKind, GameInstallation, ModEntry, PlaySet};
use crate::playsets::PlaySetService;
use std::collections::HashSet;
use std::path::Path;

/// One save mod reference after matching it against the local library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveModMatch {
    pub reference: String,
    pub name: Option<String>,
    pub save_version: Option<String>,
    pub installed_version: Option<String>,
    pub mod_id: Option<String>,
    pub display_name: String,
    pub unresolved_reason: Option<String>,
}

impl SaveModMatch {
    pub fn is_resolved(&self) -> bool {
        self.mod_id.is_some()
    }
}

/// A mod that a playset enables, kept for the "extra" side of a comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaysetModView {
    pub mod_id: String,
    pub name: String,
    pub version: String,
    pub position: usize,
}

/// Difference between the mods a save was made with and one playset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavePlaysetComparison {
    /// Whether the save exposed a mod list at all.
    pub known: bool,
    pub unknown_reason: Option<String>,
    pub save_source: String,
    pub playset_id: Option<String>,
    pub playset_name: Option<String>,
    /// Save mods that the playset enables.
    pub matched: Vec<SaveModMatch>,
    /// Save mods the playset does not enable.
    pub missing: Vec<SaveModMatch>,
    /// Playset mods the save does not mention.
    pub extra: Vec<PlaysetModView>,
    /// Save mods that are not in the local library, so they cannot be judged.
    pub unresolved: Vec<SaveModMatch>,
    pub order_mismatch: bool,
    pub order_note: Option<String>,
    pub version_notes: Vec<String>,
}

impl SavePlaysetComparison {
    pub fn has_differences(&self) -> bool {
        !self.missing.is_empty()
            || !self.extra.is_empty()
            || !self.unresolved.is_empty()
            || self.order_mismatch
            || !self.version_notes.is_empty()
    }
}

/// Outcome of creating a playset from one save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatePlaysetFromSave {
    pub playset: PlaySet,
    pub added: usize,
    pub unresolved: Vec<String>,
}

/// Resolve raw save references against the scanned mod library.
///
/// References are deduplicated in save order. A reference that matches the
/// same mod twice (for example a path followed by its display name) keeps the
/// first entry only.
pub fn resolve_save_mods(library: &[ModEntry], save_mods: &[SaveModEntry]) -> Vec<SaveModMatch> {
    let mut seen_references = HashSet::new();
    let mut seen_mods = HashSet::new();
    let mut matches = Vec::new();
    for entry in save_mods {
        let reference_key = normalize_reference(&entry.reference);
        if reference_key.is_empty() || !seen_references.insert(reference_key) {
            continue;
        }
        let found = resolve_one(library, entry);
        if let Some(found) = found {
            if !seen_mods.insert(normalize_reference(&found.id)) {
                continue;
            }
        }
        matches.push(match found {
            Some(found) => SaveModMatch {
                reference: entry.reference.clone(),
                name: entry.name.clone(),
                save_version: entry.version.clone(),
                installed_version: non_empty(&found.version),
                mod_id: Some(found.id.clone()),
                display_name: if found.name.trim().is_empty() {
                    found.id.clone()
                } else {
                    found.name.clone()
                },
                unresolved_reason: None,
            },
            None => SaveModMatch {
                reference: entry.reference.clone(),
                name: entry.name.clone(),
                save_version: entry.version.clone(),
                installed_version: None,
                mod_id: None,
                display_name: entry
                    .name
                    .clone()
                    .unwrap_or_else(|| entry.reference.clone()),
                unresolved_reason: Some("本地 Mod 库没有匹配项".to_string()),
            },
        });
    }
    matches
}

/// Compare a save's mod list with one playset.
///
/// When the save does not expose mods, the result is `known = false` and no
/// missing or extra mods are claimed. When no playset is selected, resolved
/// mods are listed without a diff.
pub fn compare_with_playset(
    game: &GameInstallation,
    library: &[ModEntry],
    playset: Option<&PlaySet>,
    save_mods: &SaveModList,
    save_game_version: &str,
) -> SavePlaysetComparison {
    let mut comparison = SavePlaysetComparison {
        known: save_mods.is_known(),
        unknown_reason: match save_mods {
            SaveModList::Unknown { reason } => Some(reason.clone()),
            SaveModList::Known { .. } => None,
        },
        save_source: match save_mods {
            SaveModList::Known { source, .. } => source.clone(),
            SaveModList::Unknown { .. } => String::new(),
        },
        playset_id: playset.map(|playset| playset.id.clone()),
        playset_name: playset.map(|playset| playset.name.clone()),
        matched: Vec::new(),
        missing: Vec::new(),
        extra: Vec::new(),
        unresolved: Vec::new(),
        order_mismatch: false,
        order_note: None,
        version_notes: Vec::new(),
    };
    if let Some(note) = game_version_note(game, save_game_version) {
        comparison.version_notes.push(note);
    }
    let Some(save_mods) = save_mods.mods() else {
        return comparison;
    };
    let resolved = resolve_save_mods(library, save_mods);
    comparison.unresolved = resolved
        .iter()
        .filter(|item| !item.is_resolved())
        .cloned()
        .collect();
    for item in &resolved {
        if let (Some(save_version), Some(installed)) =
            (item.save_version.as_deref(), item.installed_version.as_deref())
        {
            if normalize_version(save_version) != normalize_version(installed) {
                comparison.version_notes.push(format!(
                    "{}：存档 {}，本地 {}",
                    item.display_name, save_version, installed
                ));
            }
        }
    }
    let Some(playset) = playset else {
        comparison.matched = resolved.into_iter().filter(|item| item.is_resolved()).collect();
        return comparison;
    };

    let mut playset_mods: Vec<&crate::contracts::PlaySetMod> =
        playset.mods.iter().filter(|item| item.enabled).collect();
    playset_mods.sort_by_key(|item| item.position);
    let playset_ids: Vec<String> = playset_mods
        .iter()
        .map(|item| item.mod_id.clone())
        .collect();
    let playset_set: HashSet<String> = playset_ids
        .iter()
        .map(|id| normalize_reference(id))
        .collect();
    let resolved_ids: HashSet<String> = resolved
        .iter()
        .filter_map(|item| item.mod_id.as_deref())
        .map(normalize_reference)
        .collect();
    // A save can name a mod the local library no longer has. The raw
    // reference is still evidence that the save used it, so a playset row
    // with the same id must not be reported as "extra".
    let save_reference_ids: HashSet<String> = save_mods
        .iter()
        .map(|entry| normalize_reference(&entry.reference))
        .filter(|reference| !reference.is_empty())
        .collect();
    let save_workshop_ids: HashSet<String> = save_mods
        .iter()
        .filter_map(|entry| workshop_digits(&normalize_reference(&entry.reference)))
        .collect();
    let reference_in_save = |mod_id: &str| {
        let key = normalize_reference(mod_id);
        save_reference_ids.contains(&key)
            || workshop_digits(&key).is_some_and(|digits| save_workshop_ids.contains(&digits))
    };

    for item in resolved {
        let in_playset = item
            .mod_id
            .as_deref()
            .map(|id| playset_set.contains(&normalize_reference(id)))
            .unwrap_or(false);
        if item.mod_id.is_some() {
            if in_playset {
                comparison.matched.push(item);
            } else {
                comparison.missing.push(item);
            }
        }
    }
    for (position, mod_id) in playset_ids.iter().enumerate() {
        let key = normalize_reference(mod_id);
        if resolved_ids.contains(&key) || reference_in_save(mod_id) {
            continue;
        }
        let entry = library
            .iter()
            .find(|entry| entry.id.eq_ignore_ascii_case(mod_id));
        comparison.extra.push(PlaysetModView {
            mod_id: mod_id.clone(),
            name: entry
                .map(|entry| entry.name.clone())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| mod_id.clone()),
            version: entry.map(|entry| entry.version.clone()).unwrap_or_default(),
            position,
        });
    }

    let common: HashSet<String> = resolved_ids.intersection(&playset_set).cloned().collect();
    let save_order: Vec<String> = comparison
        .matched
        .iter()
        .filter_map(|item| item.mod_id.as_deref())
        .map(normalize_reference)
        .filter(|id| common.contains(id))
        .collect();
    let playset_order: Vec<String> = playset_ids
        .iter()
        .map(|id| normalize_reference(id))
        .filter(|id| common.contains(id))
        .collect();
    if save_order != playset_order {
        comparison.order_mismatch = true;
        comparison.order_note = Some(format!(
            "存档：{}；播放集：{}",
            order_names(&save_order, library),
            order_names(&playset_order, library),
        ));
    }
    comparison
}

/// Create a playset that mirrors a save's mod list.
pub fn create_playset_from_save(
    service: &PlaySetService,
    game: &GameInstallation,
    save_name: &str,
    library: &[ModEntry],
    save_mods: &SaveModList,
) -> AppResult<CreatePlaysetFromSave> {
    let mods = save_mods.mods().ok_or_else(|| {
        AppError::new(
            ErrorKind::InvalidData,
            "存档没有提供 Mod 列表，无法创建播放集",
        )
    })?;
    let resolved = resolve_save_mods(library, mods);
    let mod_ids: Vec<String> = resolved
        .iter()
        .filter_map(|item| item.mod_id.clone())
        .collect();
    let unresolved: Vec<String> = resolved
        .iter()
        .filter(|item| !item.is_resolved())
        .map(|item| item.reference.clone())
        .collect();
    if mod_ids.is_empty() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            "存档里的 Mod 在本地库中没有匹配项",
        ));
    }
    let base = playset_name_for_save(save_name);
    let snapshot = service.snapshot()?;
    let existing: Vec<PlaySet> = snapshot
        .playsets
        .iter()
        .filter(|playset| playset.game_id.eq_ignore_ascii_case(&game.id))
        .cloned()
        .collect();
    let name = unique_playset_name(&existing, &base);
    let created = PlaySet {
        id: crate::games::fs_util::new_uuid(),
        game_id: game.id.clone(),
        name,
        active: false,
        mods: mod_ids
            .iter()
            .enumerate()
            .map(|(position, mod_id)| crate::contracts::PlaySetMod {
                mod_id: mod_id.clone(),
                enabled: true,
                position,
            })
            .collect(),
        disabled_dlcs: Vec::new(),
        updated_at: crate::games::fs_util::now_iso(),
    };
    let mut playsets = snapshot.playsets;
    playsets.push(created.clone());
    service.commit_snapshot(&crate::playsets::PlaySetSnapshot {
        revision: snapshot.revision,
        playsets,
    })?;
    Ok(CreatePlaysetFromSave {
        playset: created,
        added: mod_ids.len(),
        unresolved,
    })
}

fn resolve_one<'a>(library: &'a [ModEntry], entry: &SaveModEntry) -> Option<&'a ModEntry> {
    let reference = normalize_reference(&entry.reference);
    if reference.is_empty() {
        return None;
    }
    for candidate in library {
        if normalize_reference(&candidate.id) == reference {
            return Some(candidate);
        }
    }
    if let Some(digits) = workshop_digits(&reference) {
        for candidate in library {
            if let Some(workshop) = candidate.workshop_id.as_deref() {
                if normalize_reference(workshop) == digits {
                    return Some(candidate);
                }
            }
        }
    }
    let leaf = reference.rsplit('/').next().unwrap_or("");
    if !leaf.is_empty() {
        for candidate in library {
            if normalize_reference(&candidate.id)
                .rsplit('/')
                .next()
                == Some(leaf)
            {
                return Some(candidate);
            }
            for path in [candidate.path.as_ref(), candidate.archive_path.as_ref()]
                .into_iter()
                .flatten()
            {
                if let Some(name) = path.file_name() {
                    if name.to_string_lossy().to_ascii_lowercase() == leaf {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    let wanted_name = entry
        .name
        .as_deref()
        .map(normalize_reference)
        .filter(|name| !name.is_empty());
    if let Some(wanted_name) = wanted_name {
        for candidate in library {
            if normalize_reference(&candidate.name) == wanted_name {
                return Some(candidate);
            }
        }
    }
    for candidate in library {
        if normalize_reference(&candidate.name) == reference {
            return Some(candidate);
        }
    }
    None
}

fn normalize_reference(value: &str) -> String {
    value
        .trim()
        .trim_matches('"')
        .replace('\\', "/")
        .to_ascii_lowercase()
}

/// The longest digit run that looks like a Steam workshop id.
fn workshop_digits(reference: &str) -> Option<String> {
    let mut best = String::new();
    let mut current = String::new();
    for ch in reference.chars() {
        if ch.is_ascii_digit() {
            current.push(ch);
        } else {
            if current.len() > best.len() {
                best = std::mem::take(&mut current);
            } else {
                current.clear();
            }
        }
    }
    if current.len() > best.len() {
        best = current;
    }
    (best.len() >= 6).then_some(best)
}

fn non_empty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn normalize_version(value: &str) -> String {
    value
        .trim()
        .trim_start_matches(|ch| ch == 'v' || ch == 'V')
        .to_ascii_lowercase()
}

fn game_version_note(game: &GameInstallation, save_version: &str) -> Option<String> {
    let save_version = save_version.trim();
    let installed = game.version.trim();
    if save_version.is_empty() || installed.is_empty() {
        return None;
    }
    if normalize_version(save_version) == normalize_version(installed) {
        return None;
    }
    Some(format!(
        "游戏版本：存档 {save_version}，当前 {installed}"
    ))
}

fn order_names(order: &[String], library: &[ModEntry]) -> String {
    if order.is_empty() {
        return "—".to_string();
    }
    order
        .iter()
        .map(|id| {
            library
                .iter()
                .find(|entry| entry.id.eq_ignore_ascii_case(id.as_str()))
                .map(|entry| entry.name.clone())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| id.clone())
        })
        .collect::<Vec<_>>()
        .join(" → ")
}

fn playset_name_for_save(save_name: &str) -> String {
    let stem = Path::new(save_name)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| save_name.to_string());
    let stem = stem.trim();
    if stem.is_empty() {
        "存档播放集".to_string()
    } else {
        stem.to_string()
    }
}

fn unique_playset_name(existing: &[PlaySet], base: &str) -> String {
    let taken = |name: &str| {
        existing
            .iter()
            .any(|playset| playset.name.eq_ignore_ascii_case(name))
    };
    if !taken(base) {
        return base.to_string();
    }
    for number in 2..=9999 {
        let candidate = format!("{base} ({number})");
        if !taken(&candidate) {
            return candidate;
        }
    }
    format!("{base} (存档)")
}
