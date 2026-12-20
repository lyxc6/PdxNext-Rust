use super::*;
use super::state::TranslationState;
use super::text::text_has_cjk;
use super::state::AchievementsPage;


/// Whether a translation request is warranted at all.
///
/// Chinese text is never sent: the Chinese interface already shows it, and
/// an English interface must not round-trip Chinese through a translator.
/// A masked hidden achievement is never sent either.
pub(super) fn translation_request_wanted(
    lang: Lang,
    masked: bool,
    description: &str,
    preferences_enabled: bool,
) -> bool {
    !masked
        && !description.trim().is_empty()
        && lang != Lang::Zh
        && !text_has_cjk(description)
        && preferences_enabled
}

/// Start the shared bilingual translation when the setting asks for it and
/// the selected achievement is safe to show.
///
/// The source text is already the resolved game localization, so the
/// translation never runs on raw `$KEY$` markup. A masked hidden achievement
/// is never sent for translation.
pub(super) fn maybe_auto_translate(
    app: &mut AppView,
    api_name: &str,
    description: &str,
    masked: bool,
    cx: &mut Context<AppView>,
) {
    if !translation_request_wanted(
        app.lang,
        masked,
        description,
        TranslationPreferences::from_settings(&app.settings).wants_translation(),
    ) {
        return;
    }
    let already = cx
        .global::<AchievementsPage>()
        .translation
        .as_ref()
        .is_some_and(|state| {
            state.api_name == api_name && (state.loading || state.text.is_some())
        });
    if already {
        return;
    }
    translate_achievement(
        app,
        api_name.to_string(),
        description.to_string(),
        cx,
    );
}

/// Translate one description off the UI thread.
pub(super) fn translate_achievement(
    app: &mut AppView,
    api_name: String,
    text: String,
    cx: &mut Context<AppView>,
) {
    let lang = app.lang;
    // Same gate as the automatic path: Chinese source text is never sent,
    // even when the interface itself is English.
    if !translation_request_wanted(lang, false, &text, true) {
        return;
    }
    let settings = app.settings.clone();
    let data_root = app.data_root.clone();
    let preferences = TranslationPreferences::from_settings(&settings);
    let enabled = preferences.wants_translation();
    let epoch = {
        let state = cx.global_mut::<AchievementsPage>();
        state.translation_epoch += 1;
        state.translation = Some(TranslationState {
            api_name: api_name.clone(),
            loading: enabled,
            error: (!enabled).then(|| {
                pick(
                    lang,
                    "翻译服务未开启，请在设置中启用。",
                    "Translation is disabled. Enable it in Settings.",
                )
                .to_string()
            }),
            ..TranslationState::default()
        });
        state.translation_epoch
    };
    if !enabled {
        cx.notify();
        return;
    }
    cx.spawn(async move |view, cx| {
        let result = cx
            .background_executor()
            .spawn(async move {
                // The shared cache keeps finished paragraphs across pages.
                let cache = crate::settings::TranslationCache::open(&data_root)
                    .ok()
                    .flatten();
                crate::settings::translate_bilingual_with(
                    &settings,
                    &text,
                    preferences,
                    crate::settings::TranslationBudget::batch(),
                    cache.as_ref(),
                )
            })
            .await;
        let _ = view.update(cx, |_, cx| {
            let state = cx.global_mut::<AchievementsPage>();
            if state.translation_epoch != epoch {
                return;
            }
            let Some(translation) = state.translation.as_mut() else {
                return;
            };
            if translation.api_name != api_name {
                return;
            }
            translation.loading = false;
            translation.error = result.blocks.iter().find_map(|block| block.error.clone());
            translation.text = Some(result);
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}
