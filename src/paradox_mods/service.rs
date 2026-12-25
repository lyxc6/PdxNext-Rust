//! The product adapters for the local playset store and official SDK host.

use super::{
    account::AccountSnapshot,
    sdk::{self, CloudMod, Sdk, Target, UploadMember, UploadReceipt},
    source_id,
    sync::{PlaysetEntry, PlaysetSnapshot, SyncBinding},
    sync_store::{
        Endpoint, StoredUpload, StoredUploadItem, SyncBackend, SyncStore, UploadState,
    },
    Platform,
};
use crate::contracts::{AppError, AppResult, ErrorKind, ModEntry, ModSource, PlaySet, PlaySetMod};
use crate::playsets::PlaySetService;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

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
    if playset_id <= 0 {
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UploadSkipReason {
    NotParadox,
    InvalidId,
    Duplicate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadPreviewItem {
    pub id: i32,
    pub name: String,
    pub enabled: bool,
    pub order: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadSkipped {
    pub name: String,
    pub reason: UploadSkipReason,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadPreview {
    pub cloud_name: String,
    pub staging_name: String,
    pub items: Vec<UploadPreviewItem>,
    pub skipped: Vec<UploadSkipped>,
}

pub fn upload_preview(
    _root: &Path,
    set: &PlaySet,
    cached_names: &HashMap<String, String>,
) -> AppResult<UploadPreview> {
    if set.game_id != "cities_skylines_2" {
        return Err(AppError::unsupported("当前仅验证了 CS2 的 Paradox 云端播放集上传"));
    }
    if set.mods.len() > 1000 {
        return Err(AppError::unsupported(
            "播放集超过单个 Paradox 云端播放集 1000 个成员的已验证上限",
        ));
    }
    let cloud_name = upload_name(&set.name);
    let mut rows: Vec<_> = set.mods.iter().collect();
    rows.sort_by_key(|row| row.position);
    let mut items = Vec::new();
    let mut skipped = Vec::new();
    let mut seen = HashMap::new();
    for row in rows {
        let label = cached_names
            .get(row.mod_id.trim_start_matches("pdx:"))
            .cloned()
            .unwrap_or_else(|| format!("Paradox Mod #{}", row.mod_id));
        let Some(raw) = source_id(&row.mod_id) else {
            skipped.push(UploadSkipped {
                name: label,
                reason: UploadSkipReason::NotParadox,
            });
            continue;
        };
        let Ok(id) = numeric_id(raw) else {
            skipped.push(UploadSkipped {
                name: label,
                reason: UploadSkipReason::InvalidId,
            });
            continue;
        };
        if seen.insert(id, ()).is_some() {
            skipped.push(UploadSkipped {
                name: label,
                reason: UploadSkipReason::Duplicate,
            });
            continue;
        }
        let order = items.len() as i32;
        items.push(UploadPreviewItem {
            id,
            name: label,
            enabled: row.enabled,
            order,
        });
    }
    Ok(UploadPreview {
        cloud_name,
        staging_name: format!(
            "PdxNext staging {}",
            upload_nonce()
        ),
        items,
        skipped,
    })
}

pub fn upload_name(name: &str) -> String {
    let prefix: String = name.chars()
        .filter(|ch| !ch.is_control())
        .take(40)
        .collect();
    format!("{} (PdxNext)", prefix.trim_end())
}

pub fn upload_nonce() -> String {
    let mut bytes = [0u8; 16];
    fill_random(&mut bytes).expect("Windows system random unavailable for upload staging");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(windows)]
fn fill_random(output: &mut [u8; 16]) -> std::io::Result<()> {
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(
            algorithm: *mut std::ffi::c_void,
            buffer: *mut u8,
            length: u32,
            flags: u32,
        ) -> i32;
    }
    const SYSTEM_PREFERRED_RNG: u32 = 2;
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            output.as_mut_ptr(),
            output.len() as u32,
            SYSTEM_PREFERRED_RNG,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(std::io::Error::other(format!("BCryptGenRandom: {status:#010x}")))
    }
}

#[cfg(not(windows))]
fn fill_random(output: &mut [u8; 16]) -> std::io::Result<()> {
    use std::io::Read as _;
    std::fs::File::open("/dev/urandom")?.read_exact(output)
}

pub fn upload_members(preview: &UploadPreview) -> Vec<UploadMember> {
    preview
        .items
        .iter()
        .map(|item| UploadMember {
            id: item.id,
            enabled: item.enabled,
            order: item.order,
        })
        .collect()
}

pub fn upload_target(
    sdk: &Sdk<'_>,
    preview: &UploadPreview,
    staging_name: &str,
    cloud_id: Option<i32>,
    allow_create: bool,
) -> AppResult<UploadReceipt> {
    let expected: BTreeMap<i32, (bool, i32)> = preview
        .items
        .iter()
        .map(|item| (item.id, (item.enabled, item.order + 1)))
        .collect();
    let receipt = sdk.apply_upload(
        staging_name,
        &preview.cloud_name,
        cloud_id,
        allow_create,
        &upload_members(preview),
    )?;
    if !receipt.complete {
        return Ok(receipt);
    }
    let matches = receipt.complete
        && receipt.members.len() == preview.items.len()
        && receipt.members.iter().all(|member| {
            expected.get(&member.id) == Some(&(member.enabled, member.order))
        })
        && receipt.members.iter().map(|member| member.id).collect::<std::collections::BTreeSet<_>>()
            == expected.keys().copied().collect::<std::collections::BTreeSet<_>>();
    if !matches {
        return Err(AppError::new(
            ErrorKind::Conflict,
            format!(
                "云端目标 #{id} 写入后读回尚未与预览一致。{issue}",
                id = receipt.id,
                issue = receipt.issue.as_deref().unwrap_or("可重试核对，不会新建第二个云端播放集。")
            ),
        ));
    }
    Ok(receipt)
}

pub fn upload_staging_name_valid(name: &str) -> bool {
    name.strip_prefix("PdxNext staging ")
        .is_some_and(|suffix| {
            suffix.len() == 32
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

pub fn start_upload(
    root: &Path,
    set: &PlaySet,
    account: &AccountSnapshot,
    cached_names: &HashMap<String, String>,
    presented: &UploadPreview,
) -> AppResult<(StoredUpload, UploadReceipt)> {
    let mut preview = upload_preview(root, set, cached_names)?;
    // The staging token belongs to the user-confirmed preview. Copy it into
    // the fresh preview so equality checks local membership/order without
    // manufacturing a new token on every confirm click.
    preview.staging_name.clone_from(&presented.staging_name);
    if preview != *presented {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "本地播放集已改变，请重新打开上传预览。",
        ));
    }
    if preview.items.is_empty() {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "本地播放集没有可上传的 Paradox Mod，尚未创建云端播放集",
        ));
    }
    let mut store = SyncStore::open(root)?;
    let mut stored = store.upload(&account.user_id, &set.game_id, &set.id).cloned();
    let allow_create = stored.is_none();
    if store
        .upload(&account.user_id, &set.game_id, &set.id)
        .is_some_and(|saved| saved.state == UploadState::Complete)
    {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "此本地播放集已有完成的上传记录，请先核对云端副本。",
        ));
    }
    let sdk = client(root, &set.game_id, account);
    if let Some(saved) = stored.as_ref() {
        if saved.cloud_name != preview.cloud_name {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "本地播放集已重命名；请先核对现存的上传任务。",
            ));
        }
        if saved.cloud_playset_id.is_none() && saved.staging_name != preview.staging_name {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "正在重试原上传任务；请重新打开预览以保留同一暂存名。",
            ));
        }
        if saved.cloud_playset_id.is_some() && saved.staging_name != preview.staging_name {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "原上传任务的目标已保存，但暂存名不匹配；请刷新并核对云端目标。",
            ));
        }
        if !upload_staging_name_valid(&preview.staging_name) {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "云端上传暂存名无效",
            ));
        }
        if saved.items.len() != preview.items.len()
            || saved.items.iter().any(|old| {
                preview
                    .items
                    .iter()
                    .find(|item| item.id == old.mod_id)
                    .is_none_or(|item| item.enabled != old.enabled || item.order != old.order)
            })
        {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "本地播放集在待重试的上传任务之后已改变，请先完成或核对原云端目标。",
            ));
        }
    } else {
        if !upload_staging_name_valid(&preview.staging_name) {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "云端上传暂存名无效",
            ));
        }
        stored = Some(StoredUpload {
            account_id: account.user_id.clone(),
            game_id: set.game_id.clone(),
            local_playset_id: set.id.clone(),
            cloud_name: preview.cloud_name.clone(),
            staging_name: preview.staging_name.clone(),
            expected_ids: preview.items.iter().map(|item| item.id).collect(),
            creation_attempted: false,
            cloud_playset_id: None,
            items: preview
                .items
                .iter()
                .map(|item| StoredUploadItem {
                    mod_id: item.id,
                    enabled: item.enabled,
                    order: item.order,
                })
                .collect(),
            state: UploadState::Pending,
            last_error: None,
        });
    }
    let mut stored = stored.expect("stored upload was initialized");
    if stored.cloud_playset_id.is_none() && stored.staging_name.is_empty() {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "原上传任务的暂存名已失效，请先核对云端目标。",
        ));
    }
    if stored.cloud_playset_id.is_none() {
        stored.last_error = None;
        stored.creation_attempted = true;
    }
    store.upsert_upload(stored.clone())?;
    let resuming_target = stored.cloud_playset_id.is_some();
    let first = match upload_target(
        &sdk,
        &preview,
        &stored.staging_name,
        stored.cloud_playset_id,
        allow_create,
    ) {
        Ok(receipt) => receipt,
        Err(error) => {
            stored.last_error = Some(error.message.clone());
            let persisted = store.update_upload(stored.clone());
            if let Err(save_error) = persisted {
                return Err(AppError::new(
                    save_error.kind,
                    format!("{}。{}", error.message, save_error.message),
                ));
            }
            return Err(error);
        }
    };
    if stored.cloud_playset_id != Some(first.id) {
        stored.cloud_playset_id = Some(first.id);
        stored.last_error = None;
        store.update_upload(stored.clone())?;
    }
    let receipt = if first.complete || resuming_target {
        if !first.complete {
            let error = AppError::new(
                ErrorKind::Conflict,
                format!(
                    "云端目标 #{} 已保存，但最终命名与读回尚未完成。{}",
                    first.id,
                    first.issue.as_deref().unwrap_or("请再次确认重试。")
                ),
            );
            stored.last_error = Some(error.message.clone());
            store.update_upload(stored.clone())?;
            return Err(error);
        }
        first
    } else {
        match upload_target(
            &sdk,
            &preview,
            &stored.staging_name,
            Some(first.id),
            false,
        ) {
            Ok(receipt) if receipt.complete => receipt,
            Ok(receipt) => {
                let error = AppError::new(
                    ErrorKind::Conflict,
                    format!(
                        "云端目标 #{} 已保存，但最终命名与读回尚未完成。{}",
                        first.id,
                        receipt.issue.as_deref().unwrap_or("请再次确认重试。")
                    ),
                );
                stored.last_error = Some(error.message.clone());
                store.update_upload(stored.clone())?;
                return Err(error);
            }
            Err(error) => {
                stored.last_error = Some(error.message.clone());
                store.update_upload(stored.clone())?;
                return Err(error);
            }
        }
    };
    stored.cloud_playset_id = Some(receipt.id);
    stored.state = UploadState::Complete;
    stored.last_error = None;
    store.update_upload(stored.clone())?;
    Ok((stored, receipt))
}

pub fn rename_cloud(
    sdk: &Sdk<'_>,
    id: i32,
    expected_name: &str,
    new_name: &str,
) -> AppResult<sdk::ManageReceipt> {
    let name = new_name.trim();
    if name.is_empty()
        || name.chars().count() > 100
        || name.chars().any(char::is_control)
        || name == expected_name
    {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "请输入不超过 100 个字符的新云端播放集名称",
        ));
    }
    let receipt = sdk.rename_playset(id, expected_name, name)?;
    if receipt.id != id || receipt.name != name {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "重命名读回结果与目标不一致，请刷新核对",
        ));
    }
    Ok(receipt)
}

pub fn delete_cloud(
    sdk: &Sdk<'_>,
    id: i32,
    expected_name: &str,
) -> AppResult<sdk::ManageReceipt> {
    let receipt = sdk.delete_playset(id, expected_name)?;
    if receipt.id != id || receipt.name != expected_name {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "删除读回结果与目标不一致，请刷新核对",
        ));
    }
    Ok(receipt)
}

pub fn share_cloud(
    sdk: &Sdk<'_>,
    set: &crate::paradox_mods::sdk::CloudPlayset,
    description: &str,
) -> AppResult<sdk::ManageReceipt> {
    if !set.owned_private() || set.name.trim().is_empty() {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "只能分享当前账号的私人云端播放集",
        ));
    }
    let description = description.trim();
    if description.chars().count() > 4000 || description.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "分享说明不能超过 4000 个字符或包含控制字符",
        ));
    }
    let receipt = sdk.share_playset(set.id, &set.name, description)?;
    if receipt.id != set.id || receipt.name != set.name {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "分享读回结果与目标不一致，请刷新核对",
        ));
    }
    Ok(receipt)
}

pub fn import_cloud(
    sdk: &Sdk<'_>,
    source: &crate::paradox_mods::sdk::CloudPlayset,
    new_name: &str,
) -> AppResult<sdk::ManageReceipt> {
    let name = new_name.trim();
    if !source.shared_public()
        || source.latest_public_version.trim().is_empty()
        || name.is_empty()
        || name.chars().count() > 100
        || name.chars().any(char::is_control)
    {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "请输入有效的私人副本名称，且目标必须是带公开版本的分享播放集",
        ));
    }
    let receipt = sdk.import_playset(source, name)?;
    if receipt.id <= 0 || receipt.name != name {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "导入读回结果与目标不一致，请刷新核对",
        ));
    }
    Ok(receipt)
}

pub fn forget_deleted_cloud_bindings(
    root: &Path,
    account: &str,
    game: &str,
    cloud_id: i32,
) -> AppResult<()> {
    let mut store = SyncStore::open(root)?;
    store.forget_cloud(account, game, cloud_id)
}

#[cfg(test)]
mod upload_tests {
    use super::*;
    use crate::contracts::PlaySetMod;
    use crate::paradox_mods::sync_store::SyncStore;

    fn set(mods: Vec<(&str, bool, usize)>) -> PlaySet {
        PlaySet {
            id: "local-1".into(),
            game_id: "cities_skylines_2".into(),
            name: "My Cities".into(),
            active: true,
            mods: mods
                .into_iter()
                .map(|(id, enabled, position)| PlaySetMod {
                    mod_id: id.into(),
                    enabled,
                    position,
                })
                .collect(),
            disabled_dlcs: vec![],
            updated_at: String::new(),
        }
    }

    #[test]
    fn upload_preview_keeps_order_and_enabled_and_explains_skips() {
        let names = HashMap::from([("20".to_string(), "Twenty".into()), ("10".into(), "Ten".into())]);
        let preview = upload_preview(
            Path::new("unused"),
            &set(vec![
                ("steam:42", true, 0),
                ("pdx:20", false, 1),
                ("pdx:10", true, 2),
                ("pdx:20", true, 3),
            ]),
            &names,
        )
        .unwrap();
        assert_eq!(preview.cloud_name, "My Cities (PdxNext)");
        assert!(preview.staging_name.starts_with("PdxNext staging "));
        assert!(upload_staging_name_valid(&preview.staging_name));
        assert!(!upload_staging_name_valid("PdxNext staging NOT-HEX"));
        assert_ne!(preview.staging_name, preview.cloud_name);
        assert_eq!(preview.items.len(), 2);
        assert_eq!(preview.items[0].id, 20);
        assert!(!preview.items[0].enabled);
        assert_eq!(preview.items[0].order, 0);
        assert_eq!(preview.items[1].order, 1);
        assert_eq!(preview.skipped.len(), 2);
        assert_eq!(preview.skipped[0].reason, UploadSkipReason::NotParadox);
        assert_eq!(preview.skipped[1].reason, UploadSkipReason::Duplicate);
        assert_eq!(upload_name("  "), " (PdxNext)");
        let long = upload_name(&"名".repeat(60));
        assert_eq!(long.chars().filter(|ch| *ch == '名').count(), 40);
        assert!(long.ends_with(" (PdxNext)"));
        assert!(long.chars().count() <= 100);
    }

    #[test]
    fn upload_task_round_trips_in_sync_store_and_is_account_scoped() {
        let root = std::env::temp_dir().join(format!(
            "pdx-upload-task-{}-{}",
            std::process::id(),
            crate::store::now_ms()
        ));
        let task = StoredUpload {
            account_id: "account-1".into(),
            game_id: "cities_skylines_2".into(),
            local_playset_id: "local-1".into(),
            cloud_name: "My Cities (PdxNext)".into(),
            staging_name: String::new(),
            expected_ids: vec![20, 10],
            creation_attempted: true,
            cloud_playset_id: Some(100),
            items: vec![
                StoredUploadItem { mod_id: 20, enabled: false, order: 0 },
                StoredUploadItem { mod_id: 10, enabled: true, order: 1 },
            ],
            state: UploadState::Pending,
            last_error: Some("retry".into()),
        };
        let mut store = SyncStore::open(&root).unwrap();
        store.upsert_upload(task.clone()).unwrap();
        let reloaded = SyncStore::open(&root).unwrap();
        assert_eq!(reloaded.upload("account-1", "cities_skylines_2", "local-1"), Some(&task));
        assert!(reloaded.upload("account-2", "cities_skylines_2", "local-1").is_none());
        assert!(reloaded.upload_for_account("account-1", "cities_skylines_2").next().is_some());
        let _ = std::fs::remove_dir_all(root);
    }

}
