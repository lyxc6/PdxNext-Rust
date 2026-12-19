use std::fs;
use std::path::Path;
use std::time::SystemTime;

use crate::contracts::{AppError, AppResult};

use super::{read_log_tail, redact_text};

const VIEW_BYTES: u64 = 256 * 1024;
const VIEW_LINES: usize = 8_000;

impl LogFilter {
    pub fn matches(self, level: LogFilter) -> bool {
        self == LogFilter::All || self == level
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LogFilter {
    #[default]
    All,
    Error,
    Warning,
    Other,
}

#[derive(Debug)]
pub struct LogLine {
    pub level: LogFilter,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LogStamp {
    pub bytes: u64,
    pub modified: Option<SystemTime>,
    created: Option<SystemTime>,
}

#[derive(Debug)]
pub struct LogTail {
    pub stamp: LogStamp,
    pub lines: Vec<LogLine>,
    pub truncated: bool,
    pub errors: usize,
    pub warnings: usize,
    pub other: usize,
}

impl LogTail {
    pub fn matching(&self, filter: LogFilter) -> impl Iterator<Item = (usize, &LogLine)> {
        self.lines.iter().enumerate().filter(move |(_, line)| {
            filter.matches(line.level)
        })
    }

    /// Indices into `lines` that match `filter`, in display order.
    ///
    /// The log view keeps only these indices for the visible rows so a
    /// refresh never copies the line text on the UI thread.
    pub fn matching_indices(&self, filter: LogFilter) -> Vec<usize> {
        self.lines
            .iter()
            .enumerate()
            .filter(|(_, line)| filter.matches(line.level))
            .map(|(index, _)| index)
            .collect()
    }
}

fn level(line: &str) -> LogFilter {
    let line = line.to_ascii_lowercase();
    if ["error", "exception", "fatal", "crash"].iter().any(|term| line.contains(term)) {
        LogFilter::Error
    } else if line.contains("warn") {
        LogFilter::Warning
    } else {
        LogFilter::Other
    }
}

/// Read the selected file only when its length or timestamps change. The read
/// owns its file handle and drops it before returning to the UI.
pub fn read_view_tail(
    path: &Path,
    secrets: &[String],
    previous: Option<LogStamp>,
) -> AppResult<Option<LogTail>> {
    let info = fs::metadata(path).map_err(|error| AppError::path(path, error))?;
    let stamp = LogStamp { bytes: info.len(), modified: info.modified().ok(), created: info.created().ok() };
    if previous == Some(stamp) {
        return Ok(None);
    }
    let (raw, truncated_bytes) = read_log_tail(path, VIEW_BYTES)?;
    let redacted = redact_text(&raw, secrets);
    let mut newest = redacted.lines().rev();
    let mut lines: Vec<_> = newest.by_ref().take(VIEW_LINES).map(|text| {
        let level = level(text);
        let end = text.char_indices().nth(2048).map(|(pos, _)| pos);
        let text = match end {
            Some(end) => format!("{}…", &text[..end]),
            None => text.to_owned(),
        };
        LogLine { level, text }
    }).collect();
    lines.reverse();
    let errors = lines.iter().filter(|line| line.level == LogFilter::Error).count();
    let warnings = lines.iter().filter(|line| line.level == LogFilter::Warning).count();
    let other = lines.len().saturating_sub(errors + warnings);
    Ok(Some(LogTail {
        stamp,
        lines,
        truncated: truncated_bytes || newest.next().is_some(),
        errors,
        warnings,
        other,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tail(texts: &[&str]) -> LogTail {
        let lines: Vec<LogLine> = texts
            .iter()
            .map(|text| LogLine {
                level: level(text),
                text: (*text).to_string(),
            })
            .collect();
        let errors = lines.iter().filter(|line| line.level == LogFilter::Error).count();
        let warnings = lines.iter().filter(|line| line.level == LogFilter::Warning).count();
        LogTail {
            stamp: LogStamp {
                bytes: 0,
                modified: None,
                created: None,
            },
            other: lines.len().saturating_sub(errors + warnings),
            lines,
            truncated: false,
            errors,
            warnings,
        }
    }

    #[test]
    fn matching_indices_keep_the_original_line_position() {
        let tail = tail(&[
            "INFO boot",
            "ERROR disk full",
            "WARN slow frame",
            "INFO ready",
            "Error again",
        ]);
        assert_eq!(tail.matching_indices(LogFilter::All), vec![0, 1, 2, 3, 4]);
        // Filtered rows still point at their original line, so the gutter
        // shows line 2 and 5 rather than renumbering the filtered list.
        assert_eq!(tail.matching_indices(LogFilter::Error), vec![1, 4]);
        assert_eq!(tail.matching_indices(LogFilter::Warning), vec![2]);
        assert_eq!(tail.matching_indices(LogFilter::Other), vec![0, 3]);
        assert_eq!(tail.errors, 2);
        assert_eq!(tail.warnings, 1);
        assert_eq!(tail.other, 2);
    }

    #[test]
    fn empty_tail_matches_nothing() {
        let tail = tail(&[]);
        assert!(tail.matching_indices(LogFilter::All).is_empty());
        assert!(LogFilter::All.matches(LogFilter::Error));
        assert!(!LogFilter::Warning.matches(LogFilter::Error));
    }
}
