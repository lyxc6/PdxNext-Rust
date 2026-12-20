use super::*;


/// A readable name for the language the achievement text is shown in.
pub(super) fn language_label(lang: Lang, code: &str) -> String {
    let normalized = code.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "english" => pick(lang, "英语", "English").to_string(),
        "schinese" | "simp_chinese" | "chinese" => {
            pick(lang, "简体中文", "Simplified Chinese").to_string()
        }
        "trad_chinese" | "tchinese" => {
            pick(lang, "繁體中文", "Traditional Chinese").to_string()
        }
        "braz_por" | "brazilian" => {
            pick(lang, "巴西葡萄牙语", "Brazilian Portuguese").to_string()
        }
        "french" => pick(lang, "法语", "French").to_string(),
        "german" => pick(lang, "德语", "German").to_string(),
        "spanish" => pick(lang, "西班牙语", "Spanish").to_string(),
        "polish" => pick(lang, "波兰语", "Polish").to_string(),
        "russian" => pick(lang, "俄语", "Russian").to_string(),
        "japanese" => pick(lang, "日语", "Japanese").to_string(),
        "korean" => pick(lang, "韩语", "Korean").to_string(),
        "" => String::new(),
        _ => normalized,
    }
}

pub(super) fn is_chinese_language(code: &str) -> bool {
    let normalized = code.trim().to_ascii_lowercase();
    normalized.contains("chinese") || normalized.starts_with("zh")
}

/// Whether the text already contains Chinese characters, so the interface
/// never claims "no Chinese" for a Chinese achievement name.
pub(super) fn text_has_cjk(text: &str) -> bool {
    text.chars().any(|ch| {
        matches!(
            ch as u32,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
        )
    })
}

pub(super) fn rarity_color(rarity: Rarity) -> u32 {
    match rarity {
        Rarity::Unknown => theme::DIM(),
        Rarity::Common => theme::MUTED(),
        Rarity::Uncommon => theme::TEAL(),
        Rarity::Rare => theme::BLUE(),
        Rarity::VeryRare => theme::PURPLE(),
        Rarity::Legendary => theme::GOLD(),
    }
}

pub(super) fn rarity_label(rarity: Rarity, lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => rarity.label_zh(),
        Lang::En => rarity.label_en(),
    }
}

/// The display name, with masked hidden achievements replaced.
pub(super) fn display_name(entry: &AchievementEntry, masked: bool, lang: Lang) -> String {
    if masked {
        return pick(lang, "隐藏成就", "Hidden achievement").to_string();
    }
    if entry.name.trim().is_empty() {
        entry.api_name.clone()
    } else {
        entry.name.clone()
    }
}

/// The display description, with masked hidden achievements replaced and
/// long text shortened for a row.
pub(super) fn display_description(
    entry: &AchievementEntry,
    masked: bool,
    lang: Lang,
    limit: usize,
) -> String {
    if masked {
        return pick(
            lang,
            "解锁后显示名称与说明",
            "The name and description appear after unlocking",
        )
        .to_string();
    }
    let text = entry.description.trim();
    if text.is_empty() {
        return String::new();
    }
    if text.chars().count() > limit {
        text.chars().take(limit).collect::<String>() + "…"
    } else {
        text.to_string()
    }
}

/// The state label, its text color and the color of its leading mark.
pub(super) fn state_label(entry: &AchievementEntry, unknown: bool, lang: Lang) -> (&'static str, u32, u32) {
    if entry.unlocked {
        (
            pick(lang, "已解锁", "Unlocked"),
            theme::TEXT(),
            theme::ACCENT(),
        )
    } else if unknown {
        (pick(lang, "未知", "Unknown"), theme::MUTED(), theme::DIM())
    } else if entry.hidden {
        (
            pick(lang, "隐藏成就", "Hidden"),
            theme::PURPLE(),
            theme::PURPLE(),
        )
    } else {
        (pick(lang, "未解锁", "Locked"), theme::MUTED(), theme::DIM())
    }
}

pub(super) fn unlock_time_text(entry: &AchievementEntry) -> String {
    match entry.unlock_time.as_deref() {
        Some(time) if !time.is_empty() => crate::achievements::format_unlock_time_local(time),
        _ => "…".to_string(),
    }
}

pub(super) fn global_text(entry: &AchievementEntry) -> String {
    match entry.global_percent {
        Some(percent) => format!("{percent:.1}%"),
        None => "…".to_string(),
    }
}

/// Source and game shown in the detail panel whether or not the technical
/// fold is open. An empty source label still names the game.
pub(super) fn detail_source_text(source: &str, game_name: &str) -> String {
    if source.is_empty() {
        game_name.to_string()
    } else {
        format!("{source} · {game_name}")
    }
}

/// Whether the localized text fell back away from the Chinese-first choice.
pub(super) fn detail_language_is_fallback(
    lang: Lang,
    language: &str,
    has_chinese_text: bool,
) -> bool {
    lang == Lang::Zh && !is_chinese_language(language) && !has_chinese_text
}

/// Language line for the detail panel, explicitly marking the no-Chinese
/// fallback instead of pretending the text is Simplified Chinese.
pub(super) fn detail_language_text(lang: Lang, language: &str, has_chinese_text: bool) -> String {
    if language.is_empty() {
        pick(lang, "来源语言未知", "Source language unknown").to_string()
    } else if detail_language_is_fallback(lang, language, has_chinese_text) {
        format!(
            "{} · {}",
            pick(lang, "暂无中文", "No Chinese localization"),
            language_label(lang, language)
        )
    } else {
        language_label(lang, language)
    }
}
