//! Plan B local Mod-library domain: playset membership lookup and
//! transactional append.
//!
//! This module only edits local playset membership. It never activates a
//! playset, never writes a game load file and never changes a game's
//! configuration. A disabled member is still a member.

use std::collections::HashSet;

use crate::contracts::{AppError, AppResult, ErrorKind, PlaySet, PlaySetMod};
use crate::games::fs_util;

use super::PlaySetService;

/// One local playset that contains a Mod.
///
/// Membership ignores `enabled`: a disabled Mod is still joined to the set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaysetMembership {
    pub game_id: String,
    pub playset_id: String,
    pub playset_name: String,
    pub active: bool,
    /// Enabled flag of the member inside the set.
    pub enabled: bool,
    /// Stored load-order position of the member inside the set.
    pub position: usize,
}

/// Result of appending Mods to one explicit local playset.
///
/// The request is a set: repeated ids are collapsed before any lookup. Ids
/// that are already members (enabled or disabled) are reported but never
/// rewritten, so their order, UUID and enabled flag stay untouched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppendModsOutcome {
    /// The playset after the append (unchanged when everything was present).
    pub playset: PlaySet,
    /// Normalized ids appended, in first-request order.
    pub added: Vec<String>,
    /// Normalized ids already present, in first-request order.
    pub already_present: Vec<String>,
    /// Request entries dropped because they repeated an earlier entry.
    pub duplicates_ignored: usize,
    /// True when the store was not written at all.
    pub no_op: bool,
}

impl AppendModsOutcome {
    /// Number of members the Mod library would show as already joined.
    pub fn existing(&self) -> usize {
        self.already_present.len()
    }
}

/// The stable identity used by the Mod library and playset domain.
///
/// The Mod library's stable key is the local Mod id. Comparison is
/// case-insensitive and ignores surrounding whitespace, matching the playset
/// store's uniqueness rules.
pub fn stable_mod_key(mod_id: &str) -> String {
    mod_id.trim().to_ascii_lowercase()
}

impl PlaySetService {
    /// Every local playset of `game_id` that contains `stable_mod_id`.
    ///
    /// The result keeps the playset load order. A disabled member is included;
    /// [`PlaysetMembership::enabled`] reports its flag. An empty identity is a
    /// caller error, never a wildcard.
    pub fn playset_memberships_for_mod(
        &self,
        game_id: &str,
        stable_mod_id: &str,
    ) -> AppResult<Vec<PlaysetMembership>> {
        let game_id = game_id.trim();
        if game_id.is_empty() {
            return Err(AppError::new(ErrorKind::InvalidData, "游戏 id 不能为空"));
        }
        let key = stable_mod_key(stable_mod_id);
        if key.is_empty() {
            return Err(AppError::new(ErrorKind::InvalidData, "Mod 身份不能为空"));
        }
        let mut memberships = Vec::new();
        for playset in self.list_for_game(game_id)? {
            if let Some(item) = playset
                .mods
                .iter()
                .find(|item| stable_mod_key(&item.mod_id) == key)
            {
                memberships.push(PlaysetMembership {
                    game_id: playset.game_id.clone(),
                    playset_id: playset.id.clone(),
                    playset_name: playset.name.clone(),
                    active: playset.active,
                    enabled: item.enabled,
                    position: item.position,
                });
            }
        }
        Ok(memberships)
    }

    /// Append one Mod to an explicit local playset.
    pub fn append_mod_to_playset(
        &self,
        game_id: &str,
        playset_id: &str,
        stable_mod_id: &str,
    ) -> AppResult<AppendModsOutcome> {
        let ids = [stable_mod_id.to_string()];
        self.append_mods_to_playset(game_id, playset_id, &ids)
    }

    /// Append a batch of Mods to one explicit local playset in a single
    /// transaction.
    ///
    /// - The target must belong to `game_id`; otherwise `NotFound`.
    /// - The batch is de-duplicated first (case-insensitive).
    /// - Existing members, including disabled ones, are never rewritten.
    /// - New members are appended after the existing order and enabled.
    /// - The playset is not activated and no load file is written.
    pub fn append_mods_to_playset(
        &self,
        game_id: &str,
        playset_id: &str,
        stable_mod_ids: &[String],
    ) -> AppResult<AppendModsOutcome> {
        let game_id = game_id.trim().to_string();
        if game_id.is_empty() {
            return Err(AppError::new(ErrorKind::InvalidData, "游戏 id 不能为空"));
        }
        let playset_id = playset_id.trim().to_string();
        let mut outcome = None;
        self.mutate(None, |playsets| {
            let index = playsets
                .iter()
                .position(|playset| {
                    playset.id.eq_ignore_ascii_case(&playset_id)
                        && playset.game_id.eq_ignore_ascii_case(&game_id)
                })
                .ok_or_else(|| {
                    AppError::new(
                        ErrorKind::NotFound,
                        format!("找不到播放集: {playset_id}（游戏 {game_id}）"),
                    )
                })?;
            let playset = &mut playsets[index];
            let mut requested: HashSet<String> = HashSet::new();
            let mut member_keys: HashSet<String> = playset
                .mods
                .iter()
                .map(|item| stable_mod_key(&item.mod_id))
                .collect();
            let mut added = Vec::new();
            let mut already_present = Vec::new();
            let mut duplicates_ignored = 0usize;
            for raw in stable_mod_ids {
                let key = stable_mod_key(raw);
                if key.is_empty() {
                    continue;
                }
                if !requested.insert(key.clone()) {
                    duplicates_ignored += 1;
                    continue;
                }
                if member_keys.contains(&key) {
                    already_present.push(key);
                    continue;
                }
                let position = playset.mods.len();
                playset.mods.push(PlaySetMod {
                    mod_id: raw.trim().to_string(),
                    enabled: true,
                    position,
                });
                member_keys.insert(key.clone());
                added.push(key);
            }
            let changed = !added.is_empty();
            if changed {
                super::renumber(&mut playset.mods);
                playset.updated_at = fs_util::now_iso();
            }
            outcome = Some(AppendModsOutcome {
                playset: playset.clone(),
                added,
                already_present,
                duplicates_ignored,
                no_op: !changed,
            });
            Ok(())
        })?;
        Ok(outcome.expect("append closure sets result"))
    }
}