//! Interaction state, derived rows and actions for the playset page.
//!
//! The GPUI page keeps one `PlaysetInteraction` next to its existing
//! `PlaySetService`. Rendering reads `candidate_rows`, `member_rows`, the
//! preview and prompt; every user intent goes through a method here. Methods
//! that change membership or enabled flags return a `PlaysetChange` snapshot;
//! the page hands it to `adapter::persist_change` off the render path and then
//! calls `mark_write_success` or `mark_write_failed` with its generation.

use std::collections::{BTreeSet, HashMap};

use crate::contracts::{GameInstallation, ModEntry, PlaySet, PlaySetMod};
use crate::mods::AutoSortMode;

use super::model::{
    candidate_rows, key, member_rows, move_group, ordered_mods, renumber, DependencyIssue,
    LibraryIndex, MemberRow,
};
use super::sort_preview::{apply_preview, compute_sort_preview, SortPreview};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ClickModifiers {
    pub ctrl: bool,
    pub shift: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Column {
    Candidates,
    Members,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveDirection {
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropTarget {
    Start,
    End,
    Before(String),
    After(String),
    /// Left pane: membership is removed from the playset. Library content is
    /// never touched.
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaysetDrag {
    pub set_id: String,
    pub side: Column,
    pub ids: Vec<String>,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchPrompt {
    pub source: BatchSource,
    pub mod_ids: Vec<String>,
    pub dependency_issues: Vec<DependencyIssue>,
    pub placement: DropTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchSource {
    Columns,
    AddPicker,
}

/// A complete before/after image of the selected playset. The adapter writes
/// `after` only if the current stored set still matches `before`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaysetChange {
    pub generation: u64,
    pub label: &'static str,
    pub before: PlaySet,
    pub after: PlaySet,
}

#[derive(Clone, Debug)]
struct HistoryEntry {
    label: &'static str,
    before: PlaySet,
    after: PlaySet,
}

#[derive(Clone, Debug)]
struct PendingWrite {
    generation: u64,
    change: PlaysetChange,
    clear_preview_on_success: bool,
    close_picker_on_success: bool,
    undo_before: Vec<HistoryEntry>,
    redo_before: Vec<HistoryEntry>,
    sort_preview_before: Option<SortPreview>,
    batch_prompt_before: Option<BatchPrompt>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AddPickerState {
    pub query: String,
    pub scroll_y: f32,
}

impl Default for AddPickerState {
    fn default() -> Self {
        Self {
            query: String::new(),
            scroll_y: 0.0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct SelectionSet {
    order: Vec<String>,
    keys: BTreeSet<String>,
}

impl SelectionSet {
    fn contains(&self, id: &str) -> bool {
        self.keys.contains(&key(id))
    }
    fn insert(&mut self, id: &str) {
        if self.keys.insert(key(id)) {
            self.order.push(id.to_string());
        }
    }
    fn remove(&mut self, id: &str) {
        let lower = key(id);
        if self.keys.remove(&lower) {
            self.order.retain(|existing| key(existing) != lower);
        }
    }
    fn replace(&mut self, ids: &[String]) {
        self.clear();
        for id in ids {
            self.insert(id);
        }
    }
    fn clear(&mut self) {
        self.order.clear();
        self.keys.clear();
    }
    fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        let mut next = Vec::new();
        let mut keys = BTreeSet::new();
        for id in std::mem::take(&mut self.order) {
            if keep(&id) && keys.insert(key(&id)) {
                next.push(id);
            }
        }
        self.order = next;
        self.keys = keys;
    }
}

#[derive(Clone, Debug)]
struct AddPicker {
    view: AddPickerState,
    checked: SelectionSet,
    anchor: Option<String>,
}

impl Default for AddPicker {
    fn default() -> Self {
        Self {
            view: AddPickerState::default(),
            checked: SelectionSet::default(),
            anchor: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InteractionError {
    NoSet,
    NotFound(String),
    WriteInProgress,
    InvalidTarget,
}

impl std::fmt::Display for InteractionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSet => formatter.write_str("没有选中的播放集"),
            Self::NotFound(id) => write!(formatter, "找不到条目: {id}"),
            Self::WriteInProgress => formatter.write_str("上一条写入尚未完成"),
            Self::InvalidTarget => formatter.write_str("无效的目标位置"),
        }
    }
}

impl std::error::Error for InteractionError {}

pub type InteractionResult<T> = Result<T, InteractionError>;

#[derive(Clone, Debug, Default)]
pub struct PlaysetInteraction {
    saved: Option<PlaySet>,
    working: Option<PlaySet>,
    library: Vec<ModEntry>,
    index: LibraryIndex,
    translations: HashMap<String, String>,
    left_query: String,
    right_query: String,
    left_scroll_y: f32,
    right_scroll_y: f32,
    candidates: SelectionSet,
    members: SelectionSet,
    candidate_anchor: Option<String>,
    member_anchor: Option<String>,
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    pending: Option<PendingWrite>,
    generation: u64,
    revision: u64,
    add_picker: Option<AddPicker>,
    pending_batch: Option<BatchPrompt>,
    sort_preview: Option<SortPreview>,
    last_write_error: Option<String>,
}

impl PlaysetInteraction {
    pub fn new() -> Self {
        Self::default()
    }

    /// Select a playset and reset per-set interaction state. Call this when
    /// entering the page, switching playset, or replacing stale data after a
    /// conflict. Independent column searches start fresh for a new set.
    pub fn select_set(&mut self, set: &PlaySet) {
        self.saved = Some(set.clone());
        self.working = Some(super::model::normalize_set(set));
        self.candidates.clear();
        self.members.clear();
        self.candidate_anchor = None;
        self.member_anchor = None;
        self.left_query.clear();
        self.right_query.clear();
        self.left_scroll_y = 0.0;
        self.right_scroll_y = 0.0;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.pending = None;
        self.add_picker = None;
        self.pending_batch = None;
        self.sort_preview = None;
        self.last_write_error = None;
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Replace the loaded library snapshot and rebuild the lookup index. The
    /// dependency closure normally calls `mods::dependencies_for`; it is only
    /// evaluated here, never during rendering.
    pub fn load_library(
        &mut self,
        library: Vec<ModEntry>,
        dependency_of: impl Fn(&ModEntry) -> Vec<String>,
    ) {
        self.index = LibraryIndex::build(&library, dependency_of);
        self.library = library;
        self.sort_preview = None;
        self.retain_valid_selection();
    }

    pub fn set_translations(&mut self, translations: HashMap<String, String>) {
        self.translations = translations;
    }

    pub fn library(&self) -> &[ModEntry] {
        &self.library
    }

    pub fn working_set(&self) -> Option<&PlaySet> {
        self.working.as_ref()
    }

    pub fn saved_set(&self) -> Option<&PlaySet> {
        self.saved.as_ref()
    }

    pub fn is_dirty(&self) -> bool {
        match (&self.saved, &self.working) {
            (Some(saved), Some(working)) => !content_eq(saved, working),
            _ => false,
        }
    }

    pub fn is_writing(&self) -> bool {
        self.pending.is_some()
    }

    pub fn pending_generation(&self) -> Option<u64> {
        self.pending.as_ref().map(|pending| pending.generation)
    }

    pub fn last_write_error(&self) -> Option<&str> {
        self.last_write_error.as_deref()
    }

    pub fn clear_write_error(&mut self) {
        self.last_write_error = None;
    }

    pub fn left_query(&self) -> &str {
        &self.left_query
    }

    pub fn right_query(&self) -> &str {
        &self.right_query
    }

    pub fn left_scroll_y(&self) -> f32 {
        self.left_scroll_y
    }

    pub fn right_scroll_y(&self) -> f32 {
        self.right_scroll_y
    }

    pub fn set_left_query(&mut self, query: impl Into<String>) {
        self.left_query = query.into();
        self.candidate_anchor = None;
    }

    pub fn set_right_query(&mut self, query: impl Into<String>) {
        self.right_query = query.into();
        self.member_anchor = None;
    }

    pub fn set_left_scroll_y(&mut self, offset: f32) {
        self.left_scroll_y = finite_offset(offset);
    }

    pub fn set_right_scroll_y(&mut self, offset: f32) {
        self.right_scroll_y = finite_offset(offset);
    }

    pub fn candidate_rows(&self) -> Vec<super::model::CandidateRow> {
        let Some(set) = self.working.as_ref() else {
            return Vec::new();
        };
        candidate_rows(
            &self.library,
            set,
            &self.left_query,
            &self.translations,
            &self.candidates.keys,
        )
    }

    pub fn member_rows(&self) -> Vec<MemberRow> {
        let Some(set) = self.working.as_ref() else {
            return Vec::new();
        };
        let issues = self.dependency_issues();
        let rows = member_rows(
            &self.library,
            set,
            &Default::default(),
            &issues,
            &self.members.keys,
        );
        let needle = self.right_query.trim().to_lowercase();
        rows.into_iter()
            .filter(|row| {
                if needle.is_empty() {
                    return true;
                }
                let local_match = row
                    .local_index
                    .and_then(|index| self.library.get(index))
                    .is_some_and(|entry| super::model::matches_query(entry, &needle, None));
                local_match
                    || row.display_name.to_lowercase().contains(&needle)
                    || row.mod_id.to_lowercase().contains(&needle)
            })
            .collect()
    }

    /// All current dependency diagnostics for the selected draft. Missing,
    /// disabled and cyclic targets are separate states.
    pub fn dependency_issues(&self) -> Vec<DependencyIssue> {
        match self.working.as_ref() {
            Some(set) => self.index.dependency_issues(set, &self.library),
            None => Vec::new(),
        }
    }

    /// Simulate adding `mod_ids` at `placement` and return only diagnostics
    /// that would be introduced. Nothing is changed.
    pub fn dependency_hints_adding(
        &self,
        mod_ids: &[String],
        placement: &DropTarget,
    ) -> Vec<DependencyIssue> {
        let (Some(set), Some(index)) = (self.working.as_ref(), self.target_index(placement)) else {
            return Vec::new();
        };
        let mut prospective = set.clone();
        prospective.mods =
            super::model::insert_many_at(prospective.mods, mod_ids, index, true).0;
        let before: BTreeSet<(String, String, u8)> = self
            .dependency_issues()
            .into_iter()
            .map(|issue| (key(&issue.mod_id), key(&issue.target), issue.state.clone() as u8))
            .collect();
        self.index
            .dependency_issues(&prospective, &self.library)
            .into_iter()
            .filter(|issue| {
                !before.contains(&(
                    key(&issue.mod_id),
                    key(&issue.target),
                    issue.state.clone() as u8,
                ))
            })
            .collect()
    }

    #[allow(dead_code)]
    fn _generation_placeholder(&self) {}

    fn retain_valid_selection(&mut self) {
        let working = self.working.clone();
        let library_ids: BTreeSet<String> = self.library.iter().map(|entry| key(&entry.id)).collect();
        self.candidates.retain(|id| {
            library_ids.contains(&key(id))
                && working.as_ref().is_none_or(|set| {
                    !set.mods.iter().any(|item| key(&item.mod_id) == key(id))
                })
        });
        if let Some(set) = working.as_ref() {
            let member_keys: BTreeSet<String> =
                set.mods.iter().map(|item| key(&item.mod_id)).collect();
            self.members.retain(|id| member_keys.contains(&key(id)));
            if let Some(picker) = self.add_picker.as_mut() {
                picker.checked.retain(|id| !member_keys.contains(&key(id)));
            }
        }
        if let Some(anchor) = self.candidate_anchor.clone() {
            if !self.candidates.contains(&anchor) {
                self.candidate_anchor = None;
            }
        }
        if let Some(anchor) = self.member_anchor.clone() {
            if !self.members.contains(&anchor) {
                self.member_anchor = None;
            }
        }
        if let Some(picker) = self.add_picker.as_mut() {
            if let Some(anchor) = picker.anchor.clone() {
                if !picker.checked.contains(&anchor) {
                    picker.anchor = None;
                }
            }
        }
    }

    fn visible_ids(&self, column: Column) -> Vec<String> {
        match column {
            Column::Candidates => self
                .candidate_rows()
                .into_iter()
                .map(|row| row.mod_id)
                .collect(),
            Column::Members => self
                .member_rows()
                .into_iter()
                .map(|row| row.mod_id)
                .collect(),
        }
    }

    fn selection_mut(&mut self, column: Column) -> &mut SelectionSet {
        match column {
            Column::Candidates => &mut self.candidates,
            Column::Members => &mut self.members,
        }
    }

    fn selection(&self, column: Column) -> &SelectionSet {
        match column {
            Column::Candidates => &self.candidates,
            Column::Members => &self.members,
        }
    }

    /// Checkbox semantics: toggle exactly one row. Never changes enabled state
    /// or drags a range anchor.
    pub fn set_checked(&mut self, column: Column, mod_id: &str, checked: bool) -> InteractionResult<bool> {
        let visible: BTreeSet<String> = self.visible_ids(column).into_iter().map(|id| key(&id)).collect();
        if !visible.contains(&key(mod_id)) {
            return Err(InteractionError::NotFound(mod_id.to_string()));
        }
        let changed = if checked {
            let before = self.selection(column).contains(mod_id);
            self.selection_mut(column).insert(mod_id);
            !before
        } else {
            let before = self.selection(column).contains(mod_id);
            self.selection_mut(column).remove(mod_id);
            before
        };
        match column {
            Column::Candidates => self.candidate_anchor = Some(mod_id.to_string()),
            Column::Members => self.member_anchor = Some(mod_id.to_string()),
        }
        Ok(changed)
    }

    /// Row click with Ctrl/Shift, matching Windows list selection. Plain click
    /// replaces selection; Ctrl toggles; Shift replaces with the visible range
    /// from the anchor; Ctrl+Shift adds the range. Selection never writes.
    pub fn click_row(
        &mut self,
        column: Column,
        mod_id: &str,
        modifiers: ClickModifiers,
    ) -> InteractionResult<bool> {
        let visible = self.visible_ids(column);
        let Some(target) = visible.iter().position(|id| key(id) == key(mod_id)) else {
            return Err(InteractionError::NotFound(mod_id.to_string()));
        };
        let before = self.selection(column).clone();
        let anchor = match column {
            Column::Candidates => self.candidate_anchor.clone(),
            Column::Members => self.member_anchor.clone(),
        };
        if modifiers.shift {
            let anchor_position = anchor
                .as_deref()
                .and_then(|anchor| visible.iter().position(|id| key(id) == key(anchor)))
                .unwrap_or(target);
            let (from, to) = if anchor_position <= target {
                (anchor_position, target)
            } else {
                (target, anchor_position)
            };
            if !modifiers.ctrl {
                self.selection_mut(column).clear();
            }
            for id in &visible[from..=to] {
                self.selection_mut(column).insert(id);
            }
            let anchor_was_missing = anchor.as_deref().is_none_or(|anchor| {
                !visible.iter().any(|id| key(id) == key(anchor))
            });
            if anchor_was_missing {
                match column {
                    Column::Candidates => self.candidate_anchor = Some(mod_id.to_string()),
                    Column::Members => self.member_anchor = Some(mod_id.to_string()),
                }
            }
        } else if modifiers.ctrl {
            if self.selection(column).contains(mod_id) {
                self.selection_mut(column).remove(mod_id);
            } else {
                self.selection_mut(column).insert(mod_id);
            }
            match column {
                Column::Candidates => self.candidate_anchor = Some(mod_id.to_string()),
                Column::Members => self.member_anchor = Some(mod_id.to_string()),
            }
        } else {
            let id = visible[target].clone();
            self.selection_mut(column).replace(&[id]);
            match column {
                Column::Candidates => self.candidate_anchor = Some(mod_id.to_string()),
                Column::Members => self.member_anchor = Some(mod_id.to_string()),
            }
        }
        Ok(before != *self.selection(column))
    }

    pub fn select_all_visible(&mut self, column: Column) -> usize {
        let ids = self.visible_ids(column);
        let before = self.selection(column).order.len();
        for id in &ids {
            self.selection_mut(column).insert(id);
        }
        self.selection(column).order.len().saturating_sub(before)
    }

    pub fn clear_selection(&mut self, column: Column) {
        self.selection_mut(column).clear();
        match column {
            Column::Candidates => self.candidate_anchor = None,
            Column::Members => self.member_anchor = None,
        }
    }

    /// Checked rows including those hidden by the current search.
    pub fn selected_ids(&self, column: Column) -> Vec<String> {
        let selection = self.selection(column);
        match column {
            Column::Candidates => selection
                .order
                .iter()
                .filter(|id| {
                    self.index.position(id).is_some()
                        && self.working.as_ref().is_some_and(|set| {
                            !set.mods.iter().any(|item| key(&item.mod_id) == key(id))
                        })
                })
                .cloned()
                .collect(),
            Column::Members => selection.order.clone(),
        }
    }

    pub fn selected_count(&self, column: Column) -> usize {
        self.selected_ids(column).len()
    }

    /// All visible rows checked? Used for the Select All button state.
    pub fn all_visible_selected(&self, column: Column) -> bool {
        let visible = self.visible_ids(column);
        !visible.is_empty()
            && visible
                .iter()
                .all(|id| self.selection(column).contains(id))
    }

    /// Drag payload: dragging a checked row carries every checked row in check
    /// order (candidates) or real load order (members); dragging an unchecked
    /// row carries only itself.
    pub fn begin_drag(&self, side: Column, pressed_id: &str) -> Option<PlaysetDrag> {
        let working = self.working.as_ref()?;
        let visible = self.visible_ids(side);
        if !visible.iter().any(|id| key(id) == key(pressed_id)) {
            return None;
        }
        let ids = if self.selection(side).contains(pressed_id) {
            match side {
                Column::Members => ordered_mods(&working.mods)
                    .into_iter()
                    .map(|item| item.mod_id)
                    .filter(|id| self.members.contains(id))
                    .collect(),
                Column::Candidates => self.selected_ids(Column::Candidates),
            }
        } else {
            vec![pressed_id.to_string()]
        };
        if ids.is_empty() {
            return None;
        }
        Some(PlaysetDrag {
            set_id: working.id.clone(),
            side,
            ids,
            revision: self.revision,
        })
    }

    fn ensure_idle(&self) -> InteractionResult<()> {
        if self.pending.is_some() {
            Err(InteractionError::WriteInProgress)
        } else {
            Ok(())
        }
    }

    fn target_index(&self, target: &DropTarget) -> Option<usize> {
        let ordered = ordered_mods(&self.working.as_ref()?.mods);
        match target {
            DropTarget::Start => Some(0),
            DropTarget::End => Some(ordered.len()),
            DropTarget::Before(id) => ordered
                .iter()
                .position(|item| key(&item.mod_id) == key(id)),
            DropTarget::After(id) => ordered
                .iter()
                .position(|item| key(&item.mod_id) == key(id))
                .map(|position| position + 1),
            DropTarget::Remove => None,
        }
    }

    /// Cross-column and in-column drop. Left-to-right inserts at the real
    /// load-order position; right-to-right moves the dragged checked group;
    /// right-to-left removes membership only and never deletes library files.
    pub fn drop(
        &mut self,
        drag: &PlaysetDrag,
        target: DropTarget,
    ) -> InteractionResult<Option<PlaysetChange>> {
        self.ensure_idle()?;
        let Some(working) = self.working.clone() else {
            return Err(InteractionError::NoSet);
        };
        if drag.set_id != working.id || drag.revision != self.revision {
            return Err(InteractionError::InvalidTarget);
        }
        if drag.ids.is_empty() {
            return Ok(None);
        }
        match (drag.side, &target) {
            (Column::Candidates, DropTarget::Remove) => Ok(None),
            (Column::Candidates, _) => {
                let Some(index) = self.target_index(&target) else {
                    return Err(InteractionError::InvalidTarget);
                };
                let (mods, added) =
                    super::model::insert_many_at(working.mods.clone(), &drag.ids, index, true);
                if added.is_empty() {
                    return Ok(None);
                }
                let mut after = working;
                after.mods = mods;
                self.record_change("add", after, false, false).map(Some)
            }
            (Column::Members, DropTarget::Remove) => {
                let keys: BTreeSet<String> = drag.ids.iter().map(|id| key(id)).collect();
                let mut mods: Vec<PlaySetMod> = working
                    .mods
                    .iter()
                    .filter(|item| !keys.contains(&key(&item.mod_id)))
                    .cloned()
                    .collect();
                if mods.len() == working.mods.len() {
                    return Ok(None);
                }
                renumber(&mut mods);
                let mut after = working;
                after.mods = mods;
                self.record_change("remove", after, false, false).map(Some)
            }
            (Column::Members, _) => {
                let keys: BTreeSet<String> = drag.ids.iter().map(|id| key(id)).collect();
                let movement = match &target {
                    DropTarget::Start => Some(super::model::MovePosition::Start),
                    DropTarget::End => Some(super::model::MovePosition::End),
                    DropTarget::Before(id) => Some(super::model::MovePosition::Before(id.clone())),
                    DropTarget::After(id) => Some(super::model::MovePosition::After(id.clone())),
                    DropTarget::Remove => None,
                };
                let moving_keys: std::collections::HashSet<String> = keys.into_iter().collect();
                let next = movement
                    .as_ref()
                    .and_then(|movement| move_group(&working.mods, &moving_keys, movement));
                let Some(mods) = next else {
                    return Ok(None);
                };
                let mut after = working;
                after.mods = mods;
                self.record_change("reorder", after, false, false).map(Some)
            }
        }
    }

    fn record_change(
        &mut self,
        label: &'static str,
        after: PlaySet,
        clear_preview_on_success: bool,
        close_picker_on_success: bool,
    ) -> InteractionResult<PlaysetChange> {
        self.ensure_idle()?;
        let Some(before) = self.working.clone() else {
            return Err(InteractionError::NoSet);
        };
        if content_eq(&before, &after) {
            return Err(InteractionError::InvalidTarget);
        }
        let generation = self.generation.wrapping_add(1);
        self.generation = generation;
        let change = PlaysetChange {
            generation,
            label,
            before: before.clone(),
            after: after.clone(),
        };
        let pending = PendingWrite {
            generation,
            change: change.clone(),
            clear_preview_on_success,
            close_picker_on_success,
            undo_before: self.undo_stack.clone(),
            redo_before: self.redo_stack.clone(),
            sort_preview_before: self.sort_preview.clone(),
            batch_prompt_before: self.pending_batch.clone(),
        };
        self.undo_stack.push(HistoryEntry {
            label,
            before: before.clone(),
            after: after.clone(),
        });
        self.redo_stack.clear();
        self.working = Some(after.clone());
        self.revision = self.revision.wrapping_add(1);
        self.sort_preview = None;
        self.pending_batch = None;
        self.pending = Some(pending);
        Ok(change)
    }

    pub fn add_candidate_at(
        &mut self,
        mod_id: &str,
        target: DropTarget,
    ) -> InteractionResult<Option<PlaysetChange>> {
        self.ensure_idle()?;
        let Some(working) = self.working.clone() else {
            return Err(InteractionError::NoSet);
        };
        if self.index.position(mod_id).is_none() {
            return Err(InteractionError::NotFound(mod_id.to_string()));
        }
        let Some(index) = self.target_index(&target) else {
            return Err(InteractionError::InvalidTarget);
        };
        let (mods, added) =
            super::model::insert_many_at(working.mods.clone(), &[mod_id.to_string()], index, true);
        if added.is_empty() {
            return Ok(None);
        }
        let mut after = working;
        after.mods = mods;
        self.record_change("add", after, false, false).map(Some)
    }

    pub fn toggle_member_enabled(&mut self, mod_id: &str) -> InteractionResult<Option<PlaysetChange>> {
        self.ensure_idle()?;
        let Some(working) = self.working.as_ref() else {
            return Err(InteractionError::NoSet);
        };
        let Some(item) = working
            .mods
            .iter()
            .find(|item| key(&item.mod_id) == key(mod_id))
        else {
            return Err(InteractionError::NotFound(mod_id.to_string()));
        };
        let enabled = !item.enabled;
        self.set_member_enabled(mod_id, enabled)
    }

    /// Change only the enabled flag of an existing member. Membership and
    /// checked state are untouched; a missing member is an error, not an add.
    pub fn set_member_enabled(
        &mut self,
        mod_id: &str,
        enabled: bool,
    ) -> InteractionResult<Option<PlaysetChange>> {
        self.ensure_idle()?;
        let Some(mut after) = self.working.clone() else {
            return Err(InteractionError::NoSet);
        };
        let Some(item) = after
            .mods
            .iter_mut()
            .find(|item| key(&item.mod_id) == key(mod_id))
        else {
            return Err(InteractionError::NotFound(mod_id.to_string()));
        };
        if item.enabled == enabled {
            return Ok(None);
        }
        item.enabled = enabled;
        self.record_change("toggle", after, false, false).map(Some)
    }

    /// Enable or disable every current member. This never adds candidates,
    /// removes members or changes check marks.
    pub fn set_all_enabled(&mut self, enabled: bool) -> InteractionResult<Option<PlaysetChange>> {
        self.ensure_idle()?;
        let Some(mut after) = self.working.clone() else {
            return Err(InteractionError::NoSet);
        };
        if !after.mods.iter().any(|item| item.enabled != enabled) {
            return Ok(None);
        }
        for item in after.mods.iter_mut() {
            item.enabled = enabled;
        }
        self.record_change("toggle_all", after, false, false).map(Some)
    }

    pub fn set_enabled_for_selected(&mut self, enabled: bool) -> InteractionResult<Option<PlaysetChange>> {
        self.ensure_idle()?;
        let selected = self.selected_ids(Column::Members);
        if selected.is_empty() {
            return Ok(None);
        }
        let keys: BTreeSet<String> = selected.into_iter().map(|id| key(&id)).collect();
        let Some(mut after) = self.working.clone() else {
            return Err(InteractionError::NoSet);
        };
        if !after
            .mods
            .iter()
            .any(|item| keys.contains(&key(&item.mod_id)) && item.enabled != enabled)
        {
            return Ok(None);
        }
        for item in after.mods.iter_mut() {
            if keys.contains(&key(&item.mod_id)) {
                item.enabled = enabled;
            }
        }
        self.record_change("toggle", after, false, false).map(Some)
    }

    /// Move one member to a zero-based real load-order position.
    pub fn place_member(&mut self, mod_id: &str, position: usize) -> InteractionResult<Option<PlaysetChange>> {
        self.ensure_idle()?;
        let Some(mut after) = self.working.clone() else {
            return Err(InteractionError::NoSet);
        };
        after.mods = ordered_mods(&after.mods);
        let Some(current) = after
            .mods
            .iter()
            .position(|item| key(&item.mod_id) == key(mod_id))
        else {
            return Err(InteractionError::NotFound(mod_id.to_string()));
        };
        let target = position.min(after.mods.len().saturating_sub(1));
        if target == current {
            return Ok(None);
        }
        let item = after.mods.remove(current);
        after.mods.insert(target, item);
        renumber(&mut after.mods);
        self.record_change("reorder", after, false, false).map(Some)
    }

    /// Move every checked member (including checked rows hidden by search) by
    /// one position across unchecked rows, preserving their relative order.
    pub fn move_selected_step(&mut self, direction: MoveDirection) -> InteractionResult<Option<PlaysetChange>> {
        self.ensure_idle()?;
        let selected_keys: BTreeSet<String> = self
            .selected_ids(Column::Members)
            .into_iter()
            .map(|id| key(&id))
            .collect();
        if selected_keys.len() < 1 {
            return Ok(None);
        }
        let Some(mut after) = self.working.clone() else {
            return Err(InteractionError::NoSet);
        };
        let mut mods = ordered_mods(&after.mods);
        let original: Vec<String> = mods.iter().map(|item| key(&item.mod_id)).collect();
        match direction {
            MoveDirection::Up => {
                for index in 1..mods.len() {
                    let selected_here = selected_keys.contains(&key(&mods[index].mod_id));
                    let selected_prev = selected_keys.contains(&key(&mods[index - 1].mod_id));
                    if selected_here && !selected_prev {
                        mods.swap(index - 1, index);
                    }
                }
            }
            MoveDirection::Down => {
                for index in (0..mods.len().saturating_sub(1)).rev() {
                    let selected_here = selected_keys.contains(&key(&mods[index].mod_id));
                    let selected_next = selected_keys.contains(&key(&mods[index + 1].mod_id));
                    if selected_here && !selected_next {
                        mods.swap(index, index + 1);
                    }
                }
            }
        }
        let next: Vec<String> = mods.iter().map(|item| key(&item.mod_id)).collect();
        if original == next {
            return Ok(None);
        }
        renumber(&mut mods);
        after.mods = mods;
        self.record_change("reorder", after, false, false).map(Some)
    }

    /// Move all checked members to the top or bottom, preserving relative order.
    pub fn move_selected_to_edge(&mut self, bottom: bool) -> InteractionResult<Option<PlaysetChange>> {
        self.ensure_idle()?;
        let selected_keys: BTreeSet<String> = self
            .selected_ids(Column::Members)
            .into_iter()
            .map(|id| key(&id))
            .collect();
        if selected_keys.is_empty() {
            return Ok(None);
        }
        let Some(mut after) = self.working.clone() else {
            return Err(InteractionError::NoSet);
        };
        let ordered = ordered_mods(&after.mods);
        let (selected, remaining): (Vec<_>, Vec<_>) = ordered
            .into_iter()
            .partition(|item| selected_keys.contains(&key(&item.mod_id)));
        let original = after.mods.clone();
        let mut mods = if bottom {
            remaining.into_iter().chain(selected).collect::<Vec<_>>()
        } else {
            selected.into_iter().chain(remaining).collect::<Vec<_>>()
        };
        renumber(&mut mods);
        after.mods = mods;
        if content_eq_set_mods(&after, &original) {
            return Ok(None);
        }
        self.record_change("reorder", after, false, false).map(Some)
    }

    pub fn open_add_picker(&mut self) -> InteractionResult<()> {
        self.ensure_idle()?;
        if self.working.is_none() {
            return Err(InteractionError::NoSet);
        }
        self.add_picker = Some(AddPicker::default());
        self.pending_batch = None;
        Ok(())
    }

    pub fn add_picker(&self) -> Option<&AddPickerState> {
        self.add_picker.as_ref().map(|picker| &picker.view)
    }

    pub fn set_picker_query(&mut self, query: impl Into<String>) {
        if let Some(picker) = self.add_picker.as_mut() {
            picker.view.query = query.into();
            // A range anchor belongs to the list it was set in. Keeping it
            // across searches would make Shift select from an invisible row.
            picker.anchor = None;
        }
    }

    pub fn set_picker_scroll_y(&mut self, offset: f32) {
        if let Some(picker) = self.add_picker.as_mut() {
            picker.view.scroll_y = finite_offset(offset);
        }
    }

    pub fn picker_scroll_y(&self) -> f32 {
        self.add_picker
            .as_ref()
            .map(|picker| picker.view.scroll_y)
            .unwrap_or(0.0)
    }

    /// Single-column chooser rows: only local mods not currently in the
    /// working playset, in library order, filtered only by the picker query.
    pub fn picker_rows(&self) -> Vec<super::model::CandidateRow> {
        let (Some(set), Some(picker)) = (self.working.as_ref(), self.add_picker.as_ref()) else {
            return Vec::new();
        };
        candidate_rows(
            &self.library,
            set,
            &picker.view.query,
            &self.translations,
            &picker.checked.keys,
        )
    }

    fn picker_visible_ids(&self) -> Vec<String> {
        self.picker_rows().into_iter().map(|row| row.mod_id).collect()
    }

    pub fn set_picker_checked(&mut self, mod_id: &str, checked: bool) -> InteractionResult<bool> {
        let visible: BTreeSet<String> = self.picker_visible_ids().into_iter().map(|id| key(&id)).collect();
        if !visible.contains(&key(mod_id)) {
            return Err(InteractionError::NotFound(mod_id.to_string()));
        }
        let Some(picker) = self.add_picker.as_mut() else {
            return Err(InteractionError::NotFound(mod_id.to_string()));
        };
        let before = picker.checked.contains(mod_id);
        if checked {
            picker.checked.insert(mod_id);
        } else {
            picker.checked.remove(mod_id);
        }
        picker.anchor = Some(mod_id.to_string());
        Ok(before != checked)
    }

    pub fn click_picker_row(
        &mut self,
        mod_id: &str,
        modifiers: ClickModifiers,
    ) -> InteractionResult<bool> {
        let visible = self.picker_visible_ids();
        let Some(target) = visible.iter().position(|id| key(id) == key(mod_id)) else {
            return Err(InteractionError::NotFound(mod_id.to_string()));
        };
        let Some(picker) = self.add_picker.as_mut() else {
            return Err(InteractionError::NotFound(mod_id.to_string()));
        };
        let before = picker.checked.clone();
        if modifiers.shift {
            let anchor_position = picker
                .anchor
                .as_deref()
                .and_then(|anchor| visible.iter().position(|id| key(id) == key(anchor)))
                .unwrap_or(target);
            let (from, to) = if anchor_position <= target {
                (anchor_position, target)
            } else {
                (target, anchor_position)
            };
            if !modifiers.ctrl {
                picker.checked.clear();
            }
            for id in &visible[from..=to] {
                picker.checked.insert(id);
            }
            let anchor_missing = picker
                .anchor
                .as_deref()
                .is_none_or(|anchor| !visible.iter().any(|id| key(id) == key(anchor)));
            if anchor_missing {
                picker.anchor = Some(mod_id.to_string());
            }
        } else if modifiers.ctrl {
            if picker.checked.contains(mod_id) {
                picker.checked.remove(mod_id);
            } else {
                picker.checked.insert(mod_id);
            }
            picker.anchor = Some(mod_id.to_string());
        } else {
            let id = visible[target].clone();
            picker.checked.replace(&[id]);
            picker.anchor = Some(mod_id.to_string());
        }
        Ok(before != picker.checked)
    }

    pub fn select_all_picker_visible(&mut self) -> usize {
        let ids = self.picker_visible_ids();
        let Some(picker) = self.add_picker.as_mut() else {
            return 0;
        };
        let before = picker.checked.order.len();
        for id in &ids {
            picker.checked.insert(id);
        }
        picker.checked.order.len().saturating_sub(before)
    }

    pub fn clear_picker_selection(&mut self) {
        if let Some(picker) = self.add_picker.as_mut() {
            picker.checked.clear();
            picker.anchor = None;
        }
    }

    pub fn picker_all_visible_selected(&self) -> bool {
        let visible = self.picker_visible_ids();
        self.add_picker.as_ref().is_some_and(|picker| {
            !visible.is_empty() && visible.iter().all(|id| picker.checked.contains(id))
        })
    }

    /// Checked picker ids across every search, in the order checked. Rows that
    /// became members or vanished from the library are excluded.
    pub fn picker_selected_ids(&self) -> Vec<String> {
        let Some(picker) = self.add_picker.as_ref() else {
            return Vec::new();
        };
        let members: BTreeSet<String> = self
            .working
            .as_ref()
            .map(|set| set.mods.iter().map(|item| key(&item.mod_id)).collect())
            .unwrap_or_default();
        picker
            .checked
            .order
            .iter()
            .filter(|id| {
                self.index.position(id).is_some() && !members.contains(&key(id))
            })
            .cloned()
            .collect()
    }

    pub fn picker_selected_count(&self) -> usize {
        self.picker_selected_ids().len()
    }

    /// Live dependency prompt for the chooser; selecting does not mutate.
    pub fn picker_dependency_hints(&self) -> Vec<DependencyIssue> {
        let ids = self.picker_selected_ids();
        self.dependency_hints_adding(&ids, &DropTarget::End)
    }

    fn selected_batch_ids(&self, source: BatchSource) -> Vec<String> {
        match source {
            BatchSource::Columns => self.selected_ids(Column::Candidates),
            BatchSource::AddPicker => self.picker_selected_ids(),
        }
    }

    /// Open the confirmation prompt. Draft, history and saved state are
    /// untouched until `confirm_batch`; dependencies are computed for the
    /// whole batch including checked rows hidden by the current search.
    pub fn request_batch_add(&mut self, source: BatchSource) -> InteractionResult<Option<&BatchPrompt>> {
        self.request_batch_add_at(source, DropTarget::End)
    }

    /// Close the chooser when no write is pending. The page calls this from
    /// its Back button; it is also the only correct exit after a prompt.
    pub fn can_leave_picker(&self) -> bool {
        self.pending.is_none()
    }

    pub fn request_batch_add_at(
        &mut self,
        source: BatchSource,
        placement: DropTarget,
    ) -> InteractionResult<Option<&BatchPrompt>> {
        self.ensure_idle()?;
        if self.working.is_none() {
            return Err(InteractionError::NoSet);
        }
        let mod_ids = self.selected_batch_ids(source);
        if mod_ids.is_empty() || self.target_index(&placement).is_none() {
            return Ok(None);
        }
        let dependency_issues = self.dependency_hints_adding(&mod_ids, &placement);
        self.pending_batch = Some(BatchPrompt {
            source,
            mod_ids,
            dependency_issues,
            placement,
        });
        Ok(self.pending_batch.as_ref())
    }

    pub fn batch_prompt(&self) -> Option<&BatchPrompt> {
        self.pending_batch.as_ref()
    }

    /// Re-open the confirmation prompt for the same staged ids after a failed
    /// write, without recomputing checks or search state.
    pub fn retry_pending_batch(&mut self) -> Option<&BatchPrompt> {
        if self.pending.is_some() {
            return self.pending_batch.as_ref();
        }
        let source = if self.add_picker.is_some() {
            BatchSource::AddPicker
        } else {
            BatchSource::Columns
        };
        let _ = self.request_batch_add(source).ok()?;
        self.pending_batch.as_ref()
    }

    /// Cancel the confirmation prompt. Nothing was modified; picker search,
    /// scroll and checks remain so the user can adjust and retry.
    pub fn cancel_batch_add(&mut self) {
        self.pending_batch = None;
    }

    /// Confirm the staged batch, insert in prompt order at the requested real
    /// position, and return the persisted-set change.
    pub fn confirm_batch_add(&mut self) -> InteractionResult<Option<PlaysetChange>> {
        self.ensure_idle()?;
        let Some(prompt) = self.pending_batch.clone() else {
            return Ok(None);
        };
        let Some(working) = self.working.clone() else {
            return Err(InteractionError::NoSet);
        };
        let Some(index) = self.target_index(&prompt.placement) else {
            return Err(InteractionError::InvalidTarget);
        };
        let (mods, added) =
            super::model::insert_many_at(working.mods.clone(), &prompt.mod_ids, index, true);
        if added.is_empty() {
            self.pending_batch = None;
            return Ok(None);
        }
        let mut after = working;
        after.mods = mods;
        let close_picker = prompt.source == BatchSource::AddPicker;
        self.record_change("add", after, false, close_picker).map(Some)
    }

    /// Close the single-column subpage. Any unconfirmed prompt is cancelled;
    /// main-column searches, scroll positions and selection are preserved.
    pub fn back_from_picker(&mut self) -> InteractionResult<()> {
        self.ensure_idle()?;
        if self
            .pending_batch
            .as_ref()
            .is_some_and(|prompt| prompt.source == BatchSource::AddPicker)
        {
            self.pending_batch = None;
        }
        self.add_picker = None;
        Ok(())
    }

    /// Compute (but do not apply) an automatic sort preview. The caller should
    /// run this away from rendering; it reuses `mods::compute_auto_sort_report`.
    pub fn request_sort_preview(
        &mut self,
        game: Option<&GameInstallation>,
        mode: AutoSortMode,
    ) -> InteractionResult<Option<&SortPreview>> {
        self.ensure_idle()?;
        let Some(set) = self.working.as_ref() else {
            return Err(InteractionError::NoSet);
        };
        let preview = compute_sort_preview(game, &self.library, &self.index, set, mode);
        self.sort_preview = Some(preview);
        Ok(self.sort_preview.as_ref())
    }

    pub fn sort_preview(&self) -> Option<&SortPreview> {
        self.sort_preview.as_ref()
    }

    pub fn cancel_sort_preview(&mut self) {
        self.sort_preview = None;
    }

    /// Apply the preview exactly as shown. Stale previews (draft changed) or
    /// id mismatches are refused without modifying anything.
    pub fn apply_sort_preview(&mut self) -> InteractionResult<Option<PlaysetChange>> {
        self.ensure_idle()?;
        let Some(working) = self.working.clone() else {
            return Err(InteractionError::NoSet);
        };
        let Some(preview) = self.sort_preview.clone() else {
            return Ok(None);
        };
        let Some(after) = apply_preview(&working, &preview) else {
            return Err(InteractionError::InvalidTarget);
        };
        if content_eq(&working, &after) {
            return Ok(None);
        }
        self.record_change("sort", after, true, false).map(Some)
    }

    pub fn can_undo(&self) -> bool {
        self.pending.is_none()
            && self
                .undo_stack
                .last()
                .zip(self.working.as_ref())
                .is_some_and(|(entry, working)| content_eq(&entry.after, working))
    }

    pub fn can_redo(&self) -> bool {
        self.pending.is_none()
            && self
                .redo_stack
                .last()
                .zip(self.working.as_ref())
                .is_some_and(|(entry, working)| content_eq(&entry.before, working))
    }

    pub fn undo_stack_labels(&self) -> Vec<&'static str> {
        self.undo_stack.iter().map(|entry| entry.label).collect()
    }

    pub fn redo_stack_labels(&self) -> Vec<&'static str> {
        self.redo_stack.iter().map(|entry| entry.label).collect()
    }

    /// Undo the most recent local operation and return its reverse change.
    pub fn undo(&mut self) -> InteractionResult<Option<PlaysetChange>> {
        self.ensure_idle()?;
        let Some(working) = self.working.clone() else {
            return Err(InteractionError::NoSet);
        };
        let Some(entry) = self.undo_stack.last().cloned() else {
            return Ok(None);
        };
        if !content_eq(&entry.after, &working) {
            self.undo_stack.clear();
            self.redo_stack.clear();
            return Ok(None);
        }
        let generation = self.generation.wrapping_add(1);
        self.generation = generation;
        let change = PlaysetChange {
            generation,
            label: "undo",
            before: entry.after.clone(),
            after: entry.before.clone(),
        };
        let pending = PendingWrite {
            generation,
            change: change.clone(),
            clear_preview_on_success: false,
            close_picker_on_success: false,
            undo_before: self.undo_stack.clone(),
            redo_before: self.redo_stack.clone(),
            sort_preview_before: self.sort_preview.clone(),
            batch_prompt_before: self.pending_batch.clone(),
        };
        self.undo_stack.pop();
        self.redo_stack.push(entry.clone());
        self.working = Some(entry.before.clone());
        self.revision = self.revision.wrapping_add(1);
        self.sort_preview = None;
        self.pending_batch = None;
        self.pending = Some(pending);
        Ok(Some(change))
    }

    pub fn redo(&mut self) -> InteractionResult<Option<PlaysetChange>> {
        self.ensure_idle()?;
        let Some(working) = self.working.clone() else {
            return Err(InteractionError::NoSet);
        };
        let Some(entry) = self.redo_stack.last().cloned() else {
            return Ok(None);
        };
        if !content_eq(&entry.before, &working) {
            self.undo_stack.clear();
            self.redo_stack.clear();
            return Ok(None);
        }
        let generation = self.generation.wrapping_add(1);
        self.generation = generation;
        let change = PlaysetChange {
            generation,
            label: "redo",
            before: entry.before.clone(),
            after: entry.after.clone(),
        };
        let pending = PendingWrite {
            generation,
            change: change.clone(),
            clear_preview_on_success: false,
            close_picker_on_success: false,
            undo_before: self.undo_stack.clone(),
            redo_before: self.redo_stack.clone(),
            sort_preview_before: self.sort_preview.clone(),
            batch_prompt_before: self.pending_batch.clone(),
        };
        self.redo_stack.pop();
        self.undo_stack.push(entry.clone());
        self.working = Some(entry.after.clone());
        self.revision = self.revision.wrapping_add(1);
        self.sort_preview = None;
        self.pending_batch = None;
        self.pending = Some(pending);
        Ok(Some(change))
    }

    /// Call after `adapter::persist_change` succeeds. Clears transient choices
    /// only now, so a failed write keeps the checked batch available to retry.
    pub fn mark_write_success(
        &mut self,
        generation: u64,
        persisted: Option<&PlaySet>,
    ) -> bool {
        let Some(pending) = self.pending.as_ref() else {
            return false;
        };
        if pending.generation != generation {
            return false;
        }
        let clear_preview = pending.clear_preview_on_success;
        let close_picker = pending.close_picker_on_success;
        let saved = persisted
            .cloned()
            .or_else(|| self.working.clone());
        let Some(saved) = saved else {
            return false;
        };
        if let Some(working) = self.working.as_mut() {
            working.updated_at = saved.updated_at.clone();
        }
        self.saved = Some(saved);
        self.pending = None;
        self.last_write_error = None;
        self.pending_batch = None;
        if clear_preview {
            self.sort_preview = None;
        }
        if close_picker {
            self.add_picker = None;
            self.pending_batch = None;
        }
        // The written draft is now authoritative for validation. Selections
        // survive changes that keep their rows addressable (toggle, undo add).
        self.retain_valid_selection();
        true
    }

    /// Call when persistence fails. Restores the last saved draft, returns
    /// history stacks to their state before the attempt, and keeps picker
    /// checks/prompt input so the user can retry.
    pub fn mark_write_failed(&mut self, generation: u64, message: impl Into<String>) -> bool {
        let Some(pending) = self.pending.as_ref() else {
            return false;
        };
        if pending.generation != generation {
            return false;
        }
        let pending = self.pending.take().expect("pending checked above");
        self.working = self.saved.clone();
        self.undo_stack = pending.undo_before;
        self.redo_stack = pending.redo_before;
        self.sort_preview = pending.sort_preview_before;
        self.pending_batch = pending.batch_prompt_before;
        self.revision = self.revision.wrapping_add(1);
        self.last_write_error = Some(message.into());
        true
    }
}

#[cfg(test)]
mod interaction_state_tests {
    use super::*;
    use crate::contracts::ModSource;

    fn library_entry(id: &str, name: &str, workshop: Option<&str>) -> ModEntry {
        ModEntry {
            id: id.to_string(),
            game_id: "ck3".to_string(),
            name: name.to_string(),
            version: "1.0".to_string(),
            supported_version: "1.15.*".to_string(),
            path: None,
            archive_path: None,
            thumbnail_path: None,
            size_bytes: 0,
            workshop_id: workshop.map(str::to_string),
            source: if workshop.is_some() {
                ModSource::Workshop
            } else {
                ModSource::Local
            },
            description: "sample".to_string(),
            tags: Vec::new(),
            enabled: false,
            in_playset: false,
            unregistered: false,
            warning: None,
        }
    }

    fn set(mods: &[(&str, bool)]) -> PlaySet {
        PlaySet {
            id: "set-1".to_string(),
            game_id: "ck3".to_string(),
            name: "Set".to_string(),
            active: false,
            mods: mods
                .iter()
                .enumerate()
                .map(|(position, (id, enabled))| PlaySetMod {
                    mod_id: (*id).to_string(),
                    enabled: *enabled,
                    position,
                })
                .collect(),
            disabled_dlcs: Vec::new(),
            updated_at: "t0".to_string(),
        }
    }

    fn state() -> PlaysetInteraction {
        let mut state = PlaysetInteraction::new();
        state.load_library(
            vec![
                library_entry("a", "Alpha", None),
                library_entry("b", "测试 Beta", Some("12345")),
                library_entry("c", "Gamma", None),
                library_entry("d", "Delta", None),
                library_entry("e", "Epsilon", None),
            ],
            |_| Vec::new(),
        );
        state.select_set(&set(&[("a", true), ("b", false), ("c", true)]));
        state
    }

    fn settle(state: &mut PlaysetInteraction) {
        let change = state.pending_change().expect("pending change");
        let saved = change.after.clone();
        assert!(state.mark_write_success(change.generation, Some(&saved)));
    }

    #[test]
    fn candidate_selection_survives_search_changes_and_only_confirmed_batch_mutates() {
        let mut state = state();
        state.set_left_query("delt");
        assert_eq!(state.candidate_rows().len(), 1);
        state.set_checked(Column::Candidates, "d", true).unwrap();
        state.set_left_query("eps");
        state.set_checked(Column::Candidates, "e", true).unwrap();
        state.set_left_query("");
        assert_eq!(state.selected_ids(Column::Candidates), vec!["d", "e"]);
        assert_eq!(state.selected_count(Column::Candidates), 2);
        let before: Vec<PlaySetMod> = state.working_set().unwrap().mods.clone();
        state.request_batch_add(BatchSource::Columns).unwrap();
        assert_eq!(state.batch_prompt().unwrap().mod_ids, vec!["d", "e"]);
        assert_eq!(state.working_set().unwrap().mods, before);
        state.cancel_batch_add();
        assert_eq!(state.working_set().unwrap().mods, before);
        assert_eq!(state.selected_ids(Column::Candidates), vec!["d", "e"]);
        state.request_batch_add_at(BatchSource::Columns, DropTarget::After("a".to_string())).unwrap();
        let change = state.confirm_batch_add().unwrap().unwrap();
        assert_eq!(
            change.after.mods.iter().map(|m| m.mod_id.as_str()).collect::<Vec<_>>(),
            vec!["a", "d", "e", "b", "c"]
        );
    }

    #[test]
    fn ctrl_click_toggles_and_shift_click_selects_visible_range_without_mutating() {
        let mut state = state();
        state.click_row(Column::Candidates, "d", ClickModifiers::default()).unwrap();
        state.click_row(Column::Candidates, "e", ClickModifiers { ctrl: true, shift: false }).unwrap();
        assert_eq!(state.selected_ids(Column::Candidates), vec!["d", "e"]);
        state.set_left_query("e");
        assert!(state.all_visible_selected(Column::Candidates));
        state.click_row(Column::Candidates, "e", ClickModifiers { ctrl: false, shift: true }).unwrap();
        state.set_left_query("");
        state.clear_selection(Column::Candidates);
        state.set_left_query("d");
        state.click_row(Column::Candidates, "d", ClickModifiers::default()).unwrap();
        state.set_left_query("delta");
        state.click_row(Column::Candidates, "d", ClickModifiers { ctrl: false, shift: true }).unwrap();
        state.set_left_query("");
        state.set_left_query("");
        state.select_all_visible(Column::Candidates);
        assert_eq!(
            state.selected_count(Column::Candidates),
            state.candidate_rows().len()
        );
        assert!(!state.is_dirty());
    }

    #[test]
    fn drop_from_candidates_inserts_at_real_position_and_right_to_left_removes_membership_only() {
        let mut state = state();
        state.set_checked(Column::Candidates, "d", true).unwrap();
        state.set_checked(Column::Candidates, "e", true).unwrap();
        let drag = state.begin_drag(Column::Candidates, "d").unwrap();
        let change = state.drop(&drag, DropTarget::Before("b".to_string())).unwrap().unwrap();
        assert_eq!(
            change.after.mods.iter().map(|m| m.mod_id.as_str()).collect::<Vec<_>>(),
            vec!["a", "d", "e", "b", "c"]
        );
        assert!(state.drop(&drag, DropTarget::End).unwrap_err() == InteractionError::WriteInProgress);
        state.mark_write_success(change.generation, Some(&change.after));
        let library_before: Vec<String> = state.library().iter().map(|m| m.id.clone()).collect();
        state.set_checked(Column::Members, "d", true).unwrap();
        state.set_checked(Column::Members, "e", true).unwrap();
        let drag = state.begin_drag(Column::Members, "d").unwrap();
        let change = state.drop(&drag, DropTarget::Remove).unwrap().unwrap();
        assert_eq!(
            change.after.mods.iter().map(|m| m.mod_id.as_str()).collect::<Vec<_>>(),
            vec!["a", "b", "c"]
        );
        assert_eq!(
            state.library().iter().map(|m| m.id.clone()).collect::<Vec<_>>(),
            library_before
        );
    }

    #[test]
    fn enabled_flag_is_separate_from_membership_and_checks() {
        let mut state = state();
        state.click_row(Column::Members, "a", ClickModifiers::default()).unwrap();
        let change = state.set_member_enabled("a", false).unwrap().unwrap();
        assert!(!change.after.mods[0].enabled);
        assert_eq!(change.after.mods.len(), 3);
        assert_eq!(state.selected_ids(Column::Members), vec!["a"]);
        state.mark_write_success(change.generation, Some(&change.after));
        let change = state.set_all_enabled(true).unwrap().unwrap();
        assert!(change.after.mods.iter().all(|m| m.enabled));
        assert!(state.working_set().unwrap().mods.iter().all(|m| m.enabled));
        assert!(state.set_member_enabled("missing", true).is_err());
    }

    #[test]
    fn member_multi_select_move_up_down_edges_keep_relative_order() {
        let mut state = state();
        state.select_all_visible(Column::Members);
        state.set_checked(Column::Members, "a", false).unwrap();
        state.set_checked(Column::Members, "c", false).unwrap();
        let change = state.move_selected_step(MoveDirection::Up).unwrap().unwrap();
        assert_eq!(
            change.after.mods.iter().map(|m| m.mod_id.as_str()).collect::<Vec<_>>(),
            vec!["b", "a", "c"]
        );
        state.mark_write_success(change.generation, Some(&change.after));
        let change = state.move_selected_step(MoveDirection::Down).unwrap().unwrap();
        assert_eq!(
            change.after.mods.iter().map(|m| m.mod_id.as_str()).collect::<Vec<_>>(),
            vec!["a", "b", "c"]
        );
        state.mark_write_success(change.generation, Some(&change.after));
        let change = state.move_selected_to_edge(true).unwrap().unwrap();
        assert_eq!(change.after.mods.last().unwrap().mod_id, "b");
    }

    #[test]
    fn single_column_picker_keeps_checks_across_search_and_restores_scroll_after_close() {
        let mut state = state();
        state.set_left_query("left");
        state.set_left_scroll_y(88.0);
        state.set_right_query("right");
        state.set_right_scroll_y(140.0);
        state.open_add_picker().unwrap();
        assert_eq!(
            state.picker_rows().iter().map(|r| r.mod_id.as_str()).collect::<Vec<_>>(),
            vec!["d", "e"]
        );
        state.set_picker_query("del");
        state.set_picker_checked("d", true).unwrap();
        state.set_picker_query("eps");
        state.click_picker_row("e", ClickModifiers { ctrl: true, shift: false }).unwrap();
        assert_eq!(state.picker_selected_ids(), vec!["d", "e"]);
        state.request_batch_add(BatchSource::AddPicker).unwrap();
        assert_eq!(state.batch_prompt().unwrap().mod_ids, vec!["d", "e"]);
        assert!(state.can_leave_picker());
        state.cancel_batch_add();
        state.set_picker_scroll_y(66.0);
        state.back_from_picker().unwrap();
        assert_eq!(state.left_query(), "left");
        assert_eq!(state.right_query(), "right");
        assert_eq!(state.left_scroll_y(), 88.0);
        assert_eq!(state.right_scroll_y(), 140.0);
        assert!(state.candidate_rows().iter().all(|r| r.mod_id != "left"));
        assert!(!state.is_dirty());
    }

    #[test]
    fn picker_shift_select_adds_visible_range_and_all_select_scopes_to_visible_only() {
        let mut state = state();
        state.open_add_picker().unwrap();
        state.click_picker_row("d", ClickModifiers::default()).unwrap();
        state.click_picker_row("e", ClickModifiers { ctrl: false, shift: true }).unwrap();
        assert_eq!(state.picker_selected_ids(), vec!["d", "e"]);
        state.clear_picker_selection();
        state.set_picker_query("eps");
        state.select_all_picker_visible();
        assert_eq!(state.picker_selected_ids(), vec!["e"]);
        state.clear_picker_selection();
        state.set_picker_query("");
        state.select_all_picker_visible();
        assert!(state.picker_all_visible_selected());
    }

    #[test]
    fn batch_confirm_closes_picker_only_on_success_and_failure_restores_draft_but_keeps_checks() {
        let mut state = state();
        state.open_add_picker().unwrap();
        state.click_picker_row("d", ClickModifiers::default()).unwrap();
        state.set_picker_scroll_y(44.0);
        state.request_batch_add(BatchSource::AddPicker).unwrap();
        let change = state.confirm_batch_add().unwrap().unwrap();
        assert_eq!(change.after.mods.len(), 4);
        assert_eq!(state.picker_selected_ids().len(), 0);
        assert!(state.mark_write_failed(change.generation, "disk full"));
        assert_eq!(
            state.working_set().unwrap().mods,
            state.saved_set().unwrap().mods
        );
        assert!(state.last_write_error().is_some());
        assert_eq!(state.picker_scroll_y(), 44.0);
    }

    #[test]
    fn undo_redo_writes_and_rolls_back_on_failed_write() {
        let mut state = state();
        state.add_candidate_at("d", DropTarget::End).unwrap().unwrap();
        settle(&mut state);
        assert!(state.can_undo() && !state.can_redo());
        let toggle = state.set_member_enabled("d", false).unwrap().unwrap();
        settle(&mut state);
        let undo = state.undo().unwrap().unwrap();
        assert_eq!(undo.label, "undo");
        assert!(state.working_set().unwrap().mods.iter().any(|m| m.mod_id == "d" && m.enabled));
        settle(&mut state);
        assert!(state.can_redo());
        let redo = state.redo().unwrap().unwrap();
        assert_eq!(redo.after, toggle.after);
        assert!(state.mark_write_failed(redo.generation, "denied"));
        assert!(state.can_redo());
        assert_eq!(state.saved_set().unwrap().mods, state.working_set().unwrap().mods);
        assert!(state.last_write_error().is_some());
        let _redo = state.redo().unwrap().unwrap();
        settle(&mut state);
        assert!(!state.can_redo());
    }

    #[test]
    fn sort_preview_is_not_applied_until_explicit_apply_and_stale_preview_is_refused() {
        let mut state = state();
        state.load_library(
            vec![
                library_entry("a", "Zulu", None),
                library_entry("b", "测试 Beta", None),
                library_entry("c", "Gamma", None),
                library_entry("d", "Delta", None),
                library_entry("e", "Epsilon", None),
            ],
            |_| Vec::new(),
        );
        let preview = state.request_sort_preview(None, AutoSortMode::Alphabetical).unwrap().unwrap().clone();
        assert_eq!(preview.after, vec!["c", "b", "a"]);
        assert!(!preview.moves.is_empty());
        assert!(preview.moves.iter().all(|movement| !movement.reason.is_empty()));
        assert!(preview.moves.iter().any(|movement| movement.reason.contains("按名称排序")));
        assert_eq!(state.working_set().unwrap().mods[0].mod_id, "a");
        let change = state.apply_sort_preview().unwrap().unwrap();
        assert_eq!(
            change.after.mods.iter().map(|m| m.mod_id.as_str()).collect::<Vec<_>>(),
            vec!["c", "b", "a"]
        );
        assert!(state.mark_write_failed(change.generation, "conflict"));
        assert!(state.sort_preview().is_some());
        assert_eq!(state.working_set().unwrap().mods[0].mod_id, "a");
        let preview = state.sort_preview().unwrap();
        assert!(!preview.is_stale(state.working_set().unwrap()));
        assert!(preview.dependency_issues.is_empty());
        let mut changed = state.working_set().unwrap().clone();
        changed.mods[0].mod_id = "stale".to_string();
        assert!(preview.is_stale(&changed));
        let change = state.apply_sort_preview().unwrap().unwrap();
        assert!(state.mark_write_success(change.generation, Some(&change.after)));
        assert!(state.sort_preview().is_none());
        let reason = state.sort_preview().map(|p| p.moves.len());
        assert!(reason.is_none());
    }

    #[test]
    fn hidden_member_is_kept_when_left_query_matches_nothing_and_right_search_is_independent() {
        let mut state = state();
        state.set_right_query("b");
        assert_eq!(state.member_rows().len(), 1);
        assert_eq!(state.member_rows()[0].mod_id, "b");
        state.set_right_query("nothing-matches");
        assert!(state.member_rows().is_empty());
        state.set_right_query("b");
        assert_eq!(state.member_rows().len(), 1);
        state.set_left_query("d");
        assert_eq!(state.candidate_rows().len(), 1);
        state.set_left_scroll_y(f32::NAN);
        assert_eq!(state.left_scroll_y(), 0.0);
        assert_eq!(state.right_query(), "b");
    }
}

fn finite_offset(offset: f32) -> f32 {
    if offset.is_finite() && offset > 0.0 {
        offset
    } else {
        0.0
    }
}

fn content_eq(left: &PlaySet, right: &PlaySet) -> bool {
    left.id.eq_ignore_ascii_case(&right.id)
        && left.game_id.eq_ignore_ascii_case(&right.game_id)
        && left.name == right.name
        && left.active == right.active
        && left.disabled_dlcs == right.disabled_dlcs
        && content_eq_set_mods(left, &right.mods)
}

impl PlaysetInteraction {
    /// The in-flight change, if any. Used by the background adapter.
    pub fn pending_change(&self) -> Option<PlaysetChange> {
        let pending = self.pending.as_ref()?;
        Some(pending.change.clone())
    }
}

fn content_eq_set_mods(set: &PlaySet, other: &[PlaySetMod]) -> bool {
    let left = ordered_mods(&set.mods);
    let right = ordered_mods(other);
    left.len() == right.len()
        && left
            .iter()
            .zip(right.iter())
            .all(|(a, b)| key(&a.mod_id) == key(&b.mod_id) && a.enabled == b.enabled)
}
