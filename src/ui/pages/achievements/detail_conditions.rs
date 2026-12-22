use super::*;


pub(super) fn detail_line(label: &'static str, value: String, color: u32) -> impl IntoElement {
    div()
        .id(format!("achievement-detail-line-{label}"))
        .flex()
        .flex_row()
        .items_start()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex_shrink_0()
                .child(styled_text(label, TextKind::Tiny, theme::MUTED(), false)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(styled_text(value, TextKind::Tiny, color, false)),
        )
}

/// The start and completion trigger tree of one achievement.
///
/// Only the game script supplies these lines. A condition is marked
/// satisfied or failed only when a save context can decide it; without one
/// every line stays "cannot determine" instead of being guessed.
pub(super) fn condition_tree(lang: Lang, detail: &crate::achievements::AchievementDetail) -> Div {
    let mut tree = div().flex().flex_col().gap_2();
    let has_script =
        !detail.possible_script.trim().is_empty() || !detail.happened_script.trim().is_empty();
    for (group_index, (label, summary, conditions)) in [
        (
            pick(lang, "开始条件", "Start conditions"),
            &detail.possible_summary,
            &detail.possible,
        ),
        (
            pick(lang, "完成条件", "Completion conditions"),
            &detail.happened_summary,
            &detail.happened,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        if conditions.is_empty() {
            continue;
        }
        tree = tree.child(
            div()
                .id(("achievement-condition-group", group_index))
                .flex()
                .flex_col()
                .gap_1()
                .child(styled_text(label, TextKind::Tiny, theme::MUTED(), true))
                .when_some(summary.clone(), |this, summary| {
                    this.child(styled_text(
                        summary,
                        TextKind::Tiny,
                        theme::TEXT(),
                        false,
                    ))
                })
                .children(
                    conditions
                        .iter()
                        .enumerate()
                        .map(|(index, condition)| condition_line(lang, index, condition)),
                ),
        );
    }
    if !has_script {
        tree = tree.child(styled_text(
            pick(
                lang,
                "游戏没有提供条件脚本，这里只显示官方说明与攻略提示。",
                "The game provides no condition script; only the official description and guide are shown.",
            ),
            TextKind::Tiny,
            theme::MUTED(),
            false,
        ));
    } else if detail.possible.is_empty() && detail.happened.is_empty() {
        tree = tree.child(styled_text(
            pick(
                lang,
                "条件脚本未能解析，原文见技术信息。",
                "The condition script could not be parsed; see technical info.",
            ),
            TextKind::Tiny,
            theme::GOLD(),
            false,
        ));
    }
    tree.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(styled_text(
                pick(lang, "可核验进度", "Verified progress"),
                TextKind::Tiny,
                theme::MUTED(),
                false,
            ))
            .child(styled_text(
                pick(
                    lang,
                    "无法判断 · 未接入存档条件",
                    "Cannot determine · no save context",
                ),
                TextKind::Tiny,
                theme::GOLD(),
                false,
            )),
    )
}

/// One condition line: an AND/OR/NOT group, a scope, or a leaf trigger.
fn condition_line(
    lang: Lang,
    index: usize,
    condition: &crate::achievements::AchievementCondition,
) -> impl IntoElement {
    let indent = (condition.depth as f32 * 12.0).min(144.0);
    let negation = if condition.negated { "¬ " } else { "" };
    if condition.group {
        let lower = condition.key.to_ascii_lowercase();
        let kind = match lower.as_str() {
            "and" | "all" | "trigger" => pick(lang, "且", "All"),
            "or" | "any" => pick(lang, "或", "Any"),
            "not" | "none" => pick(lang, "非", "None"),
            _ => pick(lang, "作用域", "Scope"),
        };
        return div()
            .id(("achievement-condition-line", index))
            .pl(px(indent))
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(styled_text(
                format!("{negation}▾ {kind}"),
                TextKind::Tiny,
                theme::ACCENT(),
                true,
            ))
            .child(styled_text(
                condition.key.clone(),
                TextKind::Tiny,
                theme::MUTED(),
                false,
            ));
    }
    if let Some(display) = condition.display.as_deref() {
        return div()
            .id(("achievement-condition-line", index))
            .pl(px(indent))
            .child(styled_text(display.to_string(), TextKind::Tiny, theme::TEXT(), false));
    }
    // No explicit game localization: keep the raw trigger visible. Guessing
    // that an unknown key means a particular rule would mislead the player.
    let text = match condition.value.as_deref() {
        Some(value)
            if value.starts_with('<')
                || value.starts_with('>')
                || value.starts_with('!')
                || value.starts_with('=') =>
        {
            format!("{negation}{} {value}", condition.key)
        }
        Some(value) => format!("{negation}{} = {value}", condition.key),
        None => format!("{negation}{}", condition.key),
    };
    div()
        .id(("achievement-condition-line", index))
        .pl(px(indent))
        .child(styled_text(text, TextKind::Tiny, theme::TEXT(), false))
}
