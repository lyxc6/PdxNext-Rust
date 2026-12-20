//! Shared imports for diagnostics submodules.

pub(super) use std::path::PathBuf;
pub(super) use std::sync::Arc;
pub(super) use std::time::Duration;

pub(super) use gpui_kit::base::StyledExt as _;
pub(super) use gpui_kit::component::button::{Toggle, ToggleGroup};
pub(super) use gpui_kit::component::button::{Button, ButtonVariants as _};
pub(super) use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
pub(super) use gpui_kit::component::chart::LineChart;
pub(super) use gpui_kit::component::label::Label;
pub(super) use gpui_kit::component::ActiveTheme as _;
pub(super) use gpui_kit::component::scroll::ScrollableElement as _;
pub(super) use gpui_kit::component::tab::{Tab, TabBar};
pub(super) use gpui_kit::component::clipboard::Clipboard;
pub(super) use gpui_kit::component::Sizable as _;
pub(super) use gpui_kit::prelude::FluentBuilder as _;
pub(super) use crate::ui::theme;
pub(super) use gpui_kit::*;

pub(super) use crate::contracts::Route;
pub(super) use crate::diagnostics::perf::{self, SampleInterval};
pub(super) use crate::diagnostics::runtime::{
    timing_stat, NetworkProbe, PhaseTimer, ProcessMonitor, ProcessSample, ProcessTarget,
    TimingPhase, CLEARABLE_CACHES,
};
pub(super) use crate::diagnostics::system::{GpuProcessUsage, MetricGap, SystemMonitor, SystemSample};
pub(super) use crate::diagnostics::summary::{DiagnosticsSummary, ImageCacheUsage};
pub(super) use crate::diagnostics::viewer::{LogFilter, LogTail};

pub(super) use crate::ui::shell::{AppView, DiagnosticsTab};
pub(super) use crate::ui::shared::{
    action_button, badge, dot, empty_state, info_banner, loading_state, mono_text, mono_muted,
    muted, page_heading, pick, styled_text, BadgeTone, ButtonKind, Lang, TextKind, Tone,
};
pub(super) use crate::ui::motion::{MotionPreset, MotionSlot, MotionSpec};
