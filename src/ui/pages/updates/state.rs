//! Update page state and transfer model.

use super::prelude::*;

pub(super) const ROW_HEIGHT: f32 = 44.0;
pub(super) const ROW_HEIGHT_WITH_DETAIL: f32 = 60.0;
/// Label column of a settings row.
pub(super) const LABEL_WIDTH: f32 = 200.0;
/// Minimum width of the control column. Together with the label column and the
/// 20 DIP gap this makes rows stack once the form is narrower than 520 DIP,
/// which is the narrow-window rule from UI-SPEC §5.1. Using the real available
/// width keeps the breakpoint exact without a viewport-width field on the page.
pub(super) const CONTROL_MIN_WIDTH: f32 = 300.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Phase {
    #[default]
    Idle,
    Downloading,
    Verifying,
    Ready,
    Installing,
}

pub(super) struct Transfer {
    pub(super) received: AtomicU64,
    pub(super) total: AtomicU64,
    pub(super) verifying: AtomicBool,
    pub(super) cancelled: AtomicBool,
    pub(super) done: AtomicBool,
    pub(super) result: Mutex<Option<AppResult<PathBuf>>>,
}

impl Default for Transfer {
    fn default() -> Self {
        Self {
            received: AtomicU64::new(0),
            total: AtomicU64::new(0),
            verifying: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            done: AtomicBool::new(false),
            result: Mutex::new(None),
        }
    }
}

#[derive(Default)]
pub(super) struct UpdatesPage {
    pub(super) phase: Phase,
    pub(super) package: Option<PathBuf>,
    /// SHA-256 the ready package was downloaded and verified against.
    pub(super) package_sha256: Option<String>,
    pub(super) transfer: Option<Arc<Transfer>>,
    pub(super) error: Option<String>,
    pub(super) notice: Option<String>,
    pub(super) last_result: Option<(bool, String)>,
    pub(super) installation: Option<Installation>,
    pub(super) installation_loaded: bool,
    pub(super) repo: Option<crate::store::UpdateRepo>,
    pub(super) local_failure: Option<String>,
    pub(super) initial_load_started: bool,
    pub(super) status_motion: Option<MotionSlot>,
}

impl Global for UpdatesPage {}
