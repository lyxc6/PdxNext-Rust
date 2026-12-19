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
