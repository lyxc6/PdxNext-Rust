use super::cache::{build_curl_command, settings_for_cache_root};
use super::persistence::store_for_cache_root;
use crate::contracts::{AppError, AppResult, ErrorKind};
use crate::store::DocumentRepo;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::Path;

const ENDPOINT: &str = "https://translate.google.com/translate_a/t";
const BATCH_CHARS: usize = 350;
const MAX_BATCHES: usize = 4;

/// Translate public workshop text on demand using the configured target language.
pub fn translate_workshop_text(cache_root: &Path, text: &str) -> AppResult<String> {
    translate_workshop_text_while(cache_root, text, || true)
}

pub(crate) fn translate_workshop_text_while(
    cache_root: &Path,
    text: &str,
    is_current: impl Fn() -> bool,
) -> AppResult<String> {
    let cancelled = || AppError::new(ErrorKind::Conflict, "Workshop detail has changed");
    if !is_current() {
        return Err(cancelled());
    }
    let settings = settings_for_cache_root(cache_root);
    let translator = match settings.translation_engine.as_str() {
        "off" => return Err(AppError::unsupported("Translation is disabled")),
        "auto" | "google_free" => None,
        "openai" => Some(crate::settings::OpenAiTranslator::from_settings(&settings)?),
        _ => {
            return Err(AppError::unsupported(
                "The selected translation provider is unavailable in Workshop",
            ))
        }
    };
    if text.trim().is_empty() {
        return Ok(text.to_owned());
    }
    let language = crate::settings::resolve_target_language(
        &settings.translation_target_language,
        &settings.language,
    )
    .endpoint_code();
    // Same-language text is already the result. Only skip on an unambiguous
    // signal: a pure Han body for a Chinese target, or text with positive
    // English word evidence for English. Mixed Steam descriptions and other
    // pure-Latin languages still go to the engine so nothing is skipped by
    // letter shape alone.
    if source_is_target_language(text, language) {
        return Ok(text.to_owned());
    }
    let (excerpt, truncated) = translation_excerpt(text);
    let engine_key = if translator.is_some() {
        "openai"
    } else {
        "google-free"
    };
    let key = Sha256::digest(format!("{engine_key}\0{language}\0{truncated}\0{excerpt}"));
    let documents = store_for_cache_root(cache_root)
        .ok()
        .map(|store| store.repos().documents);
    let document_key = format!("workshop-translations/{key:x}.txt");
    if let Some(documents) = &documents {
        import_legacy_translations(documents, cache_root);
        if let Ok(Some(translated)) = documents.get(&document_key) {
            if !translated.trim().is_empty() {
                return Ok(translated);
            }
        }
    }

    let mut translated = String::new();
    let proxy = settings.effective_proxy();
    for part in split_text(excerpt) {
        if !is_current() {
            return Err(cancelled());
        }
        if part.trim().is_empty() {
            translated.push_str(part);
            continue;
        }
        let (lead, body, trail) = split_affixes(part);
        let translated_part = match translator.as_ref() {
            Some(translator) => translator.translate(
                body,
                if language == "zh-CN" {
                    "Simplified Chinese"
                } else {
                    "English"
                },
                proxy.as_deref(),
            )?,
            None => translate_part(body, language, proxy.as_deref())?,
        };
        translated.push_str(lead);
        translated.push_str(&translated_part);
        translated.push_str(trail);
    }
    if !is_current() {
        return Err(cancelled());
    }
    if truncated {
        translated.push_str("\n\n…");
    }
    if let Some(documents) = &documents {
        let _ = documents.put(&document_key, &translated);
    }
    Ok(translated)
}

const TRANSLATION_IMPORT_MARKER: &str = "workshop-translations-imported";

/// Import the old text files once. They stay on disk as a backup.
fn import_legacy_translations(documents: &DocumentRepo, cache_root: &Path) {
    if documents
        .get(TRANSLATION_IMPORT_MARKER)
        .ok()
        .flatten()
        .is_some()
    {
        return;
    }
    let directory = if cache_root.file_name().and_then(|name| name.to_str())
        == Some("workshop-cache")
    {
        cache_root.join("workshop-translations")
    } else if cache_root.join("workshop-cache").is_dir() {
        cache_root.join("workshop-cache").join("workshop-translations")
    } else {
        cache_root.join("workshop-translations")
    };
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return;
    };
    let mut imported = false;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if documents
            .put(&format!("workshop-translations/{name}"), &text)
            .is_ok()
        {
            imported = true;
        }
    }
    if imported {
        let _ = documents.put(
            TRANSLATION_IMPORT_MARKER,
            "{\"source\":\"workshop-translations\",\"mode\":\"one-time\"}",
        );
    }
}

/// Split a chunk into its leading whitespace, trimmed body and trailing
/// whitespace.
///
/// The offsets of the source text must never be applied to the translation:
/// a translated body is often shorter than the original, and slicing it with
/// the source offsets would run past the end of the string.
fn split_affixes(part: &str) -> (&str, &str, &str) {
    if part.trim().is_empty() {
        return (part, "", "");
    }
    let lead = part.len() - part.trim_start().len();
    let trail = part.len() - part.trim_end().len();
    (
        &part[..lead],
        &part[lead..part.len() - trail],
        &part[part.len() - trail..],
    )
}

/// Whether `text` is already written in the endpoint target language.
///
/// For a Chinese target, Han text without kana/hangul or Latin words is
/// already Chinese; mixed text is still sent. For English, ASCII letters
/// alone prove nothing: French "Bonjour le monde" and German "Guten Tag" are
/// also pure Latin. Only text containing a clear English function word is
/// treated as English. Anything uncertain goes to the engine, where an
/// English-to-English round trip returns the source and is dropped as
/// unchanged, so the cost of uncertainty is one request, never a skipped
/// translation of another language.
fn source_is_target_language(text: &str, target: &str) -> bool {
    let has_han = text.chars().any(|ch| {
        matches!(ch as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
    });
    let has_kana_or_hangul = text
        .chars()
        .any(|ch| matches!(ch as u32, 0x3040..=0x30FF | 0xAC00..=0xD7AF));
    match target {
        // Han text without kana/hangul or Latin words is already Chinese.
        "zh-CN" | "zh-TW" => {
            has_han && !has_kana_or_hangul && !text.chars().any(|ch| ch.is_ascii_alphabetic())
        }
        "en" => !has_han && !has_kana_or_hangul && looks_english(text),
        _ => false,
    }
}

/// Positive evidence for English: every letter is ASCII and at least one
/// distinctive English function word appears. A pure-Latin French, German or
/// Italian sentence without such a word returns false and is translated.
fn looks_english(text: &str) -> bool {
    if !text
        .chars()
        .filter(|ch| ch.is_alphabetic())
        .all(|ch| ch.is_ascii())
        || !text.chars().any(|ch| ch.is_ascii_alphabetic())
    {
        return false;
    }
    // Deliberately excludes words that are also common in other European
    // languages (a, an, but, her, in, on, or, was, will, the, this, that...).
    // A missed English sentence is only a redundant round-trip request; a
    // false positive silently skips a real translation.
    const ENGLISH_WORDS: &[&str] = &[
        "about", "are", "because", "been", "could", "does", "from", "into", "should",
        "than", "their", "them", "there", "these", "those", "through", "were", "which",
        "would",
    ];
    text.split(|ch: char| !ch.is_ascii_alphabetic())
        .map(str::to_ascii_lowercase)
        .any(|word| ENGLISH_WORDS.contains(&word.as_str()))
}

fn translation_excerpt(text: &str) -> (&str, bool) {
    let end: usize = split_text(text).take(MAX_BATCHES).map(str::len).sum();
    (&text[..end], end < text.len())
}

fn split_text(mut remaining: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if remaining.is_empty() {
            return None;
        }
        let end = remaining
            .char_indices()
            .nth(BATCH_CHARS)
            .map_or(remaining.len(), |(i, _)| {
                remaining[..i]
                    .rfind(char::is_whitespace)
                    .filter(|pos| *pos > i / 2)
                    .unwrap_or(i)
            });
        let (part, rest) = remaining.split_at(end);
        remaining = rest;
        Some(part)
    })
}

fn translate_part(part: &str, language: &str, proxy: Option<&str>) -> AppResult<String> {
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let output = build_curl_command(curl, ENDPOINT, Path::new("-"), "8", proxy)
        .args([
            "--get",
            "--data-urlencode",
            "client=dict-chrome-ex",
            "--data-urlencode",
            "sl=auto",
            "--data-urlencode",
            &format!("tl={language}"),
            "--data-urlencode",
            &format!("q={part}"),
            "--max-filesize",
            "65536",
        ])
        .output()
        .map_err(|error| AppError::io("Run the translation client", error))?;
    if !output.status.success() {
        return Err(AppError::new(
            ErrorKind::Network,
            "Translation service unavailable",
        ));
    }
    serde_json::from_slice::<Value>(&output.stdout)
        .ok()
        .and_then(|value| {
            value[0][0]
                .as_str()
                .or_else(|| value[0].as_str())
                .map(str::to_owned)
        })
        .filter(|translated| !translated.trim().is_empty())
        .ok_or_else(|| AppError::new(ErrorKind::InvalidData, "Translation response has no text"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translation_chunks_preserve_unicode_and_split_words_where_possible() {
        let original = "前置模组 Workshop description.\n".repeat(50);
        let chunks: Vec<_> = split_text(&original).collect();
        assert!(chunks.len() > 1);
        assert!(chunks
            .iter()
            .all(|part| part.chars().count() <= BATCH_CHARS));
        assert_eq!(chunks.concat(), original);
    }

    #[test]
    fn translation_excerpt_keeps_at_most_four_requests() {
        let original = "城市工坊描述。 ".repeat(10_000);
        let (excerpt, truncated) = translation_excerpt(&original);
        assert!(truncated);
        assert_eq!(split_text(excerpt).count(), MAX_BATCHES);
        assert!(excerpt.chars().count() <= BATCH_CHARS * MAX_BATCHES);
        assert_eq!(translation_excerpt("短介绍"), ("短介绍", false));
    }

    #[test]
    fn obsolete_detail_exits_before_using_translation_settings_or_network() {
        let error = translate_workshop_text_while(Path::new(""), "description", || false)
            .expect_err("stale detail");
        assert_eq!(error.kind, ErrorKind::Conflict);
    }

    #[test]
    fn same_language_text_is_skipped_without_losing_mixed_content() {
        assert!(source_is_target_language("城市工坊描述。", "zh-CN"));
        assert!(!source_is_target_language("都市伝説の物語", "zh-CN"));
        assert!(!source_is_target_language("Workshop", "zh-CN"));
        assert!(!source_is_target_language("工坊 Workshop 说明", "zh-CN"));
        assert!(source_is_target_language("These descriptions were updated.", "en"));
        assert!(source_is_target_language("These events were updated with the new version.", "en"));
        // Pure Latin letters do not identify English: French and German
        // sentences without English function words must still be sent.
        assert!(!source_is_target_language("Workshop description", "en"));
        assert!(!source_is_target_language("Bonjour le monde", "en"));
        assert!(!source_is_target_language("Le atelier est ouvert", "en"));
        assert!(!source_is_target_language("Guten Tag", "en"));
        assert!(!source_is_target_language("Das ist gut", "en"));
        assert!(!source_is_target_language("Das war was", "en"));
        assert!(!source_is_target_language("Il a un an", "en"));
        assert!(!source_is_target_language("Le but ordinaire", "en"));
        // English sentences still pass when they contain a distinctive word.
        assert!(source_is_target_language("These mods add provinces.", "en"));
        // A title without distinctive words is sent (safe), not skipped.
        assert!(!source_is_target_language("Princes of Darkness", "en"));
        assert!(!source_is_target_language("Déscription", "en"));
        assert!(!source_is_target_language("Описание", "en"));
        assert!(!source_is_target_language("工坊 Workshop", "en"));
        assert!(!source_is_target_language("工坊", "en"));
        assert!(!source_is_target_language("anything", "fr"));
    }

    #[test]
    fn affixes_keep_the_layout_without_reusing_source_offsets() {
        let (lead, body, trail) = split_affixes("  hello world  ");
        assert_eq!(lead, "  ");
        assert_eq!(body, "hello world");
        assert_eq!(trail, "  ");

        // A blank chunk keeps its own text and contributes no body.
        let (lead, body, trail) = split_affixes("\n  ");
        assert_eq!(lead, "\n  ");
        assert_eq!(body, "");
        assert_eq!(trail, "");
    }
}
