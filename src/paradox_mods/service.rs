//! The product adapters for the local playset store and official SDK host.

use super::{
    account::AccountSnapshot,
    sdk::{CloudMod, Sdk, Target},
    source_id,
    sync::{PlaysetEntry, PlaysetSnapshot, SyncBinding},
    sync_store::{Endpoint, SyncBackend},
    Platform,
};
use crate::contracts::{AppError, AppResult, ErrorKind, ModEntry, ModSource, PlaySet, PlaySetMod};
use crate::playsets::PlaySetService;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path};

pub fn numeric_id(value: &str) -> AppResult<i32> {
    value
        .parse::<i32>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "无效的 Paradox 数字 ID"))
}

pub fn client<'a>(root: &'a Path, game: &'a str, account: &'a AccountSnapshot) -> Sdk<'a> {
    Sdk {
        data_root: root,
        game_id: game,
        account_id: &account.user_id,
        session_token: &account.session_token,
    }
}

pub struct PlaysetBackend<'a> {
    pub root: &'a Path,
    pub account: &'a AccountSnapshot,
    pub mods: &'a [ModEntry],
}

impl PlaysetBackend<'_> {
    fn verify(&self, binding: &SyncBinding) -> AppResult<()> {
        if self.account.user_id != binding.account_id {
            return Err(AppError::new(ErrorKind::Permission, "Paradox 账号已改变"));
        }
        Ok(())
    }

    fn local_snapshot(&self, set: &PlaySet) -> PlaysetSnapshot {
        let sources: HashMap<_, _> = self
            .mods
            .iter()
            .filter(|entry| entry.game_id == set.game_id)
            .map(|entry| (entry.id.as_str(), entry.source))
            .collect();
        let mut rows: Vec<_> = set.mods.iter().collect();
        rows.sort_by_key(|row| row.position);
        PlaysetSnapshot {
            entries: rows
                .into_iter()
                .map(|row| {
                    let (platform, id) = match source_id(&row.mod_id) {
                        Some(id) => (Platform::Paradox, id),
                        None if sources.get(row.mod_id.as_str()) == Some(&ModSource::Workshop)
                            || row.mod_id.starts_with("steam:")
                            || row.mod_id.starts_with("workshop:") =>
                        {
                            (Platform::Steam, row.mod_id.as_str())
                        }
                        None => (Platform::Manual, row.mod_id.as_str()),
                    };
                    PlaysetEntry {
                        platform,
                        id: id.to_owned(),
                        enabled: row.enabled,
                    }
                })
                .collect(),
        }
    }
}

impl SyncBackend for PlaysetBackend<'_> {
    fn active_account(&self) -> AppResult<Option<String>> {
        Ok(Some(self.account.user_id.clone()))
    }

    fn local(&mut self, binding: &SyncBinding) -> AppResult<Endpoint> {
        self.verify(binding)?;
        let state = PlaySetService::new(self.root).snapshot()?;
        let set = state
            .playsets
            .iter()
            .find(|set| set.id == binding.local_playset_id && set.game_id == binding.game_id)
            .ok_or_else(|| AppError::new(ErrorKind::NotFound, "本地播放集不存在"))?;
        Ok(Endpoint {
            snapshot: self.local_snapshot(set),
            revision: state
                .revision
                .ok_or_else(|| AppError::new(ErrorKind::Conflict, "无法取得播放集版本"))?,
        })
    }

    fn cloud(&mut self, binding: &SyncBinding) -> AppResult<Endpoint> {
        self.verify(binding)?;
        let sdk = client(self.root, &binding.game_id, self.account);
        let entries = sdk.members(numeric_id(&binding.cloud_playset_id)?)?;
        endpoint(&entries)
    }

    fn write_local(
        &mut self,
        binding: &SyncBinding,
        expected_revision: &str,
        desired: &PlaysetSnapshot,
    ) -> AppResult<()> {
        self.verify(binding)?;
        let service = PlaySetService::new(self.root);
        let mut state = service.snapshot()?;
        if state.revision.as_deref() != Some(expected_revision) {
            return Err(AppError::new(ErrorKind::Conflict, "本地播放集已改变"));
        }
        let set = state
            .playsets
            .iter_mut()
            .find(|set| set.id == binding.local_playset_id && set.game_id == binding.game_id)
            .ok_or_else(|| AppError::new(ErrorKind::NotFound, "本地播放集不存在"))?;
        let original = self.local_snapshot(set);
        let outside = |snapshot: &PlaysetSnapshot| {
            snapshot
                .entries
                .iter()
                .filter(|entry| entry.platform != Platform::Paradox)
                .cloned()
                .collect::<Vec<_>>()
        };
        if outside(&original) != outside(desired) {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "同步不得更改 Steam 或手动 Mod",
            ));
        }
        let ids: HashMap<_, _> = set
            .mods
            .iter()
            .filter_map(|row| source_id(&row.mod_id).map(|id| (id.to_owned(), row.mod_id.clone())))
            .collect();
        set.mods = desired
            .entries
            .iter()
            .enumerate()
            .map(|(position, entry)| {
                let mod_id = if entry.platform == Platform::Paradox {
                    ids.get(&entry.id)
                        .cloned()
                        .unwrap_or_else(|| format!("pdx:{}", entry.id))
                } else {
                    entry.id.clone()
                };
                PlaySetMod {
                    mod_id,
                    position,
                    enabled: entry.enabled,
                }
            })
            .collect();
        set.updated_at = crate::games::fs_util::now_iso();
        service.commit_snapshot(&state)
    }

    fn write_cloud(
        &mut self,
        binding: &SyncBinding,
        expected_revision: &str,
        _desired: &PlaysetSnapshot,
    ) -> AppResult<()> {
        if self.cloud(binding)?.revision != expected_revision {
            return Err(AppError::new(ErrorKind::Conflict, "云端播放集已改变"));
        }
        // The SDK setters take only a set ID, not a conditional revision or
        // transactional patch. Leave cloud conflicts unapplied until a
        // supported guarded write path has been verified.
        Err(AppError::unsupported(
            "当前 SDK 尚未确认支持带版本校验的云端同步写入",
        ))
    }
}

pub fn endpoint(items: &[CloudMod]) -> AppResult<Endpoint> {
    let snapshot = PlaysetSnapshot {
        entries: items
            .iter()
            .map(|item| PlaysetEntry {
                platform: Platform::Paradox,
                id: item.id.to_string(),
                enabled: item.enabled,
            })
            .collect(),
    };
    let bytes = serde_json::to_vec(items)
        .map_err(|_| AppError::new(ErrorKind::InvalidData, "无法读取云端播放集版本"))?;
    Ok(Endpoint {
        snapshot,
        revision: format!("{:x}", Sha256::digest(bytes)),
    })
}

pub fn target_set(value: &str) -> AppResult<Target<'static>> {
    let playset_id = numeric_id(value)?;
    if playset_id <= 1 {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "必须选择明确的云端播放集",
        ));
    }
    Ok(Target {
        playset_id,
        ..Target::default()
    })
}
