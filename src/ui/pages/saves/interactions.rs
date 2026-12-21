//! Saves row actions, overflow menu and location line.


use gpui_kit::base::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::IconName;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::shell::{AppView};
use crate::ui::shared::{pick, Lang};

use super::rows::*;
use super::state::*;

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
    let damaged = row.damaged;
    move |menu, _, _| {
        let preview_weak = weak.clone();
        let preview_id = id.clone();
        let preview_label = if selected {
            pick(lang, "关闭详情", "Close details")
        } else {
            pick(lang, "查看详情与 Mod 差异", "View details and mod differences")
        };
        let menu = menu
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
                        .disabled(damaged)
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

/// Where the current section's files live, shown under the table.
pub(super) fn location_line(
    section: Section,
    game: &crate::contracts::GameInstallation,
    data_root: &std::path::Path,
    save_location: Option<&std::path::Path>,
    lang: Lang,
) -> String {
    let label = pick(lang, "位置", "Location");
    match section {
        Section::Local => {
            let path = save_location
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            if path.is_empty() {
                format!("{label} · —")
            } else {
                format!("{label} · {path}")
            }
        }
        Section::Backups => {
            let game_id = crate::games::canonical_game_id(&game.id);
            format!(
                "{label} · {}",
                crate::saves::backup_dir_for_game(data_root, &game_id).display()
            )
        }
        Section::Trash => {
            let game_id = crate::games::canonical_game_id(&game.id);
            format!(
                "{label} · {}",
                crate::saves::trash_dir_for_game(data_root, &game_id).display()
            )
        }
    }
}
