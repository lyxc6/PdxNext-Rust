//! MCP client connection settings.

use super::prelude::*;
use super::state::*;
use super::render::*;
use super::editor::*;

pub(super) fn client_group(
    view: &mut AppView,
    program: &std::path::Path,
    keys: &[KeyInfo],
    layout: &Layout,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let lang = view.lang;
    let motion_resolution = motion::resolution(
        &view.settings.ui_motion,
        view.prefs.reduced_motion || cx.reduce_motion(),
    );
    let clients = mcp::supported_clients();
    let client = view.mcp_page.client;
    let client_name = clients[client];
    let has_key = client_has_usable_key(keys, client_name);
    let wants_key = view.mcp_page.use_key_template;
    let with_key = wants_key && has_key;
    let template = mcp::client_config(client_name, program, &view.data_root, with_key);

    let client_control = select_menu(
        &view.selects,
        "mcp-client",
        pick(lang, "客户端", "Client"),
        clients
            .iter()
            .enumerate()
            .map(|(index, name)| (name.to_string(), client == index))
            .collect(),
        window,
        cx,
        move |index, this, _, cx| {
            this.mcp_page.client = index;
            cx.notify();
        },
    );

    let mode_control = segmented(
        "mcp-access-mode",
        vec![
            ("mcp-mode-key", pick(lang, "带密钥", "With key"), wants_key),
            (
                "mcp-mode-keyless",
                pick(lang, "免密只读", "Keyless read-only"),
                !wants_key,
            ),
        ],
        cx.listener(|this, index: &usize, _, cx| {
            this.mcp_page.use_key_template = *index == 0;
            cx.notify();
        }),
    );
    let config_open = view.mcp_page.config_open;
    let config_key = motion::MotionSlot::key("mcp-config-reveal", config_open);
    let config_run = view
        .mcp_page
        .config_motion
        .advance(config_key, if config_open { 1.0 } else { 0.0 });
    let config = config_run.animate(
        motion::MotionSpec::fade_slide(6.0),
        motion_resolution,
        block_row(
            pick(lang, "配置模板", "Configuration"),
            pick(
                lang,
                "复制后合并到上面的配置文件。",
                "Copy it, then merge it into the file above.",
            ),
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .font_family(theme::typography().mono_family.clone())
                        .text_xs()
                        .text_color(gpui::rgb(theme::MUTED()))
                        .child(template.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(
                            crate::ui::shared::kit_button("mcp-copy-config", crate::ui::shared::ButtonKind::Secondary)
                                .label(pick(lang, "复制配置", "Copy configuration"))
                                .on_click(cx.listener({
                                    let template = template.clone();
                                    move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            template.clone(),
                                        ));
                                        this.notify_toast(
                                            pick(
                                                this.lang,
                                                "客户端配置已复制",
                                                "Client configuration copied",
                                            ),
                                            Tone::Green,
                                            cx,
                                        );
                                    }
                                })),
                        ),
                ),
        ),
        move |content, value| {
            let content = content.opacity(value);
            if motion_resolution == motion::MotionResolution::Animate {
                content.mt(px(6.0 * (1.0 - value)))
            } else {
                content
            }
        },
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(group(
            pick(lang, "客户端配置", "Client configuration"),
            layout,
            Some(
                crate::ui::shared::kit_button("mcp-config-disclosure", crate::ui::shared::ButtonKind::Ghost)
                    .label(if config_open {
                        pick(lang, "收起配置", "Hide configuration")
                    } else {
                        pick(lang, "展开配置", "Show configuration")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mcp_page.config_open = !this.mcp_page.config_open;
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
        ))
        .child(row(
            pick(lang, "客户端", "Client"),
            pick(
                lang,
                "选择要接入的 AI 客户端。",
                "Pick the AI client to connect.",
            ),
            client_control,
            layout,
        ))
        .child(row(
            pick(lang, "配置位置", "Config file"),
            "",
            styled_text(CLIENT_PATHS[client], TextKind::Body, theme::MUTED(), false)
                .id("mcp-config-path"),
            layout,
        ))
        .child(row(
            pick(lang, "接入方式", "Access mode"),
            pick(
                lang,
                "带密钥需要先创建客户端密钥；没有可用密钥时模板为免密只读。",
                "With key needs a client key first; without one the template stays keyless.",
            ),
            mode_control,
            layout,
        ))
        .when(wants_key && !has_key, |panel| {
            panel.child(row(
                pick(lang, "客户端密钥", "Client key"),
                pick(
                    lang,
                    "该客户端还没有可用密钥，模板暂按免密只读生成。先新建密钥再复制。",
                    "No usable key for this client yet, so the template stays keyless. Create a key first.",
                ),
                crate::ui::shared::kit_button("mcp-client-new-key", crate::ui::shared::ButtonKind::Secondary)
                    .label(pick(lang, "新建密钥", "New key"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.mcp_page.editor_open = true;
                        this.mcp_page.editing = None;
                        this.mcp_page.draft_capabilities = vec![Capability::BrowseGames];
                        this.mcp_page.draft_expires_at = None;
                        cx.notify();
                    })),
                layout,
            ))
        })
        .child(
            Collapsible::new()
                .when(
                    motion_resolution == motion::MotionResolution::Animate,
                    |panel| panel.motion_id("mcp-config-reveal"),
                )
                .open(config_open)
                .content(config),
        )
        .child(block_row(
            pick(lang, "程序与数据", "Program and data"),
            "",
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    styled_text(
                        format!("{} {}", pick(lang, "辅助程序", "Helper"), program.display()),
                        TextKind::Small,
                        theme::MUTED(),
                        false,
                    )
                    .id("mcp-program-path"),
                )
                .child(
                    styled_text(
                        format!(
                            "{} {}",
                            pick(lang, "数据根", "Data root"),
                            view.data_root.display()
                        ),
                        TextKind::Small,
                        theme::MUTED(),
                        false,
                    )
                    .id("mcp-data-root"),
                ),
        ))
        .into_any_element()
}
