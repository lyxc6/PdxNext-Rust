//! Saves row preview panel using GPUI Kit DescriptionList & Button components.

use gpui_kit::component::description_list::{DescriptionItem, DescriptionList};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::ui::motion;
use crate::ui::shared::{pick, styled_text, Lang, TextKind};
use crate::ui::shell::AppView;
use crate::ui::theme;

use super::rows::*;
use super::state::*;
use super::table::*;
use super::util::*;

pub(super) fn preview_field(label: &str, value: String, color: u32, narrow: bool) -> AnyElement {
    let shown = truncate(&value, if narrow { 48 } else { 96 });
    let truncated = shown != value;
    let field = div()
        .id(format!("saves-preview-field-{label}"))
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_0p5()
        .overflow_hidden()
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

/// Pinned header strip of the inspector panel.
pub(super) fn preview_header(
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
            Tag::info().small().child(label),
            |this, value| this.opacity(value),
        )
    });
    let close_label = pick(lang, "关闭详情", "Close details");
    div()
        .w_full()
        .flex_none()
        .flex()
        .flex_col()
        .gap_1p5()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .bg(gpui::rgb(theme::SURFACE_HI()))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    styled_text(
                        truncate(row.name.trim(), if narrow { 26 } else { 44 }),
                        TextKind::H3,
                        theme::TEXT(),
                        true,
                    )
                    .flex_1()
                    .min_w_0()
                    .whitespace_nowrap()
                    .text_ellipsis(),
                )
                .child(
                    crate::ui::shared::kit_button("saves-preview-close", crate::ui::shared::ButtonKind::Ghost)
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
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(state_cell(state_label, state_color, state_dot))
                .child(styled_text("·", TextKind::Tiny, theme::DIM(), false))
                .child(styled_text(
                    format_save_size(row.size),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                ))
                .when_some(pending_badge, |this, badge| this.child(badge)),
        )
}

/// Metadata description list for the selected save row.
pub(super) fn preview_metadata(row: &Row, section: Section, lang: Lang, narrow: bool) -> Div {
    let desc_label = |key: &'static str, text: &'static str| {
        styled_text(text, TextKind::Tiny, theme::MUTED(), false)
            .id(format!("saves-desc-label-{key}"))
            .into_any_element()
    };
    let desc_text = |key: &'static str, text: String, color: u32| {
        styled_text(text, TextKind::Small, color, false)
            .id(format!("saves-desc-text-{key}"))
            .into_any_element()
    };

    let mut items: Vec<DescriptionItem> = Vec::new();
    let path_label = match section {
        Section::Local => pick(lang, "路径", "Path"),
        Section::Backups | Section::Trash => pick(lang, "原始路径", "Original path"),
    };
    items.push(
        DescriptionItem::new(desc_label("path", path_label))
            .value(preview_value(
                row.path.display().to_string(),
                theme::TEXT(),
                narrow,
                "path",
            ))
            .span(1),
    );
    items.push(
        DescriptionItem::new(desc_label("type", pick(lang, "类型", "Type")))
            .value(desc_text("type", row_type(row, section, lang), theme::TEXT()))
            .span(1),
    );
    let time_label = match section {
        Section::Local => pick(lang, "修改时间", "Modified"),
        Section::Backups => pick(lang, "备份时间", "Backed up"),
        Section::Trash => pick(lang, "回收时间", "Trashed"),
    };
    items.push(
        DescriptionItem::new(desc_label("time", time_label))
            .value(desc_text("time", compact_time(&row.time), theme::TEXT()))
            .span(1),
    );
    if section == Section::Local || !row.date.trim().is_empty() {
        items.push(
            DescriptionItem::new(desc_label("date", pick(lang, "游戏日期", "Game date")))
                .value(desc_text("date", known_or_unknown(&row.date, lang), theme::TEXT()))
                .span(1),
        );
    }
    if section == Section::Local || !row.version.trim().is_empty() {
        items.push(
            DescriptionItem::new(desc_label("version", pick(lang, "版本", "Version")))
                .value(desc_text("version", known_or_unknown(&row.version, lang), theme::TEXT()))
                .span(1),
        );
    }
    if section == Section::Local || !row.player.trim().is_empty() {
        items.push(
            DescriptionItem::new(desc_label(
                "player",
                pick(lang, "角色 / 玩家", "Character / player"),
            ))
                .value(desc_text("player", known_or_unknown(&row.player, lang), theme::TEXT()))
                .span(1),
        );
    }
    if section == Section::Local || !row.country.trim().is_empty() {
        items.push(
            DescriptionItem::new(desc_label(
                "country",
                pick(lang, "国家 / 领地", "Country / realm"),
            ))
                .value(desc_text("country", known_or_unknown(&row.country, lang), theme::TEXT()))
                .span(1),
        );
    }
    if let Some(path) = &row.backup_path {
        let label = match section {
            Section::Local => pick(lang, "最新备份", "Latest backup"),
            Section::Backups => pick(lang, "备份文件", "Backup file"),
            Section::Trash => pick(lang, "回收站文件", "Trash file"),
        };
        items.push(
            DescriptionItem::new(desc_label("backup", label))
                .value(preview_value(
                    path.display().to_string(),
                    theme::MUTED(),
                    narrow,
                    "backup-path",
                ))
                .span(1),
        );
    }
    if let Some(reason) = &row.damaged_reason {
        items.push(
            DescriptionItem::new(desc_label(
                "damaged",
                pick(lang, "不可恢复原因", "Not restorable"),
            ))
                .value(desc_text("damaged", reason.clone(), theme::RED()))
                .span(1),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(styled_text(
            pick(lang, "基本信息", "Details"),
            TextKind::Tiny,
            theme::MUTED(),
            true,
        ))
        .child(
            DescriptionList::vertical()
                .small()
                .columns(1)
                .bordered(false)
                .children(items),
        )
}

fn preview_value(value: String, color: u32, narrow: bool, key: &str) -> AnyElement {
    let shown = truncate(&value, if narrow { 44 } else { 52 });
    let truncated = shown != value;
    let el = div()
        .id(format!("saves-desc-{key}"))
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .child(
            styled_text(shown, TextKind::Small, color, false)
                .whitespace_nowrap()
                .text_ellipsis(),
        );
    if truncated {
        el.tooltip(move |window, cx| Tooltip::new(value.clone()).build(window, cx))
            .into_any_element()
    } else {
        el.into_any_element()
    }
}
