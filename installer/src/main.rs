//! Self-contained Windows installer for PdxNext-Rust.
//!
//! The release executable is embedded by `scripts/build-installer.ps1` and
//! copied into `payload/` before this crate is compiled. The install format is
//! plain files plus `install-mode.txt`, Start-menu shortcut and an uninstall
//! registry entry. Uninstall deliberately preserves the data directory.

use std::env;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PAYLOAD: &[u8] = include_bytes!("../payload/pdxnext-rust.exe");
const APP_NAME: &str = "PdxNext";
const SHORTCUT_NAME: &str = "PdxNext-Rust.lnk";
const APP_USER_MODEL_ID: &str = "PdxNext.Rust";
const UNINSTALL_ROOT_USER: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\PdxNext-Rust";
const UNINSTALL_ROOT_MACHINE: &str =
    r"HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\PdxNext-Rust";
const LEGACY_UNINSTALL_ROOT_USER: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\PdxNext";
const LEGACY_UNINSTALL_ROOT_MACHINE: &str =
    r"HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\PdxNext";
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    if let Err(error) = run() {
        eprintln!("PdxNext Setup: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "PdxNext Setup {VERSION}\n\
             Usage: PdxNext-Setup.exe [--silent] [--dir <path>] [--machine] [--no-launch]\n\
                    PdxNext-Setup.exe --uninstall [--machine]\n\
             Defaults: per-user %LOCALAPPDATA%\\Programs\\PdxNext; uninstall keeps data."
        );
        return Ok(());
    }
    let silent = args.iter().any(|arg| arg == "--silent" || arg == "/S");
    let machine = args.iter().any(|arg| arg == "--machine" || arg == "/ALLUSERS");
    let no_launch = args.iter().any(|arg| arg == "--no-launch");
    let uninstall = args.iter().any(|arg| arg == "--uninstall");
    let dir_arg = args
        .iter()
        .position(|arg| arg == "--dir" || arg == "/D")
        .and_then(|index| args.get(index + 1))
        .map(PathBuf::from);

    if uninstall {
        return uninstall_mode(machine, dir_arg.as_deref(), silent);
    }
    let default_dir = if machine {
        PathBuf::from(env::var_os("ProgramFiles").ok_or("ProgramFiles 未设置")?)
            .join(APP_NAME)
    } else {
        PathBuf::from(env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA 未设置")?)
            .join("Programs")
            .join(APP_NAME)
    };
    let install_dir = dir_arg.unwrap_or(default_dir);
    validate_target(&install_dir, machine)?;
    fs::create_dir_all(&install_dir).map_err(|error| format!("创建目录失败: {error}"))?;
    let exe_path = install_dir.join("pdxnext-rust.exe");
    atomic_write(&exe_path, PAYLOAD)?;
    let self_path = env::current_exe().map_err(|error| format!("定位安装器失败: {error}"))?;
    let uninstaller = install_dir.join("uninstall-pdxnext.exe");
    if self_path != uninstaller {
        fs::copy(&self_path, &uninstaller)
            .map_err(|error| format!("写入卸载器失败: {error}"))?;
    }
    fs::write(
        install_dir.join("install-mode.txt"),
        if machine { "perMachine\n" } else { "perUser\n" },
    )
    .map_err(|error| format!("写入安装模式失败: {error}"))?;
    fs::write(
        install_dir.join("README.txt"),
        format!(
            "PdxNext {VERSION}\nLaunch: pdxnext-rust.exe\nData directory: {}\nUninstall: uninstall-pdxnext.exe --uninstall{}\nUninstall keeps your data directory.\n",
            data_root_for(&install_dir, machine).display(),
            if machine { " --machine" } else { "" }
        ),
    )
    .map_err(|error| format!("写入说明失败: {error}"))?;

    sync_shortcuts(&exe_path, &install_dir, machine, ShortcutAction::Install)?;
    write_uninstall_entry(&install_dir, &uninstaller, machine)?;
    println!(
        "Installed PdxNext {VERSION}\n  executable: {}\n  data: {}\n  mode: {}",
        exe_path.display(),
        data_root_for(&install_dir, machine).display(),
        if machine { "perMachine" } else { "perUser" }
    );
    if !silent && !no_launch {
        let _ = Command::new(&exe_path).spawn();
    }
    Ok(())
}

fn uninstall_mode(machine: bool, dir: Option<&Path>, silent: bool) -> Result<(), String> {
    let install_dir = match dir {
        Some(path) => path.to_path_buf(),
        None => default_install_dir(machine)?,
    };
    for name in ["pdxnext-rust.exe", "install-mode.txt", "README.txt"] {
        let path = install_dir.join(name);
        if path.exists() {
            fs::remove_file(&path).map_err(|error| format!("删除 {} 失败: {error}", path.display()))?;
        }
    }
    let _ = sync_shortcuts(
        &install_dir.join("pdxnext-rust.exe"),
        &install_dir,
        machine,
        ShortcutAction::Uninstall,
    );
    remove_uninstall_entry(&install_dir, machine);
    schedule_self_delete(&install_dir.join("uninstall-pdxnext.exe"));
    if !silent {
        println!(
            "Uninstalled PdxNext. User data was preserved at {}.",
            data_root_for(&install_dir, machine).display()
        );
    }
    Ok(())
}

fn default_install_dir(machine: bool) -> Result<PathBuf, String> {
    if machine {
        Ok(PathBuf::from(env::var_os("ProgramFiles").ok_or("ProgramFiles 未设置")?).join(APP_NAME))
    } else {
        Ok(PathBuf::from(env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA 未设置")?)
            .join("Programs")
            .join(APP_NAME))
    }
}

fn validate_target(target: &Path, machine: bool) -> Result<(), String> {
    let target = if target.is_absolute() {
        target.to_path_buf()
    } else {
        env::current_dir().map_err(|error| error.to_string())?.join(target)
    };
    if target.parent().is_none() {
        return Err("不能安装到盘符根目录".to_string());
    }
    let lower = target.to_string_lossy().to_ascii_lowercase();
    let windows = env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into()).to_ascii_lowercase();
    if lower == windows || lower.starts_with(&(windows + "\\")) {
        return Err("不能安装到 Windows 系统目录".to_string());
    }
    let profile = env::var("USERPROFILE").unwrap_or_default().to_ascii_lowercase();
    if !profile.is_empty() && lower == profile {
        return Err("不能安装到用户目录根".to_string());
    }
    if !machine {
        let local = env::var("LOCALAPPDATA").unwrap_or_default().to_ascii_lowercase();
        if !local.is_empty() && (lower == local || lower == format!("{local}\\programs")) {
            return Err("不能直接安装到 LOCALAPPDATA 或其 Programs 根目录".to_string());
        }
    }
    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let staged = path.with_extension("exe.tmp");
    fs::write(&staged, bytes).map_err(|error| format!("写入临时文件失败: {error}"))?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&staged, path).map_err(|error| format!("提交程序文件失败: {error}"))
}

fn data_root_for(install_dir: &Path, machine: bool) -> PathBuf {
    if machine {
        env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| install_dir.to_path_buf())
            .join("PdxNext-Data")
    } else {
        install_dir.join("data")
    }
}

#[derive(Clone, Copy)]
enum ShortcutAction {
    Install,
    Uninstall,
}

/// Creates or refreshes only shortcuts that point at this installation.
///
/// The shortcut script matches by target path, so an older PdxNext install
/// (which uses a different executable) is never rewritten. Existing shortcuts
/// keep their arguments, working directory and other user choices; only the
/// icon and AppUserModelID are refreshed.
fn sync_shortcuts(
    exe: &Path,
    install_dir: &Path,
    machine: bool,
    action: ShortcutAction,
) -> Result<(), String> {
    let encoded = base64_utf16le(include_str!("shortcut.ps1"));
    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
        ])
        .arg(encoded)
        .env(
            "PDXNEXT_SHORTCUT_MODE",
            match action {
                ShortcutAction::Install => "install",
                ShortcutAction::Uninstall => "uninstall",
            },
        )
        .env("PDXNEXT_SHORTCUT_EXE", exe)
        .env("PDXNEXT_SHORTCUT_DIR", install_dir)
        .env("PDXNEXT_SHORTCUT_MACHINE", if machine { "1" } else { "0" })
        .env("PDXNEXT_SHORTCUT_AUMID", APP_USER_MODEL_ID)
        .env("PDXNEXT_SHORTCUT_NAME", SHORTCUT_NAME)
        .stdin(Stdio::null())
        .creation_flags(0x08000000); // CREATE_NO_WINDOW
    let output = command
        .output()
        .map_err(|error| format!("运行快捷方式脚本失败: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let detail = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "快捷方式注册失败（模式: {}）: {}",
            if machine { "每机器" } else { "每用户" },
            detail.trim()
        ))
    }
}

/// PowerShell `-EncodedCommand` expects UTF-16LE encoded as base64. Passing the
/// script this way avoids a user-writable temporary script that could be
/// swapped between writing and execution, which matters for elevated setup.
fn base64_utf16le(text: &str) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = text
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    let mut encoded = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0] as u32;
        let second = chunk.get(1).copied().unwrap_or(0) as u32;
        let third = chunk.get(2).copied().unwrap_or(0) as u32;
        let bits = (first << 16) | (second << 8) | third;
        encoded.push(TABLE[((bits >> 18) & 63) as usize] as char);
        encoded.push(TABLE[((bits >> 12) & 63) as usize] as char);
        encoded.push(if chunk.len() > 1 {
            TABLE[((bits >> 6) & 63) as usize] as char
        } else {
            '='
        });
        encoded.push(if chunk.len() > 2 {
            TABLE[(bits & 63) as usize] as char
        } else {
            '='
        });
    }
    encoded
}

fn write_uninstall_entry(
    install_dir: &Path,
    uninstaller: &Path,
    machine: bool,
) -> Result<(), String> {
    let root = uninstall_root(machine);
    let display_icon = format!("{},0", install_dir.join("pdxnext-rust.exe").display());
    for (name, value) in [
        ("DisplayName", "PdxNext-Rust".to_string()),
        ("DisplayVersion", VERSION.to_string()),
        ("InstallLocation", install_dir.display().to_string()),
        ("DisplayIcon", display_icon),
        (
            "UninstallString",
            format!("{} --uninstall{}", uninstaller.display(), if machine { " --machine" } else { "" }),
        ),
        ("AppUserModelID", APP_USER_MODEL_ID.to_string()),
        ("NoModify", "1".to_string()),
        ("NoRepair", "1".to_string()),
    ] {
        let status = Command::new("reg.exe")
            .args(["add", root, "/v", name, "/t", "REG_SZ", "/d", &value, "/f"])
            .status()
            .map_err(|error| format!("写入卸载信息失败: {error}"))?;
        if !status.success() {
            return Err(format!("reg.exe 写入卸载项 {name} 失败"));
        }
    }
    remove_legacy_uninstall_entry(install_dir, machine);
    Ok(())
}

fn remove_uninstall_entry(install_dir: &Path, machine: bool) {
    let _ = Command::new("reg.exe")
        .args(["delete", uninstall_root(machine), "/f"])
        .status();
    remove_legacy_uninstall_entry(install_dir, machine);
}

fn uninstall_root(machine: bool) -> &'static str {
    if machine {
        UNINSTALL_ROOT_MACHINE
    } else {
        UNINSTALL_ROOT_USER
    }
}

fn legacy_uninstall_root(machine: bool) -> &'static str {
    if machine {
        LEGACY_UNINSTALL_ROOT_MACHINE
    } else {
        LEGACY_UNINSTALL_ROOT_USER
    }
}

/// Earlier builds of this product registered under the bare `PdxNext` key.
/// Remove that key only when it clearly points at this installation; the old
/// WinUI product may own the same key name on other machines.
fn remove_legacy_uninstall_entry(install_dir: &Path, machine: bool) {
    let root = legacy_uninstall_root(machine);
    let owned = ["InstallLocation", "DisplayIcon", "UninstallString"]
        .iter()
        .filter_map(|name| registry_value(root, name))
        .any(|value| registry_path_matches(&value, install_dir));
    if owned {
        let _ = Command::new("reg.exe").args(["delete", root, "/f"]).status();
    }
}

fn registry_value(root: &str, name: &str) -> Option<String> {
    let output = Command::new("reg.exe")
        .args(["query", root, "/v", name])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().find(|line| line.trim_start().starts_with(name))?;
    let rest = line.trim().strip_prefix(name)?.trim_start();
    let rest = rest
        .strip_prefix("REG_SZ")
        .or_else(|| rest.strip_prefix("REG_EXPAND_SZ"))?
        .trim_start();
    Some(rest.trim_matches('"').to_string())
}

fn registry_path_matches(value: &str, install_dir: &Path) -> bool {
    let value = value.replace('/', "\\").to_ascii_lowercase();
    let install = install_dir
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    if install.is_empty() || !value.starts_with(&install) {
        return false;
    }
    value
        .as_bytes()
        .get(install.len())
        .map_or(true, |next| matches!(*next, b'\\' | b'"' | b',' | b' '))
}

fn schedule_self_delete(path: &Path) {
    let Some(parent) = path.parent() else {
        return;
    };
    let script = format!(
        "$p='{}'; for($i=0;$i -lt 40 -and (Test-Path -LiteralPath $p);$i++){{try{{[System.IO.File]::Delete($p)}}catch{{Start-Sleep -Milliseconds 100}}}}",
        ps_single(path)
    );
    let _ = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .current_dir(parent)
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .spawn();
}

fn ps_single(path: &Path) -> String {
    path.display().to_string().replace('\'', "''")
}
