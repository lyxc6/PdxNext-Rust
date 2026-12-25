//! Virtual-LAN / tunnel tool detection, direct in-launcher actions (no terminal),
//! live status retrieval, and config validation.
//!
//! Covers 5 popular virtual-LAN tools used with Paradox multiplayer:
//! - Tailscale (highest priority)
//! - WireGuard
//! - ZeroTier
//! - Radmin VPN
//! - EasyTier
//!
//! Safety boundaries:
//! - Runs standard official executables hidden (`CREATE_NO_WINDOW`), never
//!   forces users to open CMD/PowerShell.
//! - Never silently installs drivers, injects DLLs, or bypasses UAC/auth.
//!   Windows firewall rules trigger the standard Windows UAC prompt.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use serde::{Deserialize, Serialize};

use crate::contracts::{AppError, AppResult, ErrorKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TunnelToolId {
    Tailscale,
    WireGuard,
    ZeroTier,
    Radmin,
    EasyTier,
}

impl TunnelToolId {
    pub const ALL: [Self; 5] = [
        Self::Tailscale,
        Self::WireGuard,
        Self::ZeroTier,
        Self::Radmin,
        Self::EasyTier,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tailscale => "Tailscale",
            Self::WireGuard => "WireGuard",
            Self::ZeroTier => "ZeroTier",
            Self::Radmin => "Radmin VPN",
            Self::EasyTier => "EasyTier",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Tailscale => "tailscale",
            Self::WireGuard => "wireguard",
            Self::ZeroTier => "zerotier",
            Self::Radmin => "radmin",
            Self::EasyTier => "easytier",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelToolStatus {
    pub id: &'static str,
    pub tool: TunnelToolId,
    pub name: &'static str,
    pub installed: bool,
    pub priority: u8,
    pub hint: &'static str,
    pub setup_steps: &'static str,
    pub exe_path: Option<String>,
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    let mut cmd = Command::new("where");
    cmd.arg(bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let first = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())?
        .to_string();
    Some(PathBuf::from(first))
}

fn find_tool(bin: &str, standard_paths: &[&str]) -> Option<PathBuf> {
    if let Some(p) = find_in_path(bin) {
        return Some(p);
    }
    standard_paths
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

fn run_hidden(exe: &Path, args: &[&str]) -> AppResult<String> {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd
        .output()
        .map_err(|e| AppError::new(ErrorKind::Io, format!("无法执行 {}: {e}", exe.display())))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if out.status.success() {
        if stdout.is_empty() && !stderr.is_empty() {
            Ok(stderr)
        } else if stdout.is_empty() {
            Ok("执行成功（无输出）".to_string())
        } else {
            Ok(stdout)
        }
    } else {
        let msg = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("退出码 {:?}", out.status.code())
        };
        Err(AppError::new(ErrorKind::Io, msg))
    }
}

fn tailscale_exe() -> Option<PathBuf> {
    find_tool("tailscale", &[r"C:\Program Files\Tailscale\tailscale.exe"])
}

fn wireguard_exe() -> Option<PathBuf> {
    find_tool("wireguard", &[r"C:\Program Files\WireGuard\wireguard.exe"])
}

fn zerotier_exe() -> Option<PathBuf> {
    find_tool(
        "zerotier-cli",
        &[
            r"C:\Program Files (x86)\ZeroTier\One\zerotier-cli.bat",
            r"C:\Program Files\ZeroTier\One\zerotier-cli.bat",
        ],
    )
}

fn radmin_gui_exe() -> Option<PathBuf> {
    find_tool(
        "RvRvpnGui",
        &[
            r"C:\Program Files (x86)\Radmin VPN\RvRvpnGui.exe",
            r"C:\Program Files\Radmin VPN\RvRvpnGui.exe",
        ],
    )
}

fn easytier_core_exe() -> Option<PathBuf> {
    find_tool(
        "easytier-core",
        &[r"C:\Program Files\EasyTier\easytier-core.exe"],
    )
}

/// Read-only probe for commonly installed virtual-LAN tools on Windows.
pub fn detect_tunnel_tools() -> Vec<TunnelToolStatus> {
    let ts = tailscale_exe();
    let wg = wireguard_exe();
    let zt = zerotier_exe();
    let radmin = radmin_gui_exe().or_else(|| {
        let svc = PathBuf::from(r"C:\Program Files (x86)\Radmin VPN\RvControlSvc.exe");
        svc.is_file().then_some(svc)
    });
    let et = easytier_core_exe().or_else(|| {
        find_tool(
            "easytier-gui",
            &[r"C:\Program Files\EasyTier\easytier-gui.exe"],
        )
    });

    vec![
        TunnelToolStatus {
            id: "tailscale",
            tool: TunnelToolId::Tailscale,
            name: "Tailscale",
            installed: ts.is_some(),
            priority: 1,
            hint: "虚拟局域网第一优先级，配置最省心",
            setup_steps: "1. 点击下方「连接 / 登录」接入你的 Tailnet；\n2. 可直接点「读取实时状态」查看本机 100.x.x.x 地址与对端节点；\n3. 回到大厅点「刷新附近房间」，建房会自动优先使用 Tailscale 地址。",
            exe_path: ts.map(|p| p.display().to_string()),
        },
        TunnelToolStatus {
            id: "wireguard",
            tool: TunnelToolId::WireGuard,
            name: "WireGuard",
            installed: wg.is_some(),
            priority: 2,
            hint: "适合自建国内/香港中转节点",
            setup_steps: "1. 可直接「导入 .conf 校验」检查配置文件结构；\n2. 或点「保存配置模板」生成 .conf 文件后在客户端导入；\n3. 点「打开 WireGuard」激活隧道，回到大厅自动优先识别。",
            exe_path: wg.map(|p| p.display().to_string()),
        },
        TunnelToolStatus {
            id: "zerotier",
            tool: TunnelToolId::ZeroTier,
            name: "ZeroTier",
            installed: zt.is_some(),
            priority: 3,
            hint: "开源虚拟局域网，适合多地朋友组网",
            setup_steps: "1. 输入 16 位 Network ID，直接点「加入网络」；\n2. 房主在 ZeroTier 后台勾选 Auth 批准队友；\n3. 点「查看已加入网络」可实时看到网络状态与分配的 IP。",
            exe_path: zt.map(|p| p.display().to_string()),
        },
        TunnelToolStatus {
            id: "radmin",
            tool: TunnelToolId::Radmin,
            name: "Radmin VPN",
            installed: radmin.is_some(),
            priority: 4,
            hint: "Windows 常见免费虚拟局域网",
            setup_steps: "1. 点「打开 Radmin VPN」创建或加入同一网络；\n2. 若防火墙拦截大厅发现，点「放行大厅端口」（会弹一次 Windows UAC 确认）；\n3. 回到大厅即可看到 26.x.x.x 地址优先展示。",
            exe_path: radmin.map(|p| p.display().to_string()),
        },
        TunnelToolStatus {
            id: "easytier",
            tool: TunnelToolId::EasyTier,
            name: "EasyTier",
            installed: et.is_some(),
            priority: 5,
            hint: "国产开源去中心化组网，国内打洞和中继友好",
            setup_steps: "1. 填入与队友相同的网络名与密钥；\n2. 直接点「启动 EasyTier」（启动器后台无黑框托管）；\n3. 结束后点「停止 EasyTier」即可干净退出。",
            exe_path: et.map(|p| p.display().to_string()),
        },
    ]
}

// ---------------------------------------------------------------------------
// Direct in-launcher actions (no terminal required)
// ---------------------------------------------------------------------------

pub fn tailscale_status() -> AppResult<String> {
    let exe = tailscale_exe()
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "未检测到 Tailscale 安装"))?;
    run_hidden(&exe, &["status"])
}

pub fn tailscale_up() -> AppResult<String> {
    let exe = tailscale_exe()
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "未检测到 Tailscale 安装"))?;
    run_hidden(&exe, &["up"])
}

pub fn tailscale_down() -> AppResult<String> {
    let exe = tailscale_exe()
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "未检测到 Tailscale 安装"))?;
    run_hidden(&exe, &["down"])
}

pub fn open_wireguard_gui() -> AppResult<()> {
    let exe = wireguard_exe()
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "未检测到 WireGuard 安装"))?;
    Command::new(&exe)
        .spawn()
        .map_err(|e| AppError::new(ErrorKind::Io, format!("无法打开 WireGuard: {e}")))?;
    Ok(())
}

pub fn save_wireguard_template(path: &Path) -> AppResult<()> {
    std::fs::write(path, wireguard_client_template())
        .map_err(|e| AppError::new(ErrorKind::Io, format!("写入模板失败: {e}")))
}

pub fn zerotier_list_networks() -> AppResult<String> {
    let exe = zerotier_exe()
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "未检测到 ZeroTier CLI"))?;
    run_hidden(&exe, &["listnetworks"])
}

pub fn zerotier_join(network_id: &str) -> AppResult<String> {
    let normalized = validate_zerotier_network_id(network_id)
        .map_err(|msg| AppError::new(ErrorKind::InvalidData, msg))?;
    let exe = zerotier_exe()
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "未检测到 ZeroTier CLI"))?;
    run_hidden(&exe, &["join", &normalized])
}

pub fn zerotier_leave(network_id: &str) -> AppResult<String> {
    let normalized = validate_zerotier_network_id(network_id)
        .map_err(|msg| AppError::new(ErrorKind::InvalidData, msg))?;
    let exe = zerotier_exe()
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "未检测到 ZeroTier CLI"))?;
    run_hidden(&exe, &["leave", &normalized])
}

pub fn open_radmin_gui() -> AppResult<()> {
    let exe = radmin_gui_exe()
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "未检测到 Radmin VPN 客户端"))?;
    Command::new(&exe)
        .spawn()
        .map_err(|e| AppError::new(ErrorKind::Io, format!("无法打开 Radmin VPN: {e}")))?;
    Ok(())
}

/// Add Windows Firewall allow rules for the LAN Lobby ports (TCP 27888 / UDP
/// 27889) using standard Windows UAC elevation — no terminal typing required.
pub fn allow_lobby_firewall_ports() -> AppResult<String> {
    let script = r#"netsh advfirewall firewall add rule name="PdxNext LAN Lobby TCP" dir=in action=allow protocol=TCP localport=27888; netsh advfirewall firewall add rule name="PdxNext LAN Lobby UDP" dir=in action=allow protocol=UDP localport=27889"#;
    let ps_cmd = format!(
        "Start-Process -FilePath 'powershell.exe' -Verb RunAs -Wait -WindowStyle Hidden -ArgumentList '-NoProfile','-Command','{script}'"
    );
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps_cmd]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd
        .output()
        .map_err(|e| AppError::new(ErrorKind::Io, format!("无法发起防火墙放行: {e}")))?;
    if out.status.success() {
        Ok("已请求放行大厅端口（TCP 27888 / UDP 27889）".to_string())
    } else {
        Err(AppError::new(
            ErrorKind::Io,
            "防火墙放行已取消或失败（需要点击 Windows UAC 允许）",
        ))
    }
}

/// Spawn `easytier-core` headless so the launcher manages its lifecycle.
pub fn spawn_easytier(network_name: &str, secret: &str) -> AppResult<Child> {
    let exe = easytier_core_exe()
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "未检测到 easytier-core.exe"))?;
    let name = if network_name.trim().is_empty() {
        "pdx-room"
    } else {
        network_name.trim()
    };
    let key = if secret.trim().is_empty() {
        "change-me"
    } else {
        secret.trim()
    };
    let mut cmd = Command::new(&exe);
    cmd.args([
        "--network-name",
        name,
        "--network-secret",
        key,
        "-d",
        "-p",
        "tcp://public.easytier.top:11010",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn()
        .map_err(|e| AppError::new(ErrorKind::Io, format!("启动 EasyTier 失败: {e}")))
}

// ---------------------------------------------------------------------------
// Validators & templates
// ---------------------------------------------------------------------------

/// Validate a 16-character hexadecimal ZeroTier Network ID.
pub fn validate_zerotier_network_id(id: &str) -> Result<String, &'static str> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return Err("请输入 16 位 ZeroTier 网络 ID");
    }
    if trimmed.len() != 16 {
        return Err("Network ID 必须是 16 位十六进制字符");
    }
    if !trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Network ID 只能包含 0-9 和 a-f");
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Generate a valid WireGuard client `.conf` template.
pub fn wireguard_client_template() -> String {
    "[Interface]\nPrivateKey = REPLACE_WITH_YOUR_PRIVATE_KEY\nAddress = 10.66.0.2/32\nDNS = 223.5.5.5\n\n[Peer]\nPublicKey = REPLACE_WITH_SERVER_PUBLIC_KEY\nAllowedIPs = 10.66.0.0/24\nEndpoint = YOUR_RELAY_HOST:51820\nPersistentKeepalive = 25\n".to_string()
}

/// Build an EasyTier command string (used in unit tests/diagnostics).
pub fn easytier_launch_command(network_name: &str, secret: &str) -> String {
    let name = if network_name.trim().is_empty() {
        "pdx-room"
    } else {
        network_name.trim()
    };
    let key = if secret.trim().is_empty() {
        "change-me"
    } else {
        secret.trim()
    };
    format!("easytier-core --network-name {name} --network-secret {key} -d -p tcp://public.easytier.top:11010")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireGuardConfigCheck {
    pub valid: bool,
    pub has_interface: bool,
    pub has_peer: bool,
    pub peer_count: usize,
    pub endpoint: Option<String>,
    pub address: Option<String>,
    pub summary: String,
}

/// Validate basic WireGuard `.conf` structure without touching system state.
pub fn validate_wireguard_conf(text: &str) -> WireGuardConfigCheck {
    let mut has_interface = false;
    let mut peer_count = 0usize;
    let mut has_private_key = false;
    let mut endpoint: Option<String> = None;
    let mut address: Option<String> = None;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower == "[interface]" {
            has_interface = true;
        } else if lower == "[peer]" {
            peer_count += 1;
        } else if lower.starts_with("privatekey") && lower.contains('=') {
            has_private_key = true;
        } else if lower.starts_with("endpoint") && line.contains('=') {
            if let Some((_, val)) = line.split_once('=') {
                let v = val.trim();
                if !v.is_empty() {
                    endpoint = Some(v.to_string());
                }
            }
        } else if lower.starts_with("address") && line.contains('=') {
            if let Some((_, val)) = line.split_once('=') {
                let v = val.trim();
                if !v.is_empty() {
                    address = Some(v.to_string());
                }
            }
        }
    }

    let has_peer = peer_count > 0;
    let valid = has_interface && has_peer && has_private_key;
    let summary = if valid {
        match &endpoint {
            Some(ep) => format!("配置有效（{peer_count} 个节点 · Endpoint: {ep}）"),
            None => format!("配置基本有效（{peer_count} 个节点，未指定 Endpoint）"),
        }
    } else {
        let mut missing = Vec::new();
        if !has_interface {
            missing.push("[Interface]");
        }
        if !has_private_key {
            missing.push("PrivateKey");
        }
        if !has_peer {
            missing.push("[Peer]");
        }
        format!("缺少必要字段: {}", missing.join(", "))
    };

    WireGuardConfigCheck {
        valid,
        has_interface,
        has_peer,
        peer_count,
        endpoint,
        address,
        summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_wireguard_config_and_template() {
        let tpl = wireguard_client_template();
        let res = validate_wireguard_conf(&tpl);
        assert!(res.valid);
        assert_eq!(res.peer_count, 1);
        assert_eq!(res.endpoint.as_deref(), Some("YOUR_RELAY_HOST:51820"));
        assert_eq!(res.address.as_deref(), Some("10.66.0.2/32"));

        let bad = "[Interface]\nAddress = 10.0.0.2/32\n";
        let res2 = validate_wireguard_conf(bad);
        assert!(!res2.valid);
        assert!(res2.summary.contains("PrivateKey"));
        assert!(res2.summary.contains("[Peer]"));
    }

    #[test]
    fn validates_zerotier_network_id() {
        assert_eq!(
            validate_zerotier_network_id("8056C2E21C000001"),
            Ok("8056c2e21c000001".to_string())
        );
        assert!(validate_zerotier_network_id("12345").is_err());
        assert!(validate_zerotier_network_id("8056c2e21c00000z").is_err());
    }

    #[test]
    fn builds_easytier_command_with_defaults() {
        let cmd = easytier_launch_command("my-ck3", "s3cr3t");
        assert!(cmd.contains("--network-name my-ck3"));
        assert!(cmd.contains("--network-secret s3cr3t"));
    }

    #[test]
    fn detects_all_five_tool_entries() {
        let tools = detect_tunnel_tools();
        assert_eq!(tools.len(), 5);
        assert_eq!(tools[0].tool, TunnelToolId::Tailscale);
        assert_eq!(tools[4].tool, TunnelToolId::EasyTier);
    }
}
