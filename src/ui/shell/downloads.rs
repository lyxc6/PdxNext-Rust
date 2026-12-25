use super::prelude::*;
use super::AppView;
use super::workshop_downloads::{format_bytes, format_speed};
use crate::paradox_mods::{download_runner::QueueControl, download_service, downloads::{DownloadState, DownloadTask, ModKey, TargetKey}, sync_store::SyncStore};
use crate::ui::shared::{action_button, kit_button, kit_select, kit_select_state, muted, styled_text, ButtonKind, SelectOption, TextKind};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::input::Input;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{Disableable as _, Icon, IconName, Sizable as _};
use std::collections::{HashMap, HashSet};

pub(super) struct DownloadsPage {
    search: Entity<InputState>,
    platform: usize,
    status: usize,
    game: Option<String>,
    account: Option<String>,
    rows: Vec<DownloadTask>,
    sizes: HashMap<(String, String, String), u64>,
    error: Option<String>,
    polling: bool,
    active: HashSet<(String, String)>,
    controls: HashMap<(String, String), QueueControl>,
}

impl DownloadsPage {
    pub(super) fn new(lang: Lang, window: &mut Window, cx: &mut Context<AppView>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(pick(lang, "搜索 Mod 名称或 ID", "Search mod name or ID")).clean_on_escape());
        cx.subscribe_in(&search, window, |_, _, _: &InputEvent, _, cx| cx.notify()).detach();
        Self { search, platform: 0, status: 0, game: None, account: None, rows: Vec::new(), sizes: HashMap::new(), error: None, polling: false, active: HashSet::new(), controls: HashMap::new() }
    }

    fn task_status(&self, task: &DownloadTask) -> (usize, bool, bool) {
        let marker = (task.target.game_id.clone(), task.target.playset_id.clone());
        let live = self.active.contains(&marker);
        let (current, paused, selected) = self.controls.get(&marker).map_or((false, false, true), |control| control.status(&task.key));
        let status = if current && can_start(task.state) { DOWNLOADING }
            else if paused && can_start(task.state) { PAUSED }
            else { paradox_status(task.state, live && selected) };
        (status, current, paused)
    }
}

const ALL: usize = 0;
const WAITING: usize = 1;
const DOWNLOADING: usize = 2;
const COMPLETED: usize = 3;
const FAILED: usize = 4;
const INTERRUPTED: usize = 5;
const PAUSED: usize = 6;
const READY: usize = 7;

fn can_start(state: DownloadState) -> bool {
    matches!(state, DownloadState::Queued | DownloadState::WaitingForSubscription | DownloadState::WaitingDownload)
}

fn paradox_status(state: DownloadState, live: bool) -> usize {
    match state {
        DownloadState::Installed => COMPLETED,
        DownloadState::Failed => FAILED,
        DownloadState::Cancelled | DownloadState::Interrupted => INTERRUPTED,
        _ if !live && can_start(state) => READY,
        _ if !live => INTERRUPTED,
        DownloadState::Downloading | DownloadState::Installing => DOWNLOADING,
        _ => WAITING,
    }
}

fn status_label(lang: Lang, status: usize) -> &'static str {
    match status {
        WAITING => pick(lang, "排队中", "Queued"),
        DOWNLOADING => pick(lang, "下载中", "Downloading"),
        COMPLETED => pick(lang, "已完成", "Completed"),
        FAILED => pick(lang, "失败", "Failed"),
        INTERRUPTED => pick(lang, "已中断", "Interrupted"),
        PAUSED => pick(lang, "已暂停", "Paused"),
        READY => pick(lang, "待启动", "Ready to start"),
        _ => pick(lang, "全部状态", "All statuses"),
    }
}

impl AppView {
    pub(crate) fn active_download_count(&self) -> usize {
        self.workshop_downloads.items.values().filter(|item| item.last_error.is_none()).count()
            + self.downloads.active.iter().map(|marker| {
                self.downloads.rows.iter().filter(|row| {
                    if row.target.game_id != marker.0 || row.target.playset_id != marker.1 {
                        return false;
                    }
                    matches!(self.downloads.task_status(row).0, WAITING | DOWNLOADING)
                }).count().max(1)
            }).sum::<usize>()
    }

    pub(crate) fn paradox_download_active(&self, game: &str, cloud: &str) -> bool {
        self.downloads.active.iter().any(|(g, c)| g == game && c == cloud)
    }

    pub(crate) fn track_paradox_download(&mut self, game: String, cloud: String, active: bool, cx: &mut Context<Self>) {
        if active {
            self.downloads.active.insert((game, cloud));
            self.poll_download_history(cx);
        } else {
            self.downloads.active.remove(&(game, cloud));
        }
        cx.notify();
    }

    pub(crate) fn paradox_queue_control(&mut self, game: &str, cloud: &str) -> QueueControl {
        self.downloads.controls.entry((game.into(), cloud.into())).or_default().clone()
    }

    pub(crate) fn paradox_mod_download_label(&self, game: &str, id: &str) -> Option<&'static str> {
        self.downloads.rows.iter().find_map(|row| {
            let live = self.paradox_download_active(game, &row.target.playset_id);
            let (status, _, _) = self.downloads.task_status(row);
            (row.target.game_id == game && row.key.mod_id == id && live && matches!(status, WAITING | DOWNLOADING))
                .then(|| status_label(self.lang, status))
        })
    }

    fn poll_download_history(&mut self, cx: &mut Context<Self>) {
        if self.downloads.polling { return; }
        self.downloads.polling = true;
        let account = self.paradox_account(cx);
        let root = self.data_root.clone();
        cx.spawn(async move |view, cx| {
            loop {
                if let Some(owner) = account.try_user_id() {
                    let _ = view.update(cx, |this, cx| {
                        if this.downloads.account != owner {
                            if this.downloads.account.is_some() {
                                this.downloads.controls.retain(|target, _| this.downloads.active.contains(target));
                            }
                            this.downloads.account = owner.clone();
                            this.downloads.rows.clear();
                            cx.notify();
                        }
                    });
                }
                let Ok(owner) = view.update(cx, |this, _| this.downloads.account.clone()) else { break; };
                let result = if let Some(owner) = owner {
                    let root = root.clone();
                    cx.background_executor().spawn(async move {
                        let rows = download_service::history(&root, &owner)?;
                        let keys: HashSet<_> = rows.iter().filter_map(|item| {
                            Some((item.target.game_id.clone(), item.key.mod_id.clone(), item.version.clone()?))
                        }).collect();
                        let sizes = keys.into_iter().filter_map(|(game, id, version)| {
                            let bytes = crate::paradox_mods::catalog::cached_download_size(&root, &game, &id, &version)?;
                            Some(((game, id, version), bytes))
                        }).collect();
                        Ok::<_, crate::contracts::AppError>((rows, sizes))
                    }).await
                } else { Ok((Vec::new(), HashMap::new())) };
                let Ok(keep_polling) = view.update(cx, |this, cx| {
                    let keep = this.route == Route::Downloads || !this.downloads.active.is_empty();
                    match result {
                        Ok((rows, sizes)) => { this.downloads.rows = rows; this.downloads.sizes = sizes; this.downloads.error = None; }
                        Err(error) => { this.downloads.error = Some(error.message); }
                    }
                    this.downloads.polling = keep;
                    if keep { cx.notify(); }
                    keep
                }) else { break; };
                if !keep_polling { break; }
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            }
        }).detach();
    }

    fn start_paradox_downloads(&mut self, target: TargetKey, keys: Vec<ModKey>, queued: bool, cx: &mut Context<Self>) {
        let marker = (target.game_id.clone(), target.playset_id.clone());
        if self.downloads.active.contains(&marker) { return; }
        let Some(game) = self.games.iter().find(|game| game.id == target.game_id).cloned() else { return; };
        let account = self.paradox_account(cx);
        let root = self.data_root.clone();
        let control = self.paradox_queue_control(&marker.0, &marker.1);
        control.resume(Some(&keys));
        self.track_paradox_download(marker.0.clone(), marker.1.clone(), true, cx);
        cx.spawn(async move |view, cx| {
            let result = cx.background_executor().spawn(async move {
                let lease = account.lease()?;
                account.with_authorized(&lease, |account| {
                    let store = SyncStore::open(&root)?;
                    let binding = store.bindings.values().find(|binding| {
                        binding.account_id == target.account_id && binding.game_id == target.game_id && binding.cloud_playset_id == target.playset_id
                    }).ok_or_else(|| AppError::new(crate::contracts::ErrorKind::Conflict, "下载目标已解绑"))?;
                    download_service::resume_tasks(&root, &game, account, &binding.binding(), &keys, queued, control)
                })?
            }).await;
            let _ = view.update(cx, |this, cx| {
                this.track_paradox_download(marker.0, marker.1, false, cx);
                match result {
                    Ok(_) => { this.reload(cx); }
                    Err(error) => this.notify_toast(error.message, Tone::Red, cx),
                }
            });
        }).detach();
    }

    fn start_all_paradox_downloads(&mut self, cx: &mut Context<Self>) {
        let mut targets: Vec<(TargetKey, Vec<ModKey>)> = Vec::new();
        for row in &self.downloads.rows {
            if !can_start(row.state) || self.paradox_download_active(&row.target.game_id, &row.target.playset_id) {
                continue;
            }
            if let Some((_, keys)) = targets.iter_mut().find(|(target, _)| *target == row.target) {
                keys.push(row.key.clone());
            } else {
                targets.push((row.target.clone(), vec![row.key.clone()]));
            }
        }
        for (target, keys) in targets {
            self.start_paradox_downloads(target, keys, true, cx);
        }
    }

    fn stop_all_paradox_downloads(&mut self, cx: &mut Context<Self>) {
        for marker in &self.downloads.active {
            if let Some(control) = self.downloads.controls.get(marker) {
                for row in &self.downloads.rows {
                    if can_start(row.state) && row.target.game_id == marker.0 && row.target.playset_id == marker.1 && control.status(&row.key).2 {
                        control.pause(&row.key);
                    }
                }
                control.stop();
            }
        }
        self.notify_toast(
            pick(self.lang, "已暂停排队项，正在停止当前下载。", "Queued items paused. Stopping active downloads."),
            Tone::Neutral, cx,
        );
        cx.notify();
    }

    pub(super) fn page_downloads(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.poll_download_history(cx);
        let lang = self.lang;
        let state = &self.downloads;
        let query = state.search.read(cx).value().to_lowercase();
        let matches = |game: &str, title: &str, id: &str, status| {
            state.game.as_deref().is_none_or(|active| active == game)
                && (state.status == ALL || state.status == status)
                && (title.to_lowercase().contains(&query) || id.contains(&query))
        };
        let platform_options = [pick(lang, "全部平台", "All platforms"), "Steam", "Paradox Mods"]
            .into_iter().enumerate().map(|(index, label)| SelectOption::new(index.to_string(), label)).collect();
        let game_options = std::iter::once(SelectOption::new("", pick(lang, "全部游戏", "All games")))
            .chain(self.games.iter().map(|game| SelectOption::new(game.id.clone(), game.display_name.clone())))
            .collect();
        let statuses = (ALL..=READY).map(|status| SelectOption::new(status.to_string(), status_label(lang, status))).collect();
        let scale = self.typography.scale();
        let filters = div().flex().items_center().gap_2().flex_wrap()
            .child(div().flex_1().min_w(px(160.)).child(Styled::h(
                Input::new(&state.search).w_full()
                    .aria_label(pick(lang, "搜索 Mod 名称或 ID", "Search mod name or ID")),
                px(self.typography.control_height()),
            )))
            .child(div().w(px(176. * scale)).max_w_full().child(kit_select(&kit_select_state(&self.selects, "download-game", game_options,
                Some(state.game.clone().unwrap_or_default()), window, cx, |value, this, _, cx| {
                    this.downloads.game = (!value.is_empty()).then_some(value); cx.notify();
                })).id("download-game").menu_width(px(260. * scale)).accessibility_label(pick(lang, "按游戏筛选", "Filter by game"))))
            .child(div().w(px(154. * scale)).max_w_full().child(kit_select(&kit_select_state(&self.selects, "download-platform", platform_options,
                Some(state.platform.to_string()), window, cx, |value, this, _, cx| {
                    this.downloads.platform = value.parse().unwrap_or_default(); cx.notify();
                })).id("download-platform").menu_width(px(190. * scale)).accessibility_label(pick(lang, "按平台筛选", "Filter by platform"))))
            .child(div().w(px(154. * scale)).max_w_full().child(kit_select(&kit_select_state(&self.selects, "download-status", statuses,
                Some(state.status.to_string()), window, cx, |value, this, _, cx| {
                    this.downloads.status = value.parse().unwrap_or_default(); cx.notify();
                })).id("download-status").accessibility_label(pick(lang, "按状态筛选", "Filter by status"))));
        let mut rows = Vec::new();
        let ready = state.rows.iter().filter(|item| can_start(item.state)
            && !self.paradox_download_active(&item.target.game_id, &item.target.playset_id)
            && self.games.iter().any(|game| game.id == item.target.game_id)).count();
        let installed = state.rows.iter().filter(|item| item.state == DownloadState::Installed).count();
        let failed = state.rows.iter().filter(|item| item.state == DownloadState::Failed).count();
        let total = state.rows.len();
        let completion = (total > 0).then(|| 100. * installed as f32 / total as f32);
        let can_stop = state.active.iter().any(|marker| {
            state.controls.get(marker).is_some_and(|control| !control.stopping())
        });
        let queue_status = match lang {
            Lang::Zh => format!("Paradox Mods 总进度 · 已安装 {installed} / {total} · 失败 {failed}"),
            Lang::En => format!("Paradox Mods progress · {installed} / {total} installed · {failed} failed"),
        };
        let controls = div().flex().flex_wrap().items_center().gap_2()
            .child(div().flex_1().min_w(px(180.)).child(muted(queue_status)))
            .child(kit_button("download-start-all", ButtonKind::Primary)
                .label(pick(lang, "全部启动", "Start all"))
                .tooltip(pick(lang, "启动所有待处理的 Paradox Mods", "Start all pending Paradox mods"))
                .disabled(ready == 0)
                .on_click(cx.listener(|this, _, _, cx| this.start_all_paradox_downloads(cx))))
            .child(kit_button("download-stop-all", ButtonKind::Secondary)
                .label(pick(lang, "全部停止", "Stop all"))
                .tooltip(pick(lang, "停止正在下载的 Paradox Mod，并暂停排队项", "Stop active Paradox downloads and pause queued items"))
                .disabled(!can_stop)
                .on_click(cx.listener(|this, _, _, cx| this.stop_all_paradox_downloads(cx))))
            .child(kit_button("downloads-open-steam", ButtonKind::Ghost)
                .label(pick(lang, "打开 Steam 下载", "Open Steam downloads"))
                .on_click(cx.listener(|this, _, _, cx| {
                    if std::process::Command::new("explorer.exe").arg("steam://open/downloads").spawn().is_err() {
                        this.notify_toast(pick(this.lang, "无法打开 Steam 下载", "Could not open Steam downloads"), Tone::Red, cx);
                    }
                })));
        let footer = div().id("download-queue-footer")
            .flex().flex_col().flex_shrink_0().gap_2()
            .border_t_1().border_color(rgb(theme::BORDER_SOFT())).pt_2()
            .child(controls)
            .when_some(completion, |footer, percent| footer.child(
                div().flex().items_center().gap_2()
                    .child(div().flex_1().min_w_0().child(
                        Progress::new("download-queue-progress").w_full().h(px(5.)).value(percent)
                    ))
                    .child(muted(format!("{percent:.0}%")).id("download-queue-percent"))
            ));
        if state.platform != 2 {
            for item in self.workshop_downloads.items.values().chain(self.workshop_downloads.history.values()) {
                let id = item.item_id.to_string();
                let installed = item.state.installed && !item.state.needs_update && !item.state.downloading && !item.state.download_pending;
                let status = if item.last_error.is_some() { FAILED } else if installed { COMPLETED } else if item.state.downloading { DOWNLOADING } else { WAITING };
                if !matches(&item.game_id, &item.title, &id, status) { continue; }
                let caption = item.last_error.clone().unwrap_or_else(|| if installed { String::new() } else { item.progress_summary(lang) });
                let row_index = rows.len();
                let size = item.download.map(|download| download.bytes_total)
                    .filter(|bytes| *bytes > 0).or(item.expected_total.filter(|bytes| *bytes > 0));
                let source = format!("Steam · {} · #{id} · {}", self.download_game_label(&item.game_id), size_label(lang, size));
                let mut row = download_row(row_index, &item.title, &source, lang, status, caption, item.percent());
                let (app_id, item_id) = (item.app_id, item.item_id);
                if installed {
                    row = row.child(kit_button(("steam-open", row_index), ButtonKind::Ghost).label(pick(lang,"打开位置","Open folder"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let path = crate::games::steam_libraries().into_iter().map(|root| root.join("steamapps/workshop/content").join(app_id.to_string()).join(item_id.to_string())).find(|path| path.is_dir());
                            this.open_download_folder(path, cx);
                        })));
                }
                if status == FAILED {
                    row = row.child(kit_button(("steam-recheck", row_index), ButtonKind::Secondary).label(pick(lang,"重新跟踪","Retry tracking"))
                        .on_click(cx.listener(|this, _, _, cx| this.ensure_workshop_download_poller(cx))));
                }
                rows.push((status, row_index, row));
            }
        }
        if state.platform != 1 {
            for item in &state.rows {
                let marker = (item.target.game_id.clone(), item.target.playset_id.clone());
                let live = state.active.contains(&marker);
                let (status, current, paused) = state.task_status(item);
                let title = item.display_name.as_deref().unwrap_or(&item.key.mod_id);
                if !matches(&item.target.game_id, title, &item.key.mod_id, status) { continue; }
                let transfer = state.controls.get(&marker).and_then(|control| control.transfer(&item.key));
                let reconnecting = state.controls.get(&marker).is_some_and(|control| control.reconnecting(&item.key));
                let caption = item.error.clone().unwrap_or_else(|| {
                    if current && paused { pick(lang, "正在停止下载…", "Stopping download…").into() }
                    else if reconnecting { pick(lang, "连接中断，正在自动重连…", "Connection interrupted. Reconnecting…").into() }
                    else if let Some(transfer) = transfer {
                        let downloaded = format_bytes(transfer.downloaded);
                        let bytes = if transfer.total > 0 {
                            format!("{downloaded} / {}", format_bytes(transfer.total))
                        } else {
                            format!("{} {downloaded}", pick(lang, "已下载", "Downloaded"))
                        };
                        transfer.speed_bps.map_or_else(|| bytes.clone(), |speed| format!("{bytes} · {}", format_speed(speed)))
                    } else if current && item.state == DownloadState::Installing { pick(lang, "正在校验并安装", "Verifying and installing").into() }
                    else if current && item.progress_percent >= 99 { pick(lang, "文件已收到，正在校验", "Files received, verifying").into() }
                    else if status == DOWNLOADING { pick(lang, "正在准备或接收文件", "Preparing or receiving files").into() }
                    else { String::new() }
                });
                let row_index = rows.len();
                let size = transfer.map(|reading| reading.total).filter(|bytes| *bytes > 0)
                    .or_else(|| item.version.as_ref().and_then(|version| state.sizes.get(&(
                    item.target.game_id.clone(), item.key.mod_id.clone(), version.clone()
                )).copied()));
                let percent = transfer.filter(|reading| reading.total > 0).map(|reading| {
                    100. * reading.downloaded.min(reading.total) as f32 / reading.total as f32
                });
                let source = format!("Paradox Mods · {} · #{} · {}", self.download_game_label(&item.target.game_id), item.key.mod_id, size_label(lang, size));
                let mut row = download_row(row_index, title, &source, lang, status, caption, percent);
                if !live && matches!(status, READY | PAUSED | FAILED | INTERRUPTED) && item.state != DownloadState::Cancelled && self.games.iter().any(|game| game.id == item.target.game_id) {
                    let (target, key, queued) = (item.target.clone(), item.key.clone(), can_start(item.state));
                    row = row.child(kit_button(("paradox-retry", row_index), ButtonKind::Secondary).label(if queued { pick(lang,"启动","Start") } else { pick(lang,"重试","Retry") })
                        .on_click(cx.listener(move |this, _, _, cx| this.start_paradox_downloads(target.clone(), vec![key.clone()], queued, cx))));
                } else if live && status == WAITING {
                    let key = item.key.clone();
                    if let Some(control) = state.controls.get(&marker).cloned() {
                        row = row.child(kit_button(("paradox-pause", row_index), ButtonKind::Secondary)
                            .label(pick(lang, "暂停", "Pause"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !control.pause(&key) {
                                    this.notify_toast(pick(this.lang, "此项已开始处理，完成后会继续队列。", "This item has started and will finish first."), Tone::Neutral, cx);
                                }
                                cx.notify();
                            })));
                    }
                } else if status == COMPLETED {
                    let path = self.games.iter().find(|game| game.id == item.target.game_id).map(|game| game.mod_path.join("pdx_mods"));
                    row = row.child(kit_button(("paradox-open", row_index), ButtonKind::Ghost).label(pick(lang,"打开位置","Open folder"))
                        .on_click(cx.listener(move |this, _, _, cx| this.open_download_folder(path.clone(), cx))));
                }
                rows.push((status, row_index, row));
            }
        }
        let filtered = state.game.is_some() || state.platform != ALL || state.status != ALL || !query.is_empty();
        let empty = if filtered {
            Empty::new()
                .flex_1()
                .rounded_md()
                .border_1()
                .border_color(rgb(theme::BORDER_SOFT()))
                .bg(rgb(theme::SURFACE()))
                .header(
                    EmptyHeader::new()
                        .media(
                            EmptyMedia::new()
                                .with_variant(EmptyMediaVariant::Icon)
                                .child(Icon::new(IconName::Search)),
                        )
                        .title(EmptyTitle::new().child(pick(lang, "没有符合条件的任务", "No matching downloads")))
                        .description(EmptyDescription::new().child(pick(lang, "修改搜索词或筛选条件。", "Change the search or filters."))),
                )
        } else {
            Empty::new()
                .flex_1()
                .rounded_md()
                .border_1()
                .border_color(rgb(theme::BORDER_SOFT()))
                .bg(rgb(theme::SURFACE()))
                .header(
                    EmptyHeader::new()
                        .media(
                            EmptyMedia::new()
                                .with_variant(EmptyMediaVariant::Icon)
                                .child(Icon::new(IconName::ArrowDown)),
                        )
                        .title(EmptyTitle::new().child(pick(lang, "暂无下载任务", "No downloads yet")))
                        .description(EmptyDescription::new().child(pick(lang, "订阅或下载 Mod 后，可在这里查看进度。", "Check progress here after subscribing to or downloading a mod."))),
                )
                .content(EmptyContent::new().child(action_button(
                    "downloads-browse",
                    pick(lang, "打开创意工坊", "Open Workshop"),
                    ButtonKind::Secondary,
                    cx.listener(|this, _, window, cx| this.goto(Route::Workshop, window, cx)),
                )))
        };
        rows.sort_by_key(|(status, _, _)| match *status {
            DOWNLOADING => 0, WAITING => 1, READY | PAUSED => 2, FAILED | INTERRUPTED => 3, _ => 4,
        });
        div().size_full().min_h_0().flex().flex_col().gap_3()
            .child(filters)
            .children(state.error.iter().map(|error| Alert::error("downloads-error", error.clone()).w_full()))
            .child(div().relative().flex_1().min_h_0().overflow_hidden().child(
                div().absolute().inset_0().child(
                    div().id("download-rows").size_full().min_w_0().overflow_y_scrollbar()
                        .flex().flex_col().gap_2().pr(px(18.))
                        .when(rows.is_empty() && state.error.is_none(), |list| list.child(empty))
                        .children(rows.into_iter().map(|(_, index, row)| div().id(("download-row", index)).w_full().min_w_0().child(row)))
                )
            ))
            .child(footer)
            .into_any_element()
    }

    fn download_game_label<'a>(&'a self, id: &'a str) -> &'a str {
        self.games.iter().find(|game| game.id == id).map_or(id, |game| game.display_name.as_str())
    }

    fn open_download_folder(&mut self, path: Option<std::path::PathBuf>, cx: &mut Context<Self>) {
        if path.filter(|path| path.is_dir()).is_none_or(|path| std::process::Command::new("explorer.exe").arg(path).spawn().is_err()) {
            self.notify_toast(pick(self.lang,"下载目录无法打开","Could not open download folder"), Tone::Red, cx);
        }
    }
}

fn size_label(lang: Lang, size: Option<u64>) -> String {
    size.map_or_else(|| pick(lang, "大小未知", "Unknown size").into(), format_bytes)
}

fn download_row(row_index: usize, title: &str, source: &str, lang: Lang, status: usize, caption: String, percent: Option<f32>) -> Div {
    let status_tag = match status {
        COMPLETED => Tag::success(),
        FAILED => Tag::danger(),
        DOWNLOADING => Tag::info(),
        WAITING => Tag::warning(),
        _ => Tag::secondary(),
    }
    .small()
    .child(status_label(lang, status));
    div().flex().items_center().gap_3().p_3().rounded_md().border_1().border_color(rgb(theme::BORDER())).bg(rgb(theme::SURFACE_HI()))
        .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
            .child(styled_text(title.to_owned(), TextKind::Body, theme::TEXT(), true).id(("download-title", row_index)))
            .child(muted(source.to_owned()).id(("download-source", row_index)))
            .when(status == DOWNLOADING, |row| row.child(
                div().flex().items_center().gap_2()
                    .child(div().flex_1().min_w_0().max_w(px(340.)).child(
                        Progress::new(("download-progress", row_index)).w_full().h(px(4.))
                            .loading(percent.is_none()).value(percent.unwrap_or_default())
                            .accessibility_label(pick(lang, "任务下载进度", "Task download progress"))
                    ))
                    .when_some(percent, |line, pct| line.child(muted(format!("{pct:.0}%")).id(("download-percent", row_index))))
            )))
        .child(div().w(px(190.)).flex_shrink_0().flex().flex_col().items_start().gap_1()
            .child(div().id(("download-state", row_index)).child(status_tag))
            .when(!caption.is_empty(), |node| node.child(muted(caption).id(("download-caption", row_index)))))
}
