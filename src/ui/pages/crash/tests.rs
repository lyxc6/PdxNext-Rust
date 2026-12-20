//! Isolated logic tests for the crash page: no window, store or game needed.

use super::helpers::*;
use super::model::*;
use super::prelude::*;
use crate::contracts::ModSource;
use crate::crash::{CandidateMatch, RuleCode};

fn record() -> CrashRecord {
    CrashRecord {
        directory: None,
        name: "current".to_string(),
        modified: String::new(),
        logs: Vec::new(),
        kind: RecordKind::CurrentLogs,
        has_crash_artifact: false,
    }
}

fn mod_entry(id: &str, name: &str) -> ModEntry {
    ModEntry {
        id: id.to_string(),
        game_id: "game".to_string(),
        name: name.to_string(),
        version: String::new(),
        supported_version: String::new(),
        path: None,
        archive_path: None,
        thumbnail_path: None,
        size_bytes: 0,
        workshop_id: None,
        source: ModSource::Local,
        description: String::new(),
        tags: Vec::new(),
        enabled: true,
        in_playset: false,
        unregistered: false,
        warning: None,
    }
}

fn evidence(id: &str, kind: EvidenceKind, candidates: Vec<CandidateMatch>) -> RecordEvidence {
    RecordEvidence {
        id: id.to_string(),
        kind,
        path: PathBuf::from("logs/game.log"),
        excerpt: String::new(),
        sources: Vec::new(),
        candidates,
        code: RuleCode::default(),
        strength: EvidenceStrength::Unknown,
        severity: FindingSeverity::default(),
        is_crash: false,
        summary: String::new(),
        recommendation: String::new(),
        line: 0,
        files: Vec::new(),
        occurrences: 0,
        corroborated_by: Vec::new(),
    }
}

fn candidate(entry: ModEntry, confidence: &str) -> CandidateMatch {
    CandidateMatch {
        entry,
        reasons: vec![MatchReason::ModId],
        confidence: confidence.to_string(),
    }
}

fn launch_session(before: &str, after: &str) -> crate::launch::session::LaunchSession {
    crate::launch::session::LaunchSession {
        game_id: "game".to_string(),
        load_file: PathBuf::from("load.txt"),
        backup: None,
        revision_before: before.to_string(),
        revision_after: after.to_string(),
        pid: Some(1),
        mode: crate::launch::session::ApplyMode::Manual,
        state: crate::launch::session::SessionState::Running,
        started_at: "2026-12-20 10:00".to_string(),
        note: None,
    }
}

#[::core::prelude::v1::test]
fn no_evidence_never_claims_the_game_is_clean() {
    let report = RecordAnalysis::default();
    let verdict = crash_conclusion(&report, &record(), None, Lang::Zh);
    assert_eq!(verdict.tone, Tone::Neutral);
    assert!(!verdict.headline.contains("没有崩溃"));
    assert!(!verdict.next_step.is_empty());
}

#[::core::prelude::v1::test]
fn each_verdict_has_a_distinct_non_empty_headline() {
    let verdicts = [
        AnalysisVerdict::CrashDetected,
        AnalysisVerdict::CrashArtifactWithoutDirectEvidence,
        AnalysisVerdict::AnomaliesWithoutCrash,
        AnalysisVerdict::HintsOnly,
        AnalysisVerdict::NoEvidence,
    ];
    let mut headlines = Vec::new();
    for value in verdicts {
        let report = RecordAnalysis {
            verdict: value,
            ..Default::default()
        };
        let verdict = crash_conclusion(&report, &record(), None, Lang::En);
        assert!(!verdict.headline.trim().is_empty());
        headlines.push(verdict.headline);
    }
    assert_eq!(headlines.len(), 5);
    for (index, headline) in headlines.iter().enumerate() {
        assert!(!headlines[..index].contains(headline));
    }
    let detected = crash_conclusion(
        &RecordAnalysis {
            verdict: AnalysisVerdict::CrashDetected,
            ..Default::default()
        },
        &record(),
        None,
        Lang::Zh,
    );
    assert_eq!(detected.tone, Tone::Red);
}

#[::core::prelude::v1::test]
fn a_recommendation_becomes_the_next_step() {
    let report = RecordAnalysis {
        verdict: AnalysisVerdict::CrashDetected,
        recommendations: vec!["禁用最近更新的 Mod 后重试".to_string()],
        ..Default::default()
    };
    let verdict = crash_conclusion(&report, &record(), None, Lang::Zh);
    assert_eq!(verdict.next_step, "禁用最近更新的 Mod 后重试");
    assert!(!verdict.next_done);
}

#[::core::prelude::v1::test]
fn missing_runtime_data_is_unknown_not_clean() {
    let without_runtime = runtime_facts(None, Lang::Zh);
    assert!(without_runtime
        .iter()
        .all(|fact| fact.value.contains("未知")));
    let empty = CrashRuntime::default();
    let facts = runtime_facts(Some(&empty), Lang::Zh);
    assert!(facts.iter().any(|fact| fact.value.contains("未知")));
}

#[::core::prelude::v1::test]
fn runtime_facts_separate_written_restored_and_external_change() {
    let current = |revision: Option<&str>| CrashRuntime {
        available: true,
        session: Some(launch_session("before", "after")),
        load_revision: revision.map(str::to_string),
        ..Default::default()
    };
    let value = |runtime: &CrashRuntime| {
        runtime_facts(Some(runtime), Lang::Zh)
            .into_iter()
            .find(|fact| fact.label == "当前加载文件")
            .map(|fact| (fact.value, fact.tone))
            .expect("current load file fact")
    };
    assert!(value(&current(Some("after"))).0.contains("写入"));
    assert!(value(&current(Some("before"))).0.contains("恢复"));
    let external = value(&current(Some("other")));
    assert!(external.0.contains("外部变化"));
    assert_eq!(external.1, Tone::Gold);
    assert!(value(&current(None)).0.contains("未知"));
}

#[::core::prelude::v1::test]
fn motion_seed_follows_direction_and_continues_mid_flight() {
    assert_eq!(section_motion_seed(1.0, 0.0, 0.0, 1.0), (0.0, SECTION_TRAVEL));
    assert_eq!(section_motion_seed(1.0, 0.0, 0.0, -1.0), (0.0, -SECTION_TRAVEL));
    let (from, offset) = section_motion_seed(0.5, 0.0, SECTION_TRAVEL, -1.0);
    assert!((from - 0.5).abs() < f32::EPSILON);
    assert!((offset - SECTION_TRAVEL * 0.5).abs() < f32::EPSILON);
}

#[::core::prelude::v1::test]
fn suspects_merge_by_mod_id_and_sort_by_confidence() {
    let report = RecordAnalysis {
        evidence: vec![
            evidence(
                "one",
                EvidenceKind::Exception,
                vec![candidate(mod_entry("mod/a", "Alpha"), "medium")],
            ),
            evidence(
                "two",
                EvidenceKind::ScriptError,
                vec![
                    candidate(mod_entry("mod/a", "Alpha"), "high"),
                    candidate(mod_entry("mod/b", "Beta"), "low"),
                ],
            ),
        ],
        ..Default::default()
    };
    let suspects = collect_suspects(&report);
    assert_eq!(suspects.len(), 2);
    assert_eq!(suspects[0].entry.id, "mod/a");
    assert_eq!(suspects[0].confidence, "high");
    assert_eq!(suspects[0].evidence.len(), 2);
    assert_eq!(suspects[1].entry.id, "mod/b");
}

#[::core::prelude::v1::test]
fn repeated_evidence_folds_on_rule_and_file() {
    let first = evidence("one", EvidenceKind::LogError, Vec::new());
    let second = evidence("two", EvidenceKind::LogError, Vec::new());
    let mut other = evidence("three", EvidenceKind::LogError, Vec::new());
    other.path = PathBuf::from("logs/other.log");
    assert_eq!(evidence_group_key(&first), evidence_group_key(&second));
    assert_ne!(evidence_group_key(&first), evidence_group_key(&other));
}

#[::core::prelude::v1::test]
fn preview_keeps_long_lines_intact_for_copy() {
    let long = format!("mods/very-long-name/{}.txt: unbroken-error", "a".repeat(500));
    let source = format!("first\n{long}\nlast");
    let tail = tail_lines(&source, 2);
    assert_eq!(tail, format!("{long}\nlast"));
    assert!(tail.contains(&"a".repeat(500)));
    assert!(!tail.contains('…'));
}