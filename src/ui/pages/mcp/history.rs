//! MCP call history.

use super::prelude::*;
use super::state::*;
use super::render::*;
use gpui_kit::component::table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow};

pub(super) fn history_group(
    view: &AppView,
    records: &[McpCallRecord],
    layout: &Layout,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let lang = view.lang;
    let mut tools: Vec<String> = Vec::new();
    for record in records {
        if !tools.contains(&record.tool) {
            tools.push(record.tool.clone());
        }
    }
    tools.sort();

    let result_control = segmented(
        "mcp-result-filter",
        vec![
            (
                "mcp-result-all",
                pick(lang, "全部结果", "All results"),
                view.mcp_page.result_filter == ResultFilter::All,
            ),
            (
                "mcp-result-ok",
                pick(lang, "成功", "Succeeded"),
                view.mcp_page.result_filter == ResultFilter::Success,
            ),
            (
                "mcp-result-fail",
                pick(lang, "失败", "Failed"),
                view.mcp_page.result_filter == ResultFilter::Failure,
            ),
        ],
        cx.listener(|this, index: &usize, _, cx| {
            this.mcp_page.result_filter = match *index {
                0 => ResultFilter::All,
                1 => ResultFilter::Success,
                _ => ResultFilter::Failure,
            };
            cx.notify();
        }),
    );

    let mut tool_options: Vec<(String, bool)> = vec![(
        pick(lang, "全部工具", "All tools").to_string(),
        view.mcp_page.tool_filter.is_none(),
    )];
    tool_options.extend(tools.iter().map(|tool| {
        (
            tool.clone(),
            view.mcp_page.tool_filter.as_deref() == Some(tool.as_str()),
        )
    }));
    let filter_tools = tools.clone();
    let tool_control = select_menu(
        &view.selects,
        "mcp-tool-filter",
        pick(lang, "工具", "Tool"),
        tool_options,
        window,
        cx,
        move |index, this, _, cx| {
            this.mcp_page.tool_filter = index
                .checked_sub(1)
                .and_then(|position| filter_tools.get(position))
                .cloned();
            cx.notify();
        },
    );

    let filtered: Vec<&McpCallRecord> = records
        .iter()
        .rev()
        .filter(|record| match view.mcp_page.result_filter {
            ResultFilter::All => true,
            ResultFilter::Success => record.ok,
            ResultFilter::Failure => !record.ok,
        })
        .filter(|record| match &view.mcp_page.tool_filter {
            Some(tool) => &record.tool == tool,
            None => true,
        })
        .collect();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(group(pick(lang, "调用记录", "Call history"), layout, None))
        .child(row(
            pick(lang, "结果", "Result"),
            "",
            result_control,
            layout,
        ))
        .child(row(
            pick(lang, "工具", "Tool"),
            "",
            tool_control,
            layout,
        ))
        .child(history_table(lang, &filtered, layout))
        .into_any_element()
}

const HISTORY_TIME_WIDTH: f32 = 160.0;
const HISTORY_TOOL_WIDTH: f32 = 220.0;

fn history_table(lang: Lang, records: &[&McpCallRecord], layout: &Layout) -> AnyElement {
    let empty = if records.is_empty() {
        pick(lang, "暂无调用记录", "No calls yet")
    } else {
        pick(lang, "没有符合筛选条件的调用", "No calls match this filter")
    };
    if records.is_empty() {
        return group(empty, layout, None).into_any_element();
    }
    let body = TableBody::new().children(
        records
            .iter()
            .enumerate()
            .map(|(index, record)| history_row(lang, index, record, layout)),
    );
    let table = Table::new()
        .accessibility_label(pick(lang, "MCP 调用历史", "MCP call history"));
    if layout.narrow {
        return table.child(body).into_any_element();
    }
    let header = TableHeader::new().child(
        TableRow::new()
            .child(TableHead::new().w(px(HISTORY_TIME_WIDTH)).child(styled_text(
                pick(lang, "时间", "Time"), TextKind::Small, theme::MUTED(), false,
            )))
            .child(TableHead::new().w(px(HISTORY_TOOL_WIDTH)).child(styled_text(
                pick(lang, "工具", "Tool"), TextKind::Small, theme::MUTED(), false,
            )))
            .child(TableHead::new().child(styled_text(
                pick(lang, "结果", "Result"), TextKind::Small, theme::MUTED(), false,
            ))),
    );
    table.child(header).child(body).into_any_element()
}

fn history_result(lang: Lang, index: usize, record: &McpCallRecord) -> Div {
    let (result, color) = if record.ok {
        (pick(lang, "成功", "Success"), theme::GREEN())
    } else {
        (pick(lang, "失败", "Failed"), theme::RED())
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .child(dot(color, 6.0))
        .child(
            styled_text(result, TextKind::Body, color, false)
                .id(format!("mcp-history-result-{index}")),
        )
}

pub(super) fn history_row(
    lang: Lang,
    index: usize,
    record: &McpCallRecord,
    layout: &Layout,
) -> TableRow {
    if layout.narrow {
        return TableRow::new().child(
            TableCell::new()
                .col_span(3)
                .w_full()
                .min_w(px(0.0))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap_2()
                        .py_2()
                        .child(
                            styled_text(
                                mcp::format_call_time(&record.at),
                                TextKind::Small,
                                theme::MUTED(),
                                false,
                            )
                            .id(format!("mcp-history-time-{index}")),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    styled_text(
                                        record.tool.clone(),
                                        TextKind::Body,
                                        theme::TEXT(),
                                        false,
                                    )
                                    .id(format!("mcp-history-tool-{index}")),
                                )
                                .child(
                                    styled_text(
                                        record.detail.clone(),
                                        TextKind::Small,
                                        theme::MUTED(),
                                        false,
                                    )
                                    .id(format!("mcp-history-detail-{index}")),
                                ),
                        )
                        .child(history_result(lang, index, record)),
                ),
        );
    }
    TableRow::new()
        .child(
            TableCell::new()
                .w(px(HISTORY_TIME_WIDTH))
                .flex_shrink_0()
                .child(
                    styled_text(
                        mcp::format_call_time(&record.at),
                        TextKind::Small,
                        theme::MUTED(),
                        false,
                    )
                    .id(format!("mcp-history-time-{index}")),
                ),
        )
        .child(
            TableCell::new()
                .w(px(HISTORY_TOOL_WIDTH))
                .flex_shrink_0()
                .min_w_0()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            styled_text(
                                record.tool.clone(),
                                TextKind::Body,
                                theme::TEXT(),
                                false,
                            )
                            .id(format!("mcp-history-tool-{index}")),
                        )
                        .child(
                            styled_text(
                                record.detail.clone(),
                                TextKind::Small,
                                theme::MUTED(),
                                false,
                            )
                            .id(format!("mcp-history-detail-{index}")),
                        ),
                ),
        )
        .child(
            TableCell::new().child(history_result(lang, index, record)),
        )
}