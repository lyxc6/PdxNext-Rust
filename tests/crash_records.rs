use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use pdxnext_rust::contracts::{Capabilities, GameInstallation};
use pdxnext_rust::crash::{self, EvidenceKind, MatchReason};
use pdxnext_rust::games;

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
            "pdxnext-crash-records-{name}-{}-{sequence}-{stamp}",
            std::process::id()
        ));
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

fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn fixture_game(root: &Path) -> GameInstallation {
    let user = root.join("user");
    let install = root.join("install");
    fs::create_dir_all(&install).unwrap();
    let support = games::known_support("ck3");
    GameInstallation {
        id: "ck3".to_string(),
        raw_game_id: "ck3".to_string(),
        display_name: games::known_display_name("ck3")
            .unwrap_or("ck3")
            .to_string(),
        version: "1.0.0".to_string(),
        raw_version: "1.0.0".to_string(),
        install_root: install.clone(),
        launcher_settings_path: install.join("launcher-settings.json"),
        user_data_dir: user.clone(),
        exe_path: install.join("game.exe"),
        exe_args: Vec::new(),
        format_version: "0".to_string(),
        support,
        capabilities: Capabilities::for_game("ck3", support),
        app_id: games::known_steam_app_id("ck3"),
        theme_file: None,
        dlc_path: install,
        mod_path: user.join("mod"),
        discovery_source: "fixture".to_string(),
        missing: false,
    }
}

fn enable_mods(game: &GameInstallation, ids: &[&str]) {
    let entries = ids
        .iter()
        .map(|id| format!("\"{id}\""))
        .collect::<Vec<_>>()
        .join(",");
    write(
        game.user_data_dir.join("dlc_load.json"),
        format!("{{\"enabled_mods\":[{entries}]}}"),
    );
}

fn add_local_mod(game: &GameInstallation, id: &str, name: &str, script: &str) {
    write(
        game.mod_path.join(format!("{id}.mod")),
        format!("name=\"{name}\"\npath=\"mod/{id}\"\n"),
    );
    write(
        game.mod_path
            .join(id)
            .join("common/scripted_effects/shared_effect.txt"),
        script,
    );
    write(
        game.mod_path
            .join(id)
            .join("common/landed_titles/shared_title.txt"),
        format!("title = {id}\n"),
    );
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut output = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let name = name.as_bytes();
        let offset = output.len() as u32;
        let crc = crc32(data);
        output.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        output.extend_from_slice(&20u16.to_le_bytes());
        output.extend_from_slice(&0x0800u16.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&crc.to_le_bytes());
        output.extend_from_slice(&(data.len() as u32).to_le_bytes());
        output.extend_from_slice(&(data.len() as u32).to_le_bytes());
        output.extend_from_slice(&(name.len() as u16).to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(name);
        output.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let central_offset = output.len() as u32;
    let central_size = central.len() as u32;
    output.extend_from_slice(&central);
    output.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    output.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    output.extend_from_slice(&central_size.to_le_bytes());
    output.extend_from_slice(&central_offset.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output
}

#[test]
fn records_isolate_bundles_and_live_logs_and_missing_logs_are_empty() {
    let temp = TempDir::new("isolation");
    let game = fixture_game(temp.path());

    assert!(crash::list_records(&game).unwrap().is_empty());
    assert!(crash::analyze_crash(&game, &temp.path().join("data"))
        .unwrap()
        .is_empty());

    add_local_mod(&game, "alpha", "Alpha Mod", "namespace = alpha\n");
    enable_mods(&game, &["mod/alpha.mod"]);
    write(
        game.user_data_dir
            .join("crashes/bundle-alpha/exception.txt"),
        "Application: crusader kings iii\nUnhandled Exception C0000005\nStack Trace:\n  common/scripted_effects/shared_effect.txt:17\n",
    );
    write(
        game.user_data_dir
            .join("crashes/bundle-alpha/logs/error.log"),
        "[12:00:02][error.cpp:42]: Script system error: bundle failure\n  Script location: common/scripted_effects/shared_effect.txt:17\n",
    );
    write(
        game.user_data_dir.join("crashes/bundle-clean/logs/game.log"),
        "[12:00:01][game.cpp:10]: Game started\n[12:00:03][info.cpp:2]: Loading completed cleanly\n",
    );
    write(
        game.user_data_dir.join("logs/live.log"),
        "[12:01:02][error.cpp:42]: Script system error: live failure\n  Script location: common/scripted_effects/shared_effect.txt:17\n",
    );

    let records = crash::list_records(&game).unwrap();
    assert_eq!(records.len(), 3);
    let bundle_alpha = records
        .iter()
        .find(|record| record.name == "bundle-alpha")
        .unwrap();
    let bundle_clean = records
        .iter()
        .find(|record| record.name == "bundle-clean")
        .unwrap();
    let live = records
        .iter()
        .find(|record| record.directory.is_none())
        .unwrap();
    assert!(bundle_alpha.logs.iter().all(|log| log.from_crash_bundle
        && log
            .path
            .starts_with(bundle_alpha.directory.as_ref().unwrap())));
    assert!(bundle_clean.logs.iter().all(|log| log.from_crash_bundle));
    assert!(live.logs.iter().all(|log| !log.from_crash_bundle));

    let alpha_report = crash::analyze_record(&game, bundle_alpha);
    assert!(!alpha_report.evidence.is_empty());
    assert!(alpha_report.evidence.iter().all(|item| item
        .path
        .starts_with(bundle_alpha.directory.as_ref().unwrap())));
    assert!(alpha_report.evidence.iter().any(|item| {
        item.kind == EvidenceKind::Exception
            && item
                .candidates
                .iter()
                .any(|candidate| candidate.entry.name == "Alpha Mod")
    }));
    assert!(alpha_report
        .evidence
        .iter()
        .any(|item| item.excerpt.contains("bundle failure")));
    assert!(alpha_report.evidence.iter().any(|item| item
        .sources
        .iter()
        .any(|source| source == "common/scripted_effects/shared_effect.txt:17")));

    let clean_report = crash::analyze_record(&game, bundle_clean);
    assert!(clean_report.evidence.is_empty());
    assert!(clean_report.unreadable.is_empty());

    let live_report = crash::analyze_record(&game, live);
    assert!(!live_report.evidence.is_empty());
    assert!(live_report
        .evidence
        .iter()
        .all(|item| item.path.starts_with(&game.user_data_dir.join("logs"))));
    assert!(live_report
        .evidence
        .iter()
        .all(|item| !item.excerpt.contains("bundle failure")));
}

#[test]
fn multiple_candidates_and_archive_attribution_are_grouped_by_evidence() {
    let temp = TempDir::new("candidates");
    let game = fixture_game(temp.path());
    add_local_mod(&game, "alpha", "Alpha Mod", "namespace = alpha\n");
    add_local_mod(&game, "beta", "Beta Mod", "namespace = beta\n");
    add_local_mod(&game, "gamma", "Gamma Mod", "namespace = gamma\n");

    let archive_path = game.mod_path.join("archive_mod.zip");
    let archive_bytes = stored_zip(&[
        (
            "Archive Mod/common/scripted_effects/shared_effect.txt",
            b"namespace = archive\n",
        ),
        (
            "Archive Mod/common/landed_titles/shared_title.txt",
            b"title = archive\n",
        ),
    ]);
    write(&archive_path, archive_bytes);
    write(
        game.mod_path.join("archive.mod"),
        "name=\"Archive Mod\"\narchive=\"mod/archive_mod.zip\"\n",
    );
    enable_mods(&game, &["mod/alpha.mod", "mod/beta.mod", "mod/archive.mod"]);

    write(
        game.user_data_dir.join("logs/error.log"),
        "[12:00:02][error.cpp:42]: Script system error: failed to run effect\n  Script location: common/scripted_effects/shared_effect.txt:17\n",
    );
    write(
        game.user_data_dir.join("logs/database_conflicts.log"),
        "Overriding entry 'shared_title' for database 'common/landed_titles' in 'file: common/landed_titles/shared_title.txt line 24'\n",
    );

    let records = crash::list_records(&game).unwrap();
    assert_eq!(records.len(), 1);
    let report = crash::analyze_record(&game, &records[0]);
    assert_eq!(report.evidence.len(), 2);
    assert!(report
        .evidence
        .iter()
        .any(|item| item.kind == EvidenceKind::ScriptError));
    assert!(report
        .evidence
        .iter()
        .any(|item| item.kind == EvidenceKind::DatabaseOverride));
    assert!(report.evidence.iter().any(|item| item
        .sources
        .iter()
        .any(|source| source == "common/landed_titles/shared_title.txt:24")));

    for item in &report.evidence {
        let names = item
            .candidates
            .iter()
            .map(|candidate| candidate.entry.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["Alpha Mod", "Archive Mod", "Beta Mod"]);
        assert!(item
            .candidates
            .iter()
            .all(|candidate| candidate.confidence == "medium"));
        let archive = item
            .candidates
            .iter()
            .find(|candidate| candidate.entry.name == "Archive Mod")
            .unwrap();
        assert_eq!(
            archive.entry.archive_path.as_deref(),
            Some(archive_path.as_path())
        );
        assert!(archive.entry.path.is_none());
        assert!(archive
            .reasons
            .iter()
            .any(|reason| matches!(reason, MatchReason::ArchiveEntry(_))));
        assert!(!item
            .candidates
            .iter()
            .any(|candidate| candidate.entry.name == "Gamma Mod"));
    }
}

#[test]
fn oversized_log_reads_bounded_tail_and_reports_truncation() {
    let temp = TempDir::new("large");
    let game = fixture_game(temp.path());
    add_local_mod(&game, "alpha", "Alpha Mod", "namespace = alpha\n");
    enable_mods(&game, &["mod/alpha.mod"]);

    let mut content = Vec::with_capacity(2 * 1024 * 1024 + 4096);
    content.extend_from_slice(
        b"[00:00:01][error.cpp:1]: Script system error: old failure\n  Script location: common/scripted_effects/shared_effect.txt:1\n",
    );
    let filler = b"[00:00:00][info.cpp:1]: loading data\n";
    while content.len() <= crash::MAX_LOG_TAIL_BYTES as usize + 1024 {
        content.extend_from_slice(filler);
    }
    content.extend_from_slice(
        b"[23:59:59][error.cpp:42]: Script system error: recent failure\n  Script location: common/scripted_effects/shared_effect.txt:17\n",
    );
    let log_path = game.user_data_dir.join("logs/error.log");
    write(&log_path, content);
    assert!(fs::metadata(&log_path).unwrap().len() > crash::MAX_LOG_TAIL_BYTES);

    let records = crash::list_records(&game).unwrap();
    assert_eq!(records.len(), 1);
    let report = crash::analyze_record(&game, &records[0]);
    assert_eq!(report.truncated_logs, 1);
    assert_eq!(report.evidence.len(), 1);
    assert!(report.evidence[0].excerpt.contains("recent failure"));
    assert!(!report.evidence[0].excerpt.contains("old failure"));
    assert!(report.evidence[0]
        .candidates
        .iter()
        .any(|candidate| candidate.entry.name == "Alpha Mod"));
}

#[test]
fn missing_log_after_catalog_is_reported_as_unreadable() {
    let temp = TempDir::new("unreadable");
    let game = fixture_game(temp.path());
    let log_path = game.user_data_dir.join("logs/error.log");
    write(
        &log_path,
        "[12:00:02][error.cpp:42]: Script system error: gone\n",
    );
    let records = crash::list_records(&game).unwrap();
    assert_eq!(records.len(), 1);
    fs::remove_file(&log_path).unwrap();
    let report = crash::analyze_record(&game, &records[0]);
    assert!(report.evidence.is_empty());
    assert_eq!(report.unreadable.len(), 1);
    assert_eq!(report.unreadable[0].0, log_path);
}

#[test]
fn bundle_root_logs_are_catalogued_and_analyzed() {
    let temp = TempDir::new("bundle-root");
    let game = fixture_game(temp.path());
    // Some games write the crash logs next to exception.txt instead of in a
    // logs/ subfolder.
    let bundle = game.user_data_dir.join("crashes/bundle-root");
    write(
        bundle.join("exception.txt"),
        "Application: crusader kings iii\nUnhandled Exception C0000005\nStack Trace:\n  common/scripted_effects/shared_effect.txt:17\n",
    );
    let log_path = bundle.join("error.log");
    write(
        &log_path,
        "[12:00:02][error.cpp:42]: Script system error: root failure\n  Script location: common/scripted_effects/shared_effect.txt:17\n",
    );
    let records = crash::list_records(&game).unwrap();
    assert_eq!(records.len(), 1);
    assert!(records[0].logs.iter().any(|log| log.path == log_path));
    let report = crash::analyze_record(&game, &records[0]);
    assert!(report.unreadable.is_empty());
    assert!(report
        .evidence
        .iter()
        .any(|item| item.excerpt.contains("root failure")));
}

#[test]
fn cached_analysis_round_trips_and_expires_when_a_log_changes() {
    let temp = TempDir::new("cache");
    let game = fixture_game(temp.path());
    add_local_mod(&game, "alpha", "Alpha Mod", "namespace = alpha\n");
    enable_mods(&game, &["mod/alpha.mod"]);
    let log_path = game.user_data_dir.join("logs/error.log");
    write(
        &log_path,
        "[12:00:02][error.cpp:42]: Script system error: cached failure\n  Script location: common/scripted_effects/shared_effect.txt:17\n",
    );

    let records = crash::list_records(&game).unwrap();
    let record = &records[0];
    let analysis = crash::analyze_record(&game, record);
    assert!(!analysis.evidence.is_empty());

    let key = crash::analysis_cache_key(&game.id, record);
    let fingerprint = crash::analysis_fingerprint(record, &[]);
    let cached = crash::CachedAnalysis {
        fingerprint,
        analysis,
    };
    let json = serde_json::to_string(&cached).unwrap();
    let restored: crash::CachedAnalysis = serde_json::from_str(&json).unwrap();
    assert_eq!(restored.fingerprint, fingerprint);
    assert_eq!(
        restored.analysis.evidence.len(),
        cached.analysis.evidence.len()
    );
    assert_eq!(
        restored.analysis.evidence[0].id,
        cached.analysis.evidence[0].id
    );
    assert_eq!(
        restored.analysis.evidence[0].candidates[0].entry.name,
        "Alpha Mod"
    );

    // A changed log changes the fingerprint but keeps the per-record key, so
    // the stale entry is replaced instead of piling up.
    write(
        &log_path,
        "[12:00:03][error.cpp:42]: Script system error: newer failure after growth\n  Script location: common/scripted_effects/shared_effect.txt:17\n",
    );
    let records = crash::list_records(&game).unwrap();
    assert_ne!(fingerprint, crash::analysis_fingerprint(&records[0], &[]));
    assert_eq!(key, crash::analysis_cache_key(&game.id, &records[0]));
}

#[test]
fn store_keeps_crash_documents_between_reads() {
    let temp = TempDir::new("store");
    let data_root = temp.path().join("data");
    let store = pdxnext_rust::store::Store::open(&data_root).unwrap();
    let documents = store.repos().documents;
    let key = crash::records_cache_key("ck3");
    documents.put(&key, "[]").unwrap();
    assert_eq!(documents.get(&key).unwrap().as_deref(), Some("[]"));
    assert!(documents.list("crash/ck3/").unwrap().contains(&key));
    documents.delete(&key).unwrap();
    assert!(documents.get(&key).unwrap().is_none());
}
