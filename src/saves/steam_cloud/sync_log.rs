use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const LOG_LIMIT: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamSyncEvent {
    pub time: String,
    pub outcome: SteamSyncOutcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SteamSyncOutcome {
    Completed,
    NothingToDownload,
    Conflict,
    Unconfirmed,
}

pub(super) fn latest(root: &Path, app_id: u32, account_id: u32) -> Option<SteamSyncEvent> {
    let directory = root.join("logs");
    ["cloud_log.txt", "cloud_log.previous.txt"].into_iter().find_map(|name| {
        let log = read_tail(&directory.join(name))?;
        latest_event(&log, app_id, account_id)
    })
}

fn read_tail(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let start = length.saturating_sub(LOG_LIMIT);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(LOG_LIMIT).read_to_end(&mut bytes).ok()?;
    let log = String::from_utf8_lossy(&bytes);
    let log = if start > 0 { log.split_once('\n')?.1 } else { &log };
    Some(log.rsplit_once('\n')?.0.trim_end_matches('\r').to_owned())
}

fn latest_event(log: &str, app_id: u32, account_id: u32) -> Option<SteamSyncEvent> {
    let app = format!("[AppID {app_id}] ");
    let mut job_account = None;
    let mut job_event = None;
    let mut latest = None;
    for line in log.lines() {
        let Some((time, message)) = line.strip_prefix('[').and_then(|line| line.split_once("] ")) else {
            continue;
        };
        if message.starts_with("Client version:") {
            job_account = None;
            job_event = None;
        }
        let (tag, message) = message.strip_prefix("[U:1:")
            .and_then(|tag| tag.split_once("] "))
            .map_or((None, message), |(id, body)| (id.parse::<u32>().ok(), body));
        let Some(message) = message.strip_prefix(&app) else { continue };
        if message.starts_with("Starting sync (") {
            job_account = None;
            job_event = None;
        }
        let reported_account = message.strip_prefix("AutoCloud checking local state for user ")
            .and_then(|value| value.trim().parse::<u32>().ok());
        if let Some(account) = tag.or(reported_account).or_else(|| cache_write_account(message, app_id)) {
            if job_account.is_some_and(|previous| previous != account) {
                job_event = None;
            }
            job_account = Some(account);
        }
        if !valid_time(time) {
            continue;
        }
        if let Some(outcome) = event_outcome(message) {
            job_event = Some(SteamSyncEvent { time: time.to_owned(), outcome });
        }
        if job_account == Some(account_id) {
            if let Some(event) = job_event.take() {
                let has_conflict = latest.as_ref().is_some_and(|last: &SteamSyncEvent| {
                    last.outcome == SteamSyncOutcome::Conflict
                });
                if !has_conflict || matches!(event.outcome, SteamSyncOutcome::Conflict | SteamSyncOutcome::Completed) {
                    latest = Some(event);
                }
            }
        }
    }
    latest
}

fn event_outcome(message: &str) -> Option<SteamSyncOutcome> {
    if message.starts_with("Successfully synced to ChangeNumber ") {
        Some(SteamSyncOutcome::Completed)
    } else if message.starts_with("Currently already synced to global change number ") {
        Some(SteamSyncOutcome::NothingToDownload)
    } else if message.starts_with("Sync conflict for file ")
        || matches!(message, "Download failed due to conflicts in build list" | "Upload failed due to conflicts in build list")
    {
        Some(SteamSyncOutcome::Conflict)
    } else if message.starts_with("Need to sync from local change number ")
        && message.ends_with("but not attempting now")
    {
        Some(SteamSyncOutcome::Unconfirmed)
    } else {
        None
    }
}

fn cache_write_account(message: &str, app_id: u32) -> Option<u32> {
    let path = message
        .strip_prefix("YldWriteCacheDirectoryToFile - saved to '")
        .or_else(|| message.strip_prefix("YldWriteCacheDirectoryToFile - empty vector, deleting '"))?
        .strip_suffix('\'')?;
    let mut components = path.rsplit(['/', '\\']);
    if !components.next()?.eq_ignore_ascii_case("remotecache.vdf")
        || components.next()?.parse::<u32>().ok()? != app_id
    {
        return None;
    }
    let account = components.next()?.parse().ok()?;
    components.next()?.eq_ignore_ascii_case("userdata").then_some(account)
}

fn valid_time(time: &str) -> bool {
    time.len() == 19 && time.bytes().enumerate().all(|(index, byte)| match index {
        4 | 7 => byte == b'-',
        10 => byte == b' ',
        13 | 16 => byte == b':',
        _ => byte.is_ascii_digit(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_sync_log_requires_attribution_before_replacing_conflict() {
        let log = "[2026-12-25 08:32:54] [AppID 949230] Starting sync (down,)\n\
                   [2026-12-25 08:32:54] [AppID 949230] AutoCloud checking local state for user 410\n\
                   [2026-12-25 08:32:55] [AppID 949230] Download failed due to conflicts in build list\n\
                   [2026-12-25 08:33:00] [AppID 949230] Starting sync (up,resolve,)\n\
                   [2026-12-25 08:33:01] [AppID 949230] Successfully synced to ChangeNumber 71";
        assert_eq!(latest_event(log, 949230, 410).unwrap().outcome, SteamSyncOutcome::Conflict);
        let confirmed = format!("{log}\n[2026-12-25 08:33:02] [AppID 949230] AutoCloud checking local state for user 410\n[2026-12-25 08:33:03] [AppID 949230] Successfully synced to ChangeNumber 71");
        assert_eq!(latest_event(&confirmed, 949230, 410).unwrap().outcome, SteamSyncOutcome::Completed);
        assert_eq!(latest_event(&confirmed, 949230, 411), None);
        assert_eq!(latest_event(&confirmed, 1158310, 410), None);
    }

    #[test]
    fn steam_sync_log_distinguishes_evaluation_from_completion() {
        let log = "[2026-12-25 08:32:54] [AppID 949230] AutoCloud checking local state for user 410\n\
                   [2026-12-25 08:32:54] [AppID 949230] Currently already synced to global change number '70', should be nothing to download";
        assert_eq!(latest_event(log, 949230, 410).unwrap().outcome, SteamSyncOutcome::NothingToDownload);
        let deferred = format!("{log}\n[2026-12-25 08:33:00] [AppID 949230] Need to sync from local change number '70' to global change number '71' (full), but not attempting now");
        assert_eq!(latest_event(&deferred, 949230, 410).unwrap().outcome, SteamSyncOutcome::Unconfirmed);
        let build_list = format!("{deferred}\n[2026-12-25 08:33:00] [AppID 949230] Upload complete in build list");
        assert_eq!(latest_event(&build_list, 949230, 410).unwrap().outcome, SteamSyncOutcome::Unconfirmed);
    }

    #[test]
    fn steam_sync_log_read_tail_handles_windows_crlf() {
        let dir = std::env::temp_dir().join(format!(
            "pdxnext-sync-log-crlf-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(dir.join("logs"));
        let content = "[2026-12-25 08:32:54] [AppID 1158310] Starting sync (down,)\r\n\
                       [2026-12-25 08:32:54] [AppID 1158310] AutoCloud checking local state for user 410\r\n\
                       [2026-12-25 08:32:55] [AppID 1158310] Download failed due to conflicts in build list\r\n";
        std::fs::write(dir.join("logs/cloud_log.txt"), content).unwrap();
        let event = latest(&dir, 1158310, 410).unwrap();
        assert_eq!(event.outcome, SteamSyncOutcome::Conflict);
        assert_eq!(event.time, "2026-12-25 08:32:55");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn steam_sync_log_matches_empty_cache_delete_attribution() {
        let log = "[2026-12-25 17:16:34] [AppID 1158310] Starting sync (up,AC Exit,)\n\
                   [2026-12-25 17:16:34] [AppID 1158310] Need to sync from local change number '0' to global change number '0' (full), but not attempting now\n\
                   [2026-12-25 17:16:34] [AppID 1158310] YldWriteCacheDirectoryToFile - empty vector, deleting 'D:\\app\\Games\\Steam/userdata/410/1158310/remotecache.vdf'";
        let event = latest_event(log, 1158310, 410).unwrap();
        assert_eq!(event.outcome, SteamSyncOutcome::Unconfirmed);
        assert_eq!(event.time, "2026-12-25 17:16:34");
        assert_eq!(latest_event(log, 1158310, 411), None);
    }

    #[test]
    fn steam_sync_log_matches_a_later_account_cache_write() {
        let log = "[2026-12-25 08:32:54] [AppID 949230] Starting sync (up,)\n\
                   [2026-12-25 08:32:55] [AppID 949230] Upload failed due to conflicts in build list\n\
                   [2026-12-25 08:32:56] [AppID 949230] YldWriteCacheDirectoryToFile - saved to 'C:\\Steam/userdata/410/949230/remotecache.vdf'\n\
                   [2026-12-25 08:33:01] [AppID 949230] Starting sync (eval,)\n\
                   [2026-12-25 08:33:01] [AppID 949230] AutoCloud checking local state for user 410\n\
                   [2026-12-25 08:33:02] [AppID 949230] Currently already synced to global change number '70', should be nothing to download";
        let event = latest_event(log, 949230, 410).unwrap();
        assert_eq!(event.outcome, SteamSyncOutcome::Conflict);
        assert_eq!(event.time, "2026-12-25 08:32:55");
        assert_eq!(latest_event(log, 949230, 411), None);
    }
}
