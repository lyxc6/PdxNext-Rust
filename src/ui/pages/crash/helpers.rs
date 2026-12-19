//! Crash record formatting, suspect collection and evidence helpers.

use super::prelude::*;
use super::model::*;

pub(super) fn table_head(width: f32, label: impl Into<SharedString>) -> TableHead {
    TableHead::new()
        .w(px(width))
        .child(styled_text(label, TextKind::Tiny, theme::MUTED(), true))
}

/// The log line, shortened on screen with the full text on hover.
pub(super) fn excerpt_line(item: &RecordEvidence) -> AnyElement {
    let full = item.excerpt.clone();
    div()
        .id(format!("crash-excerpt:{}", item.id))
        .min_w_0()
        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
        .child(mono_text(ellipsize(&item.excerpt, 90)))
        .into_any_element()
}

/// The mods one evidence item points at, as a single readable line.
pub(super) fn candidate_names(item: &RecordEvidence, lang: Lang, max_chars: usize) -> String {
    ellipsize(&candidate_list(item, lang), max_chars)
}

/// Every candidate mod name of one evidence item, unshortened.
pub(super) fn candidate_list(item: &RecordEvidence, lang: Lang) -> String {
    if item.candidates.is_empty() {
        return "…".to_string();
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

/// The candidate mods, shortened on screen with the full list on hover.
pub(super) fn candidates_line(item: &RecordEvidence, lang: Lang, max_chars: usize) -> AnyElement {
    let full = candidate_list(item, lang);
    div()
        .id(format!("crash-mods:{}", item.id))
        .min_w_0()
        .when(!item.candidates.is_empty(), |cell| {
            cell.tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
        })
        .child(styled_text(
            candidate_names(item, lang, max_chars),
            TextKind::Small,
            theme::MUTED(),
            false,
        ))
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
            suspect.evidence.push(item.kind);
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

/// The fold transition: a 160 ms ease-in-out fade that settles 6 DIP
/// (UI-SPEC §1.5).
pub(super) fn fold_spec() -> motion::MotionSpec {
    motion::MotionSpec::fade_slide(6.0)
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

/// Keep the tail of a log preview small enough to render.
pub(super) fn tail_lines(text: &str, lines: usize, chars: usize) -> String {
    let mut tail: Vec<String> = text
        .trim_end_matches('\n')
        .rsplit('\n')
        .take(lines)
        .map(|line| {
            let mut iterator = line.chars();
            let mut head = iterator.by_ref().take(chars).collect::<String>();
            if iterator.next().is_some() {
                head.push('…');
            }
            head
        })
        .collect();
    tail.reverse();
    tail.join("\n")
}
