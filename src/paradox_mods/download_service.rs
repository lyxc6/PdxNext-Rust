//! Bind the download runner to the authenticated SDK and the local CS2 mod path.

use super::{
    account::AccountSnapshot,
    download_runner::{
        BackendError, DownloadRunner, DriveOutcome, ModDownloadBackend, Progress, RemoteMod,
        QueueControl, RunReport, StoreFile,
    },
    downloads::{
        self, DownloadStore, MissingPlan, MissingPlanRequest, ModKey, PlaysetMember,
        SubscriptionState, TargetKey, UnsubscribePlayset,
    },
    install,
    sdk::{Action, Sdk, Target},
    service::{client, numeric_id, target_set},
    source_id,
    sync::SyncBinding,
    sync_store::SyncStore,
};
use crate::contracts::{AppError, AppResult, ErrorKind, GameInstallation};
use crate::playsets::PlaySetService;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub fn preview(
    root: &Path,
    game: &GameInstallation,
    account: &AccountSnapshot,
    binding: &SyncBinding,
    selected: Option<Vec<ModKey>>,
    allow_new: bool,
) -> AppResult<MissingPlan> {
    let backend = Backend::new(root, game, account, binding)?;
    let set = PlaySetService::new(root).get(&binding.local_playset_id)?;
    if set.game_id != game.id {
        return Err(AppError::new(ErrorKind::Conflict, "本地播放集属于另一游戏"));
    }
    let cloud = backend.sdk.members(backend.playset)?;
    let mods = crate::mods::scan_mods(game, &[])?;
    let catalog_names = super::catalog::cached_names(root, &game.id);
    let local_names = crate::mods::cached_paradox_names(game);
    let mut members = Vec::new();
    let mut dependencies = BTreeMap::new();
    for member in &set.mods {
        let Some(id) = source_id(&member.mod_id) else {
            continue;
        };
        let key = ModKey::paradox(id)?;
        let remote = cloud.iter().find(|row| row.id.to_string() == id);
        let installed = match remote.and_then(|row| row.version.as_deref()) {
            Some(version) => {
                install::actual_bytes(&install::mod_directory(game, id, version)?)?.is_some()
            }
            None => mods.iter().any(|entry| {
                source_id(&entry.id) == Some(id) && !crate::mods::content_missing(entry)
            }),
        };
        let metadata = super::catalog::cached_detail(root, &game.id, id);
        if let Some(item) = metadata.as_ref() {
            dependencies.insert(
                key.clone(),
                item.dependencies
                    .iter()
                    .map(|id| ModKey::paradox(id))
                    .collect::<AppResult<Vec<_>>>()?,
            );
        }
        members.push(PlaysetMember {
            key,
            enabled: member.enabled,
            position: member.position,
            installed,
            subscription: if remote.is_some() {
                SubscriptionState::Subscribed
            } else {
                SubscriptionState::NotSubscribed
            },
            version: remote.and_then(|row| row.version.clone()),
            display_name: catalog_names.get(id).or_else(|| local_names.get(id)).cloned()
                .or_else(|| remote.map(|row| row.name.clone())).filter(|name| !name.trim().is_empty()),
        });
    }
    if let Some(keys) = selected.as_ref().filter(|_| allow_new) {
        for key in keys.iter().filter(|key| key.is_paradox()) {
            if members.iter().any(|member| member.key == *key) {
                continue;
            }
            let id = numeric_id(&key.mod_id)?;
            let remote = cloud.iter().find(|row| row.id == id);
            let installed = remote.is_some_and(|row| {
                row.version.as_deref().is_some_and(|version| {
                    install::mod_directory(game, &key.mod_id, version)
                        .and_then(|path| install::actual_bytes(&path))
                        .is_ok_and(|bytes| bytes.is_some())
                })
            });
            if let Some(metadata) = super::catalog::cached_detail(root, &game.id, &key.mod_id) {
                dependencies.insert(
                    key.clone(),
                    metadata
                        .dependencies
                        .iter()
                        .map(|id| ModKey::paradox(id))
                        .collect::<AppResult<Vec<_>>>()?,
                );
            }
            members.push(PlaysetMember {
                key: key.clone(),
                enabled: true,
                position: set.mods.len(),
                installed,
                subscription: if remote.is_some() {
                    SubscriptionState::Subscribed
                } else {
                    SubscriptionState::NotSubscribed
                },
                version: remote.and_then(|row| row.version.clone()),
                display_name: catalog_names.get(&key.mod_id).or_else(|| local_names.get(&key.mod_id)).cloned()
                    .or_else(|| remote.map(|row| row.name.clone())).filter(|name| !name.trim().is_empty()),
            });
        }
    }
    downloads::plan_missing(&MissingPlanRequest {
        target: backend.target,
        members,
        dependencies,
        selected,
    })
}

pub fn execute(
    root: &Path,
    game: &GameInstallation,
    account: &AccountSnapshot,
    binding: &SyncBinding,
    presented: &MissingPlan,
    allow_new: bool,
    control: QueueControl,
) -> AppResult<RunReport> {
    let selected: Vec<_> = presented
        .selected()
        .iter()
        .map(|item| item.key.clone())
        .collect();
    let current = preview(
        root,
        game,
        account,
        binding,
        Some(selected.clone()),
        allow_new,
    )?;
    if current.target != presented.target || current.selected() != presented.selected() {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "下载范围或订阅状态已更改，请重新预览",
        ));
    }
    let mut backend = Backend::new(root, game, account, binding)?;
    let path = file(root, &current.target)?;
    backend.control = Some(control.clone());
    let mut queue = if path.is_file() {
        DownloadStore::load_from_path(&path)?
    } else {
        DownloadStore::new(current.target.clone())
    };
    queue.ensure_account(&account.user_id)?;
    queue.queue.enqueue_plan(&current)?;
    queue.commit_to_path(&path)?;
    DownloadRunner::new(&mut backend, StoreFile(&path)).with_control(control).run_selected(Some(&selected))
}

pub fn retry_failed(
    root: &Path,
    game: &GameInstallation,
    account: &AccountSnapshot,
    binding: &SyncBinding,
    control: QueueControl,
) -> AppResult<RunReport> {
    let mut backend = Backend::new(root, game, account, binding)?;
    let path = file(root, &backend.target)?;
    backend.control = Some(control.clone());
    DownloadRunner::new(&mut backend, StoreFile(&path)).with_control(control).retry_failed(None)
}

pub fn resume_tasks(root: &Path, game: &GameInstallation, account: &AccountSnapshot, binding: &SyncBinding, keys: &[ModKey], queued: bool, control: QueueControl) -> AppResult<RunReport> {
    let mut backend = Backend::new(root, game, account, binding)?;
    let path = file(root, &backend.target)?;
    backend.control = Some(control.clone());
    let mut runner = DownloadRunner::new(&mut backend, StoreFile(&path)).with_control(control);
    if queued { runner.run_selected(Some(keys)) } else { runner.retry_failed(Some(keys)) }
}

pub fn history(root: &Path, account: &str) -> AppResult<Vec<downloads::DownloadTask>> {
    let directory = root.join("paradox-downloads");
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(AppError::path(&directory, error)),
    };
    let mut rows = Vec::new();
    for entry in entries {
        let path = entry.map_err(|error| AppError::path(&directory, error))?.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") { continue; }
        let bytes = std::fs::read(&path).map_err(|error| AppError::path(&path, error))?;
        let store: DownloadStore = serde_json::from_slice(&bytes)
            .map_err(|_| AppError::new(ErrorKind::InvalidData, "下载队列格式无效"))?;
        store.validate()?;
        if store.queue.target.account_id == account && path == file(root, &store.queue.target)? {
            rows.extend(store.queue.tasks);
        }
    }
    rows.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(rows)
}

pub fn queue_exists(root: &Path, binding: &SyncBinding) -> bool {
    TargetKey::new(
        &binding.account_id,
        &binding.game_id,
        &binding.cloud_playset_id,
    )
    .and_then(|target| file(root, &target))
    .is_ok_and(|path| path.is_file())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsubscribePlan {
    pub key: ModKey,
    pub cloud_memberships: Vec<(i32, String)>,
    pub local_memberships: Vec<(String, String)>,
}

pub fn queue_progress(root: &Path, target: &TargetKey) -> AppResult<(usize, usize, usize)> {
    use downloads::DownloadState;
    let bytes =
        std::fs::read(file(root, target)?).map_err(|error| AppError::io("读取下载队列", error))?;
    let store: DownloadStore = serde_json::from_slice(&bytes)
        .map_err(|_| AppError::new(ErrorKind::InvalidData, "下载队列格式无效"))?;
    store.validate()?;
    if store.queue.target != *target {
        return Err(AppError::new(ErrorKind::Conflict, "队列目标已改变"));
    }
    let tasks = &store.queue.tasks;
    Ok((
        tasks
            .iter()
            .filter(|task| task.state == DownloadState::Installed)
            .count(),
        tasks
            .iter()
            .filter(|task| {
                matches!(
                    task.state,
                    DownloadState::Failed | DownloadState::Interrupted
                )
            })
            .count(),
        tasks.len(),
    ))
}

pub fn unsubscribe_preview(
    root: &Path,
    game: &GameInstallation,
    account: &AccountSnapshot,
    binding: &SyncBinding,
    key: &ModKey,
) -> AppResult<UnsubscribePlan> {
    let backend = Backend::new(root, game, account, binding)?;
    let id = numeric_id(&key.mod_id)?;
    let sets = backend.sdk.playsets()?;
    let mut cloud_memberships = Vec::new();
    for set in sets {
        if backend.sdk.members(set.id)?.iter().any(|row| row.id == id) {
            cloud_memberships.push((set.id, set.name));
        }
    }
    if !cloud_memberships
        .iter()
        .any(|(set, _)| *set == backend.playset)
    {
        return Err(AppError::new(
            ErrorKind::NotFound,
            "该 Mod 未订阅到指定云端播放集",
        ));
    }
    let mut local_memberships: Vec<_> = PlaySetService::new(root)
        .list_for_game(&game.id)?
        .into_iter()
        .filter(|set| {
            set.mods
                .iter()
                .any(|row| source_id(&row.mod_id) == Some(key.mod_id.as_str()))
        })
        .map(|set| (set.id, set.name))
        .collect();
    cloud_memberships.sort();
    local_memberships.sort();
    Ok(UnsubscribePlan {
        key: key.clone(),
        cloud_memberships,
        local_memberships,
    })
}

pub fn unsubscribe(
    root: &Path,
    game: &GameInstallation,
    account: &AccountSnapshot,
    binding: &SyncBinding,
    presented: &UnsubscribePlan,
) -> AppResult<()> {
    let current = unsubscribe_preview(root, game, account, binding, &presented.key)?;
    if current != *presented {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "引用此 Mod 的播放集已更改，请重新确认",
        ));
    }
    let mut backend = Backend::new(root, game, account, binding)?;
    let target = backend.target.clone();
    let write = backend.unsubscribe(&target, &presented.key);
    let id = numeric_id(&presented.key.mod_id)?;
    let remains = backend
        .sdk
        .members(backend.playset)?
        .iter()
        .any(|member| member.id == id);
    if remains {
        return Err(match write {
            Ok(()) => AppError::new(ErrorKind::Conflict, "云端读回仍显示订阅，请重新核对"),
            Err(error) => AppError::new(ErrorKind::Io, format!("{error:?}")),
        });
    }
    Ok(())
}

fn file(root: &Path, target: &TargetKey) -> AppResult<PathBuf> {
    let bytes = serde_json::to_vec(target)
        .map_err(|_| AppError::new(ErrorKind::InvalidData, "无法保存下载目标"))?;
    Ok(root
        .join("paradox-downloads")
        .join(format!("{:x}.json", Sha256::digest(&bytes))))
}

struct Backend<'a> {
    sdk: Sdk<'a>,
    game: &'a GameInstallation,
    target: TargetKey,
    playset: i32,
    control: Option<QueueControl>,
}

impl<'a> Backend<'a> {
    fn new(
        root: &'a Path,
        game: &'a GameInstallation,
        account: &'a AccountSnapshot,
        binding: &SyncBinding,
    ) -> AppResult<Self> {
        if game.id != "cities_skylines_2" {
            return Err(AppError::unsupported(
                "此游戏的 Paradox Mods 安装格式尚未验证",
            ));
        }
        let store = SyncStore::open(root)?;
        if binding.account_id != account.user_id
            || binding.game_id != game.id
            || !store
                .bindings
                .values()
                .any(|stored| stored.binding() == *binding)
        {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "Paradox 下载目标已解绑或账号已变更",
            ));
        }
        Ok(Self {
            sdk: client(root, &game.id, account),
            game,
            target: TargetKey::new(&account.user_id, &game.id, &binding.cloud_playset_id)?,
            playset: target_set(&binding.cloud_playset_id)?.playset_id,
            control: None,
        })
    }

    fn check(&self, target: &TargetKey) -> Result<(), BackendError> {
        if *target == self.target {
            Ok(())
        } else {
            Err(BackendError::Unauthenticated("下载目标或账号已变更".into()))
        }
    }

    fn download(
        &self,
        target: &TargetKey,
        key: &ModKey,
        version: Option<&str>,
    ) -> Result<(), BackendError> {
        self.check(target)?;
        let staged = self.sdk.download(
                Target {
                    playset_id: self.playset,
                    mod_id: numeric_id(&key.mod_id).map_err(map_error)?,
                    version,
                    ..Target::default()
                },
                self.control.as_ref().map(|control| (control, key)),
            );
        if let Some(control) = &self.control {
            control.update_transfer(key, None);
        }
        let staged = staged.map_err(map_error)?.ok_or(BackendError::Paused)?;
        let staged = self
            .sdk
            .validate_stage(self.playset, staged)
            .map_err(map_error)?;
        if self.control.as_ref().is_some_and(QueueControl::stopping) {
            return Err(BackendError::Paused);
        }
        install::install(self.game, &key.mod_id, &staged.version, &staged.path).map_err(map_error)
    }
}

impl ModDownloadBackend for Backend<'_> {
    fn current_account(&self) -> AppResult<Option<String>> {
        Ok(Some(self.target.account_id.clone()))
    }

    fn read_mod(&mut self, target: &TargetKey, key: &ModKey) -> Result<RemoteMod, BackendError> {
        self.check(target)?;
        let id = numeric_id(&key.mod_id).map_err(map_error)?;
        let rows = self.sdk.members(self.playset).map_err(map_error)?;
        let row = rows.iter().find(|row| row.id == id);
        let installed_bytes = row
            .and_then(|row| row.version.as_deref())
            .map(|version| {
                install::mod_directory(self.game, &key.mod_id, version)
                    .and_then(|path| install::actual_bytes(&path))
            })
            .transpose()
            .map_err(map_error)?
            .flatten();
        Ok(RemoteMod {
            subscribed: row.is_some(),
            playset_member: row.is_some(),
            installed_bytes,
        })
    }

    fn ensure_cloud_playset(&mut self, target: &TargetKey) -> Result<(), BackendError> {
        self.check(target)?;
        if self
            .sdk
            .playsets()
            .map_err(map_error)?
            .iter()
            .any(|set| set.id == self.playset)
        {
            Ok(())
        } else {
            Err(BackendError::Rejected("目标云端播放集不存在".into()))
        }
    }

    fn subscribe(
        &mut self,
        target: &TargetKey,
        key: &ModKey,
        version: Option<&str>,
    ) -> Result<(), BackendError> {
        self.check(target)?;
        let mod_id = numeric_id(&key.mod_id).map_err(map_error)?;
        match self.sdk.call::<bool>(
            Action::Subscribe,
            Target {
                playset_id: self.playset,
                mod_id,
                version,
                ..Target::default()
            },
        ) {
            Ok(true) => {}
            Ok(false) => return Err(BackendError::WriteNotAcknowledged("SDK 未确认订阅".into())),
            Err(error) if matches!(error.kind, ErrorKind::Io | ErrorKind::Network) => {
                return Err(BackendError::WriteNotAcknowledged(error.message));
            }
            Err(error) => return Err(map_error(error)),
        }
        self.download(target, key, version)
    }

    fn repair(
        &mut self,
        target: &TargetKey,
        key: &ModKey,
        version: Option<&str>,
    ) -> Result<(), BackendError> {
        self.download(target, key, version)
    }

    fn update(
        &mut self,
        target: &TargetKey,
        key: &ModKey,
        version: Option<&str>,
    ) -> Result<(), BackendError> {
        self.download(target, key, version)
    }

    fn unsubscribe(&mut self, target: &TargetKey, key: &ModKey) -> Result<(), BackendError> {
        self.check(target)?;
        self.sdk
            .call::<bool>(
                Action::Unsubscribe,
                Target {
                    playset_id: self.playset,
                    mod_id: numeric_id(&key.mod_id).map_err(map_error)?,
                    ..Target::default()
                },
            )
            .map(|_| ())
            .map_err(|error| BackendError::WriteNotAcknowledged(error.message))
    }

    fn playsets(&mut self, game_id: &str) -> Result<Vec<UnsubscribePlayset>, BackendError> {
        let sets = PlaySetService::new(self.sdk.data_root)
            .list_for_game(game_id)
            .map_err(map_error)?;
        sets.into_iter()
            .map(|set| {
                Ok(UnsubscribePlayset {
                    game_id: set.game_id,
                    playset_id: set.id,
                    playset_name: set.name,
                    active: set.active,
                    members: set
                        .mods
                        .iter()
                        .filter_map(|item| source_id(&item.mod_id).map(|id| (item, id)))
                        .map(|(item, id)| {
                            Ok(PlaysetMember {
                                key: ModKey::paradox(id)?,
                                enabled: item.enabled,
                                position: item.position,
                                installed: false,
                                subscription: SubscriptionState::Unknown,
                                version: None,
                                display_name: None,
                            })
                        })
                        .collect::<AppResult<Vec<_>>>()
                        .map_err(map_error)?,
                })
            })
            .collect()
    }

    fn drive(
        &mut self,
        target: &TargetKey,
        key: &ModKey,
        progress: &mut dyn FnMut(Progress),
    ) -> DriveOutcome {
        match self.read_mod(target, key) {
            Ok(RemoteMod {
                installed_bytes: Some(bytes),
                ..
            }) => {
                progress(Progress::Bytes {
                    downloaded: bytes,
                    total: bytes,
                });
                DriveOutcome::Complete(Some(Progress::Install))
            }
            Ok(_) => DriveOutcome::Failed(BackendError::Rejected("SDK 下载尚未落盘".into())),
            Err(error) => DriveOutcome::Failed(error),
        }
    }
}

fn map_error(error: AppError) -> BackendError {
    match error.kind {
        ErrorKind::Permission => BackendError::Unauthenticated(error.message),
        ErrorKind::Network => BackendError::Network(error.message),
        ErrorKind::NotFound => BackendError::VersionUnavailable(error.message),
        _ if error.message.contains("空间不足") || error.message.contains("(os error 112)") => {
            BackendError::DiskFull(error.message)
        }
        _ => BackendError::Rejected(error.message),
    }
}
