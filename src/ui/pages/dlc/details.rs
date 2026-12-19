//! DLC detail panel.

use crate::ui::pages::*;
use crate::dlc::{ownership};
use crate::contracts::{DlcEntry};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, Size};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::motion;
use crate::ui::theme;
use crate::ui::shell::AppView;

use super::cover::*;
use super::state::*;

pub(super) fn render_details(
    entry: &DlcEntry,
    page: &DlcPage,
    lang: Lang,
    run: Option<motion::MotionRun>,
    resolution: motion::MotionResolution,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let id = entry.id.clone();
    let enabled = entry.enabled;
    let paragraphs = split_paragraphs(&entry.description);
    let localized_title = page.localized_name(entry).map(str::to_string);
    let toolbar = div().flex().gap_2().items_center().flex_wrap()
        .when(entry.third_party, |this| {
            this.child(styled_text(
                pick(lang, "第三方内容", "Third-party content"),
                TextKind::Tiny,
                theme::MUTED(),
                false,
            ))
        })
        .when(entry.owned != Some(false) && !entry.manageable, |this| {
            this.child(styled_text(
                pick(lang, "游戏不支持单独启停。", "This game does not support individual DLC toggles."),
                TextKind::Tiny,
                theme::MUTED(),
                false,
            ))
        })
        .when(entry.owned.is_none() && entry.manageable, |this| {
            this.child(styled_text(
                pick(
                    lang,
                    "授权未知：开关只修改本地加载配置。",
                    "Ownership unknown: the switch changes only the local load config.",
                ),
                TextKind::Tiny,
                theme::MUTED(),
                false,
            ))
        })
        .when(entry.owned != Some(false) && entry.manageable && page.can_write, |this| {
            let toggle_label = match (entry.owned, enabled) {
                (None, true) => pick(lang, "本地已启用", "Enabled locally"),
                (None, false) => pick(lang, "本地已停用", "Disabled locally"),
                (_, true) => pick(lang, "已启用", "Enabled"),
                (_, false) => pick(lang, "已停用", "Disabled"),
            };
            this.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(styled_text(
                        toggle_label,
                        TextKind::Tiny,
                        theme::MUTED(),
                        false,
                    ))
                    .child(crate::ui::shared::switch(
                        format!("dlc-toggle-{}", entry.id),
                        enabled,
                        cx.listener(move |this, checked: &bool, _, cx| {
                            this.toggle_owned_dlc(id.clone(), *checked, cx)
                        }),
                    )),
            )
        })
        .when_some(ownership::entry_app_id(entry), |this, app_id| {
            let label = pick(lang, "Steam 商店", "Steam Store");
            this.child(
                Button::new(format!("dlc-store-{}", entry.id))
                    .label(label)
                    .tooltip(label)
                    .with_size(Size::Small)
                    .ghost()
                    .on_click(move |_, _, cx| {
                        cx.open_url(&format!("https://store.steampowered.com/app/{app_id}/"))
                    }),
            )
        })
        .when(lang == Lang::Zh && paragraphs.iter().any(|paragraph| needs_translation(paragraph)), |this| {
            let translating = page.translation_loading.as_deref() == Some(entry.id.as_str());
            let label = if translating {
                pick(lang, "翻译中…", "Translating…")
            } else {
                pick(lang, "翻译简介", "Translate")
            };
            this.child(
                Button::new(format!("dlc-translate-{}", entry.id))
                    .label(label)
                    .tooltip(label)
                    .with_size(Size::Small)
                    .ghost()
                    .disabled(translating)
                    .on_click(cx.listener({
                        let id = entry.id.clone();
                        let text = entry.description.clone();
                        move |this, _, _, cx| {
                            this.translate_dlc_description(id.clone(), text.clone(), cx)
                        }
                    })),
            )
        });
    let translation = page
        .translations
        .get(&entry.id)
        .filter(|(source, _)| source == &entry.description)
        .map(|(_, translation)| translation);
    let official_paragraphs = page
        .localized_descriptions
        .get(&entry.id)
        .map(|text| split_paragraphs(text))
        .unwrap_or_default();
    let rows: Vec<(String, Option<String>, Option<String>)> = match translation {
        Some(translation) => translation
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| {
                let translated = official_paragraphs
                    .get(index)
                    .filter(|text| !text.trim().is_empty())
                    .cloned()
                    .or_else(|| {
                        block
                            .translated
                            .clone()
                            .filter(|text| !text.trim().is_empty())
                    });
                (block.source.clone(), translated, block.error.clone())
            })
            .collect(),
        None => paragraphs
            .iter()
            .enumerate()
            .map(|(index, paragraph)| {
                (
                    paragraph.clone(),
                    official_paragraphs
                        .get(index)
                        .filter(|text| !text.trim().is_empty())
                        .cloned(),
                    None,
                )
            })
            .collect(),
    };
    let panel = div()
        // A stable per-entry key: switching DLCs mounts a fresh panel instead
        // of carrying the previous entry's focus and motion state.
        .id(format!("dlc-details-{}", entry.id))
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .border_t_1()
        .border_color(gpui::rgb(theme::BORDER()))
        .p_4()
        .child(styled_text(
            entry.name.clone(),
            TextKind::H3,
            theme::TEXT(),
            true,
        ))
        .when_some(localized_title, |this, localized| {
            this.child(styled_text(
                localized,
                TextKind::Body,
                theme::MUTED(),
                false,
            ))
        })
        .child(styled_text(
            detail_status(entry, lang),
            TextKind::Tiny,
            theme::MUTED(),
            false,
        ))
        .child(if rows.is_empty() {
            styled_text(
                pick(lang, "暂无简介。", "No description available."),
                TextKind::Body,
                theme::MUTED(),
                false,
            )
            .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .children(rows.into_iter().map(|(source, translated, error)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(styled_text(
                            source,
                            TextKind::Body,
                            theme::MUTED(),
                            false,
                        ))
                        .when_some(translated, |this, translated| {
                            this.child(styled_text(
                                translated,
                                TextKind::Body,
                                theme::TEXT(),
                                false,
                            ))
                        })
                        .when_some(error, |this, error| {
                            this.child(styled_text(
                                error,
                                TextKind::Tiny,
                                theme::MUTED(),
                                false,
                            ))
                        })
                }))
                .into_any_element()
        })
        .child(toolbar);
    match run {
        Some(run) => {
            let spec = motion::MotionSpec::fade_slide(6.0);
            let resolved = spec.resolve(resolution);
            run.animate(spec, resolution, panel, move |this, value| {
                this.opacity(value).mt(px(resolved.offset_y(value)))
            })
        }
        None => panel.into_any_element(),
    }
}

pub(super) fn detail_status(entry: &DlcEntry, lang: Lang) -> String {
    let ownership = ownership_label(entry, lang);
    if entry.owned.is_none() && entry.manageable {
        format!(
            "{ownership} · {}",
            if entry.enabled {
                pick(lang, "本地配置已启用", "Enabled in local config")
            } else {
                pick(lang, "本地配置已停用", "Disabled in local config")
            }
        )
    } else if entry.owned == Some(true) && entry.manageable {
        format!(
            "{ownership} · {}",
            if entry.enabled {
                pick(lang, "已启用", "Enabled")
            } else {
                pick(lang, "已停用", "Disabled")
            }
        )
    } else if entry.owned == Some(true) {
        format!("{ownership} · {}", pick(lang, "由游戏管理", "Managed in game"))
    } else {
        ownership.to_string()
    }
}
