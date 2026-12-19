//! Mod library helpers: source labels, thumbnails, metrics and bilingual text.

//! Mod library actions and helper functions.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::label::Label;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::contracts::*;

use crate::ui::shared::*;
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

/// Whether a Mod's declared target version is incompatible with the installed
/// game. Wildcards (`1.16.*`, `1.16.x`) and shorter prefixes (`1.16`) match;
/// an unknown version on either side is never reported as a mismatch.
pub(crate) fn mod_supported_mismatch(supported: &str, game_version: &str) -> bool {
    let supported = supported.trim().trim_start_matches('v');
    let game_version = game_version.trim().trim_start_matches('v');
    if supported.is_empty() || supported == "…" || game_version.is_empty() {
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

pub(crate) fn mod_thumbnail_source(
    entry: &ModEntry,
    game_id: &str,
    cached_workshop_thumbnails: &[(String, PathBuf)],
) -> Option<PathBuf> {
    mod_thumbnail_cache(entry, game_id, cached_workshop_thumbnails)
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
    pub(crate) workshop_by_app: HashMap<u32, Vec<(String, PathBuf)>>,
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

/// Cached `workshop-cache.json` contents for one Steam app id.
///
/// The JSON is only re-read when the file on disk changes; the thumbnail list
/// is memoised per app so switching games cannot mix entries.
pub(crate) fn load_cached_workshop_thumbnails(
    data_root: &std::path::Path,
    app_id: u32,
) -> Vec<(String, PathBuf)> {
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
        }
        if let Some(rows) = cache.workshop_by_app.get(&app_id) {
            return rows.clone();
        }
        let rows: Vec<(String, PathBuf)> =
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
                    Some((item.id, path))
                })
                .collect();
        cache.workshop_by_app.insert(app_id, rows.clone());
        rows
    })
}

pub(crate) fn mod_thumbnail_cache(
    entry: &ModEntry,
    game_id: &str,
    cached_workshop_thumbnails: &[(String, PathBuf)],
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
    cached_workshop_thumbnails: &[(String, PathBuf)],
) -> Option<PathBuf> {
    if let Some(path) = entry.thumbnail_path.clone().filter(|path| path.is_file()) {
        return Some(path);
    }
    if let Some(path) = mod_local_thumbnail(entry.path.as_deref()) {
        return Some(path);
    }
    let workshop_id = entry.workshop_id.as_deref()?.trim();
    if workshop_id.is_empty() {
        return None;
    }
    cached_workshop_thumbnails
        .iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(workshop_id))
        .map(|(_, path)| path.clone())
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
    let inner = match path.filter(|path| path.is_file()) {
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
    pub(crate) indicator: f32,
    pub(crate) check: f32,
    pub(crate) version: f32,
    pub(crate) supported: f32,
    pub(crate) action: f32,
    pub(crate) dense: bool,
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
        indicator: (row_height - 8.0).clamp(12.0, 34.0),
        check: (row_height - 10.0).clamp(14.0, 20.0),
        version: 54.0,
        supported: 82.0,
        action: 62.0,
        dense: row_height <= 32.0,
    }
}

/// A label that follows the shared typography instead of the rem presets.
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

/// Splits a long description into paragraphs on blank lines; single newlines
/// stay inside a paragraph.
pub(crate) fn description_paragraphs(text: &str) -> Vec<String> {
    let mut paragraphs = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                paragraphs.push(current.join("\n"));
                current.clear();
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        paragraphs.push(current.join("\n"));
    }
    paragraphs
}

/// Bilingual long text: the original paragraph above, its translation below,
/// paired by paragraph index. Without a translation the original renders once
/// at the readable body size instead of a dim duplicate.
pub(crate) fn bilingual_description(original: &str, translation: Option<&str>) -> AnyElement {
    let typography = theme::typography();
    let body_size = typography.body();
    let helper_size = typography.helper();
    let family = typography.font_family.clone();
    let translated = translation.map(description_paragraphs);
    let mut column = div().w_full().flex().flex_col().gap_2();
    for (index, paragraph) in description_paragraphs(original).into_iter().enumerate() {
        let translated_paragraph = translated
            .as_ref()
            .and_then(|paragraphs| paragraphs.get(index))
            .cloned();
        let has_translation = translated_paragraph.is_some();
        column = column.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    Label::new(paragraph)
                        .text_color(gpui::rgb(if has_translation {
                            theme::MUTED()
                        } else {
                            theme::TEXT()
                        }))
                        .text_size(px(if has_translation { helper_size } else { body_size }))
                        .font_family(family.clone()),
                )
                .when_some(translated_paragraph, |this, text| {
                    this.child(
                        Label::new(text)
                            .text_color(gpui::rgb(theme::TEXT()))
                            .text_size(px(body_size))
                            .font_family(family.clone()),
                    )
                }),
        );
    }
    column.into_any_element()
}

pub(crate) fn mod_list_header(lang: Lang, compact: bool, compact_lists: bool) -> Div {
    let metrics = mod_list_metrics(compact_lists);
    let typography = theme::typography();
    let size = typography.helper();
    let family = typography.font_family.clone();
    div()
        .w_full()
        .h(px(metrics.header_height))
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .px_2()
        .bg(gpui::rgb(theme::SURFACE()))
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(div().w(px(2.0)).flex_shrink_0())
        .child(div().w(px(metrics.check)).flex_shrink_0())
        .child(div().w(px(metrics.thumb)).flex_shrink_0())
        .child(
            div().flex_1().min_w_0().child(
                mod_typography_label(
                    pick(lang, "名称", "Name"),
                    size,
                    &family,
                    theme::MUTED(),
                    true,
                ),
            ),
        )
        .when(!compact, |this| {
            this.child(
                div().w(px(metrics.version)).flex_shrink_0().child(mod_typography_label(
                    pick(lang, "版本", "Version"),
                    size,
                    &family,
                    theme::MUTED(),
                    false,
                )),
            )
            .child(
                div().w(px(metrics.supported)).flex_shrink_0().when(!metrics.dense, |this| {
                    this.child(mod_typography_label(
                        pick(lang, "支持版本", "Supported"),
                        size,
                        &family,
                        theme::MUTED(),
                        false,
                    ))
                }),
            )
        })
        .child(
            div()
                .w(px(metrics.action))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .child(mod_typography_label(
                    pick(lang, "启用", "Enabled"),
                    size,
                    &family,
                    theme::MUTED(),
                    false,
                )),
        )
}



