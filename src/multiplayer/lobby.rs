//! Lightweight, serverless LAN / Virtual-LAN multiplayer lobby.
//!
//! Works on any local Wi-Fi/Ethernet or virtual LAN (WireGuard / Tailscale /
//! ZeroTier) using standard TCP + UDP broadcast — zero external servers, zero
//! DLL patching, and zero auth bypass.
//!
//! Scope:
//! - Host / discover / join a pre-game room;
//! - Sync player list, nickname, Ready status and real TCP heartbeat RTT;
//! - Automatically compare every guest's `PreflightManifest` (version, DLC,
//!   playset & mod order) against the host baseline;
//! - Signal when the host launches the game so guests know to click Play.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::contracts::{AppError, AppResult, ErrorKind};

use super::network::{detect_virtual_adapters, VirtualAdapter};
use super::preflight::{diff_manifests, PreflightManifest};

pub const DEFAULT_TCP_PORT: u16 = 27888;
pub const DISCOVERY_UDP_PORT: u16 = 27889;
const DISCOVERY_MAGIC: &str = "pdxnext.lan.v1";

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Priority score for virtual LAN adapters so Tailscale / WireGuard / ZeroTier
/// always outrank plain LAN / physical addresses.
fn virtual_lan_priority(adapter: &VirtualAdapter) -> u8 {
    let k = adapter.kind.to_ascii_lowercase();
    if k.contains("tailscale") {
        50
    } else if k.contains("wireguard") {
        45
    } else if k.contains("zerotier") {
        40
    } else if k.contains("radmin") || k.contains("hamachi") || k.contains("easytier") {
        35
    } else {
        20
    }
}

/// Choose the primary shareable `ip:port` for a hosted room.
/// Virtual LAN adapters ALWAYS take highest priority over plain LAN IPs.
/// Returns `(primary_addr, virtual_lan_label, alternate_addrs)`.
pub fn pick_preferred_host_addr(
    port: u16,
    virtual_adapters: &[VirtualAdapter],
) -> (String, Option<String>, Vec<String>) {
    let physical = local_share_addr(port);
    let mut ranked: Vec<&VirtualAdapter> = virtual_adapters
        .iter()
        .filter(|a| a.ipv4.iter().any(|ip| !ip.trim().is_empty()))
        .collect();
    ranked.sort_by_key(|a| std::cmp::Reverse(virtual_lan_priority(a)));

    if let Some(best) = ranked.first() {
        let best_ip = best
            .ipv4
            .iter()
            .find(|ip| !ip.trim().is_empty())
            .cloned()
            .unwrap_or_default();
        let primary = format!("{best_ip}:{port}");
        let mut alts = Vec::new();
        for adapter in ranked.iter().skip(1) {
            if let Some(ip) = adapter.ipv4.iter().find(|ip| !ip.trim().is_empty()) {
                let candidate = format!("{ip}:{port}");
                if candidate != primary && !alts.contains(&candidate) {
                    alts.push(candidate);
                }
            }
        }
        if physical != primary && !alts.contains(&physical) {
            alts.push(physical);
        }
        return (primary, Some(best.kind.clone()), alts);
    }

    (physical, None, Vec::new())
}

/// Detect a shareable local IPv4 address for LAN / virtual-LAN peers.
pub fn local_share_addr(port: u16) -> String {
    let ip = UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("8.8.8.8:80")?;
            Ok(s.local_addr()?.ip().to_string())
        })
        .unwrap_or_else(|_| "127.0.0.1".to_string());
    format!("{ip}:{port}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LobbyRole {
    Host,
    Client,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LobbyPlayer {
    pub id: u64,
    pub nickname: String,
    pub is_host: bool,
    pub ready: bool,
    pub rtt_ms: Option<u64>,
    pub consistent: bool,
    pub diff_count: usize,
    pub diff_summary: String,
    pub game_version: String,
    pub mod_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredRoom {
    pub room_id: String,
    pub room_name: String,
    pub host_name: String,
    pub game_id: String,
    pub game_name: String,
    pub game_version: String,
    pub addr: String,
    pub player_count: usize,
    pub max_players: usize,
    pub last_seen_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LobbySnapshot {
    pub room_id: String,
    pub room_name: String,
    pub host_addr: String,
    pub game_id: String,
    pub game_name: String,
    pub game_version: String,
    pub role: LobbyRole,
    pub self_id: u64,
    pub self_ready: bool,
    pub max_players: usize,
    pub players: Vec<LobbyPlayer>,
    pub host_started: bool,
    #[serde(default = "default_network_backend")]
    pub network_backend: String,
    #[serde(default)]
    pub virtual_lan_name: Option<String>,
    #[serde(default)]
    pub alternate_addrs: Vec<String>,
    pub last_error: Option<String>,
}

fn default_network_backend() -> String {
    "default".to_string()
}

impl LobbySnapshot {
    pub fn all_consistent(&self) -> bool {
        self.players.iter().all(|p| p.consistent)
    }

    pub fn ready_count(&self) -> usize {
        self.players.iter().filter(|p| p.ready).count()
    }

    /// Recommend the best player to host: prefers consistent config, lowest
    /// measured RTT, and keeps the current host on ties.
    pub fn recommended_host_id(&self) -> Option<u64> {
        self.players
            .iter()
            .min_by_key(|p| {
                let consistency_rank = if p.consistent { 0u8 } else { 1u8 };
                let rtt_rank = p.rtt_ms.unwrap_or(9_999);
                let host_tiebreak = if p.is_host { 0u8 } else { 1u8 };
                (consistency_rank, rtt_rank, host_tiebreak, p.id)
            })
            .map(|p| p.id)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientMsg {
    Hello {
        nickname: String,
        manifest: PreflightManifest,
    },
    SetReady {
        ready: bool,
    },
    Ping {
        ts_ms: u64,
    },
    Leave,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ServerMsg {
    Welcome {
        player_id: u64,
    },
    RoomState(LobbySnapshot),
    Pong {
        ts_ms: u64,
    },
    GameStarting,
    Error {
        message: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DiscoveryBeacon {
    magic: String,
    room_id: String,
    room_name: String,
    host_name: String,
    game_id: String,
    game_name: String,
    game_version: String,
    tcp_port: u16,
    player_count: usize,
    max_players: usize,
}

fn send_json_line<T: Serialize>(stream: &mut TcpStream, msg: &T) -> std::io::Result<()> {
    let mut line = serde_json::to_string(msg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    stream.flush()
}

fn summarize_diff(host: &PreflightManifest, guest: &PreflightManifest) -> (bool, usize, String) {
    let diff = diff_manifests(host, guest);
    let total = diff.summary.mismatches + diff.summary.missing_local + diff.summary.missing_peer;
    if total == 0 {
        (true, 0, "一致".to_string())
    } else {
        let mut parts = Vec::new();
        if diff.summary.missing_peer > 0 {
            parts.push(format!("缺 {}", diff.summary.missing_peer));
        }
        if diff.summary.missing_local > 0 {
            parts.push(format!("多 {}", diff.summary.missing_local));
        }
        if diff.summary.mismatches > 0 {
            parts.push(format!("不同 {}", diff.summary.mismatches));
        }
        (false, total, format!("差 {total} 项（{}）", parts.join(" / ")))
    }
}

/// Active handle to either a hosted or joined LAN lobby.
/// Dropping it cleanly signals peers and shuts down background threads.
pub struct LobbyHandle {
    state: Arc<Mutex<LobbySnapshot>>,
    stop: Arc<AtomicBool>,
    // Host-side broadcast channels (each connected client's cloned stream)
    client_tx: Option<Arc<Mutex<HashMap<u64, TcpStream>>>>,
    // Client-side write stream
    server_tx: Option<Arc<Mutex<TcpStream>>>,
    threads: Vec<JoinHandle<()>>,
}

impl LobbyHandle {
    /// Start hosting a new LAN room. Attempts `DEFAULT_TCP_PORT` first and
    /// falls back to an OS-assigned port if already occupied.
    pub fn host(
        room_name: String,
        nickname: String,
        game_id: String,
        game_name: String,
        game_version: String,
        manifest: PreflightManifest,
        max_players: usize,
    ) -> AppResult<Self> {
        let listener = TcpListener::bind(("0.0.0.0", DEFAULT_TCP_PORT))
            .or_else(|_| TcpListener::bind(("0.0.0.0", 0)))
            .map_err(|e| AppError::new(ErrorKind::Io, format!("无法创建房间端口: {e}")))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| AppError::new(ErrorKind::Io, format!("设置监听非阻塞失败: {e}")))?;
        let port = listener
            .local_addr()
            .map_err(|e| AppError::new(ErrorKind::Io, e.to_string()))?
            .port();
        let virtual_adapters = detect_virtual_adapters();
        let (host_addr, virtual_lan_name, alternate_addrs) =
            pick_preferred_host_addr(port, &virtual_adapters);
        let room_id = format!("room-{}-{}", port, now_ms() % 100_000);
        let max_players = max_players.clamp(2, 32);
        let host_player = LobbyPlayer {
            id: 1,
            nickname: if nickname.trim().is_empty() {
                "房主".to_string()
            } else {
                nickname.trim().to_string()
            },
            is_host: true,
            ready: true,
            rtt_ms: Some(0),
            consistent: true,
            diff_count: 0,
            diff_summary: "房主基准".to_string(),
            game_version: game_version.clone(),
            mod_count: manifest.mods.len(),
        };
        let snapshot = LobbySnapshot {
            room_id: room_id.clone(),
            room_name: if room_name.trim().is_empty() {
                format!("{} 联机房间", game_name)
            } else {
                room_name.trim().to_string()
            },
            host_addr,
            game_id,
            game_name,
            game_version,
            role: LobbyRole::Host,
            self_id: 1,
            self_ready: true,
            max_players,
            players: vec![host_player],
            host_started: false,
            network_backend: default_network_backend(),
            virtual_lan_name,
            alternate_addrs,
            last_error: None,
        };

        let state = Arc::new(Mutex::new(snapshot));
        let stop = Arc::new(AtomicBool::new(false));
        let clients: Arc<Mutex<HashMap<u64, TcpStream>>> = Arc::new(Mutex::new(HashMap::new()));
        let next_id = Arc::new(AtomicU64::new(2));
        let host_manifest = Arc::new(manifest);

        let mut threads = Vec::new();

        // Accept thread
        {
            let state = Arc::clone(&state);
            let stop = Arc::clone(&stop);
            let clients = Arc::clone(&clients);
            let next_id = Arc::clone(&next_id);
            let host_manifest = Arc::clone(&host_manifest);
            threads.push(thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _peer_addr)) => {
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                            let id = next_id.fetch_add(1, Ordering::Relaxed);
                            let full = {
                                let guard = state.lock().unwrap_or_else(|e| e.into_inner());
                                guard.players.len() >= guard.max_players
                            };
                            if full {
                                let mut s = stream;
                                let _ = send_json_line(
                                    &mut s,
                                    &ServerMsg::Error {
                                        message: "房间已满".to_string(),
                                    },
                                );
                                continue;
                            }
                            let Ok(writer) = stream.try_clone() else {
                                continue;
                            };
                            if let Ok(mut map) = clients.lock() {
                                map.insert(id, writer);
                            }
                            let state = Arc::clone(&state);
                            let stop = Arc::clone(&stop);
                            let clients = Arc::clone(&clients);
                            let host_manifest = Arc::clone(&host_manifest);
                            thread::spawn(move || {
                                handle_guest_connection(
                                    id,
                                    stream,
                                    state,
                                    stop,
                                    clients,
                                    host_manifest,
                                );
                            });
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(50));
                        }
                        Err(_) => {
                            thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
            }));
        }

        // UDP broadcast beacon thread for LAN / virtual-LAN discovery
        {
            let state = Arc::clone(&state);
            let stop = Arc::clone(&stop);
            threads.push(thread::spawn(move || {
                let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
                    return;
                };
                let _ = sock.set_broadcast(true);
                while !stop.load(Ordering::Relaxed) {
                    let beacon = {
                        let g = state.lock().unwrap_or_else(|e| e.into_inner());
                        let host_name = g
                            .players
                            .first()
                            .map(|p| p.nickname.clone())
                            .unwrap_or_default();
                        DiscoveryBeacon {
                            magic: DISCOVERY_MAGIC.to_string(),
                            room_id: g.room_id.clone(),
                            room_name: g.room_name.clone(),
                            host_name,
                            game_id: g.game_id.clone(),
                            game_name: g.game_name.clone(),
                            game_version: g.game_version.clone(),
                            tcp_port: port,
                            player_count: g.players.len(),
                            max_players: g.max_players,
                        }
                    };
                    if let Ok(payload) = serde_json::to_vec(&beacon) {
                        let _ = sock.send_to(&payload, ("255.255.255.255", DISCOVERY_UDP_PORT));
                        let _ = sock.send_to(&payload, ("127.0.0.1", DISCOVERY_UDP_PORT));
                    }
                    for _ in 0..20 {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                }
            }));
        }

        Ok(Self {
            state,
            stop,
            client_tx: Some(clients),
            server_tx: None,
            threads,
        })
    }

    /// Join an existing LAN room at `addr` (e.g. `192.168.1.10:27888`).
    pub fn join(
        addr: &str,
        nickname: String,
        manifest: PreflightManifest,
    ) -> AppResult<Self> {
        let trimmed = addr.trim();
        let target = if trimmed.contains(':') {
            trimmed.to_string()
        } else {
            format!("{trimmed}:{DEFAULT_TCP_PORT}")
        };
        let socket_addr: SocketAddr = target
            .parse()
            .map_err(|_| AppError::new(ErrorKind::InvalidData, format!("房间地址格式无效: {target}")))?;
        let mut stream = TcpStream::connect_timeout(&socket_addr, Duration::from_secs(4))
            .map_err(|e| AppError::new(ErrorKind::Io, format!("无法连接到房间 {target}: {e}")))?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

        let hello = ClientMsg::Hello {
            nickname: if nickname.trim().is_empty() {
                "队友".to_string()
            } else {
                nickname.trim().to_string()
            },
            manifest: manifest.clone(),
        };
        send_json_line(&mut stream, &hello)
            .map_err(|e| AppError::new(ErrorKind::Io, format!("发送入房信息失败: {e}")))?;

        let writer = stream
            .try_clone()
            .map_err(|e| AppError::new(ErrorKind::Io, e.to_string()))?;
        let server_tx = Arc::new(Mutex::new(writer));

        let initial = LobbySnapshot {
            room_id: String::new(),
            room_name: "连接中…".to_string(),
            host_addr: target.clone(),
            game_id: manifest.game_id.clone(),
            game_name: manifest.game_name.clone(),
            game_version: manifest.game_version.clone(),
            role: LobbyRole::Client,
            self_id: 0,
            self_ready: false,
            max_players: 4,
            players: Vec::new(),
            host_started: false,
            network_backend: default_network_backend(),
            virtual_lan_name: None,
            alternate_addrs: Vec::new(),
            last_error: None,
        };
        let state = Arc::new(Mutex::new(initial));
        let stop = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::new();

        // Reader thread
        {
            let state = Arc::clone(&state);
            let stop = Arc::clone(&stop);
            threads.push(thread::spawn(move || {
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                while !stop.load(Ordering::Relaxed) {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) => {
                            let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
                            g.last_error = Some("与房主的连接已断开".to_string());
                            break;
                        }
                        Ok(_) => {
                            let Ok(msg) = serde_json::from_str::<ServerMsg>(line.trim()) else {
                                continue;
                            };
                            let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
                            match msg {
                                ServerMsg::Welcome { player_id } => {
                                    g.self_id = player_id;
                                }
                                ServerMsg::RoomState(mut snap) => {
                                    snap.role = LobbyRole::Client;
                                    snap.self_id = g.self_id;
                                    snap.self_ready = snap
                                        .players
                                        .iter()
                                        .find(|p| p.id == g.self_id)
                                        .is_some_and(|p| p.ready);
                                    snap.host_started = g.host_started || snap.host_started;
                                    snap.last_error = None;
                                    *g = snap;
                                }
                                ServerMsg::Pong { ts_ms } => {
                                    let rtt = now_ms().saturating_sub(ts_ms);
                                    let self_id = g.self_id;
                                    if let Some(me) = g.players.iter_mut().find(|p| p.id == self_id) {
                                        me.rtt_ms = Some(rtt);
                                    }
                                }
                                ServerMsg::GameStarting => {
                                    g.host_started = true;
                                }
                                ServerMsg::Error { message } => {
                                    g.last_error = Some(message);
                                }
                            }
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                            ) =>
                        {
                            continue;
                        }
                        Err(_) => {
                            let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
                            g.last_error = Some("连接异常中断".to_string());
                            break;
                        }
                    }
                }
            }));
        }

        // Heartbeat ping thread (updates real TCP RTT every 2s)
        {
            let stop = Arc::clone(&stop);
            let server_tx = Arc::clone(&server_tx);
            threads.push(thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    if let Ok(mut s) = server_tx.lock() {
                        let _ = send_json_line(&mut s, &ClientMsg::Ping { ts_ms: now_ms() });
                    }
                    for _ in 0..20 {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                }
            }));
        }

        Ok(Self {
            state,
            stop,
            client_tx: None,
            server_tx: Some(server_tx),
            threads,
        })
    }

    pub fn snapshot(&self) -> LobbySnapshot {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_ready(&self, ready: bool) {
        if let Some(ref clients) = self.client_tx {
            let snap = {
                let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
                g.self_ready = ready;
                let self_id = g.self_id;
                if let Some(me) = g.players.iter_mut().find(|p| p.id == self_id) {
                    me.ready = ready;
                }
                g.clone()
            };
            broadcast_state(clients, &snap);
        } else if let Some(ref server_tx) = self.server_tx {
            {
                let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
                g.self_ready = ready;
            }
            if let Ok(mut s) = server_tx.lock() {
                let _ = send_json_line(&mut s, &ClientMsg::SetReady { ready });
            }
        }
    }

    /// Host broadcasts `GameStarting` so all connected teammates see the prompt
    /// to click Launch.
    pub fn signal_start(&self) {
        let Some(ref clients) = self.client_tx else {
            return;
        };
        {
            let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            g.host_started = true;
        }
        if let Ok(mut map) = clients.lock() {
            for (_, stream) in map.iter_mut() {
                let _ = send_json_line(stream, &ServerMsg::GameStarting);
            }
        }
    }

    /// Host updates the room's unified multiplayer backend (`default` / `steam`
    /// / `nakama`) and pushes the updated snapshot to all guests.
    pub fn set_network_backend(&self, backend: &str) {
        let Some(ref clients) = self.client_tx else {
            return;
        };
        let normalized = match backend {
            "steam" => "steam",
            "nakama" => "nakama",
            _ => "default",
        };
        let snap = {
            let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            g.network_backend = normalized.to_string();
            g.clone()
        };
        broadcast_state(clients, &snap);
    }
}

impl Drop for LobbyHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(ref server_tx) = self.server_tx {
            if let Ok(mut s) = server_tx.lock() {
                let _ = send_json_line(&mut s, &ClientMsg::Leave);
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
        }
        if let Some(ref clients) = self.client_tx {
            if let Ok(mut map) = clients.lock() {
                for (_, s) in map.drain() {
                    let _ = s.shutdown(std::net::Shutdown::Both);
                }
            }
        }
        for h in self.threads.drain(..) {
            let _ = h.join();
        }
    }
}

fn broadcast_state(clients: &Arc<Mutex<HashMap<u64, TcpStream>>>, snap: &LobbySnapshot) {
    if let Ok(mut map) = clients.lock() {
        let mut dead = Vec::new();
        for (&id, stream) in map.iter_mut() {
            if send_json_line(stream, &ServerMsg::RoomState(snap.clone())).is_err() {
                dead.push(id);
            }
        }
        for id in dead {
            map.remove(&id);
        }
    }
}

fn handle_guest_connection(
    player_id: u64,
    stream: TcpStream,
    state: Arc<Mutex<LobbySnapshot>>,
    stop: Arc<AtomicBool>,
    clients: Arc<Mutex<HashMap<u64, TcpStream>>>,
    host_manifest: Arc<PreflightManifest>,
) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let mut joined = false;

    while !stop.load(Ordering::Relaxed) {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let Ok(msg) = serde_json::from_str::<ClientMsg>(line.trim()) else {
                    continue;
                };
                match msg {
                    ClientMsg::Hello { nickname, manifest } => {
                        let (consistent, diff_count, diff_summary) =
                            summarize_diff(&host_manifest, &manifest);
                        let player = LobbyPlayer {
                            id: player_id,
                            nickname: if nickname.trim().is_empty() {
                                format!("玩家 {player_id}")
                            } else {
                                nickname.trim().to_string()
                            },
                            is_host: false,
                            ready: false,
                            rtt_ms: None,
                            consistent,
                            diff_count,
                            diff_summary,
                            game_version: manifest.game_version.clone(),
                            mod_count: manifest.mods.len(),
                        };
                        if let Ok(mut map) = clients.lock() {
                            if let Some(s) = map.get_mut(&player_id) {
                                let _ = send_json_line(s, &ServerMsg::Welcome { player_id });
                            }
                        }
                        let snap = {
                            let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
                            g.players.retain(|p| p.id != player_id);
                            g.players.push(player);
                            g.clone()
                        };
                        joined = true;
                        broadcast_state(&clients, &snap);
                    }
                    ClientMsg::SetReady { ready } => {
                        let snap = {
                            let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
                            if let Some(p) = g.players.iter_mut().find(|p| p.id == player_id) {
                                p.ready = ready;
                            }
                            g.clone()
                        };
                        broadcast_state(&clients, &snap);
                    }
                    ClientMsg::Ping { ts_ms } => {
                        if let Ok(mut map) = clients.lock() {
                            if let Some(s) = map.get_mut(&player_id) {
                                let _ = send_json_line(s, &ServerMsg::Pong { ts_ms });
                            }
                        }
                    }
                    ClientMsg::Leave => break,
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(_) => break,
        }
    }

    if let Ok(mut map) = clients.lock() {
        map.remove(&player_id);
    }
    if joined {
        let snap = {
            let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
            g.players.retain(|p| p.id != player_id);
            g.clone()
        };
        broadcast_state(&clients, &snap);
    }
}

/// Listen briefly for LAN / virtual-LAN UDP room beacons.
pub fn discover_lan_rooms(timeout_ms: u64) -> Vec<DiscoveredRoom> {
    let Ok(sock) = UdpSocket::bind(("0.0.0.0", DISCOVERY_UDP_PORT)) else {
        return Vec::new();
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(200)));
    let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.clamp(200, 4000));
    let mut rooms: HashMap<String, DiscoveredRoom> = HashMap::new();
    let mut buf = [0u8; 4096];

    while std::time::Instant::now() < deadline {
        match sock.recv_from(&mut buf) {
            Ok((len, src)) => {
                if let Ok(beacon) = serde_json::from_slice::<DiscoveryBeacon>(&buf[..len]) {
                    if beacon.magic != DISCOVERY_MAGIC {
                        continue;
                    }
                    let addr = format!("{}:{}", src.ip(), beacon.tcp_port);
                    rooms.insert(
                        beacon.room_id.clone(),
                        DiscoveredRoom {
                            room_id: beacon.room_id,
                            room_name: beacon.room_name,
                            host_name: beacon.host_name,
                            game_id: beacon.game_id,
                            game_name: beacon.game_name,
                            game_version: beacon.game_version,
                            addr,
                            player_count: beacon.player_count,
                            max_players: beacon.max_players,
                            last_seen_ms: now_ms(),
                        },
                    );
                }
            }
            Err(_) => continue,
        }
    }

    let mut list: Vec<DiscoveredRoom> = rooms.into_values().collect();
    list.sort_by(|a, b| a.room_name.cmp(&b.room_name));
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiplayer::preflight::{MANIFEST_FORMAT, ManifestMod};

    fn sample_manifest(mods: Vec<&str>) -> PreflightManifest {
        PreflightManifest {
            format: MANIFEST_FORMAT.to_string(),
            format_version: "1".to_string(),
            generated_at: "2026-12-25T00:00:00Z".to_string(),
            game_id: "ck3".to_string(),
            game_name: "Crusader Kings III".to_string(),
            game_version: "1.21.2".to_string(),
            raw_version: "1.21.2".to_string(),
            playset_name: Some("Default".to_string()),
            dlc: Vec::new(),
            mods: mods
                .into_iter()
                .enumerate()
                .map(|(i, id)| ManifestMod {
                    mod_id: id.to_string(),
                    name: id.to_string(),
                    enabled: true,
                    position: i,
                })
                .collect(),
        }
    }

    #[test]
    fn loopback_host_join_ready_and_start_flow() {
        let host_m = sample_manifest(vec!["mod_a", "mod_b"]);
        let host = LobbyHandle::host(
            "周末开黑".to_string(),
            "HostUser".to_string(),
            "ck3".to_string(),
            "Crusader Kings III".to_string(),
            "1.21.2".to_string(),
            host_m,
            4,
        )
        .expect("host should bind");
        let port = host
            .snapshot()
            .host_addr
            .rsplit(':')
            .next()
            .unwrap()
            .parse::<u16>()
            .unwrap();
        let addr = format!("127.0.0.1:{port}");

        // Guest joins with mismatched mod list
        let guest_m = sample_manifest(vec!["mod_a", "mod_c"]);
        let guest = LobbyHandle::join(&addr, "GuestUser".to_string(), guest_m)
            .expect("guest should join");

        // Wait briefly for TCP sync
        let mut synced = false;
        for _ in 0..30 {
            if host.snapshot().players.len() == 2 && guest.snapshot().players.len() == 2 {
                synced = true;
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(synced, "host and guest should both see 2 players");

        let h_snap = host.snapshot();
        let guest_row = h_snap.players.iter().find(|p| !p.is_host).unwrap();
        assert_eq!(guest_row.nickname, "GuestUser");
        assert!(!guest_row.consistent);
        assert!(guest_row.diff_count > 0);

        guest.set_ready(true);
        let mut ready_synced = false;
        for _ in 0..20 {
            if host.snapshot().players.iter().any(|p| !p.is_host && p.ready) {
                ready_synced = true;
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(ready_synced, "ready toggle should sync to host");

        host.signal_start();
        let mut start_synced = false;
        for _ in 0..20 {
            if guest.snapshot().host_started {
                start_synced = true;
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(start_synced, "host GameStarting should sync to guest");

        drop(guest);
        let mut left = false;
        for _ in 0..20 {
            if host.snapshot().players.len() == 1 {
                left = true;
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(left, "dropping guest should update host player count");
    }

    #[test]
    fn virtual_lan_takes_highest_priority_for_host_addr() {
        let adapters = vec![
            VirtualAdapter {
                name: "ZeroTier One".to_string(),
                kind: "ZeroTier".to_string(),
                ipv4: vec!["10.147.20.5".to_string()],
            },
            VirtualAdapter {
                name: "Tailscale".to_string(),
                kind: "Tailscale".to_string(),
                ipv4: vec!["100.88.1.9".to_string()],
            },
        ];
        let (primary, label, alts) = pick_preferred_host_addr(27888, &adapters);
        assert_eq!(primary, "100.88.1.9:27888");
        assert_eq!(label.as_deref(), Some("Tailscale"));
        assert!(alts.iter().any(|a| a == "10.147.20.5:27888"));
    }
}
