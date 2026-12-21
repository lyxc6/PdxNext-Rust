//! Interaction state, derived rows and actions for the playset page.
//!
//! The GPUI page keeps one `PlaysetInteraction` next to its existing
//! `PlaySetService`. Rendering reads `candidate_rows`, `member_rows`, the
//! preview and prompt; every user intent goes through a method here. Methods
//! that change membership or enabled flags return a `PlaysetChange` snapshot;
//! the page hands it to `adapter::persist_change` off the render path and then
//! calls `mark_write_success` or `mark_write_failed` with its generation.


use std::collections::{BTreeSet, HashMap};

use crate::contracts::{ModEntry, PlaySet, PlaySetMod};

use super::model::{
    candidate_rows, key, ordered_mods, DependencyIssue,
    LibraryIndex,
};
use super::sort_preview::SortPreview;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropTarget {
    End,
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
}

#[derive(Clone, Debug)]
struct PendingWrite {
    generation: u64,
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

    #[cfg(test)]
    pub fn working_set(&self) -> Option<&PlaySet> {
        self.working.as_ref()
    }

    pub fn saved_set(&self) -> Option<&PlaySet> {
        self.saved.as_ref()
    }

    #[cfg(test)]
    pub fn last_write_error(&self) -> Option<&str> {
        self.last_write_error.as_deref()
    }

    pub fn set_left_query(&mut self, query: impl Into<String>) {
        self.left_query = query.into();
        self.candidate_anchor = None;
    }

    pub fn set_right_query(&mut self, query: impl Into<String>) {
        self.right_query = query.into();
        self.member_anchor = None;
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

    fn ensure_idle(&self) -> InteractionResult<()> {
        if self.pending.is_some() {
            Err(InteractionError::WriteInProgress)
        } else {
            Ok(())
        }
    }

    fn target_index(&self, target: &DropTarget) -> Option<usize> {
        let working = self.working.as_ref()?;
        let ordered = ordered_mods(&working.mods);
        match target {
            DropTarget::End => Some(ordered.len()),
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
            clear_preview_on_success,
            close_picker_on_success,
            undo_before: self.undo_stack.clone(),
            redo_before: self.redo_stack.clone(),
            sort_preview_before: self.sort_preview.clone(),
            batch_prompt_before: self.pending_batch.clone(),
        };
        self.undo_stack.push(HistoryEntry {});
        self.redo_stack.clear();
        self.working = Some(after.clone());
        self.revision = self.revision.wrapping_add(1);
        self.sort_preview = None;
        self.pending_batch = None;
        self.pending = Some(pending);
        Ok(change)
    }

    /// Change only the enabled flag of an existing member. Membership and
    /// checked state are untouched; a missing member is an error, not an add.
    #[cfg(test)]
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
            BatchSource::AddPicker => self.picker_selected_ids(),
        }
    }

    /// Open the confirmation prompt. Draft, history and saved state are
    /// untouched until `confirm_batch`; dependencies are computed for the
    /// whole batch including checked rows hidden by the current search.
    pub fn request_batch_add(&mut self, source: BatchSource) -> InteractionResult<Option<&BatchPrompt>> {
        self.request_batch_add_at(source, DropTarget::End)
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



fn content_eq(left: &PlaySet, right: &PlaySet) -> bool {
    left.id.eq_ignore_ascii_case(&right.id)
        && left.game_id.eq_ignore_ascii_case(&right.game_id)
        && left.name == right.name
        && left.active == right.active
        && left.disabled_dlcs == right.disabled_dlcs
        && content_eq_set_mods(left, &right.mods)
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
