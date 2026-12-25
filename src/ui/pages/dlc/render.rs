//! DLC page rendering.

use crate::ui::pages::shared_page::{segment_item, segmented_group};
use crate::ui::pages::*;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::Disableable as _;
use gpui_kit::*;
use std::collections::HashMap;

use crate::ui::motion;
use crate::ui::theme;
use crate::ui::shell::AppView;

use super::cover::*;
use super::details::*;
use super::state::*;

pub(crate) fn render(
    app: &mut AppView,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let lang = app.lang;
    let Some(game) = app.active_game() else {
        return div()
            .flex()
            .flex_col()
            .gap_4()
            .child(page_heading(
                "",
                "DLC",
                pick(lang, "选择游戏后查看可用内容。", "Choose a game to browse its DLC."),
                div(),
            ))
            .child(app.no_game_empty(cx))
            .into_any_element();
    };
    if !game.capabilities.dlc {
        return div()
            .flex()
            .flex_col()
            .gap_4()
            .child(page_heading(
                "",
                "DLC",
                format!("{} · {}", game.display_name, pick(lang, "仅支持启动", "Launch only")),
                div(),
            ))
            .child(muted(pick(lang, "此游戏仅支持启动，没有可管理的 DLC。", "DLC management is unavailable for this game.")))
            .into_any_element();
    }
    let needs_refresh = {
        let page = &app.dlc_page;
        page.game.as_ref() != Some(&game) || page.language != lang
    };
    if needs_refresh {
        app.refresh_dlc_page(cx);
        return div()
            .w_full()
            .min_h(px(app.content_height.max(200.0)))
            .flex()
            .flex_col()
            .child(loading_state(pick(lang, "读取 DLC…", "Loading DLC…")))
            .into_any_element();
    }
    let query = app.dlc_page.search.read(cx).value().trim().to_lowercase();
    let motion_resolution = motion::resolution(
        &app.settings.ui_motion,
        app.prefs.reduced_motion || cx.reduce_motion(),
    );
    let cover_targets: Vec<_> = {
        let page = &app.dlc_page;
        page.entries
            .iter()
            .filter(|entry| page.matches_query(entry, &query))
            .filter_map(|entry| cover_motion_key(entry).map(|key| (entry.id.clone(), key)))
            .collect()
    };
    let known_ids: Vec<String> = app.dlc_page.entries.iter().map(|entry| entry.id.clone()).collect();
    let cover_runs = {
        let page = &mut app.dlc_page;
        // Drop slots for entries that no longer exist, but keep the rest so
        // changing a filter does not replay a cover that already faded in.
        page.cover_motions.retain(|id, _| known_ids.contains(id));
        let mut runs = HashMap::new();
        for (id, key) in cover_targets {
            let slot = page
                .cover_motions
                .entry(id.clone())
                .or_insert_with(|| motion::MotionSlot::new("dlc-cover"));
            runs.insert(id, slot.advance(key, 1.0));
        }
        runs
    };
    let (details_key, details_target) = {
        let page = &app.dlc_page;
        let shown = page.details_shown.as_deref();
        let target = if page.selected.as_deref() == shown { 1.0 } else { 0.0 };
        let key = shown
            .and_then(|id| page.entries.iter().find(|entry| entry.id == id))
            // A closing panel stays mounted until its fade-out finishes even
            // if a filter change removed the cover from the grid.
            .filter(|entry| target <= 0.0 || page.matches_query(entry, &query))
            .map(details_motion_key);
        (key, target)
    };
    let details_run = details_key.map(|key| {
        let page = &mut app.dlc_page;
        if page.details_motion_key != key {
            page.details_motion = motion::MotionSlot::new("dlc-details");
            page.details_motion_key = key;
        }
        page.details_motion.advance(key, details_target)
    });
    let page = &app.dlc_page;
    let visible: Vec<_> = page
        .entries
        .iter()
        .filter(|entry| page.matches_query(entry, &query))
        .collect();
    let owned_count = page.entries.iter().filter(|entry| entry.owned == Some(true)).count();
    let unowned_count = page.entries.iter().filter(|entry| entry.owned == Some(false)).count();
    let unknown_count = page.entries.iter().filter(|entry| entry.owned.is_none()).count();
    let refresh_label = pick(lang, "刷新 DLC", "Refresh DLC");
    let field_width = 208.0 * theme::typography().scale();
    let dlc_suggest_items: Vec<SuggestItem> = page
        .entries
        .iter()
        .map(|entry| SuggestItem::new(entry.name.clone(), "DLC"))
        .collect();
    let dlc_repo = app
        .app_data
        .as_ref()
        .map(|d| d.repos().search_history.clone());
    let dlc_suggest = search_suggest_state(
        &app.search_suggests,
        "dlc",
        &page.search,
        dlc_repo,
        dlc_suggest_items,
        lang,
        window,
        cx,
        None,
    );
    let filters = [
        (Filter::All, page.entries.len()),
        (Filter::Owned, owned_count),
        (Filter::NotOwned, unowned_count),
        (Filter::Unknown, unknown_count),
    ];
    let controls = div()
        .flex()
        .flex_shrink_0()
        .flex_wrap()
        .max_w_full()
        .items_center()
        .gap_2()
        // Grow with the shared typography size instead of clipping at a fixed height.
        .child(
            div()
                .w(px(field_width))
                .max_w_full()
                .child(
                    Input::new(&page.search)
                        .list(&dlc_suggest)
                        .w_full()
                        .min_h(px(theme::typography().control_height())),
                ),
        )
        .child(
            segmented_group("dlc-filters")
                .children(filters.into_iter().enumerate().map(|(index, (filter, count))| {
                    let label = format!("{} {count}", filter.label(lang));
                    segment_item(("dlc-filter", index), page.filter == filter)
                        .label(label.clone())
                        .tooltip(label)
                }))
                .on_click(cx.listener(move |this, states: &Vec<bool>, _, cx| {
                    let selected = states.iter().position(|checked| *checked);
                    this.dlc_page.filter = selected
                        .and_then(|index| filters.get(index))
                        .map_or(Filter::All, |(filter, _)| *filter);
                    cx.notify();
                })),
        );
    let status = if page.loading {
        pick(lang, "读取本地清单…", "Reading local catalog…")
    } else if page.checking_account {
        pick(lang, "正在向 Steam 核验授权…", "Checking ownership with Steam…")
    } else if page.ownership_stale && page.ownership_offline && page.account_verified {
        pick(lang, "离线，显示上次确认的授权", "Offline, showing last confirmed ownership")
    } else if page.ownership_stale && page.ownership_offline {
        pick(lang, "离线，仅显示本地授权证据", "Offline, showing local ownership evidence only")
    } else if page.ownership_stale {
        pick(lang, "Steam 授权暂不可用，显示已确认或本地证据", "Steam ownership unavailable, showing confirmed or local evidence")
    } else if page.account_verified {
        pick(lang, "Steam 在线授权已确认", "Steam ownership confirmed")
    } else {
        pick(lang, "授权状态未知", "Ownership status unknown")
    };
    let toolbar = div()
        .w_full()
        .flex()
        .gap_x_3()
        .gap_y_2();
    let toolbar = if app.narrow {
        toolbar.flex_col().items_start()
    } else {
        toolbar.flex_wrap().items_center().justify_between()
    };
    let toolbar = toolbar
        .child(controls)
        .child(div().max_w_full().child(muted(status)));
    let mut content = div().w_full().flex().flex_col().gap_4().pb_6()
        .min_h(px(app.content_height))
        .child(toolbar);
    if let Some(error) = &page.error {
        content = content.child(Alert::error("dlc-error", error.clone()).w_full());
    }
    if !page.can_write && visible.iter().any(|entry| entry.owned != Some(false) && entry.manageable) {
        content = content.child(muted(pick(lang, "游戏加载配置只读。", "The game load configuration is read-only.")));
    }
    if page.loading && page.entries.is_empty() {
        content = content.child(
            div()
                .w_full()
                .min_h(px((app.content_height - 108.0).max(200.0)))
                .flex()
                .flex_col()
                .child(loading_state(pick(lang, "读取 DLC…", "Loading DLC…"))),
        );
    } else if visible.is_empty() && page.error.is_none() {
        let message = if !page.entries.is_empty() {
            pick(lang, "没有符合筛选条件的 DLC。", "No DLC match your filters.")
        } else if game.id == "cities_skylines_2" {
            pick(lang, "连接 Steam 后，右键选择「刷新 DLC」。", "Connect Steam, then right-click and choose Refresh DLC.")
        } else {
            pick(lang, "没有发现本地 DLC。", "No local DLC found.")
        };
        content = content.child(muted(message));
    }
    let columns = grid_columns(app.narrow);
    let focus_handle = page.focus.clone();
    let mut grid = div()
        .id("dlc-grid")
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .border(px(2.0))
        .border_color(gpui::rgb(theme::BG()))
        .track_focus(&focus_handle)
        .tab_index(0)
        .focus_visible(|style| style.border_color(gpui::rgb(theme::ACCENT_HOVER())))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            // The details panel holds its own controls; only the grid itself
            // should consume arrow keys.
            if !focus_handle.is_focused(window) {
                return;
            }
            let key = event.keystroke.key.as_str();
            let step = grid_columns(this.narrow) as isize;
            match key {
                "left" => this.move_dlc_selection(-1, cx),
                "right" => this.move_dlc_selection(1, cx),
                "up" => this.move_dlc_selection(-(step), cx),
                "down" => this.move_dlc_selection(step, cx),
                "enter" | "space" => {
                    if this.dlc_page.selected.is_none() {
                        this.move_dlc_selection(0, cx);
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
        }));
    for row in visible.chunks(columns) {
        let mut covers = div().flex().items_start().gap_3();
        for entry in row {
            covers = covers.child(render_cover(
                entry,
                page,
                lang,
                &cover_runs,
                motion_resolution,
                cx,
            ));
        }
        for _ in row.len()..columns {
            covers = covers.child(div().flex_1());
        }
        grid = grid.child(covers);
        if let Some(entry) = row.iter().find(|entry| page.details_shown.as_deref() == Some(entry.id.as_str())) {
            grid = grid.child(render_details(
                entry,
                page,
                lang,
                details_run.clone(),
                motion_resolution,
                cx,
            ));
        }
    }
    if !visible.is_empty() {
        content = content.child(grid);
    }
    if let Some(patch) = &page.patch {
        let patch_label = pick(lang, "本地补丁状态", "Local patch status");
        let patch_state = patch.state_label(lang == Lang::Zh);
        let state_tone = if patch.state == crate::dlc::DlcPatchState::Patched {
            BadgeTone::Green
        } else if matches!(
            patch.state,
            crate::dlc::DlcPatchState::PatchedOther
                | crate::dlc::DlcPatchState::SteamOverwrote
                | crate::dlc::DlcPatchState::UnverifiedVersion
        ) {
            BadgeTone::Gold
        } else {
            BadgeTone::Neutral
        };
        let app_version = patch
            .matched_version
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|value| format!(" · {value}"))
            .unwrap_or_default();
        let source_label = patch
            .primary_api
            .as_deref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or("steam_api.dll");
        let busy = page.patch_busy;
        let apply_enabled = patch.supported
            && patch.can_apply
            && !busy
            && patch.state != crate::dlc::DlcPatchState::Patched;
        let restore_enabled = patch.can_revert && !busy;
        let apply_label = pick(lang, "应用补丁", "Apply patch");
        let restore_label = pick(lang, "移除补丁", "Remove patch");

        let mut panel = div().flex().flex_col().gap_2().px_2().py_2();
        panel = panel.child(muted(format!("{}{}", patch.note, app_version)));
        panel = panel.child(muted(format!(
            "{} · {}",
            source_label,
            if patch.backups.is_empty() {
                pick(lang, "尚无备份", "no backup yet")
            } else {
                pick(lang, "已有原版备份", "original backup present")
            }
        )));
        if patch.backup_suspect {
            panel = panel.child(muted(pick(
                lang,
                "现有备份不是已登记的官方原版；再次应用不会直接覆盖该备份。",
                "The existing backup is not a registered official build; applying again will not overwrite it directly.",
            )));
        }
        if let Some(archive) = patch.backup_archive.as_ref() {
            panel = panel.child(muted(format!(
                "{}: {}",
                pick(lang, "已保留被替换文件", "Replaced file archived at"),
                archive.display()
            )));
        }
        if let Some((message, tone)) = page.patch_message.as_ref() {
            if *tone == Tone::Red {
                panel = panel.child(Alert::error("dlc-patch-error", message.clone()).w_full());
            } else {
                panel = panel.child(muted(message.clone()));
            }
        }
        if matches!(
            patch.state,
            crate::dlc::DlcPatchState::PatchedOther | crate::dlc::DlcPatchState::SteamOverwrote
        ) {
            panel = panel.child(muted(pick(
                lang,
                "补丁只改变本地授权读取，不提供 DLC 文件；现有安装内容由游戏或整合包负责。",
                "The patch only changes local authorization reads; it does not provide DLC files. Installed content is managed by the game or mod pack.",
            )));
        }

        let actions = div()
            .flex()
            .gap_2()
            .flex_wrap()
            .child(
                crate::ui::shared::kit_button("dlc-patch-apply", crate::ui::shared::ButtonKind::Primary)
                    .label(if busy {
                        pick(lang, "处理中...", "Working...")
                    } else {
                        apply_label
                    })
                    .tooltip(apply_label)
                    .disabled(!apply_enabled)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm_apply_patch(window, cx);
                    })),
            )
            .child(
                crate::ui::shared::kit_button("dlc-patch-restore", crate::ui::shared::ButtonKind::Danger)
                    .label(restore_label)
                    .tooltip(restore_label)
                    .disabled(!restore_enabled)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm_restore_patch(window, cx);
                    })),
            );
        panel = panel.child(actions);

        if patch.primary_api.is_some() {
            let utilities = div()
                .flex()
                .gap_2()
                .flex_wrap()
                .child(
                    crate::ui::shared::kit_button("dlc-patch-open-folder", crate::ui::shared::ButtonKind::Ghost)
                        .label(pick(lang, "打开安装目录", "Open install folder"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let Some(path) = this
                                .dlc_page
                                .patch
                                .as_ref()
                                .and_then(|patch| patch.primary_api.as_ref())
                                .and_then(|api| api.parent())
                            else {
                                return;
                            };
                            if let Err(error) = crate::ui::pages::shared_page::open_external_target(
                                &path.display().to_string(),
                            ) {
                                this.notify_toast(
                                    format!(
                                        "{}: {error}",
                                        pick(this.lang, "无法打开目录", "Could not open the folder")
                                    ),
                                    Tone::Red,
                                    cx,
                                );
                            }
                        })),
                )
                .child(
                    crate::ui::shared::kit_button("dlc-patch-refresh", crate::ui::shared::ButtonKind::Ghost)
                        .label(pick(lang, "重新检查", "Check again"))
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dlc_page.patch_message = None;
                            this.refresh_dlc_page(cx);
                        })),
                );
            panel = panel.child(utilities);
        }

        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                crate::ui::shared::kit_button("dlc-patch-info", crate::ui::shared::ButtonKind::Ghost)
                    .label(patch_label)
                    .tooltip(patch_label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dlc_page.show_patch = !this.dlc_page.show_patch;
                        cx.notify();
                    })),
            )
            .child(
                match state_tone {
                    BadgeTone::Green => Tag::success(),
                    BadgeTone::Gold => Tag::warning(),
                    BadgeTone::Red => Tag::danger(),
                    BadgeTone::Blue => Tag::info(),
                    BadgeTone::Accent => Tag::primary(),
                    BadgeTone::Neutral | BadgeTone::Purple => Tag::secondary(),
                }
                .small()
                .child(patch_state),
            );
        let panel = if page.show_patch {
            header.child(panel)
        } else {
            header
        };

        content = content.child(
            div()
                .border_t_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .pt_2()
                .child(panel),
        );
    }
    let view = cx.entity().downgrade();
    content
        .context_menu(move |menu, _, cx| {
            let Some(view) = view.upgrade() else {
                return menu;
            };
            let page = &view.read(cx).dlc_page;
            let busy = page.loading || page.checking_account || page.saving || page.patch_busy;
            let view = view.downgrade();
            menu.item(
                PopupMenuItem::new(refresh_label)
                    .disabled(busy)
                    .on_click(move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| this.refresh_dlc_page(cx));
                    }),
            )
        })
        .into_any_element()
}
