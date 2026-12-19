use super::*;


/// One achievement icon with the neutral placeholder fallback.
pub(super) fn achievement_icon(
    entry: &AchievementEntry,
    masked: bool,
    icons: &HashMap<String, PathBuf>,
    size: f32,
) -> AnyElement {
    if masked {
        return placeholder_icon(size, "?", theme::DIM());
    }
    // The data layer resolves and validates local icon paths on the
    // background executor, and the icon map only holds finished downloads.
    // Render must not touch the filesystem.
    // `.dds` artwork is not decodable by the image element, so it would leave
    // an empty slot; the neutral placeholder is better.
    let icon_path = entry
        .icon_path
        .clone()
        .filter(|path| renderable_icon(path));
    let cached = entry
        .icon_url
        .as_ref()
        .filter(|url| !url.trim().is_empty())
        .and_then(|url| icons.get(url))
        .cloned();
    match icon_path.or(cached) {
        Some(path) => img(path)
            .w(px(size))
            .h(px(size))
            .rounded_md()
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        None => placeholder_icon(
            size,
            if entry.unlocked { "★" } else { "☆" },
            if entry.unlocked {
                theme::ACCENT()
            } else {
                theme::MUTED()
            },
        ),
    }
}

pub(super) fn renderable_icon(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"
            )
        })
        .unwrap_or(false)
}

/// A neutral unlit tile. It keeps the icon slot's exact size so rows never
/// jump when an image is missing.
fn placeholder_icon(size: f32, glyph: &'static str, color: u32) -> AnyElement {
    div()
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .rounded_md()
        .bg(gpui::rgb(theme::SURFACE_HI()))
        .flex()
        .items_center()
        .justify_center()
        .child(styled_text(glyph, TextKind::H3, color, false))
        .into_any_element()
}
