//! Saves page and row menus, row actions, and location display.

use std::path::{Path, PathBuf};

use gpui_kit::base::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::IconName;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::pages::shared_page::open_external_target;
use crate::ui::shared::{pick, ConfirmState, Lang, Tone};
use crate::ui::shell::{AppView, PendingConfirmAction};

use super::rows::*;
use super::state::*;

pub(super) fn page_menu(
    app: &AppView,
    directory: Option<PathBuf>,
    has_query: bool,
    cx: &Context<AppView>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + Clone + 'static {
    let view = cx.weak_entity();
    let lang = app.lang;
    let blocked = app.saves_page.busy || app.saves_page.loading;
    let can_clean = app.saves_page.cleanup_candidates > 0;
    let shortcut = crate::settings::format_keybinding_label(&app.settings.keybindings.refresh);
    let refresh = pick(lang, "刷新", "Refresh");
    let refresh_label = if shortcut.is_empty() {
        refresh.to_string()
    } else {
        format!("{refresh} ({shortcut})")
    };
    move |menu, _, _| {
        let refresh_view = view.clone();
        let clear_view = view.clone();
        let cleanup_view = view.clone();
        let mut menu = menu.item(
            PopupMenuItem::new(refresh_label.clone())
                .icon(IconName::RefreshCw)
                .disabled(blocked)
                .on_click(move |_, _, cx| {
                    let _ = refresh_view.update(cx, |this, cx| this.refresh_current_page(cx));
                }),
        );
        if has_query {
            menu = menu.item(
                PopupMenuItem::new(pick(lang, "清除搜索", "Clear search"))
                    .icon(IconName::Search)
                    .on_click(move |_, window, cx| {
                        let _ = clear_view.update(cx, |this, cx| {
                            this.saves_page.input.update(cx, |input, cx| {
                                input.set_value("", window, cx);
                            });
                            cx.notify();
                        });
                    }),
            );
        }
        if let Some(directory) = &directory {
            menu = menu
                .separator()
                .item(open_folder_item(directory.to_path_buf(), lang, view.clone()))
                .item(copy_item(pick(lang, "复制目录路径", "Copy folder path"), directory.display().to_string()));
        }
        menu.separator().item(
            PopupMenuItem::new(pick(lang, "清理旧备份", "Clean old backups"))
                .icon(IconName::Delete)
                .disabled(blocked || !can_clean)
                .on_click(move |_, _, cx| {
                    let _ = cleanup_view.update(cx, |this, cx| {
                        if this.saves_page.busy || this.saves_page.loading || this.saves_page.cleanup_candidates == 0 {
                            return;
                        }
                        this.open_confirm_action(
                            ConfirmState {
                                title: pick(lang, "清理旧备份？", "Clean old backups?").to_string(),
                                body: pick(
                                    lang,
                                    "每个游戏只保留最近 10 份备份，回收站条目全部删除；孤立侧写和临时文件也会清理。此操作无法撤销。",
                                    "The newest 10 backups per game are kept, every Trash item is deleted, and orphaned sidecars and temporary files are removed. This cannot be undone.",
                                ).to_string(),
                                confirm_label: pick(lang, "清理", "Clean up").to_string(),
                                success_toast: String::new(),
                            },
                            PendingConfirmAction::Save(Operation::Cleanup),
                            cx,
                        );
                    });
                }),
        )
    }
}

fn copy_item(label: &'static str, value: String) -> PopupMenuItem {
    PopupMenuItem::new(label)
        .icon(IconName::Copy)
        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(value.clone())))
}

fn open_folder_item(directory: PathBuf, lang: Lang, view: WeakEntity<AppView>) -> PopupMenuItem {
    PopupMenuItem::new(pick(lang, "打开所在文件夹", "Open containing folder"))
        .icon(IconName::FolderOpen)
        .disabled(!directory.is_dir())
        .on_click(move |_, _, cx| {
            if !directory.is_dir() || open_external_target(&directory.to_string_lossy()).is_err() {
                let _ = view.update(cx, |this, cx| {
                    this.notify_toast(pick(lang, "无法打开目录", "Could not open folder"), Tone::Red, cx);
                });
            }
        })
}

/// The inline actions for one row. The preview stays one click away; every
/// write is grouped in one labelled overflow menu so the column never looks
/// empty and each action is discoverable without a tooltip.
#[allow(clippy::too_many_arguments)]
pub(super) fn row_actions(
    row: &Row,
    index: usize,
    section: Section,
    blocked: bool,
    reduced_motion: bool,
    selected: bool,
    pending: Option<&Operation>,
    lang: Lang,
    labelled: bool,
    cx: &mut Context<AppView>,
) -> Div {
    let preview = preview_button(row, index, selected, lang, cx);
    let row_pending = pending.filter(|operation| operation.target_id() == Some(row.id.as_str()));
    let menu_builder = row_menu(row, section, selected, lang, cx);
    let menu_label = pick(lang, "更多操作", "More actions");
    let label = labelled.then(|| pick(lang, "操作", "Actions"));
    let menu = crate::ui::shared::kit_button(format!("saves-actions-{index}"), crate::ui::shared::ButtonKind::Ghost)
        .ghost()
        .compact()
        .tab_stop(true)
        .h(px(24.0))
        .icon(IconName::Ellipsis)
        .when_some(label, |button, label| button.label(label))
        .tooltip(menu_label)
        .accessibility_label(menu_label)
        .disabled(blocked)
        .loading(!reduced_motion && row_pending.is_some())
        .dropdown_menu_with_anchor(gpui::Anchor::TopRight, menu_builder);
    div().flex().gap_1().child(preview).child(menu)
}

/// Menu shared by a row's overflow button, its right-click surface and the
/// detail pane. It owns everything it needs, so it stays valid while the
/// table re-renders or the row scrolls away.
pub(super) fn row_menu(
    row: &Row,
    section: Section,
    selected: bool,
    lang: Lang,
    cx: &mut Context<AppView>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    let weak = cx.weak_entity();
    let id = row.id.clone();
    let name = row.name.clone();
    let folder = row
        .path
        .parent()
        .map(|parent| parent.display().to_string())
        .unwrap_or_default();
    let file_path = match section {
        Section::Local => &row.path,
        Section::Backups | Section::Trash => row.backup_path.as_ref().unwrap_or(&row.path),
    };
    let container = file_path.parent().map(Path::to_path_buf);
    let file_path = file_path.display().to_string();
    let damaged = row.damaged;
    move |menu, _, cx| {
        let blocked = weak.read_with(cx, |this, _| this.saves_page.busy || this.saves_page.loading).unwrap_or(true);
        let preview_weak = weak.clone();
        let preview_id = id.clone();
        let preview_label = if selected {
            pick(lang, "关闭详情", "Close details")
        } else {
            pick(lang, "查看详情与 Mod 差异", "View details and mod differences")
        };
        let mut menu = menu
            .item(
                PopupMenuItem::new(preview_label)
                    .icon(if selected {
                        IconName::EyeOff
                    } else {
                        IconName::Eye
                    })
                    .on_click(move |_, _, app| {
                        let _ = preview_weak.update(app, |this, cx| {
                            this.toggle_save_preview(&preview_id, cx)
                        });
                    }),
            )
            .separator();
        if let Some(container) = &container {
            menu = menu.item(open_folder_item(container.clone(), lang, weak.clone()));
        }
        let menu = menu
            .item(copy_item(pick(lang, "复制存档名称", "Copy save name"), name.clone()))
            .item(copy_item(pick(lang, "复制文件路径", "Copy file path"), file_path.clone()))
            .separator();
        match section {
            Section::Local => {
                let backup_weak = weak.clone();
                let backup_id = id.clone();
                let trash_weak = weak.clone();
                let trash_id = id.clone();
                let trash_name = name.clone();
                let trash_folder = folder.clone();
                menu.item(
                    PopupMenuItem::new(pick(lang, "备份", "Back up"))
                        .icon(IconName::Copy)
                        .disabled(blocked)
                        .on_click(move |_, _, app| {
                            let _ = backup_weak.update(app, |this, cx| {
                                this.perform_save_operation(Operation::Backup(backup_id.clone()), cx)
                            });
                        }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(pick(lang, "移入回收站", "Move to Trash"))
                        .icon(IconName::Inbox)
                        .disabled(blocked)
                        .on_click(move |_, _, app| {
                            let _ = trash_weak.update(app, |this, cx| {
                                this.confirm_trash_save(
                                    trash_id.clone(),
                                    trash_name.clone(),
                                    trash_folder.clone(),
                                    cx,
                                )
                            });
                        }),
                )
            }
            Section::Backups | Section::Trash => {
                let restore_weak = weak.clone();
                let restore_id = id.clone();
                let delete_weak = weak.clone();
                let delete_id = id.clone();
                let delete_name = name.clone();
                menu.item(
                    PopupMenuItem::new(pick(lang, "恢复为副本", "Restore as a copy"))
                        .icon(IconName::Undo2)
                        .disabled(blocked || damaged)
                        .on_click(move |_, _, app| {
                            let _ = restore_weak.update(app, |this, cx| {
                                this.perform_save_operation(Operation::Restore(restore_id.clone()), cx)
                            });
                        }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(pick(lang, "永久删除", "Delete permanently"))
                        .icon(IconName::Delete)
                        .disabled(blocked)
                        .on_click(move |_, _, app| {
                            let _ = delete_weak.update(app, |this, cx| {
                                this.confirm_delete_backup(delete_id.clone(), delete_name.clone(), cx)
                            });
                        }),
                )
            }
        }
    }
}

pub(super) fn preview_button(
    row: &Row,
    index: usize,
    selected: bool,
    lang: Lang,
    cx: &mut Context<AppView>,
) -> Button {
    let id = row.id.clone();
    let label = if selected {
        pick(lang, "关闭详情", "Close details")
    } else {
        pick(lang, "查看详情与 Mod 差异", "View details and mod differences")
    };
    crate::ui::shared::kit_button(format!("saves-act-preview-{index}"), crate::ui::shared::ButtonKind::Ghost)
        .ghost()
        .compact()
        .tab_stop(true)
        .h(px(24.0))
        .icon(if selected {
            IconName::EyeOff
        } else {
            IconName::Eye
        })
        .tooltip(label)
        .accessibility_label(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.toggle_save_preview(&id, cx);
        }))
}

/// Where the current section's files live.
pub(super) fn section_directory(
    section: Section,
    game: &crate::contracts::GameInstallation,
    data_root: &std::path::Path,
    save_location: Option<&std::path::Path>,
) -> Option<PathBuf> {
    match section {
        Section::Local => save_location.map(Path::to_path_buf),
        Section::Backups => {
            let game_id = crate::games::canonical_game_id(&game.id);
            Some(crate::saves::backup_dir_for_game(data_root, &game_id))
        }
        Section::Trash => {
            let game_id = crate::games::canonical_game_id(&game.id);
            Some(crate::saves::trash_dir_for_game(data_root, &game_id))
        }
    }
}
