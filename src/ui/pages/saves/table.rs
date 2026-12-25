//! Saves inventory table row rendering using GPUI Kit Table components.

use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};
use gpui_kit::component::table::{TableCell, TableHead, TableRow};
use gpui_kit::component::{ChildElement, Icon, IconName, Sizable, Size};
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::ui::shared::{pick, styled_text, Lang, TextKind};
use crate::ui::shell::AppView;
use crate::ui::theme;

use super::interactions::*;
use super::rows::*;
use super::state::*;
use super::util::*;

/// Width the flexible name column keeps before a secondary column is dropped.
pub(super) const NAME_FLOOR: f32 = 160.0;
/// Two icon buttons plus cell padding: the icon-only actions column.
pub(super) const COLUMN_ACTIONS_COMPACT: f32 = 84.0;
/// Width of the wide detail pane plus the gap before it.
const DETAIL_DOCK: f32 = 392.0;
/// Width assumed before the shell reports a real content width.
const ASSUMED_WIDTH: f32 = 1200.0;

/// Give the full table row an interactive surface while keeping Kit's row and cell layout.
#[derive(IntoElement)]
struct SaveTableRow {
    row: TableRow,
    id: String,
    menu: Box<RowMenu>,
}

type RowMenu = dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu;

impl Sizable for SaveTableRow {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.row = self.row.with_size(size);
        self
    }
}

impl ChildElement for SaveTableRow {
    fn with_ix(mut self, ix: usize) -> Self {
        self.row = self.row.with_ix(ix);
        self
    }
}

impl RenderOnce for SaveTableRow {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("saves-row-context-{}", self.id)))
            .w_full()
            .child(self.row)
            .context_menu(self.menu)
    }
}

/// The header row of the inventory table.
pub(super) fn header_row(section: Section, columns: Columns, lang: Lang, row_height: f32) -> TableRow {
    let head = |label: &'static str| styled_text(label, TextKind::Tiny, theme::MUTED(), true);
    let mut cells: Vec<TableHead> = Vec::new();
    cells.push(
        TableHead::new()
            .flex_1()
            .min_w(px(NAME_FLOOR))
            .overflow_hidden()
            .child(head(pick(lang, "存档", "Save"))),
    );
    if columns.owner {
        cells.push(
            TableHead::new()
                .flex_none()
                .w(px(COLUMN_OWNER))
                .overflow_hidden()
                .child(head(pick(lang, "玩家 / 国家", "Player / country"))),
        );
    }
    let date_title = match section {
        Section::Local => pick(lang, "游戏日期", "Game date"),
        Section::Backups => pick(lang, "备份时间", "Backed up"),
        Section::Trash => pick(lang, "回收时间", "Trashed"),
    };
    if columns.date {
        cells.push(
            TableHead::new()
                .flex_none()
                .w(px(COLUMN_DATE))
                .overflow_hidden()
                .child(head(date_title)),
        );
    }
    if columns.version {
        cells.push(
            TableHead::new()
                .flex_none()
                .w(px(COLUMN_VERSION))
                .overflow_hidden()
                .child(head(pick(lang, "版本", "Version"))),
        );
    }
    if columns.size {
        cells.push(
            TableHead::new()
                .flex_none()
                .w(px(COLUMN_SIZE))
                .text_right()
                .child(head(pick(lang, "大小", "Size"))),
        );
    }
    if columns.status {
        cells.push(
            TableHead::new()
                .flex_none()
                .w(px(COLUMN_STATUS))
                .child(head(pick(lang, "状态", "State"))),
        );
    }
    cells.push(
        TableHead::new()
            .flex_none()
            .w(px(if columns.compact_actions {
                COLUMN_ACTIONS_COMPACT
            } else {
                COLUMN_ACTIONS
            }))
            .text_right()
            .child(head(pick(lang, "操作", "Actions"))),
    );
    TableRow::new()
        .id("saves-header-row")
        .w_full()
        .h(px(row_height))
        .px_2()
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .bg(gpui::rgb(theme::SURFACE_HI()))
        .children(cells)
}

/// One data row of the inventory table.
#[allow(clippy::too_many_arguments)]
pub(super) fn body_row(
    row: &Row,
    index: usize,
    section: Section,
    columns: Columns,
    blocked: bool,
    reduced_motion: bool,
    selected: bool,
    pending: Option<&Operation>,
    lang: Lang,
    row_height: f32,
    cx: &mut Context<AppView>,
) -> impl ChildElement + 'static {
    let name = truncate(
        row.name.trim(),
        if columns.compact_actions {
            NAME_LIMIT_NARROW
        } else {
            NAME_LIMIT
        },
    );
    let (state_label, state_text, state_dot) = row_state(row, section, lang);
    let row_icon = match section {
        Section::Local => IconName::FileText,
        Section::Backups => IconName::HardDrive,
        Section::Trash => IconName::Inbox,
    };
    let icon_color = if selected {
        theme::ACCENT()
    } else if row.damaged {
        theme::RED()
    } else if row.backed_up {
        theme::GREEN()
    } else {
        theme::MUTED()
    };

    let mut cells: Vec<TableCell> = Vec::new();
    let menu_builder = row_menu(row, section, selected, lang, cx);
    let open_id = row.id.clone();
    cells.push(
        TableCell::new()
            .flex_1()
            .min_w(px(NAME_FLOOR))
            .overflow_hidden()
            .child(
                div()
                    .id(("saves-row-open", index))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_save_preview(&open_id, cx)
                    }))
                    .child(
                        Icon::new(row_icon)
                            .xsmall()
                            .flex_shrink_0()
                            .text_color(gpui::rgb(icon_color)),
                    )
                    .child(
                        styled_text(
                            name,
                            TextKind::Small,
                            if selected {
                                theme::TEXT()
                            } else {
                                theme::TEXT()
                            },
                            selected,
                        )
                        .min_w_0()
                        .whitespace_nowrap()
                        .text_ellipsis(),
                    ),
            ),
    );
    if columns.owner {
        cells.push(
            TableCell::new()
                .flex_none()
                .w(px(COLUMN_OWNER))
                .overflow_hidden()
                .child(
                    styled_text(row.owner(), TextKind::Tiny, theme::MUTED(), false)
                        .whitespace_nowrap()
                        .text_ellipsis(),
                ),
        );
    }
    if columns.date {
        cells.push(
            TableCell::new()
                .flex_none()
                .w(px(COLUMN_DATE))
                .overflow_hidden()
                .child(
                    styled_text(
                        truncate(&row.date_column(section), 19),
                        TextKind::Tiny,
                        theme::MUTED(),
                        false,
                    )
                    .whitespace_nowrap(),
                ),
        );
    }
    if columns.version {
        cells.push(
            TableCell::new()
                .flex_none()
                .w(px(COLUMN_VERSION))
                .overflow_hidden()
                .child(
                    styled_text(
                        truncate(&version_or_dash(&row.version), 14),
                        TextKind::Tiny,
                        theme::MUTED(),
                        false,
                    )
                    .whitespace_nowrap(),
                ),
        );
    }
    if columns.size {
        cells.push(
            TableCell::new()
                .flex_none()
                .w(px(COLUMN_SIZE))
                .text_right()
                .child(styled_text(
                    format_save_size(row.size),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                )),
        );
    }
    if columns.status {
        cells.push(
            TableCell::new()
                .flex_none()
                .w(px(COLUMN_STATUS))
                .child(state_cell(state_label, state_text, state_dot)),
        );
    }
    cells.push(
        TableCell::new()
            .flex_none()
            .w(px(if columns.compact_actions {
                COLUMN_ACTIONS_COMPACT
            } else {
                COLUMN_ACTIONS
            }))
            .justify_end()
            .child(row_actions(
                row,
                index,
                section,
                blocked,
                reduced_motion,
                selected,
                pending,
                lang,
                !columns.compact_actions,
                cx,
            )),
    );

    let table_row = TableRow::new()
        .id("saves-row")
        .w_full()
        .h(px(row_height))
        .px_2()
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .hover(|this| this.bg(gpui::rgb(theme::SURFACE_HI())))
        .children(cells);
    let table_row = if selected {
        table_row
            .bg(gpui::rgb(theme::SURFACE_ACTIVE()))
            .border_l_2()
            .border_color(gpui::rgb(theme::ACCENT()))
    } else {
        table_row
    };
    SaveTableRow {
        row: table_row,
        id: row.id.clone(),
        menu: Box::new(menu_builder),
    }
}

/// The state cell: a status dot and its label.
pub(super) fn state_cell(label: &'static str, color: u32, dot: u32) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(gpui::rgb(dot)),
        )
        .child(styled_text(label, TextKind::Tiny, color, false).whitespace_nowrap())
}

/// Which fixed columns fit beside the name column and the inline actions at
/// the current width and interface scale. Name and actions are never dropped;
/// hidden metadata stays reachable in the detail pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Columns {
    pub(super) owner: bool,
    pub(super) date: bool,
    pub(super) version: bool,
    pub(super) size: bool,
    pub(super) status: bool,
    /// Icon-only overflow button when the labelled actions cell would squeeze
    /// the name column.
    pub(super) compact_actions: bool,
}

impl Columns {
    /// Decide columns for the page: wide layouts subtract the docked detail
    /// pane because the table shares its row with it.
    pub(super) fn for_page(content_width: f32, narrow: bool, detail_visible: bool, scale: f32) -> Self {
        let available = if !narrow && detail_visible {
            content_width - DETAIL_DOCK
        } else {
            content_width
        };
        Self::for_width(available, scale)
    }

    /// Decide columns for a concrete list width in DIP. Admitted in priority
    /// order: date, size, version, state, owner. A column is admitted only if
    /// the name column keeps its floor afterwards.
    pub(super) fn for_width(available: f32, scale: f32) -> Self {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let available = if available.is_finite() && available > 0.0 {
            available
        } else {
            ASSUMED_WIDTH
        };
        let compact_actions = available < (COLUMN_ACTIONS + NAME_FLOOR) * scale;
        let actions = if compact_actions {
            COLUMN_ACTIONS_COMPACT
        } else {
            COLUMN_ACTIONS
        };
        let mut spare = available - (actions + NAME_FLOOR) * scale;
        let mut admit = |width: f32| -> bool {
            let width = width * scale;
            if spare >= width {
                spare -= width;
                true
            } else {
                false
            }
        };
        let date = admit(COLUMN_DATE);
        let size = admit(COLUMN_SIZE);
        let version = admit(COLUMN_VERSION);
        let status = admit(COLUMN_STATUS);
        let owner = admit(COLUMN_OWNER);
        Self {
            owner,
            date,
            version,
            size,
            status,
            compact_actions,
        }
    }
}
