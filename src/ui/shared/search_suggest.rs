//! Shared dropdown recommendation popup for search boxes using GPUI Kit's
//! official [`Input::list`](gpui_kit::component::input::Input::list).
//!
//! Each search box registers a stable scope key (e.g. `"library"`,
//! `"mod_library"`, `"workshop"`). The popup merges recent queries persisted
//! in SQLite ([`SearchHistoryRepo`]) ahead of live page suggestions, filters
//! them as the user types, supports arrow keys / Enter / Escape / mouse click,
//! and records accepted or submitted queries back into SQLite.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::component::list::{ListDelegate, ListItem, ListState};
use gpui_kit::component::IndexPath;
use gpui_kit::*;

use crate::store::SearchHistoryRepo;
use crate::ui::design::theme;
use crate::ui::shared::{pick, styled_text, Lang, TextKind};

/// Maximum number of suggestions shown in a search box dropdown.
pub const MAX_SUGGESTIONS: usize = 8;

/// Maximum number of recent history rows loaded from SQLite per scope.
const HISTORY_FETCH_LIMIT: usize = 20;

/// One suggestion row shown in a search box dropdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuggestItem {
    /// Text written back into the search box when accepted.
    pub value: String,
    /// Short category label rendered on the right (e.g. "最近", "模组", "作者").
    pub kind: SharedString,
    /// True when the entry came from persisted search history.
    pub from_history: bool,
}

impl SuggestItem {
    pub fn new(value: impl Into<String>, kind: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            kind: kind.into(),
            from_history: false,
        }
    }

    pub fn history(value: impl Into<String>, lang: Lang) -> Self {
        Self {
            value: value.into(),
            kind: pick(lang, "最近", "Recent").into(),
            from_history: true,
        }
    }
}

/// Optional callback invoked after the user accepts a suggestion row.
pub type SuggestAcceptCallback = dyn Fn(String, &mut Window, &mut App) + 'static;

/// Cached state for one search box's suggestion popup.
struct SuggestEntry {
    state: Entity<ListState<SuggestDelegate>>,
    live_items: Vec<SuggestItem>,
    history_items: Vec<String>,
    lang: Lang,
    repo: Option<SearchHistoryRepo>,
    on_accept: Rc<RefCell<Option<Rc<SuggestAcceptCallback>>>>,
}

/// Per-window cache of official `ListState<SuggestDelegate>` entities keyed by
/// search scope.
#[derive(Clone, Default)]
pub struct SearchSuggestRegistry(Rc<RefCell<HashMap<String, SuggestEntry>>>);

impl SearchSuggestRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a submitted query into SQLite and refresh the cached history list
    /// for `scope` if already registered.
    pub fn record(&self, repo: Option<SearchHistoryRepo>, scope: &str, query: &str) {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(repo) = repo {
            let _ = repo.record(scope, trimmed);
        }
        if let Some(entry) = self.0.borrow_mut().get_mut(scope) {
            entry
                .history_items
                .retain(|item| !item.eq_ignore_ascii_case(trimmed));
            entry.history_items.insert(0, trimmed.to_string());
            if entry.history_items.len() > HISTORY_FETCH_LIMIT {
                entry.history_items.truncate(HISTORY_FETCH_LIMIT);
            }
        }
    }

    /// True when the suggestion popup for `scope` currently has filtered rows
    /// to navigate with the Up/Down arrow keys.
    pub fn has_suggestions(&self, scope: &str, cx: &App) -> bool {
        self.0
            .borrow()
            .get(scope)
            .is_some_and(|entry| !entry.state.read(cx).delegate().filtered.is_empty())
    }
}

/// Delegate powering [`gpui_kit::component::input::Input::list`].
pub struct SuggestDelegate {
    scope: String,
    input: Entity<InputState>,
    lang: Lang,
    repo: Option<SearchHistoryRepo>,
    registry: SearchSuggestRegistry,
    history_items: Vec<String>,
    live_items: Vec<SuggestItem>,
    filtered: Vec<SuggestItem>,
    selected_ix: Option<IndexPath>,
    on_accept: Rc<RefCell<Option<Rc<SuggestAcceptCallback>>>>,
}

impl SuggestDelegate {
    fn rebuild_filtered(&mut self, query: &str) {
        self.filtered =
            filter_suggestions(&self.history_items, &self.live_items, query, self.lang, MAX_SUGGESTIONS);
        self.selected_ix = None;
    }

    fn set_sources(&mut self, history: Vec<String>, live: Vec<SuggestItem>, lang: Lang) {
        self.history_items = history;
        self.live_items = live;
        self.lang = lang;
    }
}

impl ListDelegate for SuggestDelegate {
    type Item = ListItem;

    fn perform_search(
        &mut self,
        query: &str,
        _window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.rebuild_filtered(query);
        cx.notify();
        Task::ready(())
    }

    fn items_count(&self, _section: usize, _cx: &App) -> usize {
        self.filtered.len()
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _window: &mut Window,
        _cx: &mut Context<ListState<Self>>,
    ) -> Option<Self::Item> {
        let item = self.filtered.get(ix.row)?;
        let selected = self.selected_ix.is_some_and(|sel| sel.row == ix.row);
        let value_color = if selected {
            theme::TEXT()
        } else {
            theme::TEXT()
        };
        let kind_color = if item.from_history {
            theme::ACCENT()
        } else {
            theme::MUTED()
        };
        Some(
            ListItem::new(("suggest-item", ix.row))
                .selected(selected)
                .px_2()
                .py_1()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .min_w_0()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(styled_text(
                                    item.value.clone(),
                                    TextKind::Small,
                                    value_color,
                                    item.from_history,
                                )),
                        )
                        .child(
                            div().flex_shrink_0().child(styled_text(
                                item.kind.clone(),
                                TextKind::Tiny,
                                kind_color,
                                false,
                            )),
                        ),
                ),
        )
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _window: &mut Window,
        _cx: &mut Context<ListState<Self>>,
    ) {
        self.selected_ix = ix;
    }

    fn confirm(
        &mut self,
        _secondary: bool,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        let Some(ix) = self.selected_ix else {
            return;
        };
        let Some(item) = self.filtered.get(ix.row).cloned() else {
            return;
        };
        let value = item.value;
        self.input.update(cx, |state, cx| {
            state.set_value(value.clone(), window, cx);
        });
        // Persist accepted query in SQLite and refresh local history cache.
        self.registry
            .record(self.repo.clone(), &self.scope, &value);
        self.history_items
            .retain(|entry| !entry.eq_ignore_ascii_case(&value));
        self.history_items.insert(0, value.clone());
        if self.history_items.len() > HISTORY_FETCH_LIMIT {
            self.history_items.truncate(HISTORY_FETCH_LIMIT);
        }
        self.selected_ix = None;
        let callback = self.on_accept.borrow().clone();
        if let Some(callback) = callback {
            callback(value, window, cx);
        }
    }
}

/// Filter, deduplicate, and rank history + live suggestion items for `query`.
///
/// Exact matches rank ahead of prefix matches, which rank ahead of substring
/// matches. When ranks tie, persisted history items stay ahead of live items.
pub fn filter_suggestions(
    history: &[String],
    live: &[SuggestItem],
    query: &str,
    lang: Lang,
    limit: usize,
) -> Vec<SuggestItem> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() || limit == 0 {
        return Vec::new();
    }

    let mut seen: HashSet<String> = HashSet::new();
    let mut ranked: Vec<(u8, usize, SuggestItem)> = Vec::new();
    let mut order = 0usize;

    let mut push_candidate = |item: SuggestItem| {
        let value = item.value.trim().to_string();
        if value.is_empty() {
            return;
        }
        let key = value.to_lowercase();
        if !key.contains(&needle) {
            return;
        }
        if !seen.insert(key.clone()) {
            return;
        }
        let tier = if key == needle {
            0
        } else if key.starts_with(&needle) {
            1
        } else {
            2
        };
        let mut normalized = item;
        normalized.value = value;
        ranked.push((tier, order, normalized));
        order += 1;
    };

    for entry in history {
        push_candidate(SuggestItem::history(entry.clone(), lang));
    }
    for item in live {
        push_candidate(item.clone());
    }

    ranked.sort_by_key(|(tier, idx, _)| (*tier, *idx));
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, _, item)| item)
        .collect()
}

/// Create or sync the official `ListState<SuggestDelegate>` entity bound to
/// `scope` and `input`. Pass the returned entity to `Input::new(&input).list(&state)`.
pub fn search_suggest_state(
    registry: &SearchSuggestRegistry,
    scope: &str,
    input: &Entity<InputState>,
    repo: Option<SearchHistoryRepo>,
    live_items: Vec<SuggestItem>,
    lang: Lang,
    window: &mut Window,
    cx: &mut App,
    on_accept: Option<Rc<SuggestAcceptCallback>>,
) -> Entity<ListState<SuggestDelegate>> {
    let existing = {
        let mut map = registry.0.borrow_mut();
        if let Some(entry) = map.get_mut(scope) {
            *entry.on_accept.borrow_mut() = on_accept.clone();
            let live_changed = entry.live_items != live_items || entry.lang != lang;
            if live_changed {
                entry.live_items = live_items.clone();
                entry.lang = lang;
            }
            if entry.repo.is_none() {
                if let Some(ref repo) = repo {
                    entry.repo = Some(repo.clone());
                    entry.history_items = repo
                        .list(scope, HISTORY_FETCH_LIMIT)
                        .unwrap_or_default();
                }
            }
            Some((
                entry.state.clone(),
                entry.history_items.clone(),
                live_changed,
            ))
        } else {
            None
        }
    };

    if let Some((state, history_items, changed)) = existing {
        if changed {
            state.update(cx, |list, _| {
                list.delegate_mut()
                    .set_sources(history_items, live_items, lang);
            });
        }
        return state;
    }

    let history_items = repo
        .as_ref()
        .and_then(|r| r.list(scope, HISTORY_FETCH_LIMIT).ok())
        .unwrap_or_default();
    let on_accept_cell = Rc::new(RefCell::new(on_accept));
    let delegate = SuggestDelegate {
        scope: scope.to_string(),
        input: input.clone(),
        lang,
        repo: repo.clone(),
        registry: registry.clone(),
        history_items: history_items.clone(),
        live_items: live_items.clone(),
        filtered: Vec::new(),
        selected_ix: None,
        on_accept: on_accept_cell.clone(),
    };
    let state = cx.new(|cx| ListState::new(delegate, window, cx));
    registry.0.borrow_mut().insert(
        scope.to_string(),
        SuggestEntry {
            state: state.clone(),
            live_items,
            history_items,
            lang,
            repo,
            on_accept: on_accept_cell,
        },
    );
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn filters_deduplicates_and_prioritizes_history_and_prefix() {
        let history = vec![
            "Kaiserreich".to_string(),
            "Road to 56".to_string(),
            "kaiser".to_string(),
        ];
        let live = vec![
            SuggestItem::new("Kaiserreich", "模组"),
            SuggestItem::new("Kaiserredux", "模组"),
            SuggestItem::new("New Kaiser", "模组"),
            SuggestItem::new("Unrelated", "模组"),
        ];

        let results = filter_suggestions(&history, &live, "kaiser", Lang::Zh, 8);
        let values: Vec<&str> = results.iter().map(|i| i.value.as_str()).collect();
        assert_eq!(
            values,
            vec!["kaiser", "Kaiserreich", "Kaiserredux", "New Kaiser"]
        );
        assert!(results[0].from_history);
        assert!(results[1].from_history);
        assert!(!results[2].from_history);

        assert!(filter_suggestions(&history, &live, "   ", Lang::Zh, 8).is_empty());
    }
}
