//! Read-only runtime log watcher for Paradox multiplayer sessions.
//!
//! Tails the active game's `logs/` files (`multiplayer.log`,
//! `dedicated_server.log`, `error.log`) without touching or injecting into the
//! game process. Surfaces OOS / desync / disconnect / timeout / checksum events
//! so the lobby can alert players and guide a clean cold restart.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MpEventKind {
    Oos,
    Disconnect,
    Timeout,
    ChecksumMismatch,
}

impl MpEventKind {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Oos => "不同步 (OOS)",
            Self::Disconnect => "掉线/断开",
            Self::Timeout => "连接超时",
            Self::ChecksumMismatch => "校验码不一致",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::Oos => "Out of Sync (OOS)",
            Self::Disconnect => "Disconnect",
            Self::Timeout => "Timeout",
            Self::ChecksumMismatch => "Checksum mismatch",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpLogEvent {
    pub kind: MpEventKind,
    pub file_name: String,
    pub line: String,
}

const LOG_FILES: &[&str] = &[
    "multiplayer.log",
    "dedicated_server.log",
    "error.log",
];

/// Classify a single log line into a multiplayer incident if it matches known
/// Paradox engine markers.
pub fn classify_log_line(line: &str) -> Option<MpEventKind> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("out of sync")
        || lower.contains("desync")
        || lower.contains("[oos]")
        || lower.contains(" oos ")
        || lower.starts_with("oos ")
    {
        return Some(MpEventKind::Oos);
    }
    if lower.contains("checksum mismatch")
        || lower.contains("different checksum")
        || lower.contains("wrong checksum")
    {
        return Some(MpEventKind::ChecksumMismatch);
    }
    if lower.contains("disconnected")
        || lower.contains("connection lost")
        || lower.contains("left the game")
        || lower.contains("kicked from")
    {
        return Some(MpEventKind::Disconnect);
    }
    if lower.contains("connection timed out")
        || lower.contains("lobby timeout")
        || lower.contains("network timeout")
    {
        return Some(MpEventKind::Timeout);
    }
    None
}

/// Stateful, read-only byte-offset tailer over a game's `logs/` directory.
#[derive(Debug, Default)]
pub struct LogWatcher {
    logs_dir: PathBuf,
    offsets: HashMap<PathBuf, u64>,
}

impl LogWatcher {
    /// Create a watcher positioned at the current end of each target log file
    /// so historical errors from previous sessions do not trigger false alerts.
    pub fn at_end(user_data_dir: &Path) -> Self {
        let logs_dir = user_data_dir.join("logs");
        let mut offsets = HashMap::new();
        for name in LOG_FILES {
            let path = logs_dir.join(name);
            let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            offsets.insert(path, len);
        }
        Self { logs_dir, offsets }
    }

    /// Poll newly appended lines and return up to `max_events` matches.
    pub fn poll(&mut self, max_events: usize) -> Vec<MpLogEvent> {
        let mut events = Vec::new();
        for name in LOG_FILES {
            let path = self.logs_dir.join(name);
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            let len = meta.len();
            let prev = self.offsets.entry(path.clone()).or_insert(0);
            if len < *prev {
                // Log file was rotated/truncated on a new game launch.
                *prev = 0;
            }
            if len == *prev {
                continue;
            }
            let Ok(mut file) = File::open(&path) else {
                continue;
            };
            if file.seek(SeekFrom::Start(*prev)).is_err() {
                continue;
            }
            let to_read = (len - *prev).min(256 * 1024) as usize;
            let mut buf = vec![0u8; to_read];
            let Ok(read) = file.read(&mut buf) else {
                continue;
            };
            *prev += read as u64;
            let chunk = String::from_utf8_lossy(&buf[..read]);
            for line in chunk.lines() {
                let trimmed = line.trim();
                if let Some(kind) = classify_log_line(trimmed) {
                    events.push(MpLogEvent {
                        kind,
                        file_name: (*name).to_string(),
                        line: trimmed.chars().take(180).collect(),
                    });
                    if events.len() >= max_events {
                        return events;
                    }
                }
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn classifies_known_mp_markers() {
        assert_eq!(classify_log_line("[12:00:01] Client is Out of Sync!"), Some(MpEventKind::Oos));
        assert_eq!(classify_log_line("Checksum mismatch for player 2"), Some(MpEventKind::ChecksumMismatch));
        assert_eq!(classify_log_line("Player 3 disconnected from lobby"), Some(MpEventKind::Disconnect));
        assert_eq!(classify_log_line("Network timeout waiting for host"), Some(MpEventKind::Timeout));
        assert_eq!(classify_log_line("Processing Tick: 1851.5.19.6"), None);
    }

    #[test]
    fn watcher_ignores_history_and_catches_new_lines() {
        let dir = std::env::temp_dir().join(format!("pdxnext_logwatch_{}", std::process::id()));
        let logs = dir.join("logs");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&logs).unwrap();
        let mp_log = logs.join("multiplayer.log");
        std::fs::write(&mp_log, "Old session Out of Sync\n").unwrap();

        let mut watcher = LogWatcher::at_end(&dir);
        assert!(watcher.poll(10).is_empty(), "historical line should be skipped");

        let mut f = std::fs::OpenOptions::new().append(true).open(&mp_log).unwrap();
        writeln!(f, "New session desync detected").unwrap();
        f.flush().unwrap();

        let events = watcher.poll(10);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, MpEventKind::Oos);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
