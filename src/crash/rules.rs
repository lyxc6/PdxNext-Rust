//! Pure deterministic crash/log rules for the local analysis engine.
//!
//! This module never performs I/O: it classifies already-read text, extracts
//! line-aware log blocks, and renders Chinese conclusion/recommendation
//! templates. Credibility and severity are intentionally independent.

use super::model::{EvidenceKind, FindingSeverity, RuleCode};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParsedLine {
    pub number: usize,
    pub text: String,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedBlock {
    pub file: std::path::PathBuf,
    pub line: usize,
    pub time: String,
    pub origin: String,
    pub message: String,
    pub lines: Vec<ParsedLine>,
}

impl ParsedBlock {
    pub(crate) fn text(&self) -> String {
        self.lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RuleMatch {
    pub code: RuleCode,
    pub kind: EvidenceKind,
    pub is_crash: bool,
    pub strength: super::model::EvidenceStrength,
    pub severity: FindingSeverity,
    pub summary: String,
    pub recommendation: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct ExceptionInfo {
    pub code: Option<String>,
    pub name: Option<String>,
    pub address: Option<String>,
    pub timestamp: Option<String>,
    pub app_name: Option<String>,
    pub version: Option<String>,
    pub header: Option<String>,
    pub header_line: usize,
    pub excerpt: String,
}

fn contains_ci(haystack: &str, needle: &str) -> bool {
    haystack.to_ascii_lowercase().contains(&needle.to_ascii_lowercase())
}

fn one_of(lower: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| lower.contains(phrase))
}

fn parse_clock_header(line: &str) -> Option<(String, String, String)> {
    // [HH:mm:ss][origin]: message
    if !line.starts_with('[') {
        return None;
    }
    let close_time = line.find("][")?;
    let time = line.get(1..close_time)?;
    if time.len() != 8
        || time.as_bytes().get(2) != Some(&b':')
        || time.as_bytes().get(5) != Some(&b':')
    {
        return None;
    }
    let after = &line[close_time + 2..];
    let origin_end = after.find("]:")?;
    let origin = after[..origin_end].trim().to_string();
    let message = after[origin_end + 2..].trim_start().to_string();
    Some((time.to_string(), origin, message))
}

fn parse_unity_header(line: &str) -> Option<(String, String, String)> {
    // [2026-12-18 09:08:07,123] [ERROR] message
    if !line.starts_with('[') {
        return None;
    }
    let close_time = line.find(']')?;
    let time = line[1..close_time].trim();
    if time.len() < 19 || !time.contains('-') || !time.contains(':') {
        return None;
    }
    let rest = line[close_time + 1..].trim_start();
    let rest = rest.strip_prefix('[')?;
    let level_end = rest.find(']')?;
    let level = rest[..level_end].trim();
    let message = rest[level_end + 1..].trim_start().to_string();
    Some((time.to_string(), format!("Unity/{level}"), message))
}

pub(crate) fn parse_paradox_header(line: &str) -> Option<(String, String, String)> {
    parse_clock_header(line)
}

pub(crate) fn parse_unity_header_tuple(line: &str) -> Option<(String, String, String)> {
    parse_unity_header(line)
}

fn standalone_fatal(line: &str) -> Option<(String, String, String)> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("[fatal]") {
        let message = trimmed
            .strip_prefix("[FATAL]")
            .or_else(|| trimmed.strip_prefix("[fatal]"))
            .unwrap_or(trimmed)
            .trim_start()
            .to_string();
        return Some((String::new(), "FATAL".to_string(), message));
    }
    if lower.contains("fatal://error")
        || lower.contains("unhandled exception")
        || lower.contains("nullreferenceexception")
        || lower.contains("stack overflow")
        || lower.contains("access violation")
        || lower.contains("segmentation fault")
    {
        return Some((String::new(), String::new(), trimmed.to_string()));
    }
    None
}

/// Split text into line-aware blocks. `line_base` is 0 for a complete file or
/// tail-relative analysis (the first text line is reported as line 1).
pub(crate) fn parse_log_blocks(
    path: &std::path::Path,
    text: &str,
    line_base: usize,
) -> Vec<ParsedBlock> {
    let mut blocks = Vec::new();
    let mut current: Option<ParsedBlock> = None;
    for (index, raw_line) in text.lines().enumerate() {
        let number = line_base + index + 1;
        let line = raw_line.trim_end_matches('\r');
        if let Some((time, origin, message)) =
            parse_clock_header(line).or_else(|| parse_unity_header(line))
        {
            if let Some(block) = current.take() {
                blocks.push(block);
            }
            current = Some(ParsedBlock {
                file: path.to_path_buf(),
                line: number,
                time,
                origin,
                message: message.clone(),
                lines: vec![ParsedLine {
                    number,
                    text: line.to_string(),
                }],
            });
        } else if let Some((time, origin, message)) = standalone_fatal(line) {
            if current.is_none() {
                current = Some(ParsedBlock {
                    file: path.to_path_buf(),
                    line: number,
                    time,
                    origin,
                    message,
                    lines: vec![ParsedLine {
                        number,
                        text: line.to_string(),
                    }],
                });
            } else if let Some(block) = current.as_mut() {
                block.lines.push(ParsedLine {
                    number,
                    text: line.to_string(),
                });
            }
        } else if let Some(block) = current.as_mut() {
            block.lines.push(ParsedLine {
                number,
                text: line.to_string(),
            });
        } else if !line.trim().is_empty() {
            current = Some(ParsedBlock {
                file: path.to_path_buf(),
                line: number,
                time: String::new(),
                origin: String::new(),
                message: line.to_string(),
                lines: vec![ParsedLine {
                    number,
                    text: line.to_string(),
                }],
            });
        }
    }
    if let Some(block) = current {
        blocks.push(block);
    }
    blocks
}

fn is_benign_line(lower: &str) -> bool {
    lower.contains("0 errors")
        || lower.contains("errors: 0")
        || lower.contains("error count: 0")
        || lower.contains("no errors")
        || lower.contains("errorcount=0")
        || lower.contains("error_count: 0")
        || lower.contains("0 fatal")
        || lower.contains("0 warnings")
        || (lower.contains("loaded") && lower.contains("successfully") && !lower.contains("failed"))
}

fn stripped_text(block: &ParsedBlock) -> String {
    let text = block.text();
    let filtered = text
        .lines()
        .filter(|line| !is_benign_line(&line.to_ascii_lowercase()))
        .collect::<Vec<_>>()
        .join("\n");
    filtered.to_ascii_lowercase()
}

fn crash_code_for(text: &str) -> Option<RuleCode> {
    let lower = text.to_ascii_lowercase();
    if one_of(
        &lower,
        &[
            "c0000005",
            "exception_access_violation",
            "access violation",
            "access_violation",
        ],
    ) {
        return Some(RuleCode::AccessViolationException);
    }
    if one_of(&lower, &["c0000017", "out of memory", "outofmemory", "memory allocation failed"]) {
        return Some(RuleCode::OutOfMemoryException);
    }
    if one_of(&lower, &["c0000006", "disk read error", "i/o error", "in_page_error"]) {
        return Some(RuleCode::DiskReadException);
    }
    if one_of(&lower, &["c000001d", "illegal instruction"]) {
        return Some(RuleCode::IllegalInstructionException);
    }
    if one_of(&lower, &["c0000409", "stack buffer overrun", "status_stack_buffer_overrun"]) {
        return Some(RuleCode::StackBufferOverrunException);
    }
    if one_of(&lower, &["unhandled exception", "未处理的异常"]) {
        return Some(RuleCode::UnhandledException);
    }
    if one_of(
        &lower,
        &[
            "fatal://error",
            "fatal error",
            "crash detected",
            "game crashed",
            "segmentation fault",
            "segfault",
            "stack overflow",
            "panic:",
            "进程崩溃",
        ],
    ) {
        return Some(RuleCode::FatalCrashSignal);
    }
    None
}

fn is_version_notice(lower: &str) -> bool {
    (lower.contains("old version")
        || lower.contains("outdated")
        || lower.contains("older version")
        || lower.contains("requires version")
        || lower.contains("unsupported version")
        || lower.contains("version mismatch")
        || lower.contains("made for"))
        && (lower.contains("version") || lower.contains("版本"))
}

/// Classify one log/exception block. `None` means the block is informational
/// or explicitly benign ("0 errors", successful load, empty timestamp, etc.).
pub(crate) fn classify_block(block: &ParsedBlock) -> Option<RuleMatch> {
    let origin_lower = block.origin.to_ascii_lowercase();
    let lower = stripped_text(block);
    if lower.trim().is_empty() {
        return None;
    }
    let full_lower = block.text().to_ascii_lowercase();
    if full_lower.contains("overriding entry '") && full_lower.contains("for database '") {
        return None;
    }

    let origin_is_error = origin_lower.contains("error")
        || origin_lower.contains("fatal")
        || origin_lower.contains("exception")
        || origin_lower.starts_with("unity/error")
        || origin_lower.starts_with("unity/fatal")
        || origin_lower.starts_with("unity/exception");
    let origin_is_fatal = origin_lower.contains("fatal") || origin_lower.starts_with("unity/fatal");
    let excerpt = truncate_chars(&block.message, 220);

    // 1) Strong hints first: they are never crashes by themselves.
    if is_version_notice(&lower) {
        return Some(rule_match(
            RuleCode::ModVersionNotice,
            EvidenceKind::LogError,
            false,
            super::model::EvidenceStrength::Hint,
            FindingSeverity::Info,
            &excerpt,
        ));
    }
    if lower.contains("is used but is never set") {
        return Some(rule_match(
            RuleCode::UnsetScriptVariable,
            EvidenceKind::ScriptError,
            false,
            super::model::EvidenceStrength::Hint,
            FindingSeverity::Info,
            &excerpt,
        ));
    }
    if lower.contains("is orphaned") {
        return Some(rule_match(
            RuleCode::OrphanedEvent,
            EvidenceKind::LogError,
            false,
            super::model::EvidenceStrength::Hint,
            FindingSeverity::Info,
            &excerpt,
        ));
    }
    if lower.contains("should be in utf8-bom encoding")
        || lower.contains("should be in utf-8 bom encoding")
    {
        return Some(rule_match(
            RuleCode::EncodingNotice,
            EvidenceKind::LogError,
            false,
            super::model::EvidenceStrength::Hint,
            FindingSeverity::Info,
            &excerpt,
        ));
    }
    if lower.contains("missing localization key") {
        return Some(rule_match(
            RuleCode::MissingDefinitionNotice,
            EvidenceKind::LogError,
            false,
            super::model::EvidenceStrength::Hint,
            FindingSeverity::Info,
            &excerpt,
        ));
    }
    if lower.contains("is incomplete") || lower.contains("cannot find a port node") {
        return Some(rule_match(
            RuleCode::MapLocatorNotice,
            EvidenceKind::LogError,
            false,
            super::model::EvidenceStrength::Hint,
            FindingSeverity::Info,
            &excerpt,
        ));
    }

    // 2) Direct crash evidence. A fatal origin or strong crash phrase is
    // required; ordinary "error" wording below stays indirect.
    if let Some(code) = crash_code_for(&lower) {
        let is_direct = matches!(
            code,
            RuleCode::AccessViolationException
                | RuleCode::OutOfMemoryException
                | RuleCode::DiskReadException
                | RuleCode::IllegalInstructionException
                | RuleCode::StackBufferOverrunException
                | RuleCode::UnhandledException
                | RuleCode::FatalCrashSignal
        );
        if is_direct || origin_is_fatal || origin_is_error {
            if is_direct {
                return Some(rule_match(
                    code,
                    EvidenceKind::Exception,
                    true,
                    super::model::EvidenceStrength::Direct,
                    FindingSeverity::Critical,
                    &excerpt,
                ));
            }
        }
    }

    // 3) Unity exceptions: fatal levels are direct, ordinary error levels are
    // indirect and must not be presented as a proven crash.
    if origin_lower.starts_with("unity/") && origin_is_error {
        if origin_is_fatal {
            return Some(rule_match(
                RuleCode::FatalCrashSignal,
                EvidenceKind::Exception,
                true,
                super::model::EvidenceStrength::Direct,
                FindingSeverity::Critical,
                &excerpt,
            ));
        }
        return Some(rule_match(
            RuleCode::UnityException,
            EvidenceKind::LogError,
            false,
            super::model::EvidenceStrength::Indirect,
            FindingSeverity::Warning,
            &excerpt,
        ));
    }

    // 4) Indirect script/runtime anomalies.
    if lower.contains("script system error") || lower.contains("postvalidate of effect") {
        return Some(rule_match(
            RuleCode::ScriptSystemError,
            EvidenceKind::ScriptError,
            false,
            super::model::EvidenceStrength::Indirect,
            FindingSeverity::Warning,
            &excerpt,
        ));
    }
    if lower.contains("attempting to manually create auto-placed building") {
        return Some(rule_match(
            RuleCode::CreateBuildingAutoPlaced,
            EvidenceKind::ScriptError,
            false,
            super::model::EvidenceStrength::Indirect,
            FindingSeverity::Warning,
            &excerpt,
        ));
    }
    if lower.contains("defined in script but not in code") {
        return Some(rule_match(
            RuleCode::IncompatibleModifierType,
            EvidenceKind::ScriptError,
            false,
            super::model::EvidenceStrength::Indirect,
            FindingSeverity::Warning,
            &excerpt,
        ));
    }
    if lower.contains("already defined") || lower.contains("duplicate definition") {
        return Some(rule_match(
            RuleCode::DuplicateDefinition,
            EvidenceKind::LogError,
            false,
            super::model::EvidenceStrength::Indirect,
            FindingSeverity::Warning,
            &excerpt,
        ));
    }
    if lower.contains("missing expected") {
        return Some(rule_match(
            RuleCode::MissingDefinitionNotice,
            EvidenceKind::LogError,
            false,
            super::model::EvidenceStrength::Indirect,
            FindingSeverity::Warning,
            &excerpt,
        ));
    }
    if lower.contains("nullreferenceexception") {
        return Some(rule_match(
            RuleCode::UnityException,
            EvidenceKind::LogError,
            false,
            super::model::EvidenceStrength::Indirect,
            FindingSeverity::Warning,
            &excerpt,
        ));
    }

    // 5) Generic errors: only classify when the block has error/failed/cannot
    // wording after benign lines were removed.
    let generic_error = lower.contains("error")
        || lower.contains("failed")
        || lower.contains("fatal")
        || lower.contains("exception")
        || lower.contains("cannot")
        || lower.contains("unable to")
        || lower.contains("crash");
    if origin_is_error || origin_is_fatal || generic_error {
        return Some(rule_match(
            RuleCode::GenericLogError,
            EvidenceKind::LogError,
            false,
            super::model::EvidenceStrength::Indirect,
            FindingSeverity::Warning,
            &excerpt,
        ));
    }
    None
}

/// Classify an `exception.txt` document. A real exception/崩溃 header or a
/// recognized crash code is direct evidence; merely having the file is not.
pub(crate) fn classify_exception_text(
    path: &std::path::Path,
    text: &str,
    line_base: usize,
) -> Option<(RuleMatch, ExceptionInfo, ParsedBlock)> {
    let info = parse_exception(text);
    let lower = text.to_ascii_lowercase();
    let code = info.code.as_deref().and_then(crash_code_for);
    let has_direct_marker = info.code.is_some()
        || crash_code_for(&lower).is_some()
        || lower.contains("unhandled exception")
        || lower.contains("exception_access_violation")
        || lower.contains("access violation")
        || lower.contains("fatal error")
        || lower.contains("crash detected")
        || lower.contains("segmentation fault")
        || lower.contains("panic:");
    let has_content = text.lines().any(|line| !line.trim().is_empty());
    if !has_content {
        return None;
    }
    let header_line = if info.header_line > 0 {
        info.header_line
    } else {
        1
    };
    let message = info
        .header
        .clone()
        .unwrap_or_else(|| info.excerpt.clone());
    let lines: Vec<ParsedLine> = text
        .lines()
        .enumerate()
        .map(|(index, line)| ParsedLine {
            number: line_base + index + 1,
            text: line.trim_end_matches('\r').to_string(),
        })
        .collect();
    let block = ParsedBlock {
        file: path.to_path_buf(),
        line: line_base + header_line,
        time: info.timestamp.clone().unwrap_or_default(),
        origin: "exception.txt".to_string(),
        message: message.clone(),
        lines,
    };
    if has_direct_marker {
        let matched = code.unwrap_or(RuleCode::UnhandledException);
        let mut rule = rule_match(
            matched,
            EvidenceKind::Exception,
            true,
            super::model::EvidenceStrength::Direct,
            FindingSeverity::Critical,
            &truncate_chars(&message, 220),
        );
        // Put parsed crash facts into the summary for the report.
        if let Some(code_text) = &info.code {
            let detail = format!(
                "{} {}{}",
                code_text,
                info.name.clone().unwrap_or_default(),
                info.address
                    .as_ref()
                    .map(|address| format!(" @ {address}"))
                    .unwrap_or_default()
            );
            rule.summary = format!("崩溃包记录到直接崩溃证据：{}。", detail.trim());
        }
        return Some((rule, info, block));
    }
    // An exception.txt with unrecognized prose is still only an artifact; do
    // not turn its mere presence into a crash finding.
    None
}

fn rule_match(
    code: RuleCode,
    kind: EvidenceKind,
    is_crash: bool,
    strength: super::model::EvidenceStrength,
    severity: FindingSeverity,
    excerpt: &str,
) -> RuleMatch {
    let (summary, recommendation) = templates(code, excerpt);
    RuleMatch {
        code,
        kind,
        is_crash,
        strength,
        severity,
        summary,
        recommendation,
    }
}

/// Chinese conclusion and recommendation templates. `detail` is an already
/// truncated excerpt; callers redact paths before export.
pub(crate) fn templates(code: RuleCode, detail: &str) -> (String, String) {
    let summary = match code {
        RuleCode::UnhandledException => format!("检测到未处理的游戏崩溃异常：{detail}。"),
        RuleCode::AccessViolationException => {
            format!("检测到访问冲突异常（直接崩溃证据）：{detail}。")
        }
        RuleCode::OutOfMemoryException => {
            format!("检测到内存不足相关异常（直接崩溃证据）：{detail}。")
        }
        RuleCode::DiskReadException => {
            format!("检测到磁盘读取相关异常（直接崩溃证据）：{detail}。")
        }
        RuleCode::IllegalInstructionException => {
            format!("检测到非法指令异常（直接崩溃证据，需留意硬件/超频稳定性）：{detail}。")
        }
        RuleCode::StackBufferOverrunException => {
            format!("检测到栈缓冲区溢出异常（直接崩溃证据）：{detail}。")
        }
        RuleCode::FatalCrashSignal => format!("日志出现致命崩溃信号（直接证据）：{detail}。"),
        RuleCode::ScriptSystemError => {
            format!("日志出现脚本系统错误（间接变化，需与崩溃证据交叉核对）：{detail}。")
        }
        RuleCode::CreateBuildingAutoPlaced => {
            format!("脚本尝试手动创建自动放置建筑，可能导致运行异常：{detail}。")
        }
        RuleCode::UnsetScriptVariable => {
            format!("脚本使用了未赋值的变量（提示，不等于崩溃）：{detail}。")
        }
        RuleCode::OrphanedEvent => format!("发现孤立的事件定义（提示）：{detail}。"),
        RuleCode::IncompatibleModifierType => {
            format!("脚本定义了代码中不存在的 modifier 类型：{detail}。")
        }
        RuleCode::DuplicateDefinition => format!("发现重复定义（可能引起加载覆盖）：{detail}。"),
        RuleCode::DatabaseOverrideNotice => {
            format!("检测到数据库定义覆盖提示（普通覆盖不是崩溃）：{detail}。")
        }
        RuleCode::ModVersionNotice => format!("发现 Mod 旧版本/兼容性声明（提示，不等于崩溃）：{detail}。"),
        RuleCode::MissingDefinitionNotice => {
            format!("发现缺失的定义或本地化键（提示/间接变化）：{detail}。")
        }
        RuleCode::MapLocatorNotice => format!("地图定位器或港口节点不完整（提示）：{detail}。"),
        RuleCode::EncodingNotice => format!("文件编码声明需要 UTF-8 BOM（提示）：{detail}。"),
        RuleCode::UnityException => {
            format!("Unity 日志记录到异常，但未见致命崩溃标记（间接变化）：{detail}。")
        }
        RuleCode::GenericLogError => format!("日志出现错误或失败记录（间接变化）：{detail}。"),
    };
    let recommendation = match code {
        RuleCode::UnhandledException
        | RuleCode::AccessViolationException
        | RuleCode::OutOfMemoryException
        | RuleCode::DiskReadException
        | RuleCode::IllegalInstructionException
        | RuleCode::StackBufferOverrunException
        | RuleCode::FatalCrashSignal => {
            "保留原始崩溃包与日志，先用最小 Mod 集复现，并对照崩溃前后新增或更新的 Mod；不要直接删除游戏文件。"
                .to_string()
        }
        RuleCode::ScriptSystemError
        | RuleCode::CreateBuildingAutoPlaced
        | RuleCode::IncompatibleModifierType
        | RuleCode::DuplicateDefinition
        | RuleCode::UnityException
        | RuleCode::GenericLogError => {
            "仅凭这一条间接异常不能判定崩溃；请核对同一脚本位置是否出现在崩溃包异常或运行差异中，再逐个禁用可疑 Mod 验证。"
                .to_string()
        }
        RuleCode::DatabaseOverrideNotice => {
            "Mod 覆盖原版数据库定义通常是正常加载行为，不代表崩溃；只有在与异常时间、同一脚本位置或重复定义相互印证时才需要处理。"
                .to_string()
        }
        RuleCode::ModVersionNotice => {
            "Mod 声明的支持版本与当前游戏不同只是兼容性提示，不直接证明崩溃原因；建议核对 Mod 更新说明并在隔离播放集验证。"
                .to_string()
        }
        RuleCode::UnsetScriptVariable
        | RuleCode::OrphanedEvent
        | RuleCode::MissingDefinitionNotice
        | RuleCode::MapLocatorNotice
        | RuleCode::EncodingNotice => {
            "这属于低优先级提示；先确认它是否位于真实崩溃路径或由最近变更加入，不要仅据此禁用 Mod。"
                .to_string()
        }
    };
    (summary, recommendation)
}

pub(crate) fn truncate_chars(value: &str, limit: usize) -> String {
    let mut output = String::new();
    for (index, ch) in value.chars().enumerate() {
        if index >= limit {
            output.push('…');
            break;
        }
        if ch == '\n' || ch == '\r' || ch == '\t' {
            output.push(' ');
        } else {
            output.push(ch);
        }
    }
    output
}

fn is_hex_byte(value: char) -> bool {
    value.is_ascii_hexdigit()
}

pub(crate) fn parse_exception(text: &str) -> ExceptionInfo {
    let mut info = ExceptionInfo::default();
    let mut excerpt = Vec::new();
    for (index, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if info.app_name.is_none() {
            if let Some(value) = strip_key(line, "application:") {
                info.app_name = Some(value);
            }
        }
        if info.version.is_none() {
            if let Some(value) = strip_key(line, "version:") {
                info.version = Some(value);
            }
        }
        if info.timestamp.is_none() {
            if let Some(value) = strip_key(line, "date/time:") {
                info.timestamp = Some(value);
            }
        }
        if lower.starts_with("stack trace") {
            if excerpt.len() < 6 {
                excerpt.push(line.to_string());
            }
            continue;
        }
        if let Some((code, name, address)) = parse_exception_code(line) {
            if info.code.is_none() {
                info.code = Some(code);
            }
            if info.name.is_none() {
                info.name = Some(name);
            }
            if info.address.is_none() {
                info.address = Some(address);
            }
            if info.header.is_none() {
                info.header = Some(line.to_string());
                info.header_line = index + 1;
            }
        } else if info.header.is_none()
            && (lower.contains("unhandled exception") || lower.contains("exception"))
        {
            info.header = Some(line.to_string());
            info.header_line = index + 1;
        }
        if excerpt.len() < 6 {
            excerpt.push(line.to_string());
        }
    }
    info.excerpt = truncate_chars(&excerpt.join(" | "), 420);
    info
}

fn strip_key(line: &str, key: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    if lower.starts_with(key) {
        Some(line[key.len()..].trim().to_string())
    } else {
        None
    }
}

fn parse_exception_code(line: &str) -> Option<(String, String, String)> {
    let lower = line.to_ascii_lowercase();
    let marker = lower.find("unhandled exception")?;
    let rest = line[marker + "unhandled exception".len()..].trim();
    let mut parts = rest.split_whitespace();
    let code = parts.next()?.trim().to_string();
    if code.len() < 4 || !code.chars().all(is_hex_byte) {
        return None;
    }
    let name = if let Some(start) = rest.find('(') {
        let end = rest[start + 1..].find(')')?;
        rest[start + 1..start + 1 + end].trim().to_string()
    } else {
        String::new()
    };
    let address = rest
        .split_whitespace()
        .find(|part| part.starts_with("0x") || part.starts_with("0X"))
        .unwrap_or("")
        .trim_matches(|ch: char| ch == ',' || ch == ';' || ch == '.')
        .to_string();
    Some((code.to_ascii_uppercase(), name, address))
}

/// A stable, per-file dedup signature that ignores timestamps and changing
/// numbers in the message while keeping the origin and rule code.
pub(crate) fn dedupe_signature(block: &ParsedBlock, code: RuleCode) -> String {
    let message = normalize_signature_message(&block.message);
    format!(
        "{}|{}|{}",
        code.as_str(),
        block.origin.to_ascii_lowercase(),
        message
    )
}

fn normalize_signature_message(message: &str) -> String {
    let mut output = String::new();
    let mut in_digits = false;
    for ch in message.trim().chars() {
        if ch.is_ascii_digit() {
            if !in_digits {
                output.push('#');
                in_digits = true;
            }
        } else {
            in_digits = false;
            if ch == '\t' || ch == '\r' || ch == '\n' {
                output.push(' ');
            } else {
                output.push(ch.to_ascii_lowercase());
            }
        }
    }
    let mut compact = output.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() > 180 {
        compact = compact.chars().take(180).collect();
    }
    compact
}

pub(crate) fn is_error_line_count(text: &str) -> usize {
    text.lines()
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            !is_benign_line(&lower)
                && (lower.contains("error")
                    || lower.contains("exception")
                    || lower.contains("fatal")
                    || lower.contains("failed"))
        })
        .count()
}

pub(crate) fn looks_like_error_text(text: &str) -> bool {
    let lower = stripped_text_from_text(text);
    crash_code_for(&lower).is_some()
        || lower.contains("script system error")
        || lower.contains("postvalidate of effect")
        || lower.contains("unhandled exception")
        || lower.contains("assertion failed")
        || lower.contains("assert failed")
        || lower.contains("crash detected")
        || lower.contains("stack trace:")
        || lower.contains("panic:")
        || lower.contains("failed to load")
        || lower.contains("failed to initialize")
        || (lower.contains("error") && !lower.contains("no error") && !lower.contains("0 error"))
}

fn stripped_text_from_text(text: &str) -> String {
    text.lines()
        .filter(|line| !is_benign_line(&line.to_ascii_lowercase()))
        .collect::<Vec<_>>()
        .join("\n")
        .to_ascii_lowercase()
}

pub(crate) fn is_override_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("overriding entry '") && lower.contains("for database '")
}

pub(crate) fn version_notice_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    !crash_code_for(&lower).is_some() && is_version_notice(&lower)
}

pub(crate) fn contains_ci_pub(haystack: &str, needle: &str) -> bool {
    contains_ci(haystack, needle)
}
