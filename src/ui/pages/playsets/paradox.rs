use crate::contracts::{AppError, ErrorKind, PlaySet};
use crate::paradox_mods::{
    download_service,
    downloads::{MissingPlan, ModKey, PlanStatus, TargetKey},
    sdk::{self, CloudPlayset},
    service::{client, PlaysetBackend},
    sync::{self, ConflictResolution, EntryState, SyncBinding, SyncConflict, SyncDecision},
    sync_store::{PresentedPlan, SyncBackend, SyncOrchestrator, SyncOutcome, SyncStore},
};
use crate::ui::shared::{info_banner, kit_button, muted, pick, ButtonKind, Lang, Tone};
use crate::ui::shell::AppView;
use gpui_kit::base::Disableable as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashSet;

struct Panel {
    set: PlaySet,
    only_mod: Option<ModKey>,
    owner: Option<(String, u64)>,
    cloud: Vec<CloudPlayset>,
    bound: Option<i32>,
    plan: Option<PresentedPlan>,
    download: Option<(SyncBinding, MissingPlan)>,
    unsubscribe: Option<(i32, download_service::UnsubscribePlan)>,
    excluded: HashSet<ModKey>,
    queued: bool,
    busy: bool,
    progress: Option<(usize, usize, usize)>,
    notice: Option<(String, Tone)>,
}

enum Work {
    List,
    Inspect(i32),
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
    pub(super) fn open_paradox_sync(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_paradox_controls(id, None, window, cx);
    }

    pub(crate) fn open_paradox_controls(
        &self,
        id: &str,
        only_mod: Option<ModKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(set) = self.playsets.iter().find(|set| set.id == id).cloned() else {
            return;
        };
        let panel = cx.new(|_| Panel {
            set,
            only_mod,
            owner: None,
            cloud: Vec::new(),
            bound: None,
            plan: None,
            download: None,
            unsubscribe: None,
            excluded: HashSet::new(),
            queued: false,
            busy: false,
            progress: None,
            notice: None,
        });
        let weak = cx.weak_entity();
        let lang = self.lang;
        let panel_view = panel.clone();
        window.open_sheet(cx, move |sheet, _, app| {
            sheet
                .size(px(560.))
                .overlay(true)
                .overlay_closable(true)
                .title(pick(lang, "Paradox 云端播放集", "Paradox cloud playset"))
                .child(render_panel(&panel_view, &weak, lang, app))
        });
        self.run_paradox_sync(panel, Work::List, cx);
    }

    fn run_paradox_sync(&self, panel: Entity<Panel>, work: Work, cx: &mut Context<Self>) {
        let set = panel.read(cx).set.clone();
        let only_mod = panel.read(cx).only_mod.clone();
        let owner = panel.read(cx).owner.clone();
        if self
            .selected_playset()
            .is_none_or(|current| current.id != set.id || current.game_id != set.game_id)
            || panel.read(cx).busy
        {
            return;
        }
        let account = self.paradox_account(cx);
        let root = self.data_root.clone();
        let game = self.active_game();
        let mods = self.mods.clone();
        let lang = self.lang;
        panel.update(cx, |panel, cx| {
            panel.busy = true;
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
                let applied = matches!(result, Ok(ResultView::Applied));
                let downloaded = matches!(result, Ok(ResultView::Downloaded(..)));
                panel.update(cx, |panel, cx| {
                    panel.busy = false;
                    match result {
                        Ok(ResultView::Listed(sets, bound, queued, owner, revision)) => {
                            panel.cloud = sets;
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
                            panel.notice = Some((sync_error(&error, lang), Tone::Red));
                        }
                    }
                    cx.notify();
                });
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

fn can_apply(plan: &PresentedPlan, choice: ConflictResolution) -> bool {
    sync::resolve_sync(&plan.plan, choice)
        .is_ok_and(|decision| matches!(decision, SyncDecision::Merged(merge) if merge.cloud == plan.plan.cloud))
}

fn render_panel(
    panel: &Entity<Panel>,
    view: &WeakEntity<AppView>,
    lang: Lang,
    app: &App,
) -> AnyElement {
    let state = panel.read(app);
    let mut body = div()
        .size_full()
        .min_h_0()
        .flex()
        .flex_col()
        .gap_3()
        .child(div().text_lg().child(state.set.name.clone()));
    if !sdk::host_available() {
        return body
            .child(info_banner(
                pick(
                    lang,
                    "未配置 Paradox SDK 宿主。",
                    "Paradox SDK host is unavailable.",
                ),
                Tone::Neutral,
            ))
            .into_any_element();
    }
    if let Some((message, tone)) = &state.notice {
        body = body.child(info_banner(message.clone(), *tone));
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
    if let Some((id, preview)) = &state.unsubscribe {
        let id = *id;
        let preview = preview.clone();
        let mut refs = div()
            .id("paradox-unsubscribe-refs")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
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
        let mut rows = div()
            .id("paradox-download-items")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        for (index, item) in plan.selected().into_iter().enumerate() {
            let selected = !state.excluded.contains(&item.key);
            let (key, panel) = (item.key.clone(), panel.clone());
            let title = item.display_name.as_deref().unwrap_or(&item.key.mod_id);
            let status = match item.status {
                PlanStatus::Repair => pick(lang, "修复下载", "Repair download"),
                PlanStatus::Subscribe => pick(lang, "订阅并下载", "Subscribe and download"),
                _ => pick(lang, "待核对", "Check required"),
            };
            rows = rows.child(
                div()
                    .id(("paradox-download-item", index))
                    .py_1()
                    .child(
                        kit_button("paradox-download-select", ButtonKind::Secondary)
                            .label(format!(
                                "{} {title} · {status}",
                                if selected { "✓" } else { "○" }
                            ))
                            .on_click(move |_, _, app| {
                                panel.update(app, |panel, cx| {
                                    if !panel.excluded.remove(&key) {
                                        panel.excluded.insert(key.clone());
                                    }
                                    cx.notify();
                                });
                            }),
                    )
                    .when(!item.dependencies.is_empty(), |row| {
                        row.child(div().text_sm().child(format!(
                                "{} {}",
                                pick(lang, "缓存依赖", "Cached dependencies"),
                                item.dependencies
                                    .iter()
                                    .map(|key| key.mod_id.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            )))
                    }),
            );
        }
        let (view, panel) = (view.clone(), panel.clone());
        return body.child(format!("{} #{id} · {} {selected_count}",
                pick(lang, "目标云端播放集", "Cloud playset"), pick(lang, "已选择", "Selected")))
            .child(muted(pick(lang,
                "SDK 会同时核对该云端播放集的已订阅内容。依赖来自已缓存的详情。",
                "The SDK also checks existing subscriptions in this cloud playset. Dependencies are from cached details.",
            )))
            .child(rows)
            .child(kit_button("paradox-download-execute", ButtonKind::Primary)
                .label(pick(lang, "确认并开始下载", "Confirm and download"))
                .disabled(selected_count == 0)
                .on_click(move |_, _, app| {
                    let _ = view.update(app, |this, cx| this.run_paradox_sync(panel.clone(),
                        Work::ExecuteDownload(id, Box::new(selected_plan.clone())), cx));
                }))
            .into_any_element();
    }
    if let Some(plan) = &state.plan {
        let mut details = div()
            .id("paradox-sync-differences")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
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
        .overflow_y_scroll();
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
            "未配置 Paradox SDK 宿主。",
            "Paradox SDK host is unavailable.",
        )
        .into(),
        _ => error.message.clone(),
    }
}
