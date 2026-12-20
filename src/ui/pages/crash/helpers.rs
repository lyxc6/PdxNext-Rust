//! Crash record formatting, verdict projection, suspect collection and runtime facts.

use super::model::*;
use super::prelude::*;

pub(super) fn table_head(width: f32, label: impl Into<SharedString>) -> TableHead {
    TableHead::new()
        .w(px(width))
        .child(styled_text(label, TextKind::Tiny, theme::MUTED(), true))
}

/// A single-line label that never pushes its parent wider than the viewport.
pub(super) fn clipped_line(text: impl Into<SharedString>, tone: u32, mono: bool, strong: bool) -> Div {
    let label = if mono {
        mono_muted(text)
    } else {
        styled_text(text, TextKind::Small, tone, strong)
    };
    div()
        .min_w_0()
        .flex_1()
        .overflow_hidden()
        .child(label.min_w_0().whitespace_nowrap().text_ellipsis())
}

/// A pill-shaped section title. It is deliberately a label, not a second page
/// heading; the shell owns the route title.
pub(super) fn section_label(lang: Lang, zh: &'static str, en: &'static str) -> Label {
    styled_text(pick(lang, zh, en), TextKind::H3, theme::TEXT(), true)
}

/// Native hover hint used only as supplementary aid. The full text always has
/// a visible copy action so keyboard users never depend on hovering.
pub(super) fn short_hint(full: String) -> SharedString {
    ellipsize(&full, 140).into()
}

/// The log line, shortened on screen with a bounded tooltip for full text.
pub(super) fn excerpt_line(item: &RecordEvidence) -> AnyElement {
    let full = item.excerpt.clone();
    div()
        .id(format!("crash-excerpt:{}", item.id))
        .min_w_0()
        .w_full()
        .when(!full.trim().is_empty(), |cell| {
            cell.tooltip(move |window, cx| Tooltip::new(short_hint(full.clone())).build(window, cx))
        })
        .child(
            mono_text(ellipsize(&item.excerpt, 180))
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis(),
        )
        .into_any_element()
}

/// The mods one evidence item points at, as one bounded line.
pub(super) fn candidate_names(item: &RecordEvidence, lang: Lang, max_chars: usize) -> String {
    ellipsize(&candidate_list(item, lang), max_chars)
}

/// Every candidate mod name of one evidence item, unshortened.
pub(super) fn candidate_list(item: &RecordEvidence, lang: Lang) -> String {
    if item.candidates.is_empty() {
        return pick(lang, "未知（未匹配到 Mod）", "Unknown (no matching mod)").to_string();
    }
    let separator = match lang {
        Lang::Zh => "、",
        Lang::En => ", ",
    };
    item.candidates
        .iter()
        .map(|candidate| candidate.entry.name.clone())
        .collect::<Vec<_>>()
        .join(separator)
}

/// Candidate mods with a bounded native tooltip.
pub(super) fn candidates_line(item: &RecordEvidence, lang: Lang, max_chars: usize) -> AnyElement {
    let full = candidate_list(item, lang);
    let shown = candidate_names(item, lang, max_chars);
    let no_match = item.candidates.is_empty();
    div()
        .id(format!("crash-mods:{}", item.id))
        .min_w_0()
        .when(!no_match, |cell| {
            cell.tooltip(move |window, cx| Tooltip::new(short_hint(full.clone())).build(window, cx))
        })
        .child(
            styled_text(shown, TextKind::Small, theme::MUTED(), false)
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis(),
        )
        .into_any_element()
}

/// Merge every candidate that points at the same mod into one entry.
pub(super) fn collect_suspects(report: &RecordAnalysis) -> Vec<SuspectMod> {
    let mut suspects: Vec<SuspectMod> = Vec::new();
    for item in &report.evidence {
        for candidate in &item.candidates {
            let position = suspects
                .iter()
                .position(|suspect| suspect.entry.id.eq_ignore_ascii_case(&candidate.entry.id));
            let index = match position {
                Some(index) => index,
                None => {
                    suspects.push(SuspectMod {
                        entry: candidate.entry.clone(),
                        confidence: candidate.confidence.clone(),
                        reasons: Vec::new(),
                        evidence: Vec::new(),
                    });
                    suspects.len() - 1
                }
            };
            let suspect = &mut suspects[index];
            if confidence_rank(&candidate.confidence) > confidence_rank(&suspect.confidence) {
                suspect.confidence = candidate.confidence.clone();
            }
            for reason in &candidate.reasons {
                if !suspect.reasons.contains(reason) {
                    suspect.reasons.push(reason.clone());
                }
            }
            if !suspect.evidence.contains(&item.kind) {
                suspect.evidence.push(item.kind);
            }
        }
    }
    suspects.sort_by(|left, right| {
        confidence_rank(&right.confidence)
            .cmp(&confidence_rank(&left.confidence))
            .then_with(|| right.evidence.len().cmp(&left.evidence.len()))
            .then_with(|| left.entry.name.cmp(&right.entry.name))
    });
    suspects
}

/// Evidence that was actually classified as a crash cause, not just a hint.
pub(super) fn crash_evidence(report: &RecordAnalysis) -> Vec<&RecordEvidence> {
    report
        .evidence
        .iter()
        .filter(|item| item.is_crash || item.kind == EvidenceKind::Exception)
        .collect()
}

/// Database override evidence. These entries are conflict observations, not
/// automatic proof of a crash cause.
pub(super) fn conflict_evidence(report: &RecordAnalysis) -> Vec<&RecordEvidence> {
    report
        .evidence
        .iter()
        .filter(|item| item.kind == EvidenceKind::DatabaseOverride)
        .collect()
}

pub(super) fn evidence_strength_label(strength: EvidenceStrength, lang: Lang) -> &'static str {
    match (strength, lang) {
        (EvidenceStrength::Direct, Lang::Zh) => "直接证据",
        (EvidenceStrength::Direct, Lang::En) => "Direct",
        (EvidenceStrength::Corroborated, Lang::Zh) => "多源印证",
        (EvidenceStrength::Corroborated, Lang::En) => "Corroborated",
        (EvidenceStrength::Indirect, Lang::Zh) => "间接线索",
        (EvidenceStrength::Indirect, Lang::En) => "Indirect",
        (EvidenceStrength::Hint, Lang::Zh) => "提示",
        (EvidenceStrength::Hint, Lang::En) => "Hint",
        (EvidenceStrength::Unknown, Lang::Zh) => "证据强度未知",
        (EvidenceStrength::Unknown, Lang::En) => "Unknown strength",
    }
}

pub(super) fn evidence_strength_tone(strength: EvidenceStrength) -> BadgeTone {
    match strength {
        EvidenceStrength::Direct => BadgeTone::Red,
        EvidenceStrength::Corroborated => BadgeTone::Gold,
        EvidenceStrength::Indirect => BadgeTone::Purple,
        EvidenceStrength::Hint => BadgeTone::Neutral,
        EvidenceStrength::Unknown => BadgeTone::Neutral,
    }
}

pub(super) fn severity_label(severity: FindingSeverity, lang: Lang) -> &'static str {
    match (severity, lang) {
        (FindingSeverity::Critical, Lang::Zh) => "严重",
        (FindingSeverity::Critical, Lang::En) => "Critical",
        (FindingSeverity::Warning, Lang::Zh) => "警告",
        (FindingSeverity::Warning, Lang::En) => "Warning",
        (FindingSeverity::Info, Lang::Zh) => "提示",
        (FindingSeverity::Info, Lang::En) => "Info",
    }
}

pub(super) fn severity_tone(severity: FindingSeverity) -> BadgeTone {
    match severity {
        FindingSeverity::Critical => BadgeTone::Red,
        FindingSeverity::Warning => BadgeTone::Gold,
        FindingSeverity::Info => BadgeTone::Neutral,
    }
}

/// The first screen headline and next action, derived only from the real
/// analysis verdict, observed evidence and scope limits.
pub(super) fn crash_conclusion(
    report: &RecordAnalysis,
    record: &CrashRecord,
    runtime: Option<&CrashRuntime>,
    lang: Lang,
) -> CrashVerdict {
    let suspect_count = collect_suspects(report).len();
    let unknown_lookup = report.supplements.is_empty()
        && report.verdict == AnalysisVerdict::NoEvidence
        && runtime.is_none();
    let (headline, tone) = match report.verdict {
        AnalysisVerdict::CrashDetected => (
            pick(lang, "检测到真实崩溃，存在直接证据", "Real crash detected with direct evidence"),
            Tone::Red,
        ),
        AnalysisVerdict::CrashArtifactWithoutDirectEvidence => (
            pick(
                lang,
                "有崩溃产物，但直接证据不足",
                "Crash artifact exists, but direct evidence is insufficient",
            ),
            Tone::Gold,
        ),
        AnalysisVerdict::AnomaliesWithoutCrash => (
            pick(
                lang,
                "发现日志异常，尚不足以判定为崩溃",
                "Log anomalies found; not enough evidence of a crash",
            ),
            Tone::Gold,
        ),
        AnalysisVerdict::HintsOnly => (
            pick(
                lang,
                "仅有普通覆盖或版本提示，不构成崩溃结论",
                "Only ordinary override/version hints; no crash conclusion",
            ),
            Tone::Neutral,
        ),
        AnalysisVerdict::NoEvidence => {
            if record.kind == RecordKind::CurrentLogs && record.logs.iter().all(|log| log.kind == "minidump") {
                (
                    pick(lang, "当前记录只有转储文件，无法仅凭它判定原因", "This record only contains a dump; the cause is unknown"),
                    Tone::Neutral,
                )
            } else {
                (
                    pick(lang, "本次扫描未找到可用崩溃证据", "No usable crash evidence in this scan"),
                    Tone::Neutral,
                )
            }
        }
    };
    let reason = if report.summary.trim().is_empty() {
        if unknown_lookup {
            pick(lang, "证据索引未接入，未知项保持未知。", "The evidence index is not attached; unknowns remain unknown.").to_string()
        } else if report.evidence.is_empty() {
            pick(lang, "没有命中的错误块，因此不能归因。", "No error block matched, so no cause can be attributed.").to_string()
        } else {
            report.evidence[0].summary.clone()
        }
    } else {
        report.summary.clone()
    };
    let (next_step, next_done) = next_step(report, suspect_count, runtime, lang);
    CrashVerdict {
        headline: headline.to_string(),
        reason,
        tone,
        next_step,
        next_done,
    }
}

fn next_step(
    report: &RecordAnalysis,
    suspect_count: usize,
    runtime: Option<&CrashRuntime>,
    lang: Lang,
) -> (String, bool) {
    if report.recommendations.first().is_some_and(|tip| !tip.trim().is_empty()) {
        let recommendation = report.recommendations[0].clone();
        return (recommendation, false);
    }
    if suspect_count > 0 {
        return (
            match lang {
                Lang::Zh => format!("先核对 {suspect_count} 个疑似 Mod 的命中依据，再到 Mod 库隔离验证。"),
                Lang::En => format!("Check the hit evidence for {suspect_count} suspect mod(s), then isolate them in Mod Library."),
            },
            false,
        );
    }
    if report.scope.files_truncated > 0 || report.truncated_logs > 0 {
        return (
            pick(lang, "大文件仅扫描尾部；先查看原日志定位崩溃前后完整上下文。", "Large files were tail-scanned; open the source log for full context.").to_string(),
            false,
        );
    }
    if runtime.is_some_and(|facts| facts.session.is_some()) {
        return (
            pick(lang, "已有启动前加载配置快照；可在“运行变化”核对当前配置是否被改写。", "A pre-launch load snapshot exists; compare it under Run changes.").to_string(),
            false,
        );
    }
    (
        pick(lang, "记录当前分析或在复现前后对比；缺少运行基线时不会推测原因。", "Keep this analysis or reproduce the issue; without a baseline no cause is guessed.").to_string(),
        true,
    )
}

/// Real runtime facts from store-backed playset/session data. Missing data is
/// reported as unknown rather than as a clean bill of health.
pub(super) fn runtime_facts(runtime: Option<&CrashRuntime>, lang: Lang) -> Vec<RuntimeFact> {
    let unknown = pick(lang, "未知（尚无记录）", "Unknown (no record)").to_string();
    let unavailable = pick(lang, "未知（读取未完成）", "Unknown (not loaded)").to_string();
    let Some(facts) = runtime else {
        return vec![
            RuntimeFact { label: pick(lang, "启动前加载文件快照", "Pre-launch load snapshot"), value: unavailable.clone(), tone: Tone::Neutral },
            RuntimeFact { label: pick(lang, "当前加载文件", "Current load file"), value: unavailable.clone(), tone: Tone::Neutral },
            RuntimeFact { label: pick(lang, "激活播放集", "Active playset"), value: unavailable, tone: Tone::Neutral },
        ];
    };
    let playset = facts.active_playset.clone().unwrap_or(unknown.clone());
    let session = match &facts.session {
        None => RuntimeFact {
            label: pick(lang, "启动前加载文件快照", "Pre-launch load snapshot"),
            value: unknown,
            tone: Tone::Neutral,
        },
        Some(session) => {
            let state = match session.state {
                crate::launch::session::SessionState::Prepared => pick(lang, "已准备，尚未运行", "Prepared, not running"),
                crate::launch::session::SessionState::Running => pick(lang, "游戏运行中，快照保留", "Game running, snapshot kept"),
                crate::launch::session::SessionState::Restored => pick(lang, "已恢复", "Restored"),
                crate::launch::session::SessionState::Conflict => pick(lang, "加载文件被外部改写", "Load file changed externally"),
                crate::launch::session::SessionState::Failed => pick(lang, "恢复失败", "Restore failed"),
            };
            RuntimeFact {
                label: pick(lang, "启动前加载文件快照", "Pre-launch load snapshot"),
                value: state.to_string(),
                tone: if session.state == crate::launch::session::SessionState::Conflict { Tone::Gold } else { Tone::Neutral },
            }
        }
    };
    let current = match facts.session.as_ref() {
        Some(session) => {
            let live = facts.load_revision.as_deref();
            if live.is_none() {
                RuntimeFact { label: pick(lang, "当前加载文件", "Current load file"), value: unavailable, tone: Tone::Neutral }
            } else if live == Some(session.revision_after.as_str()) {
                let changed = session.revision_before != session.revision_after;
                RuntimeFact {
                    label: pick(lang, "当前加载文件", "Current load file"),
                    value: if changed { pick(lang, "已由启动写入新配置", "New configuration written by launch").to_string() } else { pick(lang, "与启动前一致", "Unchanged since launch").to_string() },
                    tone: Tone::Neutral,
                }
            } else if live == Some(session.revision_before.as_str()) {
                RuntimeFact { label: pick(lang, "当前加载文件", "Current load file"), value: pick(lang, "内容已恢复为启动前状态", "Restored to pre-launch content").to_string(), tone: Tone::Neutral }
            } else {
                RuntimeFact { label: pick(lang, "当前加载文件", "Current load file"), value: pick(lang, "已发生外部变化，原因未知", "Changed externally; cause unknown").to_string(), tone: Tone::Gold }
            }
        }
        None => RuntimeFact { label: pick(lang, "当前加载文件", "Current load file"), value: if facts.load_revision.is_some() { pick(lang, "存在，但无启动快照可比", "Present, but no launch snapshot to compare").to_string() } else { unavailable }, tone: Tone::Neutral },
    };
    vec![session, current, RuntimeFact { label: pick(lang, "激活播放集", "Active playset"), value: playset, tone: Tone::Neutral }]
}

/// Actual Mod-library differences for the active playset when it could be read.
pub(super) fn conflict_summary(runtime: Option<&CrashRuntime>, lang: Lang) -> Option<String> {
    let diff = runtime?.diff.as_ref()?;
    Some(format!(
        "{} {} · {} {} · {} {} · {} {}",
        pick(lang, "缺失", "missing"), diff.missing,
        pick(lang, "未启用", "disabled"), diff.disabled,
        pick(lang, "版本不同", "version diff"), diff.version_mismatch,
        pick(lang, "无法判断", "unknown"), diff.unknown,
    ))
}

/// The fold/panel transition: a 120 ms fade with horizontal 8 DIP travel.
pub(super) fn fold_spec() -> motion::MotionSpec {
    motion::MotionSpec::fade_slide(6.0)
}

pub(super) fn panel_spec() -> motion::MotionSpec {
    motion::MotionSpec::preset(motion::MotionPreset::Quick).easing(motion::Easing::EaseInOut)
}

pub(super) fn confidence_rank(confidence: &str) -> u8 {
    match confidence {
        "high" => 3,
        "medium" => 2,
        _ => 1,
    }
}

pub(super) fn confidence_label(confidence: &str, lang: Lang) -> &'static str {
    match (confidence, lang) {
        ("high", Lang::Zh) => "置信度高",
        ("high", Lang::En) => "High confidence",
        ("medium", Lang::Zh) => "置信度中",
        ("medium", Lang::En) => "Medium confidence",
        (_, Lang::Zh) => "置信度低",
        (_, Lang::En) => "Low confidence",
    }
}

pub(super) fn confidence_tone(confidence: &str) -> BadgeTone {
    match confidence {
        "high" => BadgeTone::Green,
        "medium" => BadgeTone::Gold,
        _ => BadgeTone::Neutral,
    }
}

pub(super) fn evidence_label(kind: EvidenceKind, lang: Lang) -> &'static str {
    match (kind, lang) {
        (EvidenceKind::Exception, Lang::Zh) => "游戏异常",
        (EvidenceKind::Exception, Lang::En) => "Exception",
        (EvidenceKind::DatabaseOverride, Lang::Zh) => "数据库定义覆盖",
        (EvidenceKind::DatabaseOverride, Lang::En) => "DB override",
        (EvidenceKind::ScriptError, Lang::Zh) => "脚本错误",
        (EvidenceKind::ScriptError, Lang::En) => "Script error",
        (EvidenceKind::LogError, Lang::Zh) => "日志错误",
        (EvidenceKind::LogError, Lang::En) => "Log error",
    }
}

pub(super) fn evidence_tone(kind: EvidenceKind) -> BadgeTone {
    match kind {
        EvidenceKind::Exception => BadgeTone::Red,
        EvidenceKind::DatabaseOverride => BadgeTone::Gold,
        EvidenceKind::ScriptError => BadgeTone::Purple,
        EvidenceKind::LogError => BadgeTone::Neutral,
    }
}

/// Where the mod lives: a folder on disk, a compressed archive, or both.
pub(super) fn suspect_ownership(entry: &ModEntry, lang: Lang) -> Option<String> {
    let archive = entry.archive_path.as_ref().map(|path| match lang {
        Lang::Zh => format!("压缩包· {}", file_name(path)),
        Lang::En => format!("Archive · {}", file_name(path)),
    });
    let folder = entry.path.as_ref().map(|path| match lang {
        Lang::Zh => format!("目录 · {}", path.to_string_lossy().replace('\\', "/")),
        Lang::En => format!("Folder · {}", path.to_string_lossy().replace('\\', "/")),
    });
    match (archive, folder) {
        (Some(archive), Some(folder)) => Some(format!("{archive} · {folder}")),
        (Some(archive), None) => Some(archive),
        (None, Some(folder)) => Some(folder),
        (None, None) => None,
    }
}

pub(super) fn crash_record_name(record: &CrashRecord, lang: Lang) -> String {
    if record.directory.is_none() {
        pick(lang, "当前游戏日志", "Current game logs").to_string()
    } else {
        record.name.clone()
    }
}

/// The short form of an ISO timestamp, `MM-DD HH:MM`.
pub(super) fn short_time(value: &str) -> String {
    let Some(date) = value.get(5..10) else {
        return value.to_string();
    };
    let Some(time) = value.get(11..16) else {
        return value.to_string();
    };
    format!("{date} {time}")
}

pub(super) fn describe_match(reason: &MatchReason, lang: Lang) -> String {
    match reason {
        MatchReason::File(path) => format!("{} {path}", pick(lang, "文件命中", "Contains")),
        MatchReason::ArchiveEntry(path) => {
            format!("{} {path}", pick(lang, "包内条目", "Archive entry"))
        }
        MatchReason::ModPath => pick(lang, "日志引用 Mod 路径", "Log references mod path").into(),
        MatchReason::ArchivePath => {
            pick(lang, "日志引用压缩包路径", "Log references archive path").into()
        }
        MatchReason::ModId => pick(lang, "日志引用 Mod 标识", "Log references mod ID").into(),
        MatchReason::FolderName => {
            pick(lang, "日志出现文件夹名称", "Log mentions folder name").into()
        }
        MatchReason::ModName => pick(lang, "日志出现 Mod 名称", "Log mentions mod name").into(),
    }
}

pub(super) fn open_crash_target(target: &str) -> std::io::Result<()> {
    std::process::Command::new("explorer.exe")
        .arg(target)
        .spawn()
        .map(|_| ())
}

pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Keep only the last `lines` lines, but preserve each kept line byte-for-byte
/// so long paths, unbroken strings and error text stay fully copyable.
pub(super) fn tail_lines(text: &str, lines: usize) -> String {
    let mut tail: Vec<&str> = text
        .trim_end_matches('\n')
        .rsplit('\n')
        .take(lines)
        .collect();
    tail.reverse();
    tail.join("\n")
}
/// Short verdict label for the summary card.
pub(super) fn verdict_label(verdict: AnalysisVerdict, lang: Lang) -> &'static str {
    match (verdict, lang) {
        (AnalysisVerdict::CrashDetected, Lang::Zh) => "检测到崩溃",
        (AnalysisVerdict::CrashDetected, Lang::En) => "Crash detected",
        (AnalysisVerdict::CrashArtifactWithoutDirectEvidence, Lang::Zh) => "产物存在·证据不足",
        (AnalysisVerdict::CrashArtifactWithoutDirectEvidence, Lang::En) => "Artifact only",
        (AnalysisVerdict::AnomaliesWithoutCrash, Lang::Zh) => "日志异常·未证实崩溃",
        (AnalysisVerdict::AnomaliesWithoutCrash, Lang::En) => "Anomalies only",
        (AnalysisVerdict::HintsOnly, Lang::Zh) => "仅有提示",
        (AnalysisVerdict::HintsOnly, Lang::En) => "Hints only",
        (AnalysisVerdict::NoEvidence, Lang::Zh) => "未发现证据",
        (AnalysisVerdict::NoEvidence, Lang::En) => "No evidence",
    }
}

/// Stable key for folding repeated evidence: same rule and same primary file.
pub(super) fn evidence_group_key(item: &RecordEvidence) -> String {
    format!("{}|{}", item.code.as_str(), item.path.to_string_lossy())
}

/// Human label for one Mod-library difference.
pub(super) fn mod_diff_state_label(state: crate::playsets::ModDiffState, lang: Lang) -> &'static str {
    use crate::playsets::ModDiffState as State;
    match (state, lang) {
        (State::InSync, Lang::Zh) => "一致",
        (State::InSync, Lang::En) => "In sync",
        (State::Disabled, Lang::Zh) => "未启用",
        (State::Disabled, Lang::En) => "Disabled",
        (State::Missing, Lang::Zh) => "缺失",
        (State::Missing, Lang::En) => "Missing",
        (State::VersionMismatch, Lang::Zh) => "版本不同",
        (State::VersionMismatch, Lang::En) => "Version differs",
        (State::Unknown, Lang::Zh) => "无法判断",
        (State::Unknown, Lang::En) => "Unknown",
    }
}

pub(super) fn mod_diff_state_tone(state: crate::playsets::ModDiffState) -> BadgeTone {
    use crate::playsets::ModDiffState as State;
    match state {
        State::InSync => BadgeTone::Green,
        State::Disabled => BadgeTone::Neutral,
        State::Missing => BadgeTone::Red,
        State::VersionMismatch => BadgeTone::Gold,
        State::Unknown => BadgeTone::Purple,
    }
}

pub(super) fn supplement_source_label(source: SupplementSource, lang: Lang) -> &'static str {
    match (source, lang) {
        (SupplementSource::ModIndex, Lang::Zh) => "Mod 索引",
        (SupplementSource::ModIndex, Lang::En) => "Mod index",
        (SupplementSource::RuntimeDiff, Lang::Zh) => "运行差异",
        (SupplementSource::RuntimeDiff, Lang::En) => "Runtime diff",
        (SupplementSource::Troubleshooting, Lang::Zh) => "排障",
        (SupplementSource::Troubleshooting, Lang::En) => "Troubleshooting",
        (SupplementSource::Unknown, Lang::Zh) => "补充分析",
        (SupplementSource::Unknown, Lang::En) => "Supplement",
    }
}

/// `path:line` for an evidence item, keeping the full path for copying.
pub(super) fn evidence_location(item: &RecordEvidence) -> String {
    let path = item.path.to_string_lossy().replace('\\', "/");
    if item.line > 0 {
        format!("{path}:{}", item.line)
    } else {
        path
    }
}