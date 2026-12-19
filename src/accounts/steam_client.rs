//! Read-only probes of the local Steam installation.
//!
//! Everything here reads what Steam already wrote to disk or to the registry.
//! Nothing is written back, and no credential is exposed: Steam's login name
//! (`AccountName`) is parsed but never handed out, only the public persona.

use super::SteamStatus;
use std::path::Path;

/// Steam ids are the 32 bit account id plus this base.
const STEAM_ID_BASE: u64 = 76_561_197_960_265_728;

/// One account entry of `config/loginusers.vdf`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct LoginUser {
    /// 64 bit Steam id when the file keys the account with one.
    pub steam_id: Option<u64>,
    /// 32 bit account id when the file carries an explicit `AccountID` field.
    pub account_id: Option<u32>,
    /// Public persona name of the account.
    pub persona: Option<String>,
    /// Steam marked this entry as the most recently used one.
    pub most_recent: bool,
}

/// What could be read about the running Steam client.
#[derive(Clone, Debug, Default)]
pub(super) struct Client {
    /// The `ActiveProcess` registry key could be read.
    pub registry_ok: bool,
    /// A Steam client process was confirmed running right now.
    pub running: bool,
    /// The process behind the registry pid exists but could not be inspected.
    pub process_unreadable: bool,
    /// The signed in account id. `0` means the client runs without an account.
    pub account: Option<u32>,
    /// Local start time of the client process, `YYYY-MM-DD HH:MM:SS`.
    pub started_at: Option<String>,
}

/// Reads the accounts Steam knows about from `config/loginusers.vdf`.
pub(super) fn login_users(root: &Path) -> Vec<LoginUser> {
    let path = root.join("config").join("loginusers.vdf");
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_login_users(&text)
}

/// Persona of the account Steam currently has signed in.
pub(super) fn persona_for(users: &[LoginUser], account: u32) -> Option<String> {
    if account == 0 {
        return None;
    }
    let steam_id = STEAM_ID_BASE + u64::from(account);
    users
        .iter()
        .find(|user| user.account_id == Some(account) || user.steam_id == Some(steam_id))
        .and_then(|user| user.persona.clone())
        .filter(|persona| !persona.is_empty())
}

/// Persona of the entry Steam marked as the most recently used one.
///
/// Older Steam installs wrote `MostRecent` into `loginusers.vdf`; current ones
/// do not, so this is only a fallback for the account hint.
pub(super) fn most_recent_persona(users: &[LoginUser]) -> Option<String> {
    users
        .iter()
        .find(|user| user.most_recent)
        .and_then(|user| user.persona.clone())
        .filter(|persona| !persona.is_empty())
}

/// Parses `loginusers.vdf` into account entries.
fn parse_login_users(text: &str) -> Vec<LoginUser> {
    let mut users: Vec<LoginUser> = Vec::new();
    let mut open_keys: Vec<String> = Vec::new();
    let mut pending_key: Option<String> = None;
    let mut current: Option<LoginUser> = None;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let mut rest = line;
        if let Some((key, tail)) = take_quoted(rest) {
            rest = tail.trim_start();
            if rest.starts_with('"') {
                let Some((value, tail)) = take_quoted(rest) else {
                    continue;
                };
                rest = tail.trim_start();
                if open_keys.len() == 2 {
                    if let Some(user) = current.as_mut() {
                        if key.eq_ignore_ascii_case("AccountID") {
                            user.account_id = value.parse().ok();
                        } else if key.eq_ignore_ascii_case("PersonaName") {
                            user.persona = Some(value);
                        } else if key.eq_ignore_ascii_case("MostRecent") {
                            user.most_recent = value == "1";
                        }
                    }
                }
                pending_key = None;
            } else {
                pending_key = Some(key);
            }
        }
        if rest.starts_with('{') {
            let key = pending_key.take().unwrap_or_default();
            open_keys.push(key.clone());
            if open_keys.len() == 2 {
                current = Some(LoginUser {
                    steam_id: key.parse().ok(),
                    ..LoginUser::default()
                });
            }
        } else if rest.starts_with('}') {
            open_keys.pop();
            if open_keys.len() == 1 {
                if let Some(user) = current.take() {
                    users.push(user);
                }
            }
        }
    }
    users
}

/// Reads one quoted token and returns it with the remaining text.
fn take_quoted(text: &str) -> Option<(String, &str)> {
    let text = text.strip_prefix('"')?;
    let mut value = String::new();
    let mut chars = text.char_indices();
    while let Some((index, ch)) = chars.next() {
        match ch {
            '\\' => {
                if let Some((_, escaped)) = chars.next() {
                    value.push(escaped);
                }
            }
            '"' => return Some((value, &text[index + 1..])),
            _ => value.push(ch),
        }
    }
    None
}

/// Reads the state of the Steam client process.
#[cfg(windows)]
pub(super) fn client() -> Client {
    let Some((pid, account)) = active_process() else {
        return Client::default();
    };
    let mut client = Client {
        registry_ok: true,
        account: Some(account),
        ..Client::default()
    };
    let state = process_state(pid);
    client.running = state.running;
    client.process_unreadable = state.unreadable;
    client.started_at = state.started_at;
    client
}

#[cfg(not(windows))]
pub(super) fn client() -> Client {
    Client::default()
}

/// Reads `pid` and `ActiveUser` from Steam's `ActiveProcess` registry key.
#[cfg(windows)]
fn active_process() -> Option<(u32, u32)> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    // CREATE_NO_WINDOW keeps the probe invisible when the launcher is running.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = Command::new("reg")
        .args(["query", r"HKCU\Software\Valve\Steam\ActiveProcess"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let pid = registry_dword(&text, "pid")?;
    // Steam clears `ActiveUser` only when the client signs out; a missing value
    // means "no account signed in".
    let account = registry_dword(&text, "ActiveUser").unwrap_or(0);
    Some((pid, account))
}

/// Reads one `REG_DWORD` value from `reg query` output.
#[cfg(any(windows, test))]
fn registry_dword(text: &str, key: &str) -> Option<u32> {
    text.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        if !fields.next()?.eq_ignore_ascii_case(key) || fields.next()? != "REG_DWORD" {
            return None;
        }
        u32::from_str_radix(fields.next()?.strip_prefix("0x")?, 16).ok()
    })
}

/// What could be read about the process behind Steam's registry pid.
#[cfg(windows)]
struct ProcessState {
    running: bool,
    unreadable: bool,
    started_at: Option<String>,
}

/// Whether the pid still belongs to a running Steam client, and when it was
/// started. The start time is missing when it cannot be read, which is not
/// the same as "the client is not running".
#[cfg(windows)]
fn process_state(pid: u32) -> ProcessState {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, FILETIME, HANDLE, SYSTEMTIME};

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> HANDLE;
        fn GetExitCodeProcess(handle: HANDLE, code: *mut u32) -> i32;
        fn GetProcessTimes(
            handle: HANDLE,
            creation: *mut FILETIME,
            exit: *mut FILETIME,
            kernel: *mut FILETIME,
            user: *mut FILETIME,
        ) -> i32;
        fn FileTimeToLocalFileTime(file_time: *const FILETIME, local: *mut FILETIME) -> i32;
        fn FileTimeToSystemTime(file_time: *const FILETIME, system_time: *mut SYSTEMTIME) -> i32;
        fn QueryFullProcessImageNameW(
            handle: HANDLE,
            flags: u32,
            name: *mut u16,
            size: *mut u32,
        ) -> i32;
    }

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: u32 = 5;

    /// Full path of the process image, empty when it cannot be read.
    fn process_image(handle: HANDLE) -> String {
        let mut buffer = [0u16; 32_768];
        let mut size = buffer.len() as u32;
        let read = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size) };
        if read == 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buffer[..size as usize])
    }

    /// Whether the process is still running.
    fn process_alive(handle: HANDLE) -> bool {
        let mut code = 0u32;
        let read = unsafe { GetExitCodeProcess(handle, &mut code) };
        read != 0 && code == STILL_ACTIVE
    }

    /// Creation time of the process.
    fn process_creation(handle: HANDLE) -> Option<FILETIME> {
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let read = unsafe {
            GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)
        };
        (read != 0).then_some(creation)
    }

    /// Local time of a file time, as `YYYY-MM-DD HH:MM:SS`.
    fn local_time(creation: &FILETIME) -> Option<String> {
        let mut local_file = FILETIME::default();
        if unsafe { FileTimeToLocalFileTime(creation, &mut local_file) } == 0 {
            return None;
        }
        let mut local = SYSTEMTIME::default();
        if unsafe { FileTimeToSystemTime(&local_file, &mut local) } == 0 {
            return None;
        }
        Some(format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute, local.wSecond
        ))
    }

    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        // Access denied means the process exists but belongs to another user
        // or an elevated Steam client. That is unknown, not stopped.
        let denied = unsafe { GetLastError() } == ERROR_ACCESS_DENIED;
        return ProcessState {
            running: false,
            unreadable: denied,
            started_at: None,
        };
    }
    let image = process_image(handle);
    let alive = process_alive(handle);
    let creation = process_creation(handle);
    unsafe { CloseHandle(handle) };

    if !alive {
        return ProcessState {
            running: false,
            unreadable: false,
            started_at: None,
        };
    }
    if image.is_empty() {
        // The pid is alive but its image cannot be read: do not claim the
        // client is stopped.
        return ProcessState {
            running: false,
            unreadable: true,
            started_at: None,
        };
    }
    let steam_image = std::path::Path::new(&image)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("steam.exe"));
    if !steam_image {
        // A stale registry pid that now belongs to another program.
        return ProcessState {
            running: false,
            unreadable: false,
            started_at: None,
        };
    }
    ProcessState {
        running: true,
        unreadable: false,
        started_at: creation.and_then(|creation| local_time(&creation)),
    }
}

/// Reads the connection state of the running client from `logs/connection_log.txt`.
///
/// The log accumulates over every session, so only the rows written after the
/// client started are taken into account. The newest state row of that session
/// decides: a session that has not reached a state row yet is unknown, not
/// "online".
pub(super) fn connection_status(
    root: &Path,
    started_at: &str,
    account: u32,
) -> Option<SteamStatus> {
    use std::io::{Read, Seek};

    let path = root.join("logs").join("connection_log.txt");
    let mut file = std::fs::File::open(&path).ok()?;
    let length = file.metadata().ok()?.len();
    const CHUNK: u64 = 256 * 1024;
    let mut end = length;
    // Tail of the row that starts before the current chunk: it is only
    // complete once the chunk before it is read.
    let mut carry = String::new();
    while end > 0 {
        let start = end.saturating_sub(CHUNK);
        file.seek(std::io::SeekFrom::Start(start)).ok()?;
        let mut bytes = Vec::new();
        file.by_ref()
            .take(end - start)
            .read_to_end(&mut bytes)
            .ok()?;
        let mut text = String::from_utf8_lossy(&bytes).into_owned();
        text.push_str(&carry);
        carry.clear();
        // The first row of the chunk may be cut by the boundary. Keep it and
        // complete it with the chunk before instead of parsing half a row.
        let body = if start > 0 {
            match text.find('\n') {
                Some(index) => {
                    carry = text[..index].to_string();
                    text[index..].to_string()
                }
                None => {
                    carry = text;
                    String::new()
                }
            }
        } else {
            text
        };
        for line in body.lines().rev() {
            let line = line.trim_end_matches('\r');
            let Some((timestamp, rest)) = split_timestamp(line) else {
                continue;
            };
            if timestamp < started_at {
                // Older rows belong to an earlier session.
                return None;
            }
            if let Some((id, word, flags)) = split_state(rest) {
                if id != account {
                    // The newest state row belongs to another account.
                    return None;
                }
                return map_state(word, flags);
            }
        }
        end = start;
    }
    None
}

/// Splits `[2026-12-18 04:09:33] [Logged On, 4, 19] [U:1:1] message` into the
/// timestamp and the rest of the row.
fn split_timestamp(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('[')?;
    let (timestamp, rest) = rest.split_once("] ")?;
    if timestamp.len() != 19 {
        return None;
    }
    Some((timestamp, rest))
}

/// Splits the state part of a row into the account id, the state word and the
/// state flags.
fn split_state(rest: &str) -> Option<(u32, &str, &str)> {
    let rest = rest.strip_prefix('[')?;
    let (state, rest) = rest.split_once("] ")?;
    let (word, flags) = match state.split_once(',') {
        Some((word, flags)) => (word.trim(), flags.trim()),
        None => (state.trim(), ""),
    };
    let account = rest.strip_prefix('[')?.strip_prefix("U:1:")?;
    let (id, _) = account.split_once(']')?;
    Some((id.parse().ok()?, word, flags))
}

/// Maps a Steam client state word onto the connection state of the account.
fn map_state(word: &str, flags: &str) -> Option<SteamStatus> {
    match word {
        "Logged On" => Some(SteamStatus::Online),
        "Logged Off" => Some(if flags == "0, 0" {
            // The client is up but the session was never established.
            SteamStatus::Connecting
        } else {
            SteamStatus::Offline
        }),
        "Disconnected" => Some(SteamStatus::Offline),
        "Connecting" | "Connected" | "Logging On" | "Logging Off" => {
            Some(SteamStatus::Connecting)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL_LOGIN_USERS: &str = r#""users"
{
	"76561198370719182"
	{
		"AccountName"		"private_login"
		"PersonaName"		"lyxc"
		"RememberPassword"		"1"
		"WantsOfflineMode"		"0"
		"AutoLogin"		"1"
		"timestamp"		"1797531091"
	}
	"76561199429903610"
	{
		"AccountName"		"other_login"
		"PersonaName"		"q_(ioi)_p"
		"AutoLogin"		"0"
	}
}
"#;

    #[test]
    fn resolves_the_active_account_by_steam_id() {
        let users = parse_login_users(REAL_LOGIN_USERS);
        assert_eq!(users.len(), 2);
        assert_eq!(
            persona_for(&users, 410_453_454).as_deref(),
            Some("lyxc"),
            "the account id of the signed in Steam user must resolve to its persona"
        );
        assert_eq!(persona_for(&users, 0), None);
        assert_eq!(persona_for(&users, 7), None);
    }

    #[test]
    fn never_exposes_the_login_name() {
        let users = parse_login_users(REAL_LOGIN_USERS);
        let persona = persona_for(&users, 410_453_454).unwrap();
        assert!(!persona.contains("private_login"));
        assert!(!persona.contains("lyxc6"));
    }

    #[test]
    fn falls_back_to_the_most_recent_entry_for_the_account_hint() {
        let users = parse_login_users(
            "\"users\"\n{\n\"111\"\n{\n\"PersonaName\" \"Older\"\n\"MostRecent\" \"0\"\n}\n\"222\"\n{\n\"PersonaName\" \"Configured Root User\"\n\"MostRecent\" \"1\"\n}\n}\n",
        );
        assert_eq!(most_recent_persona(&users).as_deref(), Some("Configured Root User"));
        assert_eq!(persona_for(&users, 111), None);
    }

    #[test]
    fn reads_account_id_and_escaped_persona() {
        let users = parse_login_users(
            "\"users\"\n{\n\"76561197960265729\"\n{\n\"AccountID\" \"1\"\n\"PersonaName\" \"Orbit \\\"quoted\\\"\"\n}\n}\n",
        );
        assert_eq!(users[0].account_id, Some(1));
        assert_eq!(users[0].persona.as_deref(), Some("Orbit \"quoted\""));
        assert_eq!(persona_for(&users, 1).as_deref(), Some("Orbit \"quoted\""));
    }

    #[test]
    fn maps_client_states_to_connection_states() {
        assert_eq!(map_state("Logged On", "4, 19"), Some(SteamStatus::Online));
        assert_eq!(map_state("Logged Off", "4, 0"), Some(SteamStatus::Offline));
        assert_eq!(map_state("Logged Off", "0, 0"), Some(SteamStatus::Connecting));
        assert_eq!(map_state("Connecting", "4, 0"), Some(SteamStatus::Connecting));
        assert_eq!(map_state("Logging On", "4, 7"), Some(SteamStatus::Connecting));
        assert_eq!(map_state("Unusual", "4, 7"), None);
    }

    #[test]
    fn reads_the_state_row_of_the_running_account() {
        let row = "[2026-12-18 04:09:33] [Logged On, 4, 19] [U:1:410453454] done";
        let (timestamp, rest) = split_timestamp(row).unwrap();
        assert_eq!(timestamp, "2026-12-18 04:09:33");
        assert_eq!(split_state(rest), Some((410_453_454, "Logged On", "4, 19")));

        let other = "[2026-12-18 04:09:33] [Logged On, 4, 19] [U:1:4104534540] done";
        let (_, rest) = split_timestamp(other).unwrap();
        assert_eq!(
            split_state(rest).map(|(id, _, _)| id),
            Some(4_104_534_540),
            "the account id must be read exactly, not by prefix"
        );
    }

    #[test]
    fn reads_the_registry_dword_values() {
        let registry = "pid REG_DWORD 0xaa50\nActiveUser REG_DWORD 0x187705ce";
        assert_eq!(registry_dword(registry, "pid"), Some(43_600));
        assert_eq!(registry_dword(registry, "ActiveUser"), Some(410_453_454));
        assert_eq!(registry_dword("ActiveUser REG_SZ 0x1", "ActiveUser"), None);
    }

    /// A fresh Steam root with an empty connection log.
    fn temp_root(name: &str) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("pdxnext-steam-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("logs")).unwrap();
        path
    }

    fn write_log(root: &Path, rows: &str) {
        std::fs::write(root.join("logs").join("connection_log.txt"), rows).unwrap();
    }

    #[test]
    fn reads_only_rows_of_the_running_session_and_account() {
        let root = temp_root("session");
        write_log(
            &root,
            "\
[2026-12-17 10:00:00] [Logged On, 4, 19] [U:1:111] earlier session
[2026-12-18 04:00:01] [Logged On, 4, 19] [U:1:222] another account
[2026-12-18 04:00:02] [Logged On, 4, 19] [U:1:111] running account
[2026-12-18 04:00:03] [Logged Off, 4, 0] [U:1:222] newest row for another account
",
        );

        assert_eq!(
            connection_status(&root, "2026-12-18 04:00:00", 222),
            Some(SteamStatus::Offline)
        );
        assert_eq!(
            connection_status(&root, "2026-12-18 04:00:00", 111),
            None,
            "a newest row belonging to another account is not this account's state"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn ignores_rows_from_an_earlier_session() {
        let root = temp_root("earlier");
        write_log(
            &root,
            "[2026-12-17 10:00:00] [Logged On, 4, 19] [U:1:111] earlier session\n",
        );

        assert_eq!(
            connection_status(&root, "2026-12-18 04:00:00", 111),
            None,
            "an old session must not decide the current connection state"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn finds_a_row_when_the_log_is_larger_than_one_chunk() {
        let root = temp_root("chunk");
        let mut text = String::from("[2026-12-18 04:00:02] [Logged Off, 4, 0] [U:1:111] target\n");
        let filler = "[2026-12-18 04:00:03] diagnostic row without a state value\n";
        while text.len() < 320 * 1024 {
            text.push_str(filler);
        }
        write_log(&root, &text);

        assert_eq!(
            connection_status(&root, "2026-12-18 04:00:00", 111),
            Some(SteamStatus::Offline),
            "the backward scan must cross a 256 KB chunk boundary"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn completes_a_state_row_split_across_a_chunk_boundary() {
        let root = temp_root("split");
        let row = "[2026-12-18 04:00:02] [Logged Off, 4, 0] [U:1:111] target\n";
        let filler = "[2026-12-18 04:00:03] diagnostic row without a state value\n";
        // Put the 256 KB boundary 30 bytes into the target row, so neither
        // chunk holds the whole row on its own.
        let suffix_len = 256usize * 1024 + 30 - row.len();
        let mut suffix = String::new();
        while suffix.len() < suffix_len {
            suffix.push_str(filler);
        }
        suffix.truncate(suffix_len);
        let mut text = String::from("[2026-12-18 04:00:01] [Connecting, 4, 0] [U:1:111] older\n");
        text.push_str(row);
        text.push_str(&suffix);
        write_log(&root, &text);

        assert_eq!(
            connection_status(&root, "2026-12-18 04:00:00", 111),
            Some(SteamStatus::Offline),
            "the row completed from the previous chunk must decide the state"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
