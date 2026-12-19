//! Crash Analysis page state, columns and section metadata.

use super::prelude::*;

pub(super) const LIST_WIDTH: f32 = 172.0;
/// Page margin on either side of the content column (matches the shell).
pub(super) const PAGE_MARGIN: f32 = 24.0;
/// Gap between the record column and the record detail.
pub(super) const COLUMN_GAP: f32 = 12.0;
/// Narrowest log column that still reads well; below this the table stacks.
pub(super) const MIN_LOG_COLUMN: f32 = 180.0;
/// Horizontal padding of a table row: five cells at the default `px_2` each.
pub(super) const ROW_PADDING: f32 = 80.0;
/// The table cell's own minimum width; narrower columns are widened to it.
pub(super) const MIN_CELL_WIDTH: f32 = 100.0;
/// Tail lines shown when a log file is previewed inline.
pub(super) const PREVIEW_LINES: usize = 240;
/// Longest single preview line before it is cut short.
pub(super) const PREVIEW_LINE_CHARS: usize = 320;
/// Longest record name shown in the compact list.
pub(super) const LIST_NAME_CHARS: usize = 18;
/// Longest path shown on one line.
pub(super) const PATH_CHARS: usize = 72;

/// The collapsible parts of the crash record detail.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CrashSection {
    Evidence,
    Suspects,
    Files,
}

impl CrashSection {
    pub(super) fn index(self) -> usize {
        match self {
            Self::Evidence => 0,
            Self::Suspects => 1,
            Self::Files => 2,
        }
    }

    pub(super) fn title(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::Evidence, Lang::Zh) => "证据",
            (Self::Evidence, Lang::En) => "Evidence",
            (Self::Suspects, Lang::Zh) => "疑似 Mod",
            (Self::Suspects, Lang::En) => "Possible mods",
            (Self::Files, Lang::Zh) => "源文件",
            (Self::Files, Lang::En) => "Source files",
        }
    }

    /// Unique motion slot name, so two sections never share an animation id.
    pub(super) fn motion_name(self) -> &'static str {
        match self {
            Self::Evidence => "crash-fold-evidence",
            Self::Suspects => "crash-fold-suspects",
            Self::Files => "crash-fold-files",
        }
    }
}

/// Open state and animation bookkeeping of one section.
///
/// The motion itself comes from [`motion`]: the slot is advanced while the
/// section renders, so a new content key interrupts the running animation from
/// the value on screen and no frame is requested once the section is closed.
#[derive(Clone)]
pub(super) struct SectionFold {
    pub(super) open: bool,
    /// True while the closing fade runs, so the content stays mounted until it
    /// finishes.
    pub(super) closing: bool,
    /// Bumped on every toggle; it keys the animation and makes a pending close
    /// timer stale.
    pub(super) epoch: u64,
    /// Created on first use, when the section is rendered.
    pub(super) slot: RefCell<Option<MotionSlot>>,
}

impl Default for SectionFold {
    fn default() -> Self {
        Self {
            open: true,
            closing: false,
            epoch: 0,
            slot: RefCell::new(None),
        }
    }
}

/// A suspected mod merged from every evidence item that pointed at it.
pub(super) struct SuspectMod {
    pub(super) entry: ModEntry,
    pub(super) confidence: String,
    pub(super) reasons: Vec<MatchReason>,
    /// Evidence kinds that pointed at this mod; one entry per evidence item.
    pub(super) evidence: Vec<EvidenceKind>,
}

#[derive(Default)]
pub(crate) struct CrashPageState {
    /// Bumped whenever the record list is rebuilt.
    pub(super) generation: u64,
    /// Bumped whenever an analysis is requested, so stale results are dropped.
    pub(super) analysis_token: u64,
    pub(super) records: Vec<CrashRecord>,
    pub(super) selected: Option<usize>,
    pub(super) scanning: bool,
    pub(super) error: Option<String>,
    pub(super) analysis: Option<RecordAnalysis>,
    pub(super) preview_ticket: u64,
    pub(super) preview: Option<LogPreview>,
    /// Focus target for the record list, so the list can be driven by keyboard.
    pub(super) list_focus: Option<FocusHandle>,
    /// Scroll position of the record list, so the selected row can be revealed.
    pub(super) list_scroll: ScrollHandle,
    /// Collapse state of the detail sections, kept across record refreshes.
    pub(super) folds: [SectionFold; 3],
    /// Unified store handle, opened in the background on first use.
    pub(super) store: Option<Store>,
    /// Window width in DIP reported by the shell; `0` until it reports one.
    pub(crate) viewport_width: f32,
}

/// Column widths of the log table.
pub(super) struct CrashColumns {
    pub(super) kind: f32,
    pub(super) location: f32,
    pub(super) content: f32,
    pub(super) mods: f32,
    pub(super) actions: f32,
}

pub(super) struct LogPreview {
    pub(super) path: PathBuf,
    pub(super) result: Option<Result<String, String>>,
}
