//! Home wordmark and ornament geometry helpers.

use super::prelude::*;
use super::model::*;

/// Size the wordmark frame to the visible pixels of the logo and work out
/// where the full image sits behind it.
pub(super) fn home_logo_geometry(
    game: &crate::contracts::GameInstallation,
    theme: &crate::ui::home::HomeTheme,
    viewport_width: f32,
    narrow: bool,
) -> HomeLogoGeometry {
    let width = crate::ui::home::home_logo_width(theme, viewport_width, narrow);
    let aspect = crate::ui::home::home_logo_aspect(game, theme, width);
    let mut frame_width = width;
    let mut frame_height = if aspect > 0.0 { width / aspect } else { width / 2.9 };
    // UI-SPEC 3.1 caps the wordmark height at 220 DIP. The width share
    // (23%, max 340) and the logo's own aspect ratio come first: a short
    // wordmark is not stretched up to the 72 DIP floor.
    let max_height = 220.0;
    if frame_height > max_height {
        let scale = max_height / frame_height;
        frame_width *= scale;
        frame_height = max_height;
    }
    let bounds = theme.logo_bounds;
    let visible_width = bounds.width.clamp(0.02, 1.0);
    let visible_height = bounds.height.clamp(0.02, 1.0);
    let image_width = frame_width / visible_width;
    let image_height = frame_height / visible_height;
    HomeLogoGeometry {
        width: frame_width,
        height: frame_height,
        image_width,
        image_height,
        image_left: -bounds.x * image_width,
        image_top: -bounds.y * image_height,
    }
}

pub(super) fn home_text_logo_size(logo_width: f32) -> f32 {
    (logo_width * 0.12).clamp(32.0, 40.0)
}

/// Nine-slice a themed button texture so its ornate corners and edges keep
/// their proportions while only the flat middle stretches.
pub(super) fn button_art_slices(
    path: &Path,
    image: (u32, u32),
    width: f32,
    height: f32,
) -> Vec<AnyElement> {
    let image_width = image.0 as f32;
    let image_height = image.1 as f32;
    crate::ui::home::button_slice_rects(image, width, height)
        .into_iter()
        .map(|slice| {
            let scale_x = slice.dst.2 / slice.src.2;
            let scale_y = slice.dst.3 / slice.src.3;
            div()
                .absolute()
                .left(px(slice.dst.0))
                .top(px(slice.dst.1))
                .w(px(slice.dst.2))
                .h(px(slice.dst.3))
                .overflow_hidden()
                .child(
                    img(path.to_path_buf())
                        .absolute()
                        .left(px(-slice.src.0 * scale_x))
                        .top(px(-slice.src.1 * scale_y))
                        .w(px(image_width * scale_x))
                        .h(px(image_height * scale_y))
                        .object_fit(ObjectFit::Fill),
                )
                .into_any_element()
        })
        .collect()
}
