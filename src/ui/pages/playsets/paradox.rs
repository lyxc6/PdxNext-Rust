use crate::contracts::{AppError, ErrorKind, PlaySet, Route};
use crate::paradox_mods::{
    download_service,
    downloads::{MissingPlan, ModKey, PlanStatus, TargetKey},
    sdk::{self, CloudPlayset},
    service::{client, PlaysetBackend},
    sync::{self, ConflictResolution, EntryState, SyncBinding, SyncConflict, SyncDecision},
    sync_store::{PresentedPlan, SyncBackend, SyncOrchestrator, SyncOutcome, SyncStore},
};
use crate::ui::shared::{kit_button, muted, pick, ButtonKind, Lang, Tone};
use crate::ui::shell::AppView;
use gpui_kit::base::{Disableable as _, StyledExt as _};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{checkbox::Checkbox, WindowExt as _};
use crate::ui::theme;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashSet;

struct Panel {
    set: PlaySet,
    skyve_items: Vec<(String, String)>,
    only_mod: Option<ModKey>,
    fill_missing: bool,
    confirm_create: bool,
    owner: Option<(String, u64)>,
    cloud: Vec<CloudPlayset>,
    bound: Option<i32>,
    plan: Option<PresentedPlan>,
    download: Option<(SyncBinding, MissingPlan)>,
    unsubscribe: Option<(i32, download_service::UnsubscribePlan)>,
    excluded: HashSet<ModKey>,
    queued: bool,
    busy: bool,
    needs_account: bool,
    progress: Option<(usize, usize, usize)>,
    notice: Option<(String, Tone)>,
}

enum Work {
    List,
    Inspect(i32),
    Create,
    Apply(Box<PresentedPlan>, ConflictResolution),
    Unbind(i32),
    PreviewDownload(i32),
    ExecuteDownload(i32, Box<MissingPlan>),
    RetryDownload(i32),
    PreviewUnsubscribe(i32, ModKey),
    ConfirmUnsubscribe(i32, download_service::UnsubscribePlan),
}

enum ResultView {
    Listed(Vec<CloudPlayset>, Option<i32>, bool, String, u64),
    Plan(Box<PresentedPlan>),
    Applied,
    Unbound,
    DownloadPreview(SyncBinding, Box<MissingPlan>),
    Downloaded(usize, usize),
    UnsubscribePreview(i32, download_service::UnsubscribePlan),
    Unsubscribed,
}

impl AppView {
    pub(super) fn open_paradox_sync(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_paradox_panel(id, None, false, window, cx);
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
        self.open_paradox_panel(&set_id, Some(key), false, window, cx);
    }

    pub(super) fn open_paradox_missing_preview(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_paradox_panel(id, None, true, window, cx);
    }

    fn open_paradox_panel(&mut self, id: &str, only_mod: Option<ModKey>, fill_missing: bool, window: &mut Window, cx: &mut Context<Self>) {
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
        let panel = cx.new(|_| Panel {
            set,
            skyve_items,
            only_mod,
            fill_missing,
            confirm_create: false,
            owner: None,
            cloud: Vec::new(),
            bound: None,
            plan: None,
            download: None,
            unsubscribe: None,
            excluded: HashSet::new(),
            queued: false,
            busy: false,
            needs_account: false,
            progress: None,
            notice: None,
        });
        let weak = cx.weak_entity();
        let lang = self.lang;
        let panel_view = panel.clone();
        window.open_sheet(cx, move |sheet, window, app| {
            let state = panel_view.read(app);
            let preview = state.download.is_some();
            let title = match (preview, state.only_mod.is_some()) {
                (true, true) => pick(lang, "确认下载", "Confirm download"),
                (true, false) => pick(lang, "补齐缺失 Mod", "Fill missing mods"),
                (false, _) => pick(lang, "Paradox 云端播放集", "Paradox cloud playset"),
            };
            let height = window.viewport_size().height;
            sheet
                .size(px(if preview { 480. } else { 560. }))
                .overlay(true)
                .overlay_closable(true)
                .title(title)
                .child(render_panel(&panel_view, &weak, lang, height, app))
        });
        self.run_paradox_sync(panel, Work::List, cx);
    }

    fn run_paradox_sync(&mut self, panel: Entity<Panel>, work: Work, cx: &mut Context<Self>) {
        let set = panel.read(cx).set.clone();
        let only_mod = panel.read(cx).only_mod.clone();
        let fill_missing = panel.read(cx).fill_missing;
        let open_preview = (fill_missing || only_mod.is_some())
            && matches!(&work, Work::List | Work::Inspect(_) | Work::Create);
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
        if let Some((game, cloud)) = &marker {
            if self.paradox_download_active(game, cloud) { return; }
            self.track_paradox_download(game.clone(), cloud.clone(), true, cx);
        }
        let account = self.paradox_account(cx);
        let root = self.data_root.clone();
        let game = self.active_game();
        let mods = self.mods.clone();
        let lang = self.lang;
        panel.update(cx, |panel, cx| {
            panel.busy = true;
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
                        if !matches!(work, Work::List)
                            && owner.as_ref().is_none_or(|(id, revision)| {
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
                            Work::List => {
                                let sets = client(&root, &set.game_id, account).playsets()?;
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
                                backend.local(&binding)?;
                                backend.cloud(&binding)?;
                                let mut sync = SyncOrchestrator::new(&mut store, backend);
                                sync.bind(&account.user_id, binding.clone())?;
                                sync.inspect_for_choice(&account.user_id, &binding)
                                    .map(|plan| ResultView::Plan(Box::new(plan)))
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
                            panel.plan = None;
                            panel.download = None;
                            panel.unsubscribe = None;
                            panel.queued = queued;
                        }
                        Ok(ResultView::Plan(plan)) => {
                            panel.bound = plan.binding.cloud_playset_id.parse().ok();
                            panel.plan = Some(*plan);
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

fn can_apply(plan: &PresentedPlan, choice: ConflictResolution) -> bool {
    sync::resolve_sync(&plan.plan, choice)
        .is_ok_and(|decision| matches!(decision, SyncDecision::Merged(merge) if merge.cloud == plan.plan.cloud))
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
        .when(state.download.is_none(), |body| body.child(div().text_lg().child(state.set.name.clone())));
    if !state.busy && state.download.is_none() && !state.skyve_items.is_empty() {
        let panel = panel.clone();
        let view = view.clone();
        body = body.child(div().flex().flex_col().gap_2()
            .child(muted(pick(lang,
                "可将已启用的缺失项导出为 Skyve 播放集。导入时由 Skyve 账户确认订阅。",
                "Export the enabled missing mods as a Skyve playset. Review subscriptions in Skyve when importing.",
            )))
            .child(div().flex().child(kit_button("paradox-export-skyve", ButtonKind::Secondary)
                .label(format!("{} ({})", pick(lang, "导出到 Skyve", "Export for Skyve"), state.skyve_items.len()))
                .on_click(move |_, _, app| {
                    let state = panel.read(app);
                    let document = skyve_document(&state.set.name, &state.skyve_items);
                    let _ = view.update(app, |this, cx| {
                        let path = this.data_root.join("exports").join(format!("skyve-missing-{}-{}.json", crate::store::now_ms(), std::process::id()));
                        let result = serde_json::to_vec_pretty(&document)
                            .map_err(|error| AppError::io("Skyve playset", error))
                            .and_then(|bytes| crate::settings::atomic_write(&path, &bytes));
                        match result {
                            Ok(()) => {
                                cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
                                this.notify_toast(pick(lang, "已导出并复制路径。在 Skyve 的播放集页面导入此文件。", "Exported and copied the path. Import this file from Skyve Playsets."), Tone::Green, cx);
                            }
                            Err(error) => this.notify_toast(error.message, Tone::Red, cx),
                        }
                    });
                }))));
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
            None => pick(lang, "正在核对播放集…", "Checking playsets…").into(),
        };
        return body.child(muted(message)).into_any_element();
    }
    if state.needs_account && state.only_mod.is_some() {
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
            if state.excluded.contains(&item.key) {
                item.status = PlanStatus::Excluded;
            }
        }
        let selected_count = selected_plan.selected().len();
        let id = binding.cloud_playset_id.parse::<i32>().unwrap_or_default();
        let target_name = state.cloud.iter().find(|set| set.id == id).map(|set| set.name.clone())
            .unwrap_or_else(|| format!("#{id}"));
        let entries = plan.selected();
        let total = entries.len();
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
                    .child(div().size(px(32.)).flex_shrink_0().rounded_md().bg(rgb(theme::SURFACE_ACTIVE()))
                        .flex().items_center().justify_center().text_sm().text_color(rgb(theme::MUTED())).child("Mod"))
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
        let cloud_panel = panel.clone();
        let (view, panel) = (view.clone(), panel.clone());
        let summary = match lang {
            Lang::Zh => format!("已选 {selected_count} / {total}"),
            Lang::En => format!("{selected_count} of {total} selected"),
        };
        return body
            .child(div().flex().flex_col().gap_1()
                .child(muted(pick(lang, "目标云端播放集", "Target cloud playset")))
                .child(div().truncate().text_base().font_semibold().child(target_name)))
            .child(muted(pick(lang, "勾选要补齐的 Mod。需订阅的项目会加入此播放集。", "Choose the missing mods to install. New subscriptions go to this playset.")))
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
            .child(div().flex().justify_end().gap_2().pt_3().pb_2().mt_1().border_t_1().border_color(rgb(theme::BORDER()))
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
    if let Some(plan) = &state.plan {
        let mut details = div()
            .id("paradox-sync-differences")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar();
        if plan.plan.conflicts.is_empty() {
            details = details.child(pick(
                lang,
                "当前播放集可核对，无冲突。",
                "The playsets have no conflicting changes.",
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
                    pick(lang, "采用云端", "Use cloud"),
                ),
            ]
        } else {
            vec![(
                ConflictResolution::UseCloud,
                pick(lang, "应用同步", "Apply sync"),
            )]
        };
        let mut can_write_cloud = false;
        for (choice, label) in options {
            let enabled = can_apply(plan, choice);
            can_write_cloud |= !enabled;
            let (panel, view, plan) = (panel.clone(), view.clone(), plan.clone());
            buttons = buttons.child(
                kit_button(label, ButtonKind::Secondary)
                    .label(label)
                    .disabled(!enabled)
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
                .label(pick(lang, "暂不处理", "Defer"))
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
            .child(details)
            .when(can_write_cloud, |body| {
                body.child(muted(pick(
                    lang,
                    "当前 SDK 的云端条件写入尚未验证。",
                    "Conditional cloud writes have not been verified for this SDK.",
                )))
            })
            .child(buttons)
            .into_any_element();
    }
    let mut list = div()
        .id("paradox-sync-cloud-list")
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar();
    for set in &state.cloud {
        let (view, panel, id) = (view.clone(), panel.clone(), set.id);
        list = list.child(
            div().id(("paradox-sync-set", id as usize)).py_1().child(
                kit_button("paradox-sync-select", ButtonKind::Secondary)
                    .label(format!("{} · {} · #{}", set.name, set.count, id))
                    .disabled(state.bound.is_some_and(|bound| bound != id))
                    .on_click(move |_, _, app| {
                        let _ = view.update(app, |this, cx| {
                            this.run_paradox_sync(panel.clone(), Work::Inspect(id), cx)
                        });
                    }),
            ),
        );
    }
    if state.cloud.is_empty() && state.notice.is_none() {
        list = list.child(pick(
            lang,
            "未找到可绑定的云端播放集。",
            "No cloud playsets are available to link.",
        ));
    }
    let mut buttons = div().flex().flex_wrap().gap_2();
    if state.bound.is_none() && state.cloud.is_empty() && state.owner.is_some() {
        if state.confirm_create {
            let name = cloud_name(&state.set);
            body = body.child(muted(match lang {
                Lang::Zh => format!("将新建空的云端播放集「{name}」，随后可预览要下载的 Mod。"),
                Lang::En => format!("Create an empty cloud playset named {name}, then preview the missing mods."),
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
    if let Some(id) = state.bound {
        if state.set.game_id == "cities_skylines_2" {
            let (download_view, download_panel) = (view.clone(), panel.clone());
            buttons = buttons.child(
                kit_button("paradox-download-preview", ButtonKind::Secondary)
                    .label(pick(lang, "核对缺失项", "Check missing mods"))
                    .on_click(move |_, _, app| {
                        let _ = download_view.update(app, |this, cx| {
                            this.run_paradox_sync(
                                download_panel.clone(),
                                Work::PreviewDownload(id),
                                cx,
                            )
                        });
                    }),
            );
            if state.queued && state.only_mod.is_none() {
                let (retry_view, retry_panel) = (view.clone(), panel.clone());
                buttons = buttons.child(
                    kit_button("paradox-download-retry", ButtonKind::Ghost)
                        .label(pick(lang, "重试失败项", "Retry failed"))
                        .on_click(move |_, _, app| {
                            let _ = retry_view.update(app, |this, cx| {
                                this.run_paradox_sync(
                                    retry_panel.clone(),
                                    Work::RetryDownload(id),
                                    cx,
                                )
                            });
                        }),
                );
            }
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
    let (view, panel) = (view.clone(), panel.clone());
    buttons = buttons.child(
        kit_button("paradox-sync-refresh", ButtonKind::Ghost)
            .label(pick(lang, "刷新", "Refresh"))
            .on_click(move |_, _, app| {
                let _ = view.update(app, |this, cx| {
                    this.run_paradox_sync(panel.clone(), Work::List, cx)
                });
            }),
    );
    body.child(list).child(buttons).into_any_element()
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
