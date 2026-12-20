//! Playset page interaction layer.
//!
//! One `PlaysetInteraction` owns the editable draft, per-column search,
//! scroll and selection, the single-column add chooser, batch confirmation,
//! sort preview, undo/redo and write lifecycle. Rendering reads derived rows;
//! persistence goes through [`adapter`] and `PlaySetService`, never through
//! this module directly.
//!
//! Wiring contract for the page:
//! - Keep one field `interaction: PlaysetInteraction` next to the page state.
//! - On game/library load: `load_library(mods, |entry| mods::dependencies_for(&game, entry))`,
//!   then `select_set(&set)` when the selected playset changes.
//! - Left pane: `candidate_rows()`; right pane: `member_rows()`.
//! - Row click: `click_row(column, id, ClickModifiers { ctrl, shift })`.
//! - Checkbox: `set_checked(column, id, checked)`; Select All:
//!   `select_all_visible(column)`.
//! - Drag: `begin_drag(column, pressed_id)` then `drop(&drag, DropTarget)`.
//! - Enable switch: `toggle_member_enabled(id)`; it never changes membership
//!   or check marks.
//! - Batch add: `request_batch_add(source)` shows [`state::BatchPrompt`],
//!   `cancel_batch_add()` changes nothing, `confirm_batch_add()` returns the
//!   write.
//! - Sort: `request_sort_preview(game, mode)` (run off the render path),
//!   `apply_sort_preview()`, `cancel_sort_preview()`.
//! - Every `Option<PlaysetChange>` write goes to
//!   `adapter::commit_interaction(&service, &mut interaction, &change)` on the
//!   background executor; the UI calls `cx.notify()` afterwards. On failure the
//!   draft/history roll back and picker input is kept for retry.
//!
//! The page line owns `playsets/mod.rs`; registering this module is one line:
//! `mod interaction;`.

pub(crate) mod adapter;
pub(crate) mod model;
pub(crate) mod sort_preview;
pub(crate) mod state;

pub(crate) use state::{
    BatchPrompt, BatchSource, ClickModifiers, Column, DropTarget, InteractionError,
    MoveDirection, PlaysetChange, PlaysetDrag, PlaysetInteraction,
};
