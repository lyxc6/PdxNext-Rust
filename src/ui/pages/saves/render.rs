//! Saves page rendering.

use std::time::Duration;

use gpui_kit::base::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input};
use gpui_kit::component::IconName;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::table::{Table, TableBody, TableHeader};
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::ui::motion;
use crate::ui::shell::{AppView, PendingConfirmAction};
use crate::ui::shared::{action_button, empty_state, error_state, filter_chip, info_banner, loading_state, page_heading, pick, progress_bar, styled_text, ButtonKind, ConfirmState, Lang, TextKind, Tone};
use crate::ui::theme;
use crate::contracts::{Route};
use crate::saves::{SaveScanState};

use super::analysis::*;
use super::interactions::*;
use super::preview::*;
use super::state::*;
use super::table::*;
use super::util::*;

/// Render the saves page: one title, one tool row, the official table with
/// aligned columns and the actions on the row they belong to.
pub(crate) fn render(app: &mut AppView, cx: &mut Context<AppView>) -> AnyElement {
    let lang = app.lang;
    let Some(game) = app.active_game() else {
        return app.page_shell(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(page_heading(
                    "",
                    pick(lang, "存档与备份", "Saves & backups"),
                    pick(lang, "需要先选择游戏。", "Choose a game first."),
                    div(),
                ))
                .child(app.no_game_empty(cx))
                .into_any_element(),
        );
    };
    if !crate::saves::supports_local_saves(&game) {
        return app.page_shell(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(page_heading(
                    "",
                    pick(lang, "存档与备份", "Saves & backups"),
                    game.display_name.clone(),
                    div(),
                ))
                .child(
                    empty_state(
                        "▱",
                        pick(
                            lang,
                            "此游戏没有已验证的存档布局",
                            "No verified save layout for this game",
                        ),
                        pick(
                            lang,
                            "切换到支持存档的游戏后可查看文件、创建备份并在原位恢复副本。",
                            "Switch to a game with save support to inspect files, back them up and restore copies beside the originals.",
                        ),
                        Some(action_button(
                            "saves-go-library",
                            pick(lang, "打开游戏库", "Open game library"),
                            ButtonKind::Secondary,
                            cx.listener(|this, _, window, cx| {
                                this.goto(Route::Library, window, cx)
                            }),
                        )),
                    )
                    .into_any_element(),
                )
                .into_any_element(),
        );
    }

    let narrow = app.narrow;
    let section = app.saves_page.section;
    let loading = app.saves_page.loading;
    let metadata_loading = app.saves_page.metadata_loading;
    let busy = app.saves_page.busy;
    let can_continue = app.saves_page.can_continue;
    let motion_resolution = if app
        .settings
        .performance
        .motion_enabled(crate::settings::MotionSurface::Page)
    {
        motion::resolution(
            &app.settings.ui_motion,
            app.prefs.reduced_motion || cx.reduce_motion(),
        )
    } else {
        motion::MotionResolution::Snap
    };
    let reduced_motion = motion_resolution != motion::MotionResolution::Animate;
    let error = app.saves_page.error.clone();
    let usage = app.saves_page.usage.clone();
    let rows = app.save_rows(cx);
    let query = app.saves_page.input.read(cx).value().to_string();
    let selected_row = app
        .saves_page
        .selected
        .as_ref()
        .and_then(|id| rows.iter().find(|row| &row.id == id))
        .cloned();
    if app.saves_page.selected.is_some() && selected_row.is_none() {
        // The selected file can disappear after a trash, delete or rescan.
        app.saves_page.selected = None;
        app.saves_page.detail_open = false;
        app.clear_save_analysis();
    }
    let selected_id = app.saves_page.selected.clone();
    let detail_open = app.saves_page.detail_open;
    let pending = app.saves_page.pending.clone();

    // The row rhythm follows the density preset of the running window.
    let typography = theme::typography();
    let row_height = (typography.line_height * typography.scale()).max(typography.body() + 14.0);
    let list_height = (row_height * VISIBLE_ROWS).min(if narrow { 340.0 } else { 520.0 });

    let local_count = app.saves_page.files.len();
    let backup_count = app.saves_page.backups.iter().filter(|r| !r.in_trash).count();
    let trash_count = app.saves_page.backups.iter().filter(|r| r.in_trash).count();
    let chrome = SavesChrome::from_page(&app.saves_page, &query);
    // The table only admits fixed columns that fit beside the name column and
    // the inline actions; the detail pane takes 380 DIP of the same row.
    let columns = Columns::for_page(
        app.content_width,
        narrow,
        app.content_width >= 560.0,
        typography.scale(),
    );

    // Nothing in any section and no active search: collapse the whole page to
    // one centered state. Keeping the toolbar, detail pane and quota bar here
    // would only show controls that cannot do anything.
    if chrome.collapsed_empty() {
        let path_text = app
            .saves_page
            .location
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        let expanded = app.saves_page.path_expanded;
        let shown_path = if expanded {
            path_text.clone()
        } else {
            truncate(&path_text, 48)
        };
        // Only claim a scan was deferred when it really was: an empty list
        // with automatic scanning on has no reason to show a banner.
        let deferred_hint = if app.saves_page.auto_scan_gate.deferred() {
            if app.saves_page.running_pid.is_some() {
                Some(pick(
                    lang,
                    "游戏运行中，自动扫描已暂缓；退出游戏后会自动补扫一次。",
                    "The game is running: automatic scans are paused and one catch-up scan runs after it exits.",
                ))
            } else {
                Some(pick(
                    lang,
                    "自动扫描已关闭；重新扫描仍然可用。",
                    "Automatic scanning is off; scanning again still works.",
                ))
            }
        } else {
            None
        };
        // A missing folder, a read failure and an empty-but-present folder
        // each get their own wording and only the missing folder invites the
        // user to create a first save.
        let (title, explanation) = match chrome.empty_state(app.saves_page.scan_state) {
            EmptyListState::DirectoryMissing => (
                pick(lang, "存档目录尚不存在", "Save folder not created yet"),
                match lang {
                    Lang::Zh => format!(
                        "已定位到 {path_text}。先启动游戏并保存一次，再回来刷新。"
                    ),
                    Lang::En => format!(
                        "Expected at {path_text}. Start the game, save once, then refresh."
                    ),
                },
            ),
            EmptyListState::ReadFailed => (
                pick(lang, "无法读取存档目录", "Could not read the save folder"),
                match lang {
                    Lang::Zh => format!("{path_text} 读取失败，请检查权限后重试。"),
                    Lang::En => format!(
                        "Reading {path_text} failed. Check permissions and retry."
                    ),
                },
            ),
            EmptyListState::NoSaves => (
                pick(lang, "此游戏还没有本地存档", "This game has no local saves"),
                match lang {
                    Lang::Zh => format!("{path_text} 已存在，但还没有存档文件。"),
                    Lang::En => format!(
                        "{path_text} exists but holds no save files yet."
                    ),
                },
            ),
            EmptyListState::NoMatch => unreachable!("the collapsed state has no query"),
        };
        return app.page_shell(
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .min_h(px(360.0))
                .py_16()
                .child(styled_text("▱", TextKind::H2, theme::MUTED(), false))
                .child(styled_text(
                    title,
                    TextKind::H3,
                    theme::TEXT(),
                    true,
                ))
                .child(styled_text(
                    explanation,
                    TextKind::Small,
                    theme::MUTED(),
                    false,
                ))
                .when(!path_text.is_empty(), |this| {
                    this.child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_1()
                            .child(styled_text(
                                shown_path,
                                TextKind::Tiny,
                                theme::MUTED(),
                                false,
                            ))
                            .child(
                                Button::new("saves-path-toggle")
                                    .ghost()
                                    .compact()
                                    .tab_stop(true)
                                    .h(px(24.0))
                                    .label(if expanded {
                                        pick(lang, "收起路径", "Hide path")
                                    } else {
                                        pick(lang, "显示路径", "Show path")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.saves_page.path_expanded =
                                            !this.saves_page.path_expanded;
                                        cx.notify();
                                    })),
                            ),
                    )
                })
                .when_some(deferred_hint, |this, hint| {
                    this.child(info_banner(hint, Tone::Gold))
                })
                .child(
                    Button::new("saves-all-empty-refresh")
                        .primary()
                        .tab_stop(true)
                        .h(px(typography.control_height()))
                        .label(pick(lang, "重新扫描", "Scan again"))
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_saves(cx))),
                )
                .into_any_element(),
        );
    }

    let auto_playset_label = match app.saves_page.playsets.iter().find(|playset| playset.active) {
        Some(playset) => match lang {
            Lang::Zh => format!("自动 · {}", playset.name),
            Lang::En => format!("Auto · {}", playset.name),
        },
        None => pick(lang, "自动 · 现有配置", "Auto · current config").to_string(),
    };
    let playset_label = app
        .saves_page
        .playset_choice
        .as_ref()
        .and_then(|id| {
            app.saves_page
                .playsets
                .iter()
                .find(|playset| playset.id.eq_ignore_ascii_case(id))
        })
        .map(|playset| playset.name.clone())
        .unwrap_or_else(|| auto_playset_label.clone());
    let playset_selector = game.capabilities.playsets.then(|| {
        let weak = cx.weak_entity();
        let playsets = app.saves_page.playsets.clone();
        let choice = app.saves_page.playset_choice.clone();
        let auto_label = auto_playset_label.clone();
        Button::new("saves-playset-select")
            .outline()
            .tab_stop(true)
            .h(px(typography.control_height()))
            .max_w(px(if narrow { 160.0 } else { 240.0 }))
            .label(playset_label)
            .tooltip(pick(
                lang,
                "选择继续游戏时使用的播放集",
                "Choose the playset used when continuing",
            ))
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                let weak_none = weak.clone();
                let auto_label = auto_label.clone();
                let mut menu = menu.item(
                    PopupMenuItem::new(auto_label)
                        .checked(choice.is_none())
                        .on_click(move |_, _, app| {
                            let _ = weak_none.update(app, |this, cx| {
                                this.saves_page.playset_choice = None;
                                this.saves_page.playset_choice_touched = true;
                                cx.notify();
                            });
                        }),
                );
                if !playsets.is_empty() {
                    menu = menu.separator();
                }
                for playset in &playsets {
                    let weak_item = weak.clone();
                    let id = playset.id.clone();
                    let checked = choice.as_deref() == Some(playset.id.as_str());
                    let name = playset.name.clone();
                    menu = menu.item(
                        PopupMenuItem::new(name)
                            .checked(checked)
                            .on_click(move |_, _, app| {
                                let id = id.clone();
                                let _ = weak_item.update(app, |this, cx| {
                                    this.saves_page.playset_choice = Some(id);
                                    this.saves_page.playset_choice_touched = true;
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
    });

    let sort_label = app.saves_page.sort.label(lang);
    let sort_button = {
        let weak = cx.weak_entity();
        let current = app.saves_page.sort;
        Button::new("saves-sort")
            .ghost()
            .tab_stop(true)
            .h(px(typography.control_height()))
            .label(sort_label)
            .dropdown_caret(true)
            .tooltip(pick(lang, "排序", "Sort"))
            .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                let mut menu = menu;
                for key in [
                    SortKey::ModifiedNewest,
                    SortKey::ModifiedOldest,
                    SortKey::GameDateNewest,
                    SortKey::NameAsc,
                    SortKey::NameDesc,
                    SortKey::SizeLargest,
                    SortKey::SizeSmallest,
                ] {
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(key.label(lang))
                            .checked(key == current)
                            .on_click(move |_, _, app| {
                                let _ = weak.update(app, |this, cx| {
                                    this.saves_page.sort = key;
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
    };

    let toolbar = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(if narrow { 200.0 } else { 280.0 }))
                .child(Input::new(&app.saves_page.input).w_full().h(px(32.0))),
        )
        .child(filter_chip(
            "saves-tab-local",
            format!("{} {}", pick(lang, "本地存档", "Local"), local_count),
            section == Section::Local,
            cx.listener(|this, _, _, cx| {
                this.saves_page.section = Section::Local;
                this.saves_page.selected = None;
                this.saves_page.detail_open = false;
                this.clear_save_analysis();
                this.saves_page.preview_epoch = this.saves_page.preview_epoch.wrapping_add(1);
                cx.notify();
            }),
        ))
        .child(filter_chip(
            "saves-tab-backups",
            format!("{} {}", pick(lang, "备份", "Backups"), backup_count),
            section == Section::Backups,
            cx.listener(|this, _, _, cx| {
                this.saves_page.section = Section::Backups;
                this.saves_page.selected = None;
                this.saves_page.detail_open = false;
                this.clear_save_analysis();
                this.saves_page.preview_epoch = this.saves_page.preview_epoch.wrapping_add(1);
                cx.notify();
            }),
        ))
        .child(filter_chip(
            "saves-tab-trash",
            format!("{} {}", pick(lang, "回收站", "Trash"), trash_count),
            section == Section::Trash,
            cx.listener(|this, _, _, cx| {
                this.saves_page.section = Section::Trash;
                this.saves_page.selected = None;
                this.saves_page.detail_open = false;
                this.clear_save_analysis();
                this.saves_page.preview_epoch = this.saves_page.preview_epoch.wrapping_add(1);
                cx.notify();
            }),
        ))
        .child(div().flex_1())
        .when(chrome.show_sort(), |this| this.child(sort_button))
        .child(
            Button::new("saves-refresh")
                .ghost()
                .tab_stop(true)
                .h(px(typography.control_height()))
                .label(pick(lang, "刷新", "Refresh"))
                .disabled(loading || busy)
                .on_click(cx.listener(|this, _, _, cx| this.refresh_saves(cx))),
        );

    let quota_fraction = usage
        .as_ref()
        .map(|usage| usage.quota.used_bytes as f32 / usage.quota.limit_bytes.max(1) as f32)
        .unwrap_or(0.0);
    let over_quota = usage.as_ref().is_some_and(|usage| usage.quota.exceeded);
    let cleanup_available = app.saves_page.cleanup_candidates > 0;
    let usage_text = usage.as_ref().map(|usage| {
        format!(
            "{} {} / {} · {} {} · {} {}",
            pick(lang, "备份已用", "Backups used"),
            format_save_size(usage.quota.used_bytes),
            format_save_size(usage.quota.limit_bytes),
            pick(lang, "备份", "backups"),
            usage.backup_count,
            pick(lang, "回收", "trash"),
            usage.trash_count,
        )
    });
    // The bar and its numbers form one group so a wrapped layout never puts
    // the value on the far side of the row.
    let usage_meter = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(COLUMN_QUOTA))
                .flex_none()
                .child(progress_bar(
                    quota_fraction,
                    if over_quota { theme::RED() } else { theme::ACCENT() },
                )),
        )
        .when_some(usage_text, |this, text| {
            this.child(styled_text(
                text,
                TextKind::Tiny,
                if over_quota { theme::RED() } else { theme::MUTED() },
                false,
            ))
        });
    let usage_row = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(usage_meter)
        .child(
            Button::new("saves-cleanup")
                .ghost()
                .tab_stop(true)
                .h(px(typography.control_height()))
                .label(pick(lang, "清理旧备份", "Clean old backups"))
                .disabled(busy || loading || !cleanup_available)
                .on_click(cx.listener(|this, _, _, cx| {
                    let lang = this.lang;
                    this.open_confirm_action(
                        ConfirmState {
                            title: pick(lang, "清理旧备份？", "Clean old backups?").to_string(),
                            body: pick(
                                lang,
                                "每个游戏只保留最近 10 份备份，回收站条目全部删除；孤立侧写和临时文件也会清理。此操作无法撤销。",
                                "The newest 10 backups per game are kept, every Trash item is deleted, and orphaned sidecars and temporary files are removed. This cannot be undone.",
                            )
                            .to_string(),
                            confirm_label: pick(lang, "清理", "Clean up").to_string(),
                            success_toast: String::new(),
                        },
                        PendingConfirmAction::Save(Operation::Cleanup),
                        cx,
                    );
                })),
        );

    // Exactly one message block is shown: the error wins over the progress
    // and the hints, so the page never stacks filled panels.
    let deferred_hint = if app.saves_page.running_pid.is_some() {
        pick(
            lang,
            "游戏运行中，自动扫描已暂缓；退出游戏后会自动补扫一次。",
            "The game is running: automatic scans are paused and one catch-up scan runs after it exits.",
        )
    } else {
        pick(
            lang,
            "自动扫描已关闭；备份、恢复等手动操作不受影响。",
            "Automatic scanning is off; manual backup, restore and refresh still work.",
        )
    };
    let message: Option<AnyElement> = match error.as_deref() {
        Some(detail) => Some(
            error_state(
                pick(lang, "存档操作未完成", "Save operation did not complete"),
                detail.to_string(),
                Some(action_button(
                    "saves-retry",
                    pick(lang, "重新扫描", "Scan again"),
                    ButtonKind::Secondary,
                    cx.listener(|this, _, _, cx| this.refresh_saves(cx)),
                )),
            )
            .into_any_element(),
        ),
        None if busy => Some(
            info_banner(
                pending
                    .as_ref()
                    .map(|operation| operation.pending_label(lang))
                    .unwrap_or_else(|| {
                        pick(lang, "正在执行存档操作…", "Running save operation…").to_string()
                    }),
                Tone::Blue,
            )
            .into_any_element(),
        ),
        None if metadata_loading => Some(
            info_banner(
                pick(
                    lang,
                    "文件已显示，正在后台解析存档摘要…",
                    "Files are visible; save summaries are still being read…",
                ),
                Tone::Blue,
            )
            .into_any_element(),
        ),
        None if loading => Some(
            info_banner(
                pick(lang, "正在扫描存档与备份…", "Scanning saves and backups…"),
                Tone::Blue,
            )
            .into_any_element(),
        ),
        None if app.saves_page.auto_scan_gate.deferred() => Some(
            info_banner(deferred_hint, Tone::Gold).into_any_element(),
        ),
        None if over_quota => Some(
            info_banner(
                pick(
                    lang,
                    "备份已超出 2 GiB 总配额，请先清理旧备份。",
                    "Backups exceed the 2 GiB quota. Clean old backups first.",
                ),
                Tone::Red,
            )
            .into_any_element(),
        ),
        None if !can_continue => Some(
            info_banner(
                pick(
                    lang,
                    "未发现继续目标：游戏写入 continue_game.json 后才会启用。",
                    "No resume target: the game writes continue_game.json after it saves.",
                ),
                Tone::Gold,
            )
            .into_any_element(),
        ),
        None => None,
    };

    let selected_playset = app
        .saves_page
        .playset_choice
        .as_ref()
        .and_then(|id| {
            app.saves_page
                .playsets
                .iter()
                .find(|playset| playset.id.eq_ignore_ascii_case(id))
        })
        .cloned();
    let save_analysis = selected_row.as_ref().and_then(|row| {
        app.saves_page
            .analysis
            .as_ref()
            .filter(|state| state.row_id == row.id)
            .map(|state| &state.analysis)
    });
    let save_mods_comparison = selected_row.as_ref().and_then(|row| {
        save_analysis.map(|analysis| {
            crate::saves::playset::compare_with_playset(
                &game,
                &app.mods,
                selected_playset.as_ref(),
                &analysis.mods,
                row.version.as_str(),
            )
        })
    });
    let mod_block: Option<AnyElement> = selected_row.as_ref().map(|_| {
        save_analysis_panel(
            app.saves_page.analysis_loading,
            app.saves_page.analysis_error.as_deref(),
            save_analysis,
            save_mods_comparison.as_ref(),
            app.saves_page.creating_playset,
            lang,
            narrow,
            cx,
        )
    });
    let detail: Option<AnyElement> = selected_row.as_ref().map(|row| {
        let key = motion::MotionSlot::key(
            "saves-preview",
            (row.id.as_str(), app.saves_page.preview_epoch),
        );
        let run = app.saves_page.preview_motion.advance(key, 1.0);
        let mut panel = preview_panel(
            row,
            section,
            lang,
            pending.as_ref(),
            narrow,
            &mut app.saves_page.pending_motion,
            motion_resolution,
            cx,
        );
        if let Some(block) = mod_block {
            panel = panel.child(block);
        }

        // Launch configuration lives next to the selected save so the
        // consequence of "continue" is visible before it is pressed.
        panel = panel.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .pt_2()
                .border_t_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .child(styled_text(
                    pick(lang, "启动配置", "Launch configuration"),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                ))
                .when_some(playset_selector, |this, selector| this.child(selector))
                .child(preview_field(
                    pick(lang, "可执行文件", "Executable"),
                    game.exe_path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "—".to_string()),
                    theme::MUTED(),
                    narrow,
                ))
                .child(preview_field(
                    pick(lang, "额外参数", "Extra arguments"),
                    if app.settings.launch_extra_args.trim().is_empty() {
                        "—".to_string()
                    } else {
                        app.settings.launch_extra_args.clone()
                    },
                    theme::MUTED(),
                    narrow,
                )),
        );

        let id = row.id.clone();
        let name = row.name.clone();
        let folder = row
            .path
            .parent()
            .map(|parent| parent.display().to_string())
            .unwrap_or_default();
        let damaged = row.damaged;
        let menu_builder = row_menu(row, section, true, lang, cx);
        let mut actions = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2();
        if section == Section::Local {
            actions = actions.child(
                Button::new("saves-detail-continue")
                    .primary()
                    .tab_stop(true)
                    .h(px(typography.control_height()))
                    .label(pick(lang, "继续所选存档配置", "Continue with this save's config"))
                    .tooltip(pick(
                        lang,
                        "游戏从它自己的继续目标启动；这里使用所选存档匹配的播放集。",
                        "The game resumes its own continue target; this applies the selected save's matching playset.",
                    ))
                    .disabled(!can_continue || busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.continue_game_with_selected_playset(cx)
                    })),
            );
        }
        match section {
            Section::Local => {
                let backup_id = id.clone();
                actions = actions.child(
                    Button::new("saves-detail-backup")
                        .outline()
                        .tab_stop(true)
                        .h(px(typography.control_height()))
                        .label(pick(lang, "立即备份", "Back up now"))
                        .disabled(busy || loading)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.perform_save_operation(Operation::Backup(backup_id.clone()), cx)
                        })),
                );
            }
            Section::Backups | Section::Trash => {
                let restore_id = id.clone();
                actions = actions.child(
                    Button::new("saves-detail-restore")
                        .outline()
                        .tab_stop(true)
                        .h(px(typography.control_height()))
                        .label(pick(lang, "恢复为副本", "Restore as a copy"))
                        .disabled(busy || loading || damaged)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.perform_save_operation(Operation::Restore(restore_id.clone()), cx)
                        })),
                );
            }
        }
        actions = actions.child(
            Button::new("saves-detail-more")
                .ghost()
                .tab_stop(true)
                .h(px(typography.control_height()))
                .icon(IconName::Ellipsis)
                .label(pick(lang, "更多", "More"))
                .dropdown_menu_with_anchor(gpui::Anchor::TopRight, menu_builder),
        );
        panel = panel.child(actions);

        // Destructive actions sit behind their own divider so a quick click
        // cannot land on them while aiming at backup or restore.
        let destructive = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .pt_3()
            .border_t_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()));
        let destructive = match section {
            Section::Local => destructive.child(
                Button::new("saves-detail-trash")
                    .ghost()
                    .tab_stop(true)
                    .h(px(typography.control_height()))
                    .label(pick(lang, "移入回收站", "Move to Trash"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.confirm_trash_save(
                            id.clone(),
                            name.clone(),
                            folder.clone(),
                            cx,
                        )
                    })),
            ),
            Section::Backups | Section::Trash => {
                let delete_id = id.clone();
                let delete_name = name.clone();
                destructive.child(
                    Button::new("saves-detail-delete")
                        .ghost()
                        .tab_stop(true)
                        .h(px(typography.control_height()))
                        .label(pick(lang, "永久删除", "Delete permanently"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.confirm_delete_backup(delete_id.clone(), delete_name.clone(), cx)
                        })),
                )
            }
        };
        panel = panel.child(destructive);

        let spec = motion::MotionSpec::fade_slide(4.0);
        let resolved = spec.resolve(motion_resolution);
        run.animate(spec, motion_resolution, panel, move |this, value| {
            this.opacity(value).mt(px(resolved.offset_y(value)))
        })
    });

    let body: AnyElement = if rows.is_empty() {
        if error.is_some() {
            // The error block above already explains the failure and offers
            // retry; do not stack a second empty-state panel below it.
            div().into_any_element()
        } else if loading || metadata_loading {
            loading_state(pick(lang, "正在读取存档列表…", "Reading save list…")).into_any_element()
        } else {
            let scan_state = app.saves_page.scan_state;
            let expected = app
                .saves_page
                .location
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            let (title, explanation) = if !query.trim().is_empty() {
                (
                    pick(lang, "没有匹配的存档", "No matching saves"),
                    pick(
                        lang,
                        "按文件名、游戏日期、版本、玩家或国家搜索。",
                        "Search by file name, game date, version, player or country.",
                    )
                    .to_string(),
                )
            } else {
                match section {
                    Section::Local if scan_state == SaveScanState::NoDirectory => (
                        pick(lang, "存档目录尚不存在", "Save folder not created yet"),
                        match lang {
                            Lang::Zh => format!(
                                "已定位到 {expected}。先启动游戏并保存一次，再回来刷新。"
                            ),
                            Lang::En => format!(
                                "Expected at {expected}. Start the game, save once, then refresh."
                            ),
                        },
                    ),
                    Section::Local if scan_state == SaveScanState::Failed => (
                        pick(lang, "无法读取存档目录", "Could not read the save folder"),
                        match lang {
                            Lang::Zh => format!("{expected} 读取失败，请检查权限后重试。"),
                            Lang::En => {
                                format!("Reading {expected} failed. Check permissions and retry.")
                            }
                        },
                    ),
                    Section::Local => (
                        pick(lang, "此游戏还没有本地存档", "This game has no local saves"),
                        match lang {
                            Lang::Zh => format!("{expected} 已存在，但还没有存档文件。"),
                            Lang::En => {
                                format!("{expected} exists but holds no save files yet.")
                            }
                        },
                    ),
                    Section::Backups => (
                        pick(lang, "还没有备份", "No backups yet"),
                        pick(
                            lang,
                            "选中一个本地存档即可创建带 SHA-256 校验的备份。",
                            "Pick a local save to create a backup with a SHA-256 checksum.",
                        )
                        .to_string(),
                    ),
                    Section::Trash => (
                        pick(lang, "回收站为空", "Trash is empty"),
                        pick(
                            lang,
                            "移入回收站的存档保留在这里，可以恢复为副本。",
                            "Saves moved to Trash stay here and can be restored as copies.",
                        )
                        .to_string(),
                    ),
                }
            };
            empty_state(
                "▱",
                title,
                explanation,
                if !query.trim().is_empty() {
                    Some(action_button(
                        "saves-clear-search",
                        pick(lang, "清除搜索", "Clear search"),
                        ButtonKind::Ghost,
                        cx.listener(|this, _, window, cx| {
                            this.saves_page.input.update(cx, |state, cx| {
                                state.set_value("", window, cx);
                            });
                            cx.notify();
                        }),
                    ))
                } else if section == Section::Local
                    && matches!(scan_state, SaveScanState::NoDirectory | SaveScanState::Failed)
                {
                    Some(action_button(
                        "saves-empty-refresh",
                        pick(lang, "重新扫描", "Scan again"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.refresh_saves(cx)),
                    ))
                } else {
                    None
                },
            )
            .into_any_element()
        }
    } else {
        let blocked = busy || loading;
        let mut body_rows = Vec::with_capacity(rows.len());
        for (index, row) in rows.iter().enumerate() {
            body_rows.push(body_row(
                row,
                index,
                section,
                columns,
                blocked,
                reduced_motion,
                selected_id.as_deref() == Some(row.id.as_str()),
                pending.as_ref(),
                lang,
                row_height,
                cx,
            ));
        }
        let table = Table::new()
            .small()
            .bg(gpui::rgb(theme::SURFACE()))
            .child(
                TableHeader::new()
                    .bg(gpui::rgb(theme::SURFACE_HI()))
                    .child(header_row(section, columns, lang, row_height)),
            )
            .child(TableBody::new().children(body_rows));
        let location = location_line(
            section,
            &game,
            &app.data_root,
            app.saves_page.location.as_deref(),
            lang,
        );
        div()
            .id("saves-section-scroll")
            .w_full()
            .child(table)
            .child(
                div()
                    .w_full()
                    .px_2()
                    .pt_2()
                    .child(styled_text(location, TextKind::Tiny, theme::MUTED(), false)),
            )
            .into_any_element()
    };

    let detail_width = 380.0;
    let drawer_width = (app.content_width - 24.0).clamp(240.0, 380.0);
    let list_pane = div()
        .id("saves-list-scroll")
        .flex_1()
        .min_w(px(0.0))
        .h_full()
        .track_scroll(&app.saves_page.list_scroll)
        .overflow_y_scroll()
        .child(body);
    // The placeholder only makes sense while there is a row to select. An
    // empty, filtered-empty or collapsed page does not render it at all; the
    // list's own empty state already explains what to do next.
    let empty_detail = || {
        div()
            .w_full()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(styled_text(
                pick(
                    lang,
                    "选中一个存档查看详情、Mod 差异与操作。",
                    "Select a save to see details, mod differences and actions.",
                ),
                TextKind::Small,
                theme::MUTED(),
                false,
            ))
    };
    let show_detail_column = chrome.show_detail_column();

    let content: AnyElement = if narrow {
        let open = detail_open && detail.is_some();
        let frame = app.saves_page.drawer.update(
            open,
            selected_id.clone().unwrap_or_default(),
            motion::MotionSpec::preset(motion::MotionPreset::Standard),
            motion_resolution,
        );
        let run = app.saves_page.drawer_motion.advance(
            motion::MotionSlot::key("saves-drawer", (selected_id.clone(), open)),
            if open { 1.0 } else { 0.0 },
        );
        let drawer = detail.filter(|_| frame.mounted).map(|content| {
            let spec = motion::MotionSpec::custom(Duration::from_millis(160));
            run.animate(
                spec,
                motion_resolution,
                div()
                    .id("saves-drawer")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(px(drawer_width))
                    .bg(gpui::rgb(theme::SURFACE()))
                    .border_l_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .overflow_y_scroll()
                    .p_3()
                    .child(content),
                move |this, value| {
                    this.right(px(-(drawer_width + 8.0) * (1.0 - value)))
                        .opacity(0.4 + 0.6 * value)
                },
            )
        });
        div()
            .relative()
            .w_full()
            .h(px(list_height))
            .child(list_pane)
            // The drawer only exists for a selected row; without rows the
            // list's empty state is the whole page content.
            .when(show_detail_column, |this| {
                this.when_some(drawer, |this, drawer| this.child(drawer))
            })
            .into_any_element()
    } else {
        let row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_stretch()
            .gap_3()
            .h(px(list_height))
            .child(list_pane);
        let row = if show_detail_column {
            row.child(
                div()
                    .id("saves-detail-scroll")
                    .w(px(detail_width))
                    .flex_none()
                    .h_full()
                    .overflow_y_scroll()
                    .child(if detail_open {
                        detail.unwrap_or_else(|| empty_detail().into_any_element())
                    } else {
                        empty_detail().into_any_element()
                    }),
            )
        } else {
            row
        };
        row.into_any_element()
    };

    app.page_shell(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(toolbar)
            .when_some(message, |this, message| this.child(message))
            .child(content)
            .child(usage_row)
            .into_any_element(),
    )
}
