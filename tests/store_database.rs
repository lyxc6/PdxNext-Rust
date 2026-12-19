//! Unified store: migrations, concurrency, FTS, incremental scan and restart.

use pdxnext_rust::contracts::{ModEntry, ModSource, PlaySet, PlaySetMod};
use pdxnext_rust::store::migrate::{migrate_legacy_json, DomainStatus, BACKUP_PREFIX};
use pdxnext_rust::store::watch::{changed_files, record_files, FileSnapshot};
use pdxnext_rust::settings::{PerformancePreset, PerformanceSettings};
use pdxnext_rust::store::{Store, StoreError};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

fn temp_root(label: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let root = std::env::temp_dir().join(format!(
        "pdxnext-store-{label}-{}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn mod_entry(id: &str, name: &str, path: &str) -> ModEntry {
    ModEntry {
        id: id.to_string(),
        game_id: "ck3".to_string(),
        name: name.to_string(),
        version: "1.0".to_string(),
        supported_version: "1.20".to_string(),
        path: Some(PathBuf::from(path)),
        archive_path: None,
        thumbnail_path: None,
        size_bytes: 42,
        workshop_id: None,
        source: ModSource::Local,
        description: String::new(),
        tags: vec!["gameplay".to_string()],
        enabled: true,
        in_playset: false,
        unregistered: false,
        warning: None,
    }
}

fn playset(id: &str, name: &str) -> PlaySet {
    PlaySet {
        id: id.to_string(),
        game_id: "ck3".to_string(),
        name: name.to_string(),
        active: true,
        mods: vec![
            PlaySetMod {
                mod_id: "mod-a".to_string(),
                enabled: true,
                position: 0,
            },
            PlaySetMod {
                mod_id: "mod-b".to_string(),
                enabled: false,
                position: 1,
            },
        ],
        disabled_dlcs: vec!["dlc-1".to_string()],
        updated_at: "2026-12-18T00:00:00Z".to_string(),
    }
}

#[test]
fn migration_is_idempotent_and_retries_after_failure() {
    let root = temp_root("migrate");
    fs::write(root.join("settings.json"), r#"{"language":"en-US","theme":"midnight"}"#).unwrap();
    fs::write(root.join("playsets.json"), "{ not json").unwrap();

    let store = Store::open(&root).unwrap();
    let first = migrate_legacy_json(&store, &root).unwrap();
    let domain = |report: &pdxnext_rust::store::migrate::MigrationReport, name: &str| {
        report
            .domains
            .iter()
            .find(|domain| domain.domain == name)
            .cloned()
            .unwrap()
    };
    assert_eq!(domain(&first, "settings").status, DomainStatus::Done);
    assert_eq!(domain(&first, "playsets").status, DomainStatus::Failed);
    assert!(first.backup_dir.as_ref().unwrap().is_dir());

    fs::write(
        root.join("playsets.json"),
        serde_json::to_string(&json!({"version": 1, "playsets": [playset("ps-1", "My Set")]}))
            .unwrap(),
    )
    .unwrap();
    let second = migrate_legacy_json(&store, &root).unwrap();
    assert_eq!(domain(&second, "playsets").status, DomainStatus::Done);
    assert_eq!(domain(&second, "settings").status, DomainStatus::Skipped);

    let third = migrate_legacy_json(&store, &root).unwrap();
    assert!(third
        .domains
        .iter()
        .all(|domain| domain.status == DomainStatus::Skipped));

    let repos = store.repos();
    let playsets = repos.playsets.list("ck3").unwrap();
    assert_eq!(playsets.len(), 1);
    assert_eq!(playsets[0].mods.len(), 2);
    assert_eq!(playsets[0].disabled_dlcs, vec!["dlc-1".to_string()]);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn concurrent_writers_do_not_lose_rows() {
    let root = temp_root("concurrent");
    let store = Store::open(&root).unwrap();
    let mut threads = Vec::new();
    for worker in 0..8 {
        let store = store.clone();
        threads.push(std::thread::spawn(move || {
            let documents = store.repos().documents;
            for index in 0..50 {
                documents
                    .put(&format!("worker/{worker}/{index}"), "{\"ok\":true}")
                    .unwrap();
            }
        }));
    }
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(store.repos().documents.list("worker/").unwrap().len(), 400);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn fts_search_finds_mods_by_name_and_path() {
    let root = temp_root("fts");
    let store = Store::open(&root).unwrap();
    let mods = store.repos().mods;
    mods.upsert_many(&[
        mod_entry("a", "Better Graphics Overhaul", "mod/better_graphics"),
        mod_entry("b", "播放集增强工具", "mod/playset_tools"),
        mod_entry("c", "Quiet Diplomacy", "mod/quiet_diplomacy"),
    ])
    .unwrap();

    let hits = mods.search("ck3", "graphics", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "a");

    let hits = mods.search("ck3", "播放集", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "b");

    let hits = mods.search("ck3", "quiet_diplomacy", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "c");

    mods.rebuild_search_index().unwrap();
    assert_eq!(mods.search("ck3", "graphics", 10).unwrap().len(), 1);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn incremental_scan_only_reports_changes() {
    let root = temp_root("scan");
    let store = Store::open(&root).unwrap();
    let file_a = root.join("a.mod");
    let file_b = root.join("b.mod");
    fs::write(&file_a, "name=Alpha").unwrap();
    fs::write(&file_b, "name=Beta").unwrap();
    let files = vec![
        FileSnapshot::read(&file_a).unwrap(),
        FileSnapshot::read(&file_b).unwrap(),
    ];

    assert_eq!(changed_files(&store, "mods", &files).unwrap().len(), 2);
    record_files(&store, "mods", &files).unwrap();
    assert!(changed_files(&store, "mods", &files).unwrap().is_empty());

    fs::write(&file_b, "name=Beta v2 with more bytes").unwrap();
    let fresh = vec![
        FileSnapshot::read(&file_a).unwrap(),
        FileSnapshot::read(&file_b).unwrap(),
    ];
    let changed = changed_files(&store, "mods", &fresh).unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].path, file_b);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn restart_keeps_data_and_settings_secrets() {
    let root = temp_root("restart");
    {
        let store = Store::open(&root).unwrap();
        store.repos().playsets.save(&playset("ps-1", "Persisted")).unwrap();
        store
            .repos()
            .settings
            .save(&json!({
                "language": "zh-CN",
                "translation_api_key": "sk-plain-secret",
                "proxy_url": "http://user:pass@127.0.0.1:7890",
                "theme": "midnight"
            }))
            .unwrap();

        let raw: String = store
            .raw_connection()
            .unwrap()
            .query_row("SELECT json FROM settings", [], |row| row.get(0))
            .unwrap();
        assert!(!raw.contains("sk-plain-secret"));
        assert!(!raw.contains("pass@"));
    }

    let store = Store::open(&root).unwrap();
    let playsets = store.repos().playsets.list("ck3").unwrap();
    assert_eq!(playsets.len(), 1);
    assert_eq!(playsets[0].name, "Persisted");
    assert!(playsets[0].active);

    let settings = store.repos().settings.load().unwrap().unwrap();
    assert_eq!(settings["translation_api_key"], "sk-plain-secret");
    assert_eq!(settings["proxy_url"], "http://user:pass@127.0.0.1:7890");
    assert_eq!(settings["language"], "zh-CN");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn corrupt_database_is_quarantined_and_rebuilt() {
    let root = temp_root("corrupt");
    fs::write(root.join("pdxnext.sqlite"), b"this is not a sqlite database").unwrap();
    let store = Store::open(&root).unwrap();
    store.repos().documents.put("probe", "{}").unwrap();
    let quarantined = fs::read_dir(&root)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains(".corrupt-"))
        .count();
    assert_eq!(quarantined, 1);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn install_result_is_consumed_exactly_once() {
    let root = temp_root("updates");
    let store = Store::open(&root).unwrap();
    let updates = store.repos().updates;
    updates.push_result(true, "installed 1.2.3").unwrap();
    assert_eq!(
        updates.consume_result().unwrap(),
        Some((true, "installed 1.2.3".to_string()))
    );
    assert_eq!(updates.consume_result().unwrap(), None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn manifest_change_invalidates_ready_package() {
    let root = temp_root("package");
    let store = Store::open(&root).unwrap();
    let updates = store.repos().updates;
    let mut check = pdxnext_rust::store::UpdateCheck {
        manifest_url: "https://example.invalid/update.json".to_string(),
        sha256: Some("aaa".to_string()),
        status: "available".to_string(),
        checked_at: 1,
        ..Default::default()
    };
    updates.save_check(&check).unwrap();
    updates
        .mark_ready("aaa", &check.manifest_url, Some("1.2.3"), "updates/package-1/setup.exe", 10)
        .unwrap();
    assert!(updates.find_ready("aaa").unwrap().is_some());

    check.sha256 = Some("bbb".to_string());
    updates.save_check(&check).unwrap();
    assert!(updates.find_ready("aaa").unwrap().is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn busy_errors_are_retryable() {
    assert!(StoreError::Busy.retryable());
    assert!(!StoreError::WorkerClosed.retryable());
}

#[test]
fn waits_for_another_connection_holding_the_write_lock() {
    let root = temp_root("lock");
    let store = Store::open(&root).unwrap();
    let other = store.raw_connection().unwrap();
    let mode: String = other
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");

    other
        .execute_batch("BEGIN IMMEDIATE; INSERT INTO app_state (key, json, updated_at) VALUES ('other', '{}', 0);")
        .unwrap();

    let writer = store.clone();
    let handle = std::thread::spawn(move || writer.repos().documents.put("mine", "{\"n\":1}"));
    std::thread::sleep(std::time::Duration::from_millis(300));
    other.execute_batch("COMMIT").unwrap();
    handle.join().unwrap().unwrap();

    let documents = store.repos().documents;
    assert_eq!(documents.get("mine").unwrap().as_deref(), Some("{\"n\":1}"));
    assert_eq!(documents.get("other").unwrap().as_deref(), Some("{}"));
    let _ = fs::remove_dir_all(&root);
}

#[cfg(windows)]
#[test]
fn directory_watcher_reports_new_files() {
    use pdxnext_rust::store::watch::DirectoryWatcher;
    use std::time::Duration;

    let root = temp_root("watch");
    let watcher = DirectoryWatcher::watch(&[root.clone()]).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    fs::write(root.join("new.mod"), "name=New").unwrap();
    let signal = watcher
        .recv_timeout(Duration::from_secs(10))
        .expect("watcher should report the new file");
    assert!(signal.paths.iter().any(|path| path.ends_with("new.mod")));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn failed_transaction_rolls_back_every_row() {
    let root = temp_root("rollback");
    let store = Store::open(&root).unwrap();
    let result = store.write_tx(|transaction| -> Result<(), StoreError> {
        transaction.execute(
            "INSERT INTO app_state (key, json, updated_at) VALUES ('partial', '{}', 0)",
            [],
        )?;
        Err(StoreError::Invalid("boom".to_string()))
    });
    assert!(result.is_err());
    assert!(store.repos().documents.get("partial").unwrap().is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn image_reconcile_removes_missing_and_reports_untracked() {
    use pdxnext_rust::store::ImageRecord;
    use std::collections::HashSet;

    let root = temp_root("images");
    let store = Store::open(&root).unwrap();
    let images = store.repos().images;
    for (key, path) in [("a", "a.jpg"), ("b", "b.jpg")] {
        images
            .upsert(&ImageRecord {
                key: key.to_string(),
                source: "news".to_string(),
                relative_path: path.to_string(),
                accessed_at: 1,
                ..Default::default()
            })
            .unwrap();
    }

    let existing: HashSet<String> =
        ["a.jpg".to_string(), "c.jpg".to_string()].into_iter().collect();
    let report = images.reconcile(&existing).unwrap();
    assert_eq!(report.removed_rows, 1);
    assert_eq!(report.untracked_files, vec!["c.jpg".to_string()]);
    assert!(images.get("a").unwrap().is_some());
    assert!(images.get("b").unwrap().is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn account_session_import_keeps_only_presence() {
    use pdxnext_rust::store::migrate::account_session_present;

    let root = temp_root("account");
    fs::write(
        root.join("account-session.json"),
        r#"{"token":"super-secret","account":"someone"}"#,
    )
    .unwrap();
    let store = Store::open(&root).unwrap();
    let report = migrate_legacy_json(&store, &root).unwrap();
    assert!(report.all_done());
    assert!(account_session_present(&store).unwrap());
    let stored = store.repos().documents.get("account-session").unwrap().unwrap();
    assert!(!stored.contains("super-secret"));
    assert!(!stored.contains("someone"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn pending_update_is_backed_up_but_only_logged_as_skipped() {
    use pdxnext_rust::store::migrate::migration_records;

    let root = temp_root("pending");
    fs::create_dir_all(root.join("updates")).unwrap();
    fs::write(
        root.join("updates").join("pending-update.json"),
        r#"{"version":"9.9.9"}"#,
    )
    .unwrap();
    let store = Store::open(&root).unwrap();
    let report = migrate_legacy_json(&store, &root).unwrap();
    let domain = report
        .domains
        .iter()
        .find(|domain| domain.domain == "updates-pending")
        .unwrap();
    assert_eq!(domain.status, DomainStatus::Skipped);
    let records = migration_records(&store).unwrap();
    let record = records
        .iter()
        .find(|record| record.domain == "updates-pending")
        .unwrap();
    assert_eq!(record.status, "skipped");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn playset_duplicate_is_independent() {
    let root = temp_root("duplicate");
    let store = Store::open(&root).unwrap();
    let playsets = store.repos().playsets;
    playsets.save(&playset("ps-1", "Original")).unwrap();
    let copy = playsets.duplicate("ck3", "ps-1", "Copy").unwrap().unwrap();
    assert_ne!(copy.id, "ps-1");
    assert!(!copy.active);
    assert_eq!(copy.mods, playset("ps-1", "Original").mods);

    let mut edited = copy.clone();
    edited.mods.clear();
    playsets.save(&edited).unwrap();
    let original = playsets.get("ck3", "ps-1").unwrap().unwrap();
    assert_eq!(original.mods.len(), 2);
    assert_eq!(playsets.list("ck3").unwrap().len(), 2);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn failed_check_preserves_last_success_and_keeps_package() {
    let root = temp_root("check-failure");
    let store = Store::open(&root).unwrap();
    let updates = store.repos().updates;
    let mut check = pdxnext_rust::store::UpdateCheck {
        manifest_url: "https://example.invalid/update.json".to_string(),
        sha256: Some("aaa".to_string()),
        available_version: Some("1.2.3".to_string()),
        status: "available".to_string(),
        checked_at: 1,
        ..Default::default()
    };
    updates.save_check(&check).unwrap();
    updates
        .mark_ready("aaa", &check.manifest_url, Some("1.2.3"), "updates/package-1/setup.exe", 10)
        .unwrap();

    check.status = "failed".to_string();
    check.sha256 = None;
    check.last_error = Some("network down".to_string());
    updates.save_check(&check).unwrap();

    let latest = updates.latest_check(&check.manifest_url).unwrap().unwrap();
    assert_eq!(latest.status, "failed");
    assert_eq!(latest.last_error.as_deref(), Some("network down"));
    assert_eq!(latest.sha256.as_deref(), Some("aaa"));
    assert_eq!(latest.available_version.as_deref(), Some("1.2.3"));
    assert!(updates.find_ready("aaa").unwrap().is_some());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn failed_transfer_leaves_the_active_slot() {
    let root = temp_root("transfer");
    let store = Store::open(&root).unwrap();
    let updates = store.repos().updates;
    updates
        .begin_transfer("t1", "https://example.invalid/update.json", "aaa", Some("1.2.3"), "a.part", "a.exe", Some(100))
        .unwrap();
    let active = updates.active_transfer().unwrap().unwrap();
    assert_eq!(active.id, "t1");
    assert_eq!(active.received, 0);

    updates
        .update_transfer("t1", 40, Some(100), "verify")
        .unwrap();
    assert_eq!(updates.active_transfer().unwrap().unwrap().stage, "verify");

    updates.fail_transfer("t1", "failed", "checksum mismatch").unwrap();
    assert!(updates.active_transfer().unwrap().is_none());
    assert!(updates.fail_transfer("t1", "ready", "bad").is_err());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn package_records_can_be_listed_invalidated_and_removed() {
    let root = temp_root("packages");
    let store = Store::open(&root).unwrap();
    let updates = store.repos().updates;
    updates
        .mark_ready("aaa", "https://example.invalid/update.json", Some("1.2.3"), "pkg/a.exe", 10)
        .unwrap();
    updates
        .mark_ready("bbb", "https://example.invalid/update.json", Some("1.2.4"), "pkg/b.exe", 20)
        .unwrap();
    assert_eq!(updates.list_packages().unwrap().len(), 2);
    assert_eq!(
        updates
            .packages_for("https://example.invalid/update.json")
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        updates.invalidate_package("aaa", "file missing").unwrap().as_deref(),
        Some("pkg/a.exe")
    );
    assert!(updates.find_ready("aaa").unwrap().is_none());
    assert_eq!(updates.remove_package("bbb").unwrap().as_deref(), Some("pkg/b.exe"));
    let remaining = updates.list_packages().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].sha256, "aaa");
    assert!(remaining[0].invalid);
    assert_eq!(
        updates.remove_package("aaa").unwrap().as_deref(),
        Some("pkg/a.exe")
    );
    assert!(updates.list_packages().unwrap().is_empty());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn install_result_import_is_idempotent_across_restarts() {
    let root = temp_root("install-result");
    fs::create_dir_all(root.join("updates")).unwrap();
    fs::write(
        root.join("updates").join("last-install.txt"),
        "ok\ninstalled 1.2.3\n",
    )
    .unwrap();

    {
        let store = Store::open(&root).unwrap();
        let report = migrate_legacy_json(&store, &root).unwrap();
        assert!(report.all_done());
        assert_eq!(
            store.repos().updates.consume_result().unwrap(),
            Some((true, "installed 1.2.3".to_string()))
        );
        // Simulate a lost marker: the source hash alone must prevent a second row.
        store
            .raw_connection()
            .unwrap()
            .execute(
                "DELETE FROM migration_log WHERE domain = 'updates-last-install'",
                [],
            )
            .unwrap();
    }

    let store = Store::open(&root).unwrap();
    let report = migrate_legacy_json(&store, &root).unwrap();
    let domain = report
        .domains
        .iter()
        .find(|domain| domain.domain == "updates-last-install")
        .unwrap();
    assert_eq!(domain.status, DomainStatus::Done);
    assert_eq!(domain.imported, 0);

    let count: i64 = store
        .raw_connection()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM update_results", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 1);
    assert_eq!(store.repos().updates.consume_result().unwrap(), None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn manifest_url_with_token_is_not_stored_in_plaintext() {
    let root = temp_root("manifest-secret");
    let store = Store::open(&root).unwrap();
    let updates = store.repos().updates;
    let url = "https://example.invalid/update.json?token=super-secret";
    let check = pdxnext_rust::store::UpdateCheck {
        manifest_url: url.to_string(),
        sha256: Some("aaa".to_string()),
        status: "available".to_string(),
        checked_at: 1,
        ..Default::default()
    };
    updates.save_check(&check).unwrap();
    updates
        .mark_ready("aaa", url, Some("1.2.3"), "pkg/a.exe", 10)
        .unwrap();

    let raw = store.raw_connection().unwrap();
    let stored: String = raw
        .query_row("SELECT manifest_url FROM update_checks", [], |row| row.get(0))
        .unwrap();
    assert!(stored.starts_with("sha256:"));
    assert!(!stored.contains("super-secret"));
    let package_url: String = raw
        .query_row("SELECT manifest_url FROM update_packages", [], |row| row.get(0))
        .unwrap();
    assert!(!package_url.contains("super-secret"));
    let cipher_len: i64 = raw
        .query_row(
            "SELECT length(value) FROM secrets WHERE key LIKE 'updates.manifest.%' LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(cipher_len > url.len() as i64);

    assert_eq!(updates.latest_check(url).unwrap().unwrap().manifest_url, url);
    assert_eq!(updates.packages_for(url).unwrap()[0].manifest_url, url);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn appearance_mode_updates_without_losing_secrets() {
    let root = temp_root("appearance");
    let store = Store::open(&root).unwrap();
    let settings = store.repos().settings;
    settings
        .save(&json!({
            "theme": "midnight",
            "language": "zh-CN",
            "translation_api_key": "sk-x"
        }))
        .unwrap();
    assert_eq!(settings.appearance_mode().unwrap(), "system");

    settings.set_appearance_mode("dark").unwrap();
    let loaded = settings.load().unwrap().unwrap();
    assert_eq!(loaded["appearance_mode"], "dark");
    assert_eq!(loaded["theme"], "midnight");
    assert_eq!(loaded["language"], "zh-CN");
    assert_eq!(loaded["translation_api_key"], "sk-x");

    // A second update keeps the first one and does not drop other fields.
    settings.set_appearance_mode("light").unwrap();
    let loaded = settings.load().unwrap().unwrap();
    assert_eq!(loaded["appearance_mode"], "light");
    assert_eq!(loaded["theme"], "midnight");
    assert!(settings.set_appearance_mode("neon").is_err());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn repeated_migration_does_not_create_another_backup() {
    let root = temp_root("backup-once");
    fs::write(
        root.join("settings.json"),
        r#"{"language":"en-US","theme":"midnight"}"#,
    )
    .unwrap();
    let store = Store::open(&root).unwrap();
    let first = migrate_legacy_json(&store, &root).unwrap();
    assert!(first.backup_dir.is_some());
    let second = migrate_legacy_json(&store, &root).unwrap();
    assert!(second.backup_dir.is_none());
    let backups = fs::read_dir(&root)
        .unwrap()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(BACKUP_PREFIX)
        })
        .count();
    assert_eq!(backups, 1);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn same_playset_id_in_two_games_does_not_mix_children() {
    let root = temp_root("cross-game");
    let store = Store::open(&root).unwrap();
    let playsets = store.repos().playsets;

    let mut ck3 = playset("ps-shared", "CK3");
    ck3.mods = vec![PlaySetMod {
        mod_id: "mod-a".to_string(),
        enabled: true,
        position: 0,
    }];
    let mut victoria = playset("ps-shared", "V3");
    victoria.game_id = "victoria3".to_string();
    victoria.mods = vec![PlaySetMod {
        mod_id: "mod-b".to_string(),
        enabled: false,
        position: 0,
    }];
    victoria.disabled_dlcs = Vec::new();
    playsets.save(&ck3).unwrap();
    playsets.save(&victoria).unwrap();

    let read_ck3 = playsets.get("ck3", "ps-shared").unwrap().unwrap();
    assert_eq!(read_ck3.mods.len(), 1);
    assert_eq!(read_ck3.mods[0].mod_id, "mod-a");
    assert_eq!(read_ck3.disabled_dlcs, vec!["dlc-1".to_string()]);

    let read_victoria = playsets.get("victoria3", "ps-shared").unwrap().unwrap();
    assert_eq!(read_victoria.mods.len(), 1);
    assert_eq!(read_victoria.mods[0].mod_id, "mod-b");
    assert!(read_victoria.disabled_dlcs.is_empty());

    // Replacing one game's children leaves the other game untouched.
    let mut cleared = read_ck3.clone();
    cleared.mods.clear();
    playsets.save(&cleared).unwrap();
    assert_eq!(
        playsets
            .get("victoria3", "ps-shared")
            .unwrap()
            .unwrap()
            .mods
            .len(),
        1
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn activating_a_missing_playset_keeps_the_current_one() {
    let root = temp_root("active-missing");
    let store = Store::open(&root).unwrap();
    let playsets = store.repos().playsets;
    playsets.save(&playset("ps-1", "One")).unwrap();
    assert!(!playsets.set_active("ck3", "missing").unwrap());
    let active = playsets.active("ck3").unwrap().unwrap();
    assert_eq!(active.id, "ps-1");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn saving_an_active_playset_leaves_only_one_active() {
    let root = temp_root("active-save");
    let store = Store::open(&root).unwrap();
    let playsets = store.repos().playsets;
    let mut first = playset("ps-1", "One");
    first.active = true;
    let mut second = playset("ps-2", "Two");
    second.active = true;
    playsets.save(&first).unwrap();
    playsets.save(&second).unwrap();

    let list = playsets.list("ck3").unwrap();
    assert_eq!(list.iter().filter(|entry| entry.active).count(), 1);
    assert!(playsets.get("ck3", "ps-2").unwrap().unwrap().active);
    assert!(!playsets.get("ck3", "ps-1").unwrap().unwrap().active);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn v7_rebuild_keeps_child_rows_of_each_game() {
    let root = temp_root("v7");
    {
        let store = Store::open(&root).unwrap();
        let playsets = store.repos().playsets;
        let mut ck3 = playset("ps-shared", "CK3");
        ck3.mods = vec![PlaySetMod {
            mod_id: "mod-a".to_string(),
            enabled: true,
            position: 0,
        }];
        let mut victoria = playset("ps-shared", "V3");
        victoria.game_id = "victoria3".to_string();
        victoria.mods = vec![PlaySetMod {
            mod_id: "mod-b".to_string(),
            enabled: false,
            position: 0,
        }];
        playsets.save(&ck3).unwrap();
        playsets.save(&victoria).unwrap();
        // Pretend the file predates the v7 rebuild.
        store
            .raw_connection()
            .unwrap()
            .pragma_update(None, "user_version", 6)
            .unwrap();
    }
    let store = Store::open(&root).unwrap();
    let playsets = store.repos().playsets;
    assert_eq!(
        playsets.get("ck3", "ps-shared").unwrap().unwrap().mods[0].mod_id,
        "mod-a"
    );
    assert_eq!(
        playsets
            .get("victoria3", "ps-shared")
            .unwrap()
            .unwrap()
            .mods[0]
            .mod_id,
        "mod-b"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn migrating_two_games_with_the_same_playset_id_keeps_both_children() {
    let root = temp_root("migrate-cross-game");
    let mut ck3 = playset("ps-shared", "CK3");
    ck3.mods = vec![PlaySetMod {
        mod_id: "mod-a".to_string(),
        enabled: true,
        position: 0,
    }];
    let mut victoria = playset("ps-shared", "V3");
    victoria.game_id = "victoria3".to_string();
    victoria.mods = vec![PlaySetMod {
        mod_id: "mod-b".to_string(),
        enabled: false,
        position: 0,
    }];
    victoria.disabled_dlcs = Vec::new();
    fs::write(
        root.join("playsets.json"),
        serde_json::to_string(&json!({
            "version": 1,
            "playsets": [ck3, victoria]
        }))
        .unwrap(),
    )
    .unwrap();

    let store = Store::open(&root).unwrap();
    let report = migrate_legacy_json(&store, &root).unwrap();
    assert!(report.all_done());

    let playsets = store.repos().playsets;
    let read_ck3 = playsets.get("ck3", "ps-shared").unwrap().unwrap();
    assert_eq!(read_ck3.mods.len(), 1);
    assert_eq!(read_ck3.mods[0].mod_id, "mod-a");
    assert_eq!(read_ck3.disabled_dlcs, vec!["dlc-1".to_string()]);
    let read_victoria = playsets
        .get("victoria3", "ps-shared")
        .unwrap()
        .unwrap();
    assert_eq!(read_victoria.mods.len(), 1);
    assert_eq!(read_victoria.mods[0].mod_id, "mod-b");
    assert!(read_victoria.disabled_dlcs.is_empty());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn concurrent_migration_imports_a_domain_once() {
    let root = temp_root("migrate-race");
    fs::write(
        root.join("mcp-calls.jsonl"),
        "{\"at\":1,\"tool\":\"a\",\"ok\":true}\n{\"at\":2,\"tool\":\"b\",\"ok\":false}\n",
    )
    .unwrap();
    let store = Store::open(&root).unwrap();
    let mut threads = Vec::new();
    for _ in 0..4 {
        let store = store.clone();
        let root = root.clone();
        threads.push(std::thread::spawn(move || {
            migrate_legacy_json(&store, &root).unwrap()
        }));
    }
    for thread in threads {
        thread.join().unwrap();
    }
    let count: i64 = store
        .raw_connection()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM mcp_calls", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 2);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn performance_settings_round_trip_with_other_settings() {
    let root = temp_root("performance");
    let store = Store::open(&root).unwrap();
    let settings = store.repos().settings;
    assert_eq!(
        settings.performance().unwrap(),
        PerformanceSettings::default()
    );

    settings
        .save(&json!({
            "theme": "midnight",
            "translation_api_key": "sk-keep"
        }))
        .unwrap();
    let mut custom = PerformanceSettings::default();
    custom.preset = "custom".to_string();
    custom.foreground_fps = 120;
    custom.background_fps = 10;
    custom.memory_mb = 1024;
    custom.download_concurrency = 4;
    custom.motion_speed = 80;
    custom.page_motion = false;
    assert_eq!(settings.save_performance(&custom).unwrap(), custom);

    let main = settings.load().unwrap().unwrap();
    assert_eq!(main["theme"], "midnight");
    assert_eq!(main["translation_api_key"], "sk-keep");
    assert_eq!(main["performance"]["foreground_fps"], 120);

    drop(store);
    let store = Store::open(&root).unwrap();
    assert_eq!(store.repos().settings.performance().unwrap(), custom);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn performance_presets_pin_the_published_targets() {
    let root = temp_root("performance-preset");
    let store = Store::open(&root).unwrap();
    let settings = store.repos().settings;
    settings.save(&json!({ "theme": "midnight" })).unwrap();

    let saver = settings
        .set_performance_preset(PerformancePreset::Saver)
        .unwrap();
    assert_eq!(saver.preset(), PerformancePreset::Saver);
    assert_eq!(saver.foreground_fps, 60);
    assert_eq!(saver.memory_mb, 128);
    assert_eq!(saver.download_concurrency, 3);

    let high = settings
        .set_performance_preset(PerformancePreset::High)
        .unwrap();
    assert_eq!(high.preset(), PerformancePreset::High);
    assert_eq!(high.background_fps, 30);
    assert_eq!(high.memory_mb, 512);
    // The subtree-only write keeps every other setting.
    assert_eq!(settings.load().unwrap().unwrap()["theme"], "midnight");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn performance_save_normalizes_out_of_range_values() {
    let root = temp_root("performance-clamp");
    let store = Store::open(&root).unwrap();
    let settings = store.repos().settings;
    let mut wild = PerformanceSettings::default();
    wild.preset = "custom".to_string();
    wild.foreground_fps = 10_000;
    wild.background_fps = 0;
    wild.memory_mb = 1;
    wild.download_concurrency = 99;
    wild.motion_speed = 900;
    wild.image_quality = "ultra".to_string();
    let saved = settings.save_performance(&wild).unwrap();
    assert_eq!(saved.foreground_fps, 240);
    assert_eq!(saved.background_fps, 1);
    assert_eq!(saved.memory_mb, 64);
    assert_eq!(saved.download_concurrency, 16);
    assert_eq!(saved.motion_speed, 200);
    assert_eq!(saved.image_quality, "balanced");
    assert_eq!(settings.performance().unwrap(), saved);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn performance_reset_and_corrupt_documents_fall_back() {
    let root = temp_root("performance-reset");
    let store = Store::open(&root).unwrap();
    let settings = store.repos().settings;
    settings.save(&json!({ "theme": "midnight" })).unwrap();
    settings
        .set_performance_preset(PerformancePreset::High)
        .unwrap();
    assert_eq!(
        settings.performance().unwrap().preset(),
        PerformancePreset::High
    );

    assert_eq!(
        settings.reset_performance().unwrap(),
        PerformanceSettings::default()
    );
    assert_eq!(settings.load().unwrap().unwrap()["theme"], "midnight");

    // A corrupt subtree never fails the read.
    store
        .raw_connection()
        .unwrap()
        .execute(
            "UPDATE settings SET json = '{\"performance\": 42}' WHERE key = 'settings'",
            [],
        )
        .unwrap();
    assert_eq!(
        settings.performance().unwrap(),
        PerformanceSettings::default()
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn schema_v3_rekeys_old_plaintext_manifest_urls() {
    use rusqlite::params;

    let root = temp_root("manifest-v3");
    let full = "https://example.invalid/u.json?token=old-secret";
    let store = {
        let store = Store::open(&root).unwrap();
        let raw = store.raw_connection().unwrap();
        raw.execute(
            "INSERT INTO update_checks (manifest_url, status, checked_at, sha256)
             VALUES (?1, 'available', 1, 'aaa')",
            params![full],
        )
        .unwrap();
        raw.execute(
            "INSERT INTO update_packages
                (sha256, manifest_url, path, bytes, ready_at, validated_at)
             VALUES ('aaa', ?1, 'pkg/a.exe', 1, 1, 1)",
            params![full],
        )
        .unwrap();
        drop(raw);
        // The maintenance entry point is the same code the v3 migration runs.
        assert_eq!(store.rekey_manifest_urls().unwrap(), 2);
        store
    };
    let stored: String = store
        .raw_connection()
        .unwrap()
        .query_row("SELECT manifest_url FROM update_checks", [], |row| row.get(0))
        .unwrap();
    assert!(stored.starts_with("sha256:"));
    assert!(!stored.contains("old-secret"));
    assert_eq!(
        store.repos().updates.latest_check(full).unwrap().unwrap().manifest_url,
        full
    );
    assert_eq!(
        store.repos().updates.packages_for(full).unwrap()[0].manifest_url,
        full
    );
    let _ = fs::remove_dir_all(&root);
}
