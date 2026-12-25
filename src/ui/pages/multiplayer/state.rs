//! State owned by the LAN multiplayer lobby page.

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;
use std::collections::HashSet;
use std::path::PathBuf;

use crate::contracts::SaveEntry;
use crate::multiplayer::{
    DiscoveredRoom, DocumentDraft, LobbyHandle, LobbySnapshot, LogWatcher, ManifestDiff,
    ManifestSource, MpLogEvent, NetworkHealth, PreflightManifest, SnapshotManifest,
    TunnelToolId, TunnelToolStatus, VirtualAdapter, WireGuardConfigCheck,
};
use crate::ui::shared::{pick, Lang};
use crate::ui::shell::AppView;

/// Which comparison source is currently selected in the advanced preflight section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PeerDraft {
    Paste,
    File,
}

/// One snapshot check result shown in the advanced tools section.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SaveCheckRow {
    pub file_name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub modified: String,
    pub in_game_date: String,
    pub version: String,
    pub sha256: String,
    pub compression: crate::multiplayer::SaveCompression,
    pub entropy: f64,
    pub error: Option<String>,
}

pub(crate) struct MultiplayerPage {
    // --- Real LAN Lobby state ---
    pub(crate) nickname_input: Entity<InputState>,
    pub(crate) nickname: String,
    pub(crate) room_name_input: Entity<InputState>,
    pub(crate) room_name: String,
    pub(crate) join_addr_input: Entity<InputState>,
    pub(crate) join_addr: String,
    pub(crate) lobby: Option<LobbyHandle>,
    pub(crate) lobby_snapshot: Option<LobbySnapshot>,
    pub(crate) lobby_busy: bool,
    pub(crate) lobby_poll_task: Option<Task<()>>,
    pub(crate) discovered_rooms: Vec<DiscoveredRoom>,
    pub(crate) virtual_adapters: Vec<VirtualAdapter>,
    pub(crate) tunnel_tools: Vec<TunnelToolStatus>,
    pub(crate) show_vlan_config: bool,
    pub(crate) selected_tunnel: TunnelToolId,
    pub(crate) zt_network_id_input: Entity<InputState>,
    pub(crate) zt_network_id: String,
    pub(crate) easytier_name_input: Entity<InputState>,
    pub(crate) easytier_name: String,
    pub(crate) easytier_secret_input: Entity<InputState>,
    pub(crate) easytier_secret: String,
    pub(crate) wg_check: Option<WireGuardConfigCheck>,
    pub(crate) tunnel_output: Option<String>,
    pub(crate) tunnel_output_ok: bool,
    pub(crate) tunnel_busy: bool,
    pub(crate) easytier_child: Option<std::process::Child>,
    pub(crate) discovering: bool,
    pub(crate) discover_task: Option<Task<()>>,

    // --- Runtime read-only log watcher (Phase 2) ---
    pub(crate) log_watch_enabled: bool,
    pub(crate) log_watcher: Option<LogWatcher>,
    pub(crate) log_events: Vec<MpLogEvent>,
    pub(crate) log_watch_task: Option<Task<()>>,

    // --- Advanced tools (collapsed by default) ---
    pub(crate) input: Entity<TextareaState>,
    pub(crate) peer_text: String,
    pub(crate) peer_draft: Option<DocumentDraft>,
    pub(crate) peer_mode: PeerDraft,
    pub(crate) manifest: Option<PreflightManifest>,
    pub(crate) diff: Option<ManifestDiff>,
    pub(crate) diff_error: Option<String>,
    pub(crate) manifest_generation: u64,
    pub(crate) manifest_loading: bool,
    pub(crate) manifest_task: Option<Task<()>>,
    pub(crate) network: Option<NetworkHealth>,
    pub(crate) network_loading: bool,
    pub(crate) network_error: Option<String>,
    pub(crate) network_generation: u64,
    pub(crate) network_task: Option<Task<()>>,
    pub(crate) saves: Vec<SaveEntry>,
    pub(crate) save_checks: Vec<SaveCheckRow>,
    pub(crate) snapshot_manifest: Option<SnapshotManifest>,
    pub(crate) snapshot_loading: bool,
    pub(crate) checking_paths: HashSet<PathBuf>,
    pub(crate) snapshot_generation: u64,
    pub(crate) snapshot_task: Option<Task<()>>,
    pub(crate) show_advanced: bool,
    pub(crate) error: Option<String>,
}

impl MultiplayerPage {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<AppView>, lang: Lang) -> Self {
        let default_nick = std::env::var("USERNAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| pick(lang, "玩家", "Player").to_string());

        let nickname_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(pick(lang, "你的昵称", "Your nickname"))
                .default_value(default_nick.clone())
        });
        let nick_sub = nickname_input.clone();
        cx.subscribe_in(&nickname_input, window, move |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.multiplayer.nickname = nick_sub.read(cx).value().to_string();
                cx.notify();
            }
        })
        .detach();

        let room_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(pick(lang, "例如：周末开黑局", "e.g. Weekend campaign"))
        });
        let room_sub = room_name_input.clone();
        cx.subscribe_in(&room_name_input, window, move |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.multiplayer.room_name = room_sub.read(cx).value().to_string();
                cx.notify();
            }
        })
        .detach();

        let join_addr_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(pick(lang, "输入房主 IP:端口（如 192.168.1.10:27888）", "Host IP:port (e.g. 192.168.1.10:27888)"))
        });
        let join_sub = join_addr_input.clone();
        cx.subscribe_in(&join_addr_input, window, move |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.multiplayer.join_addr = join_sub.read(cx).value().to_string();
                cx.notify();
            }
        })
        .detach();

        let zt_network_id_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(pick(lang, "16 位 Network ID（如 8056c2e21c000001）", "16-hex Network ID"))
        });
        let zt_sub = zt_network_id_input.clone();
        cx.subscribe_in(&zt_network_id_input, window, move |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.multiplayer.zt_network_id = zt_sub.read(cx).value().to_string();
                cx.notify();
            }
        })
        .detach();

        let easytier_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(pick(lang, "网络名（默认 pdx-room）", "Network name (pdx-room)"))
        });
        let et_name_sub = easytier_name_input.clone();
        cx.subscribe_in(&easytier_name_input, window, move |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.multiplayer.easytier_name = et_name_sub.read(cx).value().to_string();
                cx.notify();
            }
        })
        .detach();

        let easytier_secret_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(pick(lang, "网络密钥（与队友一致）", "Shared network secret"))
        });
        let et_sec_sub = easytier_secret_input.clone();
        cx.subscribe_in(&easytier_secret_input, window, move |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.multiplayer.easytier_secret = et_sec_sub.read(cx).value().to_string();
                cx.notify();
            }
        })
        .detach();

        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(pick(
                    lang,
                    "把队友发来的配置码粘到这里…",
                    "Paste your friend's setup code here…",
                ))
                .clean_on_escape()
        });
        let input_sub = input.clone();
        cx.subscribe_in(&input, window, move |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.multiplayer.peer_text = input_sub.read(cx).value().to_string();
                this.multiplayer.peer_draft = None;
                this.multiplayer.diff_error = None;
                cx.notify();
            }
        })
        .detach();

        Self {
            nickname_input,
            nickname: default_nick,
            room_name_input,
            room_name: String::new(),
            join_addr_input,
            join_addr: String::new(),
            lobby: None,
            lobby_snapshot: None,
            lobby_busy: false,
            lobby_poll_task: None,
            discovered_rooms: Vec::new(),
            virtual_adapters: Vec::new(),
            tunnel_tools: Vec::new(),
            show_vlan_config: false,
            selected_tunnel: TunnelToolId::Tailscale,
            zt_network_id_input,
            zt_network_id: String::new(),
            easytier_name_input,
            easytier_name: String::new(),
            easytier_secret_input,
            easytier_secret: String::new(),
            wg_check: None,
            tunnel_output: None,
            tunnel_output_ok: true,
            tunnel_busy: false,
            easytier_child: None,
            discovering: false,
            discover_task: None,
            log_watch_enabled: false,
            log_watcher: None,
            log_events: Vec::new(),
            log_watch_task: None,
            input,
            peer_text: String::new(),
            peer_draft: None,
            peer_mode: PeerDraft::Paste,
            manifest: None,
            diff: None,
            diff_error: None,
            manifest_generation: 0,
            manifest_loading: false,
            manifest_task: None,
            network: None,
            network_loading: false,
            network_error: None,
            network_generation: 0,
            network_task: None,
            saves: Vec::new(),
            save_checks: Vec::new(),
            snapshot_manifest: None,
            snapshot_loading: false,
            checking_paths: HashSet::new(),
            snapshot_generation: 0,
            snapshot_task: None,
            show_advanced: false,
            error: None,
        }
    }

    /// Cancel in-flight background probes when leaving the page.
    /// Note: an active LAN lobby stays alive so teammates don't get dropped
    /// if the user briefly checks Playsets or Settings!
    pub(crate) fn stop(&mut self) {
        self.network_generation = self.network_generation.wrapping_add(1);
        self.snapshot_generation = self.snapshot_generation.wrapping_add(1);
        self.network_task = None;
        self.snapshot_task = None;
        self.manifest_task = None;
        self.discover_task = None;
        self.network_loading = false;
        self.manifest_loading = false;
        self.snapshot_loading = false;
        self.discovering = false;
        self.checking_paths.clear();
    }

    pub(crate) fn set_peer_document(&mut self, source: ManifestSource, text: String, path: Option<PathBuf>) {
        self.peer_text = text.clone();
        self.peer_draft = Some(DocumentDraft { source, text, path });
        self.diff_error = None;
    }
}

impl Drop for MultiplayerPage {
    fn drop(&mut self) {
        if let Some(mut child) = self.easytier_child.take() {
            let _ = child.kill();
        }
    }
}
