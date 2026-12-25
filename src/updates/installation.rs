use super::{hide_console, verify_sha256};
use crate::contracts::{AppError, AppResult, ErrorKind};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallMode {
    Portable,
    PerUser,
    PerMachine,
}

#[derive(Clone, Debug)]
pub struct Installation {
    pub executable: PathBuf,
    pub mode: InstallMode,
}

pub fn portable_package_name(url: &str) -> String {
    let cleaned = url.split(['?', '#']).next().unwrap_or(url);
    let name = cleaned.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if name.is_empty() || !name.to_ascii_lowercase().ends_with(".zip") {
        return "PdxNext-Portable-Update.zip".to_string();
    }
    name.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect()
}

impl Installation {
    pub fn current() -> Option<Self> {
        std::env::current_exe().ok().and_then(|exe| Self::detect(&exe))
    }

    pub fn detect(executable: &Path) -> Option<Self> {
        let marker = executable.parent()?.join("install-mode.txt");
        let mode = match fs::read_to_string(marker).as_deref().map(str::trim) {
            Ok("perUser") => InstallMode::PerUser,
            Ok("perMachine") => InstallMode::PerMachine,
            _ => InstallMode::Portable,
        };
        Some(Self { executable: executable.to_owned(), mode })
    }
}

pub fn read_install_result(data_root: &Path) -> Option<(bool, String)> {
    crate::app_data::shared_repos(data_root)
        .ok()?
        .updates
        .latest_unconsumed_result()
        .ok()?
}

/// Reads a result left by the post-exit installer exactly once.
///
/// The result comes from the shared store, so the legacy `last-install.txt`
/// must already be imported and committed by [`crate::app_data`]. If the
/// import did not commit, nothing is consumed and the source file stays for
/// the next retry.
pub fn take_install_result(data_root: &Path) -> Option<(bool, String)> {
    crate::app_data::shared_repos(data_root)
        .ok()?
        .updates
        .consume_result()
        .ok()?
}

pub fn launch_installer(
    package: &Path,
    expected: &str,
    installation: &Installation,
    data_root: &Path,
) -> AppResult<()> {
    if installation.mode == InstallMode::Portable
        && package.extension().and_then(|ext| ext.to_str())
            .is_none_or(|ext| !ext.eq_ignore_ascii_case("zip"))
    {
        return Err(AppError::new(ErrorKind::Conflict, "便携版需要已校验的 ZIP 更新包。请重新检查更新。"));
    }
    launch_after_exit(package, expected, installation, data_root, std::process::id()).map(drop)
}

fn launch_after_exit(
    package: &Path,
    expected: &str,
    installation: &Installation,
    data_root: &Path,
    parent: u32,
) -> AppResult<std::process::Child> {
    verify_sha256(package, expected)?;
    if installation.mode == InstallMode::PerMachine {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "此程序是全局安装，更新需要你手动运行安装包并由安装器请求管理员权限；PdxNext 不会自动提权。",
        ));
    }
    let package = fs::canonicalize(package).map_err(|error| AppError::path(package, error))?;
    let package = package.to_str().and_then(|p| p.strip_prefix(r"\\?\")).map_or_else(
        || package.clone(),
        |p| PathBuf::from(p.strip_prefix(r"UNC\").map_or_else(|| p.to_owned(), |p| format!(r"\\{p}"))),
    );
    let job = package.parent().ok_or_else(|| AppError::new(ErrorKind::InvalidData, "安装包路径无效"))?;
    let script = job.join("install.ps1");
    let ready = job.join("installer-ready");
    let _ = fs::remove_file(&ready);
    fs::write(&script, include_str!("install.ps1")).map_err(|error| AppError::path(&script, error))?;
    let mut command = Command::new("powershell.exe");
    hide_console(&mut command);
    let mut child = command
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .env("PDXNEXT_UPDATE_JOB", job)
        .env("PDXNEXT_UPDATE_EXE", &installation.executable)
        .env("PDXNEXT_UPDATE_PACKAGE", package.as_os_str())
        .env("PDXNEXT_UPDATE_DATA", data_root)
        .env("PDXNEXT_UPDATE_SHA256", expected.trim())
        .env("PDXNEXT_UPDATE_PID", parent.to_string())
        .env(
            "PDXNEXT_UPDATE_MODE",
            match installation.mode {
                InstallMode::Portable => "portable",
                InstallMode::PerUser => "perUser",
                InstallMode::PerMachine => "perMachine",
            },
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| AppError::io("启动更新安装程序", error))?;
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if ready.is_file() {
            return Ok(child);
        }
        if let Some(status) = child.try_wait().map_err(|error| AppError::io("启动安装", error))? {
            return Err(AppError::new(ErrorKind::Conflict, format!("安装助手无法开始 ({status})")));
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(AppError::new(ErrorKind::Conflict, "安装助手未响应"))
}
#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn per_machine_update_never_starts_an_elevating_helper() {
        let root = std::env::temp_dir().join(format!("pdxnext-permachine-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let package = root.join("setup.exe");
        std::fs::write(&package, b"fixture").unwrap();
        let expected = format!("{:x}", Sha256::digest(b"fixture"));
        let installation = Installation {
            executable: root.join("pdxnext-rust.exe"),
            mode: InstallMode::PerMachine,
        };
        let error = launch_after_exit(&package, &expected, &installation, &root, 0)
            .err()
            .expect("per-machine update must be refused");
        assert_eq!(error.kind, ErrorKind::Conflict);
        assert!(error.message.contains("不会自动提权"));
        assert!(!root.join("install.ps1").exists());
        assert!(!root.join("installer-ready").exists());
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn portable_rejects_an_installer_or_a_zip_with_the_wrong_hash() {
        let root = std::env::temp_dir().join(format!("pdxnext-portable-check-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let installation = Installation {
            executable: root.join("pdxnext-rust.exe"),
            mode: InstallMode::Portable,
        };
        let installer = root.join("PdxNext-Setup.exe");
        let zip = root.join("PdxNext-Portable.zip");
        fs::write(&installer, b"installer fixture").unwrap();
        fs::write(&zip, b"zip fixture").unwrap();
        let wrong_hash = "0".repeat(64);
        let error = launch_installer(&installer, &wrong_hash, &installation, &root).unwrap_err();
        assert!(error.message.contains("ZIP"));
        let error = launch_installer(&zip, &wrong_hash, &installation, &root).unwrap_err();
        assert!(error.message.contains("SHA-256"));
        assert!(!root.join("install.ps1").exists());
        assert!(!root.join("installer-ready").exists());
        let _ = fs::remove_dir_all(root);
    }
}
