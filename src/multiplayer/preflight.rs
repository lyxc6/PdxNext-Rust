//! Environment consistency preflight: export and compare two local manifests.
//!
//! The JSON format is intentionally stable and human-editable so a host can
//! paste it into a chat message and a guest can compare it locally with their
//! own game version, DLC state, active playset name and ordered mod list.

use crate::contracts::{AppResult, DlcEntry, GameInstallation, PlaySet};
use crate::dlc;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MANIFEST_FORMAT: &str = "pdxnext.multiplayer.preflight.v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestDlc {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub owned: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestMod {
    pub mod_id: String,
    pub name: String,
    pub enabled: bool,
    pub position: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightManifest {
    pub format: String,
    pub generated_at: String,
    pub game_id: String,
    pub game_name: String,
    pub game_version: String,
    pub raw_version: String,
    pub format_version: String,
    pub playset_name: Option<String>,
    pub dlc: Vec<ManifestDlc>,
    pub mods: Vec<ManifestMod>,
}

impl PreflightManifest {
    pub fn dlc_map(&self) -> BTreeMap<String, &ManifestDlc> {
        self.dlc
            .iter()
            .map(|entry| (dlc_identity(&entry.id), entry))
            .collect()
    }

    pub fn mod_map(&self) -> BTreeMap<String, &ManifestMod> {
        self.mods
            .iter()
            .map(|entry| (entry.mod_id.trim().to_ascii_lowercase(), entry))
            .collect()
    }
}

/// Normalize DLC identities so `%pops_id%`, `dlc007` and `dlc007.dlc` compare
/// consistently across two installations.
fn dlc_identity(id: &str) -> String {
    let mut key = id
        .trim()
        .trim_matches('%')
        .to_ascii_lowercase();
    if let Some(name) = key.rsplit('/').next() {
        if let Some(name) = name.rsplit('\\').next() {
            key = name.to_string();
        }
    }
    if let Some(stem) = key
        .strip_suffix(".dlc.json")
        .or_else(|| key.strip_suffix(".dlc"))
    {
        key = stem.to_string();
    }
    key
}

/// Build a manifest from already scanned game, DLC and playset data.
pub fn build_manifest(
    game: &GameInstallation,
    dlc_entries: &[DlcEntry],
    active_playset: Option<&PlaySet>,
    mod_names: &BTreeMap<String, String>,
) -> PreflightManifest {
    let mut dlc: Vec<ManifestDlc> = dlc_entries
        .iter()
        .map(|entry| ManifestDlc {
            id: if entry.pops_id.trim().is_empty() {
                dlc_identity(&entry.id)
            } else {
                dlc_identity(&entry.pops_id)
            },
            name: entry.name.clone(),
            enabled: entry.enabled,
            owned: entry.owned,
        })
        .collect();
    dlc.sort_by(|left, right| left.id.cmp(&right.id));
    dlc.dedup_by(|left, right| left.id == right.id);

    let mut mods = Vec::new();
    if let Some(playset) = active_playset {
        for item in &playset.mods {
            let key = item.mod_id.trim().to_ascii_lowercase();
            mods.push(ManifestMod {
                name: mod_names
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| item.mod_id.clone()),
                mod_id: item.mod_id.clone(),
                enabled: item.enabled,
                position: item.position,
            });
        }
        mods.sort_by_key(|entry| entry.position);
    }

    PreflightManifest {
        format: MANIFEST_FORMAT.to_string(),
        generated_at: crate::games::fs_util::now_iso(),
        game_id: game.id.clone(),
        game_name: game.display_name.clone(),
        game_version: game.version.clone(),
        raw_version: game.raw_version.clone(),
        format_version: game.format_version.clone(),
        playset_name: active_playset.map(|set| set.name.clone()),
        dlc,
        mods,
    }
}

/// Build a manifest directly from the current installation, scanning DLC and
/// playsets from disk. Read-only: never changes game files.
pub fn build_manifest_from_disk(
    game: &GameInstallation,
    data_root: &std::path::Path,
) -> AppResult<PreflightManifest> {
    let dlc_entries = dlc::scan_dlc(game).unwrap_or_default();
    let playsets = crate::playsets::PlaySetService::new(data_root).list_for_game(&game.id)?;
    let active = playsets.into_iter().find(|set| set.active);
    let mods = crate::mods::scan_mods(game, &[])
        .unwrap_or_default()
        .into_iter()
        .map(|entry| (entry.id.to_ascii_lowercase(), entry.name))
        .collect();
    Ok(build_manifest(game, &dlc_entries, active.as_ref(), &mods))
}

pub fn manifest_to_json(manifest: &PreflightManifest) -> AppResult<String> {
    serde_json::to_string_pretty(manifest)
        .map_err(|error| crate::contracts::AppError::io("序列化联机清单", error))
}

pub fn parse_manifest(text: &str) -> AppResult<PreflightManifest> {
    let trimmed = text.trim().trim_start_matches('\u{feff}');
    serde_json::from_str(trimmed).map_err(|error| {
        crate::contracts::AppError::new(
            crate::contracts::ErrorKind::InvalidData,
            format!("联机清单 JSON 解析失败: {error}"),
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffCategory {
    Game,
    Version,
    Dlc,
    Playset,
    Mod,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffStatus {
    Match,
    Mismatch,
    MissingLocal,
    MissingPeer,
}

impl DiffStatus {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Match => "一致",
            Self::Mismatch => "差异",
            Self::MissingLocal => "本机缺失",
            Self::MissingPeer => "对方缺失",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::Match => "Match",
            Self::Mismatch => "Mismatch",
            Self::MissingLocal => "Missing locally",
            Self::MissingPeer => "Missing on peer",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffItem {
    pub category: DiffCategory,
    pub name: String,
    pub local: String,
    pub peer: String,
    pub status: DiffStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestDiffSummary {
    pub matches: usize,
    pub mismatches: usize,
    pub missing_local: usize,
    pub missing_peer: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestDiff {
    pub items: Vec<DiffItem>,
    pub summary: ManifestDiffSummary,
}

impl ManifestDiff {
    pub fn is_consistent(&self) -> bool {
        self.summary.mismatches == 0
            && self.summary.missing_local == 0
            && self.summary.missing_peer == 0
    }
}

/// Compare `local` against `peer`. Enabled DLC set, playset name and ordered
/// enabled mod ids are included; disabled entries are shown only when their
/// presence differs so the list stays aligned with what the game loads.
pub fn diff_manifests(local: &PreflightManifest, peer: &PreflightManifest) -> ManifestDiff {
    let mut items = Vec::new();
    let same_game = local.game_id.eq_ignore_ascii_case(&peer.game_id);
    items.push(DiffItem {
        category: DiffCategory::Game,
        name: "Game".to_string(),
        local: local.game_name.clone(),
        peer: peer.game_name.clone(),
        status: if same_game {
            DiffStatus::Match
        } else {
            DiffStatus::Mismatch
        },
    });
    let version_equal = !local.game_version.trim().is_empty()
        && local.game_version.trim() == peer.game_version.trim();
    items.push(DiffItem {
        category: DiffCategory::Version,
        name: "Version".to_string(),
        local: if local.game_version.trim().is_empty() {
            local.raw_version.clone()
        } else {
            local.game_version.clone()
        },
        peer: if peer.game_version.trim().is_empty() {
            peer.raw_version.clone()
        } else {
            peer.game_version.clone()
        },
        status: if version_equal {
            DiffStatus::Match
        } else {
            DiffStatus::Mismatch
        },
    });

    let local_dlc = local.dlc_map();
    let peer_dlc = peer.dlc_map();
    let mut dlc_keys: Vec<&String> = local_dlc.keys().chain(peer_dlc.keys()).collect();
    dlc_keys.sort();
    dlc_keys.dedup();
    for key in dlc_keys {
        let lhs = local_dlc.get(key);
        let rhs = peer_dlc.get(key);
        let name = lhs
            .map(|entry| entry.name.as_str())
            .or_else(|| rhs.map(|entry| entry.name.as_str()))
            .unwrap_or(key)
            .to_string();
        let status = match (lhs, rhs) {
            (Some(a), Some(b)) if a.enabled == b.enabled => DiffStatus::Match,
            (Some(_), Some(_)) => DiffStatus::Mismatch,
            (Some(_), None) => DiffStatus::MissingPeer,
            (None, Some(_)) => DiffStatus::MissingLocal,
            (None, None) => continue,
        };
        let state = |entry: Option<&&ManifestDlc>| match entry {
            Some(dlc) if dlc.enabled => "启用".to_string(),
            Some(_) => "停用".to_string(),
            None => "—".to_string(),
        };
        items.push(DiffItem {
            category: DiffCategory::Dlc,
            name,
            local: state(lhs),
            peer: state(rhs),
            status,
        });
    }

    let playset_match = local.playset_name.as_deref().unwrap_or("") == peer.playset_name.as_deref().unwrap_or("");
    items.push(DiffItem {
        category: DiffCategory::Playset,
        name: "Playset".to_string(),
        local: local.playset_name.clone().unwrap_or_default(),
        peer: peer.playset_name.clone().unwrap_or_default(),
        status: if playset_match {
            DiffStatus::Match
        } else {
            DiffStatus::Mismatch
        },
    });

    let local_mods = local.mod_map();
    let peer_mods = peer.mod_map();
    let mut mod_keys: Vec<String> = local_mods
        .keys()
        .chain(peer_mods.keys())
        .cloned()
        .collect();
    mod_keys.sort();
    mod_keys.dedup();
    for key in mod_keys {
        let lhs = local_mods.get(&key);
        let rhs = peer_mods.get(&key);
        let name = lhs
            .map(|entry| entry.name.as_str())
            .or_else(|| rhs.map(|entry| entry.name.as_str()))
            .unwrap_or(&key)
            .to_string();
        let status = match (lhs, rhs) {
            (Some(a), Some(b)) if a.enabled == b.enabled && a.position == b.position => {
                DiffStatus::Match
            }
            (Some(_), Some(_)) => DiffStatus::Mismatch,
            (Some(_), None) => DiffStatus::MissingPeer,
            (None, Some(_)) => DiffStatus::MissingLocal,
            (None, None) => continue,
        };
        let state = |entry: Option<&&ManifestMod>| match entry {
            Some(m) => format!("#{} {}", m.position + 1, if m.enabled { "启用" } else { "停用" }),
            None => "—".to_string(),
        };
        items.push(DiffItem {
            category: DiffCategory::Mod,
            name,
            local: state(lhs),
            peer: state(rhs),
            status,
        });
    }

    let mut summary = ManifestDiffSummary {
        matches: 0,
        mismatches: 0,
        missing_local: 0,
        missing_peer: 0,
    };
    for item in &items {
        match item.status {
            DiffStatus::Match => summary.matches += 1,
            DiffStatus::Mismatch => summary.mismatches += 1,
            DiffStatus::MissingLocal => summary.missing_local += 1,
            DiffStatus::MissingPeer => summary.missing_peer += 1,
        }
    }
    ManifestDiff { items, summary }
}
