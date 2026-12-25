//! Saves page rendering built with GPUI Kit components.

use crate::ui::shared::kit_select;
use crate::ui::shared::kit_select_state;

use std::time::Duration;

use gpui_kit::base::Disableable as _;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::table::{Table, TableBody, TableHeader};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::contracts::Route;
use crate::saves::SaveScanState;
use crate::ui::motion;
use crate::ui::pages::shared_page::{segment_item, segmented_group};
use crate::ui::shared::{
    action_button, loading_state, page_heading, pick, search_suggest_state, styled_text, ButtonKind,
    Lang, SuggestItem, TextKind,
};
use crate::ui::shell::AppView;
use crate::ui::theme;

use super::analysis::*;
use super::cloud;
use super::interactions::*;
use super::preview::*;
use super::state::*;
use super::table::*;
use super::util::*;

/// Render the saves page using GPUI Kit layout and components:
/// - Top toolbar with search, sections, sort, and page actions
/// - Full-height split workspace (inventory `Table` card + inspector `DescriptionList` card)
/// - Pinned bottom status bar with quota meter
pub(crate) fn render(
    app: &mut AppView,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> AnyElement {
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
                .w_full()
                .flex_1()
                .min_h_0()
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
                    Empty::new()
                        .header(
                            EmptyHeader::new()
                                .media(
                                    EmptyMedia::new()
                                        .with_variant(EmptyMediaVariant::Icon)
                                        .child(Icon::new(IconName::FolderOpen)),
                                )
                                .title(EmptyTitle::new().child(pick(
                                    lang,
                                    "此游戏没有已验证的存档布局",
                                    "No verified save layout for this game",
                                )))
                                .description(EmptyDescription::new().child(pick(
                                    lang,
                                    "切换到支持存档的游戏后可查看文件、创建备份并在原位恢复副本。",
                                    "Switch to a game with save support to inspect files, back them up and restore copies beside the originals.",
                                ))),
                        )
                        .content(EmptyContent::new().child(action_button(
                            "saves-go-library",
                            pick(lang, "打开游戏库", "Open game library"),
                            ButtonKind::Secondary,
                            cx.listener(|this, _, window, cx| {
                                this.goto(Route::Library, window, cx)
                            }),
                        ))),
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
    let steam_cloud_live = app.saves_page.steam_cloud_live.clone();
    let steam_cloud_live_error = app.saves_page.steam_cloud_live_error.clone();
    let steam_cloud = cloud::cloud_status_alert(
        app.saves_page.steam_cloud.as_ref(),
        loading,
        app.saves_page.steam_cloud_live_loading,
        steam_cloud_live.as_ref(),
        steam_cloud_live_error.as_deref(),
        lang,
        cx,
    );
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

    let local_count = app.saves_page.files.len();
    let backup_count = app.saves_page.backups.iter().filter(|r| !r.in_trash).count();
    let trash_count = app.saves_page.backups.iter().filter(|r| r.in_trash).count();
    let chrome = SavesChrome::from_page(&app.saves_page, &query);
    let directory = section_directory(
        section,
        &game,
        &app.data_root,
        app.saves_page.location.as_deref(),
    );
    let page_actions = page_menu(app, directory.clone(), !query.trim().is_empty(), cx);
    let columns = Columns::for_page(
        app.content_width,
        narrow,
        app.content_width >= 560.0,
        typography.scale(),
    );

    // Nothing in any section and no active search: collapse to one centered GPUI Kit Empty state.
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
        let (title, explanation) = match chrome.empty_state(app.saves_page.scan_state) {
            EmptyListState::DirectoryMissing => (
                pick(lang, "存档目录尚不存在", "Save folder not created yet"),
                match lang {
                    Lang::Zh => format!("已定位到 {path_text}。先启动游戏并保存一次，再回来刷新。"),
                    Lang::En => format!("Expected at {path_text}. Start the game, save once, then refresh."),
                },
            ),
            EmptyListState::ReadFailed => (
                pick(lang, "无法读取存档目录", "Could not read the save folder"),
                match lang {
                    Lang::Zh => format!("{path_text} 读取失败，请检查权限后重试。"),
                    Lang::En => format!("Reading {path_text} failed. Check permissions and retry."),
                },
            ),
            EmptyListState::NoSaves => (
                pick(lang, "此游戏还没有本地存档", "This game has no local saves"),
                match lang {
                    Lang::Zh => format!("{path_text} 已存在，但还没有存档文件。"),
                    Lang::En => format!("{path_text} exists but holds no save files yet."),
                },
            ),
            EmptyListState::NoMatch => unreachable!("the collapsed state has no query"),
        };
        return app.page_shell(
            div()
                .id("saves-empty-page")
                .flex_1()
                .min_h_0()
                .flex()
                .context_menu(page_actions)
                .child(Empty::new()
                .flex_1()
                .h_full()
                .rounded_lg()
                .border_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .bg(gpui::rgb(theme::SURFACE()))
                .header(
                    EmptyHeader::new()
                        .media(
                            EmptyMedia::new()
                                .with_variant(EmptyMediaVariant::Icon)
                                .child(Icon::new(IconName::FileText)),
                        )
                        .title(EmptyTitle::new().child(title))
                        .description(EmptyDescription::new().child(explanation)),
                )
                .content(
                    EmptyContent::new()
                        .when(!path_text.is_empty(), |this| {
                            this.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_1()
                                    .child(styled_text(shown_path, TextKind::Tiny, theme::MUTED(), false))
                                    .child(
                                        crate::ui::shared::kit_button("saves-path-toggle", crate::ui::shared::ButtonKind::Ghost)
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
                            this.child(Alert::warning("saves-empty-deferred-hint", hint).w_full())
                        })
                        .child(
                            crate::ui::shared::kit_button("saves-all-empty-refresh", crate::ui::shared::ButtonKind::Primary)
                                .tab_stop(true)
                                .icon(IconName::RefreshCw)
                                .label(pick(lang, "重新扫描", "Scan again"))
                                .on_click(cx.listener(|this, _, _, cx| this.refresh_saves(cx))),
                        ),
                ))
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
    let playset_selector = game.capabilities.playsets.then(|| {
        let mut items = Vec::with_capacity(app.saves_page.playsets.len() + 1);
        items.push(crate::ui::shared::SelectOption::new("", auto_playset_label.clone()));
        for playset in &app.saves_page.playsets {
            items.push(crate::ui::shared::SelectOption::new(
                playset.id.clone(),
                playset.name.clone(),
            ));
        }
        let selected = Some(app.saves_page.playset_choice.clone().unwrap_or_default());
        kit_select(&kit_select_state(
            &app.selects,
            "saves-playset-select",
            items,
            selected,
            window,
            cx,
            move |value, this, _, cx| {
                this.saves_page.playset_choice = if value.is_empty() { None } else { Some(value) };
                this.saves_page.playset_choice_touched = true;
                cx.notify();
            },
        )).id("saves-playset-select")
        .w_full()
        .placeholder(auto_playset_label.clone())
        .accessibility_label(pick(
            lang,
            "选择继续游戏时使用的播放集",
            "Choose the playset used when continuing",
        ))
    });

    let sort_button = {
        let sort_keys = [
            SortKey::ModifiedNewest,
            SortKey::ModifiedOldest,
            SortKey::GameDateNewest,
            SortKey::NameAsc,
            SortKey::NameDesc,
            SortKey::SizeLargest,
            SortKey::SizeSmallest,
        ];
        let items: Vec<crate::ui::shared::SelectOption> = sort_keys
            .into_iter()
            .enumerate()
            .map(|(index, key)| {
                crate::ui::shared::SelectOption::new(index.to_string(), key.label(lang))
            })
            .collect();
        let selected = sort_keys
            .iter()
            .position(|key| *key == app.saves_page.sort)
            .map(|index| index.to_string());
        kit_select(&kit_select_state(
            &app.selects,
            "saves-sort",
            items,
            selected,
            window,
            cx,
            move |value, this, _, cx| {
                if let Ok(index) = value.parse::<usize>() {
                    if let Some(key) = sort_keys.get(index).copied() {
                        this.saves_page.sort = key;
                        cx.notify();
                    }
                }
            },
        )).id("saves-sort")
        .w_full()
        .accessibility_label(pick(lang, "排序", "Sort"))
    };

    let save_suggest_items: Vec<SuggestItem> = rows
        .iter()
        .flat_map(|row| {
            let mut items = vec![SuggestItem::new(
                row.name.clone(),
                pick(lang, "存档", "Save"),
            )];
            let country = row.country.trim();
            if !country.is_empty() {
                items.push(SuggestItem::new(
                    country,
                    pick(lang, "国家", "Country"),
                ));
            }
            items
        })
        .collect();
    let save_repo = app
        .app_data
        .as_ref()
        .map(|d| d.repos().search_history.clone());
    let save_suggest = search_suggest_state(
        &app.search_suggests,
        "saves",
        &app.saves_page.input,
        save_repo,
        save_suggest_items,
        lang,
        window,
        cx,
        None,
    );
    let search_width = if narrow { 200.0 } else { 260.0 };
    // Reserve room for the tabs and the widest action group even when sorting is hidden.
    let stack_actions = app.content_width < search_width + 550.0 * typography.scale().max(1.0);
    let toolbar = div()
        .w_full()
        .flex_none()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(search_width))
                .max_w_full()
                .child(
                    Input::new(&app.saves_page.input)
                        .list(&save_suggest)
                        .w_full()
                        .min_h(px(typography.control_height())),
                ),
        )
        .child(
            segmented_group("saves-section")
                .child(
                    segment_item("saves-tab-local", section == Section::Local)
                        .label(format!("{} {}", pick(lang, "本地存档", "Local"), local_count)),
                )
                .child(
                    segment_item("saves-tab-backups", section == Section::Backups)
                        .label(format!("{} {}", pick(lang, "备份", "Backups"), backup_count)),
                )
                .child(
                    segment_item("saves-tab-trash", section == Section::Trash)
                        .label(format!("{} {}", pick(lang, "回收站", "Trash"), trash_count)),
                )
                .on_click(cx.listener(move |this, states: &Vec<bool>, _, cx| {
                    this.saves_page.section = match states.iter().position(|on| *on) {
                        Some(0) => Section::Local,
                        Some(1) => Section::Backups,
                        Some(2) => Section::Trash,
                        _ => section,
                    };
                    this.saves_page.selected = None;
                    this.saves_page.detail_open = false;
                    this.clear_save_analysis();
                    this.saves_page.preview_epoch = this.saves_page.preview_epoch.wrapping_add(1);
                    cx.notify();
                })),
        )
        .child(
            div()
                .ml_auto()
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .when(stack_actions, |this| this.w_full().justify_end())
                .when(chrome.show_sort(), |this| {
                    this.child(div().w(px(200.0)).flex_none().child(sort_button))
                })
                .child(
                    crate::ui::shared::kit_button("saves-page-more", ButtonKind::Secondary)
                        .tab_stop(true)
                        .h(px(32.0))
                        .label(pick(lang, "更多", "More"))
                        .accessibility_label(pick(lang, "存档页操作", "Save page actions"))
                        .dropdown_menu_with_anchor(Anchor::TopRight, page_actions.clone()),
                ),
        );

    // Exactly one message block is shown at a time.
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
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    Alert::error("saves-operation-error", detail.to_string())
                        .title(pick(lang, "存档操作未完成", "Save operation did not complete"))
                        .w_full(),
                )
                .child(div().child(action_button(
                    "saves-retry",
                    pick(lang, "重新扫描", "Scan again"),
                    ButtonKind::Secondary,
                    cx.listener(|this, _, _, cx| this.refresh_saves(cx)),
                )))
                .into_any_element(),
        ),
        None if busy => Some(
            Alert::info(
                "saves-busy-banner",
                pending
                    .as_ref()
                    .map(|operation| operation.pending_label(lang))
                    .unwrap_or_else(|| {
                        pick(lang, "正在执行存档操作…", "Running save operation…").to_string()
                    }),
            )
            .w_full()
            .into_any_element(),
        ),
        None if metadata_loading => Some(
            Alert::info(
                "saves-metadata-loading",
                pick(
                    lang,
                    "文件已显示，正在后台解析存档摘要…",
                    "Files are visible; save summaries are still being read…",
                ),
            )
            .w_full()
            .into_any_element(),
        ),
        None if loading => Some(
            Alert::info(
                "saves-loading",
                pick(lang, "正在扫描存档与备份…", "Scanning saves and backups…"),
            )
            .w_full()
            .into_any_element(),
        ),
        None if app.saves_page.auto_scan_gate.deferred() => {
            Some(Alert::warning("saves-deferred-hint", deferred_hint).w_full().into_any_element())
        }
        None if usage.as_ref().is_some_and(|usage| usage.quota.exceeded) => Some(
            Alert::error(
                "saves-quota-exceeded",
                pick(
                    lang,
                    "备份已超出 2 GiB 总配额，请先清理旧备份。",
                    "Backups exceed the 2 GiB quota. Clean old backups first.",
                ),
            )
            .w_full()
            .into_any_element(),
        ),
        None if !can_continue => Some(
            Alert::warning(
                "saves-no-continue",
                pick(
                    lang,
                    "未发现继续目标：游戏写入 continue_game.json 后才会启用。",
                    "No resume target: the game writes continue_game.json after it saves.",
                ),
            )
            .w_full()
            .into_any_element(),
        ),
        None => None,
    };

    // Build selected save inspector content.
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
    let detail_card: Option<AnyElement> = selected_row.as_ref().map(|row| {
        let key = motion::MotionSlot::key(
            "saves-preview",
            (row.id.as_str(), app.saves_page.preview_epoch),
        );
        let run = app.saves_page.preview_motion.advance(key, 1.0);
        let header = preview_header(
            row,
            section,
            lang,
            pending.as_ref(),
            narrow,
            &mut app.saves_page.pending_motion,
            motion_resolution,
            cx,
        );
        let mut scroll_body = div()
            .id("saves-detail-body-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .p_4()
            .flex()
            .flex_col()
            .gap_4()
            .child(preview_metadata(row, section, lang, narrow));
        if let Some(block) = mod_block {
            scroll_body = scroll_body.child(block);
        }
        scroll_body = scroll_body.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .pt_3()
                .border_t_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .child(styled_text(
                    pick(lang, "启动配置", "Launch configuration"),
                    TextKind::Tiny,
                    theme::MUTED(),
                    true,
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

        let mut primary_actions = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2();
        if section == Section::Local {
            primary_actions = primary_actions.child(
                crate::ui::shared::kit_button("saves-detail-continue", crate::ui::shared::ButtonKind::Primary)
                    .tab_stop(true)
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
                primary_actions = primary_actions.child(
                    crate::ui::shared::kit_button("saves-detail-backup", crate::ui::shared::ButtonKind::Secondary)
                        .tab_stop(true)
                        .icon(IconName::Copy)
                        .label(pick(lang, "立即备份", "Back up now"))
                        .disabled(busy || loading)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.perform_save_operation(Operation::Backup(backup_id.clone()), cx)
                        })),
                );
            }
            Section::Backups | Section::Trash => {
                let restore_id = id.clone();
                primary_actions = primary_actions.child(
                    crate::ui::shared::kit_button("saves-detail-restore", crate::ui::shared::ButtonKind::Secondary)
                        .tab_stop(true)
                        .icon(IconName::Undo2)
                        .label(pick(lang, "恢复为副本", "Restore as a copy"))
                        .disabled(busy || loading || damaged)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.perform_save_operation(Operation::Restore(restore_id.clone()), cx)
                        })),
                );
            }
        }
        primary_actions = primary_actions.child(
            crate::ui::shared::kit_button("saves-detail-more", crate::ui::shared::ButtonKind::Secondary)
                .tab_stop(true)
                .icon(IconName::Ellipsis)
                .label(pick(lang, "更多", "More"))
                .dropdown_menu_with_anchor(gpui::Anchor::TopRight, menu_builder),
        );

        let destructive = match section {
            Section::Local => crate::ui::shared::kit_button("saves-detail-trash", crate::ui::shared::ButtonKind::Ghost)
                .tab_stop(true)
                .icon(IconName::Inbox)
                .text_color(gpui::rgb(theme::RED()))
                .label(pick(lang, "移入回收站", "Move to Trash"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.confirm_trash_save(id.clone(), name.clone(), folder.clone(), cx)
                })),
            Section::Backups | Section::Trash => {
                let delete_id = id.clone();
                let delete_name = name.clone();
                crate::ui::shared::kit_button("saves-detail-delete", crate::ui::shared::ButtonKind::Ghost)
                    .tab_stop(true)
                    .icon(IconName::Delete)
                    .text_color(gpui::rgb(theme::RED()))
                    .label(pick(lang, "永久删除", "Delete permanently"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.confirm_delete_backup(delete_id.clone(), delete_name.clone(), cx)
                    }))
            }
        };

        let footer = div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .bg(gpui::rgb(theme::SURFACE_HI()))
            .child(primary_actions)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(destructive),
            );

        let card = div()
            .w_full()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(scroll_body)
            .child(footer);

        let spec = motion::MotionSpec::fade_slide(4.0);
        let resolved = spec.resolve(motion_resolution);
        run.animate(spec, motion_resolution, card, move |this, value| {
            this.opacity(value).mt(px(resolved.offset_y(value)))
        })
    });

    // Left inventory card: pinned Table header + scrollable TableBody + pinned location strip.
    let location = format!(
        "{} · {}",
        pick(lang, "位置", "Location"),
        directory.as_deref().map_or_else(|| "—".into(), |path| path.display().to_string()),
    );
    let location_full = location.clone();
    let list_card_body: AnyElement = if rows.is_empty() {
        if error.is_some() {
            div().flex_1().into_any_element()
        } else if loading || metadata_loading {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(loading_state(pick(
                    lang,
                    "正在读取存档列表…",
                    "Reading save list…",
                )))
                .into_any_element()
        } else {
            let scan_state = app.saves_page.scan_state;
            let expected = app
                .saves_page
                .location
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            let (title, explanation, icon) = if !query.trim().is_empty() {
                (
                    pick(lang, "没有匹配的存档", "No matching saves"),
                    pick(
                        lang,
                        "按文件名、游戏日期、版本、玩家或国家搜索。",
                        "Search by file name, game date, version, player or country.",
                    )
                    .to_string(),
                    IconName::Search,
                )
            } else {
                match section {
                    Section::Local if scan_state == SaveScanState::NoDirectory => (
                        pick(lang, "存档目录尚不存在", "Save folder not created yet"),
                        match lang {
                            Lang::Zh => format!("已定位到 {expected}。先启动游戏并保存一次，再回来刷新。"),
                            Lang::En => format!("Expected at {expected}. Start the game, save once, then refresh."),
                        },
                        IconName::FolderOpen,
                    ),
                    Section::Local if scan_state == SaveScanState::Failed => (
                        pick(lang, "无法读取存档目录", "Could not read the save folder"),
                        match lang {
                            Lang::Zh => format!("{expected} 读取失败，请检查权限后重试。"),
                            Lang::En => format!("Reading {expected} failed. Check permissions and retry."),
                        },
                        IconName::FolderOpen,
                    ),
                    Section::Local => (
                        pick(lang, "此游戏还没有本地存档", "This game has no local saves"),
                        match lang {
                            Lang::Zh => format!("{expected} 已存在，但还没有存档文件。"),
                            Lang::En => format!("{expected} exists but holds no save files yet."),
                        },
                        IconName::FileText,
                    ),
                    Section::Backups => (
                        pick(lang, "还没有备份", "No backups yet"),
                        pick(
                            lang,
                            "选中一个本地存档即可创建带 SHA-256 校验的备份。",
                            "Pick a local save to create a backup with a SHA-256 checksum.",
                        )
                        .to_string(),
                        IconName::HardDrive,
                    ),
                    Section::Trash => (
                        pick(lang, "回收站为空", "Trash is empty"),
                        pick(
                            lang,
                            "移入回收站的存档保留在这里，可以恢复为副本。",
                            "Saves moved to Trash stay here and can be restored as copies.",
                        )
                        .to_string(),
                        IconName::Inbox,
                    ),
                }
            };
            let action = if !query.trim().is_empty() {
                Some(action_button(
                    "saves-clear-search",
                    pick(lang, "清除搜索", "Clear search"),
                    ButtonKind::Secondary,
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
            };
            Empty::new()
                .flex_1()
                .header(
                    EmptyHeader::new()
                        .media(
                            EmptyMedia::new()
                                .with_variant(EmptyMediaVariant::Icon)
                                .child(Icon::new(icon)),
                        )
                        .title(EmptyTitle::new().child(title))
                        .description(EmptyDescription::new().child(explanation)),
                )
                .when_some(action, |this, btn| {
                    this.content(EmptyContent::new().child(btn))
                })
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
        let header_table = Table::new()
            .small()
            .accessibility_label(pick(lang, "存档列表表头", "Saves table header"))
            .bg(gpui::rgb(theme::SURFACE_HI()))
            .child(TableHeader::new().child(header_row(section, columns, lang, row_height)));
        let body_table = Table::new()
            .small()
            .accessibility_label(pick(lang, "存档列表", "Saves list"))
            .bg(gpui::rgb(theme::SURFACE()))
            .child(TableBody::new().children(body_rows));
        div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(div().w_full().flex_none().child(header_table))
            .child(
                div()
                    .id("saves-list-scroll")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&app.saves_page.list_scroll)
                    .overflow_y_scrollbar()
                    .child(body_table),
            )
            .into_any_element()
    };

    let list_card = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .flex()
        .flex_col()
        .rounded_lg()
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .bg(gpui::rgb(theme::SURFACE()))
        .overflow_hidden()
        .child(list_card_body)
        .child(
            div()
                .id("saves-location-footer")
                .w_full()
                .flex_none()
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .bg(gpui::rgb(theme::SURFACE_HI()))
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .tooltip(move |window, cx| Tooltip::new(location_full.clone()).build(window, cx))
                .child(
                    Icon::new(IconName::FolderOpen)
                        .xsmall()
                        .flex_shrink_0()
                        .text_color(gpui::rgb(theme::MUTED())),
                )
                .child(
                    styled_text(location, TextKind::Tiny, theme::MUTED(), false)
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .text_ellipsis(),
                ),
        );

    let empty_detail = || {
        Empty::new()
            .flex_1()
            .h_full()
            .header(
                EmptyHeader::new()
                    .media(
                        EmptyMedia::new()
                            .with_variant(EmptyMediaVariant::Icon)
                            .child(Icon::new(IconName::FileText)),
                    )
                    .title(EmptyTitle::new().child(pick(
                        lang,
                        "未选择存档",
                        "No save selected",
                    )))
                    .description(EmptyDescription::new().child(pick(
                        lang,
                        "选中左侧列表中的存档以查看详情、Mod 差异与操作。",
                        "Select a save from the list to inspect details, mod differences and actions.",
                    ))),
            )
    };

    let detail_width = 380.0;
    let drawer_width = (app.content_width - 24.0).clamp(240.0, 380.0);
    let show_detail_column = chrome.show_detail_column();

    let workspace: AnyElement = if narrow {
        let open = detail_open && detail_card.is_some();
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
        let drawer = detail_card.filter(|_| frame.mounted).map(|content| {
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
                    .rounded_l_lg()
                    .bg(gpui::rgb(theme::SURFACE()))
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .overflow_hidden()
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
            .flex_1()
            .min_h_0()
            .child(list_card)
            .when(show_detail_column, |this| {
                this.when_some(drawer, |this, drawer| this.child(drawer))
            })
            .into_any_element()
    } else {
        let row = div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .items_stretch()
            .gap_3()
            .child(list_card);
        let row = if show_detail_column {
            row.child(
                div()
                    .id("saves-detail-card")
                    .w(px(detail_width))
                    .flex_none()
                    .h_full()
                    .min_h_0()
                    .rounded_lg()
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .bg(gpui::rgb(theme::SURFACE()))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(if detail_open {
                        detail_card.unwrap_or_else(|| empty_detail().into_any_element())
                    } else {
                        empty_detail().into_any_element()
                    }),
            )
        } else {
            row
        };
        row.into_any_element()
    };

    // Pinned GPUI Kit StatusBar footer with Progress quota bar.
    let quota_fraction = usage
        .as_ref()
        .map(|usage| usage.quota.used_bytes as f32 / usage.quota.limit_bytes.max(1) as f32)
        .unwrap_or(0.0);
    let quota_percent = (quota_fraction * 100.0).clamp(0.0, 100.0);
    let over_quota = usage.as_ref().is_some_and(|usage| usage.quota.exceeded);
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
    let status_bar = StatusBar::new()
        .w_full()
        .flex_none()
        .rounded_lg()
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .bg(gpui::rgb(theme::SURFACE()))
        .px_3()
        .py_2()
        .left(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(COLUMN_QUOTA))
                        .flex_none()
                        .child(
                            Progress::new("saves-quota-progress")
                                .small()
                                .value(quota_percent)
                                .color(if over_quota {
                                    gpui::rgb(theme::RED())
                                } else {
                                    gpui::rgb(theme::ACCENT())
                                })
                                .accessibility_label(pick(
                                    lang,
                                    "备份配额使用率",
                                    "Backup quota usage",
                                )),
                        ),
                )
                .when_some(usage_text, |this, text| {
                    this.child(styled_text(
                        text,
                        TextKind::Tiny,
                        if over_quota {
                            theme::RED()
                        } else {
                            theme::MUTED()
                        },
                        false,
                    ))
                }),
        );

    app.page_shell(
        div()
            .id("saves-page-content")
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(toolbar)
            .when_some(steam_cloud, |this, cloud| this.child(cloud))
            .when_some(message, |this, message| this.child(message))
            .child(workspace)
            .child(status_bar)
            .context_menu(page_actions)
            .into_any_element(),
    )
}
