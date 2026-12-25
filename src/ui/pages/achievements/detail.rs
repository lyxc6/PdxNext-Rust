use super::*;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::scroll::ScrollableElement as _;
use super::detail_conditions::detail_line;
use super::detail_conditions::condition_tree;
use super::icons::achievement_icon;
use super::navigation::close_achievement_detail;
use super::preferences::queue_page_preferences;
use super::state::TranslationState;
use super::state::AchievementsPage;
use super::text::text_has_cjk;
use super::text::rarity_color;
use super::text::rarity_label;
use super::text::display_name;
use super::text::display_description;
use super::text::state_label;
use super::text::unlock_time_text;
use super::text::global_text;
use super::text::detail_source_text;
use super::text::detail_language_text;
use super::text::detail_language_is_fallback;
use super::translation::translate_achievement;


/// The right sidebar (wide) or bottom drawer (narrow) with the full detail
/// of the selected achievement.
#[allow(clippy::too_many_arguments)]
pub(super) fn detail_panel(
    entry: &AchievementEntry,
    detail: Option<&crate::achievements::AchievementDetail>,
    masked: bool,
    unknown: bool,
    lang: Lang,
    icons: &HashMap<String, PathBuf>,
    language: &str,
    source: &str,
    game_name: &str,
    steam_app_id: Option<u32>,
    narrow: bool,
    detail_width: f32,
    translation: Option<TranslationState>,
    pending_reveal: bool,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let api_name = entry.api_name.clone();
    let title = display_name(entry, masked, lang);
    let description = display_description(entry, masked, lang, usize::MAX);
    let rarity = Rarity::from_global_percent(entry.global_percent);
    let (status_text, status_color, mark_color) = state_label(entry, unknown, lang);
    let icon = achievement_icon(entry, masked, icons, COLUMN_ICON);
    let tracked = cx
        .global::<AchievementsPage>()
        .tracked
        .contains(&entry.api_name);
    let raw_open = cx.global::<AchievementsPage>().raw_open;
    let steam_link =
        steam_app_id.map(|id| format!("https://steamcommunity.com/stats/{id}/achievements"));
    let steam_open = steam_app_id.map(|id| format!("steam://url/GameStats/{id}"));
    let copy_text = if masked {
        // A masked achievement must not leak its id or text through copy.
        format!(
            "{title}\n{description}\n{}: {status_text}",
            pick(lang, "状态", "State")
        )
    } else {
        format!(
            "{title}\n{description}\n{}: {status_text}\n{}: {}\n{}: {}\nAPI: {api_name}",
            pick(lang, "状态", "State"),
            pick(lang, "解锁时间", "Unlocked at"),
            unlock_time_text(entry),
            pick(lang, "全球解锁率", "Global rate"),
            global_text(entry),
        )
    };
    let has_chinese_text = text_has_cjk(&entry.name) || text_has_cjk(&entry.description);
    let language_line = detail_language_text(lang, language, has_chinese_text);
    let language_is_fallback = detail_language_is_fallback(lang, language, has_chinese_text);
    let source_line = detail_source_text(source, game_name);

    let mut panel = div().flex().flex_col().gap_3().p_3();
    panel = if narrow {
        // The drawer shell owns the surface, border and slide; the panel
        // keeps the remaining space so its own body scrolls.
        panel.w_full().flex_1().min_h_0()
    } else {
        panel
            .w(px(detail_width))
            .flex_shrink_0()
            .max_h(px(640.0))
            .rounded_md()
            .bg(gpui::rgb(theme::SURFACE()))
            .border_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
    };

    panel
        .id("achievement-detail-panel")
        .overflow_y_scrollbar()
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                if cx.global::<AchievementsPage>().pending_reveal.is_some() {
                    cx.update_global::<AchievementsPage, _>(|state, _| {
                        state.pending_reveal = None;
                    });
                    cx.notify();
                } else {
                    close_achievement_detail(cx);
                    this.focus_achievement_list(window, cx);
                }
                cx.stop_propagation();
            }
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .flex_shrink_0()
                .child(div().min_w_0().truncate().child(styled_text(
                    pick(lang, "成就详情", "Achievement detail"),
                    TextKind::Small,
                    theme::TEXT(),
                    true,
                ))),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .child(icon)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(styled_text(title.clone(), TextKind::H3, theme::TEXT(), true))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(dot(mark_color, 6.0))
                                .child(styled_text(
                                    status_text,
                                    TextKind::Tiny,
                                    status_color,
                                    false,
                                )),
                        ),
                ),
        )
        .child(
            div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            crate::ui::shared::kit_button("achievement-track", crate::ui::shared::ButtonKind::Ghost)
                        .tab_stop(true)
                        .h(px(theme::typography().control_height()))
                        .label(if tracked {
                            pick(lang, "已追踪", "Tracked")
                        } else {
                            pick(lang, "追踪", "Track")
                        })
                        .on_click({
                            let api_name = api_name.clone();
                            cx.listener(move |this, _, _, cx| {
                                cx.update_global::<AchievementsPage, _>(|state, _| {
                                    if !state.tracked.remove(&api_name) {
                                        state.tracked.insert(api_name.clone());
                                    }
                                });
                                let filter = this.achievement_filter.clone();
                                queue_page_preferences(cx, &filter);
                                cx.notify();
                            })
                        }),
                        )
                        .when(!masked, |this| {
                            this.child(
                        crate::ui::shared::kit_button("achievement-raw-toggle", crate::ui::shared::ButtonKind::Ghost)
                            .tab_stop(true)
                            .h(px(theme::typography().control_height()))
                            .label(if raw_open {
                                pick(lang, "隐藏技术信息", "Hide technical info")
                            } else {
                                pick(lang, "技术信息", "Technical info")
                            })
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.update_global::<AchievementsPage, _>(|state, _| {
                                    state.raw_open = !state.raw_open
                                });
                                cx.notify();
                            })),
                            )
                        }),
        )
        .when(masked, |this| {
            this.child(
                Alert::warning(
                    "achievement-hidden-warning",
                    pick(
                        lang,
                        "这是隐藏成就。名称、图标与说明在显式确认前保持遮蔽。",
                        "This is a hidden achievement. Its name, icon and description stay covered until you confirm.",
                    ),
                )
                .w_full(),
            )
            .child(if pending_reveal {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(styled_text(
                        pick(
                            lang,
                            "确认揭示这个隐藏成就？",
                            "Reveal this hidden achievement?",
                        ),
                        TextKind::Tiny,
                        theme::TEXT(),
                        false,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .child(
                                crate::ui::shared::kit_button("achievement-reveal-confirm", crate::ui::shared::ButtonKind::Secondary)
                                    .tab_stop(true)
                                    .h(px(theme::typography().control_height()))
                                    .label(pick(lang, "确认揭示", "Reveal"))
                                    .on_click({
                                        let api_name = api_name.clone();
                                        cx.listener(move |_, _, _, cx| {
                                            cx.update_global::<AchievementsPage, _>(
                                                |state, _| {
                                                    state.revealed.insert(api_name.clone());
                                                    state.pending_reveal = None;
                                                },
                                            );
                                            cx.notify();
                                        })
                                    }),
                            )
                            .child(
                                crate::ui::shared::kit_button("achievement-reveal-cancel", crate::ui::shared::ButtonKind::Ghost)
                                    .tab_stop(true)
                                    .h(px(theme::typography().control_height()))
                                    .label(pick(lang, "取消", "Cancel"))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.update_global::<AchievementsPage, _>(
                                            |state, _| state.pending_reveal = None,
                                        );
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element()
            } else {
                crate::ui::shared::kit_button("achievement-reveal", crate::ui::shared::ButtonKind::Secondary)
                    .tab_stop(true)
                    .h(px(theme::typography().control_height()))
                    .label(pick(lang, "揭示隐藏成就", "Reveal hidden achievement"))
                    .on_click({
                        let api_name = api_name.clone();
                        cx.listener(move |_, _, _, cx| {
                            cx.update_global::<AchievementsPage, _>(|state, _| {
                                state.pending_reveal = Some(api_name.clone());
                            });
                            cx.notify();
                        })
                    })
                    .into_any_element()
            })
        })
        .when(!description.is_empty(), |this| {
            // When a translation exists the original stays on top and the
            // translation sits directly below it. Blocks without a
            // translation (an echo or a failure) are not repeated.
            let bilingual = translation
                .as_ref()
                .filter(|value| value.api_name == entry.api_name)
                // The interface is Chinese already: never show a stale machine
                // translation next to the official text.
                .filter(|_| lang != Lang::Zh)
                .and_then(|value| value.text.as_ref())
                .filter(|text| {
                    text.blocks
                        .iter()
                        .any(|block| block.translated.is_some())
                });
            match bilingual {
                Some(text) => this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(styled_text(
                            pick(lang, "机器翻译", "Machine translation"),
                            TextKind::Tiny,
                            theme::GOLD(),
                            false,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                        .children(text.blocks.iter().enumerate().map(|(block_index, block)| {
                            div()
                                .id(("achievement-text-block", block_index))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(styled_text(
                                    block.source.clone(),
                                    TextKind::Small,
                                    theme::TEXT(),
                                    false,
                                ))
                                .when_some(block.translated.clone(), |this, translated| {
                                    this.child(styled_text(
                                        translated,
                                        TextKind::Small,
                                        theme::MUTED(),
                                        false,
                                    ))
                                })
                        })),
                        ),
                ),
                None => this.child(styled_text(
                    description.clone(),
                    TextKind::Small,
                    theme::TEXT(),
                    false,
                )),
            }
        })
        .child(detail_line(
            pick(lang, "解锁时间", "Unlocked at"),
            unlock_time_text(entry),
            theme::TEXT(),
        ))
        .child(detail_line(
            pick(lang, "全球解锁率", "Global rate"),
            if masked {
                "…".to_string()
            } else {
                format!("{} · {}", global_text(entry), rarity_label(rarity, lang))
            },
            if masked {
                theme::MUTED()
            } else {
                rarity_color(rarity)
            },
        ))
        .child(detail_line(
            pick(lang, "来源", "Source"),
            source_line,
            theme::MUTED(),
        ))
        .child(detail_line(
            pick(lang, "语言", "Language"),
            language_line,
            if language_is_fallback {
                theme::GOLD()
            } else {
                theme::MUTED()
            },
        ))
        .when(raw_open, |this| {
            this.when(!masked, |this| {
                this.child(detail_line("API", entry.api_name.clone(), theme::MUTED()))
            })
        })
        .when_some(detail.filter(|_| !masked), |this, detail| {
            let mut section = this;
            if !detail.possible.is_empty() || !detail.happened.is_empty() {
                section = section.child(condition_tree(lang, detail));
            }
            if !detail.dlc.is_empty() {
                section = section.child(detail_line(
                    pick(lang, "所需 DLC", "Required DLC"),
                    detail.dlc.join(", "),
                    theme::GOLD(),
                ));
            }
            if !detail.guide.is_empty() {
                section = section.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(styled_text(
                            pick(lang, "攻略提示", "Guide"),
                            TextKind::Tiny,
                            theme::MUTED(),
                            false,
                        ))
                        .children(detail.guide.iter().enumerate().map(|(guide_index, line)| {
                            styled_text(line.clone(), TextKind::Small, theme::TEXT(), false)
                                .id(("achievement-guide-line", guide_index))
                        })),
                );
            }
            if raw_open && !detail.raw_script.trim().is_empty() {
                let mut lines = detail.raw_script.lines();
                let mut text: Vec<&str> = lines.by_ref().take(60).collect();
                if lines.next().is_some() {
                    text.push("…");
                }
                section = section.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(styled_text(
                            pick(lang, "原始脚本", "Raw script"),
                            TextKind::Tiny,
                            theme::MUTED(),
                            false,
                        ))
                        .child(
                            div()
                                .w_full()
                                .p_2()
                                .rounded_md()
                                .bg(gpui::rgb(theme::SURFACE_HI()))
                                .child(mono_text(text.join("\n"))),
                        ),
                );
            }
            section
        })
        .when(!masked && !entry.description.trim().is_empty(), |this| {
            let translation = translation.filter(|value| value.api_name == entry.api_name);
            let description = entry.description.clone();
            let api_name = entry.api_name.clone();
            this.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(lang != Lang::Zh, |this| {
                        this.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    crate::ui::shared::kit_button("achievement-translate", crate::ui::shared::ButtonKind::Ghost)
                                        .tab_stop(true)
                                        .h(px(theme::typography().control_height()))
                                        .label(pick(lang, "翻译说明", "Translate"))
                                        .tooltip(pick(
                                            lang,
                                            "使用设置中的翻译服务，不会伪造官方文本",
                                            "Uses the translation service from settings; never presented as official text",
                                        ))
                                        .on_click({
                                            let description = description.clone();
                                            let api_name = api_name.clone();
                                            cx.listener(move |this, _, _, cx| {
                                                translate_achievement(
                                                    this,
                                                    api_name.clone(),
                                                    description.clone(),
                                                    cx,
                                                );
                                            })
                                        }),
                                )
                                .when(
                                    translation
                                        .as_ref()
                                        .map(|value| value.loading)
                                        .unwrap_or(false),
                                    |this| {
                                        this.child(styled_text(
                                            pick(lang, "正在翻译…", "Translating…"),
                                            TextKind::Tiny,
                                            theme::MUTED(),
                                            false,
                                        ))
                                    },
                                ),
                        )
                        .when_some(
                            translation.as_ref().and_then(|value| value.error.clone()),
                            |this, error| {
                                this.child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div().min_w_0().child(styled_text(
                                                format!(
                                                    "{} · {error}",
                                                    pick(lang, "翻译失败", "Translation failed")
                                                ),
                                                TextKind::Tiny,
                                                theme::MUTED(),
                                                false,
                                            )),
                                        )
                                        .child(
                                            crate::ui::shared::kit_button("achievement-translate-retry", crate::ui::shared::ButtonKind::Ghost)
                                                .tab_stop(true)
                                                .h(px(theme::typography().control_height()))
                                                .label(pick(lang, "重试", "Retry"))
                                                .on_click({
                                                    let description = description.clone();
                                                    let api_name = api_name.clone();
                                                    cx.listener(move |this, _, _, cx| {
                                                        translate_achievement(
                                                            this,
                                                            api_name.clone(),
                                                            description.clone(),
                                                            cx,
                                                        );
                                                    })
                                                }),
                                        ),
                                )
                            },
                        )
                    }),
            )
        })
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .child(
                    crate::ui::shared::kit_button("achievement-copy", crate::ui::shared::ButtonKind::Ghost)
                        .tab_stop(true)
                        .h(px(theme::typography().control_height()))
                        .label(pick(lang, "复制", "Copy"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                            this.notify_toast(
                                pick(lang, "成就信息已复制", "Achievement copied"),
                                Tone::Green,
                                cx,
                            );
                        })),
                )
                .when(!masked, |this| {
                    this.child(
                    crate::ui::shared::kit_button("achievement-copy-api", crate::ui::shared::ButtonKind::Ghost)
                        .tab_stop(true)
                        .h(px(theme::typography().control_height()))
                        .label(pick(lang, "复制 API 名", "Copy API name"))
                        .on_click({
                            let api_name = entry.api_name.clone();
                            cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    api_name.clone(),
                                ));
                                this.notify_toast(
                                    pick(lang, "API 名已复制", "API name copied"),
                                    Tone::Green,
                                    cx,
                                );
                            })
                        }),
                    )
                })
                .when_some(steam_link, |this, link| {
                    this.child(
                        crate::ui::shared::kit_button("achievement-copy-steam-link", crate::ui::shared::ButtonKind::Ghost)
                            .tab_stop(true)
                            .h(px(theme::typography().control_height()))
                            .label(pick(lang, "复制 Steam 链接", "Copy Steam link"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                                this.notify_toast(
                                    pick(lang, "Steam 链接已复制", "Steam link copied"),
                                    Tone::Green,
                                    cx,
                                );
                            })),
                    )
                })
                .when_some(steam_open, |this, target| {
                    this.child(
                        crate::ui::shared::kit_button("achievement-open-steam", crate::ui::shared::ButtonKind::Secondary)
                            .tab_stop(true)
                            .h(px(theme::typography().control_height()))
                            .label(pick(lang, "打开 Steam 成就页", "Open in Steam"))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.open_url(&target);
                            })),
                    )
                }),
        )
        .into_any_element()
}
