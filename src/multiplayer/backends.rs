//! Read-only capability descriptions of Paradox multiplayer backends.
//!
//! These are factual notes about official launch parameters and platform
//! support; the launcher never modifies authentication or network routing.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MultiplayerBackend {
    Steam,
    Nakama,
    None,
}

impl MultiplayerBackend {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Steam => "Steam",
            Self::Nakama => "Paradox Nakama",
            Self::None => "无公开联机后端",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::Steam => "Steam",
            Self::Nakama => "Paradox Nakama",
            Self::None => "No public multiplayer backend",
        }
    }
}

/// Static, read-only capability record for one game id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BackendCapability {
    pub game_id: &'static str,
    pub display_name: &'static str,
    pub backends: &'static [MultiplayerBackend],
    /// Official launch switches or defaults relevant to multiplayer sessions.
    pub launch_hints: &'static [&'static str],
    /// Factual note about what is supported and what is not exposed.
    pub note_zh: &'static str,
    pub note_en: &'static str,
}

/// Per-game official backend notes. Only facts verified from the shipped game
/// configuration and public launcher parameters appear here; no `-direct_ip`
/// or `-lan` switch is invented for games that do not publish one.
const CAPABILITIES: &[BackendCapability] = &[
    BackendCapability {
        game_id: "eu5",
        display_name: "Europa Universalis V",
        backends: &[MultiplayerBackend::Steam, MultiplayerBackend::Nakama],
        launch_hints: &["-steam", "-nakama"],
        note_zh: "官方同时提供 Steam 与 Nakama 联机；可通过 -steam / -nakama 选择后端。",
        note_en: "Official Steam and Nakama multiplayer; select with -steam / -nakama.",
    },
    BackendCapability {
        game_id: "stellaris",
        display_name: "Stellaris",
        backends: &[MultiplayerBackend::Steam, MultiplayerBackend::Nakama],
        launch_hints: &["-nakama"],
        note_zh: "默认走 Steam，可使用官方 -nakama 参数切换到 Paradox Nakama。",
        note_en: "Uses Steam by default; the official -nakama switch selects Paradox Nakama.",
    },
    BackendCapability {
        game_id: "hoi4",
        display_name: "Hearts of Iron IV",
        backends: &[MultiplayerBackend::Steam],
        launch_hints: &[],
        note_zh: "仅支持 Steam 联机，未公开 Nakama 或直连参数。",
        note_en: "Steam multiplayer only; no public Nakama or direct-IP switch.",
    },
    BackendCapability {
        game_id: "ck3",
        display_name: "Crusader Kings III",
        backends: &[MultiplayerBackend::Nakama],
        launch_hints: &[],
        note_zh: "内置 Nakama 联机；无公开的 -direct_ip / -lan 启动参数。",
        note_en: "Built-in Nakama multiplayer; no public -direct_ip / -lan parameter.",
    },
    BackendCapability {
        game_id: "victoria3",
        display_name: "Victoria 3",
        backends: &[MultiplayerBackend::Nakama],
        launch_hints: &[],
        note_zh: "内置 Nakama 联机；无公开的 -direct_ip / -lan 启动参数。",
        note_en: "Built-in Nakama multiplayer; no public -direct_ip / -lan parameter.",
    },
];

/// Backend capability for a canonical game id, or `None` when the game has no
/// documented multiplayer backend entry.
pub fn backend_capability(game_id: &str) -> Option<&'static BackendCapability> {
    let id = game_id.trim().to_ascii_lowercase();
    CAPABILITIES.iter().find(|entry| entry.game_id == id)
}

pub fn all_backend_capabilities() -> &'static [BackendCapability] {
    CAPABILITIES
}

/// Whether an extra-argument string contains `-debug_mode` as a whole token.
/// Uses whitespace splitting so `-debug_mode_other` is never a false positive.
pub fn contains_debug_mode(extra_args: &str) -> bool {
    extra_args
        .split(|ch: char| ch.is_whitespace() || ch == '"')
        .any(|token| token.eq_ignore_ascii_case("-debug_mode"))
}

/// Guidance for applying a changed backend/debug flag. Launch planning belongs
/// to the launch-args owner; this page only explains the cold restart.
pub fn cold_restart_instructions(is_zh: bool) -> &'static str {
    match is_zh {
        true => {
            "联机后端与调试参数在进程启动时读取。保存设置后完全退出游戏进程（含后台残留），再从首页重新启动；热重启不会改变已生效的后端。"
        }
        false => {
            "Multiplayer backend and debug flags are read at process startup. Exit the game completely (including background processes) and start again from Home; a warm restart will not switch the active backend."
        }
    }
}

/// Structured display model for the first page section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendSectionInfo {
    pub game_name: String,
    pub capability: Option<&'static BackendCapability>,
    pub debug_mode_detected: bool,
    pub cold_restart_note: &'static str,
}

pub fn backend_section_info(
    game_id: &str,
    game_name: &str,
    extra_args: &str,
    is_zh: bool,
) -> BackendSectionInfo {
    BackendSectionInfo {
        game_name: game_name.to_string(),
        capability: backend_capability(game_id),
        debug_mode_detected: contains_debug_mode(extra_args),
        cold_restart_note: cold_restart_instructions(is_zh),
    }
}
