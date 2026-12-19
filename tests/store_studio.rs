//! Studio project binding, fingerprints, history, snapshots and restore tasks.

use pdxnext_rust::store::{
    FileFingerprint, Store, StudioImportOutcome, StudioPreferences,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

fn temp_root(label: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let root = std::env::temp_dir().join(format!(
        "pdxnext-studio-{label}-{}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn fingerprint(path: &str, size: u64, mtime: i64, hash: &str) -> FileFingerprint {
    FileFingerprint {
        relative_path: path.to_string(),
        size,
        mtime,
        fingerprint: hash.to_string(),
    }
}

#[test]
fn project_binding_refuses_cross_account_and_rebinds_explicitly() {
    let root = temp_root("binding");
    let store = Store::open(root.join("app")).unwrap();
    let studio = store.repos().studio;
    let project_dir = root.join("mods").join("demo");
    fs::create_dir_all(&project_dir).unwrap();

    let project = studio
        .bind_project("ck3", "steam:76561198000000001", &project_dir, "Demo")
        .unwrap();
    assert_eq!(project.account_id, "steam:76561198000000001");
    assert_eq!(
        studio
            .project_by_path("ck3", &project_dir)
            .unwrap()
            .unwrap()
            .project_id,
        project.project_id
    );

    // Same folder, different account: refused, nothing overwritten.
    assert!(studio
        .bind_project("ck3", "steam:76561198000000002", &project_dir, "Demo")
        .is_err());
    assert_eq!(
        studio
            .project_by_path("ck3", &project_dir)
            .unwrap()
            .unwrap()
            .account_id,
        "steam:76561198000000001"
    );

    // Explicit compare-and-swap rebind.
    let rebound = studio
        .rebind_project(
            "ck3",
            &project_dir,
            "steam:76561198000000001",
            "steam:76561198000000002",
        )
        .unwrap();
    assert_eq!(rebound.account_id, "steam:76561198000000002");
    assert!(studio
        .rebind_project(
            "ck3",
            &project_dir,
            "steam:76561198000000001",
            "steam:76561198000000003",
        )
        .is_err());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn file_fingerprints_report_only_changes() {
    let root = temp_root("files");
    let store = Store::open(root.join("app")).unwrap();
    let studio = store.repos().studio;
    let project_dir = root.join("mods").join("demo");
    fs::create_dir_all(&project_dir).unwrap();
    let project = studio
        .bind_project("ck3", "account-a", &project_dir, "Demo")
        .unwrap();

    let first = vec![
        fingerprint("descriptor.mod", 10, 100, "aaa"),
        fingerprint("common/a.txt", 20, 200, "bbb"),
    ];
    studio.record_files(&project.project_id, &first).unwrap();
    assert!(studio
        .changed_files(&project.project_id, &first)
        .unwrap()
        .is_empty());
    assert!(studio
        .project_fingerprint(&project.project_id)
        .unwrap()
        .is_some());

    let second = vec![
        fingerprint("descriptor.mod", 10, 100, "aaa"),
        fingerprint("common/a.txt", 21, 201, "ccc"),
        fingerprint("common/new.txt", 1, 1, "ddd"),
    ];
    let changed = studio
        .changed_files(&project.project_id, &second)
        .unwrap();
    assert_eq!(changed.len(), 2);
    assert_eq!(changed[0].relative_path, "common/a.txt");
    assert_eq!(changed[1].relative_path, "common/new.txt");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn publications_and_snapshots_are_indexed() {
    let root = temp_root("history");
    let store = Store::open(root.join("app")).unwrap();
    let studio = store.repos().studio;
    let project_dir = root.join("mods").join("demo");
    fs::create_dir_all(&project_dir).unwrap();
    let project = studio
        .bind_project("ck3", "account-a", &project_dir, "Demo")
        .unwrap();

    studio
        .record_publication(
            &project.project_id,
            Some("123"),
            "publish",
            "published",
            Some(r#"{"ok":true}"#),
        )
        .unwrap();
    studio
        .record_publication(&project.project_id, Some("123"), "update", "failed", None)
        .unwrap();
    let history = studio.publications(&project.project_id, 10).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].status, "failed");
    let project = studio.project(&project.project_id).unwrap().unwrap();
    assert_eq!(project.workshop_id.as_deref(), Some("123"));
    assert!(project.published);

    let snapshot_id = studio
        .register_snapshot(
            &project.project_id,
            &root.join("snapshots").join("one.zip"),
            "fff",
            Some(1024),
            false,
        )
        .unwrap();
    assert!(studio.mark_snapshot_validated(snapshot_id).unwrap());
    assert!(!studio.mark_snapshot_validated(snapshot_id).unwrap());
    let snapshots = studio.snapshots(&project.project_id, 10).unwrap();
    assert_eq!(snapshots.len(), 1);
    assert!(snapshots[0].validated_at.is_some());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn restore_tasks_are_idempotent_and_bounded() {
    let root = temp_root("restore");
    let store = Store::open(root.join("app")).unwrap();
    let studio = store.repos().studio;
    let project_dir = root.join("mods").join("demo");
    fs::create_dir_all(&project_dir).unwrap();
    let project = studio
        .bind_project("ck3", "account-a", &project_dir, "Demo")
        .unwrap();
    let snapshot = studio
        .register_snapshot(&project.project_id, &root.join("snap.zip"), "fff", Some(1), true)
        .unwrap();
    let target = root.join("restore-target");

    let first = studio
        .enqueue_restore(&project.project_id, snapshot, &target, "key-1")
        .unwrap();
    let again = studio
        .enqueue_restore(&project.project_id, snapshot, &target, "key-1")
        .unwrap();
    assert_eq!(first.id, again.id);
    assert!(studio
        .enqueue_restore(
            &project.project_id,
            snapshot,
            &root.join("other-target"),
            "key-1"
        )
        .is_err());

    for attempt in 1..=5 {
        assert!(studio.claim_restore(first.id).unwrap());
        assert!(studio.finish_restore(first.id, false, Some("io")).unwrap());
        let task = studio.restore_task(first.id).unwrap().unwrap();
        assert_eq!(task.attempts, attempt);
        assert_eq!(task.state, "failed");
    }
    assert!(!studio.claim_restore(first.id).unwrap());
    assert!(!studio.retry_restore(first.id).unwrap());
    assert!(studio.pending_restores(10).unwrap().is_empty());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn preferences_default_to_no_auto_restore() {
    let root = temp_root("prefs");
    let store = Store::open(root.join("app")).unwrap();
    let studio = store.repos().studio;
    assert!(!studio.preferences().unwrap().auto_restore);
    assert_eq!(studio.preferences().unwrap().backup_dir, None);

    let backup = root.join("my-backups");
    studio
        .set_preferences(&StudioPreferences {
            backup_dir: Some(backup.clone()),
            auto_restore: true,
        })
        .unwrap();
    let loaded = studio.preferences().unwrap();
    assert_eq!(loaded.backup_dir, Some(backup));
    assert!(loaded.auto_restore);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn sidecar_import_is_idempotent_and_retries_after_parse_failure() {
    let root = temp_root("sidecar");
    let store = Store::open(root.join("app")).unwrap();
    let studio = store.repos().studio;
    let project_dir = root.join("mods").join("demo");
    fs::create_dir_all(&project_dir).unwrap();
    let sidecar = project_dir.join(".pdxnext-studio.json");
    fs::write(&sidecar, "{ broken").unwrap();

    assert!(studio
        .import_sidecar("ck3", "account-a", &project_dir, "Demo")
        .is_err());
    assert!(studio.project_by_path("ck3", &project_dir).unwrap().is_none());

    fs::write(
        &sidecar,
        r#"{"version":1,"description":"d","visibility":"public","languages":[],
            "attachments":[],"youtube_url":"","published":true,"workshop_id":"123"}"#,
    )
    .unwrap();
    let imported = studio
        .import_sidecar("ck3", "account-a", &project_dir, "Demo")
        .unwrap();
    assert_eq!(imported.outcome, StudioImportOutcome::Imported);
    let project = imported.project.unwrap();
    assert_eq!(project.workshop_id.as_deref(), Some("123"));
    assert!(project.published);

    let again = studio
        .import_sidecar("ck3", "account-a", &project_dir, "Demo")
        .unwrap();
    assert_eq!(again.outcome, StudioImportOutcome::Skipped);
    assert_eq!(again.project.unwrap().project_id, project.project_id);
    let _ = fs::remove_dir_all(&root);
}
