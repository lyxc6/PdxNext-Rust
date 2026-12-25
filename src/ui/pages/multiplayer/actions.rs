//! Actions for the four multiplayer page sections. All file/network work runs
//! on the background executor; the UI thread only holds resulting DTOs.

use gpui_kit::*;

use crate::multiplayer::ManifestSource::*;
use crate::multiplayer::{
    allow_lobby_firewall_ports, backend_section_info, build_manifest_from_disk,
    detect_tunnel_tools, detect_virtual_adapters, diff_manifests, discover_lan_rooms,
    inspect_single_save, manifest_to_json, open_radmin_gui, open_wireguard_gui, parse_manifest,
    probe_network_health, save_wireguard_template, snapshot_manifest_to_json, spawn_easytier,
    tailscale_down, tailscale_status, tailscale_up, validate_wireguard_conf, zerotier_join,
    zerotier_leave, zerotier_list_networks, BackendSectionInfo, LobbyHandle, LobbyRole,
    LogWatcher, SnapshotItem, SNAPSHOT_PURPOSE_EN, SNAPSHOT_PURPOSE_ZH,
};
use crate::ui::shared::{pick, Tone};
use crate::ui::shell::AppView;

use super::state::SaveCheckRow;

impl AppView {
    pub(crate) fn multiplayer_backend_info(&self) -> Option<BackendSectionInfo> {
        let game = self.active_game()?;
        let mut info = backend_section_info(
            &game.id,
            &game.display_name,
            &self.settings.launch_extra_args,
            self.lang == crate::ui::shared::Lang::Zh,
        );
        // Also detect -debug_mode from structured settings toggle and game.exe_args
        if !info.debug_mode_detected {
            let toggle_on = self
                .settings
                .launch_args_selection
                .is_toggle_enabled("debug_mode");
            let in_game_args = game
                .exe_args
                .iter()
                .any(|arg| arg.eq_ignore_ascii_case("-debug_mode"));
            info.debug_mode_detected = toggle_on || in_game_args;
        }
        Some(info)
    }

    // -----------------------------------------------------------------------
    // Real LAN / Virtual-LAN Lobby actions
    // -----------------------------------------------------------------------

    /// Host a new LAN multiplayer lobby using the active game & playset.
    pub(crate) fn multiplayer_host_room(&mut self, cx: &mut Context<Self>) {
        if self.multiplayer.lobby_busy || self.multiplayer.lobby.is_some() {
            return;
        }
        let Some(game) = self.active_game() else {
            return;
        };
        let data_root = self.data_root.clone();
        let room_name = self.multiplayer.room_name.clone();
        let nickname = self.multiplayer.nickname.clone();
        self.multiplayer.lobby_busy = true;
        self.multiplayer.error = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let manifest = build_manifest_from_disk(&game, &data_root)?;
                    LobbyHandle::host(
                        room_name,
                        nickname,
                        game.id.clone(),
                        game.display_name.clone(),
                        game.version.clone(),
                        manifest,
                        8,
                    )
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.multiplayer.lobby_busy = false;
                match result {
                    Ok(handle) => {
                        let snap = handle.snapshot();
                        let addr = snap.host_addr.clone();
                        this.multiplayer.lobby_snapshot = Some(snap);
                        this.multiplayer.lobby = Some(handle);
                        this.multiplayer_start_lobby_poll(cx);
                        cx.write_to_clipboard(ClipboardItem::new_string(addr.clone()));
                        this.notify_toast(
                            format!("{} ({addr})", pick(this.lang, "房间已创建，地址已复制", "Room created & address copied")),
                            Tone::Green,
                            cx,
                        );
                    }
                    Err(e) => {
                        this.multiplayer.error = Some(e.to_string());
                        this.notify_toast(e.to_string(), Tone::Red, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Join an existing LAN lobby at `addr` (e.g. `192.168.1.10:27888`).
    pub(crate) fn multiplayer_join_room(&mut self, addr: String, cx: &mut Context<Self>) {
        if self.multiplayer.lobby_busy || self.multiplayer.lobby.is_some() {
            return;
        }
        let target = addr.trim().to_string();
        if target.is_empty() {
            self.multiplayer.error = Some(
                pick(self.lang, "请输入房主地址（例如 192.168.1.10:27888）", "Enter host address (e.g. 192.168.1.10:27888)")
                    .to_string(),
            );
            cx.notify();
            return;
        }
        let Some(game) = self.active_game() else {
            return;
        };
        let data_root = self.data_root.clone();
        let nickname = self.multiplayer.nickname.clone();
        self.multiplayer.lobby_busy = true;
        self.multiplayer.error = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let manifest = build_manifest_from_disk(&game, &data_root)?;
                    LobbyHandle::join(&target, nickname, manifest)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.multiplayer.lobby_busy = false;
                match result {
                    Ok(handle) => {
                        this.multiplayer.lobby_snapshot = Some(handle.snapshot());
                        this.multiplayer.lobby = Some(handle);
                        this.multiplayer_start_lobby_poll(cx);
                        this.notify_toast(
                            pick(this.lang, "已加入房间，正在同步配置", "Joined room, syncing setup"),
                            Tone::Green,
                            cx,
                        );
                    }
                    Err(e) => {
                        this.multiplayer.error = Some(e.to_string());
                        this.notify_toast(e.to_string(), Tone::Red, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn multiplayer_leave_room(&mut self, cx: &mut Context<Self>) {
        self.multiplayer.lobby_poll_task = None;
        self.multiplayer.lobby = None;
        self.multiplayer.lobby_snapshot = None;
        self.multiplayer.error = None;
        cx.notify();
    }

    pub(crate) fn multiplayer_toggle_ready(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.multiplayer.lobby.as_ref() {
            let next = !handle.snapshot().self_ready;
            handle.set_ready(next);
            self.multiplayer.lobby_snapshot = Some(handle.snapshot());
            cx.notify();
        }
    }

    /// Host updates the room's unified multiplayer backend and syncs it to guests.
    pub(crate) fn multiplayer_set_room_backend(&mut self, backend: &'static str, cx: &mut Context<Self>) {
        if let Some(handle) = self.multiplayer.lobby.as_ref() {
            handle.set_network_backend(backend);
            self.multiplayer.lobby_snapshot = Some(handle.snapshot());
        }
        self.settings
            .launch_args_selection
            .set_choice(crate::launch::args::NETWORK_GROUP, backend);
        cx.notify();
    }

    /// Host notifies all guests to click Launch, applies the room's unified
    /// backend to launch args selection, and launches the game locally.
    pub(crate) fn multiplayer_start_from_lobby(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.multiplayer.lobby.as_ref() {
            let snap = handle.snapshot();
            if snap.role == LobbyRole::Host {
                handle.signal_start();
            }
            // Apply room's unified multiplayer backend before launching
            self.settings
                .launch_args_selection
                .set_choice(crate::launch::args::NETWORK_GROUP, &snap.network_backend);
            self.multiplayer.lobby_snapshot = Some(handle.snapshot());
        }
        self.launch_active(cx);
    }

    /// Toggle read-only runtime log watcher for OOS / disconnect / timeout alerts.
    pub(crate) fn multiplayer_toggle_log_watch(&mut self, cx: &mut Context<Self>) {
        if self.multiplayer.log_watch_enabled {
            self.multiplayer.log_watch_enabled = false;
            self.multiplayer.log_watch_task = None;
            self.multiplayer.log_watcher = None;
            cx.notify();
            return;
        }
        let Some(game) = self.active_game() else {
            return;
        };
        let watcher = LogWatcher::at_end(&game.user_data_dir);
        self.multiplayer.log_watcher = Some(watcher);
        self.multiplayer.log_events.clear();
        self.multiplayer.log_watch_enabled = true;
        let task = cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let keep_going = view
                    .update(cx, |this, cx| {
                        if !this.multiplayer.log_watch_enabled {
                            return false;
                        }
                        if let Some(w) = this.multiplayer.log_watcher.as_mut() {
                            let new_events = w.poll(20);
                            if !new_events.is_empty() {
                                for ev in new_events {
                                    this.multiplayer.log_events.push(ev);
                                }
                                if this.multiplayer.log_events.len() > 20 {
                                    let drain = this.multiplayer.log_events.len() - 20;
                                    this.multiplayer.log_events.drain(0..drain);
                                }
                                cx.notify();
                            }
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        });
        self.multiplayer.log_watch_task = Some(task);
        cx.notify();
    }

    pub(crate) fn multiplayer_copy_room_addr(&mut self, cx: &mut Context<Self>) {
        if let Some(snap) = self.multiplayer.lobby_snapshot.as_ref() {
            cx.write_to_clipboard(ClipboardItem::new_string(snap.host_addr.clone()));
            self.notify_toast(
                pick(self.lang, "房间地址已复制，发给队友即可加入", "Room address copied"),
                Tone::Green,
                cx,
            );
        }
    }

    fn run_tunnel_op<F>(&mut self, f: F, cx: &mut Context<Self>)
    where
        F: FnOnce() -> crate::contracts::AppResult<String> + Send + 'static,
    {
        if self.multiplayer.tunnel_busy {
            return;
        }
        self.multiplayer.tunnel_busy = true;
        self.multiplayer.tunnel_output = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let res = cx.background_executor().spawn(async move { f() }).await;
            let _ = view.update(cx, |this, cx| {
                this.multiplayer.tunnel_busy = false;
                match res {
                    Ok(msg) => {
                        this.multiplayer.tunnel_output_ok = true;
                        this.multiplayer.tunnel_output = Some(msg);
                    }
                    Err(e) => {
                        this.multiplayer.tunnel_output_ok = false;
                        this.multiplayer.tunnel_output = Some(e.to_string());
                    }
                }
                // Refresh adapters after any tunnel change
                let adapters = detect_virtual_adapters();
                this.multiplayer.virtual_adapters = adapters;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn multiplayer_tailscale_status(&mut self, cx: &mut Context<Self>) {
        self.run_tunnel_op(tailscale_status, cx);
    }

    pub(crate) fn multiplayer_tailscale_up(&mut self, cx: &mut Context<Self>) {
        self.run_tunnel_op(tailscale_up, cx);
    }

    pub(crate) fn multiplayer_tailscale_down(&mut self, cx: &mut Context<Self>) {
        self.run_tunnel_op(tailscale_down, cx);
    }

    pub(crate) fn multiplayer_open_wireguard(&mut self, cx: &mut Context<Self>) {
        match open_wireguard_gui() {
            Ok(()) => self.notify_toast(pick(self.lang, "已打开 WireGuard", "Opened WireGuard"), Tone::Green, cx),
            Err(e) => {
                self.multiplayer.tunnel_output_ok = false;
                self.multiplayer.tunnel_output = Some(e.to_string());
                self.notify_toast(e.to_string(), Tone::Red, cx);
                cx.notify();
            }
        }
    }

    pub(crate) fn multiplayer_save_wg_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.data_root.clone();
        let receiver = cx.prompt_for_new_path(&dir, Some("pdxnext-client.conf"));
        cx.spawn_in(window, async move |view, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let save_path = path.clone();
            let res = cx
                .background_executor()
                .spawn(async move { save_wireguard_template(&save_path) })
                .await;
            let _ = view.update(cx, |this, cx| {
                match res {
                    Ok(()) => {
                        this.multiplayer.tunnel_output_ok = true;
                        this.multiplayer.tunnel_output = Some(format!("已保存模板至 {}", path.display()));
                        this.notify_toast("WireGuard 配置模板已保存", Tone::Green, cx);
                    }
                    Err(e) => {
                        this.multiplayer.tunnel_output_ok = false;
                        this.multiplayer.tunnel_output = Some(e.to_string());
                        this.notify_toast(e.to_string(), Tone::Red, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn multiplayer_import_wg_conf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(pick(self.lang, "选择 WireGuard .conf 配置文件", "Choose WireGuard .conf").into()),
        };
        let receiver = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |view, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let text = cx
                .background_executor()
                .spawn(async move { std::fs::read_to_string(&path) })
                .await;
            let _ = view.update(cx, |this, cx| {
                match text {
                    Ok(content) => {
                        let check = validate_wireguard_conf(&content);
                        let tone = if check.valid { Tone::Green } else { Tone::Gold };
                        let msg = check.summary.clone();
                        this.multiplayer.tunnel_output_ok = check.valid;
                        this.multiplayer.tunnel_output = Some(msg.clone());
                        this.multiplayer.wg_check = Some(check);
                        this.notify_toast(msg, tone, cx);
                    }
                    Err(e) => {
                        this.multiplayer.tunnel_output_ok = false;
                        this.multiplayer.tunnel_output = Some(format!("读取配置失败: {e}"));
                        this.notify_toast(format!("读取配置失败: {e}"), Tone::Red, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn multiplayer_zt_list(&mut self, cx: &mut Context<Self>) {
        self.run_tunnel_op(zerotier_list_networks, cx);
    }

    pub(crate) fn multiplayer_zt_join(&mut self, cx: &mut Context<Self>) {
        let id = self.multiplayer.zt_network_id.clone();
        self.run_tunnel_op(move || zerotier_join(&id), cx);
    }

    pub(crate) fn multiplayer_zt_leave(&mut self, cx: &mut Context<Self>) {
        let id = self.multiplayer.zt_network_id.clone();
        self.run_tunnel_op(move || zerotier_leave(&id), cx);
    }

    pub(crate) fn multiplayer_open_radmin(&mut self, cx: &mut Context<Self>) {
        match open_radmin_gui() {
            Ok(()) => self.notify_toast(pick(self.lang, "已打开 Radmin VPN", "Opened Radmin VPN"), Tone::Green, cx),
            Err(e) => {
                self.multiplayer.tunnel_output_ok = false;
                self.multiplayer.tunnel_output = Some(e.to_string());
                self.notify_toast(e.to_string(), Tone::Red, cx);
                cx.notify();
            }
        }
    }

    pub(crate) fn multiplayer_allow_firewall(&mut self, cx: &mut Context<Self>) {
        self.run_tunnel_op(allow_lobby_firewall_ports, cx);
    }

    pub(crate) fn multiplayer_toggle_easytier(&mut self, cx: &mut Context<Self>) {
        if let Some(mut child) = self.multiplayer.easytier_child.take() {
            let _ = child.kill();
            self.multiplayer.tunnel_output_ok = true;
            self.multiplayer.tunnel_output = Some("已停止 EasyTier 托管进程".to_string());
            self.notify_toast("EasyTier 已停止", Tone::Green, cx);
            cx.notify();
            return;
        }
        let name = self.multiplayer.easytier_name.clone();
        let secret = self.multiplayer.easytier_secret.clone();
        match spawn_easytier(&name, &secret) {
            Ok(child) => {
                let pid = child.id();
                self.multiplayer.easytier_child = Some(child);
                self.multiplayer.tunnel_output_ok = true;
                self.multiplayer.tunnel_output = Some(format!("EasyTier 已在后台启动（PID {pid}）"));
                self.notify_toast("EasyTier 已启动", Tone::Green, cx);
            }
            Err(e) => {
                self.multiplayer.tunnel_output_ok = false;
                self.multiplayer.tunnel_output = Some(e.to_string());
                self.notify_toast(e.to_string(), Tone::Red, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn multiplayer_scan_rooms(&mut self, cx: &mut Context<Self>) {
        if self.multiplayer.discovering {
            return;
        }
        self.multiplayer.discovering = true;
        cx.notify();
        let task = cx.spawn(async move |view, cx| {
            let (rooms, adapters, tools) = cx
                .background_executor()
                .spawn(async move {
                    let adapters = detect_virtual_adapters();
                    let tools = detect_tunnel_tools();
                    let rooms = discover_lan_rooms(1500);
                    (rooms, adapters, tools)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.multiplayer.discovering = false;
                this.multiplayer.discovered_rooms = rooms;
                this.multiplayer.virtual_adapters = adapters;
                this.multiplayer.tunnel_tools = tools;
                cx.notify();
            });
        });
        self.multiplayer.discover_task = Some(task);
    }

    fn multiplayer_start_lobby_poll(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(400))
                    .await;
                let keep_going = view
                    .update(cx, |this, cx| {
                        let Some(handle) = this.multiplayer.lobby.as_ref() else {
                            return false;
                        };
                        let next = handle.snapshot();
                        if this.multiplayer.lobby_snapshot.as_ref() != Some(&next) {
                            this.multiplayer.lobby_snapshot = Some(next);
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        });
        self.multiplayer.lobby_poll_task = Some(task);
    }

    /// Export a fresh local preflight manifest and copy its JSON to clipboard.
    pub(crate) fn multiplayer_export_manifest(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        let data_root = self.data_root.clone();
        let generation = self.multiplayer.manifest_generation.wrapping_add(1);
        self.multiplayer.manifest_generation = generation;
        self.multiplayer.manifest_loading = true;
        self.multiplayer.diff_error = None;
        cx.notify();
        let task = cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { build_manifest_from_disk(&game, &data_root) })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.multiplayer.manifest_generation != generation {
                    return;
                }
                this.multiplayer.manifest_loading = false;
                match result.and_then(|manifest| {
                    let json = manifest_to_json(&manifest)?;
                    cx.write_to_clipboard(ClipboardItem::new_string(json.clone()));
                    this.multiplayer.diff = this
                        .multiplayer
                        .peer_draft
                        .as_ref()
                        .and_then(|draft| parse_manifest(&draft.text).ok())
                        .map(|peer| diff_manifests(&manifest, &peer));
                    this.multiplayer.diff_error = this
                        .multiplayer
                        .peer_draft
                        .as_ref()
                        .and_then(|draft| parse_manifest(&draft.text).err())
                        .map(|error| error.to_string());
                    Ok((manifest, json))
                }) {
                    Ok((manifest, _)) => {
                        this.multiplayer.manifest = Some(manifest);
                        this.multiplayer.error = None;
                        this.notify_toast(
                            pick(this.lang, "联机清单已导出并复制到剪贴板", "Preflight manifest exported and copied"),
                            Tone::Green,
                            cx,
                        );
                    }
                    Err(error) => {
                        this.multiplayer.error = Some(error.to_string());
                        this.notify_toast(error.to_string(), Tone::Red, cx);
                    }
                }
                cx.notify();
            });
        });
        self.multiplayer.manifest_task = Some(task);
    }

    /// Compare the current manifest against pasted or file-loaded peer JSON.
    pub(crate) fn multiplayer_compare_peer(&mut self, cx: &mut Context<Self>) {
        let Some(local) = self.multiplayer.manifest.clone() else {
            self.multiplayer.diff_error = Some(pick(
                self.lang,
                "请先导出本机联机清单。",
                "Export your local preflight manifest first.",
            ).to_string());
            cx.notify();
            return;
        };
        let text = self.multiplayer.peer_text.trim();
        if text.is_empty() {
            self.multiplayer.diff = None;
            self.multiplayer.diff_error = Some(pick(
                self.lang,
                "请粘贴或选择队友的清单 JSON。",
                "Paste or choose a teammate's manifest JSON.",
            ).to_string());
            cx.notify();
            return;
        }
        match parse_manifest(text) {
            Ok(peer) => {
                self.multiplayer.diff = Some(diff_manifests(&local, &peer));
                self.multiplayer.diff_error = None;
                self.multiplayer.peer_draft = Some(crate::multiplayer::DocumentDraft {
                    source: Peer,
                    text: text.to_string(),
                    path: None,
                });
            }
            Err(error) => {
                self.multiplayer.diff = None;
                self.multiplayer.diff_error = Some(error.to_string());
            }
        }
        cx.notify();
    }

    pub(crate) fn multiplayer_copy_local_manifest(&mut self, cx: &mut Context<Self>) {
        let Some(manifest) = self.multiplayer.manifest.as_ref() else {
            return;
        };
        if let Ok(json) = manifest_to_json(manifest) {
            cx.write_to_clipboard(ClipboardItem::new_string(json));
            self.notify_toast(
                pick(self.lang, "已复制本机清单 JSON", "Local manifest copied"),
                Tone::Green,
                cx,
            );
        }
    }

    /// Open the native JSON file picker and load a peer's exported manifest.
    pub(crate) fn multiplayer_pick_peer_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.multiplayer.peer_mode = crate::ui::pages::multiplayer::state::PeerDraft::File;
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(pick(self.lang, "选择联机清单 JSON", "Choose a preflight manifest JSON").into()),
        };
        let receiver = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |view, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let read_path = path.clone();
            let text = cx
                .background_executor()
                .spawn(async move { std::fs::read_to_string(&read_path) })
                .await;
            let _ = view.update_in(cx, |this, window, cx| {
                match text {
                    Ok(text) => {
                        this.multiplayer.input.update(cx, |state, cx| {
                            state.set_value(text.clone(), window, cx);
                        });
                        this.multiplayer.set_peer_document(
                            crate::multiplayer::ManifestSource::Peer,
                            text,
                            Some(path.clone()),
                        );
                        this.multiplayer_compare_peer(cx);
                    }
                    Err(error) => {
                        this.multiplayer.diff_error = Some(format!("{}: {error}", path.display()));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Run the outbound TCP + STUN + virtual adapter probe on the background executor.
    pub(crate) fn multiplayer_run_network_check(&mut self, cx: &mut Context<Self>) {
        if self.multiplayer.network_loading {
            return;
        }
        let generation = self.multiplayer.network_generation.wrapping_add(1);
        self.multiplayer.network_generation = generation;
        self.multiplayer.network_loading = true;
        self.multiplayer.network_error = None;
        cx.notify();
        let task = cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { probe_network_health() })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.multiplayer.network_generation != generation {
                    return;
                }
                this.multiplayer.network_loading = false;
                match result {
                    Ok(health) => {
                        this.multiplayer.network = Some(health);
                        this.multiplayer.network_error = None;
                    }
                    Err(error) => {
                        this.multiplayer.network_error = Some(error.to_string());
                    }
                }
                cx.notify();
            });
        });
        self.multiplayer.network_task = Some(task);
    }

    /// Refresh the current game's save list for snapshot inspection.
    pub(crate) fn multiplayer_refresh_saves(&mut self, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        let data_root = self.data_root.clone();
        let generation = self.multiplayer.snapshot_generation.wrapping_add(1);
        self.multiplayer.snapshot_generation = generation;
        self.multiplayer.snapshot_loading = true;
        self.multiplayer.error = None;
        cx.notify();
        let task = cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::saves::scan_save_files(&game, &data_root)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.multiplayer.snapshot_generation != generation {
                    return;
                }
                this.multiplayer.snapshot_loading = false;
                match result {
                    Ok(entries) => {
                        this.multiplayer.saves = entries;
                        this.multiplayer.save_checks.clear();
                        this.multiplayer.snapshot_manifest = None;
                    }
                    Err(error) => this.multiplayer.error = Some(error.to_string()),
                }
                cx.notify();
            });
        });
        self.multiplayer.snapshot_task = Some(task);
    }

    /// Compute SHA-256 and header compression info for one save row.
    /// Each row is tracked independently so rapid clicks on multiple rows
    /// do not cancel earlier checksums.
    pub(crate) fn multiplayer_check_save(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        let Some(entry) = self.multiplayer.saves.get(index).cloned() else {
            return;
        };
        if !self.multiplayer.checking_paths.insert(entry.path.clone()) {
            return;
        }
        let generation = self.multiplayer.snapshot_generation;
        let path = entry.path.clone();
        self.multiplayer.error = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { inspect_single_save(&game, &entry) })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.multiplayer.checking_paths.remove(&path);
                if this.multiplayer.snapshot_generation != generation {
                    return;
                }
                match result {
                    Ok(manifest) => {
                        this.multiplayer.snapshot_manifest = Some(manifest.clone());
                        if let Some(item) = manifest.items.first() {
                            let row = SaveCheckRow::from(item.clone());
                            this.multiplayer.save_checks.retain(|row| row.path != item.path);
                            this.multiplayer.save_checks.push(row);
                            this.multiplayer.save_checks.sort_by(|a, b| b.modified.cmp(&a.modified));
                        }
                    }
                    Err(error) => {
                        this.multiplayer.error = Some(error.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Export the computed snapshot manifest JSON to the clipboard.
    pub(crate) fn multiplayer_copy_snapshot_json(&mut self, cx: &mut Context<Self>) {
        let Some(manifest) = self.multiplayer.snapshot_manifest.as_ref() else {
            return;
        };
        if let Ok(json) = snapshot_manifest_to_json(manifest) {
            cx.write_to_clipboard(ClipboardItem::new_string(json));
            self.notify_toast(
                pick(self.lang, "快照校验清单已复制", "Snapshot manifest copied"),
                Tone::Green,
                cx,
            );
        }
    }
}

impl SaveCheckRow {
    fn from(item: SnapshotItem) -> Self {
        Self {
            file_name: item.file_name,
            path: item.path,
            size_bytes: item.size_bytes,
            modified: item.modified,
            in_game_date: item.in_game_date,
            version: item.game_version,
            sha256: item.sha256,
            compression: item.header.compression,
            entropy: item.header.body_entropy,
            error: None,
        }
    }
}

pub(crate) fn snapshot_purpose(lang: crate::ui::shared::Lang) -> &'static str {
    match lang {
        crate::ui::shared::Lang::Zh => SNAPSHOT_PURPOSE_ZH,
        crate::ui::shared::Lang::En => SNAPSHOT_PURPOSE_EN,
    }
}
