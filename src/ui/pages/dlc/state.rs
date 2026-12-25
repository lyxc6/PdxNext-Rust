//! DLC page state: filter, page fields and selection helpers.

use crate::ui::pages::*;
use crate::dlc::{self};
use crate::contracts::{DlcEntry, GameInstallation};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use std::collections::HashMap;

use crate::store::Store;
use crate::ui::motion;
use crate::ui::shell::AppView;

pub(super) const COVER_RATIO: f32 = 460.0 / 215.0;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Filter {
    #[default]
    All,
    Owned,
    NotOwned,
    Unknown,
}

impl Filter {
    pub(super) fn matches(self, owned: Option<bool>) -> bool {
        match self {
            Self::All => true,
            Self::Owned => owned == Some(true),
            Self::NotOwned => owned == Some(false),
            Self::Unknown => owned.is_none(),
        }
    }

    pub(super) fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::All => pick(lang, "全部", "All"),
            Self::Owned => pick(lang, "已拥有", "Owned"),
            Self::NotOwned => pick(lang, "未拥有", "Not owned"),
            Self::Unknown => pick(lang, "授权未知", "Ownership unknown"),
        }
    }
}

pub(super) fn entry_visible(
    entry: &DlcEntry,
    filter: Filter,
    query: &str,
    localized: Option<&str>,
) -> bool {
    filter.matches(entry.owned)
        && (query.is_empty()
            || entry.name.to_lowercase().contains(query)
            || localized.is_some_and(|name| name.to_lowercase().contains(query))
            || entry.description.to_lowercase().contains(query)
            || entry.steam_id.as_ref().is_some_and(|id| id.contains(query)))
}

pub(super) fn localization_code(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "simp_chinese",
        Lang::En => "english",
    }
}

/// Offer machine translation only when the text has no CJK characters yet.
/// Official Chinese store copy is already the preferred source.
pub(super) fn needs_translation(text: &str) -> bool {
    !text.trim().is_empty()
        && !text
            .chars()
            .any(|ch| matches!(ch, '\u{4e00}'..='\u{9fff}'))
}

/// Split a description on blank lines. Single newlines stay inside a
/// paragraph so wrapped store copy is not cut into fragments.
pub(super) fn split_paragraphs(text: &str) -> Vec<String> {
    text.replace("\r\n", "\n")
        .split("\n\n")
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty())
        .map(str::to_string)
        .collect()
}

/// Two columns in a narrow window, four otherwise. The cover grid and its
/// arrow-key step share this so a row never changes width between them.
pub(super) fn grid_columns(narrow: bool) -> usize {
    if narrow { 2 } else { 4 }
}

/// The next cover index for an arrow key: the first item when nothing is
/// selected, otherwise the current index moved by `delta` and clamped to the
/// visible range.
pub(super) fn next_selection(current: Option<usize>, delta: isize, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    match current {
        Some(index) => Some((index as isize + delta).clamp(0, len as isize - 1) as usize),
        None => Some(0),
    }
}

/// The animation key for a cover that has artwork to fade in. A missing cover
/// stays on the static placeholder, and a newly resolved artwork path starts a
/// fresh fade from the currently painted value.
pub(super) fn cover_motion_key(entry: &DlcEntry) -> Option<u64> {
    entry
        .thumbnail_path
        .as_ref()
        .map(|path| motion::MotionSlot::key("dlc-cover", (entry.id.as_str(), path)))
}

/// The detail panel animates when the selected entry changes. Toggling a
/// switch or refreshing ownership keeps the same key, so the open panel does
/// not replay.
pub(super) fn details_motion_key(entry: &DlcEntry) -> u64 {
    motion::MotionSlot::key("dlc-details", entry.id.as_str())
}

pub(crate) struct DlcPage {
    pub(super) search: Entity<InputState>,
    pub(super) focus: FocusHandle,
    pub(super) filter: Filter,
    pub(super) selected: Option<String>,
    pub(super) entries: Vec<DlcEntry>,
    pub(super) game: Option<GameInstallation>,
    pub(super) language: Lang,
    pub(super) generation: u64,
    pub(super) loading: bool,
    pub(super) checking_account: bool,
    pub(super) account_verified: bool,
    pub(super) ownership_stale: bool,
    pub(super) ownership_offline: bool,
    pub(super) confirmed_account: Option<u64>,
    pub(super) confirmed: Option<crate::dlc::ownership::Snapshot>,
    pub(super) saving: bool,
    pub(super) patch_busy: bool,
    pub(super) patch_message: Option<(String, Tone)>,
    pub(super) can_write: bool,
    pub(super) error: Option<String>,
    pub(super) patch: Option<dlc::DlcPatchStatus>,
    pub(super) show_patch: bool,
    pub(super) details_motion: motion::MotionSlot,
    pub(super) details_motion_key: u64,
    pub(super) details_shown: Option<String>,
    pub(super) details_epoch: u64,
    pub(super) cover_motions: HashMap<String, motion::MotionSlot>,
    pub(super) store: Option<Store>,
    pub(super) opening_store: bool,
    pub(super) store_unavailable: bool,
    pub(super) localized_names: HashMap<String, String>,
    pub(super) official_names: HashMap<String, String>,
    pub(super) localized_descriptions: HashMap<String, String>,
    pub(super) translations: HashMap<String, (String, crate::settings::BilingualText)>,
    pub(super) translation_loading: Option<String>,
}

impl DlcPage {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<AppView>, lang: Lang) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(pick(lang, "搜索 DLC", "Search DLC")));
        cx.subscribe_in(&search, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        }).detach();
        let focus = cx.focus_handle();
        Self {
            search, focus, filter: Filter::All, selected: None, entries: Vec::new(), game: None, language: lang,
            generation: 0, loading: false, checking_account: false, account_verified: false,
            ownership_stale: false, ownership_offline: false, confirmed_account: None, confirmed: None,
            saving: false, patch_busy: false, patch_message: None,
            can_write: false, error: None, patch: None, show_patch: false,
            details_motion: motion::MotionSlot::new("dlc-details"),
            details_motion_key: 0,
            details_shown: None,
            details_epoch: 0,
            cover_motions: HashMap::new(),
            store: None,
            opening_store: false,
            store_unavailable: false,
            localized_names: HashMap::new(),
            official_names: HashMap::new(),
            localized_descriptions: HashMap::new(),
            translations: HashMap::new(),
            translation_loading: None,
        }
    }

    pub(super) fn cancel_translation(&mut self) {
        self.translation_loading = None;
    }

    pub(super) fn clear_translation_state(&mut self) {
        self.cancel_translation();
        self.translations.clear();
        self.localized_names.clear();
        self.official_names.clear();
        self.localized_descriptions.clear();
    }

    /// Official game localization first, then the Steam store title.
    pub(super) fn localized_name(&self, entry: &DlcEntry) -> Option<&str> {
        self.official_names
            .get(&entry.id)
            .or_else(|| self.localized_names.get(&entry.id))
            .map(String::as_str)
    }

    pub(super) fn matches_query(&self, entry: &DlcEntry, query: &str) -> bool {
        if !self.filter.matches(entry.owned) {
            return false;
        }
        entry_visible(entry, self.filter, query, self.localized_name(entry))
            || (!query.is_empty()
                && self
                    .localized_descriptions
                    .get(&entry.id)
                    .is_some_and(|text| text.to_lowercase().contains(query)))
    }

    pub(crate) fn set_preview_loading(&mut self, loading: bool, game: Option<GameInstallation>) {
        self.loading = loading;
        self.checking_account = false;
        self.ownership_stale = false;
        self.ownership_offline = false;
        self.confirmed = None;
        self.entries.clear();
        self.selected = None;
        self.error = None;
        self.game = game;
    }
}
