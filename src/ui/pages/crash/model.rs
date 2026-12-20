//! Crash page view model: record summaries, verdict, conflict grouping and runtime evidence.
//!
//! The page only projects facts supplied by the deterministic crash backend,
//! the playset store and launch sessions. Anything that cannot be observed is
//! rendered as unknown, never as a zero or a guessed cause.

use super::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

pub(super) const PATH_CHARS: usize = 72;
pub(super) const SECTIONS: usize = 5;
pub(super) const SECTION_TRAVEL: f32 = 8.0;
pub(super) const LIST_WIDTH: f32 = 172.0;
pub(super) const MIN_LOG_COLUMN: f32 = 180.0;
pub(super) const MIN_CELL_WIDTH: f32 = 100.0;
pub(super) const ROW_PADDING: f32 = 80.0;
pub(super) const PREVIEW_LINES: usize = 240;

/// The user-visible parts of the dedicated crash-analysis subpage.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub(super) enum CrashPanel {
    #[default]
    Results,
    Mods,
    Runtime,
    Troubleshooting,
    Report,
}

impl CrashPanel {
    pub(super) const ALL: [Self; SECTIONS] = [
        Self::Results,
        Self::Mods,
        Self::Runtime,
        Self::Troubleshooting,
        Self::Report,
    ];

    pub(super) fn index(self) -> usize {
        match self {
            Self::Results => 0,
            Self::Mods => 1,
            Self::Runtime => 2,
            Self::Troubleshooting => 3,
            Self::Report => 4,
        }
    }

    pub(super) fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::Results, Lang::Zh) => "诊断结果",
            (Self::Results, Lang::En) => "Findings",
            (Self::Mods, Lang::Zh) => "Mod 冲突",
            (Self::Mods, Lang::En) => "Mod conflicts",
            (Self::Runtime, Lang::Zh) => "运行变化",
            (Self::Runtime, Lang::En) => "Run changes",
            (Self::Troubleshooting, Lang::Zh) => "排障助手",
            (Self::Troubleshooting, Lang::En) => "Troubleshooting",
            (Self::Report, Lang::Zh) => "技术报告",
            (Self::Report, Lang::En) => "Technical report",
        }
    }

    pub(super) fn key(self) -> u64 {
        self.index() as u64 + 1
    }
}

/// The motion state for one panel switch, mirroring the settings tab strip:
/// 120 ms, 8 DIP horizontal travel, direction depends on the target.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PanelMotion {
    pub(super) panel: CrashPanel,
    pub(super) from: f32,
    pub(super) offset: f32,
    pub(super) generation: u64,
    pub(super) painted: Rc<Cell<f32>>,
}

impl Default for PanelMotion {
    fn default() -> Self {
        Self {
            panel: CrashPanel::Results,
            from: 0.0,
            offset: 0.0,
            generation: 0,
            painted: Rc::new(Cell::new(0.0)),
        }
    }
}

/// Seed an in-flight horizontal switch from what is already painted.
pub(super) fn section_motion_seed(
    painted: f32,
    previous_from: f32,
    previous_offset: f32,
    direction: f32,
) -> (f32, f32) {
    let painted = painted.clamp(0.0, 1.0);
    if painted >= 0.999 {
        return (0.0, SECTION_TRAVEL * direction);
    }
    let progress = if previous_from < 0.999 {
        ((painted - previous_from) / (1.0 - previous_from)).clamp(0.0, 1.0)
    } else {
        1.0
    };
    (painted, previous_offset * (1.0 - progress))
}

/// A conservative headline, derived only from observed evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CrashVerdict {
    pub(super) headline: String,
    pub(super) reason: String,
    pub(super) tone: Tone,
    /// The single most useful real next action, with its evidence index.
    pub(super) next_step: String,
    pub(super) next_done: bool,
}

/// One real runtime fact. `None` means it could not be observed and is shown
/// as unknown, never as a clean result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RuntimeFact {
    pub(super) label: &'static str,
    pub(super) value: String,
    pub(super) tone: Tone,
}

/// Facts read from the store for the current game, captured off the UI thread.
#[derive(Clone, Debug, Default)]
pub(super) struct CrashRuntime {
    pub(super) available: bool,
    pub(super) error: Option<String>,
    pub(super) active_playset: Option<String>,
    pub(super) active_mod_ids: Vec<String>,
    pub(super) active_enabled: usize,
    pub(super) diff: Option<crate::playsets::ModDiffSummary>,
    pub(super) session: Option<crate::launch::session::LaunchSession>,
    pub(super) load_revision: Option<String>,
    /// Read-only dependency model of the active playset, from the real
    /// troubleshooting service. `None` means it could not be derived.
    pub(super) dependency: Option<crate::crash::troubleshoot::DependencyModel>,
    pub(super) dependency_error: Option<String>,
    /// Persisted troubleshooting sessions and run history, newest first.
    pub(super) troubleshoot_sessions: Vec<crate::crash::troubleshoot::TroubleshootSession>,
    pub(super) troubleshoot_error: Option<String>,
    pub(super) run_history: Vec<crate::crash::snapshot::RunSnapshot>,
    pub(super) run_history_error: Option<String>,
}

/// The locally rendered Markdown report derived from this record analysis.
#[derive(Clone, Debug, Default)]
pub(super) struct CrashReport {
    pub(super) markdown: String,
}

/// A suspected mod merged from every evidence item that pointed at it.
#[derive(Clone)]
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
    pub(crate) generation: u64,
    /// Bumped whenever an analysis is requested, so stale results are dropped.
    pub(crate) analysis_token: u64,
    pub(crate) records: Vec<CrashRecord>,
    pub(crate) selected: Option<usize>,
    pub(crate) scanning: bool,
    pub(crate) error: Option<String>,
    pub(crate) analysis: Option<RecordAnalysis>,
    pub(crate) preview_ticket: u64,
    pub(crate) preview: Option<LogPreview>,
    /// Focus target for the record list, so the list can be driven by keyboard.
    pub(crate) list_focus: Option<FocusHandle>,
    pub(crate) list_scroll: ScrollHandle,
    /// The active subpage section and its shared horizontal transition state.
    pub(crate) panel: CrashPanel,
    pub(crate) panel_motion: PanelMotion,
    pub(crate) panel_motion_key: u64,
    /// Store-derived real runtime facts for the selected game.
    pub(crate) runtime: Option<CrashRuntime>,
    pub(crate) runtime_loading: bool,
    pub(crate) report: Option<CrashReport>,
    /// Unified store handle, opened in the background on first use.
    pub(crate) store: Option<Store>,
    /// Window width in DIP reported by the shell; `0` until it reports one.
    pub(crate) viewport_width: f32,
    /// Evidence groups the user expanded after their repeated items were folded.
    pub(crate) expanded_evidence: HashSet<String>,
}

/// Column widths of the evidence table.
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