//! Live monitor and chart data model.

use super::prelude::*;
use super::helpers::*;

pub(super) const SAMPLE_INTERVAL: Duration = Duration::from_millis(1000);
pub(super) const FOLLOW_INTERVAL: Duration = Duration::from_millis(800);
pub(super) const LOG_VIEW_LINES: usize = 8_000;
const COLUMN_GUTTER: f32 = 12.0;
const LOG_FILE_COLUMN: f32 = 330.0;
const LOG_PREVIEW_MIN_WIDTH: f32 = 360.0;
const METRIC_TILE_INSET: f32 = 24.0;
const METRIC_DIVIDER: f32 = 1.0;
const MONITOR_TILE_GAP: f32 = 1.0;
const MONITOR_PANEL_BORDER: f32 = 1.0;
/// Width at which the monitoring toolbar keeps both groups inline.
const TOOLBAR_INLINE_WIDTH: f32 = 1040.0;
const COMPACT_TOOLBAR_GROUP: f32 = 96.0;
/// Width at which the page actions share the tab row.
const HEADER_INLINE_WIDTH: f32 = 660.0;
const GRID_GAP: f32 = 12.0;
/// Horizontal padding (12 DIP each side) plus a 1 DIP border each side.
const PROCESS_GROUP_FIXED: f32 = 26.0;
const PROCESS_GROUP_TEXT: f32 = 166.0;

/// Fixed vertical order of the performance tab. The monitor always precedes
/// process details, regardless of the window size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DiagnosticsBlock {
    Monitor,
    Process,
    Runtime,
    LogSummary,
    Cache,
    Environment,
}

pub(super) const DIAGNOSTICS_ORDER: [DiagnosticsBlock; 6] = [
    DiagnosticsBlock::Monitor,
    DiagnosticsBlock::Process,
    DiagnosticsBlock::Runtime,
    DiagnosticsBlock::LogSummary,
    DiagnosticsBlock::Cache,
    DiagnosticsBlock::Environment,
];

pub(super) fn toolbar_inline_at(content_width: f32, type_scale: f32) -> bool {
    content_width.is_finite()
        && content_width > 0.0
        && content_width >= TOOLBAR_INLINE_WIDTH * diagnostics_type_scale(type_scale)
}

pub(super) fn header_inline_at(content_width: f32, type_scale: f32) -> bool {
    content_width.is_finite()
        && content_width > 0.0
        && content_width >= HEADER_INLINE_WIDTH * diagnostics_type_scale(type_scale)
}

pub(super) fn compact_toolbar_min_width() -> f32 {
    COMPACT_TOOLBAR_GROUP
}

/// One sampled point of the monitor. Every chart reads the same list, so all
/// share one timeline. Machine and process readings stay in separate fields:
/// hardware-wide counters never fill a process tile.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct MonitorPoint {
    pub(super) system: crate::diagnostics::system::SystemSample,
    pub(super) process_cpu: Option<f64>,
    pub(super) process_memory: Option<u64>,
    pub(super) process_disk_bps: Option<f64>,
    pub(super) process_gpu: Option<crate::diagnostics::system::GpuProcessUsage>,
}

/// Which process the monitor follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MonitorTarget {
    Machine,
    Launcher,
    Game,
}

impl MonitorTarget {
    pub(super) const ALL: [Self; 3] = [Self::Machine, Self::Launcher, Self::Game];

    pub(super) fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::Machine => pick(lang, "整机", "This PC"),
            Self::Launcher => pick(lang, "启动器", "Launcher"),
            Self::Game => pick(lang, "当前游戏", "Game"),
        }
    }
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
    /// Metric panel across the full content width, storage beside environment.
    Wide,
    /// Metric panel still reflowing, everything else stacked.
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

    /// The monitor is above the process details and owns the full content
    /// width. There is no process column to subtract at any window size.
    pub(super) fn monitor_width(self, content_width: f32) -> f32 {
        if content_width.is_finite() && content_width > 0.0 {
            content_width
        } else {
            0.0
        }
    }

    /// Number of live tiles that fit the width the monitor actually receives.
    /// The thresholds include panel padding and gaps and grow with typography
    /// while the fixed gutter/padding part stays put. At 100% this keeps the
    /// existing 856/712/564/416 DIP boundaries.
    pub(super) fn metric_columns(width: f32, type_scale: f32) -> usize {
        let width = if width.is_finite() {
            width.max(0.0)
        } else {
            0.0
        };
        if width >= scaled_metric_threshold(856.0, 5, type_scale) {
            5
        } else if width >= scaled_metric_threshold(712.0, 4, type_scale) {
            4
        } else if width >= scaled_metric_threshold(564.0, 3, type_scale) {
            3
        } else if width >= scaled_metric_threshold(416.0, 2, type_scale) {
            2
        } else {
            1
        }
    }
}

/// Typography scale accepted by the diagnostics layout. Non-finite values
/// fall back to the default 100% layout instead of poisoning the comparisons.
pub(super) fn diagnostics_type_scale(type_scale: f32) -> f32 {
    if type_scale.is_finite() {
        type_scale.clamp(0.75, 2.0)
    } else {
        1.0
    }
}

/// Tile padding and one-DIP dividers are fixed DIP chrome; only the content
/// width inside the tiles follows typography. At scale 1.0 this returns the
/// original 856/712/564/416 DIP thresholds exactly.
fn scaled_metric_threshold(base: f32, columns: usize, type_scale: f32) -> f32 {
    let chrome = columns as f32 * METRIC_TILE_INSET + (columns.saturating_sub(1)) as f32 * METRIC_DIVIDER;
    chrome + (base - chrome).max(0.0) * diagnostics_type_scale(type_scale)
}

/// The oversized monitor value follows the same interface scale as every
/// other text style on the page.
pub(super) fn monitor_headline_size(type_scale: f32) -> f32 {
    30.0 * diagnostics_type_scale(type_scale)
}

/// Width inside the rounded monitor panel. Its one-DIP border on each side
/// belongs to the parent, not to a tile's column budget.
pub(super) fn monitor_inner_width(content_width: f32) -> f32 {
    if content_width.is_finite() {
        (content_width - 2.0 * MONITOR_PANEL_BORDER).max(0.0)
    } else {
        0.0
    }
}

/// The concrete counter failure for one machine-wide reading. Each hardware
/// source reports independently; no tile borrows a neighbour's reason.
pub(super) fn machine_metric_gap(
    sample: &crate::diagnostics::system::SystemSample,
    metric: MonitorMetric,
) -> Option<MetricGap> {
    match metric {
        MonitorMetric::Cpu => sample.cpu_gap,
        MonitorMetric::Memory => sample.memory_gap,
        MonitorMetric::Disk => sample.disk_gap,
        MonitorMetric::Network => sample.net_gap,
        MonitorMetric::Gpu => sample.gpu_gap,
    }
}

/// Exact width available to each metric in a complete row. The one-DIP
/// dividers sit between tiles, so every complete row exactly fills the parent.
pub(super) fn monitor_tile_width(content_width: f32, columns: usize) -> f32 {
    if !content_width.is_finite() || content_width <= 0.0 {
        return 0.0;
    }
    let columns = columns.clamp(1, 5) as f32;
    (content_width - (columns - 1.0) * MONITOR_TILE_GAP).max(0.0) / columns
}

/// Width invariant for the live grid, including the five-column layout.
pub(super) fn monitor_grid_fits(content_width: f32, columns: usize) -> bool {
    if !content_width.is_finite() || content_width <= 0.0 {
        return false;
    }
    let columns = columns.clamp(1, 5);
    let cell_width = monitor_tile_width(content_width, columns);
    cell_width > 0.0
        && columns as f32 * cell_width
            + (columns.saturating_sub(1)) as f32 * MONITOR_TILE_GAP
            <= content_width + 0.01
}

/// Checked invariant for the compact process and runtime grids.
pub(super) fn diagnostics_grid_fits(inner_width: f32, columns: usize, cell_width: f32) -> bool {
    if !inner_width.is_finite() || inner_width < 0.0 || !cell_width.is_finite() || cell_width < 0.0 {
        return false;
    }
    let columns = columns.clamp(1, 4);
    columns as f32 * cell_width + (columns.saturating_sub(1)) as f32 * GRID_GAP
        <= inner_width + 0.01
}

/// Four groups at wide widths, two below that, and one when even two minimum
/// readable cells would not fit. Fixed group padding does not scale with text.
pub(super) fn diagnostics_grid_columns(inner_width: f32, type_scale: f32) -> usize {
    let width = if inner_width.is_finite() && inner_width > 0.0 {
        inner_width
    } else {
        return 1;
    };
    // Each cell owns its padding and border; the grid's own wrapper adds no
    // further inset. A single minimum readable width starts at 192 DIP at
    // 100%, so four need 832 and two need 396 including the 12 DIP gaps.
    let minimum = PROCESS_GROUP_FIXED
        + PROCESS_GROUP_TEXT * diagnostics_type_scale(type_scale);
    if width >= minimum * 4.0 + GRID_GAP * 3.0 {
        4
    } else if width >= minimum * 2.0 + GRID_GAP {
        2
    } else {
        1
    }
}

pub(super) fn diagnostics_grid_cell_width(inner_width: f32, columns: usize) -> f32 {
    let columns = columns.clamp(1, 4) as f32;
    if !inner_width.is_finite() || inner_width <= 0.0 {
        return 0.0;
    }
    (inner_width - (columns - 1.0) * GRID_GAP).max(0.0) / columns
}

/// Width budgets of the two log columns at the current interface scale. The
/// columns grow with text; the 12 DIP gutter remains fixed DIP chrome. At
/// 100% the split still needs 330 + 12 + 360 = 702 DIP.
pub(super) fn log_column_widths(type_scale: f32) -> (f32, f32) {
    let scale = diagnostics_type_scale(type_scale);
    (LOG_FILE_COLUMN * scale, LOG_PREVIEW_MIN_WIDTH * scale)
}

pub(super) fn logs_stack_at(width: f32, type_scale: f32) -> bool {
    let width = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    let (file_column, preview_column) = log_column_widths(type_scale);
    width < file_column + preview_column + COLUMN_GUTTER
}

/// Row rhythm of dense diagnostics lists. Scaling the density line height and
/// retaining the body+14 floor are kept local to diagnostics.
pub(super) fn log_row_height(typography: &theme::Typography) -> f32 {
    (typography.line_height() * diagnostics_type_scale(typography.scale()))
        .max(typography.body() + 14.0)
}

pub(super) fn log_line_number_width(type_scale: f32) -> f32 {
    42.0 * diagnostics_type_scale(type_scale)
}

/// Row spans keeping CPU → memory → disk → network → GPU in order. Five uses
/// one row, four uses 4 + 1, three uses 3 + 2, two uses 2 + 2 + 1.
pub(super) fn metric_rows(columns: usize) -> Vec<(usize, usize)> {
    match columns.clamp(1, 5) {
        5 => vec![(0, 5)],
        4 => vec![(0, 4), (4, 1)],
        3 => vec![(0, 3), (3, 2)],
        2 => vec![(0, 2), (2, 2), (4, 1)],
        _ => (0..5).map(|index| (index, 1)).collect(),
    }
}

/// One plotted series of a monitor tile. `scope` is explicit so a process
/// tile can never read machine data through a missing accessor.
#[derive(Clone, Copy)]
pub(super) struct MonitorSeries {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    pub(super) color: u32,
    pub(super) value_color: u32,
    pub(super) series: MonitorMetric,
    pub(super) format: fn(f64) -> String,
    pub(super) ceiling: Option<f64>,
    pub(super) scope: MonitorScope,
    pub(super) counter: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MonitorScope {
    Machine,
    Launcher,
    Game,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MonitorMetric {
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
}

/// A value the newest sample has for a tile. `None` is an unavailable
/// reading, carried with the concrete reason instead of rendering a zero.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MonitorReading {
    pub(super) value: String,
    pub(super) unit: &'static str,
    pub(super) secondary: String,
}

#[derive(Clone, Debug)]
pub(super) struct TileReading {
    pub(super) now: Option<MonitorReading>,
    pub(super) range: String,
    pub(super) empty_reason: Option<&'static str>,
}

/// Format for values that exist only as a headline without chart history.
pub(super) fn memory_parts(bytes: u64) -> (String, &'static str) {
    if bytes >= 1024 * 1024 * 1024 {
        (format!("{:.1}", bytes as f64 / (1024.0 * 1024.0 * 1024.0)), "GB")
    } else {
        (format!("{:.0}", bytes as f64 / (1024.0 * 1024.0)), "MB")
    }
}

pub(super) fn rate_parts(value: f64) -> (String, &'static str) {
    let value = value.max(0.0);
    if value < 1024.0 {
        (format!("{value:.0}"), "B/s")
    } else if value < 1024.0 * 1024.0 {
        (format!("{:.1}", value / 1024.0), "KB/s")
    } else if value < 1024.0 * 1024.0 * 1024.0 {
        (format!("{:.1}", value / (1024.0 * 1024.0)), "MB/s")
    } else {
        (format!("{:.2}", value / (1024.0 * 1024.0 * 1024.0)), "GB/s")
    }
}

pub(super) fn percent_parts(value: f64) -> (String, &'static str) {
    (format!("{value:.1}"), "%")
}

pub(super) fn integer_parts(value: f64) -> (String, &'static str) {
    (format!("{value:.0}"), "")
}

/// Format function for the vertical range, never for a fake value.
pub(super) fn range_percent(value: f64) -> String {
    format!("{value:.0}%")
}

pub(super) fn range_rate(value: f64) -> String {
    let (number, unit) = rate_parts(value);
    format!("{number} {unit}")
}

pub(super) fn range_count(value: f64) -> String {
    format!("{value:.0}")
}

/// Old chart helpers kept at their public names for adjacent page code.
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

/// One x position shared by the charts: the sample label and the values
/// plotted at that position.
#[derive(Clone, Debug)]
pub(super) struct ChartSample {
    pub(super) label: String,
    pub(super) value: f64,
}

impl ChartSample {
    /// One point from a tile's series, or `None` when this sample has no
    /// reading for it. A missing counter leaves a hole in the line instead of
    /// being drawn as a dip to zero.
    pub(super) fn from_point(
        point: &MonitorPoint,
        metric: MonitorMetric,
        scope: MonitorScope,
        label: String,
    ) -> Option<Self> {
        let value = match (metric, scope) {
            (MonitorMetric::Cpu, MonitorScope::Machine) => point.system.cpu_percent,
            (MonitorMetric::Memory, MonitorScope::Machine) => point
                .system
                .memory_used_bytes
                .map(|bytes| bytes as f64),
            (MonitorMetric::Disk, MonitorScope::Machine) => match (
                point.system.disk_read_bps,
                point.system.disk_write_bps,
            ) {
                (Some(read), Some(write)) => Some(read + write),
                _ => None,
            },
            (MonitorMetric::Network, MonitorScope::Machine) => match (
                point.system.net_recv_bps,
                point.system.net_send_bps,
            ) {
                (Some(recv), Some(send)) => Some(recv + send),
                _ => None,
            },
            (MonitorMetric::Gpu, MonitorScope::Machine) => point.system.gpu_percent,
            (MonitorMetric::Cpu, _) => point.process_cpu,
            (MonitorMetric::Memory, _) => point.process_memory.map(|bytes| bytes as f64),
            (MonitorMetric::Disk, _) => point.process_disk_bps,
            (MonitorMetric::Network, _) => None,
            (MonitorMetric::Gpu, _) => point.process_gpu.map(|usage| usage.percent),
        }?;
        value.is_finite().then_some(Self { label, value })
    }
}

/*
Old chart-facing data types are replaced above by `MonitorReading` and
`TileReading`; the legacy colour/name fields no longer exist.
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
*/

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
