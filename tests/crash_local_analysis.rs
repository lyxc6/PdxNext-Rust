//! Isolated regression tests for the local crash-analysis rules, evidence
//! scope, historical separation and redacted report export.
//!
//! Every test builds its own temporary game tree; nothing here reads real
//! game/user data, starts a game, or touches the network.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use pdxnext_rust::contracts::{Capabilities, GameInstallation};
use pdxnext_rust::crash::{
    self, AnalysisSupplement, AnalysisVerdict, EvidenceStrength, FindingSeverity, IndexedGame,
    ModIssue, ModIssueKind, SupplementSource,
};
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
            "pdxnext-crash-local-{name}-{}-{sequence}-{stamp}",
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
        display_name: games::known_display_name("ck3").unwrap_or("ck3").to_string(),
        version: "1.21.0".to_string(),
        raw_version: "1.21.0".to_string(),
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

fn enable_mod(game: &GameInstallation, id: &str) {
    write(
        game.user_data_dir.join("dlc_load.json"),
        format!("{{\"enabled_mods\":[\"mod/{id}.mod\"]}}"),
    );
}

fn add_local_mod(game: &GameInstallation, id: &str, name: &str) {
    write(
        game.mod_path.join(format!("{id}.mod")),
        format!("name=\"{name}\"\npath=\"mod/{id}\"\n"),
    );
    write(
        game.mod_path
            .join(id)
            .join("common/scripted_effects/shared_effect.txt"),
        "shared_effect = { }\n",
    );
}

fn live_record(game: &GameInstallation) -> crash::CrashRecord {
    crash::list_records(game)
        .unwrap()
        .into_iter()
        .find(|record| record.directory.is_none())
        .expect("live record")
}

#[test]
fn ordinary_database_override_is_a_hint_not_a_crash() {
    let temp = TempDir::new("override");
    let game = fixture_game(temp.path());
    add_local_mod(&game, "alpha", "Alpha Mod");
    enable_mod(&game, "alpha");
    write(
        game.user_data_dir.join("logs/database_conflicts.log"),
        "Overriding entry 'shared_title' for database 'common/landed_titles' in 'file: common/landed_titles/shared_title.txt line 24'\n",
    );

    let record = live_record(&game);
    let report = crash::analyze_record(&game, &record);
    assert_eq!(report.verdict, AnalysisVerdict::HintsOnly, "{report:#?}");
    assert!(!report.has_direct_crash);
    assert!(!report.evidence.is_empty());
    for item in &report.evidence {
        assert_eq!(item.strength, EvidenceStrength::Hint);
        assert_eq!(item.severity, FindingSeverity::Info);
        assert!(!item.is_crash);
    }
    assert!(report
        .advisories
        .iter()
        .any(|notice| notice.code == crash::RuleCode::DatabaseOverrideNotice));
    assert!(report.summary.contains("不判定为崩溃"));
}

#[test]
fn unhandled_exception_is_a_direct_crash_with_mod_candidate() {
    let temp = TempDir::new("exception");
    let game = fixture_game(temp.path());
    add_local_mod(&game, "alpha", "Alpha Mod");
    enable_mod(&game, "alpha");
    let bundle = game.user_data_dir.join("crashes/ck3_1218120004");
    write(
        bundle.join("exception.txt"),
        "Application: crusader kings iii\nVersion: 1.21.0\nDate/Time: 2026-12-18 12:00:04\nUnhandled Exception C0000005 (EXCEPTION_ACCESS_VIOLATION) at address 0x0000000140001234\nStack Trace:\n  common/scripted_effects/shared_effect.txt:17\n",
    );
    write(
        bundle.join("logs/error.log"),
        "[12:00:02][error.cpp:42]: Script system error: failed to run effect\n  Script location: common/scripted_effects/shared_effect.txt:17\n",
    );

    let record = crash::list_records(&game)
        .unwrap()
        .into_iter()
        .find(|record| record.directory.is_some())
        .unwrap();
    let report = crash::analyze_record(&game, &record);
    assert_eq!(report.verdict, AnalysisVerdict::CrashDetected, "{report:#?}");
    assert!(report.has_direct_crash);
    assert!(report.has_crash_artifact);
    let crash = report.crash.as_ref().unwrap();
    assert_eq!(crash.code.as_deref(), Some("C0000005"));
    assert!(report.evidence.iter().any(|item| {
        item.is_crash
            && item.strength == EvidenceStrength::Direct
            && item.severity == FindingSeverity::Critical
            && item
                .candidates
                .iter()
                .any(|candidate| candidate.entry.name == "Alpha Mod")
    }));
    // The exception stack file is retained with its real line number.
    assert!(report.evidence.iter().any(|item| {
        item.files
            .iter()
            .any(|file| file.path.ends_with("exception.txt") && file.line >= 4)
    }));
}

#[test]
fn minidump_only_bundle_reports_insufficient_evidence() {
    let temp = TempDir::new("minidump");
    let game = fixture_game(temp.path());
    write(
        game.user_data_dir
            .join("crashes/ck3_1218120004/minidump.dmp"),
        b"not-a-real-dump",
    );
    let record = crash::list_records(&game).unwrap().remove(0);
    assert!(record.has_crash_artifact);
    let report = crash::analyze_record(&game, &record);
    assert_eq!(
        report.verdict,
        AnalysisVerdict::CrashArtifactWithoutDirectEvidence
    );
    assert!(report.insufficient_evidence);
    assert!(!report.has_direct_crash);
    assert!(report.summary.contains("证据"));
}

#[test]
fn oversized_log_reports_truncation_and_scan_scope() {
    let temp = TempDir::new("truncated");
    let game = fixture_game(temp.path());
    let mut content = Vec::new();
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
    write(game.user_data_dir.join("logs/error.log"), &content);

    let record = live_record(&game);
    let report = crash::analyze_record(&game, &record);
    assert_eq!(report.truncated_logs, 1);
    assert_eq!(report.scope.files_truncated, 1);
    assert!(report.scope.tail_relative_line_numbers);
    assert!(report.scope.bytes_read <= crash::MAX_LOG_TAIL_BYTES);
    assert!(report.scope.files_scanned >= 1);
    assert!(report.evidence.iter().any(|item| item.excerpt.contains("recent failure")));
    assert!(!report.evidence.iter().any(|item| item.excerpt.contains("old failure")));
}

#[test]
fn redacted_report_hides_paths_and_keeps_hint_section() {
    let temp = TempDir::new("report");
    let game = fixture_game(temp.path());
    add_local_mod(&game, "alpha", "Alpha Mod");
    enable_mod(&game, "alpha");
    write(
        game.user_data_dir.join("logs/database_conflicts.log"),
        "Overriding entry 'shared_title' for database 'common/landed_titles' in 'file: common/landed_titles/shared_title.txt line 24'\n",
    );
    let record = live_record(&game);
    let report = crash::analyze_record(&game, &record);
    let text = crash::render_redacted_report(&game, &record, &report);
    assert!(text.contains("普通覆盖"));
    assert!(text.contains("## 6. 提示"));
    assert!(text.contains("## 2. 扫描范围与限制"));
    let user_root = game.user_data_dir.to_string_lossy().replace('\\', "/");
    assert!(!text.contains(&user_root), "report leaked the user data root");
    assert!(!text.contains("C:/Users/"), "report leaked a user profile path");

    let direct = crash::redact_for_report(
        "contact alice@example.com Bearer abc123 pdxmcp_secretvalue sk-abcdef password=hunter2",
        &game,
    );
    for secret in ["alice@example.com", "abc123", "pdxmcp_secretvalue", "sk-abcdef", "hunter2"] {
        assert!(!direct.contains(secret), "unredacted secret: {secret}");
    }

    // Export is explicit-only and returns the written path.
    let target = temp.path().join("out/crash-report.md");
    let written = crash::export_redacted_report(&game, &record, &report, &target).unwrap();
    assert_eq!(written, target);
    let exported = fs::read_to_string(&written).unwrap();
    assert!(exported.contains("PdxNext 崩溃分析报告"));
}

#[test]
fn index_override_supplement_cannot_escalate_to_crash() {
    let index = IndexedGame {
        game_id: "ck3".to_string(),
        diagnostics: vec![ModIssue {
            kind: ModIssueKind::OverrideNotice,
            severity: FindingSeverity::Critical,
            mod_ids: vec!["mod/alpha.mod".to_string()],
            path: Some("common/landed_titles/shared_title.txt".to_string()),
            line: Some(24),
            summary: "Mod 覆盖了原版定义".to_string(),
            evidence: vec!["shared_title".to_string()],
        }],
        ..Default::default()
    };
    let supplements = crash::supplements_from_index(&index);
    assert_eq!(supplements.len(), 1);
    assert_eq!(supplements[0].strength, EvidenceStrength::Hint);
    assert_eq!(supplements[0].severity, FindingSeverity::Info);
    assert!(!supplements[0].is_crash);

    // Even a caller that marks an index item as a direct crash is downgraded.
    let hostile = AnalysisSupplement {
        source: SupplementSource::ModIndex,
        code: "database_override_notice".to_string(),
        title: "override".to_string(),
        summary: "override".to_string(),
        recommendation: String::new(),
        strength: EvidenceStrength::Direct,
        severity: FindingSeverity::Critical,
        is_crash: true,
        files: Vec::new(),
        mod_ids: Vec::new(),
        mod_names: Vec::new(),
        dedupe_key: "hostile".to_string(),
        evidence: Vec::new(),
    };
    let temp = TempDir::new("supplement-guard");
    let game = fixture_game(temp.path());
    write(
        game.user_data_dir.join("logs/game.log"),
        "[12:00:01][game.cpp:10]: Game started\n",
    );
    let record = live_record(&game);
    let report = crash::analyze_record_with_supplements(&game, &record, &[hostile]);
    assert!(!report.has_direct_crash);
    let item = &report.supplements[0];
    assert_eq!(item.strength, EvidenceStrength::Hint);
    assert_eq!(item.severity, FindingSeverity::Info);
    assert!(!item.is_crash);
}

#[test]
fn previous_process_log_is_historical_not_current() {
    let temp = TempDir::new("history");
    let game = fixture_game(temp.path());
    write(
        game.user_data_dir.join("logs/error.log"),
        "[12:00:02][error.cpp:42]: Script system error: current failure\n  Script location: common/scripted_effects/shared_effect.txt:17\n",
    );
    write(
        game.user_data_dir.join("logs/error-prev.log"),
        "[11:00:02][error.cpp:42]: Script system error: previous failure\n  Script location: common/scripted_effects/shared_effect.txt:3\n",
    );
    let record = live_record(&game);
    assert!(record
        .logs
        .iter()
        .any(|log| log.process_scope == crash::ProcessScope::PreviousProcess));
    let report = crash::analyze_record(&game, &record);
    assert!(!report.evidence.iter().any(|item| item.excerpt.contains("previous failure")));
    assert!(report
        .historical_evidence
        .iter()
        .any(|item| item.excerpt.contains("previous failure")));
    assert_eq!(report.verdict, AnalysisVerdict::AnomaliesWithoutCrash);
}
