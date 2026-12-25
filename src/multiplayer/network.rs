//! Pre-session network health: TCP latency/jitter, RFC 5389 STUN mapping and
//! read-only virtual LAN adapter detection.
//!
//! Everything is outbound probing initiated by the user clicking "Run check".
//! No firewall rule is opened, no port is forwarded and no inbound socket is
//! exposed beyond the temporary STUN UDP socket's read timeout.

use crate::contracts::{AppError, AppResult, ErrorKind};
use serde::{Deserialize, Serialize};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const DEFAULT_TCP_PROBE_SITES: &[&str] = &[
    "steamcommunity.com:443",
    "api.paradox-interactive.com:443",
];

pub const DEFAULT_STUN_SERVERS: &[StunServer] = &[
    StunServer {
        label: "Google STUN 1",
        host: "stun.l.google.com",
        port: 19302,
    },
    StunServer {
        label: "Google STUN 2",
        host: "stun1.l.google.com",
        port: 19302,
    },
    StunServer {
        label: "Cloudflare STUN",
        host: "stun.cloudflare.com",
        port: 3478,
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StunServer {
    pub label: &'static str,
    pub host: &'static str,
    pub port: u16,
}

impl StunServer {
    pub fn address_label(self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

// ---------------------------------------------------------------------------
// RFC 5389 STUN Binding Request / Response encoding and decoding
// ---------------------------------------------------------------------------

const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;
const STUN_TYPE_BINDING_REQUEST: u16 = 0x0001;
const STUN_TYPE_BINDING_SUCCESS: u16 = 0x0101;
const STUN_ATTR_MAPPED_ADDRESS: u16 = 0x0001;
const STUN_ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;
const STUN_HEADER_LEN: usize = 20;

/// Encode a 20-byte RFC 5389 Binding Request with the given 12-byte transaction ID.
pub fn encode_binding_request(transaction_id: &[u8; 12]) -> [u8; STUN_HEADER_LEN] {
    let mut packet = [0u8; STUN_HEADER_LEN];
    packet[0..2].copy_from_slice(&STUN_TYPE_BINDING_REQUEST.to_be_bytes());
    packet[2..4].copy_from_slice(&0u16.to_be_bytes()); // zero attributes
    packet[4..8].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    packet[8..20].copy_from_slice(transaction_id);
    packet
}

/// Decoded result of a Binding Success Response.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StunBinding {
    pub mapped_address: SocketAddr,
    pub xor_mapped: bool,
}

/// Parse a Binding Success Response and extract XOR-MAPPED-ADDRESS (preferred)
/// or MAPPED-ADDRESS, validating magic cookie and transaction ID.
pub fn decode_binding_response(
    packet: &[u8],
    expected_transaction_id: &[u8; 12],
) -> Result<StunBinding, String> {
    if packet.len() < STUN_HEADER_LEN {
        return Err("STUN 响应短于 20 字节头".to_string());
    }
    let msg_type = u16::from_be_bytes([packet[0], packet[1]]);
    if msg_type != STUN_TYPE_BINDING_SUCCESS {
        return Err(format!("非 STUN Binding Success 报文 (type=0x{msg_type:04x})"));
    }
    let msg_len = u16::from_be_bytes([packet[2], packet[3]]) as usize;
    if packet.len() < STUN_HEADER_LEN + msg_len {
        return Err("STUN 报文长度字段超出实际缓冲区".to_string());
    }
    let cookie = u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]);
    if cookie != STUN_MAGIC_COOKIE {
        return Err(format!("STUN magic cookie 不匹配: 0x{cookie:08x}"));
    }
    if &packet[8..20] != expected_transaction_id {
        return Err("STUN transaction ID 不匹配".to_string());
    }

    let mut offset = STUN_HEADER_LEN;
    let end = STUN_HEADER_LEN + msg_len;
    let mut plain: Option<SocketAddr> = None;
    while offset + 4 <= end {
        let attr_type = u16::from_be_bytes([packet[offset], packet[offset + 1]]);
        let attr_len = u16::from_be_bytes([packet[offset + 2], packet[offset + 3]]) as usize;
        offset += 4;
        if offset + attr_len > end || attr_len < 8 {
            break;
        }
        if attr_type == STUN_ATTR_XOR_MAPPED_ADDRESS
            || attr_type == STUN_ATTR_MAPPED_ADDRESS
        {
            let family = packet[offset + 1];
            if family == 0x01 {
                let raw_port =
                    u16::from_be_bytes([packet[offset + 2], packet[offset + 3]]);
                let port = if attr_type == STUN_ATTR_XOR_MAPPED_ADDRESS {
                    raw_port ^ ((STUN_MAGIC_COOKIE >> 16) as u16)
                } else {
                    raw_port
                };
                let mut ip = [
                    packet[offset + 4],
                    packet[offset + 5],
                    packet[offset + 6],
                    packet[offset + 7],
                ];
                if attr_type == STUN_ATTR_XOR_MAPPED_ADDRESS {
                    let cookie_bytes = STUN_MAGIC_COOKIE.to_be_bytes();
                    for idx in 0..4 {
                        ip[idx] ^= cookie_bytes[idx];
                    }
                }
                let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::from(ip)), port);
                if attr_type == STUN_ATTR_XOR_MAPPED_ADDRESS {
                    return Ok(StunBinding {
                        mapped_address: addr,
                        xor_mapped: true,
                    });
                }
                plain = Some(addr);
            }
        }
        let padded = (attr_len + 3) & !3;
        offset += padded;
    }
    plain
        .map(|mapped_address| StunBinding {
            mapped_address,
            xor_mapped: false,
        })
        .ok_or_else(|| "STUN 响应中未找到 IPv4 MAPPED-ADDRESS".to_string())
}

/// Build a well-formed Binding Success Response (used by unit tests and local
/// loopback verification).
pub fn encode_binding_response(
    transaction_id: &[u8; 12],
    mapped: SocketAddr,
) -> Vec<u8> {
    let mut packet = Vec::with_capacity(32);
    packet.extend_from_slice(&STUN_TYPE_BINDING_SUCCESS.to_be_bytes());
    packet.extend_from_slice(&12u16.to_be_bytes());
    packet.extend_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    packet.extend_from_slice(transaction_id);
    match mapped {
        SocketAddr::V4(v4) => {
            packet.extend_from_slice(&STUN_ATTR_XOR_MAPPED_ADDRESS.to_be_bytes());
            packet.extend_from_slice(&8u16.to_be_bytes());
            packet.push(0);
            packet.push(0x01);
            let xport = v4.port() ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
            packet.extend_from_slice(&xport.to_be_bytes());
            let ip = u32::from(*v4.ip()) ^ STUN_MAGIC_COOKIE;
            packet.extend_from_slice(&ip.to_be_bytes());
        }
        SocketAddr::V6(_) => {}
    }
    packet
}

// ---------------------------------------------------------------------------
// NAT classification and host suitability
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NatMapping {
    /// Same external IP and port across multiple STUN destinations.
    EndpointIndependent,
    /// Same external IP, different mapped ports per destination.
    PortDependent,
    /// CGNAT (100.64.0.0/10) or RFC 1918 address leaked as mapped address.
    CgnatOrPrivate,
    /// Fewer than 2 reachable STUN servers.
    Insufficient,
}

impl NatMapping {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::EndpointIndependent => "端口一致（独立映射 EIM）",
            Self::PortDependent => "随目标变端口（限制映射）",
            Self::CgnatOrPrivate => "CGNAT / 私网映射",
            Self::Insufficient => "探测样本不足",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::EndpointIndependent => "Endpoint-Independent (EIM)",
            Self::PortDependent => "Port-dependent mapping",
            Self::CgnatOrPrivate => "CGNAT / private mapping",
            Self::Insufficient => "Insufficient samples",
        }
    }
}

pub fn classify_nat_mapping(mapped: &[SocketAddr]) -> NatMapping {
    if mapped.len() < 2 {
        return NatMapping::Insufficient;
    }
    let first_ip = mapped[0].ip();
    if mapped.iter().any(|addr| is_private_or_cgnat(&addr.ip())) {
        return NatMapping::CgnatOrPrivate;
    }
    if mapped.iter().all(|addr| addr.port() == mapped[0].port())
        && mapped.iter().all(|addr| addr.ip() == first_ip)
    {
        NatMapping::EndpointIndependent
    } else {
        NatMapping::PortDependent
    }
}

fn is_private_or_cgnat(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            octets[0] == 10
                || octets[0] == 127
                || (octets[0] == 172 && (16..=31).contains(&octets[1]))
                || (octets[0] == 192 && octets[1] == 168)
                || (octets[0] == 100 && (64..=127).contains(&octets[1]))
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostSuitability {
    Recommended,
    Conditional,
    NotRecommended,
}

impl HostSuitability {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Recommended => "较适合当房主",
            Self::Conditional => "有条件适合（建议房主做备选）",
            Self::NotRecommended => "不建议当房主",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::Recommended => "Good host candidate",
            Self::Conditional => "Usable with caveats",
            Self::NotRecommended => "Better as guest",
        }
    }
}

// ---------------------------------------------------------------------------
// Network probe DTOs
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TcpSample {
    pub target: String,
    pub samples_total: usize,
    pub samples_ok: usize,
    pub min_ms: Option<f64>,
    pub mean_ms: Option<f64>,
    pub max_ms: Option<f64>,
    pub jitter_ms: Option<f64>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StunReport {
    pub server: String,
    pub label: String,
    pub ok: bool,
    pub rtt_ms: Option<f64>,
    pub mapped_address: Option<String>,
    pub xor_mapped: Option<bool>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VirtualAdapter {
    pub name: String,
    pub kind: String,
    pub ipv4: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NetworkHealth {
    pub tcp: Vec<TcpSample>,
    pub stun: Vec<StunReport>,
    pub nat_mapping: NatMapping,
    pub suitability: HostSuitability,
    pub suitability_reason: String,
    pub virtual_adapters: Vec<VirtualAdapter>,
}

/// Compute mean absolute consecutive difference (jitter) in milliseconds.
pub fn jitter_of(samples_ms: &[f64]) -> Option<f64> {
    if samples_ms.len() < 2 {
        return None;
    }
    let diffs: Vec<f64> = samples_ms
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .collect();
    Some(diffs.iter().sum::<f64>() / diffs.len() as f64)
}

fn sample_tcp_target(target: &str, samples: usize) -> TcpSample {
    let mut times = Vec::with_capacity(samples);
    let mut last_err = None;
    for _ in 0..samples {
        let start = Instant::now();
        match connect_first(target, Duration::from_millis(2500)) {
            Ok(stream) => {
                times.push(start.elapsed().as_secs_f64() * 1000.0);
                drop(stream);
            }
            Err(error) => last_err = Some(error),
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    let min_ms = times.iter().copied().reduce(f64::min);
    let max_ms = times.iter().copied().reduce(f64::max);
    let mean_ms = if times.is_empty() {
        None
    } else {
        Some(times.iter().sum::<f64>() / times.len() as f64)
    };
    TcpSample {
        target: target.to_string(),
        samples_total: samples,
        samples_ok: times.len(),
        min_ms,
        mean_ms,
        max_ms,
        jitter_ms: jitter_of(&times),
        error: if times.is_empty() { last_err.map(|e| e.to_string()) } else { None },
    }
}

fn connect_first(target: &str, timeout: Duration) -> io::Result<TcpStream> {
    let addresses: Vec<SocketAddr> = target.to_socket_addrs()?.collect();
    let mut last = Err(io::Error::new(
        io::ErrorKind::NotFound,
        "目标地址解析为空",
    ));
    for addr in addresses {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = Err(error),
        }
    }
    last
}

fn probe_stun_server(server: StunServer) -> StunReport {
    let label = server.label.to_string();
    let address = server.address_label();
    let addresses: Vec<SocketAddr> = match (server.host, server.port).to_socket_addrs() {
        Ok(iter) => iter.filter(|addr| addr.is_ipv4()).collect(),
        Err(error) => {
            return StunReport {
                server: address,
                label,
                ok: false,
                rtt_ms: None,
                mapped_address: None,
                xor_mapped: None,
                error: Some(format!("DNS 解析失败: {error}")),
            };
        }
    };
    let Some(remote) = addresses.first().copied() else {
        return StunReport {
            server: address,
            label,
            ok: false,
            rtt_ms: None,
            mapped_address: None,
            xor_mapped: None,
            error: Some("未解析到 IPv4 STUN 地址".to_string()),
        };
    };
    let socket = match UdpSocket::bind("0.0.0.0:0") {
        Ok(socket) => socket,
        Err(error) => {
            return StunReport {
                server: address,
                label,
                ok: false,
                rtt_ms: None,
                mapped_address: None,
                xor_mapped: None,
                error: Some(format!("绑定本地 UDP 失败: {error}")),
            };
        }
    };
    let _ = socket.set_read_timeout(Some(Duration::from_millis(1800)));
    let _ = socket.set_write_timeout(Some(Duration::from_millis(1500)));

    // Derive a stable pseudo-random transaction ID from process id + clock.
    let seed = (std::process::id() as u64)
        ^ (Instant::now().elapsed().as_nanos() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut txn = [0u8; 12];
    let seed_bytes = (seed ^ Instant::now().elapsed().subsec_nanos() as u64).to_le_bytes();
    let extra = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .to_le_bytes();
    for i in 0..12 {
        txn[i] = seed_bytes[i % 8] ^ extra[i % 16];
    }

    let packet = encode_binding_request(&txn);
    let start = Instant::now();
    if let Err(error) = socket.send_to(&packet, remote) {
        return StunReport {
            server: address,
            label,
            ok: false,
            rtt_ms: None,
            mapped_address: None,
            xor_mapped: None,
            error: Some(format!("UDP 发送失败: {error}")),
        };
    }
    let mut buffer = [0u8; 1500];
    match socket.recv_from(&mut buffer) {
        Ok((size, _)) => {
            let rtt_ms = start.elapsed().as_secs_f64() * 1000.0;
            match decode_binding_response(&buffer[..size], &txn) {
                Ok(binding) => StunReport {
                    server: address,
                    label,
                    ok: true,
                    rtt_ms: Some(rtt_ms),
                    mapped_address: Some(binding.mapped_address.to_string()),
                    xor_mapped: Some(binding.xor_mapped),
                    error: None,
                },
                Err(error) => StunReport {
                    server: address,
                    label,
                    ok: false,
                    rtt_ms: Some(rtt_ms),
                    mapped_address: None,
                    xor_mapped: None,
                    error: Some(error),
                },
            }
        }
        Err(error) => StunReport {
            server: address,
            label,
            ok: false,
            rtt_ms: None,
            mapped_address: None,
            xor_mapped: None,
            error: Some(format!("STUN 响应超时或读取失败: {error}")),
        },
    }
}

/// Parse `ipconfig /all` text (or compatible text) for virtual LAN adapters.
pub fn parse_virtual_adapters(text: &str) -> Vec<VirtualAdapter> {
    const MARKERS: &[(&str, &str)] = &[
        ("wireguard", "WireGuard"),
        ("tailscale", "Tailscale"),
        ("zerotier", "ZeroTier"),
        ("wintun", "Wintun"),
        ("tap-windows", "TAP-Windows"),
        ("hamachi", "Hamachi"),
        ("radmin", "Radmin VPN"),
        ("tunngle", "Tunngle"),
        ("nordlynx", "NordLynx"),
        ("openvpn", "OpenVPN TAP"),
    ];
    let mut result: Vec<VirtualAdapter> = Vec::new();
    let mut current_name: Option<String> = None;
    let mut current_kind: Option<&str> = None;
    let mut current_ipv4: Vec<String> = Vec::new();

    let flush = |result: &mut Vec<VirtualAdapter>,
                 name: &mut Option<String>,
                 kind: &mut Option<&'static str>,
                 ipv4: &mut Vec<String>| {
        if let (Some(name), Some(kind)) = (name.take(), kind.take()) {
            let duplicate = result
                .iter()
                .any(|entry| entry.name == name && entry.ipv4 == *ipv4);
            if !duplicate {
                result.push(VirtualAdapter {
                    name,
                    kind: kind.to_string(),
                    ipv4: std::mem::take(ipv4),
                });
            }
        }
    };

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if raw_line.starts_with(|ch: char| !ch.is_whitespace()) && line.contains(':') {
            flush(&mut result, &mut current_name, &mut current_kind, &mut current_ipv4);
            let adapter_label = line.trim_end_matches(':').trim();
            let lowered = adapter_label.to_ascii_lowercase();
            if let Some((_, kind)) = MARKERS.iter().find(|(key, _)| lowered.contains(key)) {
                current_name = Some(adapter_label.to_string());
                current_kind = Some(*kind);
            }
            continue;
        }
        if current_name.is_some() && line.to_ascii_lowercase().starts_with("ipv4") {
            if let Some((_, value)) = line.rsplit_once(':') {
                let first_token: String = value
                    .trim()
                    .chars()
                    .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
                    .collect();
                let first_token = first_token.trim_end_matches('.');
                if first_token.split('.').count() == 4
                    && first_token.split('.').all(|part| !part.is_empty() && part.parse::<u8>().is_ok())
                {
                    current_ipv4.push(first_token.to_string());
                }
            }
        }
    }
    flush(&mut result, &mut current_name, &mut current_kind, &mut current_ipv4);
    result
}

/// Query network adapters read-only. Uses `ipconfig /all` on Windows with a
/// hidden console window and parses virtual adapter names and IPv4 addresses.
pub fn detect_virtual_adapters() -> Vec<VirtualAdapter> {
    let mut command = if cfg!(windows) {
        Command::new("ipconfig.exe")
    } else {
        Command::new("ip")
    };
    if cfg!(windows) {
        command.arg("/all");
    } else {
        command.args(["-brief", "address"]);
    }
    crate::updates::hide_console(&mut command);
    let output = command.stdout(Stdio::piped()).stderr(Stdio::null()).output();
    match output {
        Ok(output) => parse_virtual_adapters(&String::from_utf8_lossy(&output.stdout)),
        Err(_) => Vec::new(),
    }
}

/// Run all three network probes (TCP multi-sample, STUN multi-node and virtual
/// adapter listing). Runs synchronously so callers invoke it on a background
/// executor.
pub fn probe_network_health() -> AppResult<NetworkHealth> {
    let tcp: Vec<TcpSample> = DEFAULT_TCP_PROBE_SITES
        .iter()
        .map(|site| sample_tcp_target(site, 5))
        .collect();
    let stun: Vec<StunReport> = DEFAULT_STUN_SERVERS
        .iter()
        .copied()
        .map(probe_stun_server)
        .collect();
    let mapped: Vec<SocketAddr> = stun
        .iter()
        .filter_map(|report| report.mapped_address.as_deref()?.parse::<SocketAddr>().ok())
        .collect();
    let nat_mapping = classify_nat_mapping(&mapped);

    let mean_rtts: Vec<f64> = tcp.iter().filter_map(|sample| sample.mean_ms).collect();
    let overall_latency = if mean_rtts.is_empty() {
        None
    } else {
        Some(mean_rtts.iter().sum::<f64>() / mean_rtts.len() as f64)
    };
    let worst_jitter = tcp
        .iter()
        .filter_map(|sample| sample.jitter_ms)
        .fold(0.0_f64, f64::max);

    let (suitability, suitability_reason) = match nat_mapping {
        NatMapping::EndpointIndependent => {
            if worst_jitter <= 20.0 && overall_latency.unwrap_or(999.0) < 250.0 {
                (
                    HostSuitability::Recommended,
                    "STUN 映射端口跨节点一致（NAT 映射友好），且延迟与抖动较低。仍建议以 Steam 好友邀请或 Nakama 房间为准。".to_string(),
                )
            } else {
                (
                    HostSuitability::Conditional,
                    "NAT 端口映射一致，但延迟/抖动偏高或部分 TCP 采样失败，房主稳定性一般。".to_string(),
                )
            }
        }
        NatMapping::PortDependent => (
            HostSuitability::Conditional,
            "外网映射端口随目标节点变化（对称/端口限制型 NAT）。联机后端能中继时可玩，但直连成功率低，建议优先用 NAT 更友好的玩家做房主。".to_string(),
        ),
        NatMapping::CgnatOrPrivate => (
            HostSuitability::NotRecommended,
            "检测到运营商 CGNAT（100.64/10）或私网映射地址，外部直连受限；建议由公网条件更好的玩家当房主并使用游戏内置 Steam / Nakama 后端。".to_string(),
        ),
        NatMapping::Insufficient => (
            HostSuitability::NotRecommended,
            "STUN 响应不足 2 个节点（UDP 可能被拦截或处于严格 NAT 后），无法确认公网映射；若使用 Steam / Nakama 中继仍可能进房，但不建议承担房主。".to_string(),
        ),
    };

    if nat_mapping != NatMapping::EndpointIndependent && tcp.iter().all(|s| s.samples_ok == 0) {
        return Err(AppError::new(
            ErrorKind::Network,
            "网络探测失败：所有 TCP 目标均不可达。请检查网络连接或代理后重试。",
        ));
    }

    let virtual_adapters = detect_virtual_adapters();
    Ok(NetworkHealth {
        tcp,
        stun,
        nat_mapping,
        suitability,
        suitability_reason,
        virtual_adapters,
    })
}
