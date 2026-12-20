//! Deterministic, locally redacted crash-analysis reports.
//!
//! Rendering is pure; exporting is the only write path and only runs when a
//! caller explicitly passes a target path. Nothing is uploaded.

use super::model::{AnalysisVerdict, RecordAnalysis, RecordEvidence, RecordKind};
use crate::contracts::{AppError, AppResult, GameInstallation};
use std::path::{Path, PathBuf};

pub(crate) const REDACTED: &str = "[已脱敏]";

fn home_segments(game: &GameInstallation) -> Vec<String> {
    let mut roots = Vec::new();
    let mut paths: Vec<&Path> = vec![
        &game.user_data_dir,
        &game.install_root,
        &game.mod_path,
        &game.dlc_path,
    ];
    if let Some(parent) = game.exe_path.parent() {
        paths.push(parent);
    }
    if let Some(parent) = game.launcher_settings_path.parent() {
        paths.push(parent);
    }
    for path in paths {
        for text in [
            path.to_string_lossy().replace('/', "\\"),
            path.to_string_lossy().replace('\\', "/"),
        ] {
            if text.len() >= 4 {
                roots.push(text);
            }
        }
    }
    roots.sort_by_key(|text| std::cmp::Reverse(text.len()));
    roots.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    roots
}

fn is_drive_absolute(text: &str, start: usize) -> bool {
    let bytes = text.as_bytes();
    start + 2 < bytes.len()
        && bytes[start].is_ascii_alphabetic()
        && bytes[start + 1] == b':'
        && (bytes[start + 2] == b'\\' || bytes[start + 2] == b'/')
}

fn replace_ci(haystack: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return haystack.to_string();
    }
    let lower = haystack.to_ascii_lowercase();
    let needle_lower = needle.to_ascii_lowercase();
    let mut output = String::with_capacity(haystack.len());
    let mut cursor = 0usize;
    while let Some(offset) = lower[cursor..].find(&needle_lower) {
        let start = cursor + offset;
        output.push_str(&haystack[cursor..start]);
        output.push_str(replacement);
        cursor = start + needle.len();
    }
    output.push_str(&haystack[cursor..]);
    output
}

fn redact_user_segment(text: &str) -> String {
    // Replace the user name in C:\Users\<name> or C:/Users/<name>.
    let mut output = String::new();
    let mut rest = text;
    let markers = ["\\users\\", "/users/"];
    loop {
        let mut found: Option<(usize, usize)> = None;
        let lower = rest.to_ascii_lowercase();
        for marker in markers {
            if let Some(pos) = lower.find(marker) {
                if found.map(|(best, _)| pos < best).unwrap_or(true) {
                    found = Some((pos, marker.len()));
                }
            }
        }
        let Some((pos, marker_len)) = found else {
            output.push_str(rest);
            break;
        };
        let after_marker = pos + marker_len;
        output.push_str(&rest[..after_marker]);
        let tail = &rest[after_marker..];
        let name_end = tail
            .char_indices()
            .find(|(_, ch)| *ch == '\\' || *ch == '/' || ch.is_whitespace() || matches!(*ch, '"' | '\'' | ')' | ']'))
            .map(|(index, _)| index)
            .unwrap_or(tail.len());
        if name_end > 0 {
            output.push_str("***");
            rest = &tail[name_end..];
        } else {
            rest = tail;
        }
    }
    output
}

fn redact_free_absolute_paths(text: &str) -> String {
    // Any remaining drive-letter path is mapped to a logical location. Keep
    // relative paths like common/scripted_effects/foo.txt untouched.
    let mut output = String::new();
    let mut rest = text;
    loop {
        let Some(pos) = rest.char_indices().find_map(|(index, _)| {
            let in_range = index + 3 <= rest.len();
            (in_range && is_drive_absolute(rest, index)).then_some(index)
        }) else {
            output.push_str(rest);
            break;
        };
        output.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let end = tail
            .char_indices()
            .find(|(index, ch)| {
                *index > 0
                    && (ch.is_whitespace()
                        || matches!(*ch, '"' | '\'' | '`' | '<' | '>' | '|' | ')' | ']' | ';' | ','))
            })
            .map(|(index, _)| index)
            .unwrap_or(tail.len());
        output.push_str("[本地绝对路径]");
        rest = &tail[end..];
    }
    output
}

fn redact_secrets(text: &str) -> String {
    let mut output = text.to_string();
    // Explicit bearer and app token prefixes.
    if output.contains("Bearer ") {
        let mut rebuilt = String::new();
        let mut rest = output.as_str();
        while let Some(pos) = rest.find("Bearer ") {
            rebuilt.push_str(&rest[..pos + "Bearer ".len()]);
            rebuilt.push_str("***");
            let after = &rest[pos + "Bearer ".len()..];
            let end = after
                .char_indices()
                .find(|(_, ch)| ch.is_whitespace() || matches!(*ch, '"' | '\'' | ',' | ')' | ']'))
                .map(|(index, _)| index)
                .unwrap_or(after.len());
            rest = &after[end..];
        }
        rebuilt.push_str(rest);
        output = rebuilt;
    }
    // MCP and common API-key token prefixes.
    for prefix in ["pdxmcp_", "sk-", "ghp_", "xoxb-", "AKIA"] {
        loop {
            let Some(pos) = output.find(prefix) else {
                break;
            };
            let after = &output[pos + prefix.len()..];
            let end = after
                .char_indices()
                .find(|(_, ch)| {
                    !(ch.is_ascii_alphanumeric() || matches!(*ch, '_' | '-' | '.'))
                })
                .map(|(index, _)| index)
                .unwrap_or(after.len());
            if end == 0 {
                break;
            }
            output.replace_range(pos..pos + prefix.len() + end, &format!("{prefix}***"));
        }
    }
    // URL userinfo (scheme://user:pass@host).
    let mut rebuilt = String::new();
    let mut rest = output.as_str();
    while let Some(scheme) = rest.find("://") {
        let after = &rest[scheme + 3..];
        let end = after
            .char_indices()
            .find(|(_, ch)| ch.is_whitespace() || matches!(*ch, '"' | '\'' | '<' | '>' | ')'))
            .map(|(index, _)| index)
            .unwrap_or(after.len());
        let authority = &after[..end];
        if let Some(at) = authority.rfind('@') {
            rebuilt.push_str(&rest[..scheme + 3]);
            rebuilt.push_str("***");
            rebuilt.push_str(&after[at..]);
            rest = &after[end..];
        } else {
            rebuilt.push_str(&rest[..scheme + 3]);
            rest = after;
        }
    }
    rebuilt.push_str(rest);
    output = rebuilt;

    // Key/value pairs: password=, token=, api_key=, secret= and JSON/YAML forms.
    let keys = [
        "password",
        "passwd",
        "token",
        "api_key",
        "apikey",
        "access_key",
        "secret",
        "authorization",
    ];
    let mut rebuilt = String::new();
    let mut rest = output.as_str();
    loop {
        let lower = rest.to_ascii_lowercase();
        let found = keys
            .iter()
            .filter_map(|key| {
                let pos = lower.find(key)?;
                // Do not redact lowercase prose such as "error: no ...".
                let boundary_ok = pos == 0
                    || lower[..pos]
                        .chars()
                        .next_back()
                        .is_some_and(|ch| !ch.is_ascii_alphanumeric() && ch != '_');
                boundary_ok.then_some((pos, key.len()))
            })
            .min_by_key(|(pos, _)| *pos);
        let Some((pos, key_len)) = found else {
            rebuilt.push_str(rest);
            break;
        };
        let after_key = &rest[pos + key_len..];
        let trimmed = after_key.trim_start();
        let Some(separator) = trimmed.chars().next().filter(|ch| *ch == '=' || *ch == ':') else {
            rebuilt.push_str(&rest[..pos + key_len]);
            rest = after_key;
            continue;
        };
        let after_sep = &trimmed[separator.len_utf8()..];
        let had_space = after_key.len() != trimmed.len();
        // Only redact an adjacent value, not an arbitrary prose colon.
        if !had_space && separator == ':' {
            rebuilt.push_str(&rest[..pos + key_len]);
            rest = after_key;
            continue;
        }
        // Only redact `key=value` or JSON `"key": value`; a prose colon with an
        // arbitrary sentence is left untouched.
        let quoted_key = pos > 0 && rest.as_bytes().get(pos - 1) == Some(&b'"');
        if separator == ':' && !quoted_key && !had_space {
            rebuilt.push_str(&rest[..pos + key_len]);
            rest = after_key;
            continue;
        }
        let value_trim = after_sep.trim_start();
        let value_end = value_trim
            .char_indices()
            .find(|(_, ch)| {
                ch.is_whitespace() || matches!(*ch, '&' | ';' | ',' | '"' | '\'' | '}' | ')')
            })
            .map(|(index, _)| index)
            .unwrap_or(value_trim.len());
        let leading_space = &after_sep[..after_sep.len() - value_trim.len()];
        rebuilt.push_str(&rest[..pos + key_len]);
        rebuilt.push_str(leading_space);
        rebuilt.push(separator);
        rebuilt.push_str("***");
        rest = &value_trim[value_end..];
    }
    output = rebuilt;

    // Email addresses.
    let mut rebuilt = String::new();
    let mut rest = output.as_str();
    while let Some(at) = rest.find('@') {
        let before = &rest[..at];
        let start = before
            .char_indices()
            .rev()
            .find(|(_, ch)| {
                ch.is_whitespace() || matches!(*ch, '(' | '"' | '\'' | '<' | ':' | ',' | ';' | '[' | '{')
            })
            .map(|(index, ch)| index + ch.len_utf8())
            .unwrap_or(0);
        let after = &rest[at + 1..];
        let end = after
            .char_indices()
            .find(|(_, ch)| {
                ch.is_whitespace() || matches!(*ch, '"' | '\'' | ')' | ']' | '}' | ',' | ';' | '>' | '<')
            })
            .map(|(index, _)| index)
            .unwrap_or(after.len());
        if start < at && end > 0 {
            rebuilt.push_str(&rest[..start]);
            rebuilt.push_str(REDACTED);
            rest = &after[end..];
        } else {
            rebuilt.push_str(&rest[..at + 1]);
            rest = after;
        }
    }
    rebuilt.push_str(rest);
    rebuilt
}

/// Redact user paths, other local absolute paths, credentials and emails.
/// Safe for report text and evidence excerpts; relative script paths survive.
pub fn redact_for_report(text: &str, game: &GameInstallation) -> String {
    let mut output = text.replace('\r', "").replace('\t', " ");
    for root in home_segments(game) {
        output = replace_ci(&output, &root, "[本地目录]");
    }
    let mod_markers = [
        (game.mod_path.to_string_lossy().replace('\\', "/"), "[Mod 目录]"),
        (game.mod_path.to_string_lossy().replace('/', "\\"), "[Mod 目录]"),
    ];
    for (marker, replacement) in mod_markers {
        if marker.len() >= 4 {
            output = replace_ci(&output, &marker, replacement);
        }
    }
    output = redact_user_segment(&output);
    output = redact_free_absolute_paths(&output);
    redact_secrets(&output)
}

fn relative_display(path: &Path, game: &GameInstallation) -> String {
    for root in [&game.user_data_dir, &game.install_root, &game.mod_path] {
        if let Ok(relative) = path.strip_prefix(root) {
            return relative.to_string_lossy().replace('\\', "/");
        }
    }
    if path.is_relative() {
        return path.to_string_lossy().replace('\\', "/");
    }
    let text = path.to_string_lossy().replace('\\', "/");
    // Keep only stable tail components. Redact further below.
    if let Some(directory) = path.parent() {
        if let Some(name) = path.file_name() {
            let _ = directory;
            return format!("[本地位置]/{name}", name = name.to_string_lossy());
        }
    }
    text
}

fn evidence_location(evidence: &RecordEvidence, game: &GameInstallation) -> String {
    let relative = relative_display(&evidence.path, game);
    let mut location = redact_for_report(&relative, game);
    if evidence.line > 0 {
        location.push(':');
        location.push_str(&evidence.line.to_string());
    }
    location
}

fn render_evidence(
    out: &mut String,
    index: usize,
    item: &RecordEvidence,
    game: &GameInstallation,
) {
    let location = evidence_location(item, game);
    out.push_str(&format!(
        "### 证据 {index} · {} · {}\n\n- 规则码：`{}`\n- 可信度：{}；严重度：{}；判定崩溃：{}\n- 来源：{}（第 {} 行）；去重出现次数：{}\n- 结论：{}\n- 建议：{}\n",
        item.strength.label_zh(),
        item.severity.label_zh(),
        item.code.as_str(),
        item.strength.label_zh(),
        item.severity.as_str(),
        if item.is_crash { "是" } else { "否" },
        location,
        if item.line > 0 { item.line } else { 0 },
        item.occurrences.max(1),
        redact_for_report(&item.summary, game),
        redact_for_report(&item.recommendation, game),
    ));
    if item.files.len() > 1 {
        out.push_str("- 其他来源文件：\n");
        for file in item.files.iter().skip(1) {
            out.push_str(&format!(
                "  - {}:{}（第 {} 行）\n",
                redact_for_report(
                    &relative_display(&file.path, game),
                    game
                ),
                file.line,
                file.line
            ));
        }
    }
    if !item.sources.is_empty() {
        let sources = item
            .sources
            .iter()
            .map(|source| redact_for_report(source, game))
            .collect::<Vec<_>>()
            .join("、");
        out.push_str(&format!("- 脚本定位：{sources}\n"));
    }
    if !item.corroborated_by.is_empty() {
        out.push_str(&format!(
            "- 多源印证：{} 条独立证据\n",
            item.corroborated_by.len()
        ));
    }
    let excerpt = redact_for_report(&item.excerpt, game);
    out.push_str(&format!(
        "- 日志摘要：\n\n```text\n{}\n```\n",
        excerpt
    ));
    if !item.candidates.is_empty() {
        out.push_str("- 候选 Mod：\n");
        for (candidate_index, candidate) in item.candidates.iter().enumerate() {
            out.push_str(&format!(
                "  - 候选 Mod {}：置信度 {}；{}（{} 条命中原因）\n",
                candidate_index + 1,
                candidate.confidence,
                redact_for_report(&candidate.entry.name, game),
                candidate.reasons.len()
            ));
        }
    }
    out.push('\n');
}

/// Render a deterministic, locally redacted Markdown report. No clock or
/// machine-specific path is embedded, so identical inputs yield equal reports.
pub fn render_redacted_report(
    game: &GameInstallation,
    record: &crate::crash::model::CrashRecord,
    analysis: &RecordAnalysis,
) -> String {
    let mut out = String::new();
    out.push_str("# PdxNext 崩溃分析报告（本地脱敏导出）\n\n");
    out.push_str("> 本报告由本地确定性规则生成；未联网、未调用 AI/翻译服务、未上传日志。\n\n");
    out.push_str("## 1. 记录与判定\n\n");
    out.push_str(&format!("- 游戏：{}\n", game.display_name));
    out.push_str(&format!("- 游戏标识：{}\n", game.id));
    let record_name = if record.directory.is_none() {
        "当前游戏日志".to_string()
    } else {
        redact_for_report(&record.name, game)
    };
    out.push_str(&format!("- 记录：{}\n", record_name));
    let kind_label = match record.kind {
        RecordKind::CrashBundle => "崩溃包",
        RecordKind::CurrentLogs => "当前游戏日志（不是崩溃包）",
    };
    out.push_str(&format!("- 记录类型：{}\n", kind_label));
    out.push_str(&format!("- 崩溃产物：{}\n", if record.has_crash_artifact { "存在" } else { "不存在" }));
    let verdict_label = match analysis.verdict {
        AnalysisVerdict::CrashDetected => "真实崩溃（存在直接证据）",
        AnalysisVerdict::CrashArtifactWithoutDirectEvidence => {
            "证据不足：存在崩溃产物，但未发现足够的直接文本证据"
        }
        AnalysisVerdict::AnomaliesWithoutCrash => "真实异常：发现日志异常，但未证明为崩溃",
        AnalysisVerdict::HintsOnly => "普通覆盖/提示：仅有普通覆盖或版本声明，不判定为崩溃",
        AnalysisVerdict::NoEvidence => "未发现证据",
    };
    out.push_str(&format!("- 判定：{}\n", verdict_label));
    if !analysis.summary.is_empty() {
        out.push_str(&format!("- 结论摘要：{}\n", redact_for_report(&analysis.summary, game)));
    }
    if analysis.insufficient_evidence {
        out.push_str("- 证据状态：不足（可能存在截断、不可读、仅转储或仅日志异常）\n");
    }
    out.push_str("\n## 2. 扫描范围与限制\n\n");
    out.push_str(&format!("- 发现文件数：{}\n", analysis.scope.files_discovered));
    out.push_str(&format!("- 在范围内文件数（不含 minidump）：{}\n", analysis.scope.files_in_scope));
    out.push_str(&format!("- 已扫描文件数：{}\n", analysis.scope.files_scanned));
    out.push_str(&format!("- 跳过文件数：{}\n", analysis.skipped_logs.max(analysis.scope.files_skipped)));
    out.push_str(&format!("- 仅读尾部的大文件数：{}\n", analysis.truncated_logs.max(analysis.scope.files_truncated)));
    out.push_str(&format!("- 读取失败文件数：{}\n", analysis.unreadable.len().max(analysis.scope.files_unreadable)));
    out.push_str(&format!("- 归属历史进程的证据数：{}\n", analysis.historical_evidence.len()));
    out.push_str(&format!("- 单文件读取上限：{} 字节\n", analysis.scope.max_bytes_per_file));
    out.push_str(&format!("- 实际读取字节数：{}\n", analysis.scope.bytes_read));
    out.push_str(&format!("- 文件数上限：{}；证据上限：{}\n", analysis.scope.max_files, analysis.scope.max_findings));
    if analysis.scope.findings_truncated {
        out.push_str("- 限制：证据数量超过上限，部分证据已截断省略。\n");
    }
    if analysis.scope.files_truncated > 0 {
        out.push_str("- 截断：超大日志只读取尾部，证据行号相对于尾部首个完整行，不代表文件原始行号。\n");
    } else {
        out.push_str("- 行号：证据行号从文件首行按 1 起始计数。\n");
    }
    if !analysis.unreadable.is_empty() {
        out.push_str("- 读取失败：\n");
        for (path, error) in &analysis.unreadable {
            out.push_str(&format!(
                "  - {}：{}\n",
                redact_for_report(&relative_display(path, game), game),
                redact_for_report(error, game)
            ));
        }
    }
    if let Some(crash) = &analysis.crash {
        out.push_str("\n## 3. 崩溃摘要\n\n");
        if let Some(code) = &crash.code {
            out.push_str(&format!("- 异常码：{}\n", redact_for_report(code, game)));
        }
        if let Some(name) = &crash.name {
            out.push_str(&format!("- 异常名称：{}\n", redact_for_report(name, game)));
        }
        if let Some(timestamp) = &crash.timestamp {
            out.push_str(&format!("- 时间：{}\n", redact_for_report(timestamp, game)));
        }
        if let Some(version) = &crash.app_version {
            out.push_str(&format!("- 版本：{}\n", redact_for_report(version, game)));
        }
        if let Some(app) = &crash.app_name {
            out.push_str(&format!("- 应用：{}\n", redact_for_report(app, game)));
        }
        if crash.code.is_none() && crash.name.is_none() {
            out.push_str("- 未从 exception.txt 解析出可识别的异常码/名称。\n");
        }
    }
    out.push_str("\n## 4. 结论与建议\n\n");
    if !analysis.recommendations.is_empty() {
        for recommendation in &analysis.recommendations {
            out.push_str(&format!("- {}\n", redact_for_report(recommendation, game)));
        }
    } else {
        out.push_str("- 无额外建议。\n");
    }
    out.push_str("\n## 5. 证据（按可信度与严重度区分）\n\n");
    if analysis.evidence.is_empty() {
        out.push_str("未发现可定位的日志/崩溃证据。\n");
        if analysis.has_crash_artifact {
            out.push_str("\n> 注意：记录中存在崩溃产物，但没有足够直接文本证据；不能仅凭空日志或 minidump 下结论。\n");
        }
    } else {
        for (index, item) in analysis.evidence.iter().enumerate() {
            render_evidence(&mut out, index + 1, item, game);
        }
    }
    out.push_str("\n## 6. 提示（不计入崩溃判定）\n\n");
    if analysis.advisories.is_empty() {
        out.push_str("没有普通覆盖或旧版本声明提示。\n");
    } else {
        for notice in &analysis.advisories {
            let location = redact_for_report(&relative_display(&notice.path, game), game);
            out.push_str(&format!(
                "- [{}] {}（{}:{}）：{}\n  - 建议：{}\n",
                notice.severity.label_zh(),
                redact_for_report(&notice.summary, game),
                location,
                notice.line,
                redact_for_report(&notice.summary, game),
                redact_for_report(&notice.recommendation, game)
            ));
        }
    }
    if !analysis.historical_evidence.is_empty() {
        out.push_str("\n## 7. 历史进程证据（不参与本次崩溃判定）\n\n");
        for (index, item) in analysis.historical_evidence.iter().enumerate() {
            render_evidence(&mut out, index + 1, item, game);
        }
    }
    out.push_str("\n## 8. 补充分析（索引 / 运行差异 / 排障）\n\n");
    if analysis.supplements.is_empty() {
        out.push_str("本次没有接入补充分析项。\n");
    } else {
        for supplement in &analysis.supplements {
            out.push_str(&format!(
                "- [{} · {} · {}] {}：{}\n  - 建议：{}\n",
                supplement.source.label_zh(),
                supplement.strength.label_zh(),
                supplement.severity.label_zh(),
                redact_for_report(&supplement.title, game),
                redact_for_report(&supplement.summary, game),
                redact_for_report(&supplement.recommendation, game)
            ));
            for file in &supplement.files {
                out.push_str(&format!(
                    "  - 证据位置：{}:{}\n",
                    redact_for_report(&relative_display(&file.path, game), game),
                    file.line
                ));
            }
            for evidence in &supplement.evidence {
                out.push_str(&format!("  - 摘要：{}\n", redact_for_report(evidence, game)));
            }
        }
    }
    out.push_str("\n## 9. 脱敏说明\n\n");
    out.push_str("- 用户目录、安装目录、Mod 路径及其他盘符绝对路径均已替换为逻辑标签或脱敏占位符。\n");
    out.push_str("- URL 凭据、令牌、密码字段、邮箱与常见访问密钥已替换为 *** 或 [已脱敏]。\n");
    out.push_str("- 原始日志与原始路径未上传、未嵌入报告；本地界面仍使用未脱敏的内存数据用于打开目录。\n");
    out
}

fn report_file_name(record: &crate::crash::model::CrashRecord) -> String {
    let identity = record
        .directory
        .as_ref()
        .map(|directory| directory.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| "live".to_string());
    let hash = crate::games::fs_util::fnv1a64(identity.as_bytes());
    format!("crash-report-{hash:016x}.md")
}

/// Export a redacted report to an explicit local target. If `target_path` is a
/// directory (or ends with a separator), a stable file name is chosen inside.
/// Parent directories are created; the write is atomic.
pub fn export_redacted_report(
    game: &GameInstallation,
    record: &crate::crash::model::CrashRecord,
    analysis: &RecordAnalysis,
    target_path: &Path,
) -> AppResult<PathBuf> {
    let target = if target_path.is_dir()
        || target_path
            .to_string_lossy()
            .ends_with(std::path::MAIN_SEPARATOR)
        || target_path.to_string_lossy().ends_with('/')
        || target_path.to_string_lossy().ends_with('\\')
        || target_path.extension().is_none()
    {
        target_path.join(report_file_name(record))
    } else {
        target_path.to_path_buf()
    };
    let parent = target.parent().ok_or_else(|| {
        AppError::io(
            "崩溃报告目标路径没有父目录",
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "no parent"),
        )
    })?;
    std::fs::create_dir_all(parent)
        .map_err(|error| AppError::io(format!("创建报告目录 {}", parent.display()), error))?;
    let text = render_redacted_report(game, record, analysis);
    let revision = crate::games::fs_util::atomic_write(&target, text.as_bytes(), None, false)?;
    let _ = revision;
    Ok(target)
}
