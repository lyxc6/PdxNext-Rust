//! Update manifest checking and package verification.
//!
//! Kept deliberately small and testable: a manifest can be a local JSON file
//! (for isolated update tests) or an HTTPS URL. Downloads go through the
//! system `curl.exe` so the application does not block its UI thread or carry
//! another TLS stack.

mod installation;
mod persistence;

pub use installation::{
    launch_installer, portable_package_name, read_install_result, take_install_result, InstallMode, Installation,
};
pub use persistence::{
    channel_from_check, check_and_record, check_record, check_status, consume_install_result,
    discard_package, load_check, load_check_state, prepare_staged, recover_ready_package,
    recover_transfer, save_check, save_failure, stage_update_recorded, RestoredCheck,
    TransferRecovery,
};

use crate::contracts::{AppError, AppResult, ErrorKind, UpdateChannel};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/lyxc6/PdxNext-Rust/releases/latest/download/update.json";
pub const DEFAULT_SETUP_FILE_NAME: &str = "PdxNext-Setup.exe";
pub const MAX_MANIFEST_BYTES: usize = 128 * 1024;
const DOWNLOAD_ATTEMPTS: usize = 3;
const DOWNLOAD_RETRY_DELAY: Duration = Duration::from_millis(500);
const MOVE_ATTEMPTS: usize = 3;
const MOVE_RETRY_DELAY: Duration = Duration::from_millis(500);

pub fn setup_file_name_from_url(url: &str, fallback: &str) -> String {
    let cleaned = url.split(['?', '#']).next().unwrap_or(url);
    let name = cleaned.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if name.is_empty() || !name.to_ascii_lowercase().ends_with(".exe") {
        return fallback.to_string();
    }
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UpdateManifest {
    #[serde(default)]
    pub product: String,
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default = "default_channel")]
    pub channel: String,
    #[serde(default)]
    pub portable: Option<PortableManifest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PortableManifest {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub sha256: String,
}

fn default_channel() -> String {
    "stable".to_string()
}

fn is_portable_source(source: &str) -> bool {
    source.split(['?', '#']).next().unwrap_or(source).to_ascii_lowercase().ends_with(".zip")
}

pub fn package_file_name(source: &str) -> String {
    if is_portable_source(source) {
        installation::portable_package_name(source)
    } else {
        setup_file_name_from_url(source, "PdxNext-Update.exe")
    }
}

fn is_remote(source: &str) -> bool {
    source.contains("://")
}

fn curl() -> Command {
    let mut command = Command::new("curl.exe");
    command.args(["-q", "-fsSL", "--proto", "=https", "--proto-redir", "=https"]);
    hide_console(&mut command);
    command
}

pub(crate) fn hide_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
}

fn fetch_text(source: &str, timeout_secs: u64) -> AppResult<String> {
    if !is_remote(source) {
        let metadata = fs::metadata(source).map_err(|error| AppError::path(source, error))?;
        if metadata.len() > MAX_MANIFEST_BYTES as u64 {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("更新清单超过 {MAX_MANIFEST_BYTES} 字节"),
            ));
        }
        let text = fs::read_to_string(source).map_err(|error| AppError::path(source, error))?;
        if text.len() > MAX_MANIFEST_BYTES {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("更新清单超过 {MAX_MANIFEST_BYTES} 字节"),
            ));
        }
        return Ok(text);
    }
    let output = curl()
        .args([
            "--max-filesize",
            &MAX_MANIFEST_BYTES.to_string(),
            "--max-time",
            &timeout_secs.to_string(),
            "-A",
            concat!("PdxNext-Rust/", env!("CARGO_PKG_VERSION")),
            "--",
            source,
        ])
        .output()
        .map_err(|error| {
            AppError::new(ErrorKind::Network, format!("无法运行 curl.exe: {error}"))
        })?;
    if !output.status.success() {
        if output.status.code() == Some(63) {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("更新清单超过 {MAX_MANIFEST_BYTES} 字节"),
            ));
        }
        return Err(AppError::new(
            ErrorKind::Network,
            format!(
                "更新请求失败 ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    if output.stdout.len() > MAX_MANIFEST_BYTES {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!("更新清单超过 {MAX_MANIFEST_BYTES} 字节"),
        ));
    }
    String::from_utf8(output.stdout)
        .map_err(|_| AppError::new(ErrorKind::Network, "更新响应不是 UTF-8"))
}

pub fn parse_manifest(source: &str, text: &str) -> AppResult<UpdateChannel> {
    let manifest: UpdateManifest = serde_json::from_str(text)
        .map_err(|error| AppError::new(ErrorKind::InvalidData, format!("更新清单无效: {error}")))?;
    if manifest.product.trim() != "pdxnext-rust" {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!(
                "更新清单不属于 PdxNext: {}",
                if manifest.product.trim().is_empty() {
                    "缺少 product"
                } else {
                    manifest.product.trim()
                }
            ),
        ));
    }
    if !valid_version(&manifest.version) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!("更新清单版本号无效: {}", manifest.version.trim()),
        ));
    }
    if is_remote(source) && !manifest.url.is_empty() && !manifest.url.starts_with("https://") {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "在线更新包地址必须使用 HTTPS",
        ));
    }
    let available = compare_versions(&manifest.version, CURRENT_VERSION) > 0;
    if available && manifest.url.trim().is_empty() {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "更新清单缺少下载地址",
        ));
    }
    if available && !valid_sha256(&manifest.sha256) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "更新清单缺少有效的 SHA-256",
        ));
    }
    if let Some(portable) = &manifest.portable {
        if available && !valid_sha256(&portable.sha256) {
            return Err(AppError::new(ErrorKind::InvalidData, "便携更新包缺少有效的 SHA-256"));
        }
        if available && (!is_portable_source(&portable.url)
            || (is_remote(source) && !portable.url.starts_with("https://"))) {
            return Err(AppError::new(ErrorKind::InvalidData, "便携更新包地址无效"));
        }
    }
    let checked_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs().to_string())
        .unwrap_or_default();
    let channel = if manifest.channel.trim().is_empty() {
        default_channel()
    } else {
        manifest.channel.trim().to_string()
    };
    Ok(UpdateChannel {
        channel,
        manifest_url: source.to_string(),
        current_version: CURRENT_VERSION.to_string(),
        available_version: available.then_some(manifest.version),
        checked_at: Some(checked_at),
        notes: manifest.notes,
        download_url: (!manifest.url.is_empty()).then_some(manifest.url),
        sha256: (!manifest.sha256.is_empty()).then_some(manifest.sha256),
        portable_download_url: manifest.portable.as_ref().map(|p| p.url.clone()),
        portable_sha256: manifest.portable.as_ref().map(|p| p.sha256.clone()),
    })
}

pub fn check_for_update(source: &str) -> AppResult<UpdateChannel> {
    let text = fetch_text(source, 12)?;
    parse_manifest(source, &text)
}

pub fn sha256_file(path: &Path) -> AppResult<String> {
    let mut file = fs::File::open(path).map_err(|error| AppError::path(path, error))?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).map_err(|error| AppError::path(path, error))?;
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn verify_sha256(path: &Path, expected: &str) -> AppResult<()> {
    verify_sha256_cancellable(path, expected, &mut |_| true)
}

fn verify_sha256_cancellable(
    path: &Path,
    expected: &str,
    report: &mut impl FnMut(DownloadProgress) -> bool,
) -> AppResult<()> {
    let mut file = fs::File::open(path).map_err(|error| AppError::path(path, error))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 128 * 1024];
    loop {
        if !report(DownloadProgress::Verifying) {
            return check_continue(false);
        }
        let read = file
            .read(&mut buffer)
            .map_err(|error| AppError::path(path, error))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let actual = format!("{:x}", hasher.finalize());
    if actual.eq_ignore_ascii_case(expected.trim()) {
        Ok(())
    } else {
        Err(AppError::new(
            ErrorKind::Conflict,
            format!("安装包 SHA-256 不匹配：期望 {expected}，实际 {actual}"),
        ))
    }
}

pub fn download_package(
    source: &str,
    expected_sha256: &str,
    destination_dir: &Path,
) -> AppResult<PathBuf> {
    download_package_with_progress(source, expected_sha256, destination_dir, |_| true)
}

#[derive(Clone, Copy)]
pub enum DownloadProgress {
    Downloading { bytes: u64, total: Option<u64> },
    Verifying,
}

pub fn valid_sha256(value: &str) -> bool {
    let value = value.trim().as_bytes();
    value.len() == 64 && value.iter().all(u8::is_ascii_hexdigit)
}

fn valid_version(value: &str) -> bool {
    let core = value
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()
        .unwrap_or("");
    let parts: Vec<_> = core.split('.').collect();
    !parts.is_empty()
        && parts.len() <= 4
        && parts
            .iter()
            .all(|part| {
                !part.is_empty()
                    && part.bytes().all(|byte| byte.is_ascii_digit())
                    && part.parse::<u64>().is_ok()
            })
}

pub fn prepare_update(
    source: &str,
    expected_sha256: &str,
    data_root: &Path,
    report: impl FnMut(DownloadProgress) -> bool,
) -> AppResult<PathBuf> {
    prepare_update_in(source, expected_sha256, &package_directory(data_root), report)
}

/// Unique staging directory for one download.
pub fn package_directory(data_root: &Path) -> PathBuf {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    data_root.join("updates").join(format!("package-{}-{stamp}", std::process::id()))
}

/// Download into a caller-owned staging directory.
///
/// The caller can register the transfer in the Store before the download
/// starts because it knows the temporary and final paths up front.
pub fn prepare_update_in(
    source: &str,
    expected_sha256: &str,
    directory: &Path,
    report: impl FnMut(DownloadProgress) -> bool,
) -> AppResult<PathBuf> {
    let result = download_package_with_progress(source, expected_sha256, directory, report);
    if result.is_err() {
        let _ = fs::remove_dir(directory);
    }
    result
}

fn download_package_with_progress(
    source: &str,
    expected_sha256: &str,
    destination_dir: &Path,
    mut report: impl FnMut(DownloadProgress) -> bool,
) -> AppResult<PathBuf> {
    retry_network(
        DOWNLOAD_ATTEMPTS,
        DOWNLOAD_RETRY_DELAY,
        &mut report,
        |report| {
            transfer(source, destination_dir, expected_sha256, report)
        },
    )
}

fn retry_network<T, F>(
    attempts: usize,
    retry_delay: Duration,
    report: &mut F,
    mut operation: impl FnMut(&mut F) -> AppResult<T>,
) -> AppResult<T>
where
    F: FnMut(DownloadProgress) -> bool,
{
    let attempts = attempts.max(1);
    for attempt in 1..=attempts {
        if !report(DownloadProgress::Downloading {
            bytes: 0,
            total: None,
        }) {
            check_continue(false)?;
        }
        match operation(report) {
            Ok(value) => return Ok(value),
            Err(error)
                if matches!(&error.kind, ErrorKind::Network) && attempt < attempts =>
            {
                wait_for_retry(report, retry_delay)?;
            }
            Err(error) if matches!(&error.kind, ErrorKind::Network) => {
                let retries = attempts.saturating_sub(1);
                return Err(AppError::new(
                    error.kind,
                    if retries == 0 {
                        error.message
                    } else {
                        format!("{}（已重试 {retries} 次）", error.message)
                    },
                ));
            }
            Err(error) => return Err(error),
        }
    }
    Err(AppError::new(ErrorKind::Network, "下载更新包失败"))
}

fn wait_for_retry(
    report: &mut impl FnMut(DownloadProgress) -> bool,
    retry_delay: Duration,
) -> AppResult<()> {
    let deadline = Instant::now() + retry_delay;
    loop {
        if !report(DownloadProgress::Downloading {
            bytes: 0,
            total: None,
        }) {
            return check_continue(false);
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(());
        }
        std::thread::sleep((deadline - now).min(Duration::from_millis(50)));
    }
}

fn transfer(
    source: &str,
    destination_dir: &Path,
    expected_sha256: &str,
    report: &mut impl FnMut(DownloadProgress) -> bool,
) -> AppResult<PathBuf> {
    if !valid_sha256(expected_sha256) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "更新清单缺少有效的 SHA-256",
        ));
    }
    fs::create_dir_all(destination_dir).map_err(|error| AppError::path(destination_dir, error))?;
    let safe_name = package_file_name(source);
    let target = destination_dir.join(safe_name);
    let partial = target.with_extension("part");
    let _ = fs::remove_file(&partial);
    let result = (|| {
        transfer_attempt(source, &partial, report)?;
        verify_sha256_cancellable(&partial, expected_sha256, report)?;
        commit_verified_package(&partial, &target, report)?;
        Ok(target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&partial);
    }
    result
}

fn commit_verified_package(
    partial: &Path,
    target: &Path,
    report: &mut impl FnMut(DownloadProgress) -> bool,
) -> AppResult<()> {
    if target.exists() {
        fs::remove_file(target).map_err(|error| AppError::path(target, error))?;
    }
    for attempt in 1..=MOVE_ATTEMPTS {
        if !report(DownloadProgress::Verifying) {
            return check_continue(false);
        }
        match fs::rename(partial, target) {
            Ok(()) => return Ok(()),
            Err(error) if attempt < MOVE_ATTEMPTS => {
                let _ = error;
                wait_for_retry(report, MOVE_RETRY_DELAY)?;
            }
            Err(error) => {
                return Err(AppError::new(
                    ErrorKind::Conflict,
                    format!("安装包已校验，但落盘失败（已重试 {} 次）: {error}", MOVE_ATTEMPTS - 1),
                ));
            }
        }
    }
    Err(AppError::new(ErrorKind::Conflict, "安装包落盘失败"))
}

fn check_continue(proceed: bool) -> AppResult<()> {
    if proceed {
        Ok(())
    } else {
        Err(AppError::new(ErrorKind::Conflict, "已取消下载"))
    }
}

fn transfer_attempt(
    source: &str,
    partial: &Path,
    report: &mut impl FnMut(DownloadProgress) -> bool,
) -> AppResult<()> {
    if is_remote(source) {
        let headers = partial.with_extension("headers");
        let _ = fs::remove_file(&headers);
        let mut child = curl()
            .args([
                "--max-time",
                "180",
                "-o",
            ])
            .arg(partial)
            .arg("-D")
            .arg(&headers)
            .args(["--", source])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|error| {
                AppError::new(ErrorKind::Network, format!("无法运行 curl.exe: {error}"))
            })?;
        loop {
            let bytes = fs::metadata(partial).map(|meta| meta.len()).unwrap_or(0);
            let total = content_length(&headers);
            if !report(DownloadProgress::Downloading { bytes, total }) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = fs::remove_file(&headers);
                return check_continue(false);
            }
            if let Some(status) = child.try_wait().map_err(|error| AppError::io("等待下载", error))? {
                let result = if status.success() {
                    Ok(())
                } else {
                    let mut detail = String::new();
                    if let Some(stderr) = child.stderr.as_mut() {
                        let _ = stderr.read_to_string(&mut detail);
                    }
                    let detail = detail.trim();
                    Err(AppError::new(
                        ErrorKind::Network,
                        if detail.is_empty() {
                            format!("下载更新包失败 ({status})")
                        } else {
                            format!("下载更新包失败 ({status}): {detail}")
                        },
                    ))
                };
                let _ = fs::remove_file(&headers);
                return result;
            }
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
    }
    let mut input = fs::File::open(source).map_err(|error| AppError::path(source, error))?;
    let total = input.metadata().ok().map(|meta| meta.len());
    let mut output = fs::File::create(partial).map_err(|error| AppError::path(partial, error))?;
    let mut bytes = 0;
    let mut buffer = vec![0u8; 128 * 1024];
    loop {
        check_continue(report(DownloadProgress::Downloading { bytes, total }))?;
        let read = input.read(&mut buffer).map_err(|error| AppError::path(source, error))?;
        if read == 0 {
            return Ok(());
        }
        output.write_all(&buffer[..read]).map_err(|error| AppError::path(partial, error))?;
        bytes += read as u64;
    }
}

/// Reads the final `Content-Length` from curl's header dump. Redirects append
/// several responses, so the last value belongs to the delivered file.
fn content_length(headers: &Path) -> Option<u64> {
    let text = fs::read_to_string(headers).ok()?;
    text.lines().rev().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("content-length")
            .then(|| value.trim().parse().ok())
            .flatten()
    })
}

/// Downloads an update and writes a verified staging record for external callers.
pub fn stage_update(manifest: &UpdateManifest, data_root: &Path) -> AppResult<PathBuf> {
    let package = download_package(&manifest.url, &manifest.sha256, &data_root.join("updates"))?;
    let marker = data_root.join("updates").join("pending-update.json");
    let mut file = fs::File::create(&marker).map_err(|error| AppError::path(&marker, error))?;
    let json = serde_json::to_vec_pretty(manifest)
        .map_err(|error| AppError::io("序列化更新记录", error))?;
    file.write_all(&json)
        .and_then(|()| file.sync_all())
        .map_err(|error| AppError::io("写入更新记录", error))?;
    Ok(package)
}

/// Small numeric semver comparator; prerelease suffixes are ignored.
pub fn compare_versions(left: &str, right: &str) -> i32 {
    fn parts(value: &str) -> Vec<u64> {
        value
            .trim()
            .trim_start_matches('v')
            .split(['-', '+'])
            .next()
            .unwrap_or("")
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect()
    }
    let left = parts(left);
    let right = parts(right);
    for index in 0..left.len().max(right.len()) {
        let l = left.get(index).copied().unwrap_or(0);
        let r = right.get(index).copied().unwrap_or(0);
        if l != r {
            return if l > r { 1 } else { -1 };
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert_eq!(compare_versions("0.2.0", "0.1.0"), 1);
        assert_eq!(compare_versions("0.1.0", "0.1.0"), 0);
        assert_eq!(compare_versions("1.0.0-beta", "0.9.9"), 1);
        assert_eq!(compare_versions(" 1.2.3 ", "1.2.2"), 1);
    }

    #[test]
    fn derives_safe_setup_filename_from_release_url() {
        assert_eq!(
            setup_file_name_from_url(
                "https://github.com/lyxc6/PdxNext-Rust/releases/download/v0.1.2/PdxNext-Setup-0.1.2.exe",
                DEFAULT_SETUP_FILE_NAME
            ),
            "PdxNext-Setup-0.1.2.exe"
        );
        assert_eq!(
            setup_file_name_from_url(
                "https://example.invalid/latest/setup.exe?token=abc",
                DEFAULT_SETUP_FILE_NAME
            ),
            "setup.exe"
        );
        assert_eq!(
            setup_file_name_from_url("https://example.invalid/latest/", DEFAULT_SETUP_FILE_NAME),
            DEFAULT_SETUP_FILE_NAME
        );
    }

    #[test]
    fn reads_the_delivered_content_length_after_redirects() {
        let dir = std::env::temp_dir().join(format!(
            "pdxnext-update-headers-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let headers = dir.join("download.headers");
        fs::write(
            &headers,
            "HTTP/1.1 302 Found\r\nContent-Length: 0\r\nLocation: https://example.invalid/file\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 73400320\r\n",
        )
        .unwrap();
        assert_eq!(content_length(&headers), Some(73_400_320));
        fs::write(&headers, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n").unwrap();
        assert_eq!(content_length(&headers), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_manifest_and_package_verify() {
        let dir = std::env::temp_dir().join(format!("pdxnext-update-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let package = dir.join("PdxNext-Update.exe");
        fs::write(&package, b"fixture update payload").unwrap();
        let hash = sha256_file(&package).unwrap();
        let manifest = dir.join("update.json");
        fs::write(
            &manifest,
            format!(
                    r#"{{"product":"pdxnext-rust","version":"99.0.0","notes":"local test","url":"{}","sha256":"{}","channel":"test"}}"#,
                package.display().to_string().replace('\\', "\\\\"),
                hash
            ),
        )
        .unwrap();
        let channel = check_for_update(&manifest.to_string_lossy()).unwrap();
        assert_eq!(channel.available_version.as_deref(), Some("99.0.0"));
        let downloaded =
            download_package(&package.to_string_lossy(), &hash, &dir.join("download")).unwrap();
        assert_eq!(fs::read(downloaded).unwrap(), b"fixture update payload");
        let prepared = prepare_update(
            &package.to_string_lossy(),
            &hash,
            &dir.join("prepared-root"),
            |_| true,
        )
        .unwrap();
        assert_eq!(fs::read(&prepared).unwrap(), b"fixture update payload");
        assert!(prepared.parent().unwrap().starts_with(dir.join("prepared-root")));
        let custom_dir = dir.join("custom-package");
        let custom = prepare_update_in(
            &package.to_string_lossy(),
            &hash,
            &custom_dir,
            |_| true,
        )
        .unwrap();
        assert_eq!(fs::read(&custom).unwrap(), b"fixture update payload");
        assert!(custom.starts_with(custom_dir.as_path()));
        let cancelled = prepare_update(
            &package.to_string_lossy(),
            &hash,
            &dir.join("cancelled-root"),
            |_| false,
        )
        .unwrap_err();
        assert!(cancelled.to_string().contains("取消"));
        assert!(verify_sha256(&package, "deadbeef").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_manifest_from_another_product() {
        let error = parse_manifest(
            "https://example.invalid/update.json",
            r#"{"product":"pdxlauncher","version":"99.0.0","url":"https://example.invalid/setup.exe","sha256":"00"}"#,
        )
        .unwrap_err();
        assert!(error.to_string().contains("pdxlauncher"));
        assert!(parse_manifest(
            "https://example.invalid/update.json",
            r#"{"version":"99.0.0"}"#
        )
        .is_err());
    }

    #[test]
    fn rejects_invalid_versions_and_oversized_manifests() {
        assert!(valid_version("1.2.3"));
        assert!(valid_version("v2.0.0-beta"));
        assert!(!valid_version(""));
        assert!(!valid_version("latest"));
        assert!(!valid_version("1..2"));
        assert!(!valid_version("99999999999999999999999999.1"));
        let error = parse_manifest(
            "https://example.invalid/update.json",
            r#"{"product":"pdxnext-rust","version":"latest"}"#,
        )
        .unwrap_err();
        assert!(error.to_string().contains("版本号无效"));

        let dir = std::env::temp_dir().join(format!(
            "pdxnext-manifest-size-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join("update.json");
        fs::write(&manifest, vec![b' '; MAX_MANIFEST_BYTES + 1]).unwrap();
        let error = check_for_update(&manifest.to_string_lossy()).unwrap_err();
        assert!(error.to_string().contains("超过"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn retries_only_transient_network_failures_and_stops_on_cancel() {
        let mut report = |_| true;
        let mut calls = 0;
        let value = retry_network(3, Duration::ZERO, &mut report, |_| {
            calls += 1;
            if calls < 3 {
                Err(AppError::new(ErrorKind::Network, "offline"))
            } else {
                Ok(7)
            }
        })
        .unwrap();
        assert_eq!(value, 7);
        assert_eq!(calls, 3);

        let mut calls = 0;
        let error = retry_network::<(), _>(3, Duration::ZERO, &mut report, |_| {
            calls += 1;
            Err(AppError::new(ErrorKind::InvalidData, "bad hash"))
        })
        .unwrap_err();
        assert_eq!(calls, 1);
        assert_eq!(error.kind, ErrorKind::InvalidData);

        let mut calls = 0;
        let error = retry_network::<(), _>(3, Duration::ZERO, &mut report, |_| {
            calls += 1;
            Err(AppError::new(ErrorKind::Network, "offline"))
        })
        .unwrap_err();
        assert_eq!(calls, 3);
        assert!(error.to_string().contains("已重试 2 次"));

        let mut calls = 0;
        let mut reports = 0;
        let mut cancel_after_first = |_| {
            reports += 1;
            reports <= 1
        };
        let error = retry_network::<(), _>(
            3,
            Duration::from_secs(1),
            &mut cancel_after_first,
            |_| {
                calls += 1;
                Err(AppError::new(ErrorKind::Network, "offline"))
            },
        )
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(error.to_string().contains("取消"));
    }

    #[test]
    fn cancellation_is_checked_while_verifying_package() {
        let dir = std::env::temp_dir().join(format!(
            "pdxnext-update-verify-cancel-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let package = dir.join("update.exe");
        fs::write(&package, vec![b'x'; 512 * 1024]).unwrap();
        let hash = sha256_file(&package).unwrap();
        let mut verify_reports = 0;
        let error = prepare_update(
            &package.to_string_lossy(),
            &hash,
            &dir.join("data"),
            |event| {
                if matches!(event, DownloadProgress::Verifying) {
                    verify_reports += 1;
                    verify_reports < 2
                } else {
                    true
                }
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("取消"));
        assert_eq!(verify_reports, 2);
        let entries: Vec<_> = fs::read_dir(dir.join("data").join("updates"))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert!(entries.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejected_package_leaves_no_partial_download() {
        let dir = std::env::temp_dir().join(format!(
            "pdxnext-update-reject-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let package = dir.join("bad.exe");
        fs::write(&package, b"not the expected package").unwrap();
        let error = prepare_update(
            &package.to_string_lossy(),
            &"0".repeat(64),
            &dir.join("data"),
            |_| true,
        )
        .unwrap_err();
        assert!(error.to_string().contains("SHA-256"));
        let packages: Vec<_> = fs::read_dir(dir.join("data").join("updates"))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert!(packages.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
