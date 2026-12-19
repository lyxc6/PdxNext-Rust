use pdxnext_rust::accounts;
use pdxnext_rust::contracts::WorkshopItem;
use pdxnext_rust::mcp;
use pdxnext_rust::settings::{AppSettings, SettingsStore};
use pdxnext_rust::workshop::{refresh_workshop_page, store_cached_workshop_items, WorkshopSort};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

static NEXT_DIR: Mutex<u64> = Mutex::new(1);
static ENV_LOCK: Mutex<()> = Mutex::new(());

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let sequence = {
            let mut guard = NEXT_DIR.lock().unwrap();
            let value = *guard;
            *guard += 1;
            value
        };
        let path = std::env::temp_dir().join(format!(
            "pdxnext-runtime-fix-{label}-{}-{sequence}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct EnvRestore {
    name: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvRestore {
    fn set(name: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let previous = std::env::var_os(name);
        std::env::set_var(name, value);
        Self { name, previous }
    }
}

impl Drop for EnvRestore {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => std::env::set_var(self.name, value),
            None => std::env::remove_var(self.name),
        }
    }
}

fn cached_item(id: &str, title: &str) -> WorkshopItem {
    WorkshopItem {
        id: id.to_string(),
        app_id: 1158310,
        title: title.to_string(),
        creator: "creator".to_string(),
        description: "cached description".to_string(),
        preview_url: String::new(),
        preview_path: None,
        views: 0,
        subscriptions: 1,
        favorited: 0,
        vote_score: 1,
        created: 10,
        updated: 20,
        tags: vec!["Gameplay".to_string()],
        source: "steam".to_string(),
        installed: false,
        local_path: None,
        update_available: false,
        dependency_ids: Vec::new(),
    }
}

#[test]
fn manual_proxy_is_loaded_redacted_and_response_file_cleaned() {
    let temp = TempDir::new("proxy");
    let cache_root = temp.path().join("workshop-cache");
    fs::create_dir_all(&cache_root).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let settings = AppSettings {
        proxy_mode: "manual".to_string(),
        proxy_url: format!("http://alice:topsecret@127.0.0.1:{port}"),
        ..AppSettings::default()
    };
    SettingsStore::new(temp.path()).save(&settings).unwrap();
    store_cached_workshop_items(&cache_root, &[cached_item("777", "Offline Entry")]).unwrap();

    let page = refresh_workshop_page(
        1158310,
        "offline",
        WorkshopSort::Relevance,
        1,
        &cache_root,
        3,
    )
    .expect("cache fallback after manual proxy failure");
    assert_eq!(page.source, "cache");
    assert_eq!(page.items.len(), 1);
    let warning = page.warning.unwrap_or_default();
    assert!(!warning.contains("alice"), "{warning}");
    assert!(!warning.contains("topsecret"), "{warning}");

    let leftovers: Vec<String> = fs::read_dir(&cache_root)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".workshop-fetch-"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "temp response files leaked: {leftovers:?}"
    );
}

#[test]
fn steam_account_hint_uses_configured_steam_root() {
    let _env_guard = ENV_LOCK.lock().unwrap();
    let temp = TempDir::new("steam-root");
    let steam_root = temp.path().join("custom-steam");
    let config = steam_root.join("config");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("loginusers.vdf"),
        "\"users\"\n{\n  \"111\"\n  {\n    \"PersonaName\" \"Older\"\n    \"MostRecent\" \"0\"\n  }\n  \"222\"\n  {\n    \"PersonaName\" \"Configured Root User\"\n    \"MostRecent\" \"1\"\n  }\n}\n",
    )
    .unwrap();
    let _restore = EnvRestore::set("PDXNEXT_STEAM_ROOT", steam_root.as_os_str());
    let status = accounts::status(temp.path());
    assert_eq!(
        status.steam_account_hint.as_deref(),
        Some("Configured Root User")
    );
}

fn mcp_tool_names(data_root: &Path, env_key: Option<&str>, cli_key: Option<&str>) -> Vec<String> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pdxnext-mcp"));
    command.arg("--data-root").arg(data_root).args([
        "--enabled",
        "true",
        "--legacy-read-only",
        "true",
    ]);
    if let Some(value) = cli_key {
        command.arg("--access-key").arg(value);
    }
    command.env_remove("PDXNEXT_MCP_ACCESS_KEY");
    if let Some(value) = env_key {
        command.env("PDXNEXT_MCP_ACCESS_KEY", value);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn pdxnext-mcp");
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        writeln!(
            stdin,
            "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\",\"params\":{{}}}}"
        )
        .unwrap();
    }
    let output = child.wait_with_output().expect("wait for pdxnext-mcp");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "stderr: {}", stderr);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!text.contains("pdxmcp_test_secret"));
    assert!(!stderr.contains("pdxmcp_test_secret"));
    let response: Value = serde_json::from_str(text.lines().next().expect("json response"))
        .expect("valid JSON response");
    response["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .map(str::to_string)
        .collect()
}

#[test]
fn mcp_resolves_env_key_with_explicit_argument_precedence() {
    let temp = TempDir::new("mcp-env-key");
    let key = "pdxmcp_test_secret";
    let store = SettingsStore::new(temp.path());
    let mut settings = store.load();
    settings.mcp_enabled = true;
    settings.mcp_read_write_enabled = true;
    settings.mcp_access_key_sha256 = Some(mcp::hash_key(key));
    store.save(&settings).unwrap();

    let from_env = mcp_tool_names(temp.path(), Some(key), None);
    assert!(from_env.iter().any(|name| name == "set_setting"));

    let from_template_placeholder =
        mcp_tool_names(temp.path(), Some(key), Some("${PDXNEXT_MCP_ACCESS_KEY}"));
    assert!(from_template_placeholder
        .iter()
        .any(|name| name == "set_setting"));

    let explicit_wins = mcp_tool_names(temp.path(), Some("wrong-env-key"), Some(key));
    assert!(explicit_wins.iter().any(|name| name == "set_setting"));

    let invalid_explicit_wins = mcp_tool_names(temp.path(), Some(key), Some("wrong-cli-key"));
    assert!(!invalid_explicit_wins
        .iter()
        .any(|name| name == "set_setting"));

    let explicit_empty_blocks_env = mcp_tool_names(temp.path(), Some(key), Some(""));
    assert!(!explicit_empty_blocks_env
        .iter()
        .any(|name| name == "set_setting"));

    let invalid_env = mcp_tool_names(temp.path(), Some("wrong-env-key"), None);
    assert!(!invalid_env.iter().any(|name| name == "set_setting"));
}
