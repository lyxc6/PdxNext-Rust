//! Shared content translation for Workshop, achievements, mods and DLC.
//!
//! The service resolves the provider and target language from the persisted
//! settings, protects placeholders, and caches finished translations in the
//! unified SQLite store keyed by provider, language and the source hash.
//!
//! Every function in this module performs network or database IO
//! synchronously. Callers must run it on a background executor, never during
//! render or inside a UI click handler.

use crate::contracts::{AppError, AppResult, ErrorKind};
use crate::settings::{AppSettings, OpenAiTranslator};
use crate::store::{repo::DocumentRepo, BoundedCache, Store};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Weak};

/// Prefix of every translation cache document in `app_state`.
pub const CACHE_KEY_PREFIX: &str = "translation-cache:";

/// Google's public web endpoint used by the no-key provider.
const GOOGLE_ENDPOINT: &str = "https://translate.google.com/translate_a/t";
/// MyMemory's public endpoint used by the no-key provider.
const MYMEMORY_ENDPOINT: &str = "https://api.mymemory.translated.net/get";

/// Longest chunk sent to one provider request.
const MAX_CHUNK_CHARS: usize = 450;
/// Most chunks translated from one source text; longer input is truncated.
const MAX_CHUNKS: usize = 8;

/// Version of one stored cache entry.
const CACHE_VERSION: u32 = 1;

/// A translation backend that needs no GPT model.
///
/// `OpenAiCompatible` is the user's own OpenAI-shaped endpoint (a local or
/// third-party model). It has no default model: the user must configure one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TranslationProvider {
    GoogleFree,
    MyMemory,
    OpenAiCompatible,
    Off,
}

impl TranslationProvider {
    /// Parse the persisted engine value, mapping legacy names onto a provider.
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "off" | "disabled" | "none" => Self::Off,
            "mymemory" => Self::MyMemory,
            "openai" | "custom" | "openai_compatible" => Self::OpenAiCompatible,
            _ => Self::GoogleFree,
        }
    }

    /// Stable identifier used in the cache key.
    pub fn key(self) -> &'static str {
        match self {
            Self::GoogleFree => "google-free",
            Self::MyMemory => "mymemory",
            Self::OpenAiCompatible => "openai-compatible",
            Self::Off => "off",
        }
    }

    /// Whether the provider can run without user credentials.
    pub fn needs_no_key(self) -> bool {
        matches!(self, Self::GoogleFree | Self::MyMemory)
    }
}

/// The content language a translation targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TranslationLanguage {
    SimplifiedChinese,
    English,
}

impl TranslationLanguage {
    /// Canonical persisted code.
    pub fn code(self) -> &'static str {
        match self {
            Self::SimplifiedChinese => "zh-CN",
            Self::English => "en-US",
        }
    }

    /// Code accepted by the public translation endpoints.
    pub fn endpoint_code(self) -> &'static str {
        match self {
            Self::SimplifiedChinese => "zh-CN",
            Self::English => "en",
        }
    }

    /// Language name given to an OpenAI-shaped model.
    pub fn prompt_name(self) -> &'static str {
        match self {
            Self::SimplifiedChinese => "Simplified Chinese",
            Self::English => "English",
        }
    }

    /// Label shown in the interface.
    pub fn label(self) -> &'static str {
        match self {
            Self::SimplifiedChinese => "中文",
            Self::English => "English",
        }
    }

    /// Parse a persisted or interface language value.
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim().to_ascii_lowercase();
        if value.starts_with("zh") {
            Some(Self::SimplifiedChinese)
        } else if value.starts_with("en") {
            Some(Self::English)
        } else {
            None
        }
    }
}

/// Resolve the target language: an explicit choice wins, otherwise the
/// interface language decides.
pub fn resolve_target_language(setting: &str, interface_language: &str) -> TranslationLanguage {
    TranslationLanguage::parse(setting)
        .or_else(|| TranslationLanguage::parse(interface_language))
        .unwrap_or(TranslationLanguage::SimplifiedChinese)
}

/// Normalize the persisted target language. An empty value follows the
/// interface language.
pub fn normalize_target_language(value: &str) -> String {
    match TranslationLanguage::parse(value) {
        Some(language) => language.code().to_string(),
        None => String::new(),
    }
}

/// How translated content is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TranslationDisplay {
    /// Original first, translation directly below it.
    #[default]
    Bilingual,
    /// Original only; no translation is requested.
    Original,
}

impl TranslationDisplay {
    /// Parse the persisted value; unknown values keep the bilingual default.
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "original" | "source" => Self::Original,
            _ => Self::Bilingual,
        }
    }

    /// Persisted key.
    pub fn key(self) -> &'static str {
        match self {
            Self::Bilingual => "bilingual",
            Self::Original => "original",
        }
    }

    /// Whether a translation should be shown.
    pub fn shows_translation(self) -> bool {
        matches!(self, Self::Bilingual)
    }
}

/// Everything one translation call needs, resolved once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TranslationPreferences {
    /// Whether content is shown translated. False keeps the original text.
    pub show_translation: bool,
    /// Whether a translation is shown under the original or skipped.
    pub display: TranslationDisplay,
    pub provider: TranslationProvider,
    pub target: TranslationLanguage,
}

impl TranslationPreferences {
    /// Resolve from the persisted settings.
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            show_translation: settings.translation_engine != "off",
            display: TranslationDisplay::parse(&settings.translation_display),
            provider: TranslationProvider::parse(&settings.translation_engine),
            target: resolve_target_language(
                &settings.translation_target_language,
                &settings.language,
            ),
        }
    }

    /// Flip between the translated and original views.
    pub fn toggled(self) -> Self {
        Self {
            show_translation: !self.show_translation,
            ..self
        }
    }

    /// Whether a translation should be requested and shown at all.
    pub fn wants_translation(self) -> bool {
        self.show_translation
            && self.display.shows_translation()
            && self.provider != TranslationProvider::Off
    }
}

/// Result of one on-demand translation.
///
/// `text` is always safe to display: on any failure it is the original text
/// and `error` explains why the translation was skipped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationOutcome {
    pub text: String,
    pub translated: bool,
    pub truncated: bool,
    pub error: Option<String>,
}

impl TranslationOutcome {
    /// The untouched source text.
    pub fn original(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            translated: false,
            truncated: false,
            error: None,
        }
    }

    /// Whether the caller received the source text because translation
    /// failed.
    pub fn failed(&self) -> bool {
        self.error.is_some()
    }
}

/// Translate `text` with the settings' provider and target language.
pub fn translate_content(
    settings: &AppSettings,
    text: &str,
    cache: Option<&TranslationCache>,
) -> TranslationOutcome {
    translate_content_with(settings, text, TranslationPreferences::from_settings(settings), cache)
}

/// Translate `text` with explicit preferences.
///
/// When `preferences.show_translation` is false, the provider is off, or the
/// request fails, the original text comes back unchanged.
pub fn translate_content_with(
    settings: &AppSettings,
    text: &str,
    preferences: TranslationPreferences,
    cache: Option<&TranslationCache>,
) -> TranslationOutcome {
    if text.trim().is_empty() {
        return TranslationOutcome::original(text);
    }
    if !preferences.wants_translation() {
        return TranslationOutcome::original(text);
    }

    if let Some(cache) = cache {
        match cache.get(preferences.provider, preferences.target, text) {
            Ok(Some(translated)) => {
                return TranslationOutcome {
                    text: translated,
                    translated: true,
                    truncated: false,
                    error: None,
                }
            }
            Ok(None) | Err(_) => {
                // A cache failure never blocks a translation.
            }
        }
    }

    match translate_text(settings, preferences.provider, preferences.target, text) {
        Ok((translated, truncated)) => {
            if translated.trim() == text.trim() {
                // The provider echoed the source: treat it as "not translated".
                return TranslationOutcome::original(text);
            }
            if let Some(cache) = cache {
                let _ = cache.put(preferences.provider, preferences.target, text, &translated);
            }
            TranslationOutcome {
                text: translated,
                translated: true,
                truncated,
                error: None,
            }
        }
        Err(error) => TranslationOutcome {
            text: text.to_string(),
            translated: false,
            truncated: false,
            error: Some(error.to_string()),
        },
    }
}

/// Provider requests one bilingual call starts by default.
pub const MAX_REQUESTS_PER_CALL: usize = 4;

/// Caps how many uncached provider requests one bilingual call may start.
///
/// Cache hits and repeated paragraphs are free, so a page can call this on
/// visibility without turning scrolling into a burst of paid requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TranslationBudget {
    pub max_requests: usize,
}

impl TranslationBudget {
    pub const fn new(max_requests: usize) -> Self {
        Self { max_requests }
    }

    /// One paragraph, for hover or selection driven translation.
    pub const fn one() -> Self {
        Self::new(1)
    }

    /// The default small batch.
    pub const fn batch() -> Self {
        Self::new(MAX_REQUESTS_PER_CALL)
    }

    /// No provider request; only cached or already seen paragraphs resolve.
    pub const fn none() -> Self {
        Self::new(0)
    }
}

impl Default for TranslationBudget {
    fn default() -> Self {
        Self::batch()
    }
}

/// One paragraph of a bilingual text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BilingualBlock {
    /// Whitespace before the paragraph, kept verbatim.
    pub leading: String,
    /// Original paragraph text.
    pub source: String,
    /// Whitespace after the paragraph, kept verbatim.
    pub separator: String,
    /// Translation when one was produced.
    pub translated: Option<String>,
    /// Why the translation failed; the source stays usable and retryable.
    pub error: Option<String>,
    /// True when the request budget ran out before this paragraph.
    pub pending: bool,
    /// True when the block is code, a bare URL, an image or a username and
    /// should not be translated at all.
    pub skipped: bool,
}

impl BilingualBlock {
    fn new(leading: String, source: String, separator: String) -> Self {
        let skipped = !is_translatable(&source);
        Self {
            leading,
            source,
            separator,
            translated: None,
            error: None,
            pending: false,
            skipped,
        }
    }

    /// The original and its translation, if any.
    pub fn pair(&self) -> (&str, Option<&str>) {
        (&self.source, self.translated.as_deref())
    }
}

/// Bilingual projection of one text, in reading order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BilingualText {
    pub blocks: Vec<BilingualBlock>,
}

impl BilingualText {
    /// Paragraphs that already have a translation.
    pub fn translated(&self) -> usize {
        self.blocks
            .iter()
            .filter(|block| block.translated.is_some())
            .count()
    }

    /// Paragraphs left for a later call.
    pub fn pending(&self) -> usize {
        self.blocks.iter().filter(|block| block.pending).count()
    }

    /// Paragraphs whose request failed and can be retried.
    pub fn failures(&self) -> usize {
        self.blocks
            .iter()
            .filter(|block| block.error.is_some())
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// Flatten the projection for copy, tests or non-rich text surfaces.
    pub fn to_plain_text(&self, display: TranslationDisplay) -> String {
        let mut output = String::new();
        for block in &self.blocks {
            output.push_str(&block.leading);
            output.push_str(&block.source);
            if display.shows_translation() {
                if let Some(translated) = &block.translated {
                    output.push('\n');
                    output.push_str(translated);
                }
            }
            output.push_str(&block.separator);
        }
        output
    }
}

/// Translate one text for bilingual display.
pub fn translate_bilingual(
    settings: &AppSettings,
    text: &str,
    cache: Option<&TranslationCache>,
) -> BilingualText {
    translate_bilingual_with(
        settings,
        text,
        TranslationPreferences::from_settings(settings),
        TranslationBudget::default(),
        cache,
    )
}

/// Translate one text paragraph by paragraph with an explicit budget.
///
/// Every block keeps its original text. A failed block carries an error and
/// can be retried by calling again, and blocks over the budget stay pending.
pub fn translate_bilingual_with(
    settings: &AppSettings,
    text: &str,
    preferences: TranslationPreferences,
    budget: TranslationBudget,
    cache: Option<&TranslationCache>,
) -> BilingualText {
    let mut blocks = bilingual_blocks(text);
    if !preferences.wants_translation() {
        return BilingualText { blocks };
    }
    apply_translations(
        &mut blocks,
        budget,
        |source| {
            cache.and_then(|cache| {
                cache
                    .get(preferences.provider, preferences.target, source)
                    .ok()
                    .flatten()
            })
        },
        |source| match translate_text(settings, preferences.provider, preferences.target, source) {
            Ok((translated, _)) => {
                if let Some(cache) = cache {
                    let _ = cache.put(
                        preferences.provider,
                        preferences.target,
                        source,
                        &translated,
                    );
                }
                Fetched::Fresh(translated)
            }
            Err(error) => Fetched::Failed(error.to_string()),
        },
    );
    BilingualText { blocks }
}

/// Split text into paragraphs while keeping every whitespace run.
fn bilingual_blocks(text: &str) -> Vec<BilingualBlock> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut blocks = Vec::new();
    let mut pending = String::new();
    let mut in_fence = false;
    for part in text.split_inclusive("\n\n") {
        let body_end = part.trim_end_matches(char::is_whitespace).len();
        let (body, separator) = part.split_at(body_end);
        if body.is_empty() {
            pending.push_str(part);
            continue;
        }
        let trimmed = body.trim_start_matches(char::is_whitespace);
        let mut leading = std::mem::take(&mut pending);
        leading.push_str(&body[..body.len() - trimmed.len()]);
        let fences = trimmed.matches("```").count() + trimmed.matches("~~~").count();
        let skipped = in_fence || fences > 0 || !is_translatable(trimmed);
        if fences % 2 == 1 {
            in_fence = !in_fence;
        }
        let first = blocks.len();
        push_units(&mut blocks, leading, trimmed, separator);
        if skipped {
            for block in &mut blocks[first..] {
                block.skipped = true;
            }
        }
    }
    if !pending.is_empty() {
        if let Some(last) = blocks.last_mut() {
            last.separator.push_str(&pending);
        } else {
            blocks.push(BilingualBlock::new(String::new(), pending, String::new()));
        }
    }
    blocks
}

/// Split one paragraph into list items and prose units.
fn push_units(
    blocks: &mut Vec<BilingualBlock>,
    leading: String,
    body: &str,
    separator: &str,
) {
    let mut unit_leading = leading;
    let mut start = 0;
    let mut search = 0;
    while let Some(offset) = body[search..].find('\n') {
        let newline = search + offset;
        let next = newline + 1;
        if starts_list_marker(&body[next..]) {
            let source = body[start..newline].trim();
            if !source.is_empty() {
                blocks.push(BilingualBlock::new(
                    std::mem::take(&mut unit_leading),
                    source.to_string(),
                    "\n".to_string(),
                ));
            }
            start = next;
        }
        search = next;
    }
    let source = body[start..].trim();
    if source.is_empty() {
        if let Some(last) = blocks.last_mut() {
            last.separator.push_str(separator);
        }
    } else {
        blocks.push(BilingualBlock::new(
            unit_leading,
            source.to_string(),
            separator.to_string(),
        ));
    }
}

/// Whether a line opens a Markdown list item, quote or heading.
fn starts_list_marker(line: &str) -> bool {
    let line = line.trim_start();
    if line.starts_with("- ")
        || line.starts_with("* ")
        || line.starts_with("+ ")
        || line.starts_with("> ")
        || line.starts_with('#')
    {
        return true;
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return false;
    }
    let rest = &line[digits..];
    matches!(rest.chars().next(), Some('.') | Some(')'))
        && rest.chars().nth(1) == Some(' ')
}

/// Whether a text carries prose worth translating.
///
/// Code, bare URLs, images and usernames are skipped so a translation never
/// mangles them or spends a request on them.
pub fn is_translatable(text: &str) -> bool {
    let text = text.trim();
    if text.is_empty() || text.starts_with("```") || text.starts_with("~~~") {
        return false;
    }
    if is_url_only(text)
        || is_image_only(text)
        || is_username_only(text)
        || is_inline_code_only(text)
    {
        return false;
    }
    text.chars().any(char::is_alphabetic)
}

fn is_url_only(text: &str) -> bool {
    text.split_whitespace().all(|token| {
        let token = token.trim_matches(|character: char| {
            matches!(
                character,
                '(' | ')' | '[' | ']' | '<' | '>' | '.' | ',' | ';' | ':' | '"' | '\''
            )
        });
        token.starts_with("http://") || token.starts_with("https://") || token.starts_with("www.")
    })
}

fn is_image_only(text: &str) -> bool {
    text.starts_with("![") && text.ends_with(')')
}

fn is_username_only(text: &str) -> bool {
    let name = text
        .strip_prefix('@')
        .or_else(|| text.strip_prefix("u/"));
    name.is_some_and(|name| !name.is_empty() && !name.chars().any(char::is_whitespace))
}

fn is_inline_code_only(text: &str) -> bool {
    text.len() >= 2
        && text.starts_with('`')
        && text.ends_with('`')
        && !text[1..text.len() - 1].contains('`')
}

/// Result of resolving one paragraph.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Fetched {
    Cached(String),
    Fresh(String),
    Failed(String),
}

impl Fetched {
    /// Whether a provider request was spent.
    fn request_started(&self) -> bool {
        !matches!(self, Self::Cached(_))
    }

    /// Write the result into a block, keeping the source on an echo.
    fn apply(&self, block: &mut BilingualBlock) {
        match self {
            Self::Cached(text) | Self::Fresh(text) => {
                block.error = None;
                if text.trim() != block.source.trim() {
                    block.translated = Some(text.clone());
                }
            }
            Self::Failed(error) => block.error = Some(error.clone()),
        }
    }
}

/// Fill paragraph translations with deduplication and a request budget.
fn apply_translations(
    blocks: &mut [BilingualBlock],
    budget: TranslationBudget,
    mut lookup: impl FnMut(&str) -> Option<String>,
    mut fetch: impl FnMut(&str) -> Fetched,
) {
    let mut seen: HashMap<String, Fetched> = HashMap::new();
    let mut started = 0;
    for block in blocks.iter_mut() {
        if block.source.trim().is_empty() || block.translated.is_some() || block.skipped {
            continue;
        }
        if let Some(fetched) = seen.get(&block.source) {
            fetched.apply(block);
            continue;
        }
        if let Some(cached) = lookup(&block.source) {
            let fetched = Fetched::Cached(cached);
            fetched.apply(block);
            seen.insert(block.source.clone(), fetched);
            continue;
        }
        if started >= budget.max_requests {
            block.pending = true;
            continue;
        }
        let fetched = fetch(&block.source);
        if fetched.request_started() {
            started += 1;
        }
        fetched.apply(block);
        seen.insert(block.source.clone(), fetched);
    }
}

/// A mod display name split so only the title is translated.
///
/// The author prefix and the version suffix are kept byte for byte. The
/// original name is never mutated; [`ModNameParts::rebuild`] returns a new
/// string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModNameParts {
    /// Author or decoration before the title, including its trailing spaces.
    pub prefix: String,
    /// The translatable title.
    pub title: String,
    /// Version and trailing decoration, including its leading spaces.
    pub suffix: String,
}

impl ModNameParts {
    /// Split a display name conservatively.
    ///
    /// Recognized prefixes are `[Author]` and `by Author - `. A trailing
    /// token that looks like a version (`1.2.3`, `v2.0`,
    /// `(1.2.3-beta)`, `[1.2]`) stays in the suffix.
    pub fn parse(name: &str) -> Self {
        let mut prefix = String::new();
        let mut rest = name;
        if let Some(stripped) = rest.strip_prefix('[') {
            if let Some(end) = stripped.find(']') {
                let take = end + 2;
                prefix.push_str(&rest[..take]);
                rest = &rest[take..];
                let spaces = rest.len() - rest.trim_start().len();
                prefix.push_str(&rest[..spaces]);
                rest = &rest[spaces..];
            }
        } else if let Some(stripped) = rest.strip_prefix("by ") {
            if let Some(end) = stripped.find(" - ") {
                let take = 3 + end + 3;
                prefix.push_str(&rest[..take]);
                rest = &rest[take..];
            }
        }
        let (title, suffix) = split_version_suffix(rest);
        Self {
            prefix,
            title: title.to_string(),
            suffix: suffix.to_string(),
        }
    }

    /// Put a translated title back between the original prefix and suffix.
    pub fn rebuild(&self, title: &str) -> String {
        format!("{}{}{}", self.prefix, title, self.suffix)
    }
}

/// One visible mod row's name translation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModNameTranslation {
    pub original: String,
    pub parts: ModNameParts,
    /// Translation of the title alone.
    pub title_translation: Option<String>,
    /// Full display name with the translated title, or `None` when the
    /// original should stay on screen.
    pub translated: Option<String>,
    pub error: Option<String>,
    pub pending: bool,
    pub skipped: bool,
}

/// Translate the titles of the visible mod names.
///
/// Pass only visible rows and call this from a background executor. Equal
/// titles share one request, cached titles are free, and the budget bounds
/// the remaining provider calls.
pub fn translate_mod_names(
    settings: &AppSettings,
    names: &[String],
    budget: TranslationBudget,
    cache: Option<&TranslationCache>,
) -> Vec<ModNameTranslation> {
    translate_mod_names_with(
        settings,
        names,
        TranslationPreferences::from_settings(settings),
        budget,
        cache,
    )
}

/// [`translate_mod_names`] with explicit preferences.
pub fn translate_mod_names_with(
    settings: &AppSettings,
    names: &[String],
    preferences: TranslationPreferences,
    budget: TranslationBudget,
    cache: Option<&TranslationCache>,
) -> Vec<ModNameTranslation> {
    let mut results: Vec<ModNameTranslation> = names
        .iter()
        .map(|name| {
            let parts = ModNameParts::parse(name);
            ModNameTranslation {
                original: name.clone(),
                skipped: !is_translatable(&parts.title),
                parts,
                title_translation: None,
                translated: None,
                error: None,
                pending: false,
            }
        })
        .collect();
    if !preferences.wants_translation() {
        return results;
    }

    let mut seen: HashMap<String, Fetched> = HashMap::new();
    let mut started = 0;
    for result in &mut results {
        if result.skipped {
            continue;
        }
        let title = result.parts.title.clone();
        if let Some(fetched) = seen.get(&title) {
            apply_mod_translation(result, fetched);
            continue;
        }
        if let Some(cached) = cache.and_then(|cache| {
            cache
                .get(preferences.provider, preferences.target, &title)
                .ok()
                .flatten()
        }) {
            let fetched = Fetched::Cached(cached);
            apply_mod_translation(result, &fetched);
            seen.insert(title, fetched);
            continue;
        }
        if started >= budget.max_requests {
            result.pending = true;
            continue;
        }
        let fetched =
            match translate_text(settings, preferences.provider, preferences.target, &title) {
                Ok((translated, _)) => {
                    if let Some(cache) = cache {
                        let _ = cache.put(
                            preferences.provider,
                            preferences.target,
                            &title,
                            &translated,
                        );
                    }
                    Fetched::Fresh(translated)
                }
                Err(error) => Fetched::Failed(error.to_string()),
            };
        if fetched.request_started() {
            started += 1;
        }
        apply_mod_translation(result, &fetched);
        seen.insert(title, fetched);
    }
    results
}

fn apply_mod_translation(result: &mut ModNameTranslation, fetched: &Fetched) {
    match fetched {
        Fetched::Cached(text) | Fetched::Fresh(text) => {
            result.error = None;
            if text.trim() != result.parts.title.trim() {
                result.title_translation = Some(text.clone());
                result.translated = Some(result.parts.rebuild(text));
            }
        }
        Fetched::Failed(error) => result.error = Some(error.clone()),
    }
}

/// Separate a trailing version token from the title.
fn split_version_suffix(text: &str) -> (&str, &str) {
    let trimmed = text.trim_end();
    if trimmed.is_empty() {
        return (text, "");
    }
    let token_start = trimmed
        .rfind(char::is_whitespace)
        .map(|index| index + 1)
        .unwrap_or(0);
    let token = &trimmed[token_start..];
    if !is_version_token(token) {
        return (text, "");
    }
    let title_end = trimmed[..token_start]
        .trim_end_matches(|character: char| {
            character.is_whitespace() || matches!(character, '-' | '|' | ':')
        })
        .len();
    (&text[..title_end], &text[title_end..])
}

/// Whether a trailing token looks like a version instead of a word.
fn is_version_token(token: &str) -> bool {
    let core = token.trim_matches(|character: char| matches!(character, '(' | ')' | '[' | ']'));
    let core = core
        .strip_prefix('v')
        .or_else(|| core.strip_prefix('V'))
        .unwrap_or(core);
    !core.is_empty()
        && core.starts_with(|character: char| character.is_ascii_digit())
        && core.chars().any(|character| character == '.')
        && core.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_' | '+')
        })
}

/// Translate one sample so the settings page can verify the provider.
pub fn translate_sample(settings: &AppSettings) -> AppResult<String> {
    let preferences = TranslationPreferences::from_settings(settings);
    if preferences.provider == TranslationProvider::Off {
        return Err(AppError::unsupported("Translation is disabled"));
    }
    let (translated, _) = translate_text(
        settings,
        preferences.provider,
        preferences.target,
        "Paradox launcher settings test.",
    )?;
    Ok(translated)
}

/// Translate a whole text by chunks, preserving layout and placeholders.
///
/// Returns the translation and whether the source was longer than
/// [`MAX_CHUNKS`] and therefore cut short.
pub fn translate_text(
    settings: &AppSettings,
    provider: TranslationProvider,
    target: TranslationLanguage,
    text: &str,
) -> AppResult<(String, bool)> {
    if text.trim().is_empty() {
        return Ok((text.to_string(), false));
    }
    if provider == TranslationProvider::Off {
        return Err(AppError::unsupported("Translation is disabled"));
    }

    let proxy = settings.effective_proxy();
    let mut output = String::with_capacity(text.len());
    let mut chunks = split_chunks(text, MAX_CHUNK_CHARS);
    let truncated = chunks.len() > MAX_CHUNKS;
    chunks.truncate(MAX_CHUNKS);
    for chunk in chunks {
        let (lead, body, trail) = split_affixes(chunk);
        if body.is_empty() {
            output.push_str(chunk);
            continue;
        }
        let (protected, tokens) = protect_placeholders(body);
        let translated =
            request_translation(settings, provider, target, &protected, proxy.as_deref())?;
        let restored = restore_placeholders(&translated, &tokens).ok_or_else(|| {
            AppError::new(
                ErrorKind::InvalidData,
                "翻译结果丢失占位符，已保留原文 / Translation dropped a placeholder",
            )
        })?;
        output.push_str(lead);
        output.push_str(&restored);
        output.push_str(trail);
    }
    if truncated {
        output.push_str("\n\n…");
    }
    Ok((output, truncated))
}

fn request_translation(
    settings: &AppSettings,
    provider: TranslationProvider,
    target: TranslationLanguage,
    text: &str,
    proxy: Option<&str>,
) -> AppResult<String> {
    match provider {
        TranslationProvider::GoogleFree => {
            let target_code = format!("tl={}", target.endpoint_code());
            let query = format!("q={text}");
            let response = curl_get(
                GOOGLE_ENDPOINT,
                &[
                    "client=dict-chrome-ex",
                    "sl=auto",
                    target_code.as_str(),
                    query.as_str(),
                ],
                proxy,
            )?;
            let value: Value = serde_json::from_slice(&response).map_err(|error| {
                AppError::new(
                    ErrorKind::InvalidData,
                    format!("翻译响应无法解析 / Translation response is not valid JSON: {error}"),
                )
            })?;
            value[0][0]
                .as_str()
                .or_else(|| value[0].as_str())
                .map(str::trim)
                .filter(|translated| !translated.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| {
                    AppError::new(
                        ErrorKind::InvalidData,
                        "翻译响应缺少文本 / Translation response has no text",
                    )
                })
        }
        TranslationProvider::MyMemory => {
            let pair = format!("Autodetect|{}", target.endpoint_code());
            let query = format!("q={text}");
            let langpair = format!("langpair={pair}");
            let response =
                curl_get(MYMEMORY_ENDPOINT, &[query.as_str(), langpair.as_str()], proxy)?;
            let value: Value = serde_json::from_slice(&response).map_err(|error| {
                AppError::new(
                    ErrorKind::InvalidData,
                    format!("翻译响应无法解析 / Translation response is not valid JSON: {error}"),
                )
            })?;
            let translated = value["responseData"]["translatedText"]
                .as_str()
                .map(str::trim)
                .unwrap_or_default();
            let upper = translated.to_ascii_uppercase();
            if translated.is_empty()
                || upper.contains("MYMEMORY WARNING")
                || upper.contains("QUERY LENGTH LIMIT")
            {
                return Err(AppError::new(
                    ErrorKind::Network,
                    "翻译服务暂时不可用 / Translation service is unavailable",
                ));
            }
            Ok(translated.to_owned())
        }
        TranslationProvider::OpenAiCompatible => {
            let translator = OpenAiTranslator::from_settings(settings)?;
            translator.translate(text, target.prompt_name(), proxy)
        }
        TranslationProvider::Off => Err(AppError::unsupported("Translation is disabled")),
    }
}

/// Run one HTTPS GET through curl and return the body.
fn curl_get(endpoint: &str, fields: &[&str], proxy: Option<&str>) -> AppResult<Vec<u8>> {
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let mut command = Command::new(curl);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command.args([
        "--disable",
        "--silent",
        "--show-error",
        "--location",
        "--max-redirs",
        "3",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--fail-with-body",
        "--connect-timeout",
        "5",
        "--max-time",
        "25",
        "--max-filesize",
        "262144",
        "--get",
    ]);
    if let Some(proxy) = proxy.map(str::trim).filter(|value| !value.is_empty()) {
        command.arg("--proxy").arg(proxy);
    }
    for field in fields {
        command.args(["--data-urlencode", *field]);
    }
    command.arg(endpoint);
    let output = command
        .output()
        .map_err(|error| AppError::io("运行翻译客户端", error))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim().lines().next().unwrap_or("").to_string();
        return Err(AppError::new(
            ErrorKind::Network,
            if detail.is_empty() {
                "翻译服务不可用 / Translation service unavailable".to_string()
            } else {
                format!("翻译服务不可用 / Translation service unavailable: {detail}")
            },
        ));
    }
    Ok(output.stdout)
}

/// Split text into chunks of at most `max_chars`, preferring whitespace.
pub fn split_chunks(text: &str, max_chars: usize) -> Vec<&str> {
    let max_chars = max_chars.max(1);
    let mut chunks = Vec::new();
    let mut remaining = text;
    while !remaining.is_empty() {
        let end = remaining
            .char_indices()
            .nth(max_chars)
            .map_or(remaining.len(), |(index, _)| {
                remaining[..index]
                    .rfind(char::is_whitespace)
                    .filter(|position| *position > index / 2)
                    .unwrap_or(index)
            });
        let (chunk, rest) = remaining.split_at(end);
        chunks.push(chunk);
        remaining = rest;
    }
    chunks
}

/// Split leading whitespace, body and trailing whitespace.
fn split_affixes(text: &str) -> (&str, &str, &str) {
    if text.trim().is_empty() {
        return (text, "", "");
    }
    let lead = text.len() - text.trim_start().len();
    let trail = text.len() - text.trim_end().len();
    (
        &text[..lead],
        &text[lead..text.len() - trail],
        &text[text.len() - trail..],
    )
}

/// Replace placeholders with stable markers before a request.
///
/// Recognized forms: `{0}` / `{name}` / `{{value}}`, printf verbs (`%s`,
/// `%1$s`, `%.2f`), `<tags>`, `$name` / `${name}`, URLs, Windows drive paths
/// and UNC paths.
pub fn protect_placeholders(text: &str) -> (String, Vec<String>) {
    let mut output = String::with_capacity(text.len());
    let mut tokens: Vec<String> = Vec::new();
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        if let Some(length) = placeholder_len(rest) {
            output.push_str(&format!("[[PDXPH{}]]", tokens.len()));
            tokens.push(rest[..length].to_string());
            index += length;
        } else {
            let character = rest.chars().next().expect("non-empty remainder");
            output.push(character);
            index += character.len_utf8();
        }
    }
    (output, tokens)
}

/// Put the original placeholders back.
///
/// Returns `None` when the provider dropped or rewrote a marker, so callers
/// can keep the source text instead of showing a damaged translation.
pub fn restore_placeholders(translated: &str, tokens: &[String]) -> Option<String> {
    let mut output = translated.to_string();
    for (index, token) in tokens.iter().enumerate() {
        let marker = format!("[[PDXPH{index}]]");
        if !output.contains(&marker) {
            return None;
        }
        output = output.replace(&marker, token);
    }
    if output.contains("[[PDXPH") {
        return None;
    }
    Some(output)
}

/// Length in bytes of the placeholder starting at `text`.
fn placeholder_len(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let first = *bytes.first()?;
    match first {
        b'{' => {
            if text.starts_with("{{") {
                let close = text.find("}}")?;
                return (close > 2 && close <= 80).then_some(close + 2);
            }
            let close = text.find('}')?;
            if close == 0 || close > 80 {
                return None;
            }
            let inner = &text[1..close];
            if inner.contains('{') || inner.contains('\n') {
                return None;
            }
            let plausible = inner.chars().all(|character| {
                character.is_ascii_alphanumeric()
                    || matches!(character, '_' | '-' | '.' | ':' | ' ' | '?')
            });
            plausible.then_some(close + 1)
        }
        b'%' => {
            let mut length = 1;
            while length < bytes.len()
                && matches!(bytes[length], b'0'..=b'9' | b'$' | b'.' | b'-' | b'+' | b'#')
            {
                length += 1;
            }
            (length < bytes.len()
                && matches!(
                    bytes[length],
                    b's' | b'd' | b'i' | b'u' | b'f' | b'x' | b'X' | b'o' | b'c' | b'%'
                ))
            .then_some(length + 1)
        }
        b'<' => {
            let close = text.find('>')?;
            if close <= 1 || close > 120 {
                return None;
            }
            let inner = &text[1..close];
            let mut characters = inner.chars();
            let head = characters.next()?;
            if !(head == '/' || head.is_ascii_alphabetic()) {
                return None;
            }
            if inner.contains('<') || inner.contains('\n') {
                return None;
            }
            Some(close + 1)
        }
        b'$' => {
            if bytes.get(1) == Some(&b'{') {
                let close = text.find('}')?;
                return (close > 2 && close <= 80).then_some(close + 1);
            }
            let mut length = 1;
            while length < bytes.len()
                && (bytes[length].is_ascii_alphanumeric() || bytes[length] == b'_')
            {
                length += 1;
            }
            (length > 1).then_some(length)
        }
        b'`' => {
            let close = text[1..].find('`')?;
            Some(close + 2)
        }
        b'!' if text.starts_with("![") => {
            let close = text.find(')')?;
            (close > 3).then_some(close + 1)
        }
        b']' if text.starts_with("](") => {
            let close = text.find(')')?;
            (close > 2).then_some(close + 1)
        }
        b'\\' if text.starts_with("\\\\") => {
            Some(text.find(char::is_whitespace).unwrap_or(text.len()))
        }
        b'h' | b'H' => {
            let head: String = text.chars().take(8).collect();
            let head = head.to_ascii_lowercase();
            if head.starts_with("http://") || head.starts_with("https://") {
                Some(
                    text.find(|character: char| {
                        character.is_whitespace()
                            || matches!(character, '<' | '>' | '"' | ')' | ']')
                    })
                    .unwrap_or(text.len()),
                )
            } else {
                None
            }
        }
        letter if letter.is_ascii_alphabetic() => {
            if bytes.len() >= 3 && bytes[1] == b':' && matches!(bytes[2], b'\\' | b'/') {
                Some(text.find(char::is_whitespace).unwrap_or(text.len()))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// SQLite-backed translation cache shared by every content page.
///
/// The database lives in the unified store, so no separate cache file or
/// second database is created. Clones share one bounded hot layer.
#[derive(Clone)]
pub struct TranslationCache {
    documents: DocumentRepo,
    hot: Arc<TranslationHotCache>,
}

type TranslationHotCache = BoundedCache<String, String>;

static LIVE_TRANSLATION_CACHES: parking_lot::Mutex<Vec<Weak<TranslationHotCache>>> =
    parking_lot::Mutex::new(Vec::new());

fn translation_cache_limits() -> (usize, u64) {
    let profile = super::performance::current();
    (
        (profile.hot_entry_allowance() / 4).clamp(128, 2048),
        (u64::from(profile.memory_mb) * 1024 * 1024 / 8)
            .clamp(4 * 1024 * 1024, 32 * 1024 * 1024),
    )
}

pub(super) fn resize_translation_caches() {
    let mut caches = LIVE_TRANSLATION_CACHES.lock();
    let (entries, bytes) = translation_cache_limits();
    caches.retain(|cache| {
        if let Some(cache) = cache.upgrade() {
            cache.resize(entries, bytes);
            true
        } else {
            false
        }
    });
}

pub(crate) fn translation_cache_memory_usage() -> (u64, u64) {
    let caches = LIVE_TRANSLATION_CACHES.lock();
    let (_, limit) = translation_cache_limits();
    caches.iter().filter_map(Weak::upgrade).fold((0, 0), |(used, budget), cache| {
        (used + cache.weight(), budget + limit)
    })
}

#[derive(Serialize, Deserialize)]
struct CacheEntry {
    version: u32,
    provider: String,
    language: String,
    source_sha256: String,
    text: String,
    /// Stored for future expiry and diagnostics; not read yet.
    #[allow(dead_code)]
    created_at: i64,
}

impl TranslationCache {
    /// Wrap the document repository of an open store.
    pub fn new(documents: DocumentRepo) -> Self {
        let mut caches = LIVE_TRANSLATION_CACHES.lock();
        let (entries, memory) = translation_cache_limits();
        let hot = Arc::new(BoundedCache::new(entries, memory));
        caches.retain(|cache| cache.strong_count() != 0);
        caches.push(Arc::downgrade(&hot));
        Self { documents, hot }
    }

    /// Use the unified database behind `store`.
    pub fn from_store(store: &Store) -> Self {
        Self::new(store.repos().documents)
    }

    /// Open the data root's database, or return `None` when it does not
    /// exist yet. Creates nothing on disk.
    pub fn open(data_root: &Path) -> AppResult<Option<Self>> {
        if !data_root.join(crate::store::DB_FILE_NAME).is_file() {
            return Ok(None);
        }
        let store = crate::app_data::shared_store(data_root)?;
        Ok(Some(Self::from_store(&store)))
    }

    /// Full `app_state` key for one translation.
    pub fn document_key(
        provider: TranslationProvider,
        language: TranslationLanguage,
        source: &str,
    ) -> String {
        format!("{CACHE_KEY_PREFIX}{}", Self::source_key(provider, language, source))
    }

    /// Hex digest of provider, language and source text.
    pub fn source_key(
        provider: TranslationProvider,
        language: TranslationLanguage,
        source: &str,
    ) -> String {
        let digest = Sha256::digest(
            format!("{}\0{}\0{source}", provider.key(), language.code()).as_bytes(),
        );
        format!("{digest:x}")
    }

    /// Read one cached translation.
    pub fn get(
        &self,
        provider: TranslationProvider,
        language: TranslationLanguage,
        source: &str,
    ) -> AppResult<Option<String>> {
        let digest = Self::source_key(provider, language, source);
        if let Some(hit) = self.hot.get(&digest) {
            return Ok(Some(hit));
        }
        let key = format!("{CACHE_KEY_PREFIX}{digest}");
        let Some(json) = self.documents.get(&key)? else {
            return Ok(None);
        };
        let entry: CacheEntry = serde_json::from_str(&json).map_err(|error| {
            AppError::new(
                ErrorKind::InvalidData,
                format!("翻译缓存条目无法解析 / Translation cache entry is invalid: {error}"),
            )
        })?;
        if entry.version != CACHE_VERSION
            || entry.provider != provider.key()
            || entry.language != language.code()
            || entry.source_sha256 != digest
            || entry.text.trim().is_empty()
        {
            return Ok(None);
        }
        self.hot
            .insert(digest, entry.text.clone(), entry.text.len() as u64);
        Ok(Some(entry.text))
    }

    /// Store one finished translation.
    pub fn put(
        &self,
        provider: TranslationProvider,
        language: TranslationLanguage,
        source: &str,
        translated: &str,
    ) -> AppResult<()> {
        if translated.trim().is_empty() {
            return Ok(());
        }
        let digest = Self::source_key(provider, language, source);
        let entry = CacheEntry {
            version: CACHE_VERSION,
            provider: provider.key().to_string(),
            language: language.code().to_string(),
            source_sha256: digest.clone(),
            text: translated.to_string(),
            created_at: crate::store::now_ms(),
        };
        let json = serde_json::to_string(&entry).map_err(|error| {
            AppError::new(
                ErrorKind::InvalidData,
                format!(
                    "翻译缓存条目无法序列化 / Translation cache entry cannot be encoded: {error}"
                ),
            )
        })?;
        self.documents
            .put(&format!("{CACHE_KEY_PREFIX}{digest}"), &json)?;
        self.hot
            .insert(digest, translated.to_string(), translated.len() as u64);
        Ok(())
    }

    /// Drop every cached translation and return how many entries were
    /// removed.
    pub fn clear(&self) -> AppResult<usize> {
        self.hot.clear();
        let keys = self.documents.list(CACHE_KEY_PREFIX)?;
        for key in &keys {
            self.documents.delete(key)?;
        }
        Ok(keys.len())
    }

    /// Total UTF-8 bytes of the stored cache documents.
    pub fn measure(&self) -> AppResult<u64> {
        self.documents.measure(CACHE_KEY_PREFIX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_language_follows_the_interface_when_unset() {
        assert_eq!(
            resolve_target_language("", "zh-CN"),
            TranslationLanguage::SimplifiedChinese
        );
        assert_eq!(resolve_target_language("", "en-US"), TranslationLanguage::English);
        assert_eq!(resolve_target_language("en", "zh-CN"), TranslationLanguage::English);
        assert_eq!(
            resolve_target_language("zh-Hans", "en-US"),
            TranslationLanguage::SimplifiedChinese
        );
        assert_eq!(normalize_target_language("en"), "en-US");
        assert_eq!(normalize_target_language("zh"), "zh-CN");
        assert_eq!(normalize_target_language(""), "");
        assert_eq!(normalize_target_language("fr"), "");
    }

    #[test]
    fn providers_cover_the_persisted_names_without_a_gpt_default() {
        assert_eq!(TranslationProvider::parse("auto"), TranslationProvider::GoogleFree);
        assert_eq!(
            TranslationProvider::parse("google_free"),
            TranslationProvider::GoogleFree
        );
        assert_eq!(TranslationProvider::parse("mymemory"), TranslationProvider::MyMemory);
        assert_eq!(
            TranslationProvider::parse("openai"),
            TranslationProvider::OpenAiCompatible
        );
        assert_eq!(TranslationProvider::parse("off"), TranslationProvider::Off);
        assert!(TranslationProvider::GoogleFree.needs_no_key());
        assert!(TranslationProvider::MyMemory.needs_no_key());
        assert!(!TranslationProvider::OpenAiCompatible.needs_no_key());
    }

    #[test]
    fn preferences_toggle_between_translation_and_original() {
        let mut settings = AppSettings::default();
        settings.translation_engine = "mymemory".into();
        settings.translation_target_language = String::new();
        settings.language = "en-US".into();
        let preferences = TranslationPreferences::from_settings(&settings);
        assert_eq!(preferences.provider, TranslationProvider::MyMemory);
        assert_eq!(preferences.target, TranslationLanguage::English);
        assert!(preferences.show_translation);
        assert!(!preferences.toggled().show_translation);

        settings.translation_engine = "off".into();
        assert!(!TranslationPreferences::from_settings(&settings).show_translation);
    }

    #[test]
    fn placeholders_survive_a_translation() {
        let source = "Hello {name}, {{count}} items, %1$s, open C:\\Games\\CK3\\ck3.exe or https://example.com/a?b=1 (100% sure, <b>bold</b>)";
        let (protected, tokens) = protect_placeholders(source);
        assert!(!protected.contains("{name}"));
        assert!(!protected.contains("C:\\Games"));
        assert!(!protected.contains("https://example.com"));
        assert!(!protected.contains("<b>"));
        assert!(tokens.iter().any(|token| token == "{name}"));
        assert!(tokens.iter().any(|token| token == "{{count}}"));
        assert!(tokens.iter().any(|token| token == "%1$s"));
        let restored = restore_placeholders(&protected, &tokens).unwrap();
        assert_eq!(restored, source);
    }

    #[test]
    fn a_lost_placeholder_is_rejected() {
        let (_, tokens) = protect_placeholders("Value: {0}");
        assert_eq!(tokens, vec!["{0}"]);
        assert!(restore_placeholders("值：", &tokens).is_none());
        assert_eq!(
            restore_placeholders("值：[[PDXPH0]]", &tokens).unwrap(),
            "值：{0}"
        );
    }

    #[test]
    fn chunks_keep_the_whole_text_and_prefer_whitespace() {
        let source = "one two three four five";
        let chunks = split_chunks(source, 9);
        assert!(chunks.len() > 1);
        assert_eq!(chunks.concat(), source);
        assert!(chunks.iter().all(|chunk| chunk.chars().count() <= 9));
    }

    #[test]
    fn cache_keys_depend_on_provider_language_and_source() {
        let chinese = TranslationCache::document_key(
            TranslationProvider::GoogleFree,
            TranslationLanguage::SimplifiedChinese,
            "hello",
        );
        let english = TranslationCache::document_key(
            TranslationProvider::GoogleFree,
            TranslationLanguage::English,
            "hello",
        );
        let other_provider = TranslationCache::document_key(
            TranslationProvider::MyMemory,
            TranslationLanguage::SimplifiedChinese,
            "hello",
        );
        assert!(chinese.starts_with(CACHE_KEY_PREFIX));
        assert_ne!(chinese, english);
        assert_ne!(chinese, other_provider);
        assert_eq!(
            chinese,
            TranslationCache::document_key(
                TranslationProvider::GoogleFree,
                TranslationLanguage::SimplifiedChinese,
                "hello"
            )
        );
    }

    #[test]
    fn cache_round_trips_through_the_unified_store() {
        let dir = std::env::temp_dir().join(format!(
            "pdxnext-translation-cache-{}-{}",
            std::process::id(),
            crate::store::now_ms()
        ));
        let store = Store::open(&dir).unwrap();
        let cache = TranslationCache::from_store(&store);
        assert_eq!(
            cache
                .get(
                    TranslationProvider::MyMemory,
                    TranslationLanguage::English,
                    "你好"
                )
                .unwrap(),
            None
        );
        cache
            .put(
                TranslationProvider::MyMemory,
                TranslationLanguage::English,
                "你好",
                "Hello",
            )
            .unwrap();
        assert_eq!(
            cache
                .get(
                    TranslationProvider::MyMemory,
                    TranslationLanguage::English,
                    "你好"
                )
                .unwrap()
                .as_deref(),
            Some("Hello")
        );
        assert!(cache.measure().unwrap() > 0);
        assert_eq!(cache.clear().unwrap(), 1);
        assert_eq!(
            cache
                .get(
                    TranslationProvider::MyMemory,
                    TranslationLanguage::English,
                    "你好"
                )
                .unwrap(),
            None
        );
        drop(cache);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn original_text_is_kept_when_translation_is_off() {
        let mut settings = AppSettings::default();
        settings.translation_engine = "off".into();
        let outcome = translate_content(&settings, "原文", None);
        assert_eq!(outcome.text, "原文");
        assert!(!outcome.translated);
        assert!(!outcome.failed());
    }

    #[test]
    fn bilingual_blocks_keep_every_whitespace_run() {
        let text = "\nFirst paragraph\nline two\n\nSecond.\n\n";
        let blocks = bilingual_blocks(text);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].leading, "\n");
        assert_eq!(blocks[0].source, "First paragraph\nline two");
        assert_eq!(blocks[0].separator, "\n\n");
        assert_eq!(blocks[1].source, "Second.");
        assert_eq!(blocks[1].separator, "\n\n");
        assert_eq!(
            BilingualText { blocks }.to_plain_text(TranslationDisplay::Original),
            text
        );
    }

    #[test]
    fn bilingual_plain_text_puts_the_translation_below_each_paragraph() {
        let mut blocks = bilingual_blocks("Title\n\nBody");
        blocks[0].translated = Some("标题".into());
        blocks[1].translated = Some("正文".into());
        let text = BilingualText { blocks };
        assert_eq!(
            text.to_plain_text(TranslationDisplay::Bilingual),
            "Title\n标题\n\nBody\n正文"
        );
        assert_eq!(
            text.to_plain_text(TranslationDisplay::Original),
            "Title\n\nBody"
        );
        assert_eq!(text.translated(), 2);
    }

    #[test]
    fn bilingual_requests_are_deduplicated_and_budgeted() {
        let mut blocks = bilingual_blocks("A\n\nB\n\nA\n\nC");
        assert_eq!(blocks.len(), 4);
        let mut calls = Vec::new();
        apply_translations(
            &mut blocks,
            TranslationBudget::new(2),
            |_| None,
            |source| {
                calls.push(source.to_string());
                Fetched::Fresh(format!("{source}-译文"))
            },
        );
        assert_eq!(calls, vec!["A", "B"]);
        assert_eq!(blocks[0].translated.as_deref(), Some("A-译文"));
        assert_eq!(blocks[1].translated.as_deref(), Some("B-译文"));
        // The repeated paragraph reuses the first result without a request.
        assert_eq!(blocks[2].translated.as_deref(), Some("A-译文"));
        assert_eq!(blocks[3].translated, None);
        assert!(blocks[3].pending);

        // A later call with one request finishes the pending paragraph.
        apply_translations(
            &mut blocks,
            TranslationBudget::one(),
            |_| None,
            |source| {
                calls.push(source.to_string());
                Fetched::Fresh(format!("{source}-译文"))
            },
        );
        assert_eq!(calls, vec!["A", "B", "C"]);
        assert_eq!(blocks[3].translated.as_deref(), Some("C-译文"));
    }

    #[test]
    fn cached_paragraphs_do_not_spend_the_budget() {
        let mut blocks = bilingual_blocks("A\n\nB");
        let mut calls = 0;
        apply_translations(
            &mut blocks,
            TranslationBudget::one(),
            |source| (source == "A").then(|| "A-缓存".to_string()),
            |source| {
                calls += 1;
                assert_eq!(source, "B");
                Fetched::Fresh("B-译文".into())
            },
        );
        assert_eq!(calls, 1);
        assert_eq!(blocks[0].translated.as_deref(), Some("A-缓存"));
        assert_eq!(blocks[1].translated.as_deref(), Some("B-译文"));
    }

    #[test]
    fn failed_paragraphs_keep_the_source_for_retry() {
        let mut blocks = bilingual_blocks("A");
        apply_translations(
            &mut blocks,
            TranslationBudget::one(),
            |_| None,
            |_| Fetched::Failed("网络错误".into()),
        );
        assert_eq!(blocks[0].source, "A");
        assert_eq!(blocks[0].translated, None);
        assert_eq!(blocks[0].error.as_deref(), Some("网络错误"));
        apply_translations(
            &mut blocks,
            TranslationBudget::one(),
            |_| None,
            |_| Fetched::Fresh("甲".into()),
        );
        assert_eq!(blocks[0].translated.as_deref(), Some("甲"));
    }

    #[test]
    fn non_prose_blocks_are_skipped() {
        for text in [
            "```",
            "```\ncode\n```",
            "https://example.com/a?b=1",
            "![cover](https://example.com/cover.png)",
            "@player",
            "u/player",
            "`inline()`",
        ] {
            assert!(!is_translatable(text), "{text} should be skipped");
        }
        assert!(is_translatable("A normal sentence."));
        assert!(is_translatable("中文说明 with a [link](https://example.com)."));
    }

    #[test]
    fn list_items_are_paired_separately() {
        let blocks = bilingual_blocks("Intro\n- one\n- two\n\nAfter");
        let sources: Vec<_> = blocks.iter().map(|block| block.source.as_str()).collect();
        assert_eq!(sources, vec!["Intro", "- one", "- two", "After"]);
        assert_eq!(blocks[1].separator, "\n");
        assert_eq!(blocks[2].separator, "\n\n");
        assert_eq!(
            BilingualText { blocks }.to_plain_text(TranslationDisplay::Original),
            "Intro\n- one\n- two\n\nAfter"
        );
    }

    #[test]
    fn fenced_code_stays_skipped_across_blank_lines() {
        let blocks = bilingual_blocks("```\ncode\n\nmore\n```\n\nProse");
        assert_eq!(blocks.len(), 3);
        assert!(blocks[0].skipped);
        assert!(blocks[1].skipped);
        assert!(!blocks[2].skipped);
        assert_eq!(blocks[2].source, "Prose");
    }

    #[test]
    fn inline_code_and_link_targets_survive_translation() {
        let source = "Use `cargo test` and see [docs](https://example.com/a).";
        let (protected, tokens) = protect_placeholders(source);
        assert!(tokens.iter().any(|token| token == "`cargo test`"));
        assert!(tokens.iter().any(|token| token == "](https://example.com/a)"));
        assert_eq!(restore_placeholders(&protected, &tokens).unwrap(), source);
    }

    #[test]
    fn mod_names_keep_author_prefix_and_version() {
        let parts = ModNameParts::parse("[Author] Better UI 1.2.3");
        assert_eq!(parts.prefix, "[Author] ");
        assert_eq!(parts.title, "Better UI");
        assert_eq!(parts.suffix, " 1.2.3");
        assert_eq!(parts.rebuild("更好的界面"), "[Author] 更好的界面 1.2.3");

        let parts = ModNameParts::parse("by Someone - Cool Mod v2.0");
        assert_eq!(parts.prefix, "by Someone - ");
        assert_eq!(parts.title, "Cool Mod");
        assert_eq!(parts.suffix, " v2.0");

        let parts = ModNameParts::parse("Plain Mod");
        assert_eq!(parts.prefix, "");
        assert_eq!(parts.title, "Plain Mod");
        assert_eq!(parts.suffix, "");

        let parts = ModNameParts::parse("Mod (1.2.3-beta)");
        assert_eq!(parts.title, "Mod");
        assert_eq!(parts.suffix, " (1.2.3-beta)");
    }

    #[test]
    fn mod_name_translation_leaves_the_original_untouched() {
        let mut result = ModNameTranslation {
            original: "[A] Title 1.0".into(),
            parts: ModNameParts::parse("[A] Title 1.0"),
            title_translation: None,
            translated: None,
            error: None,
            pending: false,
            skipped: false,
        };
        apply_mod_translation(&mut result, &Fetched::Fresh("标题".into()));
        assert_eq!(result.original, "[A] Title 1.0");
        assert_eq!(result.title_translation.as_deref(), Some("标题"));
        assert_eq!(result.translated.as_deref(), Some("[A] 标题 1.0"));

        apply_mod_translation(&mut result, &Fetched::Failed("网络".into()));
        assert_eq!(result.original, "[A] Title 1.0");
        assert_eq!(result.translated.as_deref(), Some("[A] 标题 1.0"));
        assert_eq!(result.error.as_deref(), Some("网络"));
    }
}
