//! Saves row preview panel.


use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::ui::motion;
use crate::ui::shell::{AppView};
use crate::ui::shared::{badge, pick, styled_text, BadgeTone, Lang, TextKind};
use crate::ui::theme;

use super::rows::*;
use super::state::*;
use super::util::*;
use super::table::*;

pub(super) fn preview_field(label: &str, value: String, color: u32, narrow: bool) -> AnyElement {
    let shown = truncate(&value, if narrow { 48 } else { 110 });
    let truncated = shown != value;
    let field = div()
        .id(format!("saves-preview-field-{label}"))
        .flex()
        .flex_col()
        .gap_0p5()
        .overflow_hidden()
        .min_w(px(if narrow { 220.0 } else { 150.0 }))
        .max_w(px(if narrow { 320.0 } else { 420.0 }))
        .child(styled_text(
            label.to_string(),
            TextKind::Tiny,
            theme::MUTED(),
            false,
        ))
        .child(
            styled_text(shown, TextKind::Small, color, false)
                .whitespace_nowrap()
                .text_ellipsis(),
        );
    if truncated {
        field
            .tooltip(move |window, cx| Tooltip::new(value.clone()).build(window, cx))
            .into_any_element()
    } else {
        field.into_any_element()
    }
}

/// Lightweight inspector for the selected row. It only shows data and a close
/// action; every write still goes through the actions on the row itself.
pub(super) fn preview_panel(
    row: &Row,
    section: Section,
    lang: Lang,
    pending: Option<&Operation>,
    narrow: bool,
    pending_motion: &mut motion::MotionSlot,
    resolution: motion::MotionResolution,
    cx: &mut Context<AppView>,
) -> Div {
    let (state_label, state_color, state_dot) = row_state(row, section, lang);
    let pending_label = pending
        .filter(|operation| operation.target_id() == Some(row.id.as_str()))
        .map(|operation| operation.pending_label(lang));
    let pending_badge = pending_label.map(|label| {
        let key = motion::MotionSlot::key("saves-pending", (row.id.as_str(), label.as_str()));
        let run = pending_motion.advance(key, 1.0);
        run.animate(
            motion::MotionSpec::preset(motion::MotionPreset::Micro),
            resolution,
            badge(label, BadgeTone::Blue),
            |this, value| this.opacity(value),
        )
    });
    let mut fields: Vec<AnyElement> = Vec::new();
    let path_label = match section {
        Section::Local => pick(lang, "路径", "Path"),
        Section::Backups | Section::Trash => pick(lang, "原始路径", "Original path"),
    };
    fields.push(preview_field(
        path_label,
        row.path.display().to_string(),
        theme::TEXT(),
        narrow,
    ));
    fields.push(preview_field(
        pick(lang, "大小", "Size"),
        format_save_size(row.size),
        theme::TEXT(),
        narrow,
    ));
    fields.push(preview_field(
        pick(lang, "类型", "Type"),
        row_type(row, section, lang),
        theme::TEXT(),
        narrow,
    ));
    let time_label = match section {
        Section::Local => pick(lang, "修改时间", "Modified"),
        Section::Backups => pick(lang, "备份时间", "Backed up"),
        Section::Trash => pick(lang, "回收时间", "Trashed"),
    };
    fields.push(preview_field(
        time_label,
        compact_time(&row.time),
        theme::TEXT(),
        narrow,
    ));
    if section == Section::Local || !row.date.trim().is_empty() {
        fields.push(preview_field(
            pick(lang, "游戏日期", "Game date"),
            known_or_unknown(&row.date, lang),
            theme::TEXT(),
            narrow,
        ));
    }
    if section == Section::Local || !row.version.trim().is_empty() {
        fields.push(preview_field(
            pick(lang, "版本", "Version"),
            known_or_unknown(&row.version, lang),
            theme::TEXT(),
            narrow,
        ));
    }
    if section == Section::Local || !row.player.trim().is_empty() {
        fields.push(preview_field(
            pick(lang, "角色 / 玩家", "Character / player"),
            known_or_unknown(&row.player, lang),
            theme::TEXT(),
            narrow,
        ));
    }
    if section == Section::Local || !row.country.trim().is_empty() {
        fields.push(preview_field(
            pick(lang, "国家 / 领地", "Country / realm"),
            known_or_unknown(&row.country, lang),
            theme::TEXT(),
            narrow,
        ));
    }
    if let Some(path) = &row.backup_path {
        let label = match section {
            Section::Local => pick(lang, "最新备份", "Latest backup"),
            Section::Backups => pick(lang, "备份文件", "Backup file"),
            Section::Trash => pick(lang, "回收站文件", "Trash file"),
        };
        fields.push(preview_field(
            label,
            path.display().to_string(),
            theme::MUTED(),
            narrow,
        ));
    }
    if let Some(reason) = &row.damaged_reason {
        fields.push(preview_field(
            pick(lang, "不可恢复原因", "Not restorable"),
            reason.clone(),
            theme::RED(),
            narrow,
        ));
    }

    let close_label = pick(lang, "关闭详情", "Close details");
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_3()
        .p_3()
        .rounded_md()
        .bg(gpui::rgb(theme::SURFACE()))
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(styled_text(
                    truncate(row.name.trim(), if narrow { 28 } else { 72 }),
                    TextKind::H3,
                    theme::TEXT(),
                    true,
                ))
                .child(state_cell(state_label, state_color, state_dot))
                .when_some(pending_badge, |this, badge| this.child(badge))
                .child(div().flex_1())
                .child(
                    Button::new("saves-preview-close")
                        .ghost()
                        .compact()
                        .tab_stop(true)
                        .h(px(24.0))
                        .icon(IconName::Close)
                        .tooltip(close_label)
                        .accessibility_label(close_label)
                        .on_click(cx.listener(|this, _, _, cx| this.close_save_preview(cx))),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap_x_6()
                .gap_y_2()
                .children(fields),
        )
}
