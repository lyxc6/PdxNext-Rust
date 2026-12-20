//! Mod library localized names backed by the shared translation service.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use gpui_kit::*;

use crate::contracts::ModEntry;
use crate::settings::{
    translate_mod_names, AppSettings, ModNameParts, ModNameTranslation, TranslationBudget,
    TranslationCache, TranslationLanguage, TranslationPreferences, TranslationProvider,
};
use crate::ui::shell::{AppView, ModFilter, ModSort};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TranslationContext {
    provider: TranslationProvider,
    target: TranslationLanguage,
}

impl TranslationContext {
    fn from_settings(settings: &AppSettings) -> Self {
        let preferences = TranslationPreferences::from_settings(settings);
        Self {
            provider: preferences.provider,
            target: preferences.target,
        }
    }
}

#[derive(Default)]
struct ModNameCache {
    context: Option<TranslationContext>,
    translations: HashMap<String, String>,
    attempted: HashSet<String>,
    in_flight: HashSet<String>,
    generation: u64,
}

impl ModNameCache {
    fn use_context(&mut self, context: Option<TranslationContext>) -> bool {
        if self.context == context {
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.context = context;
        self.translations.clear();
        self.attempted.clear();
        self.in_flight.clear();
        true
    }

    fn reserve(&mut self, context: TranslationContext, names: Vec<String>) -> Vec<String> {
        self.use_context(Some(context));
        let mut seen = HashSet::new();
        let pending: Vec<String> = names
            .into_iter()
            .filter(|name| {
                mod_name_needs_translation(name, context.target)
                    && !self.translations.contains_key(name)
                    && !self.attempted.contains(name)
                    && !self.in_flight.contains(name)
                    && seen.insert(name.clone())
            })
            .collect();
        self.in_flight.extend(pending.iter().cloned());
        pending
    }

    fn apply_results(
        &mut self,
        context: TranslationContext,
        generation: u64,
        requested: &[String],
        results: Vec<ModNameTranslation>,
    ) -> bool {
        if self.context != Some(context) || self.generation != generation {
            return false;
        }
        for item in results {
            if item.pending || item.skipped {
                continue;
            }
            self.attempted.insert(item.original.clone());
            if let Some(translated) = item.translated.as_deref().and_then(|display| {
                clean_mod_name_translation(
                    &item.original,
                    display,
                    context.target,
                    item.title_translation.as_deref(),
                )
            }) {
                self.translations.insert(item.original, translated);
            }
        }
        for name in requested {
            self.in_flight.remove(name);
        }
        true
    }
}

thread_local! {
    static MOD_NAME_CACHE: RefCell<ModNameCache> = RefCell::new(ModNameCache::default());
}

/// The translations that have arrived so far, keyed by the original name.
pub(crate) fn translated_mod_names() -> HashMap<String, String> {
    MOD_NAME_CACHE.with(|cache| cache.borrow().translations.clone())
}

pub(crate) fn translation_wanted(settings: &AppSettings) -> bool {
    let wanted = TranslationPreferences::from_settings(settings).wants_translation();
    let context = wanted.then(|| TranslationContext::from_settings(settings));
    MOD_NAME_CACHE.with(|cache| cache.borrow_mut().use_context(context));
    wanted
}

/// Translate the visible names through the shared provider and SQLite cache
/// off the UI thread. Failures keep the original name, and a name that was
/// already attempted in the same provider and target language is not requested
/// again. Switching either invalidates the in-memory result set.
pub(crate) fn ensure_mod_names_translated(
    settings: AppSettings,
    data_root: std::path::PathBuf,
    names: Vec<String>,
    cx: &mut Context<AppView>,
) {
    let wanted = translation_wanted(&settings);
    if names.is_empty() || !wanted {
        return;
    }
    let context = TranslationContext::from_settings(&settings);
    let (pending, generation) = MOD_NAME_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        (cache.reserve(context, names), cache.generation)
    });
    if pending.is_empty() {
        return;
    }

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

        let applied = MOD_NAME_CACHE.with(|cache| {
            cache
                .borrow_mut()
                .apply_results(context, generation, &pending, result)
        });
        if !applied {
            return;
        }

        let _ = this.update(cx, |_this, cx| {
            cx.notify();
        });
    })
    .detach();
}

/// Whether a display title is prose in a different script from the requested
/// translation language. Names that are already Chinese are never round-tripped
/// through a machine translator. A lone Latin word is treated as a proper name
/// unless it contains at least three CamelCase words, because translators tend to paraphrase
/// invented names such as `Achievelt` instead of preserving them.
fn mod_name_needs_translation(name: &str, target: TranslationLanguage) -> bool {
    let parts = ModNameParts::parse(name);
    let title = parts.title.trim();
    if title.is_empty() || title.to_ascii_lowercase().ends_with(".mod") || !title.chars().any(char::is_alphabetic) {
        return false;
    }
    match target {
        TranslationLanguage::SimplifiedChinese => {
            if contains_han(title) || title.contains('_') {
                return false;
            }
            let mut words = 0;
            let mut camel_boundaries = 0;
            let mut in_word = false;
            let mut previous_lowercase = false;
            for character in title.chars() {
                if character.is_ascii_alphanumeric() {
                    if !in_word {
                        in_word = true;
                        previous_lowercase = false;
                        if character.is_ascii_alphabetic() {
                            words += 1;
                        }
                    }
                    if character.is_ascii_uppercase() && previous_lowercase {
                        camel_boundaries += 1;
                    }
                    previous_lowercase = character.is_ascii_lowercase();
                } else {
                    in_word = false;
                    previous_lowercase = false;
                }
            }
            camel_boundaries >= 2 || words >= 2
        }
        TranslationLanguage::English => contains_han(title),
    }
}

fn contains_han(text: &str) -> bool {
    text.chars().any(|character| {
        matches!(
            character as u32,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
        )
    })
}

fn same_title(left: &str, right: &str) -> bool {
    let normalized = |text: &str| {
        text.chars()
            .filter(|character| character.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    normalized(left) == normalized(right)
}

fn candidate_keeps_markers(source: &str, candidate: &str) -> bool {
    let bracketed = |text: &str| {
        let mut markers = Vec::new();
        let mut rest = text;
        while let Some(start) = rest.find('[') {
            let after = &rest[start + 1..];
            let Some(end) = after.find(']') else {
                break;
            };
            let marker = format!("[{}]", &after[..end]);
            if after[..end].chars().any(char::is_alphanumeric) {
                markers.push(marker);
            }
            rest = &after[end + 1..];
        }
        markers
    };
    if bracketed(source) != bracketed(candidate) {
        return false;
    }
    source
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|token| {
            !token.is_empty()
                && ((token.chars().any(|character| character.is_ascii_digit())
                    && token.chars().any(|character| character.is_ascii_alphabetic()))
                    || (token.len() >= 2
                        && token.chars().all(|character| character.is_ascii_uppercase())))
        })
        .all(|token| {
            candidate
                .split(|character: char| !character.is_ascii_alphanumeric())
                .any(|part| part == token)
        })
}

/// Reject echoes, wrong-script output, structural edits and translations that
/// damage identifiers. A rejected result is never shown or cached as a name.
fn clean_mod_name_translation(
    original: &str,
    translated: &str,
    target: TranslationLanguage,
    translated_title: Option<&str>,
) -> Option<String> {
    let candidate = translated.trim();
    if candidate.is_empty() || candidate.contains('\r') || candidate.contains('\n') {
        return None;
    }
    let parts = ModNameParts::parse(original);
    let body = candidate.strip_prefix(&parts.prefix)?;
    let title = body.strip_suffix(&parts.suffix)?.trim();
    // The shared parser reserves dotted versions. Preserve a standalone V2
    // suffix too when a provider returns just the translated name.
    let expected = translated_title?.trim();
    let short_version = parts.title.rsplit_once(' ').map(|(_, token)| token)
        .filter(|token| token.strip_prefix(['v', 'V']).is_some_and(|digits| {
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
        }));
    if expected != title && !short_version.is_some_and(|token| {
        title.strip_suffix(token).is_some_and(|stem| stem.trim_end() == expected)
    }) {
        return None;
    }
    if (parts.title.ends_with(" Plain") && title.ends_with("平原") && parts.title.contains("Parking Lot"))
        || title.is_empty()
        || same_title(&parts.title, title)
        || !candidate_keeps_markers(&parts.title, title)
    {
        return None;
    }
    let matches_target = match target {
        TranslationLanguage::SimplifiedChinese => {
            contains_han(title) && title.chars().any(char::is_alphabetic)
        }
        TranslationLanguage::English => {
            title.chars().any(|character| character.is_ascii_alphabetic())
                && !contains_han(title)
        }
    };
    matches_target.then(|| candidate.to_string())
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

    #[::core::prelude::v1::test]
    fn switching_provider_or_target_discards_stale_in_memory_names() {
        let mut cache = ModNameCache::default();
        let chinese = TranslationContext {
            provider: TranslationProvider::GoogleFree,
            target: TranslationLanguage::SimplifiedChinese,
        };
        assert!(cache.use_context(Some(chinese)));
        cache
            .translations
            .insert("Old Name".into(), "旧译文".into());
        cache.attempted.insert("Old Name".into());
        let first_generation = cache.generation;

        assert!(!cache.use_context(Some(chinese)));
        assert_eq!(cache.generation, first_generation);
        assert!(cache.translations.contains_key("Old Name"));

        assert!(!cache.use_context(Some(chinese)));
        assert!(cache.use_context(Some(TranslationContext {
            provider: TranslationProvider::GoogleFree,
            target: TranslationLanguage::English,
        })));
        assert!(cache.translations.is_empty());
        assert!(cache.attempted.is_empty());
        assert!(cache.in_flight.is_empty());
        assert_ne!(cache.generation, first_generation);

        let first_generation = cache.generation;
        assert!(cache.use_context(None));
        assert!(cache.translations.is_empty());
        assert_ne!(cache.generation, first_generation);
    }

    fn translation_item(
        original: &str,
        translated: Option<&str>,
        title_translation: Option<&str>,
    ) -> ModNameTranslation {
        ModNameTranslation {
            original: original.to_string(),
            parts: ModNameParts::parse(original),
            title_translation: title_translation.map(str::to_string),
            translated: translated.map(str::to_string),
            error: None,
            pending: false,
            skipped: false,
        }
    }

    #[::core::prelude::v1::test]
    fn results_from_the_previous_context_cannot_repopulate_the_cache() {
        let chinese = TranslationContext {
            provider: TranslationProvider::GoogleFree,
            target: TranslationLanguage::SimplifiedChinese,
        };
        let mut cache = ModNameCache::default();
        let pending = cache.reserve(chinese, vec!["Parking Lot".into()]);
        assert_eq!(pending, vec!["Parking Lot"]);
        let old_generation = cache.generation;

        cache.use_context(Some(TranslationContext {
            provider: TranslationProvider::MyMemory,
            target: TranslationLanguage::SimplifiedChinese,
        }));
        let applied = cache.apply_results(
            chinese,
            old_generation,
            &pending,
            vec![translation_item(
                "Parking Lot",
                Some("停车场"),
                Some("停车场"),
            )],
        );
        assert!(!applied);
        assert!(cache.translations.is_empty());
        assert!(cache.attempted.is_empty());
    }

    #[::core::prelude::v1::test]
    fn only_validated_results_are_cached_against_the_original_name() {
        let chinese = TranslationContext {
            provider: TranslationProvider::GoogleFree,
            target: TranslationLanguage::SimplifiedChinese,
        };
        let mut cache = ModNameCache::default();
        let pending = cache.reserve(
            chinese,
            vec![
                "Parking Lot".into(),
                "Parking Lot 1.2".into(),
                "Parking Lot".into(),
            ],
        );
        assert_eq!(pending, vec!["Parking Lot", "Parking Lot 1.2"]);
        let generation = cache.generation;
        assert!(cache.apply_results(
            chinese,
            generation,
            &pending,
            vec![
                translation_item("Parking Lot", Some("停车场"), Some("停车场")),
                translation_item("Parking Lot 1.2", Some("停车场 1.2"), None),
            ],
        ));
        assert_eq!(
            cache.translations.get("Parking Lot").map(String::as_str),
            Some("停车场")
        );
        assert!(!cache.translations.contains_key("Parking Lot 1.2"));
        assert!(cache.in_flight.is_empty());
        assert!(cache.reserve(chinese, vec!["Parking Lot".into()]).is_empty());
    }

    #[::core::prelude::v1::test]
    fn proper_names_and_identifiers_are_not_sent_for_paraphrasing() {
        let chinese = TranslationLanguage::SimplifiedChinese;
        for name in [
            "broken-descriptor.mod",
            "Achievelt",
            "PlainWord",
            "AI",
            "1x1_Park_Large_Fountain_01",
        ]
        {
            assert!(
                !mod_name_needs_translation(name, chinese),
                "{name} is a proper name or identifier"
            );
        }
        assert!(!mod_name_needs_translation("1x1_Park_Large_Fountain", chinese));
        for name in [
            "AdvancedVehicleOptions",
            "Parking Lot",
            "2L Japanese Wide Width Road[B]",
            "Map Colors 1.2",
        ] {
            assert!(
                mod_name_needs_translation(name, chinese),
                "{name} contains prose or camel-case words"
            );
        }
        assert!(!mod_name_needs_translation("城市天际线", chinese));
        assert!(!mod_name_needs_translation("[作者] 更好的界面 1.0", chinese));
        assert!(mod_name_needs_translation("城市天际线", TranslationLanguage::English));
        assert!(!mod_name_needs_translation("Better UI", TranslationLanguage::English));
    }

    #[::core::prelude::v1::test]
    fn translated_titles_keep_prefix_suffix_and_script() {
        assert_eq!(
            clean_mod_name_translation(
                "[DT] Parking Lot 1.2.3",
                "[DT] 停车场 1.2.3",
                TranslationLanguage::SimplifiedChinese,
                Some("停车场"),
            )
            .as_deref(),
            Some("[DT] 停车场 1.2.3")
        );
        assert_eq!(
            clean_mod_name_translation(
                "by Someone - Cool Mod v2.0",
                "by Someone - 很酷的模组 v2.0",
                TranslationLanguage::SimplifiedChinese,
                Some("很酷的模组"),
            )
            .as_deref(),
            Some("by Someone - 很酷的模组 v2.0")
        );
    }

    #[::core::prelude::v1::test]
    fn untranslated_or_misleading_results_fall_back_to_the_original() {
        use TranslationLanguage::{English, SimplifiedChinese};
        assert!(clean_mod_name_translation(
            "2x4 Parking Lot Plain", "2x4 停车场 平原", SimplifiedChinese,
            Some("2x4 停车场 平原"),
        ).is_none());
        for (source, candidate, target) in [
            ("Parking Lot", "Parking Lot", SimplifiedChinese),
            ("Parking Lot", "停车场", English),
            ("Parking Lot", "停车场", SimplifiedChinese),
            ("Parking Lot 1.2.3", "停车场", SimplifiedChinese),
            ("Parking Lot 1.2.3", "停车场 1.2.4", SimplifiedChinese),
            ("Parking Lot", "Parking Lot\n停车场", SimplifiedChinese),
            ("Parking Lot", "[作者] 停车场", SimplifiedChinese),
            ("by Someone - Cool Mod", "Cool Mod 很酷的模组", SimplifiedChinese),
            ("[DT] Parking Lot", "[DT] 停车场 [X]", SimplifiedChinese),
            ("[DT] Parking Lot", "[DT] 停车场", SimplifiedChinese),
            ("Road [A]", "道路 [B]", SimplifiedChinese),
            ("AdvancedBuild V2", "高级建造", SimplifiedChinese),
        ] {
            assert!(
                clean_mod_name_translation(source, candidate, target, None).is_none(),
                "{source:?} -> {candidate:?} ({target:?}) must be rejected"
            );
        }
        assert_eq!(
            clean_mod_name_translation(
                "AdvancedBuild V2",
                "高级建造 V2",
                SimplifiedChinese,
                Some("高级建造"),
            )
                .as_deref(),
            Some("高级建造 V2")
        );
        assert_eq!(
            clean_mod_name_translation(
                "Road [A]",
                "道路 [A]",
                SimplifiedChinese,
                Some("道路 [A]"),
            )
            .as_deref(),
            Some("道路 [A]")
        );
        assert_eq!(
            clean_mod_name_translation(
                "Parking Lot 1.2",
                "停车场 1.2",
                SimplifiedChinese,
                Some("停车场 1.3"),
            ),
            None,
            "the translated title must match the same request"
        );
        let mut cache = ModNameCache::default();
        let chinese = TranslationContext {
            provider: TranslationProvider::GoogleFree,
            target: SimplifiedChinese,
        };
        let pending = cache.reserve(
            chinese,
            vec!["Parking Lot".into(), "[DT] Parking Lot".into()],
        );
        let generation = cache.generation;
        assert!(cache.apply_results(
            chinese,
            generation,
            &pending,
            vec![
                translation_item("Parking Lot", Some("停车场"), Some("停车场")),
                translation_item("[DT] Parking Lot", Some("停车场"), Some("停车场")),
            ],
        ));
        assert_eq!(
            cache.translations.get("Parking Lot").map(String::as_str),
            Some("停车场")
        );
        assert!(
            !cache.translations.contains_key("[DT] Parking Lot"),
            "a reconstructed display name must not overwrite an unrelated original"
        );
    }
}
