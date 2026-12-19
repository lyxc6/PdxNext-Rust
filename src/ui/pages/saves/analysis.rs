//! Saves mod-list analysis panel.


use gpui_kit::base::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::shell::{AppView};
use crate::ui::shared::{pick, styled_text, Lang, TextKind};
use crate::ui::theme;
use crate::contracts::{Route};
use crate::saves::{SaveAnalysis};

use super::util::*;
use super::preview::*;

/// The save mod list plus its comparison with the selected playset.
pub(super) fn save_analysis_panel(
    loading: bool,
    error: Option<&str>,
    analysis: Option<&SaveAnalysis>,
    comparison: Option<&crate::saves::playset::SavePlaysetComparison>,
    creating: bool,
    lang: Lang,
    narrow: bool,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let mut content: Vec<AnyElement> = Vec::new();
    if loading {
        content.push(
            styled_text(
                pick(lang, "正在读取存档分析…", "Reading save analysis…"),
                TextKind::Tiny,
                theme::MUTED(),
                false,
            )
            .into_any_element(),
        );
    }
    if let Some(error) = error {
        content.push(
            styled_text(error.to_string(), TextKind::Tiny, theme::RED(), false)
                .into_any_element(),
        );
    }
    if let Some(analysis) = analysis {
        let field = |label: &str, value: &crate::saves::AnalysisValue| {
            match value.text() {
                Some(text) => preview_field(label, text.to_string(), theme::TEXT(), narrow),
                None => preview_field(
                    label,
                    format!(
                        "{} · {}",
                        pick(lang, "未知", "Unknown"),
                        value.reason().unwrap_or(pick(
                            lang,
                            "存档没有提供此信息",
                            "The save does not provide this"
                        ))
                    ),
                    theme::GOLD(),
                    narrow,
                ),
            }
        };
        content.push(
            styled_text(
                pick(lang, "存档分析", "Save analysis"),
                TextKind::H3,
                theme::TEXT(),
                true,
            )
            .into_any_element(),
        );
        content.push(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap_x_6()
                .gap_y_2()
                .child(field(pick(lang, "角色", "Character"), &analysis.character))
                .child(field(pick(lang, "领地", "Realm"), &analysis.realm))
                .child(field(pick(lang, "游戏日期", "Game date"), &analysis.date))
                .child(field(pick(lang, "开局", "Start"), &analysis.start_date))
                .child(field(pick(lang, "规则", "Rules"), &analysis.rules))
                .child(field(pick(lang, "历史", "History"), &analysis.history))
                .child(field(pick(lang, "铁人", "Ironman"), &analysis.ironman))
                .child(field(pick(lang, "校验和", "Checksum"), &analysis.checksum))
                .into_any_element(),
        );
        content.push(preview_field(
            pick(lang, "DLC", "DLC"),
            pick(
                lang,
                "未知 · 存档未提供 DLC 清单",
                "Unknown · the save does not list DLC",
            )
            .to_string(),
            theme::GOLD(),
            narrow,
        ));
        if !analysis.notes.is_empty() {
            content.push(
                styled_text(
                    truncate(
                        &analysis
                            .notes
                            .iter()
                            .take(2)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" · "),
                        if narrow { 80 } else { 160 },
                    ),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                )
                .into_any_element(),
            );
        }
    }
    if let Some(comparison) = comparison {
        if !comparison.known {
            content.push(
                styled_text(
                    format!(
                        "{} · {}",
                        pick(lang, "未知", "Unknown"),
                        comparison.unknown_reason.as_deref().unwrap_or(pick(
                            lang,
                            "存档没有提供 Mod 信息",
                            "The save does not provide mod information"
                        ))
                    ),
                    TextKind::Tiny,
                    theme::GOLD(),
                    false,
                )
                .into_any_element(),
            );
            content.push(
                styled_text(
                    pick(
                        lang,
                        "信息不足时不会当作空列表。",
                        "Insufficient information is not treated as an empty list.",
                    ),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                )
                .into_any_element(),
            );
        } else {
            let total = comparison.matched.len()
                + comparison.missing.len()
                + comparison.unresolved.len();
            content.push(
                styled_text(
                    match lang {
                        Lang::Zh => format!(
                            "{total} 个 Mod · 匹配 {} · 缺失 {} · 额外 {}",
                            comparison.matched.len(),
                            comparison.missing.len(),
                            comparison.extra.len()
                        ),
                        Lang::En => format!(
                            "{total} mods · matched {} · missing {} · extra {}",
                            comparison.matched.len(),
                            comparison.missing.len(),
                            comparison.extra.len()
                        ),
                    },
                    TextKind::Tiny,
                    theme::TEXT(),
                    false,
                )
                .into_any_element(),
            );
            if comparison.playset_id.is_none() {
                content.push(
                    styled_text(
                        pick(
                            lang,
                            "选择播放集后可对比缺失、额外与顺序。",
                            "Choose a playset to compare missing, extra and order.",
                        ),
                        TextKind::Tiny,
                        theme::MUTED(),
                        false,
                    )
                    .into_any_element(),
                );
            } else if !comparison.has_differences() {
                content.push(
                    styled_text(
                        pick(lang, "与所选播放集一致。", "Matches the selected playset."),
                        TextKind::Tiny,
                        theme::GREEN(),
                        false,
                    )
                    .into_any_element(),
                );
            }
            if let Some(note) = &comparison.order_note {
                content.push(
                    styled_text(
                        format!("{} · {note}", pick(lang, "顺序不同", "Order differs")),
                        TextKind::Tiny,
                        theme::GOLD(),
                        false,
                    )
                    .into_any_element(),
                );
            }
            for note in comparison.version_notes.iter().take(3) {
                content.push(
                    styled_text(note.clone(), TextKind::Tiny, theme::GOLD(), false)
                        .into_any_element(),
                );
            }
            if !comparison.missing.is_empty() {
                content.push(
                    styled_text(
                        format!(
                            "{}：{}",
                            pick(lang, "缺失", "Missing"),
                            comparison
                                .missing
                                .iter()
                                .take(4)
                                .map(|item| item.display_name.clone())
                                .collect::<Vec<_>>()
                                .join("、")
                        ),
                        TextKind::Tiny,
                        theme::GOLD(),
                        false,
                    )
                    .into_any_element(),
                );
            }
            if !comparison.extra.is_empty() {
                content.push(
                    styled_text(
                        format!(
                            "{}：{}",
                            pick(lang, "额外", "Extra"),
                            comparison
                                .extra
                                .iter()
                                .take(4)
                                .map(|item| item.name.clone())
                                .collect::<Vec<_>>()
                                .join("、")
                        ),
                        TextKind::Tiny,
                        theme::MUTED(),
                        false,
                    )
                    .into_any_element(),
                );
            }
            if !comparison.unresolved.is_empty() {
                content.push(
                    styled_text(
                        format!(
                            "{}：{}",
                            pick(lang, "未匹配", "Unmatched"),
                            comparison
                                .unresolved
                                .iter()
                                .take(4)
                                .map(|item| item.display_name.clone())
                                .collect::<Vec<_>>()
                                .join("、")
                        ),
                        TextKind::Tiny,
                        theme::GOLD(),
                        false,
                    )
                    .into_any_element(),
                );
            }
            let resolved = comparison.matched.len() + comparison.missing.len();
            content.push(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("saves-create-playset")
                            .outline()
                            .compact()
                            .tab_stop(true)
                            .h(px(24.0))
                            .label(pick(
                                lang,
                                "用此存档创建播放集",
                                "Create playset from save",
                            ))
                            .disabled(creating || resolved == 0)
                            .loading(creating)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.create_playset_from_selected_save(cx)
                            })),
                    )
                    .into_any_element(),
            );
        }
    }
    if analysis.is_some() {
        content.push(
            Button::new("saves-open-workshop")
                .ghost()
                .compact()
                .tab_stop(true)
                .h(px(24.0))
                .label(pick(lang, "打开工坊", "Open Workshop"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.goto(Route::Workshop, window, cx)
                }))
                .into_any_element(),
        );
    }
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .pt_2()
        .border_t_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(styled_text(
                    pick(lang, "Mod 配置", "Mod configuration"),
                    TextKind::H3,
                    theme::TEXT(),
                    true,
                ))
                .when_some(
                    comparison
                        .filter(|item| !item.save_source.is_empty())
                        .map(|item| item.save_source.clone()),
                    |this, source| {
                        this.child(styled_text(source, TextKind::Tiny, theme::MUTED(), false))
                    },
                ),
        )
        .children(content)
        .into_any_element()
}
