//! Saves inventory table row rendering.


use gpui_kit::component::menu::{ContextMenuExt as _};
use gpui_kit::component::table::{TableCell, TableHead, TableRow};
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::ui::shell::{AppView};
use crate::ui::shared::{pick, styled_text, Lang, TextKind};
use crate::ui::theme;

use super::rows::*;
use super::state::*;
use super::util::*;
use super::interactions::*;

/// The header row of the inventory table.
pub(super) fn header_row(section: Section, narrow: bool, lang: Lang, row_height: f32) -> TableRow {
    let head = |label: &'static str| styled_text(label, TextKind::Tiny, theme::MUTED(), false);
    let mut cells: Vec<TableHead> = Vec::new();
    cells.push(TableHead::new().child(head(pick(lang, "存档", "Save"))));
    if !narrow {
        cells.push(
            TableHead::new()
                .w(px(COLUMN_OWNER))
                .child(head(pick(lang, "玩家 / 国家", "Player / country"))),
        );
    }
    let date_title = match section {
        Section::Local => pick(lang, "游戏日期", "Game date"),
        Section::Backups => pick(lang, "备份时间", "Backed up"),
        Section::Trash => pick(lang, "回收时间", "Trashed"),
    };
    cells.push(
        TableHead::new()
            .w(px(COLUMN_DATE))
            .child(head(date_title)),
    );
    cells.push(
        TableHead::new()
            .w(px(COLUMN_VERSION))
            .child(head(pick(lang, "版本", "Version"))),
    );
    cells.push(
        TableHead::new()
            .w(px(COLUMN_SIZE))
            .text_right()
            .child(head(pick(lang, "大小", "Size"))),
    );
    if !narrow {
        cells.push(
            TableHead::new()
                .w(px(COLUMN_STATUS))
                .child(head(pick(lang, "状态", "State"))),
        );
    }
    cells.push(
        TableHead::new()
            .w(px(COLUMN_ACTIONS))
            .text_right()
            .child(head(pick(lang, "操作", "Actions"))),
    );
    TableRow::new().h(px(row_height)).children(cells)
}

/// One data row of the inventory table.
#[allow(clippy::too_many_arguments)]
pub(super) fn body_row(
    row: &Row,
    index: usize,
    section: Section,
    narrow: bool,
    blocked: bool,
    reduced_motion: bool,
    selected: bool,
    pending: Option<&Operation>,
    lang: Lang,
    row_height: f32,
    cx: &mut Context<AppView>,
) -> TableRow {
    let name = truncate(
        row.name.trim(),
        if narrow { NAME_LIMIT_NARROW } else { NAME_LIMIT },
    );
    let (state_label, state_text, state_dot) = row_state(row, section, lang);

    let mut cells: Vec<TableCell> = Vec::new();
    let menu_builder = row_menu(row, section, selected, lang, cx);
    let open_id = row.id.clone();
    cells.push(
        TableCell::new().overflow_hidden().child(
            div().w_full().child(
                div()
                    .id(("saves-row-open", index))
                    .w_full()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_save_preview(&open_id, cx)
                    }))
                    .context_menu(menu_builder)
                    .child(
                        styled_text(name, TextKind::Small, theme::TEXT(), false)
                            .whitespace_nowrap()
                            .text_ellipsis(),
                    ),
            ),
        ),
    );
    if !narrow {
        cells.push(
            TableCell::new()
                .w(px(COLUMN_OWNER))
                .overflow_hidden()
                .child(
                    styled_text(row.owner(), TextKind::Tiny, theme::MUTED(), false)
                        .whitespace_nowrap()
                        .text_ellipsis(),
                ),
        );
    }
    cells.push(
        TableCell::new()
            .w(px(COLUMN_DATE))
            .overflow_hidden()
            .child(styled_text(
                truncate(&row.date_column(section), 19),
                TextKind::Tiny,
                theme::MUTED(),
                false,
            )
            .whitespace_nowrap()),
    );
    cells.push(
        TableCell::new()
            .w(px(COLUMN_VERSION))
            .overflow_hidden()
            .child(styled_text(
                truncate(&version_or_dash(&row.version), 14),
                TextKind::Tiny,
                theme::MUTED(),
                false,
            )
            .whitespace_nowrap()),
    );
    cells.push(
        TableCell::new()
            .w(px(COLUMN_SIZE))
            .text_right()
            .child(styled_text(
                format_save_size(row.size),
                TextKind::Tiny,
                theme::MUTED(),
                false,
            )),
    );
    if !narrow {
        cells.push(
            TableCell::new()
                .w(px(COLUMN_STATUS))
                .child(state_cell(state_label, state_text, state_dot)),
        );
    }
    cells.push(
        TableCell::new()
            .w(px(COLUMN_ACTIONS))
            .justify_end()
            .child(row_actions(
                row, index, section, blocked, reduced_motion, selected, pending, lang, cx,
            )),
    );

    let table_row = TableRow::new()
        .id(("saves-row", index))
        .h(px(row_height))
        .hover(|this| this.bg(gpui::rgb(theme::SURFACE_HI())))
        .children(cells);
    if selected {
        table_row.bg(gpui::rgb(theme::SURFACE_ACTIVE()))
    } else {
        table_row
    }
}

/// The state cell: a status dot and its label.
pub(super) fn state_cell(label: &'static str, color: u32, dot: u32) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(gpui::rgb(dot)),
        )
        .child(styled_text(label, TextKind::Tiny, color, false))
}
