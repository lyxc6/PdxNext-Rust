//! Saves small formatting helpers.





/// `2026-12-18T05:54:01Z` becomes `2026-12-18 05:54:01`.
pub(super) fn compact_time(value: &str) -> String {
    if value.trim().is_empty() {
        return "—".to_string();
    }
    value
        .replace('T', " ")
        .trim_end_matches('Z')
        .chars()
        .take(19)
        .collect()
}

pub(super) fn version_or_dash(version: &str) -> String {
    let version = version.trim();
    if version.is_empty() {
        "—".to_string()
    } else {
        version.to_string()
    }
}

pub(super) fn format_save_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

pub(super) fn feedback_with_name(prefix: &str, name: &str) -> String {
    if name.trim().is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix} {name}")
    }
}

/// Shorten a label so a long file name cannot push the columns apart.
pub(super) fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut shortened: String = text.chars().take(limit).collect();
    shortened.push('…');
    shortened
}
