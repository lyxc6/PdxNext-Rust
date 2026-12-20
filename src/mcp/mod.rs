//! Local stdio MCP service and client configuration helpers.
//!
//! The helper process (`pdxnext-mcp`) is a separate binary that never loads
//! GPUI. It speaks newline-delimited JSON-RPC on stdin/stdout and audits calls
//! through the unified MCP store when the entry point supplies it, falling
//! back to `<data_root>/mcp-calls.jsonl` only before migration. Secrets are
//! represented only by their SHA-256 digest.

pub mod keys;
use crate::contracts::{AppError, AppResult, ErrorKind, McpCallRecord, McpStatus};
use crate::settings::{AppSettings, SettingsStore};
use crate::store::{CallRecord, McpRepo};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const SERVER_NAME: &str = "pdxnext";
/// Meta tool every authorized client may call. It exposes only the caller's own
/// capabilities and never reads business data.
pub const DESCRIBE_TOOL: &str = "mcp_describe_capabilities";

#[derive(Clone, Debug)]
pub struct RequestContext {
    pub data_root: PathBuf,
    pub enabled: bool,
    pub token_valid: bool,
    /// Whether the client supplied an access key at all.
    pub key_supplied: bool,
    pub read_allowed: bool,
    pub write_allowed: bool,
    /// Capabilities granted to the calling client.
    pub capabilities: Vec<keys::Capability>,
    /// Label of the client key that authenticated the request.
    pub key_label: Option<String>,
    /// Stable id of the authenticated client key, when one was used.
    pub key_id: Option<String>,
}

/// Seconds since the Unix epoch, used for expiry checks and audit stamps.
pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}

pub fn hash_key(key: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(key.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn generate_access_key() -> AppResult<String> {
    let mut entropy = [0_u8; 16];
    fill_random(&mut entropy).map_err(|error| AppError::io("生成访问密钥", error))?;
    let mut key = String::from("pdxmcp_");
    for byte in entropy {
        use std::fmt::Write as _;
        let _ = write!(key, "{byte:02x}");
    }
    Ok(key)
}

#[cfg(windows)]
fn fill_random(output: &mut [u8; 16]) -> std::io::Result<()> {
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(algorithm: *mut std::ffi::c_void, buffer: *mut u8, length: u32, flags: u32) -> i32;
    }

    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 2;
    // The buffer remains writable for the entire call and the null algorithm
    // selects the Windows system RNG with BCRYPT_USE_SYSTEM_PREFERRED_RNG.
    let result = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            output.as_mut_ptr(),
            output.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::other(format!("BCryptGenRandom: {result:#010x}")))
    }
}

#[cfg(not(windows))]
fn fill_random(output: &mut [u8; 16]) -> std::io::Result<()> {
    use std::io::Read as _;
    fs::File::open("/dev/urandom")?.read_exact(output)
}

/// Creates a one-time access key. Only its digest is persisted.
pub fn rotate_access_key(store: &SettingsStore, label: &str) -> AppResult<(String, AppSettings)> {
    let key = generate_access_key()?;
    let updated = store.update(|settings| {
        settings.mcp_access_key_sha256 = Some(hash_key(&key));
        settings.mcp_key_label = Some(label.to_string());
        settings.mcp_enabled = true;
    })?;
    Ok((key, updated))
}

pub fn revoke_access_key(store: &SettingsStore) -> AppResult<AppSettings> {
    store.update(|settings| {
        settings.mcp_access_key_sha256 = None;
        settings.mcp_key_label = None;
        settings.mcp_read_write_enabled = false;
    })
}

pub fn verify_access_key(settings: &AppSettings, token: Option<&str>) -> bool {
    match (settings.mcp_access_key_sha256.as_deref(), token) {
        (Some(expected), Some(token)) if !token.is_empty() => {
            hash_key(token).eq_ignore_ascii_case(expected)
        }
        _ => false,
    }
}

pub fn authorize(
    settings: &AppSettings,
    token: Option<&str>,
    enabled_flag: bool,
) -> RequestContext {
    authorize_with_grant(settings, token, enabled_flag, None)
}

/// Resolves the client key from the per-client key store and grants exactly
/// the capabilities that key carries.
pub fn authorize_with_store(
    settings: &AppSettings,
    token: Option<&str>,
    enabled_flag: bool,
    data_root: &Path,
) -> RequestContext {
    let grant = token.and_then(|value| keys::authenticate(data_root, value));
    authorize_with_grant(settings, token, enabled_flag, grant)
}

/// Resolves the client key from the unified store and grants exactly the
/// capabilities that key carries.
pub fn authorize_with_repo(
    settings: &AppSettings,
    token: Option<&str>,
    enabled_flag: bool,
    repo: &McpRepo,
) -> RequestContext {
    let authenticated = token.and_then(|value| keys::authenticate_in_repo(repo, value));
    let grant = authenticated.as_ref().map(|(_, grant)| grant.clone());
    let mut context = authorize_with_grant(settings, token, enabled_flag, grant);
    context.key_id = authenticated.map(|(id, _)| id);
    context
}

fn authorize_with_grant(
    settings: &AppSettings,
    token: Option<&str>,
    enabled_flag: bool,
    grant: Option<keys::KeyGrant>,
) -> RequestContext {
    let enabled = settings.mcp_enabled && enabled_flag;
    let legacy_valid = verify_access_key(settings, token);
    let token_valid = legacy_valid || grant.is_some();
    let key_supplied = token.is_some();
    let mut capabilities = Vec::new();
    let mut key_label = None;
    if let Some(grant) = grant {
        capabilities = grant.capabilities;
        key_label = Some(grant.label);
    } else if legacy_valid {
        capabilities = read_capabilities();
        key_label = Some(
            settings
                .mcp_key_label
                .clone()
                .unwrap_or_else(|| "旧版密钥".to_string()),
        );
    } else if token.is_none() && settings.mcp_legacy_read_only {
        capabilities = read_capabilities();
    }
    if !settings.mcp_read_write_enabled {
        capabilities.retain(|capability| !capability.writes());
    } else if legacy_valid {
        for capability in write_capabilities() {
            if !capabilities.contains(&capability) {
                capabilities.push(capability);
            }
        }
    }
    let read_allowed = enabled && !capabilities.is_empty();
    let write_allowed = enabled && capabilities.iter().any(|capability| capability.writes());
    RequestContext {
        data_root: PathBuf::new(),
        enabled,
        token_valid,
        key_supplied,
        read_allowed,
        write_allowed,
        capabilities,
        key_label,
        key_id: None,
    }
}

/// Read-only capabilities. A keyless client gets exactly this set.
pub fn read_capabilities() -> Vec<keys::Capability> {
    vec![
        keys::Capability::BrowseGames,
        keys::Capability::ReadPlaysets,
        keys::Capability::ReadSettings,
        keys::Capability::ReadDraft,
        keys::Capability::ReadWorkshop,
        keys::Capability::ReadBackups,
        keys::Capability::ReadMcpStatus,
    ]
}

/// Capabilities that change state on disk.
pub fn write_capabilities() -> Vec<keys::Capability> {
    vec![
        keys::Capability::WritePlaysets,
        keys::Capability::WriteSettings,
        keys::Capability::WriteDraft,
        keys::Capability::WriteWorkshop,
        keys::Capability::WriteBackups,
    ]
}

/// Capabilities the request may use right now. A context whose `write_allowed`
/// was granted explicitly (the legacy single-key path and callers that set the
/// flag directly) gets every write capability; a per-key grant that already
/// carries a write capability keeps exactly its own set.
fn effective_capabilities(ctx: &RequestContext) -> Vec<keys::Capability> {
    let mut capabilities = ctx.capabilities.clone();
    if ctx.write_allowed && !capabilities.iter().any(|capability| capability.writes()) {
        capabilities.extend(write_capabilities());
    }
    capabilities
}

pub fn status(store: &SettingsStore) -> McpStatus {
    let settings = store.load();
    let store_path = store.path();
    let data_root = store_path.parent().unwrap_or(Path::new("."));
    let calls = read_recent_calls(data_root, 20);
    let client_keys = keys::list_access_keys(data_root).unwrap_or_default();
    McpStatus {
        running: settings.mcp_enabled,
        listen: "stdio · pdxnext-mcp.exe".to_string(),
        key_configured: settings.mcp_access_key_sha256.is_some() || !client_keys.is_empty(),
        read_write_enabled: settings.mcp_read_write_enabled,
        recent_calls: calls,
    }
}

pub fn read_recent_calls(data_root: &Path, limit: usize) -> Vec<McpCallRecord> {
    let path = data_root.join("mcp-calls.jsonl");
    let Ok((text, _)) = crate::diagnostics::read_log_tail(&path, 256 * 1024) else {
        return Vec::new();
    };
    let mut records: Vec<McpCallRecord> = text
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<McpCallRecord>(line).ok())
        .take(limit)
        .map(|mut record| {
            record.tool = crate::diagnostics::redact_text(&record.tool, &[]);
            record.detail = crate::diagnostics::redact_text(&record.detail, &[]);
            record
        })
        .collect();
    records.reverse();
    records
}

/// Who made the call: the key label, an unrecognized supplied key, or the
/// keyless compatibility client.
fn call_actor(ctx: &RequestContext) -> String {
    match (&ctx.key_label, ctx.key_supplied) {
        (Some(label), _) => label
            .chars()
            .filter(|character| !character.is_control() && *character != '[' && *character != ']')
            .take(64)
            .collect(),
        (None, true) => "未识别密钥".to_string(),
        (None, false) => "兼容模式".to_string(),
    }
}

fn append_call(data_root: &Path, tool: &str, ok: bool, detail: &str, actor: &str) {
    if data_root.as_os_str().is_empty() {
        return;
    }
    let path = data_root.join("mcp-calls.jsonl");
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let detail = crate::diagnostics::redact_text(&format!("[{actor}] {detail}"), &[]);
    let record = McpCallRecord {
        at: now_unix().to_string(),
        tool: tool.chars().take(80).collect(),
        ok,
        detail: detail.chars().take(300).collect(),
    };
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        if let Ok(line) = serde_json::to_string(&record) {
            let _ = file.write_all(format!("{line}\n").as_bytes());
        }
    }
}

/// Number of MCP calls retained in the unified store.
pub const CALL_HISTORY_CAPACITY: usize = 10_000;

/// Append one call to the unified store and trim old rows in the same
/// transaction.
pub fn append_call_to_repo(
    repo: &McpRepo,
    tool: &str,
    ok: bool,
    detail: &str,
    actor: &str,
    key_id: Option<&str>,
    permission_mode: &str,
    duration_ms: i64,
) -> AppResult<()> {
    let detail = crate::diagnostics::redact_text(&format!("[{actor}] {detail}"), &[]);
    let record = CallRecord {
        id: 0,
        started_at: crate::store::now_ms(),
        duration_ms: duration_ms.max(0),
        tool_name: tool.chars().take(80).collect(),
        outcome: if ok { "success" } else { "error" }.to_string(),
        error_code: (!ok).then(|| detail.chars().take(300).collect()),
        permission_mode: permission_mode.to_string(),
        key_id: key_id.map(str::to_owned),
    };
    repo.record_call(&record, CALL_HISTORY_CAPACITY)?;
    Ok(())
}

/// Recent calls from the unified store in the page's display shape.
pub fn read_recent_calls_from_repo(repo: &McpRepo, limit: usize) -> AppResult<Vec<McpCallRecord>> {
    let mut calls: Vec<McpCallRecord> = repo
        .recent_calls(limit)?
        .into_iter()
        .map(|record| {
            let actor = record
                .key_id
                .as_deref()
                .map(|id| format!("密钥 {id}"))
                .unwrap_or_else(|| record.permission_mode.clone());
            let detail = record
                .error_code
                .as_deref()
                .unwrap_or(if record.outcome == "success" {
                    "ok"
                } else {
                    record.outcome.as_str()
                });
            McpCallRecord {
                at: (record.started_at.max(0) as u64 / 1000).to_string(),
                tool: crate::diagnostics::redact_text(&record.tool_name, &[]),
                ok: record.outcome == "success",
                detail: crate::diagnostics::redact_text(
                    &format!("[{actor}] {detail}"),
                    &[],
                ),
            }
        })
        .collect();
    calls.reverse();
    Ok(calls)
}

fn permission_mode(ctx: &RequestContext) -> &'static str {
    if ctx.key_id.is_some() {
        "per-key"
    } else if ctx.key_label.is_some() {
        "legacy"
    } else if ctx.key_supplied {
        "unrecognized"
    } else {
        "keyless"
    }
}

fn record_audit(
    ctx: &RequestContext,
    repo: Option<&McpRepo>,
    tool: &str,
    ok: bool,
    detail: &str,
) {
    let actor = call_actor(ctx);
    if let Some(repo) = repo {
        if let Err(error) = append_call_to_repo(
            repo,
            tool,
            ok,
            detail,
            &actor,
            ctx.key_id.as_deref(),
            permission_mode(ctx),
            0,
        ) {
            eprintln!("MCP audit write failed: {error}");
        }
    } else {
        append_call(&ctx.data_root, tool, ok, detail, &actor);
    }
}

pub fn client_config_template(client: &str, program_path: &Path, data_root: &Path) -> String {
    client_config(client, program_path, data_root, true)
}

pub fn client_config(client: &str, program_path: &Path, data_root: &Path, with_key: bool) -> String {
    let command = program_path.to_string_lossy();
    let root = data_root.to_string_lossy();
    let mut args = vec!["--data-root", root.as_ref()];
    if with_key {
        args.extend(["--legacy-read-only", "false"]);
    } else {
        // An explicit empty token also blocks an inherited client key.
        args.push("--access-key=");
    }
    let client = client.to_ascii_lowercase();
    if client == "codex" {
        let mut output = format!(
            "[mcp_servers.pdxnext]\ncommand = {}\nargs = {}\n",
            json!(command),
            json!(args),
        );
        if with_key {
            output.push_str("\n[mcp_servers.pdxnext.env]\nPDXNEXT_MCP_ACCESS_KEY = \"<paste-pdxnext-access-key>\"\n");
        }
        return output;
    }
    let mut server = json!({"command": command, "args": args});
    if with_key {
        server["env"] = json!({"PDXNEXT_MCP_ACCESS_KEY": "<paste-pdxnext-access-key>"});
    }
    let config = match client.as_str() {
        "vscode" | "vs code" => {
            server["type"] = json!("stdio");
            json!({"servers": {"pdxnext": server}})
        }
        "zcode" => json!({"mcp": {"servers": {"pdxnext": server}}}),
        _ => json!({"mcpServers": {"pdxnext": server}}),
    };
    format!("{config:#}\n")
}

pub fn format_call_time(value: &str) -> String {
    let Ok(seconds) = value.parse::<u64>() else {
        return "—".to_owned();
    };
    if seconds > 253_402_300_799 {
        return "—".to_owned();
    }
    let mut days = seconds / 86_400;
    let mut year = 1970;
    let leap = |year| year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    loop {
        let days_in_year = if leap(year) { 366 } else { 365 };
        if days < days_in_year {
            break;
        }
        days -= days_in_year;
        year += 1;
    }
    let mut month = 1;
    for length in [31, if leap(year) { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    let day = days + 1;
    let hour = seconds / 3_600 % 24;
    let minute = seconds / 60 % 60;
    let second = seconds % 60;
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

pub fn supported_clients() -> [&'static str; 6] {
    [
        "Claude Desktop",
        "Claude Code",
        "Codex",
        "Cursor",
        "VS Code",
        "ZCode",
    ]
}

/// Every tool the service exposes, with the capability that authorizes it.
fn tool_definitions() -> Vec<(&'static str, keys::Capability, &'static str, Value)> {
    vec![
        (
            "list_games",
            keys::Capability::BrowseGames,
            "列出发现的游戏与能力",
            json!({"type":"object","properties":{}}),
        ),
        (
            "list_mods",
            keys::Capability::BrowseGames,
            "列出指定游戏的本地 Mod 库",
            json!({"type":"object","properties":{"game_id":{"type":"string"},"search":{"type":"string"}},"required":["game_id"]}),
        ),
        (
            "get_playsets_page",
            keys::Capability::ReadPlaysets,
            "读取播放集列表",
            json!({"type":"object","properties":{"game_id":{"type":"string"}}}),
        ),
        (
            "get_play_set_detail",
            keys::Capability::ReadPlaysets,
            "读取播放集详情",
            json!({"type":"object","properties":{"id":{"type":"string"}},"required":["id"]}),
        ),
        (
            "get_settings_page",
            keys::Capability::ReadSettings,
            "读取脱敏设置",
            json!({"type":"object","properties":{}}),
        ),
        (
            "get_mcp_status",
            keys::Capability::ReadMcpStatus,
            "读取 MCP 状态和最近调用",
            json!({"type":"object","properties":{}}),
        ),
        (
            "get_upload_draft",
            keys::Capability::ReadDraft,
            "读取上传草稿",
            json!({"type":"object","properties":{}}),
        ),
        (
            "get_workshop_subscription",
            keys::Capability::ReadWorkshop,
            "读取订阅记录",
            json!({"type":"object","properties":{}}),
        ),
        (
            "get_save_backups",
            keys::Capability::ReadBackups,
            "读取存档备份清单",
            json!({"type":"object","properties":{}}),
        ),
        (
            "set_setting",
            keys::Capability::WriteSettings,
            "修改白名单设置字段",
            json!({"type":"object","properties":{"key":{"type":"string"},"value":{},"expected_key":{"type":"string"}},"required":["key","value"]}),
        ),
        (
            "create_play_set",
            keys::Capability::WritePlaysets,
            "创建播放集",
            json!({"type":"object","properties":{"game_id":{"type":"string"},"name":{"type":"string"}},"required":["game_id","name"]}),
        ),
        (
            "rename_play_set",
            keys::Capability::WritePlaysets,
            "重命名播放集",
            json!({"type":"object","properties":{"id":{"type":"string"},"name":{"type":"string"}},"required":["id","name"]}),
        ),
        (
            "delete_play_set",
            keys::Capability::WritePlaysets,
            "删除播放集",
            json!({"type":"object","properties":{"id":{"type":"string"}},"required":["id"]}),
        ),
        (
            "set_active_play_set",
            keys::Capability::WritePlaysets,
            "激活播放集并写游戏加载文件",
            json!({"type":"object","properties":{"id":{"type":"string"},"game_id":{"type":"string"}},"required":["id"]}),
        ),
        (
            "set_mod_enabled",
            keys::Capability::WritePlaysets,
            "启停播放集中的 Mod",
            json!({"type":"object","properties":{"id":{"type":"string"},"mod_id":{"type":"string"},"enabled":{"type":"boolean"}},"required":["id","mod_id","enabled"]}),
        ),
        (
            "set_mod_order",
            keys::Capability::WritePlaysets,
            "设置播放集中的 Mod 顺序",
            json!({"type":"object","properties":{"id":{"type":"string"},"mod_ids":{"type":"array","items":{"type":"string"}}},"required":["id","mod_ids"]}),
        ),
        (
            "set_dlc_enabled",
            keys::Capability::WritePlaysets,
            "启停播放集中的 DLC",
            json!({"type":"object","properties":{"id":{"type":"string"},"dlc_id":{"type":"string"},"enabled":{"type":"boolean"}},"required":["id","dlc_id","enabled"]}),
        ),
        (
            "save_upload_draft",
            keys::Capability::WriteDraft,
            "保存 Mod 上传草稿",
            json!({"type":"object","properties":{"draft":{}},"required":["draft"]}),
        ),
        (
            "clear_upload_draft",
            keys::Capability::WriteDraft,
            "清除 Mod 上传草稿",
            json!({"type":"object","properties":{}}),
        ),
        (
            "subscribe_workshop_item",
            keys::Capability::WriteWorkshop,
            "订阅创意工坊条目",
            json!({"type":"object","properties":{"app_id":{"type":"integer"},"item_id":{"type":"integer"}},"required":["app_id","item_id"]}),
        ),
        (
            "unsubscribe_workshop_item",
            keys::Capability::WriteWorkshop,
            "取消订阅创意工坊条目",
            json!({"type":"object","properties":{"app_id":{"type":"integer"},"item_id":{"type":"integer"}},"required":["app_id","item_id"]}),
        ),
        (
            "create_save_backup",
            keys::Capability::WriteBackups,
            "创建存档备份",
            json!({"type":"object","properties":{"game_id":{"type":"string"},"save_id":{"type":"string"}},"required":["game_id","save_id"]}),
        ),
        (
            "restore_save_backup",
            keys::Capability::WriteBackups,
            "恢复存档为副本",
            json!({"type":"object","properties":{"backup_id":{"type":"string"}},"required":["backup_id"]}),
        ),
        (
            "delete_save_backup",
            keys::Capability::WriteBackups,
            "删除存档备份",
            json!({"type":"object","properties":{"backup_id":{"type":"string"}},"required":["backup_id"]}),
        ),
    ]
}

/// Tool list visible to a client with the given capabilities.
fn tools_for(capabilities: &[keys::Capability]) -> Vec<Value> {
    let mut tools: Vec<Value> = tool_definitions()
        .into_iter()
        .filter(|(_, capability, _, _)| capabilities.contains(capability))
        .map(|(name, _, description, schema)| tool(name, description, schema))
        .collect();
    if !capabilities.is_empty() {
        tools.push(tool(
            DESCRIBE_TOOL,
            "列出当前密钥的能力、可用工具与写入模式。",
            json!({"type": "object", "properties": {}}),
        ));
    }
    tools
}

fn tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({"name": name, "description": description, "inputSchema": input_schema})
}

pub fn handle_request(ctx: &RequestContext, request: &Value) -> Option<Value> {
    handle_request_with_repo(ctx, request, None)
}

/// Handle one MCP request, using the unified store for audit history when a
/// repository is supplied by the process entry point.
pub fn handle_request_with_repo(
    ctx: &RequestContext,
    request: &Value,
    repo: Option<&McpRepo>,
) -> Option<Value> {
    let id = request.get("id").cloned();
    let method = request.get("method").and_then(Value::as_str).unwrap_or("");
    if id.is_none() {
        return None;
    }
    let id = id.unwrap();
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": SERVER_NAME, "version": crate::updates::CURRENT_VERSION}
        })),
        "ping" => Ok(json!({})),
        "tools/list" => {
            if !ctx.enabled {
                record_audit(ctx, repo, "tools/list", false, "MCP disabled");
                Ok(json!({"tools": []}))
            } else if !ctx.read_allowed {
                record_audit(
                    ctx,
                    repo,
                    "tools/list",
                    false,
                    "unauthorized access",
                );
                Ok(json!({"tools": []}))
            } else {
                Ok(json!({"tools": tools_for(&effective_capabilities(ctx))}))
            }
        }
        "tools/call" => call_tool(ctx, request, repo),
        _ => Err((-32601, "Method not found".to_owned())),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err((code, message)) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
        }
    })
}

fn call_tool(
    ctx: &RequestContext,
    request: &Value,
    repo: Option<&McpRepo>,
) -> Result<Value, (i32, String)> {
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let audit_name = if name == DESCRIBE_TOOL
        || tool_definitions()
            .iter()
            .any(|(tool_name, _, _, _)| *tool_name == name)
    {
        name
    } else {
        "unknown_tool"
    };
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !ctx.enabled {
        record_audit(ctx, repo, audit_name, false, "MCP disabled");
        return Ok(tool_error("MCP 服务已禁用"));
    }
    if !ctx.read_allowed {
        record_audit(ctx, repo, audit_name, false, "unauthorized access");
        return Ok(tool_error("需要有效的 MCP 访问密钥"));
    }
    let capabilities = effective_capabilities(ctx);
    if name == DESCRIBE_TOOL {
        let tools: Vec<&'static str> = tool_definitions()
            .into_iter()
            .filter(|(_, capability, _, _)| capabilities.contains(capability))
            .map(|(tool_name, _, _, _)| tool_name)
            .collect();
        let ids: Vec<&'static str> = capabilities.iter().map(|capability| capability.id()).collect();
        let write_mode = if ctx.write_allowed {
            "key-capability-with-master-switch"
        } else {
            "read-only"
        };
        record_audit(ctx, repo, DESCRIBE_TOOL, true, "ok");
        return Ok(tool_ok(json!({
            "scope": "local",
            "server": SERVER_NAME,
            "capabilities": ids,
            "tools": tools,
            "writeMode": write_mode,
        })));
    }
    match keys::Capability::for_tool(name) {
        Some(capability) if !capabilities.contains(&capability) => {
            if capability.writes() {
                record_audit(ctx, repo, audit_name, false, "unauthorized write");
                return Ok(tool_error("需要有效的写入访问密钥并在设置中启用读写模式"));
            }
            record_audit(ctx, repo, audit_name, false, "unauthorized read");
            return Ok(tool_error("当前访问密钥没有该工具的权限"));
        }
        Some(_) => {}
        None => {
            record_audit(ctx, repo, audit_name, false, "unknown tool");
            return Ok(tool_error(&format!("未知工具: {name}")));
        }
    }
    match dispatch(ctx, name, &arguments) {
        Ok(value) => {
            record_audit(ctx, repo, audit_name, true, "ok");
            Ok(tool_ok(value))
        }
        Err(error) => {
            let detail = crate::diagnostics::redact_text(&error.message, &[]);
            record_audit(ctx, repo, audit_name, false, &detail);
            Ok(tool_error(&detail))
        }
    }
}

fn tool_ok(value: Value) -> Value {
    json!({"content": [{"type": "text", "text": value.to_string()}], "isError": false})
}

fn tool_error(message: &str) -> Value {
    json!({"content": [{"type": "text", "text": message}], "isError": true})
}

fn dispatch(ctx: &RequestContext, name: &str, args: &Value) -> AppResult<Value> {
    let store = SettingsStore::new(&ctx.data_root);
    match name {
        "get_mcp_status" => Ok(serde_json::to_value(status(&store)).unwrap_or(Value::Null)),
        "get_settings_page" => {
            let settings = store.load().redacted();
            Ok(
                json!({"writable": ["language","theme","playset_layout","compact_lists","online_images_enabled","auto_check_updates","thumbnail_cache_days","proxy_mode"], "settings": settings}),
            )
        }
        "set_setting" => set_setting(&store, args),
        "get_upload_draft" => read_json_or_null(&ctx.data_root.join("upload-draft.json")),
        "save_upload_draft" => {
            let draft = args.get("draft").cloned().unwrap_or(Value::Null);
            crate::settings::atomic_write(
                &ctx.data_root.join("upload-draft.json"),
                serde_json::to_string_pretty(&draft)
                    .map_err(|error| AppError::io("序列化草稿", error))?
                    .as_bytes(),
            )?;
            Ok(json!({"saved": true}))
        }
        "clear_upload_draft" => {
            let path = ctx.data_root.join("upload-draft.json");
            if path.exists() {
                fs::remove_file(&path).map_err(|error| AppError::path(&path, error))?;
            }
            Ok(json!({"cleared": true}))
        }
        "get_workshop_subscription" => {
            read_json_or_null(&ctx.data_root.join("workshop-subscriptions.json"))
        }
        "subscribe_workshop_item" => workshop_subscription(args, true),
        "unsubscribe_workshop_item" => workshop_subscription(args, false),
        "get_save_backups" => Ok(
            serde_json::to_value(crate::saves::list_backups(&ctx.data_root)?)
                .unwrap_or(Value::Null),
        ),
        "create_save_backup" => {
            let game = find_game(args.get("game_id").and_then(Value::as_str).unwrap_or(""))?;
            let save_id = args.get("save_id").and_then(Value::as_str).unwrap_or("");
            Ok(
                serde_json::to_value(crate::saves::backup_save(&game, save_id, &ctx.data_root)?)
                    .unwrap_or(Value::Null),
            )
        }
        "restore_save_backup" => {
            let backup_id = args.get("backup_id").and_then(Value::as_str).unwrap_or("");
            Ok(
                serde_json::to_value(crate::saves::restore_backup(backup_id, &ctx.data_root)?)
                    .unwrap_or(Value::Null),
            )
        }
        "delete_save_backup" => {
            let backup_id = args.get("backup_id").and_then(Value::as_str).unwrap_or("");
            crate::saves::backup::delete_backup(backup_id, &ctx.data_root)?;
            Ok(json!({"deleted": true}))
        }
        "list_games" => list_games(),
        "list_mods" => list_mods(args),
        "get_playsets_page" => get_playsets_page(ctx, args),
        "get_play_set_detail" => get_playset_detail(ctx, args),
        "create_play_set" => create_playset(ctx, args),
        "rename_play_set" => rename_playset(ctx, args),
        "delete_play_set" => delete_playset(ctx, args),
        "set_active_play_set" => activate_playset(ctx, args),
        "set_mod_enabled" => set_mod_enabled(ctx, args),
        "set_mod_order" => set_mod_order(ctx, args),
        "set_dlc_enabled" => set_dlc_enabled(ctx, args),
        _ => Err(AppError::new(
            ErrorKind::NotFound,
            format!("未知工具: {name}"),
        )),
    }
}

/// Subscribes or unsubscribes a workshop item through the Steam client.
fn workshop_subscription(args: &Value, subscribe: bool) -> AppResult<Value> {
    let app_id = args
        .get("app_id")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or_default();
    let item_id = args.get("item_id").and_then(Value::as_u64).unwrap_or_default();
    let state = if subscribe {
        crate::workshop::subscription::subscribe(app_id, item_id)?
    } else {
        crate::workshop::subscription::unsubscribe(app_id, item_id)?
    };
    Ok(json!({
        "subscribed": state.subscribed,
        "installed": state.installed,
        "needs_update": state.needs_update,
        "downloading": state.downloading,
        "download_pending": state.download_pending,
        "disabled_locally": state.disabled_locally,
    }))
}

fn read_json_or_null(path: &Path) -> AppResult<Value> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| AppError::new(ErrorKind::InvalidData, format!("JSON 无效: {error}"))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        Err(error) => Err(AppError::path(path, error)),
    }
}

fn set_setting(store: &SettingsStore, args: &Value) -> AppResult<Value> {
    let key = args.get("key").and_then(Value::as_str).unwrap_or("");
    let value = args.get("value").cloned().unwrap_or(Value::Null);
    let allowed = [
        "language",
        "theme",
        "playset_layout",
        "compact_lists",
        "online_images_enabled",
        "auto_check_updates",
        "thumbnail_cache_days",
        "proxy_mode",
    ];
    if !allowed.contains(&key) {
        return Err(AppError::new(
            ErrorKind::Permission,
            format!("字段不允许通过 MCP 修改: {key}"),
        ));
    }
    if let Some(expected) = args.get("expected_key").and_then(Value::as_str) {
        let expected = expected.trim();
        if !expected.is_empty() && !expected.eq_ignore_ascii_case(key) {
            return Err(AppError::new(
                ErrorKind::Conflict,
                format!("expected_key 与 key 不一致: {expected}"),
            ));
        }
    }
    let updated = store.update(|settings| match key {
        "language" => settings.language = value.as_str().unwrap_or("zh-CN").to_string(),
        "theme" => settings.theme = value.as_str().unwrap_or("midnight").to_string(),
        "playset_layout" => {
            settings.playset_layout = value.as_str().unwrap_or("single").to_string()
        }
        "compact_lists" => settings.compact_lists = value.as_bool().unwrap_or(false),
        "online_images_enabled" => settings.online_images_enabled = value.as_bool().unwrap_or(true),
        "auto_check_updates" => settings.auto_check_updates = value.as_bool().unwrap_or(true),
        "thumbnail_cache_days" => {
            settings.thumbnail_cache_days = value.as_u64().unwrap_or(30) as u32
        }
        "proxy_mode" => settings.proxy_mode = value.as_str().unwrap_or("direct").to_string(),
        _ => {}
    })?;
    Ok(json!({"saved": true, "settings": updated.redacted()}))
}

fn list_games() -> AppResult<Value> {
    let games = crate::games::discover_games()?;
    Ok(serde_json::to_value(games).unwrap_or(Value::Null))
}

fn find_game(game_id: &str) -> AppResult<crate::contracts::GameInstallation> {
    crate::games::discover_games()?
        .into_iter()
        .find(|game| game.id.eq_ignore_ascii_case(game_id))
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, format!("未发现游戏: {game_id}")))
}

fn list_mods(args: &Value) -> AppResult<Value> {
    let game = find_game(args.get("game_id").and_then(Value::as_str).unwrap_or(""))?;
    let libraries = crate::games::steam_libraries();
    let mut mods = crate::mods::scan_mods(&game, &libraries)?;
    if let Some(search) = args.get("search").and_then(Value::as_str) {
        let search = search.to_ascii_lowercase();
        mods.retain(|item| {
            item.name.to_ascii_lowercase().contains(&search)
                || item.id.to_ascii_lowercase().contains(&search)
        });
    }
    Ok(serde_json::to_value(mods).unwrap_or(Value::Null))
}

fn service(ctx: &RequestContext) -> crate::playsets::PlaySetService {
    crate::playsets::PlaySetService::new(&ctx.data_root)
}

fn get_playsets_page(ctx: &RequestContext, args: &Value) -> AppResult<Value> {
    let service = service(ctx);
    let playsets = match args.get("game_id").and_then(Value::as_str) {
        Some(game_id) if !game_id.is_empty() => service.list_for_game(game_id)?,
        _ => service.list()?,
    };
    Ok(serde_json::to_value(playsets).unwrap_or(Value::Null))
}

fn get_playset_detail(ctx: &RequestContext, args: &Value) -> AppResult<Value> {
    let id = args.get("id").and_then(Value::as_str).unwrap_or("");
    let playset = service(ctx).get(id)?;
    Ok(serde_json::to_value(playset).unwrap_or(Value::Null))
}

fn create_playset(ctx: &RequestContext, args: &Value) -> AppResult<Value> {
    let game = find_game(args.get("game_id").and_then(Value::as_str).unwrap_or(""))?;
    let name = args
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("新播放集");
    let playset = service(ctx).create(&game.id, name)?;
    Ok(serde_json::to_value(playset).unwrap_or(Value::Null))
}

fn rename_playset(ctx: &RequestContext, args: &Value) -> AppResult<Value> {
    let id = args.get("id").and_then(Value::as_str).unwrap_or("");
    let name = args.get("name").and_then(Value::as_str).unwrap_or("");
    let playset = service(ctx).rename(id, name)?;
    Ok(serde_json::to_value(playset).unwrap_or(Value::Null))
}

fn delete_playset(ctx: &RequestContext, args: &Value) -> AppResult<Value> {
    let id = args.get("id").and_then(Value::as_str).unwrap_or("");
    service(ctx).delete(id)?;
    Ok(json!({"deleted": id}))
}

fn activate_playset(ctx: &RequestContext, args: &Value) -> AppResult<Value> {
    let id = args.get("id").and_then(Value::as_str).unwrap_or("");
    let service = service(ctx);
    let playset = service.get(id)?;
    let game = find_game(&playset.game_id)?;
    let libraries = crate::games::steam_libraries();
    let mods = crate::mods::scan_mods(&game, &libraries)?;
    let active = service.activate(id, &game, &mods)?;
    let preview = crate::games::loadfile::state_preview(&game)?;
    Ok(json!({
        "activated": active,
        "load_file": preview,
        "state_path": crate::games::loadfile::state_path_for(&game),
        "native_sorting": false,
        "native_asset_toggles": false
    }))
}

fn set_mod_enabled(ctx: &RequestContext, args: &Value) -> AppResult<Value> {
    let id = args.get("id").and_then(Value::as_str).unwrap_or("");
    let mod_id = args.get("mod_id").and_then(Value::as_str).unwrap_or("");
    let enabled = args
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(
        serde_json::to_value(service(ctx).set_mod_enabled(id, mod_id, enabled)?)
            .unwrap_or(Value::Null),
    )
}

fn set_mod_order(ctx: &RequestContext, args: &Value) -> AppResult<Value> {
    let id = args.get("id").and_then(Value::as_str).unwrap_or("");
    let order = args
        .get("mod_ids")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Ok(serde_json::to_value(service(ctx).reorder(id, &order)?).unwrap_or(Value::Null))
}

fn set_dlc_enabled(ctx: &RequestContext, args: &Value) -> AppResult<Value> {
    let id = args.get("id").and_then(Value::as_str).unwrap_or("");
    let dlc_id = args.get("dlc_id").and_then(Value::as_str).unwrap_or("");
    let enabled = args
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(
        serde_json::to_value(service(ctx).set_dlc_enabled(id, dlc_id, enabled)?)
            .unwrap_or(Value::Null),
    )
}
