//! Mod library localized names backed by the shared translation service.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use gpui_kit::*;

use crate::contracts::ModEntry;
use crate::settings::{
    translate_mod_names, AppSettings, TranslationBudget, TranslationCache,
    TranslationPreferences,
};
use crate::ui::shell::{AppView, ModFilter, ModSort};

thread_local! {
    static MOD_NAME_TRANSLATIONS: RefCell<HashMap<String, String>> =
        RefCell::new(HashMap::new());
    static MOD_NAME_ATTEMPTED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static MOD_NAME_IN_FLIGHT: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// The translations that have arrived so far, keyed by the original name.
pub(crate) fn translated_mod_names() -> HashMap<String, String> {
    MOD_NAME_TRANSLATIONS.with(|cache| cache.borrow().clone())
}

pub(crate) fn translation_wanted(settings: &AppSettings) -> bool {
    TranslationPreferences::from_settings(settings).wants_translation()
}

/// Translate the visible names through the shared provider and SQLite cache
/// off the UI thread. Failures keep the original name, and a name that was
/// already attempted is not requested again this session.
pub(crate) fn ensure_mod_names_translated(
    settings: AppSettings,
    data_root: std::path::PathBuf,
    names: Vec<String>,
    cx: &mut Context<AppView>,
) {
    if names.is_empty() || !translation_wanted(&settings) {
        return;
    }
    let pending: Vec<String> = {
        let translated = MOD_NAME_TRANSLATIONS.with(|cache| cache.borrow().clone());
        let attempted = MOD_NAME_ATTEMPTED.with(|seen| seen.borrow().clone());
        let in_flight = MOD_NAME_IN_FLIGHT.with(|seen| seen.borrow().clone());
        names
            .into_iter()
            .filter(|name| {
                !translated.contains_key(name)
                    && !attempted.contains(name)
                    && !in_flight.contains(name)
            })
            .collect()
    };
    if pending.is_empty() {
        return;
    }
    MOD_NAME_IN_FLIGHT.with(|in_flight| {
        let mut in_flight = in_flight.borrow_mut();
        for name in &pending {
            in_flight.insert(name.clone());
        }
    });

    cx.spawn(async move |this, cx| {
        let requested = pending.clone();
        let result = cx
            .background_executor()
            .spawn(async move {
                let cache = TranslationCache::open(&data_root).ok().flatten();
                translate_mod_names(
                    &settings,
                    &requested,
                    TranslationBudget::default(),
                    cache.as_ref(),
                )
            })
            .await;

        let mut translated_pairs = Vec::new();
        let mut attempted = Vec::new();
        for item in result {
            if item.pending || item.skipped {
                continue;
            }
            attempted.push(item.original.clone());
            if let Some(translated) = item.translated {
                if translated != item.original {
                    translated_pairs.push((item.original, translated));
                }
            }
        }

        MOD_NAME_TRANSLATIONS.with(|cache| {
            let mut cache = cache.borrow_mut();
            for (original, translated) in &translated_pairs {
                cache.insert(original.clone(), translated.clone());
            }
        });
        MOD_NAME_ATTEMPTED.with(|seen| {
            let mut seen = seen.borrow_mut();
            for name in &attempted {
                seen.insert(name.clone());
            }
        });
        MOD_NAME_IN_FLIGHT.with(|in_flight| {
            let mut in_flight = in_flight.borrow_mut();
            for name in &pending {
                in_flight.remove(name);
            }
        });

        let _ = this.update(cx, |_this, cx| {
            cx.notify();
        });
    })
    .detach();
}

/// The visible Mod rows for the current query, filter and sort.
///
/// With translation enabled and a non-empty query this uses the bilingual
/// matcher (translated names included) so keyboard selection, detail
/// visibility and the list itself all work on the same row set. Without a
/// query or with translation off it is the shell's own `filtered_mods`.
impl AppView {
    pub(crate) fn mod_library_rows(&self) -> Vec<ModEntry> {
        if self.mod_query.trim().is_empty() || !translation_wanted(&self.settings) {
            return self.filtered_mods();
        }
        let translations = translated_mod_names();
        filtered_mods_with_translations(
            &self.mods,
            &self.mod_query,
            self.mod_filter,
            self.mod_sort,
            &translations,
        )
    }

}
/// Search and filter the same rows the shell would, plus the translated
/// names, so a Chinese keyword matches an English source name.
pub(crate) fn filtered_mods_with_translations(
    mods: &[ModEntry],
    query: &str,
    filter: ModFilter,
    sort: ModSort,
    translations: &HashMap<String, String>,
) -> Vec<ModEntry> {
    let query = query.trim().to_lowercase();
    let mut rows: Vec<ModEntry> = mods
        .iter()
        .filter(|entry| match filter {
            ModFilter::All => true,
            ModFilter::Enabled => entry.enabled,
            ModFilter::Disabled => !entry.enabled,
        })
        .filter(|entry| {
            query.is_empty()
                || entry.name.to_lowercase().contains(&query)
                || translations
                    .get(&entry.name)
                    .is_some_and(|translated| translated.to_lowercase().contains(&query))
                || entry.id.to_lowercase().contains(&query)
                || entry.source.label_zh().contains(&query)
                || match entry.source {
                    crate::contracts::ModSource::Local => "local",
                    crate::contracts::ModSource::Workshop => "workshop",
                    crate::contracts::ModSource::Registered => "registered",
                    crate::contracts::ModSource::BuiltIn => "built in",
                }
                .contains(&query)
                || entry.version.to_lowercase().contains(&query)
                || entry.supported_version.to_lowercase().contains(&query)
                || entry
                    .workshop_id
                    .as_deref()
                    .is_some_and(|id| id.to_lowercase().contains(&query))
                || entry
                    .tags
                    .iter()
                    .any(|tag| tag.to_lowercase().contains(&query))
        })
        .cloned()
        .collect();
    match sort {
        ModSort::NameAsc => rows.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.id.cmp(&right.id))
        }),
        ModSort::EnabledFirst => rows.sort_by(|left, right| {
            right
                .enabled
                .cmp(&left.enabled)
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
                .then_with(|| left.id.cmp(&right.id))
        }),
        ModSort::SizeDesc => rows.sort_by(|left, right| {
            right
                .size_bytes
                .cmp(&left.size_bytes)
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
                .then_with(|| left.id.cmp(&right.id))
        }),
    }
    rows
}

#[cfg(test)]
mod mod_row_search_tests {
    use super::*;
    use crate::contracts::{ModEntry, ModSource};
    use std::collections::HashMap;

    fn entry(id: &str, name: &str, enabled: bool) -> ModEntry {
        ModEntry {
            id: id.to_string(),
            game_id: "ck3".to_string(),
            name: name.to_string(),
            version: "1.0".to_string(),
            supported_version: "1.0".to_string(),
            path: None,
            archive_path: None,
            thumbnail_path: None,
            size_bytes: 0,
            workshop_id: None,
            source: ModSource::Local,
            description: String::new(),
            tags: Vec::new(),
            enabled,
            in_playset: false,
            unregistered: false,
            warning: None,
        }
    }

    fn sample() -> Vec<ModEntry> {
        vec![
            entry("a", "[DT] Recruit Local", true),
            entry("b", "Better AI", false),
            entry("c", "Map Colors", true),
        ]
    }

    #[::core::prelude::v1::test]
    fn a_chinese_query_matches_the_translated_english_name() {
        let rows = sample();
        let mut translations = HashMap::new();
        translations.insert("[DT] Recruit Local".to_string(), "征募本地".to_string());
        let hits = filtered_mods_with_translations(
            &rows,
            "征募",
            crate::ui::shell::ModFilter::All,
            crate::ui::shell::ModSort::NameAsc,
            &translations,
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "a");
    }

    #[::core::prelude::v1::test]
    fn an_english_or_original_query_still_matches_with_translations_present() {
        let rows = sample();
        let mut translations = HashMap::new();
        translations.insert("[DT] Recruit Local".to_string(), "征募本地".to_string());
        let by_original = filtered_mods_with_translations(
            &rows,
            "recruit",
            crate::ui::shell::ModFilter::All,
            crate::ui::shell::ModSort::NameAsc,
            &translations,
        );
        assert_eq!(by_original.len(), 1);
        assert_eq!(by_original[0].id, "a");
    }

    #[::core::prelude::v1::test]
    fn a_translation_only_match_respects_the_enabled_filter() {
        let rows = sample();
        let mut translations = HashMap::new();
        translations.insert("[DT] Recruit Local".to_string(), "征募本地".to_string());
        let enabled_hits = filtered_mods_with_translations(
            &rows,
            "征募",
            crate::ui::shell::ModFilter::Enabled,
            crate::ui::shell::ModSort::NameAsc,
            &translations,
        );
        assert_eq!(enabled_hits.len(), 1);
        let disabled_hits = filtered_mods_with_translations(
            &rows,
            "征募",
            crate::ui::shell::ModFilter::Disabled,
            crate::ui::shell::ModSort::NameAsc,
            &translations,
        );
        assert!(disabled_hits.is_empty());
    }

    #[::core::prelude::v1::test]
    fn an_untranslated_query_without_hits_is_the_category_empty_state() {
        let rows = sample();
        let translations = HashMap::new();
        let hits = filtered_mods_with_translations(
            &rows,
            "no-such-mod",
            crate::ui::shell::ModFilter::All,
            crate::ui::shell::ModSort::NameAsc,
            &translations,
        );
        assert!(hits.is_empty());
        let enabled = filtered_mods_with_translations(
            &rows,
            "",
            crate::ui::shell::ModFilter::Enabled,
            crate::ui::shell::ModSort::NameAsc,
            &translations,
        );
        assert_eq!(enabled.len(), 2, "an empty query keeps every enabled row");
    }
}
