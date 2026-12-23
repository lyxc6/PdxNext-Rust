//! Pure playset page layout, partition and presentation helpers.

use std::collections::{HashMap, HashSet};

use crate::contracts::{ModEntry, ModSource, PlaySet, PlaySetMod};
use gpui_kit::*;
use crate::ui::shared::{Lang, pick};

pub(crate) const SPLIT_MIN_RATIO: f32 = 0.32;
pub(crate) const SPLIT_MAX_RATIO: f32 = 0.68;
pub(crate) const SPLIT_DEFAULT_RATIO: f32 = 0.5;
pub(crate) const SINGLE_COLUMN_MAX_CONTENT: f32 = 900.0;
pub(crate) const SPLIT_MIN_PANE: f32 = 280.0;
pub(crate) const PLAYSET_ROW_HEIGHT: f32 = 64.0;
pub(crate) const PLAYSET_CANDIDATE_ROW_HEIGHT: f32 = 56.0;

/// Budget for the fixed-height detail / sort-preview cards above the load-order
/// list. The list always keeps at least `PLAYSET_LIST_MIN_HEIGHT`; anything
/// above that budget scrolls inside the card instead of squeezing the list to
/// zero height on short windows.
pub(crate) const PLAYSET_LIST_MIN_HEIGHT: f32 = 120.0;
pub(crate) const PLAYSET_DETAIL_MAX_HEIGHT: f32 = 168.0;
pub(crate) const PLAYSET_PREVIEW_MAX_HEIGHT: f32 = 236.0;
/// Fixed chrome above the page body: single toolbar row, page gap, card
/// padding, detail strip and their inter-row gaps (measured in DIP at default
/// typography; generous by a few DIP on purpose).
pub(crate) const PLAYSET_PAGE_CHROME_HEIGHT: f32 = 168.0;

/// Height cap for a non-list section above the load-order list.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaysetSectionKind {
    Preview,
    Detail,
}

/// Remaining height for an inline section, given the height available to the
/// page body (`body_height`) and the number of sections still competing for it.
/// Returns a positive cap whenever there is room for the minimum list; on very
/// short windows the cap keeps shrinking (never zero) so the list stays
/// reachable instead of collapsing.
pub(crate) fn section_cap_for(
    body_height: f32,
    reserved_chrome: f32,
    kind: PlaysetSectionKind,
    competing_sections: f32,
) -> f32 {
    let full = match kind {
        PlaysetSectionKind::Preview => PLAYSET_PREVIEW_MAX_HEIGHT,
        PlaysetSectionKind::Detail => PLAYSET_DETAIL_MAX_HEIGHT,
    };
    if !body_height.is_finite() || !reserved_chrome.is_finite() {
        return full;
    }
    let remaining = body_height - reserved_chrome.max(0.0) - PLAYSET_LIST_MIN_HEIGHT;
    let share = (remaining / competing_sections.max(1.0)).max(0.0);
    share.min(full).max(0.0)
}

/// Payload of the split-divider drag. Carries the measured split width so the
/// move listener does not need to re-measure during the gesture.
#[derive(Clone, Debug)]
pub(crate) struct PlaysetSplitDrag {
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PlaysetView {
    #[default]
    LoadOrder,
    AddMods,
    History,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PlaysetLayoutMode {
    #[default]
    Single,
    TwoColumn,
}

impl PlaysetLayoutMode {
    pub(crate) fn from_setting(value: &str) -> Self {
        if value == "two_column" {
            Self::TwoColumn
        } else {
            Self::Single
        }
    }

    pub(crate) fn setting_value(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::TwoColumn => "two_column",
        }
    }

    #[cfg(test)]
    pub(crate) fn toggle(self) -> Self {
        match self {
            Self::Single => Self::TwoColumn,
            Self::TwoColumn => Self::Single,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaysetEffectiveLayout {
    Single,
    TwoColumn,
}

impl PlaysetEffectiveLayout {
    pub(crate) fn is_two_column(self) -> bool {
        matches!(self, Self::TwoColumn)
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PlaysetPageState {
    pub(crate) paradox_names: HashMap<String, String>,
    pub(crate) view: PlaysetView,
    pub(crate) layout_pref: PlaysetLayoutMode,
    pub(crate) split_ratio: f32,
    pub(crate) split_dragging: bool,
    pub(crate) split_drag_origin_x: f32,
    pub(crate) split_drag_start_ratio: f32,
    pub(crate) split_drag_total_width: f32,
    pub(crate) pending_add: HashSet<String>,
    pub(crate) action_open: bool,
    pub(crate) row_detail: Option<String>,
    pub(crate) history: Vec<crate::store::PlaySetHistoryEntry>,
    pub(crate) history_error: Option<String>,
    pub(crate) history_loading: bool,
    pub(crate) list_scroll: UniformListScrollHandle,
    pub(crate) left_scroll: UniformListScrollHandle,
    pub(crate) right_scroll: UniformListScrollHandle,
    pub(crate) add_scroll: UniformListScrollHandle,
    /// Narrow windows hide the toolbar search behind an icon; this remembers
    /// whether the user unfolded it. Reset when leaving the page.
    pub(crate) search_open: bool,
    /// Active drag-reorder drop indicator: `(target_position, insert_after)`.
    pub(crate) drag_hover_target: Option<(usize, bool)>,
    /// Monotonic counter used to debounce game-config sync after rapid reorders.
    pub(crate) sync_generation: u64,
    /// Inline row-order editor target mod id (1-based position input).
    pub(crate) order_edit_mod_id: Option<String>,
    /// Lazy-initialized input state shared by inline row-order editing.
    pub(crate) order_edit_input: Option<Entity<gpui_kit::component::input::InputState>>,
    /// Filter applied to candidate mods in both the Add Mods subpage and the
    /// left pane of two-column mode.
    pub(crate) candidate_filter: CandidateFilter,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CandidateFilter {
    #[default]
    All,
    Local,
    Workshop,
    Compatible,
    Selected,
}

impl CandidateFilter {
    pub(crate) fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::All, Lang::Zh) => "全部",
            (Self::All, Lang::En) => "All",
            (Self::Local, Lang::Zh) => "本地",
            (Self::Local, Lang::En) => "Local",
            (Self::Workshop, Lang::Zh) => "工坊",
            (Self::Workshop, Lang::En) => "Workshop",
            (Self::Compatible, Lang::Zh) => "兼容",
            (Self::Compatible, Lang::En) => "Compatible",
            (Self::Selected, Lang::Zh) => "已选",
            (Self::Selected, Lang::En) => "Selected",
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Local => "local",
            Self::Workshop => "workshop",
            Self::Compatible => "compatible",
            Self::Selected => "selected",
        }
    }

    pub(crate) fn matches_entry(
        self,
        entry: &ModEntry,
        game_version: &str,
        checked: bool,
    ) -> bool {
        match self {
            Self::All => true,
            Self::Local => entry.source == ModSource::Local,
            Self::Workshop => {
                entry.source == ModSource::Workshop && pdx_source_id(&entry.id).is_none()
            }
            Self::Compatible => {
                !crate::ui::pages::mod_library::helpers::mod_supported_mismatch(
                    &entry.supported_version,
                    game_version,
                )
            }
            Self::Selected => checked,
        }
    }
}

impl PlaysetPageState {
    pub(crate) fn new(layout_setting: &str, split_ratio: Option<f32>) -> Self {
        let mut state = Self::default();
        state.view = PlaysetView::LoadOrder;
        state.layout_pref = PlaysetLayoutMode::from_setting(layout_setting);
        state.split_ratio = clamp_split_ratio(split_ratio.unwrap_or(SPLIT_DEFAULT_RATIO));
        state
    }

    pub(crate) fn sync_settings(&mut self, layout_setting: &str, split_ratio: Option<f32>) {
        self.layout_pref = PlaysetLayoutMode::from_setting(layout_setting);
        if let Some(ratio) = split_ratio {
            self.split_ratio = clamp_split_ratio(ratio);
        }
    }

    pub(crate) fn reset_for_playset(&mut self) {
        self.view = PlaysetView::LoadOrder;
        self.action_open = false;
        self.pending_add.clear();
        self.row_detail = None;
        self.history_loading = false;
        self.split_dragging = false;
        self.split_drag_origin_x = 0.0;
        self.split_drag_start_ratio = SPLIT_DEFAULT_RATIO;
        self.split_drag_total_width = 0.0;
        self.drag_hover_target = None;
        self.order_edit_mod_id = None;
        self.candidate_filter = CandidateFilter::All;
    }

    pub(crate) fn enter_add_mods(&mut self) {
        self.view = PlaysetView::AddMods;
        self.row_detail = None;
        self.pending_add.clear();
    }

    pub(crate) fn enter_history(&mut self) {
        self.view = PlaysetView::History;
        self.row_detail = None;
    }

    pub(crate) fn back_to_load_order(&mut self) {
        self.view = PlaysetView::LoadOrder;
        self.pending_add.clear();
    }

    #[cfg(test)]
    pub(crate) fn toggle_layout(&mut self) -> PlaysetLayoutMode {
        self.layout_pref = self.layout_pref.toggle();
        self.layout_pref
    }

    pub(crate) fn set_split_ratio(&mut self, ratio: f32) -> f32 {
        self.split_ratio = clamp_split_ratio(ratio);
        self.split_ratio
    }

}

pub(crate) fn clamp_split_ratio(ratio: f32) -> f32 {
    if ratio.is_finite() {
        ratio.clamp(SPLIT_MIN_RATIO, SPLIT_MAX_RATIO)
    } else {
        SPLIT_DEFAULT_RATIO
    }
}

pub(crate) fn effective_layout(
    narrow: bool,
    content_width: f32,
    requested: PlaysetLayoutMode,
) -> PlaysetEffectiveLayout {
    if narrow || !content_width.is_finite() || content_width < SINGLE_COLUMN_MAX_CONTENT {
        PlaysetEffectiveLayout::Single
    } else if requested == PlaysetLayoutMode::TwoColumn {
        PlaysetEffectiveLayout::TwoColumn
    } else {
        PlaysetEffectiveLayout::Single
    }
}

/// Pixel widths for the two panes given the available split width and a
/// persisted ratio. The panes always leave room for the divider and keep each
/// side at least `SPLIT_MIN_PANE` wide whenever the viewport allows it.
pub(crate) fn split_pane_widths(total_width: f32, ratio: f32) -> (f32, f32) {
    const DIVIDER: f32 = 8.0;
    let available = (total_width - DIVIDER).max(0.0);
    if available <= SPLIT_MIN_PANE * 2.0 {
        let half = available * 0.5;
        return (half, half);
    }
    let ratio = clamp_split_ratio(ratio);
    let left = (available * ratio).clamp(SPLIT_MIN_PANE, available - SPLIT_MIN_PANE);
    (left, available - left)
}

/// Ratio matching a divider drag at `pointer_x` within `total_width`.
#[cfg(test)]
pub(crate) fn split_ratio_at_pointer(total_width: f32, pointer_x: f32) -> f32 {
    if !total_width.is_finite() || total_width <= 0.0 || !pointer_x.is_finite() {
        return SPLIT_DEFAULT_RATIO;
    }
    clamp_split_ratio(pointer_x / total_width)
}

/// Ratio after dragging the divider by `pointer_delta_x` from the press point.
/// Working from the pointer delta avoids mixing window coordinates with the
/// sidebar/page origin.
pub(crate) fn split_ratio_after_drag(
    start_ratio: f32,
    pointer_delta_x: f32,
    total_width: f32,
) -> f32 {
    if !start_ratio.is_finite()
        || !pointer_delta_x.is_finite()
        || !total_width.is_finite()
        || total_width <= 0.0
    {
        return SPLIT_DEFAULT_RATIO;
    }
    clamp_split_ratio(start_ratio + pointer_delta_x / total_width)
}
/// Strict disjoint partition of the local library for the two-column view.
/// The right side keeps an entry when the playset contains it even if the
/// entry is disabled; the left side only has entries absent from the playset.
pub(crate) fn partition_library<'a>(
    library: &'a [ModEntry],
    set: &PlaySet,
) -> (Vec<&'a ModEntry>, Vec<&'a ModEntry>) {
    let in_set: HashSet<String> = set
        .mods
        .iter()
        .map(|item| item.mod_id.to_ascii_lowercase())
        .collect();
    let mut left = Vec::new();
    let mut right = Vec::new();
    for entry in library {
        if in_set.contains(&entry.id.to_ascii_lowercase()) {
            right.push(entry);
        } else {
            left.push(entry);
        }
    }
    (left, right)
}

/// All mods in the selected playset with their local library details when
/// available. Missing entries remain represented with their stable id so the
/// UI can render a truthful missing badge instead of dropping them.
pub(crate) fn playset_mod_rows<'a>(
    library: &'a [ModEntry],
    set: &PlaySet,
) -> Vec<(PlaySetMod, Option<&'a ModEntry>)> {
    let index: HashMap<String, &ModEntry> = library
        .iter()
        .map(|entry| (entry.id.to_ascii_lowercase(), entry))
        .collect();
    set.mods
        .iter()
        .map(|item| {
            (
                item.clone(),
                index.get(&item.mod_id.to_ascii_lowercase()).copied(),
            )
        })
        .collect()
}

pub(crate) fn matches_query(
    entry: &ModEntry,
    query: &str,
    translation: Option<&str>,
) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    entry.name.to_lowercase().contains(&query)
        || translation.is_some_and(|text| text.to_lowercase().contains(&query))
        || entry.version.to_lowercase().contains(&query)
        || entry.supported_version.to_lowercase().contains(&query)
        || entry.description.to_lowercase().contains(&query)
        || entry
            .workshop_id
            .as_deref()
            .is_some_and(|id| id.to_lowercase().contains(&query))
        || source_label(entry.source, Lang::Zh)
            .to_lowercase()
            .contains(&query)
        || source_label(entry.source, Lang::En)
            .to_lowercase()
            .contains(&query)
}

pub(crate) fn pdx_source_id(mod_id: &str) -> Option<&str> {
    let value = mod_id.trim();
    let lower = value.to_ascii_lowercase();
    for prefix in ["pdx:", "pdx_mods:", "pdx/", "pdx_mods/"] {
        if lower.starts_with(prefix) {
            let id = &value[prefix.len()..];
            if !id.is_empty() && id.chars().all(|ch| ch.is_ascii_digit()) {
                return Some(id);
            }
        }
    }
    None
}

/// Paradox Mods share `ModSource::Workshop` with Steam in the domain enum.
/// The page distinguishes them from the stable `pdx:` namespace instead of
/// requiring a shared schema change.
pub(crate) fn source_label_for(source: ModSource, mod_id: &str, lang: Lang) -> &'static str {
    if pdx_source_id(mod_id).is_some() {
        return match lang {
            Lang::Zh => "Paradox Mods",
            Lang::En => "Paradox Mods",
        };
    }
    source_label(source, lang)
}

pub(crate) fn source_label(source: ModSource, lang: Lang) -> &'static str {
    match (source, lang) {
        (ModSource::Local, Lang::Zh) => "本地",
        (ModSource::Local, Lang::En) => "Local",
        (ModSource::Workshop, Lang::Zh) => "工坊",
        (ModSource::Workshop, Lang::En) => "Workshop",
        (ModSource::Registered, Lang::Zh) => "已注册",
        (ModSource::Registered, Lang::En) => "Registered",
        (ModSource::BuiltIn, Lang::Zh) => "内置",
        (ModSource::BuiltIn, Lang::En) => "Built-in",
    }
}

/// An old playset may still reference a cache-internal `.downloading` path
/// written before incomplete cache directories were filtered. Keep the record
/// (so it can be removed or repaired) but never show the internal folder name.
pub(crate) fn is_legacy_downloading_member(mod_id: &str, entry: Option<&ModEntry>) -> bool {
    let internal_path = entry
        .and_then(|entry| entry.path.as_ref())
        .map(|path| path.to_string_lossy().replace('\\', "/").to_ascii_lowercase())
        .is_some_and(|path| path.contains("/.downloading/"));
    if internal_path {
        return true;
    }
    if entry.is_some() {
        return false;
    }
    let lower = mod_id.to_ascii_lowercase();
    lower.contains(".downloading") || lower.contains(".cache/mods/pdx_mods/")
}

/// Human-readable fallback for a playset entry that is not in the local
/// library. It intentionally refuses UUID-like identifiers so the row never
/// leaks a raw id to the user.
pub(crate) fn missing_mod_label(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "未安装或已失效的 Mod",
        Lang::En => "Missing or unavailable mod",
    }
}

pub(crate) fn looks_like_uuid(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.len() != 36 {
        return false;
    }
    trimmed.chars().enumerate().all(|(index, ch)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            ch == '-'
        } else {
            ch.is_ascii_hexdigit()
        }
    })
}

pub(crate) fn safe_row_name(
    entry: Option<&ModEntry>,
    fallback_id: &str,
    lang: Lang,
) -> String {
    if is_legacy_downloading_member(fallback_id, entry) {
        return missing_mod_label(lang).to_string();
    }
    if let Some(entry) = entry {
        let trimmed = entry.name.trim();
        if !trimmed.is_empty() && !looks_like_uuid(trimmed) {
            return trimmed.to_string();
        }
    }
    if !fallback_id.trim().is_empty() && !looks_like_uuid(fallback_id) {
        return fallback_id.trim().to_string();
    }
    missing_mod_label(lang).to_string()
}

pub(super) fn cached_paradox_name<'a>(
    entry: Option<&ModEntry>,
    mod_id: &str,
    names: &'a HashMap<String, String>,
) -> Option<&'a str> {
    if entry.is_some_and(|entry| !entry.name.trim().is_empty() && !looks_like_uuid(&entry.name)
        && entry.name != entry.id)
    {
        return None;
    }
    names.get(pdx_source_id(mod_id)?).map(String::as_str)
}

pub(super) fn missing_paradox_members<'a>(
    mods: &'a [ModEntry],
    set: &PlaySet,
) -> Vec<(PlaySetMod, Option<&'a ModEntry>)> {
    playset_mod_rows(mods, set).into_iter().filter(|(item, entry)| {
        item.enabled && pdx_source_id(&item.mod_id).is_some()
            && entry.is_none_or(crate::mods::content_missing)
    }).collect()
}

pub(crate) fn row_supported_version(entry: Option<&ModEntry>, lang: Lang) -> String {
    match entry {
        Some(entry) if !entry.supported_version.trim().is_empty() => {
            entry.supported_version.trim().to_string()
        }
        Some(entry) if !entry.version.trim().is_empty() => {
            format!("v{}", entry.version.trim())
        }
        _ => match lang {
            Lang::Zh => "版本未知".to_string(),
            Lang::En => "Version unknown".to_string(),
        },
    }
}

pub(crate) fn row_size(entry: Option<&ModEntry>) -> String {
    match entry {
        Some(entry) if entry.size_bytes > 0 => format_bytes(entry.size_bytes),
        _ => "—".to_string(),
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

pub(crate) fn cities_meta(entry: &ModEntry, lang: Lang) -> String {
    let kind = if cities_required(entry) {
        pick(lang, "必需前置", "Required")
    } else if !cities_plugin(entry) {
        pick(lang, "非插件", "Non-plugin")
    } else if entry.tags.iter().any(|tag| tag == "asset") {
        pick(lang, "插件及资产", "Plugin + assets")
    } else {
        pick(lang, "插件", "Plugin")
    };
    format!("{} · {} · {}", kind, if entry.enabled {
        pick(lang, "游戏中已启用", "On in game")
    } else {
        pick(lang, "游戏中已停用", "Off in game")
    }, row_size(Some(entry)))
}

pub(crate) fn cities_plugin(entry: &ModEntry) -> bool {
    entry.tags.iter().any(|tag| tag == "plugin")
}

pub(crate) fn cities_required(entry: &ModEntry) -> bool {
    entry.tags.iter().any(|tag| tag == "required")
}

pub(crate) fn can_add(entry: &ModEntry) -> bool {
    !crate::mods::cities1::is_supported_id(&entry.game_id) || cities_plugin(entry)
}

// Unlisted plugins keep their previous state, so a snapshot needs off entries too.
pub(crate) fn cities_plan(library: &[ModEntry]) -> Vec<PlaySetMod> {
    library.iter()
        .filter(|entry| crate::mods::cities1::is_supported_id(&entry.game_id) && cities_plugin(entry))
        .enumerate()
        .map(|(position, entry)| PlaySetMod {
            mod_id: entry.id.clone(),
            enabled: entry.enabled || cities_required(entry),
            position,
        })
        .collect()
}

pub(crate) fn cities_bulk(set: &mut PlaySet, library: &[ModEntry], enabled: bool) {
    let index: HashMap<_, _> = library.iter()
        .filter(|entry| cities_plugin(entry))
        .map(|entry| (entry.id.to_ascii_lowercase(), entry))
        .collect();
    for item in &mut set.mods {
        if let Some(entry) = index.get(&item.mod_id.to_ascii_lowercase()) {
            item.enabled = enabled || cities_required(entry);
        }
    }
}

pub(crate) fn filter_candidates<'a>(
    library: &'a [ModEntry],
    set: &PlaySet,
    query: &str,
    translations: &HashMap<String, String>,
) -> Vec<&'a ModEntry> {
    let (left, _) = partition_library(library, set);
    left.into_iter()
        .filter(|entry| can_add(entry))
        .filter(|entry| matches_query(entry, query, translations.get(&entry.name).map(String::as_str)))
        .collect()
}

pub(crate) fn filter_playset_rows<'a, 'b>(
    rows: &'a [(PlaySetMod, Option<&'b ModEntry>)],
    query: &str,
    translations: &HashMap<String, String>,
) -> Vec<&'a (PlaySetMod, Option<&'b ModEntry>)> {
    rows.iter()
        .filter(|(item, entry)| match entry {
            Some(entry) => {
                matches_query(entry, query, translations.get(&entry.name).map(String::as_str))
            }
            None => {
                let needle = query.trim().to_lowercase();
                needle.is_empty() || !looks_like_uuid(&item.mod_id)
            }
        })
        .collect()
}

pub(crate) fn playset_empty_hint(two_column: bool, lang: Lang) -> &'static str {
    match (two_column, lang) {
        (false, Lang::Zh) => "使用“添加模组”选择并添加到当前播放集。",
        (false, Lang::En) => "Use Add mods to add the first mod.",
        (true, Lang::Zh) => "使用“添加模组”，或在双列视图从左侧添加。",
        (true, Lang::En) => "Use Add mods, or add from the left pane in two-column view.",
    }
}

pub(crate) fn parse_order_input(raw: &str, total: usize) -> Option<usize> {
    if total == 0 {
        return None;
    }
    let parsed = raw.trim().parse::<usize>().ok()?;
    Some(parsed.clamp(1, total) - 1)
}

pub(crate) fn stable_row_key(mod_id: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in mod_id.as_bytes() {
        hash ^= u64::from(byte.to_ascii_lowercase());
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Computes the final zero-based index for `remove(source_pos)` followed by
/// `insert(result, item)` when dropping onto `target_pos` (above or below its
/// midpoint).
pub(crate) fn compute_reorder_target(
    source_pos: usize,
    target_pos: usize,
    insert_after: bool,
    len: usize,
) -> usize {
    if len <= 1 {
        return 0;
    }
    let raw_insert = target_pos + usize::from(insert_after);
    let adjusted = if source_pos < raw_insert {
        raw_insert.saturating_sub(1)
    } else {
        raw_insert
    };
    adjusted.min(len - 1)
}

#[cfg(test)]
mod playset_layout_tests {
    use super::*;
    use crate::contracts::{ModEntry, ModSource, PlaySet, PlaySetMod};

    fn entry(id: &str, name: &str, enabled: bool) -> ModEntry {
        ModEntry {
            id: id.to_string(),
            game_id: "ck3".to_string(),
            name: name.to_string(),
            version: "1.0".to_string(),
            supported_version: "1.15.*".to_string(),
            path: None,
            archive_path: None,
            thumbnail_path: None,
            size_bytes: 2_500_000,
            workshop_id: None,
            source: ModSource::Local,
            description: "sample".to_string(),
            tags: Vec::new(),
            enabled,
            in_playset: false,
            unregistered: false,
            warning: None,
        }
    }

    fn playset(mods: &[(&str, bool)]) -> PlaySet {
        PlaySet {
            id: "set".to_string(),
            game_id: "ck3".to_string(),
            name: "Set".to_string(),
            active: false,
            mods: mods
                .iter()
                .enumerate()
                .map(|(position, (mod_id, enabled))| PlaySetMod {
                    mod_id: (*mod_id).to_string(),
                    enabled: *enabled,
                    position,
                })
                .collect(),
            disabled_dlcs: Vec::new(),
            updated_at: String::new(),
        }
    }

    #[::core::prelude::v1::test]
    fn cities1_snapshot_and_bulk_preserve_off_and_required_plugins() {
        let mut library = vec![entry("a", "Asset", true), entry("p", "Plugin", false), entry("r", "Required", false)];
        for row in &mut library { row.game_id = "cities_skylines".into(); }
        library[0].tags = vec!["asset".into()];
        library[1].tags = vec!["plugin".into(), "asset".into()];
        library[2].tags = vec!["plugin".into(), "required".into()];
        let mut set = playset(&[]);
        set.game_id = "cities_skylines".into();
        let candidates = filter_candidates(&library, &set, "", &HashMap::new());
        assert_eq!(candidates, vec![&library[1], &library[2]]);
        set.mods = cities_plan(&library);
        assert_eq!(set.mods, playset(&[("p", false), ("r", true)]).mods);
        cities_bulk(&mut set, &library, true);
        assert!(set.mods.iter().all(|item| item.enabled));
        cities_bulk(&mut set, &library, false);
        assert_eq!(set.mods, cities_plan(&library));
        assert!(filter_candidates(&library, &set, "", &HashMap::new()).is_empty());
    }

    #[::core::prelude::v1::test]
    fn layout_setting_round_trips_and_unknown_falls_back_to_single() {
        assert_eq!(
            PlaysetLayoutMode::from_setting("two_column"),
            PlaysetLayoutMode::TwoColumn
        );
        assert_eq!(
            PlaysetLayoutMode::from_setting("single"),
            PlaysetLayoutMode::Single
        );
        assert_eq!(
            PlaysetLayoutMode::from_setting("invalid"),
            PlaysetLayoutMode::Single
        );
        assert_eq!(
            PlaysetLayoutMode::TwoColumn.setting_value(),
            "two_column"
        );
        assert_eq!(PlaysetLayoutMode::Single.setting_value(), "single");
    }

    #[::core::prelude::v1::test]
    fn narrow_and_small_content_force_single_without_changing_preference() {
        assert_eq!(
            effective_layout(false, 1200.0, PlaysetLayoutMode::TwoColumn),
            PlaysetEffectiveLayout::TwoColumn
        );
        assert_eq!(
            effective_layout(true, 1200.0, PlaysetLayoutMode::TwoColumn),
            PlaysetEffectiveLayout::Single
        );
        assert_eq!(
            effective_layout(false, 899.0, PlaysetLayoutMode::TwoColumn),
            PlaysetEffectiveLayout::Single
        );
        let mut state = PlaysetPageState::default();
        state.layout_pref = PlaysetLayoutMode::from_setting("two_column");
        state.split_ratio = SPLIT_DEFAULT_RATIO;
        let _ = effective_layout(true, 600.0, state.layout_pref);
        assert_eq!(state.layout_pref, PlaysetLayoutMode::TwoColumn);
    }

    #[::core::prelude::v1::test]
    fn split_ratio_is_clamped_and_bad_values_use_default() {
        assert_eq!(clamp_split_ratio(0.1), SPLIT_MIN_RATIO);
        assert_eq!(clamp_split_ratio(0.9), SPLIT_MAX_RATIO);
        assert_eq!(clamp_split_ratio(f32::NAN), SPLIT_DEFAULT_RATIO);
        let mut state = PlaysetPageState::default();
        state.layout_pref = PlaysetLayoutMode::from_setting("two_column");
        state.split_ratio = clamp_split_ratio(0.8);
        assert_eq!(state.split_ratio, SPLIT_MAX_RATIO);
        assert_eq!(state.set_split_ratio(-1.0), SPLIT_MIN_RATIO);
    }

    #[::core::prelude::v1::test]
    fn split_panes_leave_divider_room_and_respect_minimum_width() {
        let (left, right) = split_pane_widths(1000.0, 0.5);
        assert!((left - 496.0).abs() < 0.01);
        assert!((right - 496.0).abs() < 0.01);
        let (left, right) = split_pane_widths(1000.0, 0.1);
        assert!((left - 317.44).abs() < 0.01);
        assert!((right - 674.56).abs() < 0.01);
        let (left, right) = split_pane_widths(1000.0, 0.95);
        assert!((right - 317.44).abs() < 0.01);
        assert!((left - 674.56).abs() < 0.01);
        let (left, right) = split_pane_widths(700.0, 0.1);
        assert!((left - 280.0).abs() < 0.01);
        assert!((right - 412.0).abs() < 0.01);
        let (left, right) = split_pane_widths(400.0, 0.5);
        assert_eq!(left, right);
    }

    #[::core::prelude::v1::test]
    fn divider_drag_uses_pointer_delta_and_clamps_ratio() {
        assert!((split_ratio_after_drag(0.5, 100.0, 1000.0) - 0.6).abs() < 0.0001);
        assert!((split_ratio_after_drag(0.5, -100.0, 1000.0) - 0.4).abs() < 0.0001);
        assert_eq!(split_ratio_after_drag(0.5, -900.0, 1000.0), SPLIT_MIN_RATIO);
        assert_eq!(split_ratio_after_drag(0.5, 900.0, 1000.0), SPLIT_MAX_RATIO);
        assert_eq!(split_ratio_after_drag(0.5, f32::NAN, 1000.0), SPLIT_DEFAULT_RATIO);
    }
    #[::core::prelude::v1::test]
    fn divider_pointer_maps_to_clamped_ratio() {
        assert!((split_ratio_at_pointer(1000.0, 500.0) - 0.5).abs() < 0.0001);
        assert_eq!(split_ratio_at_pointer(1000.0, 50.0), SPLIT_MIN_RATIO);
        assert_eq!(split_ratio_at_pointer(1000.0, 950.0), SPLIT_MAX_RATIO);
        assert_eq!(split_ratio_at_pointer(0.0, 10.0), SPLIT_DEFAULT_RATIO);
    }

    #[::core::prelude::v1::test]
    fn partition_is_disjoint_exhaustive_and_keeps_disabled_rows_on_the_right() {
        let library = vec![
            entry("a", "Alpha", true),
            entry("b", "Beta", false),
            entry("c", "Gamma", true),
            entry("d", "Delta", false),
        ];
        let set = playset(&[("a", true), ("b", false)]);
        let (left, right) = partition_library(&library, &set);
        assert_eq!(
            left.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>(),
            vec!["c", "d"]
        );
        assert_eq!(
            right.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "b"]
        );
        assert_eq!(left.len() + right.len(), library.len());
        assert!(left.iter().all(|entry| !right.iter().any(|other| other.id == entry.id)));
    }

    #[::core::prelude::v1::test]
    fn playset_rows_keep_missing_entries_and_resolve_local_details() {
        let library = vec![entry("a", "Alpha", true)];
        let set = playset(&[("a", true), ("missing-mod", true)]);
        let rows = playset_mod_rows(&library, &set);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].1.is_some());
        assert!(rows[1].1.is_none());
        assert_eq!(rows[1].0.mod_id, "missing-mod");
    }

    #[::core::prelude::v1::test]
    fn legacy_downloading_member_stays_visible_but_hides_internal_name() {
        assert!(is_legacy_downloading_member(
            "local:cities_skylines_2:.downloading",
            None
        ));
        assert!(is_legacy_downloading_member(
            "local:cities_skylines_2:.cache_mods_pdx_mods_.downloading",
            None
        ));
        assert!(!is_legacy_downloading_member("pdx:75190", None));
        assert_eq!(
            safe_row_name(None, "local:cities_skylines_2:.downloading", Lang::Zh),
            missing_mod_label(Lang::Zh)
        );
        assert_eq!(
            safe_row_name(None, "local:cities_skylines_2:.downloading", Lang::En),
            missing_mod_label(Lang::En)
        );
    }

    #[::core::prelude::v1::test]
    fn paradox_cache_entries_are_labelled_without_changing_shared_source() {
        assert_eq!(pdx_source_id("pdx:75190"), Some("75190"));
        assert_eq!(pdx_source_id("PDX_MODS:95965"), Some("95965"));
        assert_eq!(pdx_source_id("pdx:../x"), None);
        assert_eq!(pdx_source_id("pdx:.downloading"), None);
        assert_eq!(
            source_label_for(ModSource::Workshop, "pdx:75190", Lang::Zh),
            "Paradox Mods"
        );
        assert_eq!(
            source_label_for(ModSource::Workshop, "mod/ugc_123.mod", Lang::En),
            "Workshop"
        );
    }

    #[::core::prelude::v1::test]
    fn empty_state_hint_matches_single_or_two_column_layout() {
        assert_eq!(playset_empty_hint(false, Lang::En), "Use Add mods to add the first mod.");
        assert_eq!(
            playset_empty_hint(true, Lang::En),
            "Use Add mods, or add from the left pane in two-column view."
        );
        assert_eq!(
            playset_empty_hint(true, Lang::Zh),
            "使用“添加模组”，或在双列视图从左侧添加。"
        );
        assert_eq!(
            playset_empty_hint(false, Lang::Zh),
            "使用“添加模组”选择并添加到当前播放集。"
        );
    }

    #[::core::prelude::v1::test]
    fn missing_uuid_is_never_rendered_as_a_name() {
        let uuid = "0fb1aba5-019f-476e-ac0a-2283ab9b3155";
        assert!(looks_like_uuid(uuid));
        assert_eq!(
            safe_row_name(None, uuid, Lang::Zh),
            missing_mod_label(Lang::Zh)
        );
        assert_eq!(
            safe_row_name(None, uuid, Lang::En),
            missing_mod_label(Lang::En)
        );
        assert_eq!(safe_row_name(None, "local-mod", Lang::En), "local-mod");
        assert_eq!(
            safe_row_name(Some(&entry("a", uuid, true)), uuid, Lang::En),
            missing_mod_label(Lang::En)
        );
    }

    #[::core::prelude::v1::test]
    fn row_metadata_has_supported_version_and_size_without_timestamps() {
        let local = entry("a", "Alpha", true);
        assert_eq!(row_supported_version(Some(&local), Lang::En), "1.15.*");
        assert_eq!(row_size(Some(&local)), "2.38 MB");
        assert_eq!(row_supported_version(None, Lang::Zh), "版本未知");
        assert_eq!(row_size(None), "—");
    }

    #[::core::prelude::v1::test]
    fn candidate_filter_is_strictly_outside_the_playset() {
        let library = vec![
            entry("a", "Alpha", true),
            entry("b", "Beta", false),
            entry("c", "Gamma", true),
        ];
        let set = playset(&[("a", true), ("b", false)]);
        let translations = HashMap::new();
        let candidates = filter_candidates(&library, &set, "ga", &translations);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].id, "c");
        let all = filter_candidates(&library, &set, "", &translations);
        assert_eq!(all.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>(), vec!["c"]);
    }

    #[::core::prelude::v1::test]
    fn translated_query_matches_mod_name() {
        let library = vec![entry("a", "Recruit Local", true)];
        let set = playset(&[]);
        let mut translations = HashMap::new();
        translations.insert("Recruit Local".to_string(), "征募本地".to_string());
        let hits = filter_candidates(&library, &set, "征募", &translations);
        assert_eq!(hits.len(), 1);
    }

    #[::core::prelude::v1::test]
    fn page_state_resets_subpage_search_and_detail_but_keeps_layout() {
        let mut state = PlaysetPageState::default();
        state.layout_pref = PlaysetLayoutMode::from_setting("two_column");
        state.split_ratio = 0.6;
        state.enter_add_mods();
        state.pending_add.insert("alpha".to_string());
        state.row_detail = Some("a".to_string());
        state.reset_for_playset();
        assert_eq!(state.view, PlaysetView::LoadOrder);
        assert!(state.pending_add.is_empty());
        assert!(state.row_detail.is_none());
        assert_eq!(state.layout_pref, PlaysetLayoutMode::TwoColumn);
        assert!((state.split_ratio - 0.6).abs() < 0.001);
    }

    #[::core::prelude::v1::test]
    fn toggling_layout_updates_the_preference() {
        let mut state = PlaysetPageState::default();
        state.layout_pref = PlaysetLayoutMode::from_setting("single");
        assert_eq!(state.toggle_layout(), PlaysetLayoutMode::TwoColumn);
        assert_eq!(state.layout_pref.setting_value(), "two_column");
        assert_eq!(state.toggle_layout(), PlaysetLayoutMode::Single);
        assert_eq!(state.layout_pref.setting_value(), "single");
    }

    #[::core::prelude::v1::test]
    fn section_cap_reserves_room_for_the_load_order_list() {
        // Tall window: remaining after chrome+list is 590; each of two cards
        // can take its full budget (236 preview, 168 detail).
        let preview = section_cap_for(800.0, 90.0, PlaysetSectionKind::Preview, 2.0);
        let detail = section_cap_for(800.0, 90.0, PlaysetSectionKind::Detail, 2.0);
        assert_eq!(preview, PLAYSET_PREVIEW_MAX_HEIGHT);
        assert_eq!(detail, PLAYSET_DETAIL_MAX_HEIGHT);
    }

    #[::core::prelude::v1::test]
    fn section_cap_shrinks_on_short_windows_without_zeroing_the_list() {
        // 400 DIP body minus chrome leaves ~170 DIP for both cards + list.
        let preview = section_cap_for(260.0, 90.0, PlaysetSectionKind::Preview, 2.0);
        let detail = section_cap_for(260.0, 90.0, PlaysetSectionKind::Detail, 2.0);
        assert!(preview > 0.0 && preview <= PLAYSET_PREVIEW_MAX_HEIGHT);
        assert!(detail > 0.0 && detail <= PLAYSET_DETAIL_MAX_HEIGHT);
        assert!(preview + detail + 90.0 + PLAYSET_LIST_MIN_HEIGHT <= 260.0 + 0.001);
        // Even when the body is absurdly small the cap floors at a tiny
        // positive value rather than demanding negative list space.
        let tiny = section_cap_for(10.0, 90.0, PlaysetSectionKind::Detail, 2.0);
        assert!(tiny.is_finite() && tiny >= 0.0);
    }

    #[::core::prelude::v1::test]
    fn section_cap_falls_back_to_full_budget_for_non_finite_measurements() {
        assert_eq!(
            section_cap_for(f32::NAN, 90.0, PlaysetSectionKind::Preview, 2.0),
            PLAYSET_PREVIEW_MAX_HEIGHT
        );
        assert_eq!(
            section_cap_for(640.0, f32::INFINITY, PlaysetSectionKind::Detail, 2.0),
            PLAYSET_DETAIL_MAX_HEIGHT
        );
    }

    #[::core::prelude::v1::test]
    fn compute_reorder_target_handles_before_and_after_midpoint() {
        // Dragging index 0 down: before row 2 -> lands at 1; after row 2 -> lands at 2.
        assert_eq!(compute_reorder_target(0, 2, false, 4), 1);
        assert_eq!(compute_reorder_target(0, 2, true, 4), 2);
        // Dragging index 3 up: before row 1 -> lands at 1; after row 1 -> lands at 2.
        assert_eq!(compute_reorder_target(3, 1, false, 4), 1);
        assert_eq!(compute_reorder_target(3, 1, true, 4), 2);
        // Dropping onto self stays in place.
        assert_eq!(compute_reorder_target(1, 1, false, 4), 1);
        assert_eq!(compute_reorder_target(1, 1, true, 4), 1);
        // Bounds clamp safely.
        assert_eq!(compute_reorder_target(0, 99, true, 4), 3);
        assert_eq!(compute_reorder_target(0, 0, false, 0), 0);
    }

    #[::core::prelude::v1::test]
    fn stable_row_key_is_case_insensitive_and_distinct() {
        assert_eq!(stable_row_key("mod/Alpha.mod"), stable_row_key("MOD/alpha.MOD"));
        assert_ne!(stable_row_key("mod/alpha.mod"), stable_row_key("mod/beta.mod"));
    }

    #[::core::prelude::v1::test]
    fn parse_order_input_clamps_to_playset_bounds() {
        assert_eq!(parse_order_input("1", 5), Some(0));
        assert_eq!(parse_order_input(" 3 ", 5), Some(2));
        assert_eq!(parse_order_input("0", 5), Some(0));
        assert_eq!(parse_order_input("99", 5), Some(4));
        assert_eq!(parse_order_input("abc", 5), None);
        assert_eq!(parse_order_input("1", 0), None);
    }

    #[::core::prelude::v1::test]
    fn candidate_filter_matches_local_workshop_compatible_and_selected() {
        let mut local = entry("local_a", "Local A", true);
        local.source = ModSource::Local;
        local.supported_version = "1.21.*".to_string();

        let mut ws = entry("mod/ugc_1.mod", "WS A", true);
        ws.source = ModSource::Workshop;
        ws.supported_version = "1.18.*".to_string();

        let mut pdx = entry("pdx:12345", "PDX A", true);
        pdx.source = ModSource::Workshop;
        pdx.supported_version = "1.21.*".to_string();

        assert!(CandidateFilter::All.matches_entry(&local, "1.21.0", false));
        assert!(CandidateFilter::Local.matches_entry(&local, "1.21.0", false));
        assert!(!CandidateFilter::Local.matches_entry(&ws, "1.21.0", false));
        assert!(CandidateFilter::Workshop.matches_entry(&ws, "1.21.0", false));
        assert!(!CandidateFilter::Workshop.matches_entry(&pdx, "1.21.0", false));
        assert!(CandidateFilter::Compatible.matches_entry(&local, "1.21.0", false));
        assert!(!CandidateFilter::Compatible.matches_entry(&ws, "1.21.0", false));
        assert!(CandidateFilter::Selected.matches_entry(&ws, "1.21.0", true));
        assert!(!CandidateFilter::Selected.matches_entry(&ws, "1.21.0", false));
    }
}
