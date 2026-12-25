//! Read-only Multiplayer assistance for supported Paradox titles.
//!
//! Every operation here is strictly local and informational:
//! - environment consistency manifests (game version, DLC state, playset name and
//!   ordered mod list) for manual comparison between host and guests;
//! - pre-session network health probes (TCP/TLS latency and jitter, RFC 5389
//!   STUN/NAT mapping, read-only virtual LAN adapter detection);
//! - save snapshot checksums and header compression inspection for host
//!   migration, out-of-sync rollbacks and post-session sharing;
//! - factual descriptions of each game's official multiplayer backends.
//!
//! Nothing in this module replaces, hooks, patches or bypasses Steam / Paradox
//! authentication and nothing skips the game's own in-lobby save transfer.

pub mod backends;
pub mod lobby;
pub mod log_watch;
pub mod network;
pub mod preflight;
pub mod snapshot;
pub mod tunnel;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub use backends::{
    all_backend_capabilities, backend_capability, contains_debug_mode, cold_restart_instructions,
    backend_section_info, BackendCapability, BackendSectionInfo, MultiplayerBackend,
};
pub use lobby::{
    discover_lan_rooms, local_share_addr, pick_preferred_host_addr, DiscoveredRoom, LobbyHandle,
    LobbyPlayer, LobbyRole, LobbySnapshot, DEFAULT_TCP_PORT, DISCOVERY_UDP_PORT,
};
pub use log_watch::{classify_log_line, LogWatcher, MpEventKind, MpLogEvent};
pub use tunnel::{
    allow_lobby_firewall_ports, detect_tunnel_tools, easytier_launch_command, open_radmin_gui,
    open_wireguard_gui, save_wireguard_template, spawn_easytier, tailscale_down, tailscale_status,
    tailscale_up, validate_wireguard_conf, validate_zerotier_network_id, wireguard_client_template,
    zerotier_join, zerotier_leave, zerotier_list_networks, TunnelToolId, TunnelToolStatus,
    WireGuardConfigCheck,
};
pub use network::{
    classify_nat_mapping, decode_binding_response, detect_virtual_adapters,
    encode_binding_request, encode_binding_response, jitter_of,
    parse_virtual_adapters, probe_network_health, HostSuitability, NatMapping, NetworkHealth,
    StunReport, StunServer, TcpSample, VirtualAdapter, DEFAULT_STUN_SERVERS,
    DEFAULT_TCP_PROBE_SITES,
};
pub use preflight::{
    build_manifest, build_manifest_from_disk, diff_manifests, manifest_to_json, parse_manifest,
    DiffCategory, DiffItem, DiffStatus, ManifestDiff, ManifestDiffSummary, ManifestDlc,
    MANIFEST_FORMAT,
    ManifestMod, PreflightManifest,
};
pub use snapshot::{
    build_snapshot_manifest, classify_save_bytes, header_entropy, inspect_save_header,
    inspect_single_save, sha256_file, snapshot_manifest_to_json, SaveCompression, SaveHeaderInfo,
    SnapshotItem, SnapshotManifest, SNAPSHOT_PURPOSE_EN, SNAPSHOT_PURPOSE_ZH,
};

/// Snapshot purpose shown verbatim in the UI so no one mistakes the checksum
/// helper for a way to skip in-game lobby save transfer.
pub const SNAPSHOT_SCOPE_ZH: &str =
    "仅用于换房主续档、OOS 回档与局后共享；不跳过游戏内进房传档。";
pub const SNAPSHOT_SCOPE_EN: &str =
    "For host migration, OOS rollback and post-session sharing only; does not skip in-game lobby save transfer.";

/// One key/value line used by read-only information cards in the page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InfoLine {
    pub label: String,
    pub value: String,
    pub note: Option<String>,
}

/// Status conveyed by badges and semantic colors in the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusKind {
    Ok,
    Warning,
    Error,
    Neutral,
}

impl StatusKind {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Ok => "一致",
            Self::Warning => "注意",
            Self::Error => "差异",
            Self::Neutral => "未知",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::Ok => "Match",
            Self::Warning => "Warning",
            Self::Error => "Mismatch",
            Self::Neutral => "Unknown",
        }
    }
}

/// Where an exported manifest or snapshot JSON came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManifestSource {
    Local,
    Peer,
}

/// A saved JSON document held by the page for comparison.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentDraft {
    pub source: ManifestSource,
    pub text: String,
    pub path: Option<PathBuf>,
}
