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
#[cfg(debug_assertions)]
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

pub const FORUM_PAGE_SIZE: u32 = 20;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForumPost {
    pub post_id: i32,
    pub user_id: i32,
    pub username: String,
    pub message: String,
    pub created: String,
    pub url: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForumPage {
    pub posts: Vec<ForumPost>,
    pub count: u32,
    pub can_post: bool,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Legal,
    Acknowledge,
    List,
    CreatePlayset,
    Members,
    Download,
    Subscribe,
    Unsubscribe,
    SetEnabled,
    SetOrder,
    ForumRead,
    ForumPost,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request<'a> {
    action: Action,
    account_id: &'a str,
    session_token: &'a str,
    receipts: Vec<Receipt>,
    #[serde(flatten)]
    target: Target<'a>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    title: String,
    kind: String,
    key: String,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Target<'a> {
    pub document_key: Option<&'a str>,
    pub playset_id: i32,
    pub playset_name: Option<&'a str>,
    pub mod_id: i32,
    pub version: Option<&'a str>,
    pub enabled: Option<bool>,
    pub order: Option<&'a [i32]>,
    pub thread_id: i32,
    pub page: u32,
    pub limit: u32,
    pub message: Option<&'a str>,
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
    let executable = std::env::current_exe().map_err(|error| AppError::io("定位 PdxNext", error))?;
    let bundled = executable.with_file_name("runtime").join("paradox/ParadoxModsHost.exe");
    if bundled.is_file() {
        return Ok(bundled);
    }
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os(SDK_HOST_ENV).map(PathBuf::from) {
        if path.is_absolute() && path.is_file() {
            return Ok(path);
        }
    }
    Err(AppError::new(
        ErrorKind::NotFound,
        format!("缺少 Paradox SDK 宿主：{}", bundled.display()),
    ))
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
    fn receipt_path(&self, game: &str) -> PathBuf {
        let account = format!("{:x}", Sha256::digest(self.account_id.as_bytes()));
        self.data_root
            .join("paradox-legal")
            .join(account)
            .join(format!("{game}.json"))
    }

    fn receipts(&self, game: &str) -> AppResult<Vec<Receipt>> {
        let path = self.receipt_path(game);
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| {
                AppError::new(ErrorKind::InvalidData, "无法读取本机法律文件确认记录。")
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
            Err(e) => Err(AppError::path(&path, e)),
        }
    }

    fn record_confirmation(&self, key: &str, receipt: Receipt) -> AppResult<()> {
        let game =
            catalog_game_id(self.game_id).ok_or_else(|| AppError::unsupported("无效游戏"))?;
        if key.is_empty()
            || receipt.key != key
            || receipt.title.trim().is_empty()
            || receipt.kind.trim().is_empty()
        {
            return Err(AppError::new(
                ErrorKind::Conflict,
                "SDK 返回的文件与已阅读的版本不一致。",
            ));
        }
        let mut saved = self.receipts(game)?;
        saved.retain(|old| old.title != receipt.title);
        saved.push(receipt);
        let bytes = serde_json::to_vec(&saved)
            .map_err(|_| AppError::new(ErrorKind::InvalidData, "无法生成确认记录。"))?;
        crate::settings::atomic_write(&self.receipt_path(game), &bytes)
    }

    pub fn legal_documents(&self, confirm: Option<&str>) -> AppResult<Vec<LegalDocument>> {
        if let Some(key) = confirm {
            let receipt: Receipt = self.call(
                Action::Acknowledge,
                Target {
                    document_key: Some(key),
                    ..Default::default()
                },
            )?;
            self.record_confirmation(key, receipt).map_err(|e| {
                AppError::new(
                    e.kind,
                    format!("SDK 已返回确认结果，但本机保存失败。{}", e.message),
                )
            })?;
        }
        let docs: Vec<LegalDocument> =
            self.call(Action::Legal, Target::default()).map_err(|e| {
                if confirm.is_some() {
                    AppError::new(
                        e.kind,
                        format!(
                            "已保存确认记录，重新查询失败。请点击「重新查询」，无需再次提交。{}",
                            e.message
                        ),
                    )
                } else {
                    e
                }
            })?;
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

    pub fn create_playset(&self, name: &str) -> AppResult<i32> {
        let id: i32 = self.call(
            Action::CreatePlayset,
            Target { playset_name: Some(name), ..Target::default() },
        )?;
        if !self.playsets()?.iter().any(|set| set.id == id && set.name == name) {
            return Err(AppError::new(ErrorKind::Conflict, "未能在云端确认新建播放集，请刷新列表"));
        }
        Ok(id)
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
        let forum = matches!(action, Action::ForumRead | Action::ForumPost);
        if !legal && !forum && !matches!(action, Action::List | Action::CreatePlayset) && target.playset_id <= 0 {
            return Err(AppError::new(ErrorKind::InvalidData, "必须指定云端播放集"));
        }
        let root = if legal || forum || matches!(action, Action::List | Action::Members | Action::CreatePlayset) {
            let root = super::host::probe_directory(self.data_root)?;
            root.join("state")
        } else {
            self.staging_root(game, target.playset_id)?
        };
        let request = Request {
            receipts: self.receipts(game)?,
            action,
            account_id: self.account_id,
            session_token: self.session_token,
            target,
        };
        run(&host, game, &root, &request)
    }

    pub fn staging_root(&self, game: &str, playset: i32) -> AppResult<PathBuf> {
        if !self.data_root.is_absolute() || catalog_game_id(game) != Some(game) || playset <= 0 {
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
        Some("forum_post_forbidden") => AppError::new(ErrorKind::Permission, "此账号当前没有论坛发帖权限"),
        Some("not_found") => AppError::new(ErrorKind::NotFound, "SDK 未找到目标播放集、Mod 或版本"),
        Some("cloud_list_unavailable") => AppError::new(ErrorKind::Network, "无法读取云端播放集，请刷新重试"),
        Some("playset_creation_unconfirmed") => AppError::new(ErrorKind::Conflict, "未能确认云端播放集已创建，请先刷新列表"),
        Some("installed_content_unconfirmed") => AppError::new(ErrorKind::NotFound, "SDK 未确认 Mod 文件和版本"),
        Some("playset_changed") => {
            AppError::new(ErrorKind::Conflict, "云端播放集已改变，请重新读取")
        }
        Some("disk_full") => AppError::new(ErrorKind::Io, "SDK 下载磁盘空间不足"),
        Some("timeout") => AppError::new(ErrorKind::Network, "SDK 请求超时，请重新核对状态"),
        _ => AppError::new(ErrorKind::Io, "SDK 未确认操作结果，请重新核对状态"),
    })
}

#[cfg(test)]
mod legal_tests {
    use super::*;

    #[test]
    fn explicit_receipts_survive_restart_and_are_scoped_to_game_and_account() {
        let root = std::env::temp_dir().join(format!(
            "pdx-legal-{}-{}",
            std::process::id(),
            crate::store::now_ms()
        ));
        let sdk = Sdk {
            data_root: &root,
            game_id: "cities_skylines_2",
            account_id: "example-user",
            session_token: "never-persist-this",
        };
        let receipt = |key: &str| Receipt {
            title: "eula".into(),
            kind: "eula".into(),
            key: key.into(),
        };
        assert!(sdk.record_confirmation("old", receipt("changed")).is_err());
        assert!(!root.exists());
        sdk.record_confirmation("old", receipt("old")).unwrap();
        let restarted = Sdk { ..sdk };
        assert_eq!(restarted.receipts(sdk.game_id).unwrap()[0].key, "old");
        assert!(restarted.receipts("ck3").unwrap().is_empty());
        let other = Sdk {
            account_id: "other",
            ..sdk
        };
        assert!(other.receipts(sdk.game_id).unwrap().is_empty());
        restarted
            .record_confirmation("new", receipt("new"))
            .unwrap();
        let saved = restarted.receipts(sdk.game_id).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].key, "new");
        let raw = fs::read_to_string(sdk.receipt_path(sdk.game_id)).unwrap();
        assert!(!raw.contains(sdk.session_token) && !raw.contains(sdk.account_id));
        fs::remove_dir_all(root).unwrap();
    }
}
