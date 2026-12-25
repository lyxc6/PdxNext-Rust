use crate::contracts::{AppError, ErrorKind, PlaySet, Route};
use crate::paradox_mods::{
    download_service,
    downloads::{MissingPlan, ModKey, PlanStatus, TargetKey},
    sdk::{self, CloudPlayset},
    service::{client, PlaysetBackend},
    sync::{self, ConflictResolution, EntryState, SyncBinding, SyncConflict, SyncDecision},
    service::{upload_preview, UploadPreview, UploadSkipReason},
    sync_store::{PresentedPlan, SyncBackend, SyncOrchestrator, SyncOutcome, SyncStore, UploadState},
};
use crate::ui::shared::{kit_button, muted, pick, ButtonKind, Lang, Tone};
use crate::ui::shell::AppView;
use gpui_kit::base::{Disableable as _, StyledExt as _};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{checkbox::Checkbox, WindowExt as _};
use gpui_kit::component::input::{Input, InputState};
use crate::ui::theme;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};

struct Panel {
    set: PlaySet,
    skyve_items: Vec<(String, String)>,
    only_mod: Option<ModKey>,
    fill_missing: bool,
    upload_entry: bool,
    confirm_create: bool,
    owner: Option<(String, u64)>,
    cloud: Vec<CloudPlayset>,
    bound: Option<i32>,
    selected_cloud: Option<i32>,
    plan: Option<PresentedPlan>,
    download: Option<(SyncBinding, MissingPlan)>,
    unsubscribe: Option<(i32, download_service::UnsubscribePlan)>,
    excluded: HashSet<ModKey>,
    missing_rows: Vec<(Option<ModKey>, String, bool)>,
    show_skipped: bool,
    upload: Option<UploadPreview>,
    manage: Option<ManageKind>,
    action_input: Entity<InputState>,
    description_input: Entity<InputState>,
    creator_input: Entity<InputState>,
    shared: Vec<CloudPlayset>,
    queued: bool,
    busy: bool,
    busy_message: &'static str,
    needs_account: bool,
    progress: Option<(usize, usize, usize)>,
    notice: Option<(String, Tone)>,
}

enum ManageKind {
    Rename { id: i32, name: String },
    Delete { id: i32, name: String },
    Share { set: CloudPlayset },
    Import { set: CloudPlayset },
    FindShared,
}

enum Work {
    OpenDownload,
    List,
    Inspect(i32),
    Bind(i32),
    Create,
    Apply(Box<PresentedPlan>, ConflictResolution),
    Unbind(i32),
    PreviewDownload(i32),
    ExecuteDownload(i32, Box<MissingPlan>),
    RetryDownload(i32),
    PreviewUnsubscribe(i32, ModKey),
    ConfirmUnsubscribe(i32, download_service::UnsubscribePlan),
    PreviewUpload,
    ExecuteUpload(Box<UploadPreview>),
    Rename(i32, String, String),
    Delete(i32, String),
    Share(CloudPlayset, String),
    Import(CloudPlayset, String),
    FindShared(String),
}

enum ResultView {
    Listed(Vec<CloudPlayset>, Option<i32>, bool, String, u64),
    Plan(Box<PresentedPlan>),
    Bound(i32, bool),
    Applied,
    Unbound,
    DownloadPreview(SyncBinding, Box<MissingPlan>),
    BoundDownloadPreview(SyncBinding, Box<MissingPlan>, bool, String, u64),
    Downloaded(usize, usize),
    UnsubscribePreview(i32, download_service::UnsubscribePlan),
    Unsubscribed,
    UploadReady(Box<UploadPreview>, String, u64),
    Uploaded(usize),
    UploadPending(String),
    Renamed(i32, String),
    Deleted(i32, String),
    Shared(i32, String),
    Imported(i32, String),
    SharedList(Vec<CloudPlayset>),
}

impl AppView {
    pub(super) fn open_paradox_sync(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_paradox_panel(id, None, false, false, window, cx);
    }

    pub(crate) fn open_paradox_subscription(
        &mut self,
        key: ModKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(set_id) = self
            .selected_playset()
            .filter(|set| set.game_id == "cities_skylines_2")
            .map(|set| set.id.clone())
        else {
            self.goto(Route::Playsets, window, cx);
            self.notify_toast(
                pick(self.lang, "请先选择或新建一个播放集。", "Select or create a playset first."),
                Tone::Gold,
                cx,
            );
            return;
        };
        self.open_paradox_panel(&set_id, Some(key), false, false, window, cx);
    }

    pub(super) fn open_paradox_missing_preview(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_paradox_panel(id, None, true, false, window, cx);
    }

    pub(super) fn open_paradox_upload(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_paradox_panel(id, None, false, true, window, cx);
    }

    fn open_paradox_panel(
        &mut self,
        id: &str,
        only_mod: Option<ModKey>,
        fill_missing: bool,
        upload_entry: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(set) = self.playsets.iter().find(|set| set.id == id).cloned() else {
            return;
        };
        let skyve_items = if fill_missing && set.game_id == "cities_skylines_2" {
            super::layout::missing_paradox_members(&self.mods, &set)
                .into_iter()
                .filter_map(|(member, entry)| {
                    let id = crate::paradox_mods::source_id(&member.mod_id)?;
                    let id = crate::paradox_mods::service::numeric_id(id).ok()?.to_string();
                    let name = super::layout::cached_paradox_name(
                        entry, &member.mod_id, &self.playset_page.paradox_names,
                    ).map(str::to_owned).or_else(|| entry.map(|entry| entry.name.clone()))
                        .unwrap_or_else(|| format!("Paradox Mod #{id}"));
                    Some((id, name))
                })
                .collect()
        } else {
            Vec::new()
        };
        let missing_rows = if only_mod.is_none() && set.game_id == "cities_skylines_2" {
            crate::playsets::diff_playset(&self.mods, &set, &crate::playsets::ModDiffOptions::default())
                .entries.into_iter()
                .filter(|member| member.state == crate::playsets::ModDiffState::Missing)
                .map(|member| {
                    let key = crate::paradox_mods::source_id(&member.mod_id)
                        .and_then(|id| ModKey::paradox(id).ok());
                    let entry = member.local_index.map(|index| &self.mods[index]);
                    let name = super::layout::cached_paradox_name(
                        entry, &member.mod_id, &self.playset_page.paradox_names,
                    ).map(str::to_owned)
                        .unwrap_or(member.display_name);
                    (key, name, member.enabled_in_playset)
                })
                .collect()
        } else {
            Vec::new()
        };
        let account = self.paradox_account(cx);
        let status = account.status();
        let upload_needs_login = upload_entry && !status.signed_in;
        let upload_owner = (upload_entry && status.signed_in)
            .then(|| (status.user_id.clone().unwrap_or_default(), status.revision));
        let action_input = cx.new(|cx| InputState::new(window, cx).clean_on_escape());
        let description_input = cx.new(|cx| InputState::new(window, cx).clean_on_escape());
        let creator_input = cx.new(|cx| InputState::new(window, cx).clean_on_escape());
        let panel = cx.new(|_| Panel {
            set,
            skyve_items,
            only_mod,
            fill_missing,
            upload_entry,
            confirm_create: false,
            owner: upload_owner,
            cloud: Vec::new(),
            bound: None,
            selected_cloud: None,
            plan: None,
            download: None,
            unsubscribe: None,
            excluded: HashSet::new(),
            missing_rows,
            show_skipped: false,
            upload: None,
            manage: None,
            action_input,
            description_input,
            creator_input,
            shared: Vec::new(),
            queued: false,
            busy: false,
            busy_message: "",
            needs_account: upload_needs_login,
            progress: None,
            notice: upload_needs_login.then(|| {
                (
                    pick(
                        self.lang,
                        "请先登录 Paradox 账号，再上传此本地播放集。",
                        "Sign in to Paradox before uploading this local playset.",
                    )
                    .into(),
                    Tone::Gold,
                )
            }),
        });
        let weak = cx.weak_entity();
        let lang = self.lang;
        let panel_view = panel.clone();
        window.open_sheet(cx, move |sheet, window, app| {
            let state = panel_view.read(app);
            let download_mode = state.fill_missing || state.download.is_some();
            let title = if state.download.is_some() && state.only_mod.is_some() {
                pick(lang, "确认下载", "Confirm download")
            } else if download_mode {
                pick(lang, "补齐缺失 Mod", "Fill missing mods")
            } else if state.upload_entry {
                pick(lang, "上传到 Paradox 云端", "Upload to Paradox cloud")
            } else {
                pick(lang, "Paradox 云端播放集", "Paradox cloud playsets")
            };
            let height = window.viewport_size().height;
            sheet
                .size(px(560.).min(window.viewport_size().width))
                .overlay(true)
                .overlay_closable(true)
                .title(title)
                .child(render_panel(&panel_view, &weak, lang, height, app))
        });
        if upload_needs_login {
            return;
        }
        let initial = if fill_missing {
            Work::OpenDownload
        } else if upload_entry {
            Work::PreviewUpload
        } else {
            Work::List
        };
        self.run_paradox_sync(panel, initial, cx);
    }

    fn run_paradox_sync(&mut self, panel: Entity<Panel>, work: Work, cx: &mut Context<Self>) {
        let set = panel.read(cx).set.clone();
        let only_mod = panel.read(cx).only_mod.clone();
        let fill_missing = panel.read(cx).fill_missing;
        let open_preview = (fill_missing || only_mod.is_some())
            && matches!(&work, Work::List | Work::Bind(_) | Work::Create);
        let owner = panel.read(cx).owner.clone();
        if self
            .selected_playset()
            .is_none_or(|current| current.id != set.id || current.game_id != set.game_id)
            || panel.read(cx).busy
        {
            return;
        }
        let marker = match &work {
            Work::ExecuteDownload(id, _) | Work::RetryDownload(id) => Some((set.game_id.clone(), id.to_string())),
            _ => None,
        };
        let control = if let Some((game, cloud)) = &marker {
            if self.paradox_download_active(game, cloud) { return; }
            let control = self.paradox_queue_control(game, cloud);
            if let Work::ExecuteDownload(_, plan) = &work {
                let keys: Vec<_> = plan.selected().into_iter().map(|item| item.key.clone()).collect();
                control.resume(Some(&keys));
            } else {
                control.resume(None);
            }
            self.track_paradox_download(game.clone(), cloud.clone(), true, cx);
            control
        } else {
            Default::default()
        };
        let account = self.paradox_account(cx);
        let root = self.data_root.clone();
        let game = self.active_game();
        let mods = self.mods.clone();
        let lang = self.lang;
        let busy_message = match &work {
            Work::OpenDownload | Work::PreviewDownload(_) => pick(lang, "正在读取云端成员并检查本地 Mod…", "Reading cloud members and checking local mods…"),
            Work::List => pick(lang, "正在获取云端播放集…", "Loading cloud playsets…"),
            Work::PreviewUpload => pick(lang, "正在检查可上传的 Paradox Mod…", "Checking uploadable Paradox mods…"),
            Work::ExecuteUpload(_) => pick(lang, "正在创建并核对新的云端播放集…", "Creating and verifying the new cloud playset…"),
            Work::Rename(..) => pick(lang, "正在重命名并读回核对云端播放集…", "Renaming and verifying the cloud playset…"),
            Work::Delete(..) => pick(lang, "正在删除并读回核对云端播放集…", "Deleting and verifying the cloud playset…"),
            Work::Share(..) => pick(lang, "正在公开分享并读回核对云端播放集…", "Sharing and verifying the cloud playset…"),
            Work::Import(..) => pick(lang, "正在导入为私人副本并核对…", "Importing and verifying a private copy…"),
            Work::FindShared(_) => pick(lang, "正在读取作者分享的播放集…", "Loading shared playsets…"),
            Work::ExecuteDownload(..) | Work::RetryDownload(_) => pick(lang, "正在准备下载…", "Preparing downloads…"),
            _ => pick(lang, "正在核对播放集…", "Checking playsets…"),
        };
        panel.update(cx, |panel, cx| {
            panel.busy = true;
            panel.busy_message = busy_message;
            panel.needs_account = false;
            panel.progress = None;
            panel.notice = None;
            cx.notify();
        });
        if let Work::ExecuteDownload(_, plan) = &work {
            watch_queue(panel.clone(), root.clone(), plan.target.clone(), cx);
        }
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let lease = account.lease()?;
                    account.with_authorized(&lease, |account| {
                        if !matches!(work, Work::List | Work::OpenDownload)
                            && owner.as_ref().is_some_and(|(id, revision)| {
                                id != &account.user_id || *revision != account.revision
                            })
                        {
                            return Err(AppError::new(
                                ErrorKind::Conflict,
                                "Paradox 会话已改变，请刷新播放集列表",
                            ));
                        }
                        let mut store = SyncStore::open(&root)?;
                        let binding = |id: i32| SyncBinding {
                            account_id: account.user_id.clone(),
                            game_id: set.game_id.clone(),
                            local_playset_id: set.id.clone(),
                            cloud_playset_id: id.to_string(),
                        };
                        let mut backend = PlaysetBackend {
                            root: &root,
                            account,
                            mods: &mods,
                        };
                        match work {
                            Work::List | Work::OpenDownload => {
                                let bound = store
                                    .bindings
                                    .values()
                                    .find(|binding| {
                                        binding.account_id == account.user_id
                                            && binding.game_id == set.game_id
                                            && binding.local_playset_id == set.id
                                    })
                                    .and_then(|binding| binding.cloud_playset_id.parse().ok());
                                let queued = bound.is_some_and(|id| {
                                    download_service::queue_exists(&root, &binding(id))
                                });
                                if let Some(id) = bound.filter(|_| matches!(work, Work::OpenDownload)) {
                                    let game = game.as_ref().ok_or_else(|| {
                                        AppError::new(ErrorKind::NotFound, "未找到当前游戏")
                                    })?;
                                    let binding = binding(id);
                                    let plan = download_service::preview(&root, game, account, &binding, None, false)?;
                                    return Ok(ResultView::BoundDownloadPreview(
                                        binding, Box::new(plan), queued, account.user_id.clone(), account.revision,
                                    ));
                                }
                                let sets = client(&root, &set.game_id, account).playsets()?;
                                Ok(ResultView::Listed(
                                    sets,
                                    bound,
                                    queued,
                                    account.user_id.clone(),
                                    account.revision,
                                ))
                            }
                            Work::Create => {
                                let sdk = client(&root, &set.game_id, account);
                                if !sdk.playsets()?.is_empty() || store.bindings.values().any(|saved| {
                                    saved.account_id == account.user_id && saved.game_id == set.game_id
                                        && saved.local_playset_id == set.id
                                }) {
                                    return Err(AppError::new(ErrorKind::Conflict, "目标已变化，请刷新并选择云端播放集"));
                                }
                                let id = sdk.create_playset(&cloud_name(&set))?;
                                let mut sync = SyncOrchestrator::new(&mut store, backend);
                                sync.bind(&account.user_id, binding(id))?;
                                Ok(ResultView::Listed(sdk.playsets()?, Some(id), false, account.user_id.clone(), account.revision))
                            }
                            Work::Inspect(id) => {
                                let binding = binding(id);
                                let mut sync = SyncOrchestrator::new(&mut store, backend);
                                sync.preview_target(&account.user_id, &binding)
                                    .map(|plan| ResultView::Plan(Box::new(plan)))
                            }
                            Work::Bind(id) => {
                                let binding = binding(id);
                                backend.local(&binding)?;
                                backend.cloud(&binding)?;
                                let queued = download_service::queue_exists(&root, &binding);
                                let mut sync = SyncOrchestrator::new(&mut store, backend);
                                sync.bind(&account.user_id, binding)?;
                                Ok(ResultView::Bound(id, queued))
                            }
                            Work::Unbind(id) => {
                                let mut sync = SyncOrchestrator::new(&mut store, backend);
                                sync.unbind(&account.user_id, &binding(id))?;
                                Ok(ResultView::Unbound)
                            }
                            Work::Apply(presented, choice) => {
                                if !can_apply(&presented, choice) {
                                    return Err(AppError::unsupported(
                                        "此计划需要未经验证的云端写入",
                                    ));
                                }
                                let mut sync = SyncOrchestrator::new(&mut store, backend);
                                match sync.apply(&account.user_id, &presented, choice) {
                                    SyncOutcome::Synced { .. } | SyncOutcome::InSync(_) => {
                                        Ok(ResultView::Applied)
                                    }
                                    SyncOutcome::Rejected(error)
                                    | SyncOutcome::Incomplete { error, .. } => Err(error),
                                    _ => Err(AppError::new(
                                        ErrorKind::Conflict,
                                        "播放集已变更，请重新核对两端",
                                    )),
                                }
                            }
                            Work::PreviewDownload(id) => {
                                let allow_new = only_mod.is_some();
                                let game = game.as_ref().ok_or_else(|| {
                                    AppError::new(ErrorKind::NotFound, "未找到当前游戏")
                                })?;
                                let binding = binding(id);
                                let plan = download_service::preview(
                                    &root,
                                    game,
                                    account,
                                    &binding,
                                    only_mod.map(|key| vec![key]),
                                    allow_new,
                                )?;
                                Ok(ResultView::DownloadPreview(binding, Box::new(plan)))
                            }
                            Work::ExecuteDownload(id, plan) => {
                                let game = game.as_ref().ok_or_else(|| {
                                    AppError::new(ErrorKind::NotFound, "未找到当前游戏")
                                })?;
                                let report = download_service::execute(
                                    &root,
                                    game,
                                    account,
                                    &binding(id),
                                    &plan,
                                    only_mod.is_some(),
                                    control,
                                )?;
                                Ok(ResultView::Downloaded(
                                    report.installed.len(),
                                    report.failed.len(),
                                ))
                            }
                            Work::RetryDownload(id) => {
                                let game = game.as_ref().ok_or_else(|| {
                                    AppError::new(ErrorKind::NotFound, "未找到当前游戏")
                                })?;
                                let report = download_service::retry_failed(
                                    &root,
                                    game,
                                    account,
                                    &binding(id),
                                    control,
                                )?;
                                Ok(ResultView::Downloaded(
                                    report.installed.len(),
                                    report.failed.len(),
                                ))
                            }
                            Work::PreviewUnsubscribe(id, key) => {
                                let game = game.as_ref().ok_or_else(|| {
                                    AppError::new(ErrorKind::NotFound, "未找到当前游戏")
                                })?;
                                let preview = download_service::unsubscribe_preview(
                                    &root,
                                    game,
                                    account,
                                    &binding(id),
                                    &key,
                                )?;
                                Ok(ResultView::UnsubscribePreview(id, preview))
                            }
                            Work::ConfirmUnsubscribe(id, preview) => {
                                let game = game.as_ref().ok_or_else(|| {
                                    AppError::new(ErrorKind::NotFound, "未找到当前游戏")
                                })?;
                                download_service::unsubscribe(
                                    &root,
                                    game,
                                    account,
                                    &binding(id),
                                    &preview,
                                )?;
                                Ok(ResultView::Unsubscribed)
                            }
                            Work::PreviewUpload => {
                                let names = crate::paradox_mods::catalog::cached_names(&root, &set.game_id);
                                let mut preview = upload_preview(&root, &set, &names)?;
                                if let Some(saved) = store.upload(&account.user_id, &set.game_id, &set.id) {
                                    if saved.state == UploadState::Pending
                                        && saved.cloud_name == preview.cloud_name
                                        && crate::paradox_mods::service::upload_staging_name_valid(&saved.staging_name)
                                        && saved.items.len() == preview.items.len()
                                        && saved.items.iter().all(|old| {
                                            preview.items.iter().any(|item| {
                                                item.id == old.mod_id
                                                    && item.enabled == old.enabled
                                                    && item.order == old.order
                                            })
                                        })
                                    {
                                        preview.staging_name = saved.staging_name.clone();
                                    }
                                }
                                Ok(ResultView::UploadReady(
                                    Box::new(preview),
                                    account.user_id.clone(),
                                    account.revision,
                                ))
                            }
                            Work::ExecuteUpload(preview) => {
                                if store.upload(&account.user_id, &set.game_id, &set.id)
                                    .is_some_and(|saved| saved.state == UploadState::Complete)
                                {
                                    return Err(AppError::new(
                                        ErrorKind::Conflict,
                                        "此本地播放集已有完成的上传记录，请先刷新并核对云端副本。",
                                    ));
                                }
                                match crate::paradox_mods::service::start_upload(
                                    &root,
                                    &set,
                                    account,
                                    &crate::paradox_mods::catalog::cached_names(&root, &set.game_id),
                                    &preview,
                                ) {
                                    Ok((stored, _)) => Ok(ResultView::Uploaded(stored.items.len())),
                                    Err(error) => Ok(ResultView::UploadPending(error.message)),
                                }
                            }
                            Work::Rename(id, old_name, new_name) => {
                                let sdk = client(&root, &set.game_id, account);
                                let receipt = crate::paradox_mods::service::rename_cloud(
                                    &sdk, id, &old_name, &new_name,
                                )?;
                                Ok(ResultView::Renamed(receipt.id, receipt.name))
                            }
                            Work::Delete(id, expected_name) => {
                                let sdk = client(&root, &set.game_id, account);
                                let receipt = crate::paradox_mods::service::delete_cloud(
                                    &sdk, id, &expected_name,
                                )?;
                                crate::paradox_mods::service::forget_deleted_cloud_bindings(
                                    &root, &account.user_id, &set.game_id, id,
                                )?;
                                Ok(ResultView::Deleted(receipt.id, receipt.name))
                            }
                            Work::Share(target, description) => {
                                let sdk = client(&root, &set.game_id, account);
                                let receipt = crate::paradox_mods::service::share_cloud(
                                    &sdk, &target, &description,
                                )?;
                                Ok(ResultView::Shared(receipt.id, receipt.name))
                            }
                            Work::Import(source, new_name) => {
                                let sdk = client(&root, &set.game_id, account);
                                let receipt = crate::paradox_mods::service::import_cloud(
                                    &sdk, &source, &new_name,
                                )?;
                                Ok(ResultView::Imported(receipt.id, receipt.name))
                            }
                            Work::FindShared(creator) => {
                                let sdk = client(&root, &set.game_id, account);
                                Ok(ResultView::SharedList(sdk.shared_playsets(&creator)?))
                            }
                        }
                    })?
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                if let Some((game, cloud)) = marker {
                    this.track_paradox_download(game, cloud, false, cx);
                }
                let applied = matches!(result, Ok(ResultView::Applied));
                let downloaded = matches!(result, Ok(ResultView::Downloaded(..)));
                panel.update(cx, |panel, cx| {
                    panel.busy = false;
                    match result {
                        Ok(ResultView::Listed(sets, bound, queued, owner, revision)) => {
                            panel.cloud = sets;
                            panel.confirm_create = false;
                            panel.owner = Some((owner, revision));
                            panel.bound = bound;
                            panel.selected_cloud = bound;
                            panel.plan = None;
                            panel.download = None;
                            panel.unsubscribe = None;
                            panel.queued = queued;
                        }
                        Ok(ResultView::Plan(plan)) => {
                            panel.plan = Some(*plan);
                        }
                        Ok(ResultView::Bound(id, queued)) => {
                            panel.bound = Some(id);
                            panel.selected_cloud = Some(id);
                            panel.queued = queued;
                        }
                        Ok(ResultView::Applied) => {
                            panel.plan = None;
                            panel.notice = Some((
                                pick(
                                    lang,
                                    "已核对本地和云端播放集。",
                                    "Both playsets were verified.",
                                )
                                .into(),
                                Tone::Green,
                            ));
                        }
                        Ok(ResultView::Unbound) => {
                            panel.bound = None;
                            panel.plan = None;
                            panel.download = None;
                            panel.queued = false;
                        }
                        Ok(ResultView::DownloadPreview(binding, plan)) => {
                            panel.plan = None;
                            panel.excluded.clear();
                            panel.show_skipped = false;
                            panel.download = Some((binding, *plan));
                        }
                        Ok(ResultView::BoundDownloadPreview(binding, plan, queued, owner, revision)) => {
                            panel.owner = Some((owner, revision));
                            panel.bound = binding.cloud_playset_id.parse().ok();
                            panel.selected_cloud = panel.bound;
                            panel.queued = queued;
                            panel.excluded.clear();
                            panel.show_skipped = false;
                            panel.download = Some((binding, *plan));
                        }
                        Ok(ResultView::Downloaded(installed, failed)) => {
                            panel.download = None;
                            panel.queued = failed > 0;
                            panel.notice = Some((
                                match lang {
                                    Lang::Zh => format!("已安装 {installed} 项 · 失败 {failed} 项"),
                                    Lang::En => format!("Installed {installed} · {failed} failed"),
                                },
                                if failed > 0 { Tone::Red } else { Tone::Green },
                            ));
                        }
                        Ok(ResultView::UnsubscribePreview(id, preview)) => {
                            panel.unsubscribe = Some((id, preview));
                        }
                        Ok(ResultView::Unsubscribed) => {
                            panel.unsubscribe = None;
                            panel.notice = Some((
                                pick(
                                    lang,
                                    "已从目标云端播放集退订。",
                                    "Unsubscribed from the selected cloud playset.",
                                )
                                .into(),
                                Tone::Green,
                            ));
                        }
                        Ok(ResultView::UploadReady(preview, owner, revision)) => {
                            panel.owner = Some((owner, revision));
                            panel.upload = Some(*preview);
                            panel.plan = None;
                        }
                        Ok(ResultView::Uploaded(count)) => {
                            panel.upload = None;
                            panel.notice = Some((format!(
                                "{} {count} {}",
                                pick(lang, "已创建并读回核对新的私人云端播放集，共", "Created and verified a new private cloud playset with"),
                                pick(lang, "个 Mod。原有绑定未改变。", "mods. Existing bindings were not changed.")
                            ), Tone::Green));
                        }
                        Ok(ResultView::UploadPending(issue)) => {
                            panel.upload = None;
                            panel.notice = Some((issue, Tone::Gold));
                        }
                        Ok(ResultView::Renamed(id, name)) => {
                            panel.manage = None;
                            if let Some(set) = panel.cloud.iter_mut().find(|set| set.id == id) {
                                set.name = name.clone();
                            }
                            panel.notice = Some((
                                format!("{}「{name}」。", pick(lang, "已重命名并核对", "Renamed and verified")),
                                Tone::Green,
                            ));
                        }
                        Ok(ResultView::Deleted(id, name)) => {
                            panel.manage = None;
                            panel.cloud.retain(|set| set.id != id);
                            panel.shared.retain(|set| set.id != id);
                            if panel.bound == Some(id) {
                                panel.bound = None;
                                panel.selected_cloud = None;
                                panel.queued = false;
                            }
                            panel.notice = Some((
                                format!("{}「{name}」。{}", pick(lang, "已删除并核对", "Deleted and verified"),
                                    pick(lang, "本地播放集和已下载文件未改变。", "Local playsets and downloaded files were not changed.")),
                                Tone::Green,
                            ));
                        }
                        Ok(ResultView::Shared(id, name)) => {
                            panel.manage = None;
                            if let Some(set) = panel.cloud.iter_mut().find(|set| set.id == id) {
                                set.name = name;
                                set.state = "Public".into();
                            }
                            panel.notice = Some((
                                pick(lang, "已公开分享并核对云端播放集。", "Shared publicly and verified the cloud playset.").into(),
                                Tone::Green,
                            ));
                        }
                        Ok(ResultView::Imported(id, name)) => {
                            panel.manage = None;
                            panel.notice = Some((
                                format!("{}「{name}」 · #{id}", pick(lang, "已导入并核对私人副本", "Imported and verified private copy")),
                                Tone::Green,
                            ));
                        }
                        Ok(ResultView::SharedList(sets)) => {
                            panel.shared = sets;
                            panel.manage = Some(ManageKind::FindShared);
                        }
                        Err(error) => {
                            panel.plan = None;
                            panel.needs_account = error.kind == ErrorKind::Permission
                                && error.message != sdk::LEGAL_PENDING;
                            panel.notice = Some((sync_error(&error, lang), Tone::Red));
                        }
                    }
                    cx.notify();
                });
                if open_preview && panel.read(cx).notice.is_none() {
                    if let Some(id) = panel.read(cx).bound {
                        this.run_paradox_sync(panel.clone(), Work::PreviewDownload(id), cx);
                    }
                }
                if applied {
                    this.refresh_playsets(cx);
                }
                if downloaded {
                    this.reload(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn skyve_document(name: &str, items: &[(String, String)]) -> serde_json::Value {
    let mods = items.iter().enumerate().map(|(order, (id, name))| {
        (id.clone(), serde_json::json!({
            "Id": id,
            "Name": name,
            "IsEnabled": true,
            "LoadOrder": order,
            "IsVersionLocked": false,
        }))
    }).collect::<serde_json::Map<_, _>>();
    serde_json::json!({
        "ContractFormatVersion": -1,
        "GeneralData": { "Name": format!("{name} (PdxNext missing mods)") },
        "SubscribedMods": mods,
    })
}

fn cloud_name(set: &PlaySet) -> String {
    set.name.chars().filter(|ch| !ch.is_control()).take(40).collect::<String>() + " (PdxNext)"
}

fn selected_action_input(state: &Panel, app: &App) -> String {
    input_value(&state.action_input, app)
}

fn input_value(input: &Entity<InputState>, app: &App) -> String {
    input.read(app).value().to_string()
}

fn confirm_delete_matches(state: &Panel, name: &str, app: &App) -> bool {
    state.action_input.read(app).value().as_ref() == name
}

fn manage_fields(
    state: &Panel,
    kind: &ManageKind,
    lang: Lang,
    panel: &Entity<Panel>,
    view: &WeakEntity<AppView>,
) -> impl IntoElement {
    let mut fields = div().id("paradox-manage-panel").flex().flex_col().gap_2();
    match kind {
        ManageKind::Rename { id, name } => {
            let (id, name, panel_for_click, view_for_click) =
                (*id, name.clone(), panel.clone(), view.clone());
            fields = fields
                .child(muted(format!(
                    "{}「{name}」 · #{}",
                    pick(lang, "重命名云端播放集", "Rename cloud playset"),
                    id
                )))
                .child(muted(pick(lang,
                    "切换账号、名称或归属会阻止写入。新名称写回云端后重新读取列表核对。",
                    "A changed account, name or ownership blocks the write. The new name is verified by reading the cloud list again.")))
                .child(Input::new(&state.action_input)
                    .aria_label(pick(lang, "新云端播放集名称", "New cloud playset name"))
                    .w_full())
                .child(kit_button("paradox-manage-rename-confirm", ButtonKind::Primary)
                    .label(pick(lang, "确认重命名并核对", "Rename and verify"))
                    .disabled(state.busy)
                    .on_click(move |_, _, app| {
                        let new_name = selected_action_input(&panel_for_click.read(app), app);
                        let _ = view_for_click.update(app, |this, cx| {
                            this.run_paradox_sync(panel_for_click.clone(), Work::Rename(id, name.clone(), new_name), cx);
                        });
                    }));
        }
        ManageKind::Delete { id, name } => {
            let (id, name, panel_for_click, view_for_click) =
                (*id, name.clone(), panel.clone(), view.clone());
            fields = fields
                .child(muted(format!(
                    "{}「{name}」 · #{}",
                    pick(lang, "删除云端播放集", "Delete cloud playset"),
                    id
                )))
                .child(muted(pick(lang,
                    "删除此账号的私人云端播放集并解除对应绑定。本地播放集及已下载文件会保留。请输入目标名称确认。",
                    "Deletes the private cloud playset in this account and removes its links. Local playsets and downloaded files are kept. Type the target name to confirm.")))
                .child(Input::new(&state.action_input)
                    .aria_label(pick(lang, "输入要删除的播放集名称", "Type the playset name to confirm deletion"))
                    .w_full())
                .child(kit_button("paradox-manage-delete-confirm", ButtonKind::Primary)
                    .label(pick(lang, "确认删除并核对", "Delete and verify"))
                    .disabled(state.busy)
                    .on_click(move |_, _, app| {
                        if !confirm_delete_matches(panel_for_click.read(app), &name, app) {
                            panel_for_click.update(app, |state, cx| {
                                state.notice = Some((pick(lang, "请输入与目标完全一致的播放集名称。", "Enter the exact name of the cloud playset.").into(), Tone::Gold));
                                cx.notify();
                            });
                            return;
                        }
                        let _ = view_for_click.update(app, |this, cx| {
                            this.run_paradox_sync(panel_for_click.clone(), Work::Delete(id, name.clone()), cx);
                        });
                    }));
        }
        ManageKind::Share { set } => {
            let (target, panel_for_click, view_for_click) =
                (set.clone(), panel.clone(), view.clone());
            fields = fields
                .child(muted(format!(
                    "{}「{}」 · #{} · {}",
                    pick(lang, "公开分享云端播放集", "Share cloud playset publicly"),
                    set.name,
                    set.id,
                    pick(lang, "V1 将公开此私人集", "This publishes the private set as V1")
                )))
                .child(muted(pick(lang,
                    "将按 SDK 2.5.0 的播放集发布接口生成第一公开版本。发布后，其他玩家可按作者查找并导入；会先核对云端状态变为公开且存在公开版本。",
                    "The SDK 2.5.0 publishing API creates the first public version. Other players can then find and import it by creator. Readback must show a public set with a public version.")))
                .child(muted(pick(lang, "分享说明（可选）", "Share description (optional)")))
                .child(Input::new(&state.description_input)
                    .aria_label(pick(lang, "分享说明", "Share description"))
                    .w_full())
                .child(kit_button("paradox-manage-share-confirm", ButtonKind::Primary)
                    .label(pick(lang, "确认公开分享并核对", "Publish publicly and verify"))
                    .disabled(state.busy)
                    .on_click(move |_, _, app| {
                        let description = panel_for_click.read(app).description_input.read(app).value().to_string();
                        let _ = view_for_click.update(app, |this, cx| {
                            this.run_paradox_sync(panel_for_click.clone(), Work::Share(target.clone(), description.clone()), cx);
                        });
                    }));
        }
        ManageKind::Import { set } => {
            let (target, panel_for_click, view_for_click) =
                (set.clone(), panel.clone(), view.clone());
            fields = fields
                .child(muted(format!(
                    "{}「{}」 · #{} · V{} · {}",
                    pick(lang, "导入分享的云端播放集", "Import shared cloud playset"),
                    set.name,
                    set.id,
                    set.latest_public_version,
                    set.author
                )))
                .child(muted(pick(lang,
                    "将导入该分享版本为当前 Paradox 账号的私人副本，并核对新目标确为当前账号所有。名称在导入前的新预览中填写。",
                    "Imports the shared version as a private copy owned by the signed-in Paradox account and verifies the new target. Enter the new privately owned name before importing.")))
                .child(Input::new(&state.action_input)
                    .aria_label(pick(lang, "私人副本名称", "Private copy name"))
                    .w_full())
                .child(kit_button("paradox-manage-import-confirm", ButtonKind::Primary)
                    .label(pick(lang, "确认导入为私人副本", "Import as private copy"))
                    .disabled(state.busy)
                    .on_click(move |_, _, app| {
                        let new_name = selected_action_input(&panel_for_click.read(app), app);
                        let _ = view_for_click.update(app, |this, cx| {
                            this.run_paradox_sync(panel_for_click.clone(), Work::Import(target.clone(), new_name.clone()), cx);
                        });
                    }));
        }
        ManageKind::FindShared => {
            let (panel_for_click, view_for_click) = (panel.clone(), view.clone());
            fields = fields
                .child(muted(pick(lang,
                    "输入 Paradox 作者用户 ID，读取该作者公开分享的播放集。只有带公开版本的分享项可导入。",
                    "Enter a Paradox creator user ID to list publicly shared playsets. Only public entries with a public version can be imported.")))
                .child(Input::new(&state.creator_input)
                    .aria_label(pick(lang, "作者用户 ID", "Creator user ID"))
                    .w_full())
                .child(kit_button("paradox-manage-find-shared", ButtonKind::Secondary)
                    .label(pick(lang, "读取作者分享项", "Load creator's shared sets"))
                    .on_click(move |_, _, app| {
                        let creator = input_value(&panel_for_click.read(app).creator_input, app);
                        let _ = view_for_click.update(app, |this, cx| {
                            this.run_paradox_sync(panel_for_click.clone(), Work::FindShared(creator.clone()), cx);
                        });
                    }));
            for (index, set) in state.shared.iter().enumerate() {
                let (target, panel_for_click) = (set.clone(), panel.clone());
                fields = fields.child(div().id(("paradox-shared-set", index))
                    .flex().items_center().justify_between().gap_2().py_1()
                    .child(format!("{} · #{} · {} · {}", set.name, set.id, set.latest_public_version, set.author))
                    .child(kit_button(("paradox-shared-import", index), ButtonKind::Ghost)
                        .label(pick(lang, "导入", "Import"))
                        .disabled(target.latest_public_version.is_empty() || set.state != "Public")
                        .on_click(move |_, window, app| {
                            panel_for_click.update(app, |state, cx| {
                                state.manage = Some(ManageKind::Import { set: target.clone() });
                                state.action_input.update(cx, |input, cx| {
                                    input.set_value(format!("{} (copy)", target.name), window, cx);
                                });
                                cx.notify();
                            });
                        })));
            }
        }
    }
    fields
}

fn skyve_export(panel: &Entity<Panel>, view: &WeakEntity<AppView>, lang: Lang, count: usize) -> impl IntoElement {
    let (panel, view) = (panel.clone(), view.clone());
    kit_button("paradox-export-skyve", ButtonKind::Ghost)
        .label(format!("{}（{count}）", pick(lang, "导出到 Skyve", "Export for Skyve")))
        .on_click(move |_, _, app| {
            let state = panel.read(app);
            let document = skyve_document(&state.set.name, &state.skyve_items);
            let _ = view.update(app, |this, cx| {
                let path = this.data_root.join("exports").join(format!(
                    "skyve-missing-{}-{}.json", crate::store::now_ms(), std::process::id()
                ));
                let result = serde_json::to_vec_pretty(&document)
                    .map_err(|error| AppError::io("Skyve playset", error))
                    .and_then(|bytes| crate::settings::atomic_write(&path, &bytes));
                match result {
                    Ok(()) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
                        this.notify_toast(pick(lang,
                            "已导出并复制路径。在 Skyve 的播放集页面导入此文件。",
                            "Exported and copied the path. Import this file from Skyve Playsets.",
                        ), Tone::Green, cx);
                    }
                    Err(error) => this.notify_toast(error.message, Tone::Red, cx),
                }
            });
        })
}

fn can_apply(plan: &PresentedPlan, choice: ConflictResolution) -> bool {
    sync::resolve_sync(&plan.plan, choice)
        .is_ok_and(|decision| matches!(decision, SyncDecision::Merged(merge) if merge.cloud == plan.plan.cloud))
}

fn retry_download_button(panel: &Entity<Panel>, view: &WeakEntity<AppView>, id: i32, lang: Lang) -> impl IntoElement {
    let (panel, view) = (panel.clone(), view.clone());
    kit_button("paradox-download-retry", ButtonKind::Ghost)
        .label(pick(lang, "重试失败项", "Retry failed"))
        .on_click(move |_, _, app| {
            let _ = view.update(app, |this, cx| {
                this.run_paradox_sync(panel.clone(), Work::RetryDownload(id), cx);
            });
        })
}

fn download_skips(state: &Panel, plan: &MissingPlan, lang: Lang) -> Vec<(String, &'static str)> {
    let items: HashMap<_, _> = plan.items.iter().map(|item| (&item.key, item)).collect();
    let mut skipped = Vec::new();
    let mut shown = HashSet::new();
    for (key, name, enabled) in &state.missing_rows {
        let item = key.as_ref().and_then(|key| items.get(key));
        let reason = match item {
            Some(item) if !item.enabled => pick(lang, "已停用", "Disabled"),
            Some(item) if item.installed => pick(lang, "重新扫描已找到文件", "Files found on rescan"),
            Some(item) if item.status == PlanStatus::BlockedUnknownSubscription => {
                shown.insert(&item.key);
                pick(lang, "订阅状态待确认", "Subscription state unknown")
            }
            Some(_) => continue,
            None if !enabled => pick(lang, "已停用", "Disabled"),
            None if key.is_none() => pick(lang, "来源不支持", "Unsupported source"),
            None => pick(lang, "重扫后不在下载范围", "Outside download scope after rescan"),
        };
        skipped.push((name.clone(), reason));
    }
    skipped.extend(plan.items.iter()
        .filter(|item| item.status == PlanStatus::BlockedUnknownSubscription && !shown.contains(&item.key))
        .map(|item| (
            item.display_name.clone().unwrap_or_else(|| format!("Paradox Mod #{}", item.key.mod_id)),
            pick(lang, "订阅状态待确认", "Subscription state unknown"),
        )));
    skipped
}

fn render_panel(
    panel: &Entity<Panel>,
    view: &WeakEntity<AppView>,
    lang: Lang,
    height: Pixels,
    app: &App,
) -> AnyElement {
    let state = panel.read(app);
    let mut body = div()
        .size_full()
        .min_h_0()
        .flex()
        .flex_col()
        .gap_3()
        .pb_3()
        .when(state.download.is_none(), |body| body.child(div().text_lg().child(state.set.name.clone())));
    if !state.busy && state.download.is_none() && !state.skyve_items.is_empty() {
        body = body.child(div().flex().child(skyve_export(panel, view, lang, state.skyve_items.len())));
    }
    if !sdk::host_available() {
        return body
            .child(
                Alert::info(
                    "paradox-sdk-unavailable",
                    pick(
                        lang,
                        "缺少 Paradox SDK 宿主，请重新安装或解压完整的 PdxNext。",
                        "Paradox SDK host is unavailable.",
                    ),
                )
                .w_full(),
            )
            .into_any_element();
    }
    if let Some((message, tone)) = &state.notice {
        let alert = match *tone {
            Tone::Red => Alert::error("paradox-panel-notice-alert", message.clone()),
            Tone::Gold => Alert::warning("paradox-panel-notice-alert", message.clone()),
            Tone::Green => Alert::success("paradox-panel-notice-alert", message.clone()),
            Tone::Blue | Tone::Neutral | Tone::Accent => {
                Alert::info("paradox-panel-notice-alert", message.clone())
            }
        }
        .w_full();
        body = body.child(div().id("paradox-panel-notice").child(alert));
        if message == sdk::LEGAL_PENDING {
            let view = view.clone();
            let game = state.set.game_id.clone();
            body = body.child(kit_button("cloud-legal", ButtonKind::Secondary)
                .label(pick(lang, "查看法律文件", "Review documents"))
                .on_click(move |_, window, app| {
                    let _ = view.update(app, |this, cx| this.open_paradox_legal(game.clone(), window, cx));
                }));
        }
    }
    if state.busy {
        let message = match state.progress {
            Some((installed, failed, total)) => match lang {
                Lang::Zh => format!("下载队列 · 已安装 {installed} / {total} · 失败 {failed}"),
                Lang::En => {
                    format!("Download queue · {installed} / {total} installed · {failed} failed")
                }
            },
            None => state.busy_message.into(),
        };
        return body.child(muted(message)).into_any_element();
    }
    if state.needs_account {
        let view = view.clone();
        return body.child(kit_button("paradox-download-account", ButtonKind::Primary)
            .label(pick(lang, "前往账号设置", "Open account settings"))
            .on_click(move |_, window, app| {
                window.close_sheet(app);
                let _ = view.update(app, |this, cx| this.goto(Route::Accounts, window, cx));
            }))
            .into_any_element();
    }
    if let Some((id, preview)) = &state.unsubscribe {
        let id = *id;
        let preview = preview.clone();
        let mut refs = div()
            .id("paradox-unsubscribe-refs")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(format!(
                "Paradox Mod #{} · {} #{id}",
                preview.key.mod_id,
                pick(lang, "目标云端集", "Target cloud playset")
            ));
        for (other_id, name) in &preview.cloud_memberships {
            refs = refs.child(format!(
                "{} · {name} · #{other_id}",
                pick(lang, "云端播放集", "Cloud playset")
            ));
        }
        for (_, name) in &preview.local_memberships {
            refs = refs.child(format!(
                "{} · {name}",
                pick(lang, "本地播放集", "Local playset")
            ));
        }
        let (confirm_view, confirm_panel, cancel_panel) =
            (view.clone(), panel.clone(), panel.clone());
        return body.child(refs)
            .child(muted(pick(lang,
                "退订只移除此云端播放集的订阅，游戏文件和本地播放集保留。",
                "Unsubscribe removes the subscription from this cloud playset. Local playsets and game files are retained.",
            )))
            .child(div().flex().gap_2()
                .child(kit_button("paradox-unsubscribe-confirm", ButtonKind::Secondary)
                    .label(pick(lang, "确认退订", "Confirm unsubscribe"))
                    .on_click(move |_, _, app| {
                        let _ = confirm_view.update(app, |this, cx| this.run_paradox_sync(
                            confirm_panel.clone(), Work::ConfirmUnsubscribe(id, preview.clone()), cx,
                        ));
                    }))
                .child(kit_button("paradox-unsubscribe-cancel", ButtonKind::Ghost)
                    .label(pick(lang, "返回", "Back"))
                    .on_click(move |_, _, app| cancel_panel.update(app, |state, cx| {
                        state.unsubscribe = None;
                        cx.notify();
                    }))))
            .into_any_element();
    }
    if let Some((binding, plan)) = &state.download {
        let mut selected_plan = plan.clone();
        for item in &mut selected_plan.items {
            if state.excluded.contains(&item.key) || item.status == PlanStatus::BlockedUnknownSubscription {
                item.status = PlanStatus::Excluded;
            }
        }
        let selected_count = selected_plan.selected().len();
        let id = binding.cloud_playset_id.parse::<i32>().unwrap_or_default();
        let target_name = state.cloud.iter().find(|set| set.id == id).map(|set| set.name.clone())
            .unwrap_or_else(|| format!("{} #{id}", pick(lang, "已绑定", "Linked")));
        let entries: Vec<_> = plan.items.iter()
            .filter(|item| matches!(item.status, PlanStatus::Repair | PlanStatus::Subscribe))
            .collect();
        let total = entries.len();
        let skipped = download_skips(state, plan, lang);
        let skipped_count = skipped.len();
        let typography = theme::typography();
        let row_height = px((typography.body() + typography.helper() + 18.).max(54.));
        let list_height = row_height * total.min(6) as f32;
        let mut rows = div()
            .id("paradox-download-items")
            .h(list_height.min((height - px(270.)).max(row_height)))
            .rounded_md().border_1().border_color(rgb(theme::BORDER()))
            .min_h_0()
            .overflow_y_scrollbar();
        for (index, item) in entries.iter().enumerate() {
            let selected = !state.excluded.contains(&item.key);
            let (key, panel) = (item.key.clone(), panel.clone());
            let title = item.display_name.clone().unwrap_or_else(|| format!("Paradox Mod #{}", item.key.mod_id));
            let status = match item.status {
                PlanStatus::Repair => pick(lang, "修复下载", "Repair download"),
                PlanStatus::Subscribe => pick(lang, "订阅并下载", "Subscribe and download"),
                _ => pick(lang, "待核对", "Check required"),
            };
            let mod_id = item.key.mod_id.clone();
            let selection_label = title.clone();
            rows = rows.child(
                div().id(("paradox-download-item", index)).h(row_height).px_3()
                    .flex().items_center().gap_3()
                    .when(index > 0, |row| row.border_t_1().border_color(rgb(theme::BORDER())))
                    .hover(|row| row.bg(rgb(theme::SURFACE_HI())))
                    .child(Checkbox::new(("paradox-download-check", index))
                        .checked(selected).aria_label(selection_label)
                        .on_change(move |checked, _, app| panel.update(app, |state, cx| {
                            if *checked { state.excluded.remove(&key); } else { state.excluded.insert(key.clone()); }
                            cx.notify();
                        })))
                    .child(div().min_w_0().flex_1().flex().flex_col()
                        .child(div().truncate().text_size(px(typography.body())).child(title))
                        .child(muted(format!("#{mod_id}"))))
                    .child(div().flex_shrink_0().rounded_md().bg(rgb(theme::SURFACE_HI())).px_2().py_1()
                        .child(muted(status))),
            );
        }
        let all_keys = entries.iter().map(|item| item.key.clone()).collect::<Vec<_>>();
        let all_selected = total != 0 && selected_count == total;
        let toggle_panel = panel.clone();
        let skipped_panel = panel.clone();
        let cloud_panel = panel.clone();
        let (view, panel) = (view.clone(), panel.clone());
        let summary = match lang {
            Lang::Zh => format!("已选 {selected_count} / 可下载 {total}"),
            Lang::En => format!("{selected_count} selected / {total} available"),
        };
        let mut skipped_list = div().id("paradox-download-skipped-items")
            .max_h(px(124.)).overflow_y_scrollbar();
        if state.show_skipped {
            for (index, (name, reason)) in skipped.into_iter().enumerate() {
                skipped_list = skipped_list.child(
                    div().id(("paradox-download-skipped-item", index)).py_1()
                        .child(format!("{name} · {reason}")),
                );
            }
        }
        return body
            .child(div().flex().flex_col().gap_1()
                .child(muted(format!("{} · {}", pick(lang, "本地", "Local"), state.set.name)))
                .child(div().truncate().text_base().font_semibold()
                    .child(format!("{} · {target_name}", pick(lang, "目标云端播放集", "Cloud target")))))
            .when(entries.iter().any(|item| item.status == PlanStatus::Subscribe), |body| {
                body.child(muted(pick(lang, "需要订阅的 Mod 会加入目标云端集。", "New subscriptions are added to the target cloud playset.")))
            })
            .child(div().flex().items_center().justify_between()
                .child(kit_button("paradox-download-all", ButtonKind::Ghost)
                    .label(if all_selected { pick(lang, "取消全选", "Clear selection") } else { pick(lang, "全选", "Select all") })
                    .disabled(total == 0)
                    .on_click(move |_, _, app| toggle_panel.update(app, |state, cx| {
                        state.excluded.clear();
                        if all_selected { state.excluded.extend(all_keys.iter().cloned()); }
                        cx.notify();
                    })))
                .child(muted(summary)))
            .when(total == 0, |body| body.child(muted(pick(lang, "没有符合条件的缺失 Mod。", "No eligible missing mods."))))
            .when(total > 0, |body| body.child(rows))
            .when(skipped_count > 0, |body| body.child(
                kit_button("paradox-download-skipped", ButtonKind::Ghost)
                    .label(format!("{}（{skipped_count}）", if state.show_skipped {
                        pick(lang, "收起跳过项", "Hide skipped mods")
                    } else {
                        pick(lang, "查看跳过项", "Show skipped mods")
                    }))
                    .on_click(move |_, _, app| skipped_panel.update(app, |state, cx| {
                        state.show_skipped = !state.show_skipped;
                        cx.notify();
                    }))
            ))
            .when(state.show_skipped, |body| body.child(skipped_list))
            .child(div().flex().flex_wrap().justify_end().gap_2().pt_3().pb_2().mt_1().border_t_1().border_color(rgb(theme::BORDER()))
                .when(state.fill_missing && state.queued, |buttons| buttons.child(
                    retry_download_button(&panel, &view, id, lang)
                ))
                .when(!state.skyve_items.is_empty(), |buttons| buttons.child(
                    skyve_export(&panel, &view, lang, state.skyve_items.len())
                ))
                .when(state.only_mod.is_some(), |buttons| buttons.child(
                    kit_button("paradox-download-cloud-playset", ButtonKind::Ghost)
                        .label(pick(lang, "云端播放集", "Cloud playset"))
                        .on_click(move |_, _, app| cloud_panel.update(app, |state, cx| {
                            state.download = None;
                            cx.notify();
                        }))
                ))
                .child(kit_button("paradox-download-cancel", ButtonKind::Secondary)
                    .label(pick(lang, "取消", "Cancel"))
                    .on_click(|_, window, app| window.close_sheet(app)))
                .child(kit_button("paradox-download-execute", ButtonKind::Primary)
                    .label(format!("{}（{selected_count}）", pick(lang, "开始下载", "Download")))
                    .disabled(selected_count == 0)
                    .on_click(move |_, _, app| {
                        let _ = view.update(app, |this, cx| this.run_paradox_sync(panel.clone(),
                            Work::ExecuteDownload(id, Box::new(selected_plan.clone())), cx));
                    })))
            .into_any_element();
    }
    if let Some(preview) = &state.upload {
        let skipped = preview.skipped.len();
        let mut body = body
            .child(muted(format!(
                "{} · {}",
                pick(lang, "新云端播放集名称", "New cloud playset name"),
                preview.cloud_name
            )))
            .child(div().flex().flex_col().gap_1()
                .child(muted(format!(
                    "{} {} · {} {}",
                    pick(lang, "将上传", "Upload"),
                    preview.items.len(),
                    pick(lang, "将跳过", "Skip"),
                    skipped
                ))))
            .child(muted(pick(lang,
                "启停状态和加载顺序会写入新集，并在完成后逐项读回核对。现有绑定不会改变。",
                "Enabled states and load order are written to the new playset and verified by readback. Existing bindings stay unchanged.")));
        let mut rows = div()
            .id("paradox-upload-items")
            .max_h(px(220.))
            .overflow_y_scrollbar()
            .flex()
            .flex_col();
        for (index, item) in preview.items.iter().enumerate() {
            rows = rows.child(div().id(("paradox-upload-item", index)).py_1().child(format!(
                "{} · #{} · {} · {}",
                item.name,
                item.id,
                if item.enabled { pick(lang, "启用", "Enabled") } else { pick(lang, "停用", "Disabled") },
                item.order
            )));
        }
        body = body.child(rows);
        if skipped > 0 {
            let mut shown = div()
                .id("paradox-upload-skipped-items")
                .max_h(px(140.))
                .overflow_y_scrollbar()
                .flex()
                .flex_col();
            shown = shown.child(muted(format!(
                "{} {}",
                pick(lang, "跳过项", "Skipped entries"),
                skipped
            )));
            for (index, item) in preview.skipped.iter().enumerate() {
                let reason = match item.reason {
                    UploadSkipReason::NotParadox => pick(lang, "并非 Paradox Mod", "Not a Paradox mod"),
                    UploadSkipReason::InvalidId => pick(lang, "ID 无效", "Invalid ID"),
                    UploadSkipReason::Duplicate => pick(lang, "播放集中的重复项", "Duplicate in playset"),
                };
                shown = shown.child(div().id(("paradox-upload-skipped", index)).py_1()
                    .child(format!("{} · {reason}", item.name)));
            }
            body = body.child(shown);
        }
        let (confirm_panel, cancel_panel, confirm_view) =
            (panel.clone(), panel.clone(), view.clone());
        let chosen = preview.clone();
        return body.child(div().flex().flex_wrap().justify_end().gap_2().pt_3()
            .child(kit_button("paradox-upload-cancel", ButtonKind::Ghost)
                .label(pick(lang, "取消", "Cancel"))
                .on_click(move |_, _, app| cancel_panel.update(app, |state, cx| {
                    state.upload = None;
                    cx.notify();
                })))
            .child(kit_button("paradox-upload-confirm", ButtonKind::Primary)
                .label(pick(lang, "确认上传到新的云端播放集", "Confirm upload to new cloud playset"))
                .disabled(preview.items.is_empty())
                .on_click(move |_, _, app| {
                    let preview = chosen.clone();
                    let _ = confirm_view.update(app, |this, cx| {
                        this.run_paradox_sync(confirm_panel.clone(), Work::ExecuteUpload(Box::new(preview)), cx)
                    });
                })))
            .into_any_element();
    }
    if let Some(kind) = &state.manage {
        let mut header = div().flex().items_center().justify_between().gap_2()
            .child(div().font_semibold().child(match kind {
                ManageKind::Rename { .. } => pick(lang, "管理云端播放集 · 重命名", "Manage cloud playset · Rename"),
                ManageKind::Delete { .. } => pick(lang, "管理云端播放集 · 删除", "Manage cloud playset · Delete"),
                ManageKind::Share { .. } => pick(lang, "管理云端播放集 · 分享", "Manage cloud playset · Share"),
                ManageKind::Import { .. } => pick(lang, "管理云端播放集 · 导入", "Manage cloud playset · Import"),
                ManageKind::FindShared => pick(lang, "导入分享的云端播放集", "Import a shared cloud playset"),
            }));
        let cancel_panel = panel.clone();
        header = header.child(kit_button("paradox-manage-back", ButtonKind::Ghost)
            .label(pick(lang, "返回云端列表", "Back to cloud playsets"))
            .on_click(move |_, _, app| cancel_panel.update(app, |state, cx| {
                state.manage = None;
                cx.notify();
            })));
        return body.child(header)
            .child(manage_fields(state, kind, lang, panel, view))
            .into_any_element();
    }
    if let Some(plan) = &state.plan {
        let mut details = div()
            .id("paradox-sync-differences")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar();
        let local = &plan.plan.local.entries;
        let cloud = &plan.plan.cloud.entries;
        let local_by_id: HashMap<_, _> = local.iter()
            .filter(|entry| entry.platform == sync::Platform::Paradox)
            .map(|entry| (&entry.id, entry.enabled)).collect();
        let cloud_by_id: HashMap<_, _> = cloud.iter().map(|entry| (&entry.id, entry.enabled)).collect();
        let local_order = local.iter().filter(|entry| local_by_id.contains_key(&entry.id)
            && entry.platform == sync::Platform::Paradox && cloud_by_id.contains_key(&entry.id))
            .map(|entry| &entry.id);
        let cloud_order = cloud.iter().filter(|entry| local_by_id.contains_key(&entry.id))
            .map(|entry| &entry.id);
        let mut differences = 0;
        for entry in cloud {
            let label = match local_by_id.get(&entry.id) {
                None => pick(lang, "仅云端有", "Cloud only"),
                Some(enabled) if *enabled != entry.enabled => if entry.enabled {
                    pick(lang, "云端已启用，本地已停用", "Enabled in cloud, disabled locally")
                } else {
                    pick(lang, "云端已停用，本地已启用", "Disabled in cloud, enabled locally")
                },
                _ => continue,
            };
            differences += 1;
            details = details.child(div().py_1().child(format!("Paradox Mod #{} · {label}", entry.id)));
        }
        for entry in local.iter().filter(|entry| entry.platform == sync::Platform::Paradox) {
            if !cloud_by_id.contains_key(&entry.id) {
                differences += 1;
                details = details.child(div().py_1().child(format!("Paradox Mod #{} · {}", entry.id,
                    pick(lang, "仅本地有", "Local only"))));
            }
        }
        if !local_order.eq(cloud_order) {
            differences += 1;
            details = details.child(div().py_1().child(pick(lang, "共有 Mod 的加载顺序不同", "Shared mods have different load orders")));
        }
        if differences == 0 && plan.plan.conflicts.is_empty() {
            details = details.child(pick(
                lang,
                "两边的 Paradox Mod 一致。",
                "Paradox mods match in both playsets.",
            ));
        }
        for (index, conflict) in plan.plan.conflicts.iter().enumerate() {
            details = details.child(
                div()
                    .id(("paradox-sync-difference", index))
                    .py_2()
                    .child(conflict_text(conflict, lang)),
            );
        }
        let mut buttons = div().flex().flex_wrap().gap_2();
        let options = if plan.plan.has_conflicts() {
            vec![
                (
                    ConflictResolution::KeepLocal,
                    pick(lang, "保留本地", "Keep local"),
                ),
                (
                    ConflictResolution::UseCloud,
                    pick(lang, "应用到本地", "Apply to local"),
                ),
            ]
        } else {
            vec![(
                ConflictResolution::UseCloud,
                pick(lang, "应用到本地", "Apply to local"),
            )]
        };
        let mut can_write_cloud = false;
        let target_id = plan.binding.cloud_playset_id.parse::<i32>().ok();
        let is_bound = target_id.is_some_and(|id| state.bound == Some(id));
        if let Some(id) = target_id.filter(|_| !is_bound) {
            let (panel, view) = (panel.clone(), view.clone());
            buttons = buttons.child(
                kit_button("paradox-sync-bind", ButtonKind::Primary)
                    .label(pick(lang, "绑定此云端播放集", "Link this cloud playset"))
                    .on_click(move |_, _, app| {
                        let _ = view.update(app, |this, cx| this.run_paradox_sync(panel.clone(), Work::Bind(id), cx));
                    }),
            );
        }
        for (choice, label) in options {
            let enabled = can_apply(plan, choice);
            can_write_cloud |= !enabled;
            let (panel, view, plan) = (panel.clone(), view.clone(), plan.clone());
            buttons = buttons.child(
                kit_button(label, ButtonKind::Secondary)
                    .label(label)
                    .disabled(!enabled || !is_bound)
                    .on_click(move |_, _, app| {
                        let _ = view.update(app, |this, cx| {
                            this.run_paradox_sync(
                                panel.clone(),
                                Work::Apply(Box::new(plan.clone()), choice),
                                cx,
                            )
                        });
                    }),
            );
        }
        buttons = buttons.child(
            kit_button("paradox-sync-defer", ButtonKind::Ghost)
                .label(pick(lang, "返回云端列表", "Back to cloud playsets"))
                .on_click({
                    let panel = panel.clone();
                    move |_, _, app| {
                        panel.update(app, |state, cx| {
                            state.plan = None;
                            cx.notify();
                        })
                    }
                }),
        );
        return body
            .when_some(state.cloud.iter().find(|set| Some(set.id) == target_id), |body, target| {
                body.child(muted(format!("{} · {} · #{}", pick(lang, "云端目标", "Cloud target"), target.name, target.id)))
            })
            .child(details)
            .when(can_write_cloud, |body| {
                body.child(muted(pick(
                    lang,
                    "此同步结果会改动现有云端播放集，当前未开放覆盖。现有集保持不变；如需保留本地内容，可使用“上传为新的云端播放集”新建副本。",
                    "This sync result would change the existing cloud playset, and overwriting is not available. The existing playset stays unchanged; use Upload as a new cloud playset to create a copy.",
                )))
            })
            .child(buttons)
            .into_any_element();
    }
    let cloud_row_height = px(theme::typography().control_height() + 17.);
    let cloud_list_height = cloud_row_height * state.cloud.len().max(1) as f32;
    let mut list = div()
        .id("paradox-sync-cloud-list")
        .h(cloud_list_height.min((height - px(390.)).max(cloud_row_height)))
        .min_h_0()
        .overflow_y_scrollbar();
    let download_target = state.fill_missing || state.only_mod.is_some();
    let mut name_counts = HashMap::new();
    for set in &state.cloud {
        *name_counts.entry(set.name.as_str()).or_insert(0usize) += 1;
    }
    for set in &state.cloud {
        let (selection_panel, id) = (panel.clone(), set.id);
        let selected = state.selected_cloud == Some(id);
        let linked = state.bound == Some(id);
        let caption = if name_counts[set.name.as_str()] > 1 {
            format!("{} (#{id})", set.name)
        } else {
            set.name.clone()
        };
        let count = match lang {
            Lang::Zh => format!("{} 个 Mod", set.count),
            Lang::En => format!("{} mods", set.count),
        };
        let shared_public = set.shared_public();
        let mut row = div().id(("paradox-sync-set", id as usize))
            .flex().flex_wrap().items_center().gap_3().px_3().py_2()
            .border_b_1().border_color(rgb(theme::BORDER()))
            .when(selected, |row| row.bg(rgb(theme::SURFACE_ACTIVE())))
            .child(div().flex_1().min_w_0().flex().child(
                kit_button(("paradox-sync-select", id as usize), ButtonKind::Ghost)
                    .label(caption)
                    .max_w_full()
                    .disabled(state.bound.is_some_and(|bound| bound != id))
                    .on_click(move |_, _, app| selection_panel.update(app, |state, cx| {
                        state.selected_cloud = Some(id);
                        cx.notify();
                    }))
            ))
            .child(muted(count))
            .when(linked, |row| row.child(pick(lang, "已绑定", "Linked")));
        if !shared_public && set.owned_private() {
                let (rename_panel, rename_view) = (panel.clone(), view.clone());
                let rename_set = set.clone();
                row = row.child(kit_button(("paradox-manage-rename-open", id as usize), ButtonKind::Ghost)
                    .label(pick(lang, "重命名", "Rename"))
                    .disabled(state.busy)
                    .on_click(move |_, window, app| {
                        let _ = rename_view.update(app, |_, cx| {
                            rename_panel.update(cx, |state, cx| {
                                state.manage = Some(ManageKind::Rename {
                                    id: rename_set.id,
                                    name: rename_set.name.clone(),
                                });
                                state.action_input.update(cx, |input, cx| {
                                    input.set_value(rename_set.name.clone(), window, cx);
                                });
                                cx.notify();
                            });
                        });
                    }));
                let (share_panel, share_view) = (panel.clone(), view.clone());
                let share_set = set.clone();
                row = row.child(kit_button(("paradox-manage-share-open", id as usize), ButtonKind::Ghost)
                    .label(pick(lang, "公开分享", "Share"))
                    .disabled(state.busy)
                    .on_click(move |_, _, app| {
                        let _ = share_view.update(app, |_, cx| {
                            share_panel.update(cx, |state, cx| {
                                state.manage = Some(ManageKind::Share { set: share_set.clone() });
                                cx.notify();
                            });
                        });
                    }));
                let (delete_panel, delete_view) = (panel.clone(), view.clone());
                let delete_set = set.clone();
                row = row.child(kit_button(("paradox-manage-delete-open", id as usize), ButtonKind::Ghost)
                    .label(pick(lang, "删除", "Delete"))
                    .disabled(state.busy)
                    .on_click(move |_, window, app| {
                        let _ = delete_view.update(app, |_, cx| {
                            delete_panel.update(cx, |state, cx| {
                                state.manage = Some(ManageKind::Delete {
                                    id: delete_set.id,
                                    name: delete_set.name.clone(),
                                });
                                state.action_input.update(cx, |input, cx| {
                                    input.set_value(String::new(), window, cx);
                                });
                                cx.notify();
                            });
                        });
                    }));
        }
        list = list.child(row);
    }
    if state.cloud.is_empty() && state.notice.is_none() {
        list = list.child(pick(
            lang,
            "未找到可绑定的云端播放集。",
            "No cloud playsets are available to link.",
        ));
    }
    let mut buttons = div().flex().flex_wrap().gap_2();
    if let Some(id) = state.selected_cloud {
        let (view, panel) = (view.clone(), panel.clone());
        let bind_for_download = download_target && state.bound.is_none();
        buttons = buttons.child(
            kit_button("paradox-cloud-selection-action", ButtonKind::Primary)
                .label(if bind_for_download {
                    pick(lang, "绑定并预览下载", "Link and preview download")
                } else if download_target {
                    pick(lang, "预览下载", "Preview download")
                } else {
                    pick(lang, "查看差异", "Review differences")
                })
                .on_click(move |_, _, app| {
                    let _ = view.update(app, |this, cx| {
                        let work = if bind_for_download { Work::Bind(id) }
                            else if download_target { Work::PreviewDownload(id) }
                            else { Work::Inspect(id) };
                        this.run_paradox_sync(panel.clone(), work, cx);
                    });
                }),
        );
    }
    if state.bound.is_none() && state.cloud.is_empty() && state.owner.is_some() {
        if state.confirm_create {
            let name = cloud_name(&state.set);
            body = body.child(muted(match (lang, download_target) {
                (Lang::Zh, true) => format!("将新建空的云端播放集「{name}」，随后可预览要下载的 Mod。"),
                (Lang::En, true) => format!("Create an empty cloud playset named {name}, then preview the missing mods."),
                (Lang::Zh, false) => format!("将新建并绑定空的云端播放集「{name}」。"),
                (Lang::En, false) => format!("Create and link an empty cloud playset named {name}."),
            }));
            let (view, panel) = (view.clone(), panel.clone());
            buttons = buttons.child(kit_button("paradox-create-confirm", ButtonKind::Primary)
                .label(pick(lang, "确认新建云端播放集", "Confirm cloud playset creation"))
                .on_click(move |_, _, app| { let _ = view.update(app, |this, cx| this.run_paradox_sync(panel.clone(), Work::Create, cx)); }));
        } else {
            let panel = panel.clone();
            buttons = buttons.child(kit_button("paradox-create", ButtonKind::Secondary)
                .label(pick(lang, "新建云端播放集", "Create cloud playset"))
                .on_click(move |_, _, app| panel.update(app, |state, cx| { state.confirm_create = true; cx.notify(); })));
        }
    }
    if !download_target && state.set.game_id == "cities_skylines_2" && state.owner.is_some() {
        let (panel, view) = (panel.clone(), view.clone());
        buttons = buttons.child(kit_button("paradox-upload", ButtonKind::Secondary)
            .label(pick(lang, "上传为新的云端播放集", "Upload as a new cloud playset"))
            .on_click(move |_, _, app| {
                let _ = view.update(app, |this, cx| {
                    this.run_paradox_sync(panel.clone(), Work::PreviewUpload, cx)
                });
            }));
    }
    if !download_target && state.set.game_id == "cities_skylines_2" && state.owner.is_some() {
        let (panel, view) = (panel.clone(), view.clone());
        buttons = buttons.child(kit_button("paradox-manage-import-open", ButtonKind::Secondary)
            .label(pick(lang, "导入分享的播放集", "Import shared playset"))
            .disabled(state.busy)
            .on_click(move |_, _, app| {
                let _ = view.update(app, |_, cx| {
                    panel.update(cx, |state, cx| {
                        state.manage = Some(ManageKind::FindShared);
                        state.shared.clear();
                        cx.notify();
                    });
                });
            }));
    }
    if let Some(id) = state.bound {
        if state.fill_missing && state.queued {
            buttons = buttons.child(retry_download_button(panel, view, id, lang));
        }
        if let Some(key) = state.only_mod.clone() {
            let (action_view, action_panel) = (view.clone(), panel.clone());
            buttons = buttons.child(
                kit_button("paradox-unsubscribe-preview", ButtonKind::Ghost)
                    .label(pick(lang, "查看退订影响", "Review unsubscribe"))
                    .on_click(move |_, _, app| {
                        let _ = action_view.update(app, |this, cx| {
                            this.run_paradox_sync(
                                action_panel.clone(),
                                Work::PreviewUnsubscribe(id, key.clone()),
                                cx,
                            )
                        });
                    }),
            );
        }
        let (view, panel) = (view.clone(), panel.clone());
        buttons = buttons.child(
            kit_button("paradox-sync-unbind", ButtonKind::Ghost)
                .label(pick(lang, "解除绑定", "Unlink"))
                .on_click(move |_, _, app| {
                    let _ = view.update(app, |this, cx| {
                        this.run_paradox_sync(panel.clone(), Work::Unbind(id), cx)
                    });
                }),
        );
    }
    let (refresh_view, refresh_panel) = (view.clone(), panel.clone());
    let header = div().flex().items_center().justify_between().gap_2()
        .child(if download_target && state.bound.is_none() {
            pick(lang, "选择下载目标", "Choose a download target")
        } else {
            pick(lang, "我的云端播放集", "My cloud playsets")
        })
        .child(
        kit_button("paradox-sync-refresh", ButtonKind::Ghost)
            .label(pick(lang, "刷新", "Refresh"))
            .on_click(move |_, _, app| {
                let _ = refresh_view.update(app, |this, cx| {
                    this.run_paradox_sync(refresh_panel.clone(), Work::List, cx)
                });
            }),
    );
    body.child(header)
        .when(state.fill_missing && state.notice.as_ref().is_some_and(|(_, tone)| *tone == Tone::Red), |body| {
            let panel = panel.clone();
            let view = view.clone();
            body.child(kit_button("paradox-preview-retry", ButtonKind::Secondary)
                .label(pick(lang, "重试读取下载项", "Retry loading downloads"))
                .on_click(move |_, _, app| {
                    let _ = view.update(app, |this, cx| this.run_paradox_sync(panel.clone(), Work::OpenDownload, cx));
                }))
        })
        .when(state.fill_missing && state.bound.is_none() && state.selected_cloud.is_some(), |body| {
            body.child(muted(pick(lang, "绑定会保存此云端集为当前本地播放集的下载目标。",
                "Linking saves this cloud playset as the download target for the local playset.")))
        })
        .child(list)
        .child(buttons)
        .into_any_element()
}

fn conflict_text(conflict: &SyncConflict, lang: Lang) -> String {
    let entry_state = |state: &EntryState| match state.enabled {
        Some(true) => pick(lang, "启用", "Enabled"),
        Some(false) => pick(lang, "禁用", "Disabled"),
        None => pick(lang, "不在播放集", "Absent"),
    };
    match conflict {
        SyncConflict::Entry {
            id, local, cloud, ..
        } => format!(
            "Paradox Mod #{id}\n{} {} · {} {}",
            pick(lang, "本地", "Local"),
            entry_state(local),
            pick(lang, "云端", "Cloud"),
            entry_state(cloud)
        ),
        SyncConflict::Order { local, cloud, .. } => format!(
            "{}\n{} {}\n{} {}",
            pick(lang, "加载顺序冲突", "Load order conflict"),
            pick(lang, "本地", "Local"),
            local.join(" → "),
            pick(lang, "云端", "Cloud"),
            cloud.join(" → "),
        ),
    }
}

fn watch_queue(
    panel: Entity<Panel>,
    root: std::path::PathBuf,
    target: TargetKey,
    cx: &mut Context<AppView>,
) {
    let panel = panel.downgrade();
    cx.spawn(async move |_, cx| {
        let executor = cx.background_executor().clone();
        loop {
            executor.timer(std::time::Duration::from_millis(750)).await;
            let (root, target) = (root.clone(), target.clone());
            let progress = executor
                .spawn(async move { download_service::queue_progress(&root, &target).ok() })
                .await;
            let active = panel.update(cx, |panel, cx| {
                if !panel.busy {
                    return false;
                }
                if panel.progress != progress {
                    panel.progress = progress;
                    cx.notify();
                }
                true
            });
            if !matches!(active, Ok(true)) {
                break;
            }
        }
    })
    .detach();
}

fn sync_error(error: &AppError, lang: Lang) -> String {
    if error.message == sdk::LEGAL_PENDING {
        return error.message.clone();
    }
    match error.kind {
        ErrorKind::Permission => pick(
            lang,
            "请在「设置 → 账号」检查 Paradox 登录状态。",
            "Check your Paradox session in Settings → Account.",
        )
        .into(),
        ErrorKind::NotFound if !sdk::host_available() => pick(
            lang,
            "缺少 Paradox SDK 宿主，请重新安装或解压完整的 PdxNext。",
            "Paradox SDK host is unavailable.",
        )
        .into(),
        _ => error.message.clone(),
    }
}
