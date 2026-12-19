//! Shared imports for Crash Analysis submodules.

pub(super) use std::cell::RefCell;
pub(super) use std::collections::HashSet;
pub(super) use std::path::{Path, PathBuf};

pub(super) use gpui_kit::component::button::{Button, ButtonVariants as _};
pub(super) use gpui_kit::component::list::ListItem;
pub(super) use gpui_kit::component::tab::{Tab, TabBar};
pub(super) use gpui_kit::component::table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow};
pub(super) use gpui_kit::component::tooltip::Tooltip;
pub(super) use gpui_kit::component::IconName;
pub(super) use gpui_kit::prelude::FluentBuilder as _;
pub(super) use crate::ui::pages::shared_page::{ellipsize, format_size};
pub(super) use crate::ui::theme;
pub(super) use gpui_kit::StatefulInteractiveElement as _;
pub(super) use gpui_kit::*;

pub(super) use crate::contracts::{ModEntry, Route};
pub(super) use crate::crash::{self, CrashRecord, EvidenceKind, MatchReason, RecordAnalysis, RecordEvidence};
pub(super) use crate::store::Store;

pub(super) use crate::ui::motion::{self, MotionSlot};
pub(super) use crate::ui::shared::{
    action_button, badge, empty_state, error_state, loading_state, mono_muted, mono_text, muted,
    page_heading, pick, styled_text, subheading, tiny, BadgeTone, ButtonKind, Lang, TextKind, Tone,
};
pub(super) use crate::ui::shell::{AppView, DiagnosticsTab, ModFilter};
