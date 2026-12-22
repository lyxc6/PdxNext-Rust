//! MCP key editor and validation.

use super::prelude::*;
use super::state::*;
use super::render::*;

/// Confirms a destructive key action in the official alert dialog.
pub(super) fn confirm_key_action(
    view: &AppView,
    window: &mut Window,
    cx: &mut Context<AppView>,
    id: &str,
    action: KeyAction,
) {
    let lang = view.lang;
    let key_id = id.to_string();
    let label = view.mcp_page.keys
        .iter()
        .find(|key| key.id == key_id)
        .map(|key| key.grant.label.clone())
        .unwrap_or_else(|| key_id.clone());
    let (title, prompt, confirm, variant) = match action {
        KeyAction::Rotate => (
            pick(lang, "轮换密钥", "Rotate key"),
            pick(
                lang,
                "轮换后旧密钥立即失效，客户端需要更新配置。",
                "Rotating invalidates the current key right away; clients need new configuration.",
            ),
            pick(lang, "轮换", "Rotate"),
            ButtonVariant::Primary,
        ),
        KeyAction::Revoke => (
            pick(lang, "撤销密钥", "Revoke key"),
            pick(
                lang,
                "撤销后该客户端立即失去访问权限。",
                "Revoking removes this client's access immediately.",
            ),
            pick(lang, "撤销", "Revoke"),
            ButtonVariant::Danger,
        ),
    };
    let weak = cx.weak_entity();
    window.open_alert_dialog(cx, move |alert, _, _| {
        let weak = weak.clone();
        let key_id = key_id.clone();
        alert
            .confirm()
            .title(title)
            .description(Label::new(format!("{label} · {prompt}")).id("mcp-confirm-description"))
            .ok_text(confirm)
            .ok_variant(variant)
            .cancel_text(pick(lang, "取消", "Cancel"))
            .on_ok(move |_, _, app| {
                let key_id = key_id.clone();
                let _ = weak.update(app, |this, cx| {
                    match action {
                        KeyAction::Rotate => start_key_write(
                            this,
                            cx,
                            KeyWrite::Rotate { id: key_id },
                        ),
                        KeyAction::Revoke => start_key_write(
                            this,
                            cx,
                            KeyWrite::Revoke { id: key_id },
                        ),
                    }
                });
                true
            })
    });
}

/// Writes the edited grant back. Edits apply immediately, so there is no save
/// button for an existing key.
pub(super) fn apply_draft(view: &mut AppView, cx: &mut Context<AppView>) {
    let Some(id) = view.mcp_page.editing.clone() else {
        return;
    };
    let capabilities = view.mcp_page.draft_capabilities.clone();
    let expires_at = view.mcp_page.draft_expires_at;
    let existing = view.mcp_page.keys
        .iter()
        .find(|key| key.id == id);
    let Some(existing) = existing else {
        view.notify_toast(
            pick(view.lang, "密钥已被移除", "The key was removed"),
            Tone::Red,
            cx,
        );
        return;
    };
    let grant = KeyGrant {
        label: existing.grant.label.clone(),
        capabilities,
        enabled: existing.grant.enabled,
        expires_at,
    };
    start_key_write(
        view,
        cx,
        KeyWrite::UpdatePermissions { id, grant },
    );
}

pub(super) fn key_editor(
    view: &AppView,
    layout: &Layout,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let lang = view.lang;
    let editing = view.mcp_page.editing.clone();
    let mut capability_rows = div().w_full().flex().flex_col();
    for capability in Capability::ALL {
        let label = capability.label(lang);
        let enabled = view.mcp_page.draft_capabilities.contains(&capability);
        capability_rows = capability_rows.child(row(
            label,
            "",
            toggle(
                format!("mcp-capability-{capability:?}"),
                label,
                enabled,
                cx.listener(move |this, _next: &bool, _, cx| {
                    let mut capabilities = this.mcp_page.draft_capabilities.clone();
                    if capabilities.contains(&capability) {
                        if capabilities.len() == 1 {
                            this.notify_toast(
                                pick(
                                    this.lang,
                                    "密钥至少保留一项能力",
                                    "A key needs at least one capability",
                                ),
                                Tone::Gold,
                                cx,
                            );
                            cx.notify();
                            return;
                        }
                        capabilities.retain(|item| *item != capability);
                    } else {
                        capabilities.push(capability);
                    }
                    this.mcp_page.draft_capabilities = capabilities;
                    apply_draft(this, cx);
                    cx.notify();
                }),
            ),
            layout,
        ));
    }

    let expiries = [Expiry::Never, Expiry::Days7, Expiry::Days30, Expiry::Days90];
    let shown_expiry = view.mcp_page.draft_expiry();
    let expiry_control = select_menu(
        &view.selects,
        "mcp-expiry",
        pick(lang, "有效期", "Expiry"),
        expiries
            .iter()
            .map(|expiry| {
                (
                    expiry.label(lang).to_string(),
                    *expiry == shown_expiry,
                )
            })
            .collect(),
        window,
        cx,
        move |index, this, _, cx| {
            if let Some(expiry) = expiries.get(index) {
                let before = this.mcp_page.draft_expires_at;
                this.mcp_page.set_draft_expiry(*expiry);
                if this.mcp_page.draft_expires_at == before {
                    cx.notify();
                    return;
                }
                apply_draft(this, cx);
                cx.notify();
            }
        },
    );

    let mut actions = div().flex().flex_row().flex_wrap().gap_2();
    if editing.is_none() {
        actions = actions.child(
            crate::ui::shared::kit_button("mcp-editor-create", crate::ui::shared::ButtonKind::Primary)
                .label(pick(lang, "生成密钥", "Create key"))
                .on_click(cx.listener(|this, _, _, cx| create_key(this, cx))),
        );
    }
    actions = actions.child(
        crate::ui::shared::kit_button("mcp-editor-close", crate::ui::shared::ButtonKind::Ghost)
            .label(pick(lang, "完成", "Done"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.mcp_page.editor_open = false;
                this.mcp_page.editing = None;
                cx.notify();
            })),
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .py_3()
        .child(
            styled_text(
                if editing.is_some() {
                    pick(lang, "编辑密钥权限", "Edit key permissions")
                } else {
                    pick(lang, "新建密钥权限", "New key permissions")
                },
                TextKind::Body,
                theme::TEXT(),
                false,
            )
            .id("mcp-editor-title"),
        )
        .child(
            muted(pick(
                lang,
                "写入能力还需要在“允许写入工具”中开启。",
                "Write capabilities also need the master write switch.",
            ))
            .id("mcp-editor-write-note"),
        )
        .child(capability_rows)
        .child(row(
            pick(lang, "有效期", "Expiry"),
            "",
            expiry_control,
            layout,
        ))
        .child(actions)
        .into_any_element()
}

pub(super) fn create_key(view: &mut AppView, cx: &mut Context<AppView>) {
    if view.mcp_page.draft_capabilities.is_empty() {
        view.notify_toast(
            pick(
                view.lang,
                "至少选择一项能力",
                "Pick at least one capability",
            ),
            Tone::Gold,
            cx,
        );
        return;
    }
    let client = mcp::supported_clients()[view.mcp_page.client];
    let label = unique_label(view, client);
    let grant = KeyGrant {
        label,
        capabilities: view.mcp_page.draft_capabilities.clone(),
        enabled: true,
        expires_at: view.mcp_page.draft_expires_at,
    };
    start_key_write(view, cx, KeyWrite::Create { grant });
}

/// Keeps client names unique so several keys can target the same client.
pub(super) fn unique_label(view: &AppView, client: &str) -> String {
    let existing = &view.mcp_page.keys;
    if !existing.iter().any(|key| key.grant.label == client) {
        return client.to_string();
    }
    for index in 2..100 {
        let candidate = format!("{client} {index}");
        if !existing.iter().any(|key| key.grant.label == candidate) {
            return candidate;
        }
    }
    client.to_string()
}

/// Whether any key belongs to this client and could authenticate right now.
pub(super) fn client_has_usable_key(keys: &[KeyInfo], client_name: &str) -> bool {
    keys.iter().any(|key| {
        key.grant.label.starts_with(client_name) && key.grant.enabled && !key.grant.expired()
    })
}
