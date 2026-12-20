//! Shared imports for Crash Analysis submodules.

pub(super) use std::collections::HashSet;
pub(super) use std::path::{Path, PathBuf};

pub(super) use gpui_kit::component::button::{Button, ButtonVariants as _};
pub(super) use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
pub(super) use gpui_kit::component::label::Label;
pub(super) use gpui_kit::component::list::ListItem;
pub(super) use gpui_kit::component::tab::{Tab, TabBar};
pub(super) use gpui_kit::component::table::TableHead;
pub(super) use gpui_kit::component::tooltip::Tooltip;
pub(super) use gpui_kit::component::IconName;
pub(super) use gpui_kit::prelude::FluentBuilder as _;
pub(super) use crate::ui::pages::shared_page::{ellipsize, format_size};
pub(super) use crate::ui::theme;
pub(super) use gpui_kit::StatefulInteractiveElement as _;
pub(super) use gpui_kit::*;

pub(super) use crate::contracts::{ModEntry, Route};
pub(super) use crate::crash::{
    self, AnalysisVerdict, CrashRecord, EvidenceKind, EvidenceStrength, FindingSeverity, MatchReason,
    RecordAnalysis, RecordEvidence, RecordKind, SupplementSource,
};
pub(super) use crate::store::Store;

pub(super) use crate::ui::motion;
pub(super) use crate::ui::shared::{
    action_button, badge, card, empty_state, error_state, loading_state,
    mono_muted, mono_text, muted, page_heading, pick, styled_text, tiny, BadgeTone,
    ButtonKind, Lang, TextKind, Tone,
};
pub(super) use crate::ui::shell::{AppView, DiagnosticsTab, ModFilter};