//! Live monitor and chart data model.

use super::prelude::*;
use super::helpers::*;

pub(super) const SAMPLE_INTERVAL: Duration = Duration::from_millis(1000);
pub(super) const FOLLOW_INTERVAL: Duration = Duration::from_millis(800);
pub(super) const LOG_VIEW_LINES: usize = 8_000;

/// One sampled point of the process monitor. Every chart reads the same list,
/// so all of them share one timeline.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct MonitorPoint {
    pub(super) cpu: Option<f32>,
    pub(super) memory: Option<u64>,
    pub(super) read_bps: Option<f32>,
    pub(super) write_bps: Option<f32>,
    pub(super) threads: Option<u32>,
    pub(super) handles: Option<u32>,
}

/// Which process the monitor follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MonitorTarget {
    Launcher,
    Game,
}

/// Rolling window of the monitor charts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MonitorWindow {
    Sec30,
    Sec60,
    Min5,
}

impl MonitorWindow {
    pub(super) const ALL: [MonitorWindow; 3] = [
        MonitorWindow::Sec30,
        MonitorWindow::Sec60,
        MonitorWindow::Min5,
    ];

    pub(super) fn seconds(self) -> usize {
        match self {
            MonitorWindow::Sec30 => 30,
            MonitorWindow::Sec60 => 60,
            MonitorWindow::Min5 => 300,
        }
    }

    pub(super) fn label(self, lang: Lang) -> &'static str {
        match self {
            MonitorWindow::Sec30 => pick(lang, "30 秒", "30 s"),
            MonitorWindow::Sec60 => pick(lang, "60 秒", "60 s"),
            MonitorWindow::Min5 => pick(lang, "5 分钟", "5 min"),
        }
    }
}

/// Width-driven layout of the diagnostics content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DiagnosticsLayout {
    /// Metrics beside a 2×2 monitor, storage beside environment.
    Wide,
    /// Metrics above a 2×2 monitor, everything else stacked.
    Medium,
    /// One column throughout.
    Narrow,
}

impl DiagnosticsLayout {
    pub(super) fn from_width(width: f32) -> Self {
        if width < 680.0 {
            Self::Narrow
        } else if width < 1080.0 {
            Self::Medium
        } else {
            Self::Wide
        }
    }

    pub(super) fn narrow(self) -> bool {
        self == Self::Narrow
    }

    pub(super) fn two_columns(self) -> bool {
        self != Self::Narrow
    }
}

/// One plotted series of a monitor tile.
#[derive(Clone, Copy)]
pub(super) struct MonitorSeries {
    pub(super) id: &'static str,
    pub(super) heading: &'static str,
    pub(super) title: &'static str,
    pub(super) primary: fn(&MonitorPoint) -> Option<f64>,
    pub(super) primary_color: u32,
    pub(super) secondary: Option<MonitorSecondary>,
    pub(super) format: fn(f64) -> String,
    pub(super) ceiling: Option<f64>,
}

/// The second line of a tile, such as writes next to reads.
#[derive(Clone, Copy)]
pub(super) struct MonitorSecondary {
    pub(super) title: &'static str,
    pub(super) value: fn(&MonitorPoint) -> Option<f64>,
    pub(super) color: u32,
}

/// One x position shared by the charts: the sample label and the values
/// plotted at that position.
#[derive(Clone, Debug)]
pub(super) struct ChartSample {
    pub(super) label: String,
    pub(super) primary: f64,
    pub(super) secondary: Option<f64>,
}

pub(super) fn monitor_percent(value: f64) -> String {
    format!("{value:.1} %")
}

pub(super) fn monitor_bytes(value: f64) -> String {
    format_size(value.max(0.0) as u64)
}

pub(super) fn monitor_rate(value: f64) -> String {
    let (number, unit) = format_size_parts(value.max(0.0) as u64);
    format!("{number} {unit}/s")
}

pub(super) fn monitor_count(value: f64) -> String {
    format!("{value:.0}")
}

/// X label for a sample: seconds ago, or minutes when the window is longer.
pub(super) fn axis_label(ago: usize, lang: Lang) -> String {
    if ago == 0 {
        pick(lang, "现在", "now").to_string()
    } else if ago < 60 {
        format!("-{ago}s")
    } else {
        format!("-{}:{:02}", ago / 60, ago % 60)
    }
}

/// One-line recap of the summary persisted by the previous scan.
pub(super) fn summary_line(summary: &DiagnosticsSummary, lang: Lang) -> String {
    format!(
        "{} · {} {} · {} {} · {} {}",
        pick(lang, "上次扫描摘要", "Last scan summary"),
        summary.log_count,
        pick(lang, "条日志", "logs"),
        summary.log_errors,
        pick(lang, "错误", "errors"),
        pick(lang, "缓存", "cache"),
        format_size(summary.cache_bytes),
    )
}
