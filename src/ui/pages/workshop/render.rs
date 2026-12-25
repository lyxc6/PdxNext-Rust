mod browse;
mod collection;
mod comments;
mod detail;
mod media;
mod shared;
pub(super) use browse::{
    compact_page_numbers, gallery_text_height, gallery_translation_line_height, paging_state,
    GALLERY_GAP, workshop_control_height,
};
pub(super) use shared::{compact_count, cover_frame_with_backdrop};
#[cfg(test)]
mod tests;
