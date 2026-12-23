//! Supervise an externally supplied, anonymous SDK diagnostic host.

use super::catalog_game_id;
use crate::contracts::{AppError, AppResult, ErrorKind};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(58);
const MAX_REPLY: u64 = 4096;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub game: String,
    pub sdk: Option<String>,
    pub signed_in: bool,
    pub catalog: bool,
    pub catalog_error: Option<String>,
    pub catalog_cause: Option<String>,
    pub total: Option<u64>,
    pub items: Option<u32>,
    pub shutdown: bool,
}

pub fn probe(host: &Path, game: &str, data_root: &Path) -> AppResult<Report> {
    let game =
        catalog_game_id(game).ok_or_else(|| AppError::unsupported("Unknown Paradox Mods game"))?;
    if !host.is_absolute() || !host.is_file() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            "Paradox SDK host executable unavailable",
        ));
    }
    let run = probe_directory(data_root)?;
    let state = run.join("state");
    let reply_path = run.join("reply.json");
    let mut reply = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&reply_path)
        .map_err(|error| AppError::path(&reply_path, error))?;
    let mut command = Command::new(host);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let output = reply
        .try_clone()
        .map_err(|error| AppError::path(&reply_path, error))?;
    let mut child = command
        .arg(game)
        .arg(state)
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| AppError::io("Could not start Paradox SDK host", error))?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < TIMEOUT => std::thread::sleep(Duration::from_millis(30)),
            outcome => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match outcome {
                    Err(error) => AppError::io("Could not wait for Paradox SDK host", error),
                    _ => AppError::new(ErrorKind::Io, "Paradox SDK host timed out"),
                });
            }
        }
    };
    reply
        .seek(SeekFrom::Start(0))
        .map_err(|error| AppError::path(&reply_path, error))?;
    let mut bytes = Vec::new();
    reply
        .take(MAX_REPLY + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| AppError::path(&reply_path, error))?;
    if bytes.len() as u64 > MAX_REPLY {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "Paradox SDK host reply too large",
        ));
    }
    let report: Report = serde_json::from_slice(&bytes).map_err(|_| {
        AppError::new(
            ErrorKind::Io,
            format!("Paradox SDK host exited without a probe report ({status})"),
        )
    })?;
    if report.game != game
        || report.signed_in
        || status.success() != (report.catalog && report.shutdown)
    {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "Unexpected Paradox SDK host report",
        ));
    }
    Ok(report)
}

pub(super) fn probe_directory(root: &Path) -> AppResult<PathBuf> {
    if !root.is_absolute() {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "Use an absolute, isolated probe data root",
        ));
    }
    let parent = root.join("paradox-sdk-probes");
    fs::create_dir_all(&parent).map_err(|error| AppError::path(&parent, error))?;
    loop {
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!(
            "{}-{}-{sequence}",
            crate::store::now_ms(),
            std::process::id()
        ));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(AppError::path(&path, error)),
        }
    }
}
