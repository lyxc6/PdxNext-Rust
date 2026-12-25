//! MCP capability key list.

use gpui_kit::component::tag::Tag;
use gpui_kit::component::Sizable as _;
use super::prelude::*;
use super::state::*;
use super::render::*;
use super::editor::*;

pub(super) fn keys_group(
    view: &AppView,
    keys: &[KeyInfo],
    keys_error: Option<&str>,
    layout: &Layout,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let lang = view.lang;
    let mut section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(group(
            pick(lang, "访问密钥", "Access keys"),
            layout,
            Some(
                crate::ui::shared::kit_button("mcp-new-key", crate::ui::shared::ButtonKind::Secondary)
                    .label(pick(lang, "新建密钥", "New key"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mcp_page.editor_open = true;
                        this.mcp_page.editing = None;
                        this.mcp_page.draft_capabilities = vec![Capability::BrowseGames];
                        this.mcp_page.draft_expires_at = None;
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
        ));

    if let Some(error) = keys_error {
        section = section.child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .py_2()
                .child(dot(theme::RED(), 6.0))
                .child(
                    styled_text(
                        format!(
                            "{} {error}",
                            pick(lang, "密钥文件无法读取：", "Cannot read the key store:")
                        ),
                        TextKind::Small,
                        theme::RED(),
                        false,
                    )
                    .id("mcp-keys-error"),
                ),
        );
    } else if keys.is_empty() && view.settings.mcp_access_key_sha256.is_none() {
        section = section.child(
            muted(pick(
                lang,
                "还没有密钥。新建一把只读密钥即可让客户端连上。",
                "No keys yet. Create a read-only key to let a client connect.",
            ))
            .id("mcp-keys-empty"),
        );
    }

    for key in keys {
        section = section.child(key_row(view, key, cx));
    }

    if view.settings.mcp_access_key_sha256.is_some() {
        let label = view
            .settings
            .mcp_key_label
            .clone()
            .unwrap_or_else(|| pick(lang, "旧版全局密钥", "Legacy global key").to_string());
        section = section.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .py_3()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(dot(theme::GREEN(), 6.0))
                                .child(
                                    styled_text(label, TextKind::Body, theme::TEXT(), false)
                                        .id("mcp-legacy-label"),
                                )
                                .child(
                                    div()
                                        .id("mcp-legacy-badge")
                                        .child(
                                            Tag::secondary()
                                                .small()
                                                .child(pick(lang, "旧版全局密钥", "Legacy global key")),
                                        ),
                                ),
                        )
                        .child(
                            crate::ui::shared::kit_button("mcp-legacy-key-revoke", crate::ui::shared::ButtonKind::Ghost)
                                .label(pick(lang, "撤销", "Revoke"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    match mcp::revoke_access_key(&this.settings_store) {
                                        Ok(settings) => {
                                            this.settings = settings;
                                            this.notify_toast(
                                                pick(
                                                    this.lang,
                                                    "旧版密钥已撤销",
                                                    "Legacy key revoked",
                                                ),
                                                Tone::Green,
                                                cx,
                                            );
                                        }
                                        Err(error) => {
                                            this.notify_toast(error.to_string(), Tone::Red, cx)
                                        }
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    styled_text(
                        pick(
                            lang,
                            "旧版设置里的全局密钥仍可访问服务，且不受下方逐密钥能力约束。建议撤销并改用逐密钥授权。",
                            "The global key stored in the old settings still reaches the service without per-key limits. Revoke it and use per-client keys.",
                        ),
                        TextKind::Small,
                        theme::MUTED(),
                        false,
                    )
                    .id("mcp-legacy-desc"),
                ),
        );
    }

    if view.mcp_page.editor_open {
        section = section.child(key_editor(view, layout, window, cx));
    }
    if let Some(key) = view.mcp_page.new_key.clone() {
        section = section.child(
            block_row(
                pick(lang, "一次性密钥", "One-time key"),
                pick(
                    lang,
                    "只显示这一次，磁盘上只保存摘要。",
                    "Shown once. Only a digest is stored on disk.",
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
                            .text_sm()
                            .text_color(gpui::rgb(theme::ACCENT()))
                            .child(key),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .child(
                                crate::ui::shared::kit_button("mcp-copy-key", crate::ui::shared::ButtonKind::Primary)
                                    .label(pick(lang, "复制密钥", "Copy key"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(key) = this.mcp_page.new_key.clone() {
                                            cx.write_to_clipboard(ClipboardItem::new_string(key));
                                            this.notify_toast(
                                                pick(this.lang, "密钥已复制", "Key copied"),
                                                Tone::Green,
                                                cx,
                                            );
                                        }
                                    })),
                            )
                            .child(
                                crate::ui::shared::kit_button("mcp-dismiss-key", crate::ui::shared::ButtonKind::Ghost)
                                    .label(pick(lang, "完成", "Done"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.mcp_page.clear_key_preview();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element(),
        );
    }

    section.into_any_element()
}

pub(super) fn key_row(view: &AppView, key: &KeyInfo, cx: &mut Context<AppView>) -> Div {
    let lang = view.lang;
    let id = key.id.clone();
    let capability_set = key.grant.capabilities.clone();
    let expires_at = key.grant.expires_at;
    let enabled = key.grant.enabled;
    let expired = key.grant.expired();
    let capability_labels: Vec<&'static str> = key
        .grant
        .capabilities
        .iter()
        .map(|capability| capability.label(lang))
        .collect();
    let (state, state_color) = if expired {
        (pick(lang, "已过期", "Expired"), theme::RED())
    } else if !enabled {
        (pick(lang, "已停用", "Disabled"), theme::MUTED())
    } else {
        (pick(lang, "生效中", "Active"), theme::GREEN())
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .py_3()
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_x_3()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(dot(state_color, 6.0))
                        .child(
                            styled_text(
                                key.grant.label.clone(),
                                TextKind::Body,
                                theme::TEXT(),
                                false,
                            )
                            .id(format!("mcp-key-label-{id}")),
                        )
                        .child(
                            styled_text(state, TextKind::Small, state_color, false)
                                .id(format!("mcp-key-state-{id}")),
                        ),
                )
                .child(
                    styled_text(
                        expiry_text(lang, expires_at),
                        TextKind::Small,
                        theme::MUTED(),
                        false,
                    )
                    .id(format!("mcp-key-expiry-{id}")),
                ),
        )
        .child(
            styled_text(
                capability_labels.join(" · "),
                TextKind::Small,
                theme::MUTED(),
                false,
            )
            .id(format!("mcp-key-caps-{id}")),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .child(
                    crate::ui::shared::kit_button(format!("mcp-key-permissions-{id}"), crate::ui::shared::ButtonKind::Ghost)
                        .label(pick(lang, "权限", "Permissions"))
                        .on_click(cx.listener({
                            let id = id.clone();
                            let capability_set = capability_set.clone();
                            move |this, _, _, cx| {
                                this.mcp_page.editor_open = true;
                                this.mcp_page.editing = Some(id.clone());
                                this.mcp_page.draft_capabilities = capability_set.clone();
                                this.mcp_page.draft_expires_at = expires_at;
                                cx.notify();
                            }
                        })),
                )
                .child(
                    crate::ui::shared::kit_button(format!("mcp-key-toggle-{id}"), crate::ui::shared::ButtonKind::Ghost)
                        .label(if enabled {
                            pick(lang, "停用", "Disable")
                        } else {
                            pick(lang, "启用", "Enable")
                        })
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, _, cx| {
                                let grant = this.mcp_page.keys
                                    .iter()
                                    .find(|entry| entry.id == id)
                                    .map(|entry| entry.grant.clone());
                                if let Some(mut grant) = grant {
                                    grant.enabled = !grant.enabled;
                                    start_key_write(
                                        this,
                                        cx,
                                        KeyWrite::SetEnabled {
                                            id: id.clone(),
                                            grant,
                                        },
                                    );
                                }
                            }
                        })),
                )
                .child(
                    crate::ui::shared::kit_button(format!("mcp-key-rotate-{id}"), crate::ui::shared::ButtonKind::Ghost)
                        .label(pick(lang, "轮换", "Rotate"))
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, window, cx| {
                                confirm_key_action(this, window, cx, &id, KeyAction::Rotate);
                            }
                        })),
                )
                .child(
                    crate::ui::shared::kit_button(format!("mcp-key-revoke-{id}"), crate::ui::shared::ButtonKind::Ghost)
                        .label(pick(lang, "撤销", "Revoke"))
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, window, cx| {
                                confirm_key_action(this, window, cx, &id, KeyAction::Revoke);
                            }
                        })),
                ),
        )
}

pub(super) fn expiry_text(lang: Lang, expires_at: Option<u64>) -> String {
    match expires_at {
        Some(expires_at) => format!(
            "{} {}",
            pick(lang, "到期", "Expires"),
            mcp::format_call_time(&expires_at.to_string())
        ),
        None => pick(lang, "长期有效", "No expiry").to_string(),
    }
}
