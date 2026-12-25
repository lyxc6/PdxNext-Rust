use std::path::PathBuf;

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{
    Toggle, ToggleGroup, ToggleVariants as _,
};
use gpui_kit::component::collapsible::Collapsible;
use gpui_kit::component::dialog::Dialog;
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use gpui_kit::component::form::{field, v_form};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::label::Label;
use gpui_kit::component::list::ListItem;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::menu::{
    ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::contracts::*;
use crate::mod_studio;
use crate::ui::motion::{self, MotionResolution, MotionSlot};
use crate::ui::pages::shared_page::{segment_item, segmented_group};
use crate::ui::shell::AppView;
use crate::ui::theme;

use super::super::*;
use super::actions_edit::{normalize_visibility_choice, split_tags, visibility_label};
use super::actions_publish::studio_publish_platform_available;
use super::render_publish::{
    draft_picture_path, studio_changelog_field, studio_field, studio_input_field,
    studio_paradox_preview, studio_paradox_progress, studio_publish_preview, studio_row,
};
use super::state::{studio_control_height, studio_row_height, StudioDetailTab, StudioDraftFilter};

impl AppView {
    pub(crate) fn page_mod_studio_real(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let reduced_motion = self.prefs.reduced_motion;
        let motion_resolution = motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        );
        let Some(game) = self.active_game() else {
            return self.page_shell(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(self.no_game_empty(cx))
                    .into_any_element(),
            );
        };
        if !game.capabilities.mod_studio || !mod_studio::family_for_game(&game).can_create() {
            return self.page_shell(
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child(pick(
                                lang,
                                "此游戏不支持本地 Mod 草稿",
                                "Local drafts are unavailable for this game",
                            )))
                            .description(EmptyDescription::new().child(game.display_name.clone())),
                    )
                    .child(
                        kit_button("studio-open-library", ButtonKind::Primary)
                            .tab_stop(true)
                            .label(pick(lang, "打开游戏库", "Open game library"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.goto(Route::Library, window, cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        if self.studio_ui.studio_game_id.as_deref() != Some(game.id.as_str()) {
            self.reload_studio_drafts_for(&game);
        }
        if !self.studio_ui.studio_recovery_loaded && !self.studio_ui.studio_recovery_busy {
            self.studio_ui.studio_recovery_loaded = true;
            self.refresh_studio_recovery(cx);
        }

        let selected_draft = self.studio_ui.studio_selected.as_ref().and_then(|folder| {
            self.studio_ui
                .studio_drafts
                .iter()
                .find(|draft| &draft.folder_name == folder)
                .cloned()
        });
        let editor = if let Some(draft) = selected_draft.as_ref() {
            self.studio_editor(draft, &game, cx).into_any_element()
        } else {
            let prompt = if self.studio_ui.studio_drafts.is_empty() {
                pick(
                    lang,
                    "点击左侧「新建」创建第一个本地 Mod 草稿。",
                    "Click New on the left to create your first local mod draft.",
                )
            } else {
                pick(
                    lang,
                    "从左侧选择一个草稿开始编辑。",
                    "Select a draft on the left to start editing.",
                )
            };
            div()
                .w_full()
                .h_full()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(
                    Empty::new()
                        .header(
                            EmptyHeader::new()
                                .title(EmptyTitle::new().child(pick(lang, "Mod 创作工作台", "Mod Studio")))
                                .description(EmptyDescription::new().child(prompt)),
                        )
                        .child(
                            crate::ui::shared::kit_button("studio-empty-create", crate::ui::shared::ButtonKind::Primary)
                                .tab_stop(true)
                                .label(pick(lang, "新建 Mod", "New Mod"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_studio_create_dialog(window, cx);
                                })),
                        ),
                )
                .into_any_element()
        };

        let feedback_key = MotionSlot::key(
            "studio-feedback",
            (
                self.studio_ui.studio_publishing,
                self.studio_ui.paradox_publishing,
                self.studio_ui.paradox_progress.as_ref().map(|value| value.fraction),
                self.studio_ui.studio_error.as_deref(),
            ),
        );
        let has_feedback = self.studio_ui.studio_publishing
            || self.studio_ui.paradox_publishing
            || self.studio_ui.studio_error.is_some();
        if has_feedback
            && (self.studio_ui.feedback_motion_key != feedback_key
                || !self.studio_ui.feedback_visible)
        {
            self.studio_ui.feedback_motion = MotionSlot::new("studio-feedback");
            self.studio_ui.feedback_motion_key = feedback_key;
        }
        self.studio_ui.feedback_visible = has_feedback;
        let feedback = if has_feedback {
            let run = self.studio_ui.feedback_motion.advance(feedback_key, 1.0);
            let mut panel = div().flex().flex_col().gap_2();
            if self.studio_ui.studio_publishing {
                panel = panel.child(
                    div()
                        .id("studio-publishing")
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(typography.helper()))
                        .text_color(cx.theme().muted_foreground)
                        .when(!reduced_motion, |row| row.child(Spinner::new()))
                        .child(pick(lang, "正在上传到 Steam…", "Uploading to Steam…")),
                );
            }
            if self.studio_ui.paradox_publishing {
                let progress = self.studio_ui.paradox_progress.as_ref();
                let fraction = progress.map(|value| value.fraction as f32 / 100.0).unwrap_or(0.02);
                let label = match progress.map(|value| value.stage.as_str()) {
                    Some("packaging") => pick(lang, "正在打包 Paradox Mod…", "Packaging Paradox Mod…"),
                    Some("uploading") => pick(lang, "正在上传到 Paradox Mods…", "Uploading to Paradox Mods…"),
                    Some("processing") => pick(lang, "Paradox 正在处理版本…", "Paradox is processing the version…"),
                    Some("prepared") => pick(lang, "正在准备 Paradox 上传…", "Preparing the Paradox upload…"),
                    Some("confirmed") => pick(lang, "Paradox 已确认发布", "Paradox confirmed the publish"),
                    _ => pick(lang, "正在连接 Paradox Mods…", "Connecting to Paradox Mods…"),
                };
                panel = panel.child(
                    div()
                        .id("studio-paradox-publishing")
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(typography.helper()))
                                .text_color(cx.theme().muted_foreground)
                                .when(!reduced_motion, |row| row.child(Spinner::new()))
                                .child(label),
                        )
                        .child(
                            Progress::new("studio-paradox-progress")
                                .w_full()
                                .h(px(4.0))
                                .value(fraction.clamp(0.0, 1.0)),
                        ),
                );
            }
            if let Some(error) = self.studio_ui.studio_error.clone() {
                panel = panel.child(Alert::error("studio-error", error).banner().on_close(
                    cx.listener(|this, _, _, cx| {
                        this.studio_ui.studio_error = None;
                        cx.notify();
                    }),
                ));
            }
            Some(run.animate(
                motion::MotionSpec::fade_slide(6.0),
                motion_resolution,
                panel,
                move |this, value| {
                    let this = this.opacity(value);
                    if motion_resolution == MotionResolution::Animate {
                        this.relative().top(px(6.0 * (1.0 - value)))
                    } else {
                        this
                    }
                },
            ))
        } else {
            None
        };

        let body = div()
            .w_full()
            .h_full()
            .flex_1()
            .min_h_0()
            .flex()
            .gap_4()
            .when(self.narrow, |body| body.flex_col())
            .child(self.studio_draft_list(window, cx))
            .when(!self.narrow, |body| body.child(Separator::vertical()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(editor),
            );

        self.page_shell(
            div()
                .flex_1()
                .w_full()
                .h_full()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_3()
                .when_some(feedback, |page, feedback| page.child(feedback))
                .child(body)
                .into_any_element(),
        )
    }

    pub(super) fn open_studio_create_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(game) = self.active_game() else {
            return;
        };
        let lang = self.lang;
        let name_input = self.studio_ui.new_name_input.clone();
        let folder_input = self.studio_ui.new_folder_input.clone();
        let view_weak = cx.entity().downgrade();
        let mod_path = game.mod_path.clone();

        window.open_dialog(cx, move |dialog: Dialog, _window, cx| {
            let typography = theme::typography();
            let raw_name = name_input.read(cx).value().trim().to_string();
            let raw_folder = folder_input.read(cx).value().trim().to_string();
            let effective_folder = if !raw_folder.is_empty() {
                raw_folder
            } else if !raw_name.is_empty() {
                mod_studio::folder_slug(&raw_name)
            } else {
                "my_mod".to_string()
            };
            let target_preview = mod_path.join(&effective_folder);
            let folder_valid = mod_studio::validate_folder_name(&effective_folder).is_ok();
            let advanced_open = view_weak
                .upgrade()
                .map(|view| view.read(cx).studio_ui.create_advanced_open)
                .unwrap_or(false);

            let view_toggle = view_weak.clone();
            let view_create = view_weak.clone();

            let form = v_form()
                .child(
                    field()
                        .label(pick(lang, "Mod 名称", "Mod name"))
                        .description(pick(
                            lang,
                            "支持中文，显示在启动器与创意工坊中。",
                            "Supports Unicode and is shown in the launcher and Workshop.",
                        ))
                        .child(
                            Input::new(&name_input)
                                .aria_label(pick(lang, "Mod 名称", "Mod name"))
                                .w_full()
                                .h(px(studio_control_height())),
                        ),
                )
                .child(
                    field()
                        .label(pick(lang, "实际目录（纯英文安全路径）", "Target directory (ASCII-safe)"))
                        .description(pick(
                            lang,
                            "自动生成纯英文/数字目录名，避免游戏无法加载中文路径。",
                            "Generated as an ASCII folder so the game can load it reliably.",
                        ))
                        .child(
                            div()
                                .w_full()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(cx.theme().background)
                                .border_1()
                                .border_color(if folder_valid {
                                    cx.theme().border
                                } else {
                                    cx.theme().danger
                                })
                                .font_family(typography.mono())
                                .text_size(px(typography.helper()))
                                .text_color(if folder_valid {
                                    cx.theme().foreground
                                } else {
                                    cx.theme().danger
                                })
                                .truncate()
                                .child(target_preview.display().to_string()),
                        ),
                )
                .child(
                    field().label_indent(false).child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                crate::ui::shared::kit_button("studio-create-advanced-toggle", crate::ui::shared::ButtonKind::Ghost)
                                    .xsmall()
                                    .tab_stop(true)
                                    .icon(Icon::new(IconName::ChevronDown))
                                    .label(pick(
                                        lang,
                                        "高级设置（自定义文件夹名）",
                                        "Advanced (custom folder name)",
                                    ))
                                    .on_click(move |_, _, cx| {
                                        let _ = view_toggle.update(cx, |this, cx| {
                                            this.studio_ui.create_advanced_open =
                                                !this.studio_ui.create_advanced_open;
                                            cx.notify();
                                        });
                                    }),
                            )
                            .child(
                                Collapsible::new().open(advanced_open).content(
                                    div().pt_2().child(
                                        field()
                                            .label(pick(lang, "文件夹名", "Folder name"))
                                            .description(pick(
                                                lang,
                                                "仅限 ASCII 字母、数字、点、下划线、连字符。",
                                                "ASCII letters, digits, dot, underscore, hyphen only.",
                                            ))
                                            .child(
                                                Input::new(&folder_input)
                                                    .aria_label(pick(lang, "文件夹名", "Folder name"))
                                                    .w_full()
                                                    .h(px(studio_control_height())),
                                            ),
                                    ),
                                ),
                            ),
                    ),
                );

            dialog
                .w(px(500.0))
                .title(pick(lang, "新建 Mod 草稿", "New Mod Draft"))
                .overlay(true)
                .overlay_closable(true)
                .child(form)
                .footer(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            crate::ui::shared::kit_button("studio-create-cancel", crate::ui::shared::ButtonKind::Secondary)
                                .tab_stop(true)
                                .label(pick(lang, "取消", "Cancel"))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            crate::ui::shared::kit_button("studio-create", crate::ui::shared::ButtonKind::Primary)
                                .disabled(!folder_valid)
                                .tab_stop(true)
                                .label(pick(lang, "创建草稿", "Create draft"))
                                .on_click(move |_, window, cx| {
                                    let _ = view_create.update(cx, |this, cx| {
                                        this.create_studio_draft(window, cx);
                                    });
                                }),
                        ),
                )
        });
    }

    fn studio_draft_list(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let filtered = self.filtered_studio_drafts(cx);
        let total = self.studio_ui.studio_drafts.len();
        let count = filtered.len();
        let typography = theme::typography();
        let meta_size = typography.helper();
        let title_size = typography.table();
        let row_height = studio_row_height() + meta_size + 14.0;
        let thumbnail = 34.0;
        let dirty_folder = if self.studio_ui.studio_dirty {
            self.studio_ui.studio_selected.clone()
        } else {
            None
        };

        let rows = div()
            .id("studio-draft-rows")
            .w_full()
            .when(!self.narrow, |list| list.flex_1().min_h_0())
            .when(self.narrow, |list| {
                list.h(px(count.min(4) as f32 * row_height))
            })
            .flex()
            .flex_col()
            .gap_1()
            .overflow_y_scrollbar()
            .children(filtered.iter().map(|draft| {
                let folder = draft.folder_name.clone();
                let path = draft.path.clone();
                let path_copy = path.to_string_lossy().to_string();
                let workshop_id =
                    draft.workshop_id.clone().filter(|id| !id.trim().is_empty());
                let selected = self.studio_ui.studio_selected.as_ref() == Some(&folder);
                let is_dirty = dirty_folder.as_deref() == Some(folder.as_str());
                let has_cover = draft_picture_path(draft).is_some();
                let foreground = cx.theme().foreground;
                let muted = cx.theme().muted_foreground;
                let accent = cx.theme().info;
                let warning = cx.theme().warning;
                let status_text = if is_dirty {
                    pick(lang, "未保存修改", "Unsaved")
                } else if workshop_id.is_some() {
                    pick(lang, "已绑定工坊", "Bound")
                } else if !has_cover {
                    pick(lang, "未发布 · 无封面", "Draft · No cover")
                } else {
                    pick(lang, "未发布草稿", "Draft")
                };
                let status_color = if is_dirty {
                    warning
                } else if workshop_id.is_some() {
                    accent
                } else {
                    muted
                };
                let label = format!("{} · {}", draft.name, folder);
                let open_path = path.clone();
                let ws_for_menu = workshop_id.clone();
                let game_id_for_menu = draft.game_id.clone();
                let view_weak = cx.entity().downgrade();
                div()
                    .id(format!("studio-draft-wrap-{folder}"))
                    .w_full()
                    .flex_shrink_0()
                    .context_menu(move |menu: PopupMenu, _window, _cx| {
                        let open_path = open_path.clone();
                        let path_copy = path_copy.clone();
                        let ws_for_menu = ws_for_menu.clone();
                        let game_id_for_menu = game_id_for_menu.clone();
                        let view_open = view_weak.clone();
                        let view_launcher = view_weak.clone();
                        let view_browser = view_weak.clone();
                        let view_steam = view_weak.clone();
                        let menu = menu
                            .item(
                                PopupMenuItem::new(pick(lang, "打开目录", "Open folder"))
                                    .on_click(move |_, _, cx| {
                                        let p = open_path.clone();
                                        let _ = view_open.update(cx, |this, cx| {
                                            this.open_studio_draft_path(&p, cx);
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new(pick(lang, "复制路径", "Copy path"))
                                    .icon(Icon::new(IconName::Copy))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            path_copy.clone(),
                                        ));
                                    }),
                            );
                        if let Some(id) = ws_for_menu {
                            let id_launcher = id.clone();
                            let id_browser = id.clone();
                            let id_steam = id.clone();
                            menu.separator()
                                .item(
                                    PopupMenuItem::new(pick(
                                        lang,
                                        "启动器内查看",
                                        "Open in launcher",
                                    ))
                                    .on_click(move |_, window, cx| {
                                        let game_id = game_id_for_menu.clone();
                                        let id = id_launcher.clone();
                                        let _ = view_launcher.update(cx, |this, cx| {
                                            this.open_studio_workshop_in_launcher(
                                                &game_id, &id, window, cx,
                                            );
                                        });
                                    }),
                                )
                                .item(
                                    PopupMenuItem::new(pick(
                                        lang,
                                        "浏览器查看",
                                        "Open in browser",
                                    ))
                                    .icon(Icon::new(IconName::Globe))
                                    .on_click(move |_, _, cx| {
                                        let id = id_browser.clone();
                                        let _ = view_browser.update(cx, |this, cx| {
                                            this.open_studio_workshop_url(&id, cx);
                                        });
                                    }),
                                )
                                .item(
                                    PopupMenuItem::new(pick(
                                        lang,
                                        "Steam 内查看",
                                        "Open in Steam",
                                    ))
                                    .icon(Icon::new(IconName::ExternalLink))
                                    .on_click(move |_, _, cx| {
                                        let id = id_steam.clone();
                                        let _ = view_steam.update(cx, |this, cx| {
                                            this.open_studio_workshop_in_steam(&id, cx);
                                        });
                                    }),
                                )
                        } else {
                            menu
                        }
                    })
                    .child(
                        ListItem::new(format!("studio-draft-row-{folder}"))
                            .selected(selected)
                            .accessibility_label(label)
                            .w_full()
                            .h(px(row_height))
                            .px_2()
                            .rounded_md()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_studio_draft_by_folder(&folder, window, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .gap_2p5()
                                    .child(studio_thumbnail(
                                        draft_picture_path(draft),
                                        thumbnail,
                                        thumbnail,
                                        true,
                                        "\u{e70f}",
                                        false,
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(title_size))
                                                    .text_color(foreground)
                                                    .child(draft.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(meta_size))
                                                    .text_color(status_color)
                                                    .child(status_text),
                                            ),
                                    ),
                            ),
                    )
            }));

        let rows_container = rows;

        let filter_bar = TabBar::new("studio-draft-filter")
            .segmented()
            .xsmall()
            .w_full()
            .selected_index(self.studio_ui.draft_filter.index())
            .children([
                Tab::new().label(pick(lang, "全部", "All")),
                Tab::new().label(pick(lang, "未发布", "Draft")),
                Tab::new().label(pick(lang, "已绑定", "Bound")),
            ])
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                this.studio_ui.draft_filter = StudioDraftFilter::from_index(*index);
                cx.notify();
            }));

        div()
            .flex()
            .flex_col()
            .gap_2p5()
            .min_h_0()
            .when(self.narrow, |list| list.w_full().pb_3().border_b_1().border_color(cx.theme().border))
            .when(!self.narrow, |list| {
                list.w(px(252.0)).h_full().flex_shrink_0()
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_size(px(typography.table()))
                            .child(div().font_semibold().child(pick(lang, "草稿", "Drafts")))
                            .child(Tag::secondary().small().child(if count == total {
                                total.to_string()
                            } else {
                                format!("{count}/{total}")
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                crate::ui::shared::kit_button("studio-refresh", crate::ui::shared::ButtonKind::Ghost)
                                    .xsmall()
                                    .tab_stop(true)
                                    .label(pick(lang, "刷新", "Refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(game) = this.active_game() {
                                            this.reload_studio_drafts_for(&game);
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                crate::ui::shared::kit_button("studio-open-create", crate::ui::shared::ButtonKind::Primary)
                                    .xsmall()
                                    .tab_stop(true)
                                    .label(pick(lang, "新建", "New"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_studio_create_dialog(window, cx);
                                    })),
                            ),
                    ),
            )
            .child({
                let draft_suggest_items: Vec<SuggestItem> = filtered
                    .iter()
                    .flat_map(|draft| {
                        let mut rows = vec![SuggestItem::new(
                            draft.name.clone(),
                            pick(lang, "草稿", "Draft"),
                        )];
                        if !draft.folder_name.is_empty()
                            && draft.folder_name != draft.name
                        {
                            rows.push(SuggestItem::new(
                                draft.folder_name.clone(),
                                pick(lang, "目录", "Folder"),
                            ));
                        }
                        rows
                    })
                    .collect();
                let draft_repo = self
                    .app_data
                    .as_ref()
                    .map(|d| d.repos().search_history.clone());
                let draft_suggest = search_suggest_state(
                    &self.search_suggests,
                    "studio_drafts",
                    &self.studio_ui.draft_search_input,
                    draft_repo,
                    draft_suggest_items,
                    lang,
                    window,
                    cx,
                    None,
                );
                Input::new(&self.studio_ui.draft_search_input)
                    .list(&draft_suggest)
                    .prefix(Icon::new(IconName::Search))
                    .aria_label(pick(lang, "搜索草稿", "Search drafts"))
                    .w_full()
                    .h(px(studio_control_height()))
            })
            .child(filter_bar)
            .when(count > 0, |list| list.child(rows_container))
            .when(count == 0, |list| {
                list.child(
                    Empty::new().header(
                        EmptyHeader::new().description(EmptyDescription::new().child(if total == 0 {
                            pick(lang, "还没有本地草稿。", "No local drafts yet.")
                        } else {
                            pick(lang, "没有匹配的草稿。", "No matching drafts.")
                        })),
                    ),
                )
            })
    }

    fn studio_editor(
        &self,
        draft: &ModDraft,
        game: &GameInstallation,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.lang;
        let typography = theme::typography();
        let muted = cx.theme().muted_foreground;
        let bound_id = draft
            .workshop_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        let bound = bound_id.is_some();
        let update_blocked = bound
            && matches!(
                self.studio_ui.studio_ownership,
                Some(mod_studio::WorkshopOwnership::OtherAccount)
                    | Some(mod_studio::WorkshopOwnership::OtherApp)
            );
        let publish_platform_available =
            studio_publish_platform_available(&draft.game_id, update_blocked);
        let studio = &self.studio_ui;

        let cover_button = crate::ui::shared::kit_button("studio-cover-pick", crate::ui::shared::ButtonKind::Ghost)
            .tab_stop(true)
            .tooltip(pick(
                lang,
                "点击选择并替换主封面（小于 1 MB）",
                "Click to choose and replace main cover (under 1 MB)",
            ))
            .p_0()
            .w(px(64.0))
            .h(px(64.0))
            .flex_shrink_0()
            .on_click(cx.listener(|this, _, window, cx| this.pick_studio_cover(window, cx)))
            .child(studio_thumbnail(
                draft_picture_path(draft),
                64.0,
                64.0,
                true,
                "\u{e8b9}",
                true,
            ));

        let header = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .pb_3()
            .child(cover_button)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(typography.section_size()))
                                    .font_semibold()
                                    .text_color(cx.theme().foreground)
                                    .child(draft.name.clone()),
                            )
                            .when(studio.studio_dirty, |row| {
                                row.child(
                                    Tag::warning()
                                        .outline()
                                        .small()
                                        .child(pick(lang, "未保存", "Unsaved")),
                                )
                            })
                            .child(if bound {
                                Tag::info()
                                    .outline()
                                    .small()
                                    .child(pick(lang, "已绑定工坊", "Bound"))
                            } else {
                                Tag::secondary()
                                    .outline()
                                    .small()
                                    .child(pick(lang, "未绑定", "Unbound"))
                            }),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family(typography.mono())
                            .text_size(px(typography.helper()))
                            .text_color(muted)
                            .child(draft.path.display().to_string()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when_some(bound_id.clone(), |row, id| {
                        let view = cx.entity().downgrade();
                        let game_id = draft.game_id.clone();
                        row.child(
                            crate::ui::shared::kit_button("studio-open-workshop", crate::ui::shared::ButtonKind::Secondary)
                                .tab_stop(true)
                                .icon(Icon::new(IconName::Globe))
                                .label(pick(lang, "查看工坊", "Workshop"))
                                .dropdown_caret(true)
                                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                                    let view_launcher = view.clone();
                                    let view_browser = view.clone();
                                    let view_steam = view.clone();
                                    let game_id = game_id.clone();
                                    let id_launcher = id.clone();
                                    let id_browser = id.clone();
                                    let id_steam = id.clone();
                                    menu.item(
                                        PopupMenuItem::new(pick(
                                            lang,
                                            "启动器内查看",
                                            "Open in launcher",
                                        ))
                                        .on_click(move |_, window, cx| {
                                            let game_id = game_id.clone();
                                            let id = id_launcher.clone();
                                            let _ = view_launcher.update(cx, |this, cx| {
                                                this.open_studio_workshop_in_launcher(
                                                    &game_id, &id, window, cx,
                                                );
                                            });
                                        }),
                                    )
                                    .item(
                                        PopupMenuItem::new(pick(
                                            lang,
                                            "浏览器查看",
                                            "Open in browser",
                                        ))
                                        .icon(Icon::new(IconName::Globe))
                                        .on_click(move |_, _, cx| {
                                            let id = id_browser.clone();
                                            let _ = view_browser.update(cx, |this, cx| {
                                                this.open_studio_workshop_url(&id, cx);
                                            });
                                        }),
                                    )
                                    .item(
                                        PopupMenuItem::new(pick(
                                            lang,
                                            "Steam 内查看",
                                            "Open in Steam",
                                        ))
                                        .icon(Icon::new(IconName::ExternalLink))
                                        .on_click(move |_, _, cx| {
                                            let id = id_steam.clone();
                                            let _ = view_steam.update(cx, |this, cx| {
                                                this.open_studio_workshop_in_steam(&id, cx);
                                            });
                                        }),
                                    )
                                }),
                        )
                    })
                    .child(
                        crate::ui::shared::kit_button("studio-open-directory", crate::ui::shared::ButtonKind::Secondary)
                            .small()
                            .tab_stop(true)
                            .label(pick(lang, "打开目录", "Open folder"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_studio_directory(cx)
                            })),
                    ),
            );

        let tabs = TabBar::new("studio-detail-tabs")
            .underline()
            .w_full()
            .selected_index(studio.detail_tab.index())
            .children([
                Tab::new().label(pick(lang, "基本信息", "Basic")),
                Tab::new().label(pick(lang, "媒体与描述", "Media & Description")),
                Tab::new().label(pick(lang, "发布与备份", "Publish & Backup")),
            ])
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                this.studio_ui.detail_tab = StudioDetailTab::from_index(*index);
                cx.notify();
            }));

        let tab_body = match studio.detail_tab {
            StudioDetailTab::Basic => self.studio_tab_basic(draft, game, cx),
            StudioDetailTab::Media => self.studio_tab_media(draft, cx),
            StudioDetailTab::Publish => self.studio_tab_publish(draft, cx),
        };

        let footer = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(Separator::horizontal())
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .pt_1()
                    .child(
                        crate::ui::shared::kit_button("studio-save", crate::ui::shared::ButtonKind::Secondary)
                            .tab_stop(true)
                            .label(pick(lang, "保存草稿", "Save draft"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_studio_draft(window, cx)
                            })),
                    )
                    .child(
                        crate::ui::shared::kit_button("studio-package", crate::ui::shared::ButtonKind::Secondary)
                            .tab_stop(true)
                            .label(pick(lang, "打包 ZIP", "Package ZIP"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.package_studio_draft(window, cx)
                            })),
                    )
                    .child(
                        crate::ui::shared::kit_button("studio-preview", crate::ui::shared::ButtonKind::Secondary)
                            .tab_stop(true)
                            .label(pick(lang, "预览发布参数", "Preview publish"))
                            .on_click(cx.listener(|this, _, _, cx| this.preview_studio_draft(cx))),
                    )
                    .when(studio.studio_dirty, |row| {
                        row.child(
                            Tag::warning()
                                .outline()
                                .small()
                                .child(pick(lang, "有未保存改动", "Unsaved changes")),
                        )
                    })
                    .child(div().flex_1().min_w(px(8.0)))
                    .child(
                        crate::ui::shared::kit_button("studio-publish", crate::ui::shared::ButtonKind::Primary)
                            .disabled(
                                studio.studio_publishing
                                    || studio.paradox_publishing
                                    || studio.studio_ownership_checking
                                    || !publish_platform_available,
                            )
                            .tab_stop(true)
                            .label(pick(lang, "发布…", "Publish…"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.publish_studio_draft(window, cx)
                            })),
                    ),
            )
            .when(studio.studio_publish_pending, |footer| {
                footer.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div().flex_1().min_w(px(200.0)).child(
                                Alert::warning(
                                    "studio-publish-pending",
                                    pick(
                                        lang,
                                        "确认把这个 Mod 上传到 Steam 工坊？",
                                        "Upload this mod to the Steam Workshop?",
                                    ),
                                )
                                .banner(),
                            ),
                        )
                        .child(
                            crate::ui::shared::kit_button("studio-publish-confirm", crate::ui::shared::ButtonKind::Primary)
                                .small()
                                .tab_stop(true)
                                .label(pick(lang, "确认上传", "Upload now"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_studio_publish(cx)
                                })),
                        )
                        .child(
                            crate::ui::shared::kit_button("studio-publish-cancel", crate::ui::shared::ButtonKind::Secondary)
                                .small()
                                .tab_stop(true)
                                .label(pick(lang, "取消", "Cancel"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_studio_publish(cx)
                                })),
                        ),
                )
            });

        div()
            .flex_1()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .child(header)
            .when(!draft.folder_name.is_ascii(), |col| {
                col.child(
                    div().pb_2().child(
                        Alert::warning(
                            "studio-non-ascii-warning",
                            pick(
                                lang,
                                "此目录名含非 ASCII 字符，保留现有路径且不会自动移动。",
                                "This folder contains non-ASCII characters; the existing path is kept.",
                            ),
                        )
                        .banner(),
                    ),
                )
            })
            .child(tabs)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .py_3()
                    .pr_2()
                    .child(tab_body),
            )
            .child(footer)
    }

    fn studio_tab_basic(
        &self,
        _draft: &ModDraft,
        game: &GameInstallation,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.lang;
        let studio = &self.studio_ui;

        let metadata_group = GroupBox::new()
            .outline()
            .title(pick(lang, "基础信息", "Metadata"))
            .child(
                v_form()
                    .child(
                        field().label_indent(false).child(
                            studio_row()
                                .child(studio_input_field(
                                    pick(lang, "名称", "Name"),
                                    &studio.name_input,
                                    200.0,
                                    cx,
                                ))
                                .child(studio_input_field(
                                    pick(lang, "版本", "Version"),
                                    &studio.version_input,
                                    108.0,
                                    cx,
                                ))
                                .child(studio_input_field(
                                    pick(lang, "支持版本", "Supported version"),
                                    &studio.supported_input,
                                    140.0,
                                    cx,
                                )),
                        ),
                    )
                    .child(
                        field()
                            .label(pick(lang, "YouTube 视频", "YouTube video"))
                            .child(
                                Input::new(&studio.youtube_input)
                                    .aria_label(pick(lang, "YouTube 视频", "YouTube video"))
                                    .w_full()
                                    .h(px(studio_control_height())),
                            ),
                    ),
            );

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(metadata_group)
            .child(self.studio_tag_candidates(game, cx))
    }

    fn studio_tab_media(&self, draft: &ModDraft, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                GroupBox::new()
                    .outline()
                    .title(pick(lang, "附加预览与媒体", "Media & Previews"))
                    .child(self.studio_media_editor(draft, cx)),
            )
            .child(
                GroupBox::new()
                    .outline()
                    .title(pick(lang, "Mod 描述", "Description"))
                    .child(self.studio_description_editor(cx)),
            )
    }

    fn studio_tab_publish(&self, draft: &ModDraft, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let typography = theme::typography();
        let muted = cx.theme().muted_foreground;
        let studio = &self.studio_ui;
        let visibility = normalize_visibility_choice(&studio.studio_visibility);
        let visibility_values = ["public", "friends", "private", "unlisted"];
        let visibility_controls = segmented_group("studio-visibility")
            .children(visibility_values.iter().enumerate().map(|(index, value)| {
                segment_item(format!("studio-visibility-{index}"), visibility == *value)
                    .label(visibility_label(value, lang))
            }))
            .on_click(cx.listener(move |this, states: &Vec<bool>, _, cx| {
                let Some(index) = states.iter().position(|checked| *checked) else {
                    cx.notify();
                    return;
                };
                let Some(value) = visibility_values.get(index).copied() else {
                    return;
                };
                if this.studio_ui.studio_visibility != value {
                    this.studio_ui.studio_visibility = value.to_string();
                    this.studio_ui.studio_dirty = true;
                    this.invalidate_studio_preview(cx);
                }
            }));

        let publish_group = GroupBox::new()
            .outline()
            .title(pick(lang, "Steam 工坊发布设置", "Steam Workshop Publish"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        studio_row()
                            .items_start()
                            .child(
                                studio_field(pick(lang, "可见性", "Visibility"), cx)
                                    .flex_shrink_0()
                                    .child(visibility_controls),
                            )
                            .child(
                                studio_row()
                                    .w(px(268.0))
                                    .max_w(relative(1.))
                                    .flex_grow(1.0)
                                    .child(studio_input_field(
                                        pick(lang, "工坊 ID", "Workshop ID"),
                                        &studio.workshop_id_input,
                                        156.0,
                                        cx,
                                    ))
                                    .child(
                                        crate::ui::shared::kit_button("studio-bind", crate::ui::shared::ButtonKind::Secondary)
                                            .tab_stop(true)
                                            .label(pick(lang, "核验并绑定", "Verify and bind"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.bind_studio_workshop(window, cx)
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(typography.helper()))
                            .text_color(muted)
                            .child(self.studio_ownership_label(draft)),
                    )
                    .when_some(studio.studio_package_path.as_ref(), |col, path| {
                        col.child(
                            div()
                                .min_w_0()
                                .text_size(px(typography.helper()))
                                .font_family(typography.mono())
                                .text_color(muted)
                                .child(format!(
                                    "{} {}",
                                    pick(lang, "已生成 ZIP：", "Packaged ZIP:"),
                                    path.display()
                                )),
                        )
                    })
                    .when_some(studio.studio_published_id.as_ref(), |col, id| {
                        col.child(
                            div()
                                .text_size(px(typography.helper()))
                                .text_color(muted)
                                .child(format!(
                                    "{} {}",
                                    pick(lang, "当前工坊条目：", "Current Workshop item:"),
                                    id
                                )),
                        )
                    })
                    .when_some(studio.studio_preview.as_ref(), |col, preview| {
                        col.child(studio_publish_preview(preview, lang, cx))
                    }),
            );

        let paradox_settings = &studio.paradox_settings;
        let paradox_group = GroupBox::new()
            .outline()
            .title(pick(lang, "Paradox Mods 发布目标", "Paradox Mods Destination"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        studio_field(pick(lang, "已有 Mod ID（可选）", "Existing Mod ID (optional)"), cx)
                            .w(px(180.0))
                            .max_w(relative(1.0))
                            .child(
                                Input::new(&studio.paradox_mod_id_input)
                                    .aria_label(pick(lang, "已有 Mod ID", "Existing Mod ID"))
                                    .w_full()
                                    .h(px(studio_control_height())),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(typography.helper()))
                            .text_color(muted)
                            .child(pick(
                                lang,
                                "留空表示首次发布；填写已发布的 Paradox Mod ID 后作为新版本更新。封面、截图与描述沿用当前草稿。",
                                "Leave empty for a first publish. Enter an existing Paradox Mod ID to add a new version. Cover, screenshots and description reuse this draft.",
                            )),
                    )
                    .child(
                        studio_field(pick(lang, "截图文件", "Screenshot files"), cx)
                            .child(
                                studio_row()
                                    .items_start()
                                    .child(
                                        div().min_w(px(240.0)).max_w(relative(1.0)).flex_grow(1.0).child(
                                            Input::new(&studio.screenshot_input)
                                                .aria_label(pick(lang, "截图文件", "Screenshot files"))
                                                .w_full()
                                                .h(px(studio_control_height())),
                                        ),
                                    )
                                    .child(
                                        crate::ui::shared::kit_button(
                                            "studio-paradox-screenshots",
                                            crate::ui::shared::ButtonKind::Secondary,
                                        )
                                        .small()
                                        .tab_stop(true)
                                        .label(pick(lang, "应用列表", "Apply list"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.set_paradox_screenshots(window, cx)
                                        })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(typography.helper()))
                                    .text_color(muted)
                                    .child(if paradox_settings.screenshot_files.is_empty() {
                                        pick(lang, "未手动指定时，自动使用草稿媒体中的图片。", "When empty, images already in draft media are used.")
                                    } else {
                                        pick(lang, "以文件夹内文件名指定，逗号分隔。", "Use file names inside the mod folder, separated by commas.")
                                    }),
                            ),
                    )
                    .child(
                        studio_field(pick(lang, "依赖", "Dependencies"), cx).child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    studio_row()
                                        .items_start()
                                        .child(
                                            div().min_w(px(120.0)).max_w(px(180.0)).flex_grow(1.0).child(
                                                Input::new(&studio.dependency_input)
                                                    .aria_label(pick(lang, "依赖 Mod ID", "Dependency Mod ID"))
                                                    .w_full()
                                                    .h(px(studio_control_height())),
                                            ),
                                        )
                                        .child(
                                            crate::ui::shared::kit_button(
                                                "studio-paradox-dep-add",
                                                crate::ui::shared::ButtonKind::Secondary,
                                            )
                                            .small()
                                            .tab_stop(true)
                                            .label(pick(lang, "添加 Mod 依赖", "Add mod dependency"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.add_paradox_mod_dependency(window, cx)
                                            })),
                                        )
                                        .child(
                                            div().min_w(px(140.0)).max_w(px(220.0)).flex_grow(1.0).child(
                                                Input::new(&studio.dlc_dependency_input)
                                                    .aria_label(pick(lang, "DLC 名称", "DLC name"))
                                                    .w_full()
                                                    .h(px(studio_control_height())),
                                            ),
                                        )
                                        .child(
                                            crate::ui::shared::kit_button(
                                                "studio-paradox-dlc-add",
                                                crate::ui::shared::ButtonKind::Secondary,
                                            )
                                            .small()
                                            .tab_stop(true)
                                            .label(pick(lang, "添加 DLC 依赖", "Add DLC dependency"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.add_paradox_dlc_dependency(window, cx)
                                            })),
                                        ),
                                )
                                .when(!paradox_settings.dependencies.is_empty(), |list| {
                                    list.child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_2()
                                            .children(paradox_settings.dependencies.iter().enumerate().map(
                                                |(index, dependency)| {
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .rounded_md()
                                                        .bg(cx.theme().secondary)
                                                        .px_2()
                                                        .py_1()
                                                        .text_size(px(typography.helper()))
                                                        .child(dependency.label())
                                                        .child(
                                                            crate::ui::shared::kit_button(
                                                                ("studio-paradox-dep-remove", index),
                                                                crate::ui::shared::ButtonKind::Ghost,
                                                            )
                                                            .small()
                                                            .tab_stop(true)
                                                            .label(pick(lang, "移除", "Remove"))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.remove_paradox_dependency(index, cx)
                                                            })),
                                                        )
                                                },
                                            )),
                                    )
                                }),
                        ),
                    )
                    .child(studio_changelog_field(
                        pick(lang, "更新日志", "Changelog"),
                        &studio.changelog_input,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                crate::ui::shared::kit_button(
                                    "studio-paradox-preview",
                                    crate::ui::shared::ButtonKind::Secondary,
                                )
                                .small()
                                .disabled(studio.paradox_publishing)
                                .tab_stop(true)
                                .label(pick(lang, "检查 Paradox 发布", "Check Paradox publish"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.preview_paradox_publish(cx)
                                })),
                            )
                            .child(
                                crate::ui::shared::kit_button(
                                    "studio-paradox-publish",
                                    crate::ui::shared::ButtonKind::Primary,
                                )
                                .small()
                                .disabled(studio.paradox_publishing)
                                .tab_stop(true)
                                .label(
                                    if studio
                                        .paradox_preview
                                        .as_ref()
                                        .is_some_and(|item| item.update)
                                    {
                                        pick(lang, "更新到 Paradox Mods", "Update on Paradox Mods")
                                    } else {
                                        pick(lang, "发布到 Paradox Mods", "Publish to Paradox Mods")
                                    },
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.request_paradox_publish(cx)
                                })),
                            ),
                    )
                    .when(studio.paradox_publish_pending, |panel| {
                        panel.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div().flex_1().min_w(px(200.0)).child(
                                        Alert::warning(
                                            "studio-paradox-pending",
                                            pick(
                                                lang,
                                                "这会把上传写入已登录的 Paradox Mods 账号。确认继续？",
                                                "This will write to the signed-in Paradox Mods account. Continue?",
                                            ),
                                        )
                                        .banner(),
                                    ),
                                )
                                .child(
                                    crate::ui::shared::kit_button(
                                        "studio-paradox-confirm",
                                        crate::ui::shared::ButtonKind::Primary,
                                    )
                                    .small()
                                    .tab_stop(true)
                                    .label(pick(lang, "确认发布", "Publish now"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_paradox_publish(cx)
                                    })),
                                )
                                .child(
                                    crate::ui::shared::kit_button(
                                        "studio-paradox-cancel",
                                        crate::ui::shared::ButtonKind::Secondary,
                                    )
                                    .small()
                                    .tab_stop(true)
                                    .label(pick(lang, "取消", "Cancel"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_paradox_publish(cx)
                                    })),
                                ),
                        )
                    })
                    .when_some(studio.paradox_progress.as_ref(), |panel, progress| {
                        panel.child(studio_paradox_progress(progress, cx))
                    })
                    .when_some(studio.paradox_outcome.as_ref(), |panel, outcome| {
                        panel.child(
                            div()
                                .text_size(px(typography.helper()))
                                .text_color(cx.theme().muted_foreground)
                                .child(super::actions_paradox::paradox_outcome_label(
                                    outcome, lang,
                                )),
                        )
                    })
                    .when_some(studio.paradox_preview.as_ref(), |panel, preview| {
                        panel.child(studio_paradox_preview(preview, lang, cx))
                    }),
            );

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(publish_group)
            .child(paradox_group)
            .child(self.studio_recovery_panel(cx))
    }

    fn studio_recovery_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let mut content = div().flex().flex_col().gap_2().child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(px(typography.helper()))
                        .text_color(cx.theme().muted_foreground)
                        .child(if self.studio_ui.studio_recoveries.is_empty() {
                            pick(
                                lang,
                                "尚无已登记项目快照；发布前会自动创建快照。",
                                "No registered project snapshot yet; publishing creates one first.",
                            )
                        } else {
                            pick(
                                lang,
                                "快照仅在目标目录不存在时写入，不会覆盖已有文件。",
                                "Restore only writes when the target folder is missing.",
                            )
                        }),
                )
                .child(
                    crate::ui::shared::kit_button("studio-recovery-refresh", crate::ui::shared::ButtonKind::Secondary)
                        .small()
                        .disabled(self.studio_ui.studio_recovery_busy)
                        .tab_stop(true)
                        .label(pick(lang, "刷新恢复状态", "Refresh recovery"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.refresh_studio_recovery(cx)
                        })),
                ),
        );

        if let Some(error) = self.studio_ui.studio_recovery_error.clone() {
            content = content.child(Alert::error("studio-recovery-error", error).banner());
        }
        for recovery in &self.studio_ui.studio_recoveries {
            let project_id = recovery.project_id.clone();
            let restore_project = project_id.clone();
            let source = recovery
                .snapshot_path
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "-".to_string());
            let target = recovery.target.display().to_string();
            let workshop = recovery.workshop_id.clone().unwrap_or_else(|| "-".to_string());
            let offline_disk = !super::workflow::path_root_online(&recovery.target);
            let health = match recovery.health {
                mod_studio::ProjectHealth::Ready if offline_disk => {
                    pick(lang, "快照可用，目标盘离线", "Snapshot ready, target disk offline")
                }
                mod_studio::ProjectHealth::Ready => pick(lang, "可恢复", "Restorable"),
                mod_studio::ProjectHealth::Changed => pick(lang, "本地已改动", "Locally changed"),
                mod_studio::ProjectHealth::Missing if offline_disk => {
                    pick(lang, "目标盘离线（保留项目行）", "Target disk offline (project kept)")
                }
                mod_studio::ProjectHealth::Missing => pick(lang, "本地丢失", "Missing locally"),
                mod_studio::ProjectHealth::NoSnapshot => pick(lang, "尚无快照", "No snapshot"),
                mod_studio::ProjectHealth::Conflict => pick(lang, "冲突", "Conflict"),
                mod_studio::ProjectHealth::PermissionDenied => pick(lang, "无权限", "No permission"),
            };
            let restore_id = project_id.clone();
            content = content.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(typography.helper()))
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{} · {} · {}", recovery.name, health, recovery.detail))
                            .child(format!(
                                "{} {} · {} {} · {} {}",
                                pick(lang, "来源", "Source"),
                                source,
                                pick(lang, "目标", "Target"),
                                target,
                                pick(lang, "工坊", "Workshop"),
                                workshop,
                            )),
                    )
                    .when(recovery.can_restore && !offline_disk, |row| {
                        row.child(
                            crate::ui::shared::kit_button(format!("studio-restore-{restore_id}"), crate::ui::shared::ButtonKind::Secondary)
                                .tab_stop(true)
                                .label(pick(lang, "恢复快照", "Restore snapshot"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.confirm_studio_restore(restore_project.clone(), cx)
                                })),
                        )
                    }),
            );
        }
        if !self.studio_ui.studio_missing_snapshots.is_empty() {
            content = content.child(
                Alert::warning(
                    "studio-missing-snapshots",
                    format!(
                        "{} {}",
                        pick(lang, "检测到丢失或损坏的快照：", "Unusable snapshots detected:"),
                        self.studio_ui
                            .studio_missing_snapshots
                            .iter()
                            .map(|snapshot| snapshot.reason.label())
                            .collect::<Vec<_>>()
                            .join("、")
                    ),
                )
                .banner(),
            );
        }
        if self.studio_ui.studio_restore_pending.is_some() {
            content = content.child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div().flex_1().min_w(px(200.0)).child(
                            Alert::warning(
                                "studio-restore-confirm-bar",
                                pick(
                                    lang,
                                    "恢复只会在目标不存在时写入，已有目录不会被覆盖。确认恢复？",
                                    "Restore never overwrites an existing target. Restore now?",
                                ),
                            )
                            .banner(),
                        ),
                    )
                    .child(
                        crate::ui::shared::kit_button("studio-restore-confirm", crate::ui::shared::ButtonKind::Primary)
                            .small()
                            .tab_stop(true)
                            .label(pick(lang, "确认恢复", "Confirm restore"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.restore_studio_snapshot(window, cx);
                            })),
                    )
                    .child(
                        crate::ui::shared::kit_button("studio-restore-cancel", crate::ui::shared::ButtonKind::Secondary)
                            .small()
                            .tab_stop(true)
                            .label(pick(lang, "取消", "Cancel"))
                            .on_click(
                                cx.listener(|this, _, _, cx| this.cancel_studio_restore(cx)),
                            ),
                    ),
            );
        }
        if self.studio_ui.studio_restore_can_retry {
            let last = self.studio_ui.studio_restore_last_project.clone();
            content = content.child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div().flex_1().min_w(px(200.0)).child(
                            Alert::warning(
                                "studio-restore-retry-bar",
                                pick(
                                    lang,
                                    "上次恢复失败（冲突或校验未通过），未改动现有目录；可重试。",
                                    "The last restore failed (conflict or verification); existing folders were not changed. Retry is available.",
                                ),
                            )
                            .banner(),
                        ),
                    )
                    .when_some(last, |row, project_id| {
                        row.child(
                            crate::ui::shared::kit_button("studio-restore-retry", crate::ui::shared::ButtonKind::Secondary)
                                .small()
                                .tab_stop(true)
                                .label(pick(lang, "重试恢复", "Retry restore"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.confirm_studio_restore(project_id.clone(), cx)
                                })),
                        )
                    }),
            );
        }
        if !self.studio_ui.studio_own_items.is_empty() {
            content = content.child(
                div()
                    .text_size(px(typography.helper()))
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} {}",
                        pick(lang, "本人作品缓存：", "Own Workshop cache:"),
                        self.studio_ui
                            .studio_own_items
                            .iter()
                            .map(|item| item.title.clone())
                            .collect::<Vec<_>>()
                            .join("、")
                    )),
            );
        }

        GroupBox::new()
            .outline()
            .title(pick(lang, "项目备份与恢复", "Project backup and recovery"))
            .child(content)
            .into_any_element()
    }

    fn studio_ownership_label(&self, draft: &ModDraft) -> String {
        let lang = self.lang;
        if self.studio_ui.studio_ownership_checking {
            return pick(lang, "正在核验 Steam 工坊条目归属…", "Checking Steam Workshop ownership…")
                .to_string();
        }
        if draft
            .workshop_id
            .as_deref()
            .is_none_or(|id| id.trim().is_empty())
        {
            return pick(
                lang,
                "未绑定工坊条目：发布时将创建新条目。",
                "No Workshop item bound: publishing will create a new item.",
            )
            .to_string();
        }
        match self.studio_ui.studio_ownership {
            Some(mod_studio::WorkshopOwnership::Owned) => pick(
                lang,
                "归属已核验：当前 Steam 账号与当前游戏，可更新。",
                "Ownership verified for the current Steam account and game; update allowed.",
            )
            .to_string(),
            Some(mod_studio::WorkshopOwnership::OtherAccount) => pick(
                lang,
                "归属不符：条目属于其他 Steam 账号，不能更新。",
                "Ownership mismatch: the item belongs to another Steam account; update blocked.",
            )
            .to_string(),
            Some(mod_studio::WorkshopOwnership::OtherApp) => pick(
                lang,
                "归属不符：条目属于其他游戏，不能更新。",
                "Ownership mismatch: the item belongs to another game; update blocked.",
            )
            .to_string(),
            Some(mod_studio::WorkshopOwnership::Unverified) => pick(
                lang,
                "归属未核验：更新前需点击核验。",
                "Ownership unverified: verify before updating.",
            )
            .to_string(),
            Some(mod_studio::WorkshopOwnership::Unbound) | None => pick(
                lang,
                "已有工坊 ID 尚未核验：点击“核验并绑定”后更新。",
                "Existing Workshop ID not verified yet: verify before updating.",
            )
            .to_string(),
        }
    }

    fn studio_tag_candidates(&self, game: &GameInstallation, cx: &mut Context<Self>) -> GroupBox {
        let lang = self.lang;
        let zh = lang == Lang::Zh;
        let typography = theme::typography();
        let game_id = self.studio_ui.studio_game_id.as_deref().unwrap_or("");
        let app_id = game.app_id;
        let selected = split_tags(self.studio_ui.tags_input.read(cx).value().as_ref());
        let options = mod_studio::tag_options(game_id, &selected);

        let selected_section = div()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .text_size(px(typography.helper()))
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} ({})",
                        pick(lang, "已选标签", "Selected tags"),
                        selected.len()
                    )),
            )
            .child(if selected.is_empty() {
                div()
                    .text_size(px(typography.helper()))
                    .text_color(cx.theme().muted_foreground)
                    .child(pick(lang, "尚未选择标签", "No tags selected"))
            } else {
                div().flex().flex_wrap().gap_1p5().children(
                    selected.iter().enumerate().map(|(index, tag)| {
                        let raw = tag.clone();
                        let display = mod_studio::tag_label(app_id, tag, zh);
                        let tip = if display != raw {
                            format!("{display} ({raw})")
                        } else {
                            raw.clone()
                        };
                        Tag::info().outline().child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(display)
                                .child(
                                    crate::ui::shared::kit_button(format!("studio-selected-tag-{index}"), crate::ui::shared::ButtonKind::Ghost)
                                        .xsmall()
                                        .tab_stop(true)
                                        .tooltip(tip)
                                        .icon(Icon::new(IconName::Close))
                                        .accessibility_label(pick(lang, "移除标签", "Remove tag"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.toggle_studio_tag(&raw, window, cx);
                                        })),
                                ),
                        )
                    }),
                )
            });

        let group = ToggleGroup::new("studio-tag-candidates")
            .outline()
            .flex_wrap()
            .w_full()
            .gap_1p5()
            .children(options.iter().enumerate().map(|(index, tag)| {
                let display = mod_studio::tag_label(app_id, tag, zh);
                let tip = if display != *tag {
                    format!("{display} ({tag})")
                } else {
                    tag.clone()
                };
                Toggle::new(format!("studio-tag-{index}"))
                    .label(display)
                    .tooltip(tip)
                    .max_w(relative(1.))
                    .checked(selected.iter().any(|value| value.eq_ignore_ascii_case(tag)))
            }))
            .on_click(cx.listener(move |this, states: &Vec<bool>, window, cx| {
                for (index, checked) in states.iter().enumerate() {
                    let Some(tag) = options.get(index) else {
                        continue;
                    };
                    let current = split_tags(this.studio_ui.tags_input.read(cx).value().as_ref());
                    let already = current.iter().any(|value| value.eq_ignore_ascii_case(tag));
                    if *checked != already {
                        this.toggle_studio_tag(tag, window, cx);
                    }
                }
            }));

        let custom_row = studio_row()
            .child(
                div().min_w_0().flex_1().child(
                    Input::new(&self.studio_ui.custom_tag_input)
                        .aria_label(pick(lang, "添加自定义标签", "Add custom tag"))
                        .w_full()
                        .h(px(studio_control_height())),
                ),
            )
            .child(
                crate::ui::shared::kit_button("studio-add-custom-tag", crate::ui::shared::ButtonKind::Secondary)
                    .tab_stop(true)
                    .label(pick(lang, "添加标签", "Add tag"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.add_custom_studio_tag(window, cx);
                    })),
            );

        GroupBox::new()
            .outline()
            .title(pick(lang, "发布标签", "Workshop Tags"))
            .footer(pick(
                lang,
                "界面显示中文，保存与发布时自动写入 Steam 英文原值。",
                "Localized in UI; saved and published as Steam canonical values.",
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(selected_section)
                    .child(Separator::horizontal())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(px(typography.helper()))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(pick(lang, "候选标签", "Suggested tags")),
                            )
                            .child(group),
                    )
                    .child(
                        studio_field(
                            pick(
                                lang,
                                "添加自定义标签（支持输入中文或英文，回车添加）",
                                "Custom tag (Enter to add)",
                            ),
                            cx,
                        )
                        .child(custom_row),
                    ),
            )
    }

    fn studio_media_editor(&self, draft: &ModDraft, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let typography = theme::typography();
        let attachments = self
            .studio_ui
            .studio_attachments
            .clone()
            .unwrap_or_else(|| draft.attachments.clone());
        let media = mod_studio::describe_media_paths(&attachments);
        let preview_count = media
            .iter()
            .filter(|item| item.is_preview && item.problem.is_none())
            .count();

        let grid = if media.is_empty() {
            Empty::new()
                .header(
                    EmptyHeader::new().description(EmptyDescription::new().child(pick(
                        lang,
                        "尚未添加媒体文件。",
                        "No media files yet.",
                    ))),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(media.iter().enumerate().map(|(index, item)| {
                    let bad = item.problem.is_some();
                    let path = attachments.get(index).cloned();
                    let meta = if item.is_preview {
                        format!("{} KB", item.bytes / 1024)
                    } else {
                        format!("{} · {} KB", pick(lang, "附件", "File"), item.bytes / 1024)
                    };
                    div()
                        .id(("studio-media-item", index))
                        .w(px(152.0))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2()
                        .rounded_md()
                        .bg(cx.theme().background)
                        .border_1()
                        .border_color(if bad {
                            cx.theme().danger
                        } else {
                            cx.theme().border
                        })
                        .child(studio_thumbnail(
                            if item.is_preview { path } else { None },
                            134.0,
                            80.0,
                            true,
                            "\u{e8a5}",
                            false,
                        ))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(typography.helper()))
                                .text_color(if bad {
                                    cx.theme().danger
                                } else {
                                    cx.theme().foreground
                                })
                                .child(item.file_name.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_1()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(typography.helper()))
                                        .text_color(if bad {
                                            cx.theme().danger
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .child(item.problem.clone().unwrap_or(meta)),
                                )
                                .child(
                                    crate::ui::shared::kit_button(format!("studio-media-remove-{index}"), crate::ui::shared::ButtonKind::Ghost)
                                        .xsmall()
                                        .tab_stop(true)
                                        .icon(Icon::new(IconName::Close))
                                        .accessibility_label(pick(lang, "移除", "Remove"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.remove_studio_media(index, cx)
                                        })),
                                ),
                        )
                }))
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                studio_row()
                    .items_center()
                    .child(
                        crate::ui::shared::kit_button("studio-media-pick", crate::ui::shared::ButtonKind::Secondary)
                            .tab_stop(true)
                            .label(pick(lang, "添加媒体文件", "Add media files"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pick_studio_media(window, cx)
                            })),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(typography.helper()))
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{} {}/8",
                                pick(
                                    lang,
                                    "PNG/JPG/GIF 会作为附加预览（每张小于 1 MB）；当前有效预览：",
                                    "PNG/JPG/GIF become extra previews (under 1 MB each); valid:",
                                ),
                                preview_count.min(8)
                            )),
                    ),
            )
            .child(grid)
    }
}

fn studio_thumbnail(
    path: Option<PathBuf>,
    width: f32,
    height: f32,
    cover: bool,
    fallback_glyph: &'static str,
    large: bool,
) -> AnyElement {
    let placeholder = move || {
        let typography = theme::typography();
        let label = Label::new(fallback_glyph)
            .font_family("Segoe MDL2 Assets")
            .text_color(gpui::rgb(theme::MUTED()));
        let label = if large {
            label.text_size(px(typography.title_size()))
        } else {
            label.text_size(px(typography.section_size()))
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(label)
            .into_any_element()
    };
    let inner = match path.filter(|path| path.is_file()) {
        Some(path) => {
            let image = img(path).size_full();
            let image = if cover {
                image.object_fit(ObjectFit::Cover)
            } else {
                image.object_fit(ObjectFit::Contain)
            };
            image.with_fallback(placeholder).into_any_element()
        }
        None => placeholder(),
    };
    div()
        .w(px(width))
        .h(px(height))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .bg(gpui::rgb(theme::SURFACE_HI()))
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .overflow_hidden()
        .child(inner)
        .into_any_element()
}
