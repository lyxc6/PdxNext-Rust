//! Updates page: discovery, download, verification and installation controls.

mod download;
mod entry;
mod lifecycle;
mod prelude;
mod sections;
mod state;
mod status;
mod widgets;

pub(super) use entry::render;
pub(crate) use entry::shell_check_finished;
