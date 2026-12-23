//! Authenticated calls to the opt-in local SDK host. Credentials travel
//! through a pipe and are never placed in command arguments or saved here.

use super::catalog_game_id;
use crate::contracts::{AppError, AppResult, ErrorKind};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const MAX_REPLY: u64 = 2 * 1024 * 1024;
pub const LEGAL_PENDING: &str = "请先查看 Paradox 法律文件，确认后刷新云端播放集。";
const SDK_HOST_ENV: &str = "PDXNEXT_PARADOX_SDK_HOST";

pub struct Sdk<'a> {
    pub data_root: &'a Path,
    pub game_id: &'a str,
    pub account_id: &'a str,
    pub session_token: &'a str,
}

#[derive(Debug, Deserialize)]
pub struct CloudPlayset {
    pub id: i32,
    pub name: String,
    pub count: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct CloudMod {
    pub id: i32,
    pub enabled: bool,
    pub version: Option<String>,
    pub order: i32,
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct StagedMod {
    pub path: PathBuf,
    pub version: String,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Legal,
    Acknowledge,
    List,
    Members,
    Download,
    Subscribe,
    Unsubscribe,
    SetEnabled,
    SetOrder,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request<'a> {
    action: Action,
    account_id: &'a str,
    session_token: &'a str,
    #[serde(flatten)]
    target: Target<'a>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Target<'a> {
    pub document_key: Option<&'a str>,
    pub playset_id: i32,
    pub mod_id: i32,
    pub version: Option<&'a str>,
    pub enabled: Option<bool>,
    pub order: Option<&'a [i32]>,
}

#[derive(Deserialize)]
struct Response<T> {
    ok: bool,
    data: Option<T>,
    error: Option<String>,
}

pub fn host_available() -> bool {
    configured_host().is_ok()
}

fn configured_host() -> AppResult<PathBuf> {
    let path = std::env::var_os(SDK_HOST_ENV).map(PathBuf::from);
    path.filter(|path| path.is_absolute() && path.is_file())
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "未配置可用的 Paradox SDK 宿主"))
}

#[derive(Clone, Deserialize)]
pub struct LegalDocument {
    pub key: String,
    pub title: String,
    pub kind: String,
    pub language: String,
    pub text: String,
    pub url: String,
}

impl Sdk<'_> {
    pub fn legal_documents(&self, confirm: Option<&str>) -> AppResult<Vec<LegalDocument>> {
        if let Some(key) = confirm {
            let _: bool = self.call(
                Action::Acknowledge,
                Target {
                    document_key: Some(key),
                    ..Default::default()
                },
            )?;
        }
        // A new SDK process verifies the server state without the local viewed cache.
        let docs: Vec<LegalDocument> = self.call(Action::Legal, Target::default())?;
        if docs.iter().any(|d| Some(d.key.as_str()) == confirm) {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "官方仍返回该文件，请稍后刷新核对。",
            ));
        }
        Ok(docs)
    }
    pub fn playsets(&self) -> AppResult<Vec<CloudPlayset>> {
        self.call(Action::List, Target::default())
    }

    pub fn members(&self, playset_id: i32) -> AppResult<Vec<CloudMod>> {
        self.call(
            Action::Members,
            Target {
                playset_id,
                ..Target::default()
            },
        )
    }

    pub fn call<T: DeserializeOwned>(&self, action: Action, target: Target<'_>) -> AppResult<T> {
        let host = configured_host()?;
        let game = catalog_game_id(self.game_id)
            .ok_or_else(|| AppError::unsupported("此游戏没有 Paradox Mods 目录"))?;
        let legal = matches!(action, Action::Legal | Action::Acknowledge);
        if !legal && !matches!(action, Action::List) && target.playset_id <= 1 {
            return Err(AppError::new(ErrorKind::InvalidData, "必须指定云端播放集"));
        }
        let root = if legal || matches!(action, Action::List | Action::Members) {
            let root = super::host::probe_directory(self.data_root)?;
            root.join("state")
        } else {
            self.staging_root(game, target.playset_id)?
        };
        let request = Request {
            action,
            account_id: self.account_id,
            session_token: self.session_token,
            target,
        };
        run(&host, game, &root, &request)
    }

    pub fn staging_root(&self, game: &str, playset: i32) -> AppResult<PathBuf> {
        if !self.data_root.is_absolute() || catalog_game_id(game) != Some(game) || playset <= 1 {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "SDK 下载目录目标无效",
            ));
        }
        let account = format!("{:x}", Sha256::digest(self.account_id.as_bytes()));
        Ok(self
            .data_root
            .join("paradox-sdk-staging")
            .join(account)
            .join(game)
            .join(playset.to_string()))
    }

    pub fn validate_stage(&self, playset: i32, staged: StagedMod) -> AppResult<StagedMod> {
        let game =
            catalog_game_id(self.game_id).ok_or_else(|| AppError::unsupported("无效的游戏目录"))?;
        let root = self.staging_root(game, playset)?;
        let root = fs::canonicalize(&root).map_err(|error| AppError::path(&root, error))?;
        let path =
            fs::canonicalize(&staged.path).map_err(|error| AppError::path(&staged.path, error))?;
        if path == root || !path.starts_with(&root) || !path.is_dir() {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "SDK 返回的文件路径不在下载目录内",
            ));
        }
        if fs::read_dir(&path)
            .map_err(|error| AppError::path(&path, error))?
            .next()
            .is_none()
        {
            return Err(AppError::new(
                ErrorKind::NotFound,
                "SDK 未返回实际下载的内容",
            ));
        }
        Ok(StagedMod {
            path,
            version: staged.version,
        })
    }
}

fn run<T: DeserializeOwned>(
    host: &Path,
    game: &str,
    root: &Path,
    request: &Request<'_>,
) -> AppResult<T> {
    let mut body = serde_json::to_vec(request)
        .map_err(|_| AppError::new(ErrorKind::InvalidData, "无法生成 SDK 请求"))?;
    let mut command = Command::new(host);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .arg("--rpc")
        .arg(game)
        .arg(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| {
            body.fill(0);
            AppError::new(ErrorKind::Io, "无法启动 Paradox SDK 宿主")
        })?;
    let mut input = child.stdin.take().expect("piped stdin");
    let output = child.stdout.take().expect("piped stdout");
    let (sent, sent_result) = std::sync::mpsc::sync_channel(1);
    let (received, receive_result) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let result = input.write_all(&body);
        body.fill(0);
        drop(input);
        let _ = sent.send(result);
    });
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = output
            .take(MAX_REPLY + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = received.send(result);
    });
    let start = Instant::now();
    let timeout = if matches!(
        request.action,
        Action::List | Action::Members | Action::Legal | Action::Acknowledge
    ) {
        Duration::from_secs(55)
    } else {
        Duration::from_secs(300)
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AppError::new(
                    ErrorKind::Network,
                    "SDK 请求未确认，重试前需重新读取状态",
                ));
            }
        }
    };
    if !status.success()
        || !sent_result
            .recv_timeout(Duration::from_secs(1))
            .is_ok_and(|result| result.is_ok())
    {
        return Err(AppError::new(ErrorKind::Io, "SDK 宿主退出，请重新核对状态"));
    }
    let bytes = receive_result
        .recv_timeout(Duration::from_secs(1))
        .ok()
        .and_then(Result::ok)
        .filter(|bytes| bytes.len() as u64 <= MAX_REPLY)
        .ok_or_else(|| AppError::new(ErrorKind::Io, "SDK 响应不完整"))?;
    let reply: Response<T> = serde_json::from_slice(&bytes)
        .map_err(|_| AppError::new(ErrorKind::InvalidData, "SDK 响应格式不正确"))?;
    if reply.ok {
        return reply
            .data
            .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "SDK 缺少读回数据"));
    }
    Err(match reply.error.as_deref() {
        Some("legal_documents_pending") => AppError::new(ErrorKind::Permission, LEGAL_PENDING),
        Some("document_changed") => AppError::new(ErrorKind::Conflict, "文件已更新，请重新阅读。"),
        Some("account_unverified") => {
            AppError::new(ErrorKind::Permission, "Paradox 账号未通过 SDK 校验")
        }
        Some("forbidden") => AppError::new(ErrorKind::Permission, "Paradox SDK 拒绝访问"),
        Some("not_found") => AppError::new(ErrorKind::NotFound, "SDK 未找到目标播放集、Mod 或版本"),
        Some("playset_changed") => {
            AppError::new(ErrorKind::Conflict, "云端播放集已改变，请重新读取")
        }
        Some("disk_full") => AppError::new(ErrorKind::Io, "SDK 下载磁盘空间不足"),
        Some("timeout") => AppError::new(ErrorKind::Network, "SDK 请求超时，请重新核对状态"),
        _ => AppError::new(ErrorKind::Io, "SDK 未确认操作结果，请重新核对状态"),
    })
}
