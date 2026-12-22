//! MCP local service controls.

use super::prelude::*;
use super::state::*;
use super::render::*;

pub(super) fn service_group(
    view: &mut AppView,
    program: &std::path::Path,
    layout: &Layout,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let lang = view.lang;
    let mcp_enabled = view.settings.mcp_enabled;
    let keyless_reads = view.settings.mcp_legacy_read_only;
    let write_tools = view.settings.mcp_read_write_enabled;
    let motion_resolution = motion::resolution(
        &view.settings.ui_motion,
        view.prefs.reduced_motion || cx.reduce_motion(),
    );
    let service_label = pick(lang, "启用 MCP 服务", "Enable MCP service");
    let keyless_label = pick(lang, "允许免密读取", "Allow keyless reads");
    let write_label = pick(lang, "允许写入工具", "Allow write tools");
    let (state, color, target) = if !program.is_file() {
        (
            pick(lang, "缺少 pdxnext-mcp.exe", "pdxnext-mcp.exe is missing"),
            theme::RED(),
            0.0,
        )
    } else if mcp_enabled {
        (
            pick(lang, "已启用 · 客户端按需拉起", "Enabled · started on demand"),
            theme::GREEN(),
            1.0,
        )
    } else {
        (pick(lang, "已停用", "Disabled"), theme::MUTED(), 0.0)
    };
    let status_key =
        motion::MotionSlot::key("mcp-service-state", (program.is_file(), mcp_enabled));
    let status_run = view.mcp_page.service_motion.advance(status_key, target);
    let status = status_run.animate(
        motion::MotionSpec::fade_slide(4.0),
        motion_resolution,
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(dot(color, 6.0))
            .child(
                styled_text(state, TextKind::Body, theme::MUTED(), false)
                    .id("mcp-service-state-label"),
            ),
        move |status, value| {
            let status = status.opacity(0.55 + 0.45 * value);
            if motion_resolution == motion::MotionResolution::Animate {
                status.relative().top(px(4.0 * (1.0 - value)))
            } else {
                status
            }
        },
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1()
        .child(group(pick(lang, "服务与访问", "Service & access"), layout, None))
        .child(row(
            pick(lang, "服务状态", "Service state"),
            pick(
                lang,
                "客户端在首次调用时拉起辅助进程。",
                "The client starts the helper on the first call.",
            ),
            status,
            layout,
        ))
        .child(row(
            service_label,
            pick(
                lang,
                "关闭后所有调用立即被拒绝。",
                "Turning this off rejects every call.",
            ),
            toggle(
                "mcp-enabled",
                service_label,
                mcp_enabled,
                cx.listener(|this, next: &bool, _, cx| {
                    let next = *next;
                    this.persist_settings(
                        move |settings| settings.mcp_enabled = next,
                        "服务设置已保存",
                        "Service setting saved",
                        cx,
                    );
                }),
            ),
            layout,
        ))
        .child(row(
            keyless_label,
            pick(
                lang,
                "兼容试用：没有密钥的客户端只能读取。",
                "Compatibility mode: clients without a key can only read.",
            ),
            toggle(
                "mcp-keyless",
                keyless_label,
                keyless_reads,
                cx.listener(|this, next: &bool, _, cx| {
                    let next = *next;
                    this.persist_settings(
                        move |settings| settings.mcp_legacy_read_only = next,
                        "读取权限已保存",
                        "Read access saved",
                        cx,
                    );
                }),
            ),
            layout,
        ))
        .child(row(
            write_label,
            pick(
                lang,
                "总开关，仍需密钥本身带有写权限。",
                "Master switch; the key still needs its own write capability.",
            ),
            toggle(
                "mcp-read-write",
                write_label,
                write_tools,
                cx.listener(|this, next: &bool, _, cx| {
                    let next = *next;
                    this.persist_settings(
                        move |settings| settings.mcp_read_write_enabled = next,
                        "写入权限已保存",
                        "Write access saved",
                        cx,
                    );
                }),
            ),
            layout,
        ))
        .into_any_element()
}
