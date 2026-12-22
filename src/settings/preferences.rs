use crate::contracts::{AppError, AppResult, ErrorKind};
use crate::settings::AppSettings;
use std::fs;
use std::io;
use std::net::Ipv6Addr;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub fn validate_proxy(value: &str) -> bool {
    let value = value.trim();
    let (scheme, authority) = value.split_once("://").unwrap_or(("http", value));
    if !matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "socks4" | "socks4a" | "socks5" | "socks5h"
    ) || authority.chars().any(|ch| ch.is_whitespace() || ch.is_control())
        || authority.contains(['/', '?', '#', '\\'])
    {
        return false;
    }
    let authority = match authority.rsplit_once('@') {
        Some((credentials, authority)) if !credentials.is_empty() && !credentials.contains('@') => authority,
        Some(_) => return false,
        None => authority,
    };
    let Some((host, port)) = authority.rsplit_once(':') else {
        return false;
    };
    if !port.parse::<u16>().is_ok_and(|port| port > 0) {
        return false;
    }
    if let Some(ip) = host.strip_prefix('[').and_then(|host| host.strip_suffix(']')) {
        return ip.parse::<Ipv6Addr>().is_ok();
    }
    !host.is_empty()
        && host.bytes().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'.' | b'-' | b'_'))
}

/// Accept only existing image files that the shell can decode.
pub fn validate_background_image(path: &Path) -> bool {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase);
    matches!(extension.as_deref(), Some("png" | "jpg" | "jpeg" | "webp"))
        && path.is_file()
}

/// Pick the executable a game should start with.
///
/// A per game override wins, then the first usable entry of the legacy
/// alternative list, then the detected executable. A configured override that
/// no longer exists is an error rather than a silent fallback, so the user
/// sees what happened.
pub fn resolve_executable(
    settings: &AppSettings,
    game_id: &str,
    detected: &Path,
) -> AppResult<PathBuf> {
    if let Some(path) = settings.game_executables.get(game_id) {
        if path.is_file() {
            return Ok(path.clone());
        }
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!(
                "设置的可执行文件不存在 / The configured executable is missing: {}",
                path.display()
            ),
        ));
    }
    for candidate in &settings.preferred_exe_paths {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return Ok(path);
        }
    }
    Ok(detected.to_path_buf())
}

/// How the chosen background image fills the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundFit {
    Cover,
    Fill,
    Center,
    Solid,
}

impl BackgroundFit {
    pub fn from_setting(value: &str) -> Self {
        match value {
            "fill" => Self::Fill,
            "center" => Self::Center,
            "solid" => Self::Solid,
            _ => Self::Cover,
        }
    }

    pub fn as_setting(&self) -> &'static str {
        match self {
            Self::Cover => "cover",
            Self::Fill => "fill",
            Self::Center => "center",
            Self::Solid => "solid",
        }
    }
}

/// Action when a Mod Studio backup cannot be found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModBackupMissingAction {
    /// Ask the user before restoring (default).
    #[default]
    Prompt,
    /// Restore without asking.
    Restore,
}

impl ModBackupMissingAction {
    /// Parse the persisted value; unknown values keep the prompt default.
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "restore" => Self::Restore,
            _ => Self::Prompt,
        }
    }

    /// Persisted key.
    pub fn key(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Restore => "restore",
        }
    }
}

/// How the launcher interacts with Steamworks for Workshop subscription and
/// download progress.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorkshopHostMode {
    /// Short-lived Steamworks child processes for explicit subscribe/unsubscribe
    /// actions and pure local filesystem monitoring for download progress.
    /// Does not keep the game marked as running or accumulate playtime.
    #[default]
    ShortLived,
    /// Persistent per-app Steamworks child daemon for exact live
    /// `ISteamUGC::GetItemDownloadInfo` progress. Steam marks the game as
    /// running and accumulates playtime while the daemon is active.
    Persistent,
}

impl WorkshopHostMode {
    /// Parse the persisted value; unknown values keep the safe default.
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "persistent" => Self::Persistent,
            _ => Self::ShortLived,
        }
    }

    /// Persisted key.
    pub fn key(self) -> &'static str {
        match self {
            Self::ShortLived => "short_lived",
            Self::Persistent => "persistent",
        }
    }
}

/// Mod Studio backup preferences shared with the creation line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModBackupPreferences {
    /// Explicit backup directory, or `None` for the app default.
    pub directory: Option<PathBuf>,
    /// What to do when the backup is missing.
    pub missing: ModBackupMissingAction,
}

impl ModBackupPreferences {
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            directory: settings.mod_backup_dir.clone(),
            missing: ModBackupMissingAction::parse(&settings.mod_backup_missing),
        }
    }

    /// The configured directory, or the caller's app default.
    pub fn resolve_directory(&self, app_default: &Path) -> PathBuf {
        self.directory
            .clone()
            .unwrap_or_else(|| app_default.to_path_buf())
    }
}

/// Whether a path is an existing directory.
pub fn validate_backup_directory(path: &Path) -> bool {
    path.is_dir()
}

/// Split a user written argument string into values.
///
/// Double quotes group text, `""` inside a quoted run is a literal quote and
/// backslashes are kept verbatim so Windows paths survive. `Command` applies
/// the final Windows escaping when the values are handed to the process.
pub fn parse_launch_arguments(value: &str) -> AppResult<Vec<String>> {
    let invalid = || AppError::new(ErrorKind::InvalidData, "启动参数格式无效 / Invalid launch arguments");
    if value.contains('\0') || value.encode_utf16().count() > 32_000 {
        return Err(invalid());
    }
    let mut args = Vec::new();
    let mut chars = value.chars().peekable();
    let mut quoted = false;
    let mut current = String::new();
    let mut started = false;
    while let Some(next) = chars.next() {
        match next {
            '"' => {
                started = true;
                if quoted && chars.next_if_eq(&'"').is_some() {
                    current.push('"');
                } else {
                    quoted = !quoted;
                }
            }
            ch if ch.is_whitespace() && !quoted => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            ch => {
                started = true;
                current.push(ch);
            }
        }
    }
    if quoted {
        return Err(invalid());
    }
    if started {
        args.push(current);
    }
    Ok(args)
}

/// Normalize the persisted argument string so the editor shows exactly what
/// will be launched.
#[cfg(test)]
pub fn normalize_launch_arguments(value: &str) -> String {
    match parse_launch_arguments(value) {
        Ok(args) => args
            .iter()
            .map(|arg| {
                // Quote arguments with whitespace and Windows paths: a bare
                // backslash path loses its quoting when the string is
                // reassembled and can end with a trailing separator.
                if arg.contains(char::is_whitespace) || arg.contains('\\') {
                    format!("\"{arg}\"")
                } else {
                    arg.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
        Err(_) => value.trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_split_on_whitespace_outside_quotes() {
        assert_eq!(parse_launch_arguments("  ").unwrap(), Vec::<String>::new());
        assert_eq!(
            parse_launch_arguments("--flag value").unwrap(),
            vec!["--flag", "value"]
        );
        assert_eq!(
            parse_launch_arguments("--flag \"two words\"").unwrap(),
            vec!["--flag", "two words"]
        );
        assert_eq!(
            parse_launch_arguments("\"\" \"a b\"").unwrap(),
            vec!["", "a b"]
        );
        assert_eq!(
            parse_launch_arguments("\"a\"\"b\"").unwrap(),
            vec!["a\"b"]
        );
        assert_eq!(
            parse_launch_arguments(r"C:\Games\mod").unwrap(),
            vec![r"C:\Games\mod"]
        );
        assert_eq!(
            parse_launch_arguments("\"C:\\Program Files\\\\\"").unwrap(),
            vec![r"C:\Program Files\\"]
        );
        assert_eq!(
            parse_launch_arguments("\"中文 参数\"").unwrap(),
            vec!["中文 参数"]
        );
        assert!(parse_launch_arguments("\"unfinished").is_err());
        assert!(parse_launch_arguments("--flag\0").is_err());
    }

    #[test]
    fn normalized_arguments_round_trip_through_the_parser() {
        let raw = "--flag \"two words\" --path \"C:\\Games\\mod\"";
        let normalized = normalize_launch_arguments(raw);
        assert_eq!(normalized, "--flag \"two words\" --path \"C:\\Games\\mod\"");
        assert_eq!(
            parse_launch_arguments(&normalized).unwrap(),
            parse_launch_arguments(raw).unwrap()
        );
    }
}

/// Remove expired thumbnail files without traversing cache subdirectories.
pub fn expired_workshop_images(data_root: &Path, days: u32) -> AppResult<usize> {
    let resolved = match resolve_cache_dir(data_root, "workshop-cache/workshop-images")? {
        Some(path) => path,
        None => return Ok(0),
    };
    let max_age = Duration::from_secs(u64::from(days.clamp(1, 3650)) * 86_400);
    let mut removed = 0;
    for entry in fs::read_dir(&resolved).map_err(|error| AppError::path(&resolved, error))? {
        let entry = entry.map_err(|error| AppError::path(&resolved, error))?;
        let path = entry.path();
        let thumbnail = path.file_stem().and_then(|name| name.to_str())
            .is_some_and(|name| name.len() == 64 && name.bytes().all(|ch| ch.is_ascii_hexdigit()))
            && path.extension().and_then(|ext| ext.to_str())
                .is_some_and(|ext| matches!(ext, "png" | "jpg" | "webp" | "gif"));
        if !thumbnail || !entry.file_type().map_err(|error| AppError::path(&path, error))?.is_file() {
            continue;
        }
        let modified = entry.metadata().and_then(|metadata| metadata.modified())
            .map_err(|error| AppError::path(&path, error))?;
        if modified.elapsed().is_ok_and(|age| age >= max_age) {
            match fs::remove_file(&path) {
                Ok(()) => removed += 1,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(AppError::path(&path, error)),
            }
        }
    }
    Ok(removed)
}

/// Clear downloaded Workshop responses, details and thumbnail files. Only the
/// application's own cache directory is touched; links and files outside it
/// are never traversed.
pub fn clear_workshop_cache(data_root: &Path) -> AppResult<u64> {
    let resolved = match resolve_cache_dir(data_root, "workshop-cache")? {
        Some(path) => path,
        None => return Ok(0),
    };
    clear_cache_files(&resolved)
}

/// Resolve a cache directory inside the data root and refuse to leave it.
fn resolve_cache_dir(data_root: &Path, relative: &str) -> AppResult<Option<std::path::PathBuf>> {
    let root = match data_root.canonicalize() {
        Ok(path) => path,
        // A data root that does not exist yet holds no cache, so clearing
        // it is a no-op instead of an error.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(AppError::path(data_root, error)),
    };
    let target = root.join(relative);
    let resolved = match target.canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(AppError::path(&target, error)),
    };
    if !resolved.starts_with(&root) {
        return Err(AppError::new(
            ErrorKind::Path,
            "缓存路径已重定向 / Cache path is redirected",
        ));
    }
    Ok(Some(resolved))
}

fn clear_cache_files(directory: &Path) -> AppResult<u64> {
    let mut cleared: u64 = 0;
    for entry in fs::read_dir(directory).map_err(|error| AppError::path(directory, error))? {
        let entry = entry.map_err(|error| AppError::path(directory, error))?;
        let path = entry.path();
        let kind = entry.file_type().map_err(|error| AppError::path(&path, error))?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            cleared = cleared.saturating_add(clear_cache_files(&path)?);
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
        match fs::remove_file(&path) {
            Ok(()) => cleared = cleared.saturating_add(size),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(AppError::path(&path, error)),
        }
    }
    Ok(cleared)
}

/// Apply the persisted window preference to this process's active GPUI window.
/// The caller rolls the window back if saving the preference fails.
pub fn apply_always_on_top(enabled: bool) -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;

        struct Search {
            process: u32,
            found: *mut c_void,
        }

        type EnumWindowsProc = extern "system" fn(*mut c_void, isize) -> i32;

        #[link(name = "user32")]
        unsafe extern "system" {
            fn EnumWindows(callback: EnumWindowsProc, parameter: isize) -> i32;
            fn GetWindowThreadProcessId(window: *mut c_void, process: *mut u32) -> u32;
            fn IsWindowVisible(window: *mut c_void) -> i32;
            fn GetWindowTextW(window: *mut c_void, text: *mut u16, max_count: i32) -> i32;
            fn SetWindowPos(
                window: *mut c_void,
                insert_after: *mut c_void,
                x: i32,
                y: i32,
                width: i32,
                height: i32,
                flags: u32,
            ) -> i32;
        }

        extern "system" fn collect(window: *mut c_void, parameter: isize) -> i32 {
            // SAFETY: the callback only reads window metadata and stores the
            // first matching handle in the search structure the caller owns.
            unsafe {
                let search = &mut *(parameter as *mut Search);
                let mut process = 0u32;
                GetWindowThreadProcessId(window, &mut process);
                if process != search.process || IsWindowVisible(window) == 0 {
                    return 1;
                }
                let mut title = [0u16; 64];
                let length = GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32);
                if length <= 0 {
                    return 1;
                }
                search.found = window;
                0
            }
        }

        // SAFETY: EnumWindows is given a matching callback that only reads
        // window metadata and stores the first visible titled window of this
        // process. SetWindowPos then changes z-order only.
        unsafe {
            let mut search = Search {
                process: std::process::id(),
                found: std::ptr::null_mut(),
            };
            EnumWindows(
                collect,
                &mut search as *mut Search as isize,
            );
            if search.found.is_null() {
                return false;
            }
            let insert_after = if enabled { -1isize } else { -2isize } as *mut c_void;
            const SWP_NOSIZE: u32 = 0x0001;
            const SWP_NOMOVE: u32 = 0x0002;
            const SWP_NOACTIVATE: u32 = 0x0010;
            const SWP_NOOWNERZORDER: u32 = 0x0200;
            SetWindowPos(
                search.found,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            ) != 0
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = enabled;
        false
    }
}
