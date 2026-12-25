use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::list::ListState;
use gpui_kit::*;

use crate::contracts::{GameInstallation, ModEntry};
use crate::ui::shared::{pick, search_suggest_state, Lang, SuggestDelegate, SuggestItem};
use crate::ui::shell::{AppView, ModFilter, ModSort};

use super::plan::{filter_rows, mod_stable_key, DerivedFlags, IndexedPlayset, ModLibraryFilter};
use super::translation::{filtered_mods_with_translations, mod_name_snapshot, translation_wanted};

#[derive(Default)]
pub(crate) struct ModLibraryCache {
    sorted: Option<SortedRows>,
    filtered: Option<FilteredRows>,
    suggestions: Option<(Lang, bool, Entity<ListState<SuggestDelegate>>)>,
    ids: Option<Rc<InventoryIds>>,
}

pub(super) struct InventoryIds {
    pub(super) stable: HashSet<String>,
    pub(super) workshop: HashSet<String>,
}

struct SortedRows {
    query: String,
    filter: ModFilter,
    sort: ModSort,
    translations: Option<Rc<HashMap<String, String>>>,
    rows: Rc<Vec<ModEntry>>,
}

struct FilteredRows {
    filter: ModLibraryFilter,
    target: Option<Rc<IndexedPlayset>>,
    flags: Option<Rc<DerivedFlags>>,
    version: String,
    rows: Rc<Vec<ModEntry>>,
}

fn same_snapshot<T>(left: Option<&Rc<T>>, right: Option<&Rc<T>>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => Rc::ptr_eq(left, right),
        (None, None) => true,
        _ => false,
    }
}

impl AppView {
    pub(crate) fn release_mod_library_view_cache(&mut self) {
        *self.mod_library_cache.get_mut() = ModLibraryCache::default();
        self.search_suggests.remove("mod_library");
    }

    pub(crate) fn mod_inventory_changed(&mut self) {
        self.mod_inventory_revision += 1;
        *self.mod_library_cache.get_mut() = ModLibraryCache::default();
    }

    pub(super) fn modlib_inventory_ids(&self) -> Rc<InventoryIds> {
        self.mod_library_cache.borrow_mut().ids.get_or_insert_with(|| {
            Rc::new(InventoryIds {
                stable: self.mods.iter().map(mod_stable_key).collect(),
                workshop: self.mods.iter().filter_map(|entry| entry.workshop_id.clone()).collect(),
            })
        }).clone()
    }

    pub(crate) fn mod_library_rows(&self) -> Rc<Vec<ModEntry>> {
        let mut cache = self.mod_library_cache.borrow_mut();
        let query = self.mod_query.trim();
        let translations = (!query.is_empty() && translation_wanted(&self.settings))
            .then(mod_name_snapshot);
        if let Some(sorted) = cache.sorted.as_ref().filter(|sorted| {
            sorted.query == query && sorted.filter == self.mod_filter && sorted.sort == self.mod_sort
                && same_snapshot(sorted.translations.as_ref(), translations.as_ref())
        }) {
            sorted.rows.clone()
        } else {
            let rows = match translations.as_deref() {
                Some(names) => filtered_mods_with_translations(
                    &self.mods, query, self.mod_filter, self.mod_sort, names,
                ),
                None => self.filtered_mods(),
            };
            let rows = Rc::new(rows);
            cache.sorted = Some(SortedRows {
                query: query.to_owned(),
                filter: self.mod_filter,
                sort: self.mod_sort,
                translations,
                rows: rows.clone(),
            });
            cache.filtered = None;
            rows
        }
    }

    pub(super) fn modlib_rows(
        &self,
        game: &GameInstallation,
        filter: ModLibraryFilter,
        target: Option<&Rc<IndexedPlayset>>,
        flags: &Rc<DerivedFlags>,
    ) -> Rc<Vec<ModEntry>> {
        use ModLibraryFilter::*;

        let sorted = self.mod_library_rows();
        let mut cache = self.mod_library_cache.borrow_mut();
        if filter == All {
            return sorted;
        }

        let target = target.filter(|_| matches!(filter, Unassigned | InTarget | OutsideTarget));
        let flags_key = matches!(filter, MissingDependency | DuplicateInstall | RecentlyUpdated)
            .then_some(flags);
        let version = if filter == VersionMismatch { game.version.as_str() } else { "" };
        if let Some(cached) = cache.filtered.as_ref().filter(|cached| {
            cached.filter == filter && cached.version == version
                && same_snapshot(cached.target.as_ref(), target)
                && same_snapshot(cached.flags.as_ref(), flags_key)
        }) {
            return cached.rows.clone();
        }
        let rows = Rc::new(filter_rows(&sorted, filter, target.map(Rc::as_ref), flags, version));
        cache.filtered = Some(FilteredRows {
            filter,
            target: target.cloned(),
            flags: flags_key.cloned(),
            version: version.to_owned(),
            rows: rows.clone(),
        });
        rows
    }

    pub(super) fn modlib_search_suggest(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ListState<SuggestDelegate>> {
        let lang = self.lang;
        let has_repo = self.app_data.is_some();
        let mut cache = self.mod_library_cache.borrow_mut();
        if let Some((cached_lang, cached_repo, state)) = &cache.suggestions {
            if *cached_lang == lang && *cached_repo == has_repo {
                return state.clone();
            }
        }
        let mut items = Vec::new();
        for entry in &self.mods {
            items.push(SuggestItem::new(entry.name.clone(), pick(lang, "模组", "Mod")));
            items.extend(entry.tags.iter().map(|tag| tag.trim()).filter(|tag| !tag.is_empty()).map(|tag| {
                SuggestItem::new(tag, pick(lang, "标签", "Tag"))
            }));
        }
        let repo = self.app_data.as_ref().map(|data| data.repos().search_history.clone());
        let state = search_suggest_state(
            &self.search_suggests, "mod_library", &self.search, repo, items, lang, window, cx, None,
        );
        cache.suggestions = Some((lang, has_repo, state.clone()));
        state
    }
}
