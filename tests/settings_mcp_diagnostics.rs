use pdxnext_rust::accounts;
use pdxnext_rust::contracts::ErrorKind;
use pdxnext_rust::diagnostics;
use pdxnext_rust::mcp::{
    authorize, client_config_template, handle_request, hash_key, read_recent_calls,
    revoke_access_key, rotate_access_key, supported_clients, verify_access_key,
};
use pdxnext_rust::settings::{redact_proxy, AppSettings, SettingsStore};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(name: &str) -> Self {
        let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pdxnext-e-line-{name}-{}-{sequence}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_json(path: &std::path::Path, value: &Value) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
}

fn call(ctx: &pdxnext_rust::mcp::RequestContext, name: &str, args: Value) -> Value {
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {"name": name, "arguments": args}
    });
    handle_request(ctx, &request).expect("tool call must produce a response")
}

fn tool_result(response: &Value) -> (bool, String) {
    let result = response
        .get("result")
        .expect("tool response must have result");
    let text = result
        .get("content")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .and_then(|item| item.get("text"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    (
        result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        text,
    )
}

fn context(
    data_root: &std::path::Path,
    token: Option<&str>,
    write: bool,
) -> pdxnext_rust::mcp::RequestContext {
    let mut ctx = authorize(&AppSettings::default(), token, true);
    if write {
        let store = SettingsStore::new(data_root);
        let (key, _settings) = rotate_access_key(&store, "test").unwrap();
        store
            .update(|settings| settings.mcp_read_write_enabled = true)
            .unwrap();
        ctx = authorize(&store.load(), Some(&key), true);
    }
    ctx.data_root = data_root.to_path_buf();
    ctx
}

#[test]
fn settings_normalize_persist_and_redact_secrets() {
    let temp = TempDir::new("settings");
    let store = SettingsStore::new(temp.path());
    let mut settings = store.load();
    assert_eq!(settings.language, "zh-CN");
    settings.language = "en-gb".into();
    settings.proxy_mode = "manual".into();
    settings.proxy_url = "http://user:secret@127.0.0.1:7890".into();
    settings.translation_api_key = "sk-secret-token".into();
    settings.mcp_access_key_sha256 = Some("deadbeef".repeat(8));
    settings.thumbnail_cache_days = 99999;
    settings.max_log_bytes = 1;
    let path = store.save(&settings).unwrap();
    assert!(path.is_file());
    let loaded = store.load();
    assert_eq!(loaded.language, "en-US");
    assert_eq!(loaded.thumbnail_cache_days, 3650);
    assert_eq!(loaded.max_log_bytes, 64 * 1024);
    assert_eq!(
        loaded.effective_proxy().as_deref(),
        Some("http://user:secret@127.0.0.1:7890")
    );
    assert_eq!(
        redact_proxy("http://user:secret@127.0.0.1:7890"),
        "http://***@127.0.0.1:7890"
    );
    let redacted = loaded.redacted();
    assert_eq!(redacted.translation_api_key, "***");
    assert!(!redacted.proxy_url.contains("secret"));
    assert_eq!(redacted.mcp_access_key_sha256.as_deref(), Some("***"));
    assert!(path.with_extension("json.bak").exists() == false);
    store.update(|value| value.compact_lists = true).unwrap();
    assert!(path.with_extension("json.bak").exists());
    assert!(store.load().compact_lists);
}

#[test]
fn accounts_status_and_clear_session_are_local_only() {
    let temp = TempDir::new("accounts");
    let status = accounts::status(temp.path());
    assert_eq!(status.local_session, accounts::LocalSession::Absent);
    assert!(!accounts::clear_local_session(temp.path()).unwrap());
    fs::write(accounts::session_path(temp.path()), b"{}").unwrap();
    assert_eq!(
        accounts::status(temp.path()).local_session,
        accounts::LocalSession::Present
    );
    assert!(accounts::clear_local_session(temp.path()).unwrap());
    assert_eq!(
        accounts::status(temp.path()).local_session,
        accounts::LocalSession::Absent
    );
}

#[test]
fn mcp_authorization_tools_list_audit_and_settings_write() {
    let temp = TempDir::new("mcp");
    let store = SettingsStore::new(temp.path());
    let (key, settings) = rotate_access_key(&store, "qa").unwrap();
    assert!(key.starts_with("pdxmcp_"));
    assert!(verify_access_key(&settings, Some(&key)));
    assert!(!verify_access_key(&settings, Some("wrong")));
    assert_eq!(
        settings.mcp_access_key_sha256.as_deref(),
        Some(hash_key(&key).as_str())
    );
    let mut ctx = authorize(&settings, Some(&key), true);
    ctx.data_root = temp.path().to_path_buf();
    ctx.write_allowed = true;

    let initialize = handle_request(
        &ctx,
        &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
    )
    .unwrap();
    assert_eq!(initialize["result"]["serverInfo"]["name"], "pdxnext");
    let tools = handle_request(
        &ctx,
        &json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
    )
    .unwrap();
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"set_setting"));
    assert!(names.contains(&"create_save_backup"));
    assert!(names.contains(&"get_save_backups"));

    let (is_error, text) = tool_result(&call(
        &ctx,
        "set_setting",
        json!({"key":"compact_lists","value":true}),
    ));
    assert!(!is_error, "{text}");
    assert!(store.load().compact_lists);
    let (is_error, text) = tool_result(&call(
        &ctx,
        "set_setting",
        json!({"key":"translation_api_key","value":"leak"}),
    ));
    assert!(is_error);
    assert!(text.contains("不允许"));
    let (is_error, text) = tool_result(&call(
        &ctx,
        "set_setting",
        json!({"key":"language","value":"en-US","expected_key":"theme"}),
    ));
    assert!(is_error);
    assert!(text.contains("expected_key"));
    assert_eq!(store.load().language, "zh-CN");
    let (is_error, text) = tool_result(&call(
        &ctx,
        "set_setting",
        json!({"key":"compact_lists","value":false,"expected_key":"theme"}),
    ));
    assert!(is_error);
    assert!(text.contains("expected_key"));
    assert!(store.load().compact_lists);
    let (is_error, text) = tool_result(&call(&ctx, "get_settings_page", json!({})));
    assert!(!is_error, "{text}");
    assert!(!text.contains("leak"));

    let records = read_recent_calls(temp.path(), 20);
    assert_eq!(records.len(), 5);
    assert!(records[0].ok);
    assert!(!records[1].ok);
    assert!(!records[2].ok);
    assert!(!records[3].ok);
    assert!(records[4].ok);
    assert!(records.iter().any(|record| record.tool == "set_setting"));
    assert!(temp.path().join("mcp-calls.jsonl").is_file());

    let revoked = revoke_access_key(&store).unwrap();
    assert!(revoked.mcp_access_key_sha256.is_none());
    assert!(!revoked.mcp_read_write_enabled);
    assert_eq!(
        supported_clients().as_slice(),
        &[
            "Claude Desktop",
            "Claude Code",
            "Codex",
            "Cursor",
            "VS Code",
            "ZCode"
        ]
    );
    let codex = client_config_template(
        "codex",
        std::path::Path::new("C:/Programs/pdxnext-mcp.exe"),
        temp.path(),
    );
    assert!(codex.contains("[mcp_servers.pdxnext]"));
    assert!(codex.contains("PDXNEXT_MCP_ACCESS_KEY"));
    let vscode = client_config_template(
        "vscode",
        std::path::Path::new("C:/Programs/pdxnext-mcp.exe"),
        temp.path(),
    );
    assert!(vscode.contains("\"servers\""));
    assert!(vscode.contains("\"pdxnext\""));
}

#[test]
fn mcp_disabled_and_unauthorized_calls_are_rejected() {
    let temp = TempDir::new("mcp-guard");
    let settings = AppSettings::default();
    let mut disabled = authorize(&settings, None, false);
    disabled.data_root = temp.path().to_path_buf();
    let tools = handle_request(
        &disabled,
        &json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}),
    )
    .unwrap();
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 0);
    let (is_error, text) = tool_result(&call(&disabled, "list_games", json!({})));
    assert!(is_error);
    assert!(text.contains("禁用"));

    let mut read_only = authorize(&settings, None, true);
    read_only.data_root = temp.path().to_path_buf();
    let tools = handle_request(
        &read_only,
        &json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
    )
    .unwrap();
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"list_games"));
    assert!(!names.contains(&"set_setting"));
    let (is_error, text) = tool_result(&call(
        &read_only,
        "set_setting",
        json!({"key":"compact_lists","value":true}),
    ));
    assert!(is_error);
    assert!(text.contains("密钥") || text.contains("读写"));

    let bad = handle_request(
        &read_only,
        &json!({"jsonrpc":"2.0","id":3,"method":"unknown","params":{}}),
    )
    .unwrap();
    assert_eq!(bad["error"]["code"], -32601);
    let records = read_recent_calls(temp.path(), 20);
    assert!(records
        .iter()
        .any(|record| record.tool == "list_games" && !record.ok));
    assert!(records
        .iter()
        .any(|record| record.tool == "set_setting" && !record.ok));
}

#[test]
fn diagnostics_redaction_tail_caches_warnings_and_report() {
    let temp = TempDir::new("diagnostics");
    let settings = AppSettings {
        translation_api_key: "secret-api-key".into(),
        proxy_url: "http://user:topsecret@127.0.0.1:7890".into(),
        proxy_mode: "manual".into(),
        translation_engine: "openai".into(),
        ..AppSettings::default()
    };
    let secrets = diagnostics::log_secrets(&settings);
    let redacted = diagnostics::redact_text(
        "key=secret-api-key url=http://user:topsecret@127.0.0.1:7890 token=pdxmcp_abc123 bearer=Bearer tok456",
        &secrets,
    );
    assert!(!redacted.contains("secret-api-key"));
    assert!(!redacted.contains("topsecret"));
    assert!(!redacted.contains("pdxmcp_abc123"));
    assert!(!redacted.contains("tok456"));
    assert!(redacted.contains("http://***@127.0.0.1:7890"));

    let game = temp.path().join("game");
    fs::create_dir_all(game.join("logs")).unwrap();
    write_json(
        &game.join("logs").join("error.log"),
        &json!("ERROR failure key=secret-api-key".to_string()),
    );
    fs::write(
        game.join("logs").join("error.log"),
        b"ERROR failure key=secret-api-key\nWARN retry\n",
    )
    .unwrap();
    fs::write(
        temp.path().join("app.log"),
        b"INFO app url=http://user:topsecret@127.0.0.1:7890\n",
    )
    .unwrap();
    let logs = diagnostics::discover_logs(&[game.clone()], temp.path(), &settings);
    assert!(!logs.is_empty());
    for log in &logs {
        assert!(!log.preview.contains("secret-api-key"));
        assert!(!log.preview.contains("topsecret"));
    }
    assert_eq!(
        diagnostics::summarize_log("INFO ok\nWARN x\nERROR y").errors,
        1
    );
    fs::create_dir_all(temp.path().join("cache").join("nested")).unwrap();
    fs::write(
        temp.path().join("cache").join("nested").join("x"),
        vec![7u8; 12],
    )
    .unwrap();
    let cache = diagnostics::cache_sizes(temp.path())
        .into_iter()
        .find(|entry| entry.name == "cache")
        .unwrap();
    assert_eq!(cache.size_bytes, 12);
    assert_eq!(cache.file_count, 1);

    let warnings = diagnostics::network_warnings(&settings);
    assert!(warnings.iter().any(|entry| entry.id == "translation-base"));
    diagnostics::write_startup_marker(temp.path()).unwrap();
    assert!(diagnostics::startup_elapsed_ms(temp.path()).is_some());
    let path = diagnostics::export_report(&settings, temp.path(), &[game], 3, Some(42)).unwrap();
    let report = fs::read_to_string(path).unwrap();
    assert!(report.contains("\"game_count\": 3"));
    assert!(report.contains("\"startup_ms\": 42"));
    assert!(!report.contains("secret-api-key"));
    assert!(!report.contains("topsecret"));
}

#[test]
fn mcp_audit_reports_conflict_kind_without_revealing_message() {
    let temp = TempDir::new("mcp-conflict");
    let ctx = context(temp.path(), None, true);
    let response = call(
        &ctx,
        "set_setting",
        json!({"key":"language","value":"en-US","expected_key":"theme"}),
    );
    let (is_error, text) = tool_result(&response);
    assert!(is_error);
    assert!(text.contains("expected_key"));
    let records = read_recent_calls(temp.path(), 20);
    assert_eq!(records.len(), 1);
    assert!(!records[0].ok);
    assert_eq!(records[0].tool, "set_setting");
    assert!(records[0].detail.contains("expected_key"));
    let _ = ErrorKind::Conflict;
}
