//! Real LAN / Virtual-LAN Multiplayer Lobby UI.
//!
//! Two clear states:
//! 1. **Lobby Home** (not in a room): Create Room, Join Room (by IP:port), and
//!    live Nearby Rooms discovered via LAN / virtual-LAN UDP broadcast.
//! 2. **Active Room** (inside a room): Room header + copyable address, live
//!    player roster (Host crown, RTT ping, automatic Mod/DLC/version check,
//!    Ready badge), Ready toggle, and a big Launch Game button.
//!
//! Secondary utilities (save checksums, manual compare, network probe) stay
//! tucked inside the collapsed "More tools" footer.

use gpui_kit::component::alert::Alert;
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::Sizable;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::multiplayer::{HostSuitability, LobbyRole, LobbySnapshot, TunnelToolId};
use crate::ui::shared::{
    action_button, card, dot, loading_state, mono_muted, mono_text, muted, pick, styled_text,
    ButtonKind, Lang, TextKind,
};
use crate::ui::shell::AppView;
use crate::ui::theme;

use super::actions::snapshot_purpose;

pub(crate) fn render(app: &mut AppView, _window: &mut Window, cx: &mut Context<AppView>) -> AnyElement {
    let lang = app.lang;
    if app.active_game().is_none() {
        return app.page_shell(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_3()
                .child(muted(pick(
                    lang,
                    "先在游戏库选一款游戏，就可以创建或加入联机房间。",
                    "Select a game in your library first to host or join a lobby.",
                )))
                .child(app.no_game_empty(cx))
                .into_any_element(),
        );
    }

    let mut stack = div().w_full().flex().flex_col().gap_3();

    if let Some(error) = app.multiplayer.error.clone() {
        stack = stack.child(Alert::error("mp-error", error).w_full());
    }

    if let Some(snapshot) = app.multiplayer.lobby_snapshot.clone() {
        stack = stack.child(render_active_room(app, &snapshot, lang, cx));
    } else {
        stack = stack.child(render_lobby_home(app, lang, cx));
    }

    stack = stack.child(render_advanced_tools(app, lang, cx));
    app.page_shell(stack.into_any_element())
}

// ---------------------------------------------------------------------------
// State 1: Lobby Home (Create / Join / Nearby Rooms)
// ---------------------------------------------------------------------------
fn render_lobby_home(app: &mut AppView, lang: Lang, cx: &mut Context<AppView>) -> AnyElement {
    let game = app.active_game().unwrap();
    let page = &app.multiplayer;
    let debug_on = app
        .multiplayer_backend_info()
        .is_some_and(|i| i.debug_mode_detected);

    // Compact header with active game, nickname input and scan button
    let header = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .flex_wrap()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    styled_text(
                        format!("{}  {}", game.display_name, game.version),
                        TextKind::H2,
                        theme::TEXT(),
                        true,
                    )
                    .id("mp-lobby-game"),
                )
                .when(debug_on, |this| {
                    this.child(
                        Tag::warning()
                            .small()
                            .child(pick(lang, "调试模式已开", "Debug mode on").to_string()),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    styled_text(pick(lang, "昵称", "Name"), TextKind::Small, theme::MUTED(), false)
                        .id("mp-nick-lbl"),
                )
                .child(div().w(px(140.0)).child(Input::new(&page.nickname_input)))
                .child(action_button(
                    "mp-scan-rooms",
                    if page.discovering {
                        pick(lang, "搜索中…", "Scanning…")
                    } else {
                        pick(lang, "刷新附近房间", "Refresh rooms")
                    },
                    ButtonKind::Secondary,
                    cx.listener(|this, _, _, cx| this.multiplayer_scan_rooms(cx)),
                )),
        );

    // Two clear side-by-side action cards: Host / Join (PRIMARY FIRST!)
    let host_card = card()
        .w_full()
        .h_full()
        .gap_3()
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    styled_text(pick(lang, "创建房间", "Create room"), TextKind::H3, theme::TEXT(), true)
                        .id("mp-host-title"),
                )
                .child(
                    styled_text(
                        pick(lang, "使用当前游戏与模组列表作为房间标准。", "Host using your active game and playset."),
                        TextKind::Small,
                        theme::MUTED(),
                        false,
                    )
                    .id("mp-host-desc"),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w(px(0.0)).child(Input::new(&page.room_name_input)))
                .child(action_button(
                    "mp-btn-host",
                    if page.lobby_busy {
                        pick(lang, "创建中…", "Creating…")
                    } else {
                        pick(lang, "创建", "Host")
                    },
                    ButtonKind::Primary,
                    cx.listener(|this, _, _, cx| this.multiplayer_host_room(cx)),
                )),
        );

    let join_addr = page.join_addr.clone();
    let join_card = card()
        .w_full()
        .h_full()
        .gap_3()
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    styled_text(pick(lang, "加入房间", "Join room"), TextKind::H3, theme::TEXT(), true)
                        .id("mp-join-title"),
                )
                .child(
                    styled_text(
                        pick(lang, "输入房主 IP:端口，或点下方附近房间加入。", "Enter host IP:port or click a room below."),
                        TextKind::Small,
                        theme::MUTED(),
                        false,
                    )
                    .id("mp-join-desc"),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w(px(0.0)).child(Input::new(&page.join_addr_input)))
                .child(action_button(
                    "mp-btn-join",
                    if page.lobby_busy {
                        pick(lang, "加入中…", "Joining…")
                    } else {
                        pick(lang, "加入", "Join")
                    },
                    ButtonKind::Primary,
                    cx.listener(move |this, _, _, cx| this.multiplayer_join_room(join_addr.clone(), cx)),
                )),
        );

    let actions_row = if app.content_width >= 820.0 && !app.narrow {
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_stretch()
            .gap_3()
            .child(div().flex_1().min_w(px(0.0)).child(host_card))
            .child(div().flex_1().min_w(px(0.0)).child(join_card))
            .into_any_element()
    } else {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(host_card)
            .child(join_card)
            .into_any_element()
    };

    // Nearby LAN / virtual-LAN rooms list
    let mut rooms_card = card().child(
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                styled_text(
                    pick(lang, "附近的房间（局域网 / 虚拟局域网）", "Nearby rooms (LAN / virtual LAN)"),
                    TextKind::H3,
                    theme::TEXT(),
                    true,
                )
                .id("mp-nearby-title"),
            )
            .child(
                muted(format!(
                    "{} {}",
                    page.discovered_rooms.len(),
                    pick(lang, "个房间", "rooms")
                ))
                .id("mp-nearby-count"),
            ),
    );

    if page.discovering {
        rooms_card = rooms_card.child(loading_state(pick(
            lang,
            "正在搜索局域网内的房间…",
            "Scanning local network for rooms…",
        )));
    } else if page.discovered_rooms.is_empty() {
        rooms_card = rooms_card.child(
            div()
                .w_full()
                .py_6()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .child(
                    styled_text(
                        pick(lang, "暂未发现附近的房间", "No nearby rooms found yet"),
                        TextKind::Small,
                        theme::TEXT(),
                        true,
                    )
                    .id("mp-no-rooms-title"),
                )
                .child(
                    muted(pick(
                        lang,
                        "在同一 Wi-Fi / 虚拟局域网（Tailscale、WireGuard、ZeroTier）下点「刷新附近房间」，或直接输入房主地址加入。",
                        "Click \"Refresh rooms\" on the same LAN/virtual LAN, or enter a host IP:port above.",
                    ))
                    .id("mp-no-rooms-desc"),
                ),
        );
    } else {
        for (idx, room) in page.discovered_rooms.iter().enumerate() {
            let addr = room.addr.clone();
            rooms_card = rooms_card.child(
                div()
                    .id(("mp-room-row", idx))
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(gpui::rgb(theme::SURFACE_HI()))
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                styled_text(&room.room_name, TextKind::Body, theme::TEXT(), true)
                                    .id(SharedString::from(format!("mp-room-name-{idx}"))),
                            )
                            .child(
                                muted(format!(
                                    "{} · {} {} · {}",
                                    room.host_name, room.game_name, room.game_version, room.addr
                                ))
                                .id(SharedString::from(format!("mp-room-meta-{idx}"))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                Tag::secondary()
                                    .small()
                                    .child(format!("{}/{}", room.player_count, room.max_players)),
                            )
                            .child(action_button(
                                ("mp-room-join", idx),
                                pick(lang, "加入", "Join"),
                                ButtonKind::Primary,
                                cx.listener(move |this, _, _, cx| {
                                    this.multiplayer_join_room(addr.clone(), cx)
                                }),
                            )),
                    ),
            );
        }
    }

    // Compact single-line Virtual-LAN strip (no duplicate tool pills!)
    let (vlan_dot, vlan_text) = if let Some(first) = page.virtual_adapters.first() {
        let ip = first.ipv4.first().map(String::as_str).unwrap_or("—");
        (
            theme::GREEN(),
            match lang {
                Lang::Zh => format!("虚拟局域网优先：{} ({ip})", first.kind),
                Lang::En => format!("Virtual LAN priority: {} ({ip})", first.kind),
            },
        )
    } else {
        (
            theme::MUTED(),
            pick(
                lang,
                "虚拟局域网未连接（建房优先使用 Tailscale / WireGuard / ZeroTier 等地址）",
                "Virtual LAN not connected (Tailscale / WireGuard / ZeroTier preferred)",
            )
            .to_string(),
        )
    };
    let vlan_banner = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3()
        .py_2()
        .rounded_lg()
        .bg(gpui::rgb(theme::SURFACE()))
        .border_1()
        .border_color(gpui::rgb(if page.virtual_adapters.is_empty() {
            theme::BORDER_SOFT()
        } else {
            theme::GREEN()
        }))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(dot(vlan_dot, 8.0))
                .child(
                    styled_text(vlan_text, TextKind::Small, theme::TEXT(), false)
                        .id("mp-vlan-status-line"),
                ),
        )
        .child(action_button(
            "mp-vlan-cfg-toggle",
            if page.show_vlan_config {
                pick(lang, "收起配置", "Hide")
            } else {
                pick(lang, "组网配置", "Configure")
            },
            ButtonKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.multiplayer.show_vlan_config = !this.multiplayer.show_vlan_config;
                if this.multiplayer.show_vlan_config && this.multiplayer.tunnel_tools.is_empty() {
                    this.multiplayer_scan_rooms(cx);
                }
                cx.notify();
            }),
        ));

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_3()
        .child(header)
        .child(actions_row)
        .child(rooms_card)
        .child(vlan_banner)
        .when(page.show_vlan_config, |this| {
            this.child(render_vlan_config_card(app, lang, cx))
        })
        .into_any_element()
}

fn render_vlan_config_card(
    app: &mut AppView,
    lang: Lang,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let page = &app.multiplayer;
    let selected = page.selected_tunnel;
    let tool_status = page
        .tunnel_tools
        .iter()
        .find(|t| t.tool == selected)
        .cloned();

    let mut tabs = div().w_full().flex().flex_row().flex_wrap().gap_2();
    for (idx, tool) in TunnelToolId::ALL.iter().copied().enumerate() {
        let is_sel = tool == selected;
        tabs = tabs.child(action_button(
            ("mp-vlan-tab", idx),
            tool.label(),
            if is_sel {
                ButtonKind::Primary
            } else {
                ButtonKind::Secondary
            },
            cx.listener(move |this, _, _, cx| {
                if this.multiplayer.selected_tunnel != tool {
                    this.multiplayer.selected_tunnel = tool;
                    this.multiplayer.tunnel_output = None;
                    this.multiplayer.wg_check = None;
                    cx.notify();
                }
            }),
        ));
    }

    let mut c = card()
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .flex_wrap()
                .child(
                    styled_text(
                        pick(lang, "虚拟局域网软件配置（按优先级排序）", "Virtual LAN setup (priority order)"),
                        TextKind::H3,
                        theme::TEXT(),
                        true,
                    )
                    .id("mp-vlan-cfg-title"),
                )
                .child(action_button(
                    "mp-vlan-rescan",
                    pick(lang, "重新检测软件与网卡", "Rescan"),
                    ButtonKind::Secondary,
                    cx.listener(|this, _, _, cx| this.multiplayer_scan_rooms(cx)),
                )),
        )
        .child(tabs);

    if let Some(st) = tool_status.as_ref() {
        c = c.child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(if st.installed {
                    Tag::success().small().child(pick(lang, "已安装", "Installed").to_string())
                } else {
                    Tag::secondary().small().child(pick(lang, "未安装", "Not installed").to_string())
                })
                .child(
                    styled_text(st.hint, TextKind::Small, theme::MUTED(), false)
                        .id("mp-vlan-hint"),
                ),
        );
    }

    // Show detected virtual adapters matching this software (live IP & name)
    let matching_adapters: Vec<_> = page
        .virtual_adapters
        .iter()
        .filter(|a| {
            let k = a.kind.to_ascii_lowercase();
            match selected {
                TunnelToolId::Tailscale => k.contains("tailscale"),
                TunnelToolId::WireGuard => k.contains("wireguard"),
                TunnelToolId::ZeroTier => k.contains("zerotier"),
                TunnelToolId::Radmin => k.contains("radmin"),
                TunnelToolId::EasyTier => k.contains("easytier"),
            }
        })
        .collect();
    if !matching_adapters.is_empty() {
        let mut info_box = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(gpui::rgb(theme::SURFACE_HI()))
            .border_1()
            .border_color(gpui::rgb(theme::GREEN()));
        for (i, ad) in matching_adapters.iter().enumerate() {
            let ips = if ad.ipv4.is_empty() {
                "—".to_string()
            } else {
                ad.ipv4.join(", ")
            };
            info_box = info_box.child(
                mono_text(format!("{} · IPv4: {ips}", ad.name))
                    .id(SharedString::from(format!("mp-vlan-ad-{i}")))
                    .text_size(px(theme::typography().helper())),
            );
        }
        c = c.child(info_box);
    }

    // Per-software direct in-launcher controls (no terminal required)
    match selected {
        TunnelToolId::Tailscale => {
            c = c.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(action_button(
                        "mp-ts-up",
                        if page.tunnel_busy {
                            pick(lang, "执行中…", "Working…")
                        } else {
                            pick(lang, "连接 / 登录 Tailscale", "Connect Tailscale")
                        },
                        ButtonKind::Primary,
                        cx.listener(|this, _, _, cx| this.multiplayer_tailscale_up(cx)),
                    ))
                    .child(action_button(
                        "mp-ts-status",
                        pick(lang, "读取实时状态", "Refresh status"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.multiplayer_tailscale_status(cx)),
                    ))
                    .child(action_button(
                        "mp-ts-down",
                        pick(lang, "断开", "Disconnect"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.multiplayer_tailscale_down(cx)),
                    )),
            );
        }
        TunnelToolId::WireGuard => {
            c = c.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(action_button(
                        "mp-wg-import",
                        pick(lang, "导入 .conf 校验", "Validate .conf"),
                        ButtonKind::Primary,
                        cx.listener(|this, _, window, cx| this.multiplayer_import_wg_conf(window, cx)),
                    ))
                    .child(action_button(
                        "mp-wg-save",
                        pick(lang, "保存配置模板", "Save template"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, window, cx| this.multiplayer_save_wg_template(window, cx)),
                    ))
                    .child(action_button(
                        "mp-wg-open",
                        pick(lang, "打开 WireGuard 客户端", "Open WireGuard"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.multiplayer_open_wireguard(cx)),
                    )),
            );
            if let Some(check) = page.wg_check.as_ref() {
                c = c.child(if check.valid {
                    Alert::success("mp-wg-res", check.summary.clone()).w_full()
                } else {
                    Alert::error("mp-wg-res", check.summary.clone()).w_full()
                });
            }
        }
        TunnelToolId::ZeroTier => {
            c = c.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w(px(200.0)).child(Input::new(&page.zt_network_id_input)))
                    .child(action_button(
                        "mp-zt-join",
                        if page.tunnel_busy {
                            pick(lang, "执行中…", "Working…")
                        } else {
                            pick(lang, "加入网络", "Join")
                        },
                        ButtonKind::Primary,
                        cx.listener(|this, _, _, cx| this.multiplayer_zt_join(cx)),
                    ))
                    .child(action_button(
                        "mp-zt-leave",
                        pick(lang, "退出网络", "Leave"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.multiplayer_zt_leave(cx)),
                    ))
                    .child(action_button(
                        "mp-zt-list",
                        pick(lang, "查看已加入网络", "List networks"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.multiplayer_zt_list(cx)),
                    )),
            );
        }
        TunnelToolId::Radmin => {
            c = c.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(action_button(
                        "mp-radmin-open",
                        pick(lang, "打开 Radmin VPN", "Open Radmin VPN"),
                        ButtonKind::Primary,
                        cx.listener(|this, _, _, cx| this.multiplayer_open_radmin(cx)),
                    ))
                    .child(action_button(
                        "mp-radmin-fw",
                        if page.tunnel_busy {
                            pick(lang, "请求确认中…", "Waiting UAC…")
                        } else {
                            pick(lang, "一键放行大厅端口 (UAC)", "Allow lobby ports (UAC)")
                        },
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.multiplayer_allow_firewall(cx)),
                    )),
            );
        }
        TunnelToolId::EasyTier => {
            let running = page.easytier_child.is_some();
            c = c.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w(px(160.0)).child(Input::new(&page.easytier_name_input)))
                    .child(div().flex_1().min_w(px(160.0)).child(Input::new(&page.easytier_secret_input)))
                    .child(action_button(
                        "mp-et-toggle",
                        if running {
                            pick(lang, "停止 EasyTier", "Stop EasyTier")
                        } else {
                            pick(lang, "启动 EasyTier", "Start EasyTier")
                        },
                        ButtonKind::Primary,
                        cx.listener(|this, _, _, cx| this.multiplayer_toggle_easytier(cx)),
                    )),
            );
        }
    }

    if let Some(output) = page.tunnel_output.as_ref() {
        c = c.child(
            div()
                .w_full()
                .max_h(px(180.0))
                .overflow_y_scrollbar()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(gpui::rgb(theme::SURFACE()))
                .border_1()
                .border_color(gpui::rgb(if page.tunnel_output_ok {
                    theme::BORDER_SOFT()
                } else {
                    theme::RED()
                }))
                .child(
                    mono_text(output.clone())
                        .id("mp-vlan-output")
                        .text_size(px(theme::typography().helper())),
                ),
        );
    }

    c.into_any_element()
}

// ---------------------------------------------------------------------------
// State 2: Active Room (Player Roster + Ready + Launch Game)
// ---------------------------------------------------------------------------
fn render_active_room(
    app: &mut AppView,
    snap: &LobbySnapshot,
    lang: Lang,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let is_host = snap.role == LobbyRole::Host;
    let all_ok = snap.all_consistent();
    let ready_count = snap.ready_count();
    let total_count = snap.players.len();
    let recommended_host_id = snap.recommended_host_id();
    let log_watch_on = app.multiplayer.log_watch_enabled;
    let log_events = app.multiplayer.log_events.clone();

    // Top room bar
    let top_bar = card().child(
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                styled_text(&snap.room_name, TextKind::H2, theme::TEXT(), true)
                                    .id("mp-active-room-name"),
                            )
                            .child(
                                Tag::secondary()
                                    .small()
                                    .child(format!("{}/{}", total_count, snap.max_players)),
                            )
                            .child(if is_host {
                                Tag::primary()
                                    .small()
                                    .child(pick(lang, "你是房主", "Host").to_string())
                            } else {
                                Tag::secondary()
                                    .small()
                                    .child(pick(lang, "已加入", "Guest").to_string())
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .when_some(snap.virtual_lan_name.clone(), |this, vlan| {
                                this.child(
                                    Tag::success()
                                        .small()
                                        .child(match lang {
                                            Lang::Zh => format!("虚拟局域网优先 · {vlan}"),
                                            Lang::En => format!("Virtual LAN · {vlan}"),
                                        }),
                                )
                            })
                            .child(
                                mono_muted(format!(
                                    "{} {} · {}",
                                    snap.game_name, snap.game_version, snap.host_addr
                                ))
                                .id("mp-active-room-meta"),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(action_button(
                        "mp-copy-addr",
                        pick(lang, "复制房间地址", "Copy address"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.multiplayer_copy_room_addr(cx)),
                    ))
                    .child(action_button(
                        "mp-leave-room",
                        pick(lang, "退出房间", "Leave room"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.multiplayer_leave_room(cx)),
                    )),
            ),
    );

    let mut content = div().w_full().flex().flex_col().gap_3().child(top_bar);

    if let Some(err) = snap.last_error.as_ref() {
        content = content.child(Alert::error("mp-room-err", err.clone()).w_full());
    }
    if snap.host_started && !is_host {
        content = content.child(
            Alert::success(
                "mp-host-started",
                pick(
                    lang,
                    "房主已开始游戏！请点击右下角「启动游戏」进入游戏。",
                    "The host has started the game! Click \"Launch game\" below to join.",
                ),
            )
            .w_full(),
        );
    }

    // Player roster card
    let mut roster = card().child(
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                styled_text(pick(lang, "房间成员", "Players"), TextKind::H3, theme::TEXT(), true)
                    .id("mp-roster-title"),
            )
            .child(
                muted(match lang {
                    Lang::Zh => format!("已准备 {ready_count}/{total_count}"),
                    Lang::En => format!("Ready {ready_count}/{total_count}"),
                })
                .id("mp-roster-ready-count"),
            ),
    );

    for (idx, p) in snap.players.iter().enumerate() {
        let is_recommended = recommended_host_id == Some(p.id) && total_count >= 1;
        let role_badge = if p.is_host {
            Tag::warning()
                .small()
                .child(pick(lang, "房主", "Host").to_string())
        } else if p.ready {
            Tag::success()
                .small()
                .child(pick(lang, "已准备", "Ready").to_string())
        } else {
            Tag::secondary()
                .small()
                .child(pick(lang, "未准备", "Not ready").to_string())
        };

        let check_tag = if p.is_host {
            Tag::secondary()
                .small()
                .child(pick(lang, "基准配置", "Baseline").to_string())
        } else if p.consistent {
            Tag::success()
                .small()
                .child(pick(lang, "配置一致", "Match").to_string())
        } else {
            Tag::danger()
                .small()
                .child(p.diff_summary.clone())
        };

        let rtt_str = p
            .rtt_ms
            .map(|ms| format!("{ms} ms"))
            .unwrap_or_else(|| "—".to_string());

        roster = roster.child(
            div()
                .id(("mp-player-row", idx))
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(gpui::rgb(theme::SURFACE_HI()))
                .border_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(dot(
                            if p.is_host {
                                theme::GOLD()
                            } else if p.ready {
                                theme::GREEN()
                            } else {
                                theme::MUTED()
                            },
                            8.0,
                        ))
                        .child(
                            styled_text(&p.nickname, TextKind::Body, theme::TEXT(), true)
                                .id(SharedString::from(format!("mp-p-name-{idx}"))),
                        )
                        .child(
                            muted(format!("{} mods", p.mod_count))
                                .id(SharedString::from(format!("mp-p-mods-{idx}"))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            mono_muted(rtt_str)
                                .id(SharedString::from(format!("mp-p-rtt-{idx}")))
                                .w(px(56.0)),
                        )
                        .child(check_tag)
                        .when(is_recommended, |this| {
                            this.child(
                                Tag::success()
                                    .small()
                                    .child(pick(lang, "推荐房主", "Best host").to_string()),
                            )
                        })
                        .child(role_badge),
                ),
        );
    }
    content = content.child(roster);

    // Phase 1: unified backend bar + Phase 2: runtime read-only log watch bar
    let backend_label = match (snap.network_backend.as_str(), lang) {
        ("steam", Lang::Zh) => "Steam 联机",
        ("steam", Lang::En) => "Steam",
        ("nakama", Lang::Zh) => "跨平台 (Nakama)",
        ("nakama", Lang::En) => "Cross-store",
        (_, Lang::Zh) => "游戏默认",
        (_, Lang::En) => "Default",
    };
    let mut guard_card = card().child(
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        styled_text(pick(lang, "统一联机后端", "Room backend"), TextKind::Small, theme::MUTED(), false)
                            .id("mp-backend-lbl"),
                    )
                    .child(Tag::primary().small().child(backend_label.to_string()))
                    .when(is_host, |this| {
                        this.child(action_button(
                            "mp-be-def",
                            pick(lang, "默认", "Default"),
                            ButtonKind::Secondary,
                            cx.listener(|this, _, _, cx| this.multiplayer_set_room_backend("default", cx)),
                        ))
                        .child(action_button(
                            "mp-be-steam",
                            "Steam",
                            ButtonKind::Secondary,
                            cx.listener(|this, _, _, cx| this.multiplayer_set_room_backend("steam", cx)),
                        ))
                        .child(action_button(
                            "mp-be-nakama",
                            pick(lang, "跨平台", "Cross"),
                            ButtonKind::Secondary,
                            cx.listener(|this, _, _, cx| this.multiplayer_set_room_backend("nakama", cx)),
                        ))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(dot(
                        if log_watch_on { theme::GREEN() } else { theme::MUTED() },
                        8.0,
                    ))
                    .child(action_button(
                        "mp-log-watch-toggle",
                        if log_watch_on {
                            pick(lang, "停止日志护航", "Stop log watch")
                        } else {
                            pick(lang, "开启运行期日志护航", "Enable log watch")
                        },
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.multiplayer_toggle_log_watch(cx)),
                    )),
            ),
    );
    if !log_events.is_empty() {
        for (i, ev) in log_events.iter().rev().take(3).enumerate() {
            let title = match lang {
                Lang::Zh => ev.kind.label_zh(),
                Lang::En => ev.kind.label_en(),
            };
            guard_card = guard_card.child(
                Alert::error(
                    SharedString::from(format!("mp-log-ev-{i}")),
                    format!("[{title}] {} — {}", ev.file_name, ev.line),
                )
                .w_full(),
            );
        }
        guard_card = guard_card.child(
            muted(pick(
                lang,
                "建议：出现 OOS/掉线后完全退出游戏（冷重启），再点下方「启动游戏」重开。",
                "Tip: after OOS/disconnect, fully exit the game (cold restart) before relaunching.",
            ))
            .id("mp-cold-restart-tip"),
        );
    }
    content = content.child(guard_card);

    // Sticky-style bottom action bar
    let status_note = if !all_ok {
        pick(lang, "有队友模组或版本不一致，建议对齐后再启动", "Some players have mismatched mods or versions")
    } else if ready_count == total_count {
        pick(lang, "全员已就绪，可以启动游戏！", "Everyone is ready — launch the game!")
    } else {
        pick(lang, "等待队友点「准备」…", "Waiting for players to ready up…")
    };
    let action_bar = card().child(
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(dot(
                        if !all_ok {
                            theme::RED()
                        } else if ready_count == total_count {
                            theme::GREEN()
                        } else {
                            theme::GOLD()
                        },
                        8.0,
                    ))
                    .child(styled_text(status_note, TextKind::Small, theme::TEXT(), false).id("mp-bar-note")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .when(!is_host, |this| {
                        this.child(action_button(
                            "mp-toggle-ready",
                            if snap.self_ready {
                                pick(lang, "取消准备", "Unready")
                            } else {
                                pick(lang, "准备", "Ready")
                            },
                            ButtonKind::Secondary,
                            cx.listener(|this, _, _, cx| this.multiplayer_toggle_ready(cx)),
                        ))
                    })
                    .child(action_button(
                        "mp-launch-game",
                        if is_host {
                            pick(lang, "通知全员并启动游戏", "Start & launch game")
                        } else {
                            pick(lang, "启动游戏", "Launch game")
                        },
                        ButtonKind::Primary,
                        cx.listener(|this, _, _, cx| this.multiplayer_start_from_lobby(cx)),
                    )),
            ),
    );

    content.child(action_bar).into_any_element()
}

// ---------------------------------------------------------------------------
// Collapsed "More tools" footer (network probe / manual compare / saves)
// ---------------------------------------------------------------------------
fn render_advanced_tools(app: &mut AppView, lang: Lang, cx: &mut Context<AppView>) -> AnyElement {
    let expanded = app.multiplayer.show_advanced;
    let mut c = card().child(
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                styled_text(
                    pick(lang, "更多工具（网络检测 / 手动比对 / 换房主存档）", "More tools (network check / manual compare / save checksums)"),
                    TextKind::Small,
                    theme::MUTED(),
                    true,
                )
                .id("mp-adv-title"),
            )
            .child(action_button(
                "mp-adv-toggle",
                if expanded {
                    pick(lang, "收起", "Hide")
                } else {
                    pick(lang, "展开", "Show")
                },
                ButtonKind::Secondary,
                cx.listener(|this, _, _, cx| {
                    this.multiplayer.show_advanced = !this.multiplayer.show_advanced;
                    cx.notify();
                }),
            )),
    );

    if !expanded {
        return c.into_any_element();
    }

    let page = &app.multiplayer;

    // Network health check
    c = c.child(
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                styled_text(pick(lang, "外网/STUN 网络体检", "Outbound / STUN network check"), TextKind::Small, theme::TEXT(), true)
                    .id("mp-adv-net-title"),
            )
            .child(action_button(
                "mp-adv-net-btn",
                if page.network_loading {
                    pick(lang, "测试中…", "Testing…")
                } else {
                    pick(lang, "测一下网络", "Test network")
                },
                ButtonKind::Secondary,
                cx.listener(|this, _, _, cx| this.multiplayer_run_network_check(cx)),
            )),
    );
    if page.network_loading {
        c = c.child(loading_state(pick(
            lang,
            "正在测试延迟、抖动与 NAT 穿透…",
            "Testing latency, jitter and NAT mapping…",
        )));
    } else if let Some(err) = page.network_error.as_ref() {
        c = c.child(Alert::error("mp-adv-net-err", err.clone()).w_full());
    } else if let Some(health) = page.network.as_ref() {
        let verdict_tag = match health.suitability {
            HostSuitability::Recommended => Tag::success().small().child(pick(lang, "适合当房主", "Good to host").to_string()),
            HostSuitability::Conditional => Tag::warning().small().child(pick(lang, "勉强可用", "Usable").to_string()),
            HostSuitability::NotRecommended => Tag::danger().small().child(pick(lang, "不建议当房主", "Avoid hosting").to_string()),
        };
        let nat_text = match lang {
            Lang::Zh => health.nat_mapping.label_zh(),
            Lang::En => health.nat_mapping.label_en(),
        };
        let mut box_ui = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(gpui::rgb(theme::SURFACE_HI()))
            .border_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .pb_2()
                    .border_b_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(verdict_tag)
                    .child(
                        styled_text(&health.suitability_reason, TextKind::Small, theme::TEXT(), true)
                            .id("mp-adv-net-reason"),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .py_1()
                    .border_b_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(styled_text(pick(lang, "NAT 穿透类型", "NAT mapping"), TextKind::Small, theme::TEXT(), false).id("mp-adv-nat-l"))
                    .child(mono_text(nat_text).id("mp-adv-nat-v").text_size(px(theme::typography().table()))),
            );
        for (i, sample) in health.tcp.iter().enumerate() {
            let mean = sample.mean_ms.unwrap_or(0.0);
            let likely_proxied = sample.samples_ok > 0 && mean < 10.0;
            let color = if sample.samples_ok == 0 {
                theme::RED()
            } else if likely_proxied || sample.jitter_ms.unwrap_or(0.0) > 80.0 || sample.samples_ok < sample.samples_total {
                theme::GOLD()
            } else {
                theme::GREEN()
            };
            let detail = if sample.samples_ok > 0 {
                if likely_proxied {
                    format!(
                        "{:.0} ms（疑似经本机代理/TUN）· {}/{}",
                        mean, sample.samples_ok, sample.samples_total,
                    )
                } else {
                    format!(
                        "{:.0} ms · 抖动 {:.0} ms · {}/{}",
                        mean,
                        sample.jitter_ms.unwrap_or(0.0),
                        sample.samples_ok,
                        sample.samples_total,
                    )
                }
            } else {
                pick(lang, "连接失败", "Failed").to_string()
            };
            box_ui = box_ui.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .py_1()
                    .border_b_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(dot(color, 8.0))
                            .child(
                                styled_text(&sample.target, TextKind::Small, theme::TEXT(), false)
                                    .id(SharedString::from(format!("mp-adv-tcp-l-{i}"))),
                            ),
                    )
                    .child(
                        mono_text(detail)
                            .id(SharedString::from(format!("mp-adv-tcp-v-{i}")))
                            .text_size(px(theme::typography().table())),
                    ),
            );
        }
        // Show real UDP STUN RTTs (actual overseas round-trip!)
        for (i, stun) in health.stun.iter().enumerate() {
            let color = if stun.ok {
                if stun.rtt_ms.unwrap_or(999.0) > 250.0 {
                    theme::GOLD()
                } else {
                    theme::GREEN()
                }
            } else {
                theme::RED()
            };
            let detail = if stun.ok {
                format!(
                    "UDP 真实 RTT {:.0} ms · {}",
                    stun.rtt_ms.unwrap_or(0.0),
                    stun.mapped_address.as_deref().unwrap_or("—"),
                )
            } else {
                stun.error.clone().unwrap_or_else(|| pick(lang, "超时", "Timeout").to_string())
            };
            box_ui = box_ui.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .py_1()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(dot(color, 8.0))
                            .child(
                                styled_text(&stun.label, TextKind::Small, theme::TEXT(), false)
                                    .id(SharedString::from(format!("mp-adv-stun-l-{i}"))),
                            ),
                    )
                    .child(
                        mono_text(detail)
                            .id(SharedString::from(format!("mp-adv-stun-v-{i}")))
                            .text_size(px(theme::typography().table())),
                    ),
            );
        }
        c = c.child(box_ui);
    }

    // Manual config compare
    c = c
        .child(
            div()
                .w_full()
                .pt_2()
                .border_t_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    styled_text(pick(lang, "离线配置比对（无法直连时用）", "Offline setup compare"), TextKind::Small, theme::TEXT(), true)
                        .id("mp-adv-cmp-title"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(action_button(
                            "mp-export-manifest",
                            pick(lang, "复制我的配置码", "Copy setup code"),
                            ButtonKind::Secondary,
                            cx.listener(|this, _, window, cx| this.multiplayer_export_manifest(window, cx)),
                        ))
                        .child(action_button(
                            "mp-pick-peer",
                            pick(lang, "导入文件", "Import file"),
                            ButtonKind::Secondary,
                            cx.listener(|this, _, window, cx| this.multiplayer_pick_peer_file(window, cx)),
                        ))
                        .child(action_button(
                            "mp-compare-peer",
                            pick(lang, "比对", "Compare"),
                            ButtonKind::Secondary,
                            cx.listener(|this, _, _, cx| this.multiplayer_compare_peer(cx)),
                        )),
                ),
        )
        .child(Textarea::new(&page.input).w_full());

    // Save checksums
    c = c.child(
        div()
            .w_full()
            .pt_2()
            .border_t_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .flex_wrap()
            .child(styled_text(snapshot_purpose(lang), TextKind::Tiny, theme::MUTED(), false).id("mp-adv-save-scope"))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(action_button(
                        "mp-scan-saves",
                        pick(lang, "列出存档", "List saves"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.multiplayer_refresh_saves(cx)),
                    ))
                    .when(page.snapshot_manifest.is_some(), |this| {
                        this.child(action_button(
                            "mp-copy-snapshot",
                            pick(lang, "复制校验信息", "Copy checksum"),
                            ButtonKind::Secondary,
                            cx.listener(|this, _, _, cx| this.multiplayer_copy_snapshot_json(cx)),
                        ))
                    }),
            ),
    );

    if !page.saves.is_empty() {
        let mut rows = div()
            .w_full()
            .max_h(px(200.0))
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap_1();
        for (index, entry) in page.saves.iter().take(40).enumerate() {
            let checked = page.save_checks.iter().find(|r| r.path == entry.path).cloned();
            let is_checking = page.checking_paths.contains(&entry.path);
            let detail = if let Some(row) = checked.as_ref() {
                format!("SHA-256 {}", ellipsize(&row.sha256, 16))
            } else {
                format!("{} · {}", entry.version, format_size(entry.size_bytes))
            };
            rows = rows.child(
                div()
                    .id(("mp-save-row", index))
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .child(
                                styled_text(ellipsize(&entry.file_name, 36), TextKind::Small, theme::TEXT(), false)
                                    .id(SharedString::from(format!("mp-save-name-{index}"))),
                            )
                            .child(
                                mono_text(detail)
                                    .id(SharedString::from(format!("mp-save-det-{index}")))
                                    .text_size(px(theme::typography().helper())),
                            ),
                    )
                    .child(action_button(
                        ("mp-save-check", index),
                        if is_checking {
                            pick(lang, "计算中…", "Hashing…")
                        } else if checked.is_some() {
                            pick(lang, "重算", "Recheck")
                        } else {
                            pick(lang, "算校验", "Checksum")
                        },
                        ButtonKind::Secondary,
                        cx.listener(move |this, _, _, cx| this.multiplayer_check_save(index, cx)),
                    )),
            );
        }
        c = c.child(rows);
    }

    c.into_any_element()
}

fn ellipsize(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}
