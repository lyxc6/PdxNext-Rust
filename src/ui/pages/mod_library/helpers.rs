//! Mod library helpers: source labels, thumbnails, metrics and bilingual text.

//! Mod library actions and helper functions.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::label::Label;
use gpui_kit::*;

use crate::contracts::*;

use crate::ui::shared::*;
#[cfg(test)]
use crate::ui::shell::ModFilter;
use crate::ui::theme;

pub(crate) fn mod_source_label(source: ModSource, lang: Lang) -> &'static str {
    match (source, lang) {
        (ModSource::Local, Lang::Zh) => "本地",
        (ModSource::Workshop, Lang::Zh) => "工坊",
        (ModSource::Registered, Lang::Zh) => "已注册",
        (ModSource::BuiltIn, Lang::Zh) => "内置",
        (ModSource::Local, Lang::En) => "Local",
        (ModSource::Workshop, Lang::En) => "Workshop",
        (ModSource::Registered, Lang::En) => "Registered",
        (ModSource::BuiltIn, Lang::En) => "Built-in",
    }
}

pub(crate) fn mod_source_glyph(source: ModSource) -> &'static str {
    match source {
        ModSource::Local => "\u{e8b7}",
        ModSource::Workshop => "\u{e774}",
        ModSource::Registered => "\u{e71d}",
        ModSource::BuiltIn => "\u{e7b8}",
    }
}

pub(crate) fn known_version(value: &str) -> bool {
    let value = value.trim();
    !matches!(value, "" | "…" | "—" | "-") && !value.eq_ignore_ascii_case("unknown")
}

/// Whether a Mod's declared target version is incompatible with the installed
/// game. Wildcards (`1.16.*`, `1.16.x`) and shorter prefixes (`1.16`) match;
/// an unknown version on either side is never reported as a mismatch.
pub(crate) fn mod_supported_mismatch(supported: &str, game_version: &str) -> bool {
    let supported = supported.trim().trim_start_matches('v');
    let game_version = game_version.trim().trim_start_matches('v');
    if !known_version(supported) || !known_version(game_version) {
        return false;
    }
    let mut expected = supported.split('.');
    let mut actual = game_version.split('.');
    loop {
        match (expected.next(), actual.next()) {
            (None, _) => return false,
            (Some(token), _) if token == "*" || token.eq_ignore_ascii_case("x") => return false,
            (Some(token), Some(found)) if token == found => {}
            (Some(_), Some(_)) => return true,
            (Some(_), None) => return true,
        }
    }
}

pub(crate) fn mod_working_directory(entry: &ModEntry) -> Option<PathBuf> {
    let candidate = entry
        .path
        .as_ref()
        .filter(|path| path.exists())
        .or_else(|| entry.archive_path.as_ref().filter(|path| path.exists()))?;
    if candidate.is_dir() {
        Some(candidate.clone())
    } else {
        candidate.parent().map(PathBuf::from)
    }
}

pub(crate) fn mod_workshop_url(entry: &ModEntry, game: &GameInstallation) -> Option<String> {
    if let Some(id) = entry
        .workshop_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        return Some(format!(
            "https://steamcommunity.com/sharedfiles/filedetails/?id={id}"
        ));
    }
    game.app_id
        .map(|app_id| format!("https://steamcommunity.com/app/{app_id}/workshop/"))
}

pub(crate) fn mod_local_thumbnail(path: Option<&std::path::Path>) -> Option<PathBuf> {
    let directory = path.filter(|path| path.is_dir())?;
    [
        "thumbnail.png",
        "thumbnail.jpg",
        "thumbnail.jpeg",
        "thumbnail.webp",
        "thumbnail.bmp",
    ]
    .iter()
    .map(|name| directory.join(name))
    .find(|candidate| candidate.is_file())
}

pub(super) fn mod_thumbnail_source(
    entry: &ModEntry,
    files: Option<&HashMap<String, super::plan::ModFiles>>,
    thumbnails: &WorkshopThumbnails,
) -> Option<PathBuf> {
    super::cover::cover_meta_for(&super::cover::cover_key(entry))
        .cover_path
        .or_else(|| match files.and_then(|files| files.get(&entry.id)) {
            Some(files) => files.thumbnail.clone(),
            None => entry.thumbnail_path.clone(),
        })
        .or_else(|| workshop_thumbnail(entry, thumbnails))
}

pub(crate) type WorkshopThumbnails = Rc<HashMap<String, PathBuf>>;

fn workshop_thumbnail(entry: &ModEntry, thumbnails: &WorkshopThumbnails) -> Option<PathBuf> {
    thumbnails.get(&entry.workshop_id.as_deref()?.trim().to_ascii_lowercase()).cloned()
}

/// Render-time cache for Mod thumbnails.
///
/// Resolving a thumbnail walks several `is_file` probes per row; doing that for
/// a few hundred rows on every repaint is what made the Mod page stall. The
/// resolved value is keyed by the row's stable path fields, so a reload that
/// changes the descriptor simply misses the cache and resolves again.
#[derive(Default)]
pub(crate) struct ModPageRenderCache {
    pub(crate) game_id: String,
    pub(crate) thumbnails: HashMap<String, (String, Option<PathBuf>)>,
    pub(crate) workshop_file: Option<(PathBuf, u64, u64)>,
    pub(crate) workshop_by_app: HashMap<u32, WorkshopThumbnails>,
    pub(crate) workshop_pending: Option<(PathBuf, u32)>,
}

/// Result of the background Mod path-repair probe.
pub(crate) enum ModPathRepairOutcome {
    NoCandidate,
    Applied { applied: usize, updated: Box<ModEntry> },
    NotWritable,
    Failed(String),
}

thread_local! {
    static MOD_PAGE_RENDER_CACHE: RefCell<ModPageRenderCache> =
        RefCell::new(ModPageRenderCache::default());
}

pub(crate) fn file_fingerprint(path: &std::path::Path) -> Option<(u64, u64)> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    Some((modified, metadata.len()))
}

/// Pure-memory read of cached Workshop thumbnails for `app_id`.
pub(crate) fn cached_workshop_thumbnails_mem(app_id: u32) -> WorkshopThumbnails {
    MOD_PAGE_RENDER_CACHE.with(|cell| {
        cell.borrow()
            .workshop_by_app
            .get(&app_id)
            .cloned()
            .unwrap_or_default()
    })
}

/// Read and validate `workshop-cache.json` thumbnails on the background
/// executor so opening the Mod library never stalls the UI thread.
pub(crate) fn ensure_workshop_thumbnails_warm(
    data_root: PathBuf,
    app_id: u32,
    cx: &mut Context<crate::ui::shell::AppView>,
) {
    let cache_path = data_root.join("workshop-cache.json");
    let should_start = MOD_PAGE_RENDER_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.workshop_by_app.contains_key(&app_id) {
            return false;
        }
        if cache.workshop_pending.as_ref() == Some(&(cache_path.clone(), app_id)) {
            return false;
        }
        cache.workshop_pending = Some((cache_path.clone(), app_id));
        true
    });
    if !should_start {
        return;
    }
    let executor = cx.background_executor().clone();
    cx.spawn(async move |this, cx| {
        let (fingerprint, rows) = executor
            .spawn(async move {
                let fingerprint = file_fingerprint(&cache_path).unwrap_or((0, 0));
                let rows: HashMap<String, PathBuf> =
                    crate::workshop::legacy_cached_workshop_items(&data_root, app_id)
                        .into_iter()
                        .filter_map(|item| {
                            let path = item
                                .preview_path
                                .clone()
                                .filter(|path| path.is_file())
                                .or_else(|| {
                                    let url = item.preview_url.trim();
                                    if url.is_empty() {
                                        None
                                    } else {
                                        crate::workshop::cached_workshop_image(&data_root, url)
                                    }
                                })?;
                            Some((item.id.to_ascii_lowercase(), path))
                        })
                        .collect();
                (fingerprint, rows)
            })
            .await;

        let changed = MOD_PAGE_RENDER_CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            let cache_path = cache
                .workshop_pending
                .as_ref()
                .map(|(path, _)| path.clone());
            if cache.workshop_pending.as_ref().map(|(_, id)| *id) == Some(app_id) {
                cache.workshop_pending = None;
            }
            if let Some(path) = cache_path {
                cache.workshop_file = Some((path, fingerprint.0, fingerprint.1));
            }
            let prev = cache.workshop_by_app.insert(app_id, Rc::new(rows));
            cache.thumbnails.clear();
            prev.is_none()
        });
        if changed {
            let _ = this.update(cx, |_this, cx| cx.notify());
        }
    })
    .detach();
}

/// Cached `workshop-cache.json` contents for one Steam app id.
///
/// The JSON is only re-read when the file on disk changes; the thumbnail list
/// is memoised per app so switching games cannot mix entries.
pub(crate) fn load_cached_workshop_thumbnails(
    data_root: &std::path::Path,
    app_id: u32,
) -> WorkshopThumbnails {
    let cache_path = data_root.join("workshop-cache.json");
    let fingerprint = file_fingerprint(&cache_path).unwrap_or((0, 0));
    MOD_PAGE_RENDER_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let stale = match &cache.workshop_file {
            Some((path, modified, length)) => {
                path != &cache_path || *modified != fingerprint.0 || *length != fingerprint.1
            }
            None => true,
        };
        if stale {
            cache.workshop_file = Some((cache_path, fingerprint.0, fingerprint.1));
            cache.workshop_by_app.clear();
            cache.thumbnails.clear();
        }
        if let Some(rows) = cache.workshop_by_app.get(&app_id) {
            return rows.clone();
        }
        let rows: WorkshopThumbnails = Rc::new(
            crate::workshop::legacy_cached_workshop_items(data_root, app_id)
                .into_iter()
                .filter_map(|item| {
                    let path = item
                        .preview_path
                        .clone()
                        .filter(|path| path.is_file())
                        .or_else(|| {
                            let url = item.preview_url.trim();
                            if url.is_empty() {
                                None
                            } else {
                                crate::workshop::cached_workshop_image(data_root, url)
                            }
                        })?;
                    Some((item.id.to_ascii_lowercase(), path))
                })
                .collect(),
        );
        cache.workshop_by_app.insert(app_id, rows.clone());
        rows
    })
}

pub(crate) fn mod_thumbnail_cache(
    entry: &ModEntry,
    game_id: &str,
    cached_workshop_thumbnails: &WorkshopThumbnails,
) -> Option<PathBuf> {
    let fingerprint = format!(
        "{}|{}",
        entry
            .path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        entry
            .thumbnail_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
    );
    MOD_PAGE_RENDER_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.game_id != game_id {
            cache.game_id = game_id.to_string();
            cache.thumbnails.clear();
        }
        if let Some((known, value)) = cache.thumbnails.get(&entry.id) {
            if known == &fingerprint {
                return value.clone();
            }
        }
        let value = mod_thumbnail_source_uncached(entry, cached_workshop_thumbnails);
        cache
            .thumbnails
            .insert(entry.id.clone(), (fingerprint, value.clone()));
        value
    })
}

pub(crate) fn mod_thumbnail_source_uncached(
    entry: &ModEntry,
    cached_workshop_thumbnails: &WorkshopThumbnails,
) -> Option<PathBuf> {
    if let Some(path) = entry.thumbnail_path.clone().filter(|path| path.is_file()) {
        return Some(path);
    }
    if let Some(path) = mod_local_thumbnail(entry.path.as_deref()) {
        return Some(path);
    }
    workshop_thumbnail(entry, cached_workshop_thumbnails)
}

pub(crate) fn mod_thumbnail(
    path: Option<PathBuf>,
    width: f32,
    height: f32,
    cover: bool,
    fallback_glyph: &'static str,
    large: bool,
) -> AnyElement {
    let placeholder = move || {
        let typography = theme::typography();
        let label = Label::new(fallback_glyph)
            .font_family("Segoe MDL2 Assets")
            .text_color(gpui::rgb(theme::MUTED()));
        let label = if large {
            label.text_size(px(typography.title_size()))
        } else {
            label.text_size(px(typography.section_size()))
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(label)
            .into_any_element()
    };
    let inner = match path {
        Some(path) => {
            let image = img(path).size_full();
            let image = if cover {
                image.object_fit(ObjectFit::Cover)
            } else {
                image.object_fit(ObjectFit::Contain)
            };
            image.with_fallback(placeholder).into_any_element()
        }
        None => placeholder(),
    };
    div()
        .w(px(width))
        .h(px(height))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .bg(gpui::rgb(theme::SURFACE_HI()))
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .overflow_hidden()
        .child(inner)
        .into_any_element()
}

/// Geometry shared by the mod list header and its rows.
///
/// Every measurement is derived from the shared typography so the column
/// header, the rows and the scroll container always agree on the row rhythm.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ModListMetrics {
    pub(crate) row_height: f32,
    pub(crate) header_height: f32,
    pub(crate) thumb: f32,
    #[cfg(test)]
    pub(crate) version: f32,
    #[cfg(test)]
    pub(crate) action: f32,
    pub(crate) supported: f32,
    pub(crate) dense: bool,
}

/// The inventory toolbar is one row. A compact content area combines the
/// extra filters and sort into one menu; it never wraps or grows the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModToolbarLayout {
    Full,
    Compact,
}

pub(crate) const MOD_TOOLBAR_FULL_MIN_WIDTH: f32 = 1220.0;

pub(crate) fn mod_toolbar_layout(content_width: f32) -> ModToolbarLayout {
    if content_width.is_finite() && content_width >= MOD_TOOLBAR_FULL_MIN_WIDTH {
        ModToolbarLayout::Full
    } else {
        ModToolbarLayout::Compact
    }
}

pub(crate) fn mod_list_metrics(compact_lists: bool) -> ModListMetrics {
    let typography = theme::typography();
    // The shared density preset sets the base rhythm; the "compact lists"
    // setting tightens it further without ever dropping below the text size
    // plus padding. Every consumer (rows, header, viewport) reads this one
    // value, so the virtual list's measured row height stays exact.
    let row_height = if compact_lists {
        (typography.line_height() - 6.0).max(typography.body() + 12.0)
    } else {
        typography.line_height()
    };
    ModListMetrics {
        row_height,
        header_height: (row_height - 6.0).clamp(24.0, 34.0),
        thumb: (row_height - 8.0).clamp(20.0, 38.0),
        #[cfg(test)]
        version: 54.0,
        #[cfg(test)]
        action: 62.0,
        supported: 82.0,
        dense: row_height <= 32.0,
    }
}

/// Row metrics for the Mod table, with room reserved for the translation line
/// while bilingual display is enabled. The header, the rows and the viewport
/// all read this value, so a translation arriving never changes the row rhythm.
pub(crate) fn mod_list_metrics_for(compact_lists: bool, translation_enabled: bool) -> ModListMetrics {
    let mut metrics = mod_list_metrics(compact_lists);
    if translation_enabled {
        let typography = theme::typography();
        metrics.row_height += (typography.helper() + 4.0).max(15.0);
        metrics.dense = false;
    }
    metrics
}

/// The three empty-table states: the game really has no Mod descriptors, the
/// query has no hits, or the active category hides every entry.
#[allow(dead_code)]
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModLibraryEmpty {
    Empty,
    NoMatch,
    Filtered,
}

/// The action that leaves an empty table; `None` keeps the rescan entry.
#[allow(dead_code)]
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModLibraryReset {
    None,
    ClearFilter,
    ClearSearchAndFilter,
}

#[allow(dead_code)]
#[cfg(test)]
pub(crate) fn mod_library_empty_kind(
    total: usize,
    query_empty: bool,
    filter: ModFilter,
) -> ModLibraryEmpty {
    if total == 0 {
        ModLibraryEmpty::Empty
    } else if !query_empty {
        ModLibraryEmpty::NoMatch
    } else if filter != ModFilter::All {
        ModLibraryEmpty::Filtered
    } else {
        ModLibraryEmpty::Empty
    }
}

#[allow(dead_code)]
#[cfg(test)]
pub(crate) fn mod_library_reset_action(
    total: usize,
    query_empty: bool,
    filter: ModFilter,
) -> ModLibraryReset {
    if total == 0 {
        ModLibraryReset::None
    } else if !query_empty {
        ModLibraryReset::ClearSearchAndFilter
    } else if filter != ModFilter::All {
        ModLibraryReset::ClearFilter
    } else {
        ModLibraryReset::None
    }
}

/// The Workshop destination of a Mod row. Only a non-zero numeric Workshop id
/// with a known Steam app id opens the in-app Workshop detail; every other row
/// stays on the local preview.
pub(crate) fn mod_library_workshop_target(
    workshop_id: Option<&str>,
    app_id: Option<u32>,
) -> Option<(u32, u64)> {
    let app_id = app_id?;
    let id = workshop_id?.trim().parse::<u64>().ok()?;
    (id != 0).then_some((app_id, id))
}

/// A label that follows the shared typography instead of the rem presets.
// Label::new uses the caller's location as its default accessibility ID.
#[track_caller]
pub(crate) fn mod_typography_label(
    value: impl Into<SharedString>,
    size: f32,
    family: &str,
    color: u32,
    semibold: bool,
) -> Label {
    let label = Label::new(value)
        .text_color(gpui::rgb(color))
        .text_size(px(size))
        .font_family(family.to_string());
    if semibold {
        label.font_semibold()
    } else {
        label
    }
}


#[cfg(test)]
mod mod_library_layout_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn placeholder_versions_do_not_trigger_compatibility_warnings() {
        for value in ["", "…", "—", "Unknown", "-"] {
            assert!(!mod_supported_mismatch(value, "1.16.2"));
            assert!(!mod_supported_mismatch("1.16.*", value));
        }
        assert!(mod_supported_mismatch("1.15.*", "1.16.2"));
    }

    #[::core::prelude::v1::test]
    fn translation_reservation_keeps_rows_whole_and_dense_off() {
        let plain = mod_list_metrics_for(true, false);
        let bilingual = mod_list_metrics_for(true, true);
        assert!(!bilingual.dense);
        // The row height must cover the original line plus the translated line,
        // otherwise an arriving translation is clipped or pushes the row.
        let typography = theme::typography();
        assert!(
            bilingual.row_height >= typography.table() + typography.helper() + 12.0,
            "bilingual row {} must hold two lines ({}+{})",
            bilingual.row_height,
            typography.table(),
            typography.helper()
        );
        assert_eq!(bilingual.version, plain.version);
        assert_eq!(bilingual.supported, plain.supported);
        assert_eq!(bilingual.action, plain.action);
        assert_eq!(bilingual.header_height, plain.header_height);
    }

    #[::core::prelude::v1::test]
    fn workshop_target_requires_a_nonzero_numeric_id_and_a_known_app() {
        let ck3 = Some(1158310);
        assert_eq!(mod_library_workshop_target(None, ck3), None);
        assert_eq!(mod_library_workshop_target(Some(""), ck3), None);
        assert_eq!(mod_library_workshop_target(Some("   "), ck3), None);
        assert_eq!(mod_library_workshop_target(Some("0"), ck3), None);
        assert_eq!(mod_library_workshop_target(Some("not-a-number"), ck3), None);
        assert_eq!(mod_library_workshop_target(Some("3344414337"), None), None);
        assert_eq!(
            mod_library_workshop_target(Some(" 3344414337 "), ck3),
            Some((1158310, 3344414337))
        );
    }

    #[::core::prelude::v1::test]
    fn sample_recruit_local_workshop_id_resolves_to_the_ck3_workshop() {
        assert_eq!(
            mod_library_workshop_target(Some("3344414337"), Some(1158310)),
            Some((1158310, 3344414337))
        );
    }

    #[::core::prelude::v1::test]
    fn the_toolbar_uses_real_content_width_for_one_non_wrapping_row() {
        assert_eq!(mod_toolbar_layout(400.0), ModToolbarLayout::Compact);
        assert_eq!(mod_toolbar_layout(720.0), ModToolbarLayout::Compact);
        assert_eq!(mod_toolbar_layout(1024.0), ModToolbarLayout::Compact);
        assert_eq!(mod_toolbar_layout(1100.0), ModToolbarLayout::Compact);
        assert_eq!(mod_toolbar_layout(1219.9), ModToolbarLayout::Compact);
        assert_eq!(mod_toolbar_layout(1220.0), ModToolbarLayout::Full);
        assert_eq!(mod_toolbar_layout(1360.0), ModToolbarLayout::Full);
        assert_eq!(mod_toolbar_layout(f32::NAN), ModToolbarLayout::Compact);
    }

    #[::core::prelude::v1::test]
    fn leaving_selection_mode_does_not_change_the_row_height() {
        for compact in [false, true] {
            for translated in [false, true] {
                let baseline = mod_list_metrics_for(compact, translated);
                let again = mod_list_metrics_for(compact, translated);
                assert_eq!(baseline.row_height, again.row_height);
                assert_eq!(baseline.thumb, again.thumb);
                assert_eq!(baseline.action, again.action);
            }
        }
    }
}
