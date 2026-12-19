//! Per-client MCP keys: capability grants, expiry, revocation and the
//! generated client configuration templates.

use pdxnext_rust::mcp::keys::{self, Capability, KeyGrant};
use pdxnext_rust::mcp::{
    authorize_with_repo, authorize_with_store, client_config, handle_request,
    handle_request_with_repo, hash_key, now_unix, read_recent_calls,
    read_recent_calls_from_repo, revoke_access_key, supported_clients,
};
use pdxnext_rust::settings::{AppSettings, SettingsStore};
use pdxnext_rust::store::{McpKeyRecord, Store};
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
            "pdxnext-mcp-keys-{name}-{}-{sequence}-{stamp}",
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

fn grant(label: &str, capabilities: &[Capability], expires_at: Option<u64>) -> KeyGrant {
    KeyGrant {
        label: label.to_string(),
        capabilities: capabilities.to_vec(),
        enabled: true,
        expires_at,
    }
}

fn context(data_root: &std::path::Path, token: Option<&str>) -> pdxnext_rust::mcp::RequestContext {
    let store = SettingsStore::new(data_root);
    let mut settings = store.load();
    settings.mcp_enabled = true;
    settings.mcp_read_write_enabled = true;
    settings.mcp_legacy_read_only = false;
    let mut ctx = authorize_with_store(&settings, token, true, data_root);
    ctx.data_root = data_root.to_path_buf();
    ctx
}

fn tool_names(ctx: &pdxnext_rust::mcp::RequestContext) -> Vec<String> {
    let response = handle_request(
        ctx,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}),
    )
    .expect("tools/list must answer");
    response["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_string))
        .collect()
}

fn call(ctx: &pdxnext_rust::mcp::RequestContext, name: &str, args: Value) -> Value {
    handle_request(
        ctx,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": name, "arguments": args}
        }),
    )
    .expect("tool call must answer")
}

fn is_error(response: &Value) -> bool {
    response["result"]["isError"].as_bool().unwrap_or(false)
}

#[test]
fn unified_store_authenticates_keys_and_keeps_bounded_call_history() {
    let temp = TempDir::new("store-repo");
    let store = Store::open(temp.path()).unwrap();
    let repo = store.repos().mcp;
    let token = keys::create_client_key_in_repo(
        &repo,
        grant("Codex", &[Capability::BrowseGames, Capability::ReadSettings], None),
    )
    .unwrap();
    let mut settings = AppSettings::default();
    settings.mcp_enabled = true;
    settings.mcp_legacy_read_only = false;
    let context = authorize_with_repo(&settings, Some(&token), true, &repo);
    assert!(context.read_allowed);
    assert!(context.key_id.is_some());

    let response = handle_request_with_repo(
        &context,
        &json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {"name": "get_settings_page", "arguments": {}}
        }),
        Some(&repo),
    )
    .unwrap();
    assert!(!is_error(&response));
    let calls = read_recent_calls_from_repo(&repo, 10).unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].tool, "get_settings_page");
    assert!(calls[0].ok);

    let id = keys::list_access_keys_in_repo(&repo).unwrap()[0].id.clone();
    keys::revoke_client_key_in_repo(&repo, &id).unwrap();
    let revoked = authorize_with_repo(&settings, Some(&token), true, &repo);
    assert!(!revoked.read_allowed);
    assert!(keys::list_access_keys_in_repo(&repo).unwrap().is_empty());
}

#[test]
fn unified_store_accepts_legacy_second_expiry() {
    let temp = TempDir::new("store-legacy-expiry");
    let store = Store::open(temp.path()).unwrap();
    let repo = store.repos().mcp;
    let token = format!("pdxmcp_{}", "a".repeat(32));
    repo.insert_key(&McpKeyRecord {
        id: "legacy-expiry".to_string(),
        display_name: "Legacy".to_string(),
        key_hash: hash_key(&token),
        key_prefix: token.chars().take(12).collect(),
        enabled: true,
        allowed_tools: "browse_games".to_string(),
        expires_at: Some((now_unix() + 3_600) as i64),
        created_at: 0,
        last_used_at: None,
    })
    .unwrap();
    let mut settings = AppSettings::default();
    settings.mcp_enabled = true;
    settings.mcp_legacy_read_only = false;
    let context = authorize_with_repo(&settings, Some(&token), true, &repo);
    assert!(context.read_allowed);
}

#[test]
fn client_key_grants_only_its_own_capabilities() {
    let temp = TempDir::new("capabilities");
    let token = keys::create_client_key(
        temp.path(),
        grant(
            "Codex",
            &[Capability::BrowseGames, Capability::ReadSettings],
            None,
        ),
    )
    .unwrap();
    assert!(token.starts_with("pdxmcp_"));

    let ctx = context(temp.path(), Some(&token));
    let names = tool_names(&ctx);
    assert!(names.contains(&"list_games".to_string()));
    assert!(names.contains(&"get_settings_page".to_string()));
    assert!(!names.contains(&"set_setting".to_string()));
    assert!(!names.contains(&"create_play_set".to_string()));

    let denied = call(
        &ctx,
        "set_setting",
        json!({"key": "compact_lists", "value": true}),
    );
    assert!(is_error(&denied));
    let store = SettingsStore::new(temp.path());
    assert!(!store.load().compact_lists);

    let allowed = call(&ctx, "get_settings_page", json!({}));
    assert!(!is_error(&allowed));
}

#[test]
fn write_capability_requires_the_master_write_switch() {
    let temp = TempDir::new("master-switch");
    let token = keys::create_client_key(
        temp.path(),
        grant(
            "Codex",
            &[Capability::BrowseGames, Capability::WriteSettings],
            None,
        ),
    )
    .unwrap();

    let store = SettingsStore::new(temp.path());
    let mut settings = store.load();
    settings.mcp_enabled = true;
    settings.mcp_read_write_enabled = false;
    settings.mcp_legacy_read_only = false;
    store.save(&settings).unwrap();

    let mut ctx = authorize_with_store(&settings, Some(&token), true, temp.path());
    ctx.data_root = temp.path().to_path_buf();
    assert!(!tool_names(&ctx).contains(&"set_setting".to_string()));
    let denied = call(
        &ctx,
        "set_setting",
        json!({"key": "compact_lists", "value": true}),
    );
    assert!(is_error(&denied));
    assert!(!store.load().compact_lists);
}

#[test]
fn expired_and_disabled_keys_are_refused() {
    let temp = TempDir::new("expired");
    let expired = keys::create_client_key(
        temp.path(),
        grant("Expired", &[Capability::BrowseGames], Some(1)),
    )
    .unwrap();
    let mut ctx = context(temp.path(), Some(&expired));
    ctx.data_root = temp.path().to_path_buf();
    assert!(tool_names(&ctx).is_empty());
    let refused = call(&ctx, "list_games", json!({}));
    assert!(is_error(&refused));

    let disabled = keys::create_client_key(
        temp.path(),
        grant("Disabled", &[Capability::BrowseGames], None),
    )
    .unwrap();
    let id = keys::list_access_keys(temp.path())
        .unwrap()
        .into_iter()
        .find(|key| key.grant.label == "Disabled")
        .map(|key| key.id)
        .unwrap();
    let mut stored = keys::list_access_keys(temp.path())
        .unwrap()
        .into_iter()
        .find(|key| key.id == id)
        .unwrap()
        .grant;
    stored.enabled = false;
    keys::update_client_key(temp.path(), &id, stored).unwrap();
    let disabled_ctx = context(temp.path(), Some(&disabled));
    assert!(tool_names(&disabled_ctx).is_empty());
    assert!(is_error(&call(&disabled_ctx, "list_games", json!({}))));
}

#[test]
fn revocation_and_rotation_take_effect_immediately() {
    let temp = TempDir::new("rotate-revoke");
    let token = keys::create_client_key(
        temp.path(),
        grant(
            "Codex",
            &[Capability::BrowseGames, Capability::ReadSettings],
            None,
        ),
    )
    .unwrap();
    let ctx = context(temp.path(), Some(&token));
    assert!(!tool_names(&ctx).is_empty());

    let id = keys::list_access_keys(temp.path()).unwrap()[0].id.clone();
    let rotated = keys::rotate_client_key(temp.path(), &id).unwrap();
    assert_ne!(rotated, token);
    let old_ctx = context(temp.path(), Some(&token));
    assert!(tool_names(&old_ctx).is_empty());
    let new_ctx = context(temp.path(), Some(&rotated));
    assert!(!tool_names(&new_ctx).is_empty());

    keys::revoke_client_key(temp.path(), &id).unwrap();
    let revoked_ctx = context(temp.path(), Some(&rotated));
    assert!(tool_names(&revoked_ctx).is_empty());
    assert!(keys::list_access_keys(temp.path()).unwrap().is_empty());
}

#[test]
fn keyless_client_gets_read_tools_only() {
    let temp = TempDir::new("keyless");
    let store = SettingsStore::new(temp.path());
    let mut settings = store.load();
    settings.mcp_enabled = true;
    settings.mcp_read_write_enabled = false;
    settings.mcp_legacy_read_only = true;
    store.save(&settings).unwrap();

    let mut ctx = authorize_with_store(&settings, None, true, temp.path());
    ctx.data_root = temp.path().to_path_buf();
    let names = tool_names(&ctx);
    assert!(names.contains(&"list_games".to_string()));
    assert!(!names.contains(&"set_setting".to_string()));
    assert!(is_error(&call(
        &ctx,
        "set_setting",
        json!({"key": "compact_lists", "value": true})
    )));
}

#[test]
fn audit_trail_records_denials_without_leaking_the_secret() {
    let temp = TempDir::new("audit");
    let token = keys::create_client_key(
        temp.path(),
        grant("Codex", &[Capability::BrowseGames], None),
    )
    .unwrap();
    let ctx = context(temp.path(), Some(&token));
    let denied = call(
        &ctx,
        "set_setting",
        json!({"key": "compact_lists", "value": true}),
    );
    assert!(is_error(&denied));

    let records = read_recent_calls(temp.path(), 20);
    assert_eq!(records.len(), 1);
    assert!(!records[0].ok);
    assert_eq!(records[0].tool, "set_setting");

    let audit = fs::read_to_string(temp.path().join("mcp-calls.jsonl")).unwrap();
    assert!(!audit.contains(&token));
    let stored = fs::read_to_string(temp.path().join("mcp-keys.json")).unwrap();
    assert!(!stored.contains(&token));
}

#[test]
fn client_templates_cover_every_supported_client() {
    let program = std::path::Path::new("C:/Apps/PdxNext/pdxnext-mcp.exe");
    let data_root = std::path::Path::new("C:/Apps/PdxNext/data");
    for client in supported_clients() {
        let with_key = client_config(client, program, data_root, true);
        let keyless = client_config(client, program, data_root, false);
        assert!(!with_key.is_empty());
        assert!(!keyless.is_empty());
        assert!(with_key.contains("PDXNEXT_MCP_ACCESS_KEY"));
        assert!(!keyless.contains("PDXNEXT_MCP_ACCESS_KEY"));
        assert!(with_key.contains("pdxnext-mcp.exe"));
        assert!(keyless.contains("pdxnext-mcp.exe"));
        assert!(with_key.contains("--legacy-read-only"));
        assert!(keyless.contains("--access-key="));
        if client == "Codex" {
            assert!(with_key.starts_with("[mcp_servers.pdxnext]"));
            assert!(with_key.contains("[mcp_servers.pdxnext.env]"));
        } else {
            let value: Value = serde_json::from_str(&with_key).expect("valid JSON template");
            assert!(value.to_string().contains("pdxnext"));
            let value: Value = serde_json::from_str(&keyless).expect("valid JSON template");
            assert!(value.to_string().contains("pdxnext"));
        }
    }
}

#[test]
fn default_settings_keep_the_service_disabled_for_writes() {
    let settings = AppSettings::default();
    assert!(settings.mcp_enabled);
    assert!(!settings.mcp_read_write_enabled);
    assert!(settings.mcp_legacy_read_only);
    assert!(settings.mcp_access_key_sha256.is_none());
}

#[test]
fn capability_ids_match_the_persisted_names() {
    for capability in Capability::ALL {
        assert_eq!(
            serde_json::to_value(capability).unwrap(),
            json!(capability.id())
        );
    }
}

#[test]
fn describe_capabilities_reports_only_the_granted_tools() {
    let temp = TempDir::new("describe");
    let token = keys::create_client_key(
        temp.path(),
        grant("Cursor", &[Capability::BrowseGames], None),
    )
    .unwrap();
    let ctx = context(temp.path(), Some(&token));
    let names = tool_names(&ctx);
    assert!(names.contains(&"mcp_describe_capabilities".to_string()));

    let described = call(&ctx, "mcp_describe_capabilities", json!({}));
    assert!(!is_error(&described));
    let text = described["result"]["content"][0]["text"]
        .as_str()
        .expect("describe result is text");
    let body: Value = serde_json::from_str(text).expect("describe payload is JSON");
    assert_eq!(body["writeMode"], "read-only");
    let tools = body["tools"].as_array().expect("tools array");
    assert!(tools.iter().any(|tool| tool.as_str() == Some("list_games")));
    assert!(!tools.iter().any(|tool| tool.as_str() == Some("set_setting")));
    assert_eq!(body["capabilities"], json!(["browse_games"]));
}

#[test]
fn unknown_tool_is_reported_as_unknown_instead_of_missing_write_key() {
    let temp = TempDir::new("unknown-tool");
    let token = keys::create_client_key(
        temp.path(),
        grant("Reader", &[Capability::BrowseGames], None),
    )
    .unwrap();
    let ctx = context(temp.path(), Some(&token));
    let response = call(&ctx, "no_such_tool", json!({}));
    assert!(is_error(&response));
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .expect("error message");
    assert!(text.contains("未知工具"), "unexpected message: {text}");
    let records = read_recent_calls(temp.path(), 10);
    assert!(records
        .iter()
        .any(|record| record.tool == "unknown_tool" && !record.ok));
}

#[test]
fn audit_records_the_calling_key_and_tools_list_denials() {
    let temp = TempDir::new("audit-actor");
    let token = keys::create_client_key(
        temp.path(),
        grant(
            "Codex",
            &[Capability::BrowseGames, Capability::ReadSettings],
            None,
        ),
    )
    .unwrap();
    let ctx = context(temp.path(), Some(&token));
    assert!(!is_error(&call(&ctx, "get_settings_page", json!({}))));
    let records = read_recent_calls(temp.path(), 10);
    assert!(records.iter().any(|record| record.detail.contains("[Codex]")));

    // After revocation the same token lists no tools, and the refusal is recorded.
    let id = keys::list_access_keys(temp.path()).unwrap()[0].id.clone();
    keys::revoke_client_key(temp.path(), &id).unwrap();
    let revoked = context(temp.path(), Some(&token));
    assert!(tool_names(&revoked).is_empty());
    let records = read_recent_calls(temp.path(), 10);
    assert!(records
        .iter()
        .any(|record| record.tool == "tools/list" && !record.ok));
    assert!(records
        .iter()
        .any(|record| record.detail.contains("未识别密钥")));
}

#[test]
fn legacy_global_key_is_gated_by_the_master_switch_and_can_be_revoked() {
    let temp = TempDir::new("legacy");
    let store = SettingsStore::new(temp.path());
    let token = "pdxmcp_legacy_test_token";
    let settings = store
        .update(|settings| {
            settings.mcp_enabled = true;
            settings.mcp_legacy_read_only = false;
            settings.mcp_read_write_enabled = false;
            settings.mcp_access_key_sha256 = Some(hash_key(token));
            settings.mcp_key_label = Some("旧版密钥".to_string());
        })
        .unwrap();

    let mut read_only = authorize_with_store(&settings, Some(token), true, temp.path());
    read_only.data_root = temp.path().to_path_buf();
    assert!(read_only.read_allowed);
    assert!(!read_only.write_allowed);
    assert_eq!(read_only.key_label.as_deref(), Some("旧版密钥"));
    assert!(!tool_names(&read_only).contains(&"set_setting".to_string()));

    let with_master = store
        .update(|settings| settings.mcp_read_write_enabled = true)
        .unwrap();
    let mut writable = authorize_with_store(&with_master, Some(token), true, temp.path());
    writable.data_root = temp.path().to_path_buf();
    assert!(writable.write_allowed);
    assert!(tool_names(&writable).contains(&"set_setting".to_string()));

    let revoked = revoke_access_key(&store).unwrap();
    assert!(revoked.mcp_access_key_sha256.is_none());
    assert!(!revoked.mcp_read_write_enabled);
    let mut after = authorize_with_store(&revoked, Some(token), true, temp.path());
    after.data_root = temp.path().to_path_buf();
    assert!(!after.read_allowed);
    assert!(tool_names(&after).is_empty());
}

#[test]
fn delete_save_backup_reaches_the_backup_store_instead_of_refusing() {
    let temp = TempDir::new("delete-backup");
    let token = keys::create_client_key(
        temp.path(),
        grant("Backup", &[Capability::WriteBackups], None),
    )
    .unwrap();
    let ctx = context(temp.path(), Some(&token));
    assert!(tool_names(&ctx).contains(&"delete_save_backup".to_string()));
    let response = call(
        &ctx,
        "delete_save_backup",
        json!({"backup_id": "missing-backup"}),
    );
    assert!(is_error(&response));
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .expect("error message");
    assert!(text.contains("未找到备份"), "unexpected message: {text}");
}
