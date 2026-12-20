use std::path::PathBuf;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Selectable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use crate::contracts::*;
use crate::mod_studio;
use crate::ui::motion::{self, MotionResolution, MotionSlot};
use gpui_kit::base::StyledExt as _;
use crate::ui::shell::AppView;
use super::super::*;
use super::actions_edit::{normalize_visibility_choice, split_tags, visibility_label};
use super::render_publish::{draft_picture_path, studio_field, studio_input_field, studio_publish_preview, studio_row};
use super::state::{studio_control_height, studio_row_height};
use crate::ui::theme;
use gpui_kit::component::label::Label;
use std::ops::Range;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _, Toggle, ToggleGroup};
use gpui_kit::component::spinner::Spinner;
impl AppView {
    pub(crate) fn page_mod_studio_real(&mut self, cx: &mut Context<Self>) -> AnyElement {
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
        let border = cx.theme().border;
        if !game.capabilities.mod_studio || !mod_studio::family_for_game(&game).can_create() {
            return self.page_shell(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(empty_state(
                        "\u{e70f}",
                        pick(
                            lang,
                            "此游戏不支持本地 Mod 草稿",
                            "Local drafts are unavailable for this game",
                        ),
                        game.display_name.clone(),
                        Some(
                            Button::new("studio-open-library")
                                .primary()
                                .h(px(studio_control_height()))
                                .tab_stop(true)
                                .label(pick(lang, "打开游戏库", "Open game library"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.goto(Route::Library, window, cx);
                                }))
                                .into_any_element(),
                        ),
                    ))
                    .into_any_element(),
            );
        }
        if self.studio_ui.studio_game_id.as_deref() != Some(game.id.as_str()) {
            self.reload_studio_drafts_for(&game);
        }
        if !self.studio_ui.studio_recovery_loaded
            && !self.studio_ui.studio_recovery_busy
        {
            self.studio_ui.studio_recovery_loaded = true;
            self.refresh_studio_recovery(cx);
        }

        // The page title lives in the window bar, so the page header is the
        // single row of tools: create a draft, refresh the list.
        let create_form = studio_row()
            .pb_3()
            .border_b_1()
            .border_color(border)
            .child(studio_input_field(
                pick(lang, "文件夹名", "Folder name"),
                &self.studio_ui.new_folder_input,
                144.0,
                cx,
            ))
            .child(studio_input_field(
                pick(lang, "新 Mod 名称", "New mod name"),
                &self.studio_ui.new_name_input,
                184.0,
                cx,
            ))
            .child(
                Button::new("studio-create")
                    .secondary()
                    .h(px(studio_control_height()))
                    .tab_stop(true)
                    .label(pick(lang, "创建草稿", "Create draft"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.create_studio_draft(window, cx)),
                    ),
            )
            .child(
                Button::new("studio-refresh")
                    .ghost()
                    .h(px(studio_control_height()))
                    .tab_stop(true)
                    .label(pick(lang, "刷新", "Refresh"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(game) = this.active_game() {
                            this.reload_studio_drafts_for(&game);
                            cx.notify();
                        }
                    })),
            );

        let selected_draft = self.studio_ui.studio_selected.as_ref().and_then(|folder| {
            self.studio_ui
                .studio_drafts
                .iter()
                .find(|draft| &draft.folder_name == folder)
        });
        let editor = if let Some(draft) = selected_draft {
            self.studio_editor(draft, cx).into_any_element()
        } else {
            let prompt = if self.studio_ui.studio_drafts.is_empty() {
                pick(
                    lang,
                    "创建草稿后即可编辑。",
                    "Create a draft to start editing.",
                )
            } else {
                pick(
                    lang,
                    "选择草稿开始编辑。",
                    "Select a draft to start editing.",
                )
            };
            div()
                .py_4()
                .text_size(px(typography.body()))
                .text_color(cx.theme().muted_foreground)
                .child(prompt)
                .into_any_element()
        };

        let body = div()
            .w_full()
            .flex()
            .gap_4()
            .when(self.narrow, |body| body.flex_col())
            .child(self.studio_draft_list(cx))
            .child(div().flex_1().min_w_0().child(editor));

        let feedback_key = MotionSlot::key(
            "studio-feedback",
            (
                self.studio_ui.studio_publishing,
                self.studio_ui.studio_error.as_deref(),
            ),
        );
        let has_feedback =
            self.studio_ui.studio_publishing || self.studio_ui.studio_error.is_some();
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
            if let Some(error) = self.studio_ui.studio_error.clone() {
                panel =
                    panel.child(Alert::error("studio-error", error).banner().on_close(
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

        self.page_shell(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_3()
                .child(create_form)
                .when_some(feedback, |page, feedback| page.child(feedback))
                .child(self.studio_recovery_panel(cx))
                .child(body)
                .into_any_element(),
        )
    }

    fn studio_draft_list(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let count = self.studio_ui.studio_drafts.len();
        let typography = theme::typography();
        let meta_size = typography.helper();
        let title_size = typography.table();
        // The name and the folder each get a line, so the row is one text
        // line taller than the shared list density.
        let row_height = studio_row_height() + meta_size + 6.0;
        let thumbnail = (studio_row_height() - 8.0).clamp(20.0, 28.0);
        let rows = uniform_list(
            "studio-draft-rows",
            count,
            cx.processor(move |this: &mut Self, range: Range<usize>, _, cx| {
                range
                    .filter_map(|index| {
                        let draft = this.studio_ui.studio_drafts.get(index)?;
                        let folder = draft.folder_name.clone();
                        let selected = this.studio_ui.studio_selected.as_ref() == Some(&folder);
                        let foreground = cx.theme().foreground;
                        let muted = cx.theme().muted_foreground;
                        let label = format!("{} · {}", draft.name, folder);
                        Some(
                            Button::new(format!("studio-draft-row-{folder}"))
                                .ghost()
                                .selected(selected)
                                .accessibility_id(format!("studio.row.{folder}"))
                                .accessibility_label(label.clone())
                                .tooltip(label)
                                .w_full()
                                .h(px(row_height))
                                .overflow_hidden()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select_studio_draft_by_folder(&folder, window, cx);
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .gap_2()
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
                                                        .text_color(muted)
                                                        .child(draft.folder_name.clone()),
                                                ),
                                        ),
                                ),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.studio_ui.draft_scroll)
        .w_full()
        .h(px(count.min(if self.narrow { 3 } else { 7 }) as f32 * row_height));

        div()
            .flex()
            .flex_col()
            .gap_2()
            .when(self.narrow, |list| list.w_full().pb_3().border_b_1())
            .when(!self.narrow, |list| {
                list.w(px(208.0)).flex_shrink_0().pr_3().border_r_1()
            })
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(typography.table()))
                    .child(div().font_semibold().child(pick(lang, "草稿", "Drafts")))
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child(count.to_string()),
                    ),
            )
            .when(count > 0, |list| list.child(rows))
    }

    fn studio_editor(&self, draft: &ModDraft, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let typography = theme::typography();
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let visibility = normalize_visibility_choice(&self.studio_ui.studio_visibility);
        let bound = draft.workshop_id.as_deref().is_some_and(|id| !id.trim().is_empty());
        let update_blocked = bound
            && matches!(
                self.studio_ui.studio_ownership,
                Some(mod_studio::WorkshopOwnership::OtherAccount)
                    | Some(mod_studio::WorkshopOwnership::OtherApp)
            );
        let studio = &self.studio_ui;
        let visibility_values = ["public", "friends", "private", "unlisted"];
        let visibility_controls = ToggleGroup::new("studio-visibility")
            .single()
            .segmented()
            .children(
                visibility_values
                    .iter()
                    .enumerate()
                    .map(|(index, value)| {
                        Toggle::new(format!("studio-visibility-{index}"))
                            .label(visibility_label(value, lang))
                            .checked(visibility == *value)
                    }),
            )
            .on_click(cx.listener(move |this, states: &Vec<bool>, _, cx| {
                let Some(index) = states.iter().position(|checked| *checked) else {
                    // A single ToggleGroup can clear its selection; keep the
                    // current visibility and repaint the derived state.
                    cx.notify();
                    return;
                };
                let Some(value) = visibility_values.get(index).copied() else {
                    return;
                };
                if this.studio_ui.studio_visibility != value {
                    this.studio_ui.studio_visibility = value.to_string();
                    this.invalidate_studio_preview(cx);
                }
            }));


        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(typography.table()))
                                    .font_semibold()
                                    .text_color(muted)
                                    .child(draft.folder_name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(typography.helper()))
                                    .text_color(muted)
                                    .child(format!(
                                        "{} {}",
                                        pick(lang, "实际路径：", "Actual path:"),
                                        draft.path.display()
                                    )),
                            )
                            .when(!draft.folder_name.is_ascii(), |column| {
                                column.child(
                                    div()
                                        .text_size(px(typography.helper()))
                                        .text_color(muted)
                                        .child(pick(
                                            lang,
                                            "目录含非 ASCII 字符，保留现有路径，不会自动移动。",
                                            "The folder has non-ASCII characters. The existing path is kept and never moved automatically.",
                                        )),
                                )
                            }),
                    )
                    .child(
                        Button::new("studio-open-directory")
                            .ghost()
                            .h(px(studio_control_height()))
                            .tab_stop(true)
                            .label(pick(lang, "打开目录", "Open folder"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_studio_directory(cx)
                            })),
                    ),
            )
            .when_some(studio.studio_package_path.as_ref(), |editor, path| {
                editor.child(
                    div()
                        .min_w_0()
                        .text_size(px(typography.helper()))
                        .font_family(typography.mono())
                        .text_color(muted)
                        .child(path.display().to_string()),
                )
            })
            .child(
                studio_row()
                    .items_center()
                    .child(
                        studio_field(pick(lang, "主封面", "Main cover"), cx)
                            .flex_shrink_0()
                            .child(
                                Button::new("studio-cover-pick")
                                    .secondary()
                                    .h(px(studio_control_height()))
                                    .tab_stop(true)
                                    .label(pick(lang, "选择并替换主封面", "Choose and replace cover"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.pick_studio_cover(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(typography.helper()))
                            .text_color(muted)
                            .child(format!(
                                "{} {}",
                                pick(lang, "主封面要求：小于 1 MB 的非空图片；", "Cover: non-empty image under 1 MB;"),
                                draft.picture.as_deref().unwrap_or("")
                            )),
                    ),
            )
            .child(
                studio_row()
                    .child(studio_input_field(
                        pick(lang, "名称", "Name"),
                        &studio.name_input,
                        176.0,
                        cx,
                    ))
                    .child(studio_input_field(
                        pick(lang, "版本", "Version"),
                        &studio.version_input,
                        104.0,
                        cx,
                    ))
                    .child(studio_input_field(
                        pick(lang, "支持版本", "Supported version"),
                        &studio.supported_input,
                        140.0,
                        cx,
                    )),
            )
            .child(
                studio_row()
                    .child(studio_input_field(
                        pick(lang, "标签（逗号分隔）", "Tags (comma separated)"),
                        &studio.tags_input,
                        180.0,
                        cx,
                    ))
                    .child(studio_input_field(
                        pick(lang, "YouTube 视频", "YouTube video"),
                        &studio.youtube_input,
                        180.0,
                        cx,
                    )),
            )
            .child(self.studio_tag_candidates(cx))
            .child(self.studio_media_editor(draft, cx))
            .child(self.studio_description_editor(cx))
            .child(
                studio_row()
                    .pt_3()
                    .border_t_1()
                    .border_color(border)
                    .items_start()
                    .child(
                        studio_field(pick(lang, "可见性", "Visibility"), cx)
                            .flex_shrink_0()
                            .child(visibility_controls),
                    )
                    .child(
                        studio_row()
                            .w(px(248.0))
                            .max_w(relative(1.))
                            .flex_grow(1.0)
                            .child(studio_input_field(
                                pick(lang, "工坊 ID", "Workshop ID"),
                                &studio.workshop_id_input,
                                144.0,
                                cx,
                            ))
                            .child(
                                Button::new("studio-bind")
                                    .secondary()
                                    .h(px(studio_control_height()))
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
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .pt_3()
                    .border_t_1()
                    .border_color(border)
                    .child(
                        Button::new("studio-save")
                            .secondary()
                            .h(px(studio_control_height()))
                            .tab_stop(true)
                            .label(pick(lang, "保存草稿", "Save draft"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_studio_draft(window, cx)
                            })),
                    )
                    .child(
                        Button::new("studio-package")
                            .ghost()
                            .h(px(studio_control_height()))
                            .tab_stop(true)
                            .label(pick(lang, "打包 ZIP", "Package ZIP"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.package_studio_draft(window, cx)
                            })),
                    )
                    .child(
                        Button::new("studio-preview")
                            .ghost()
                            .h(px(studio_control_height()))
                            .tab_stop(true)
                            .label(pick(lang, "预览发布参数", "Preview publish payload"))
                            .on_click(cx.listener(|this, _, _, cx| this.preview_studio_draft(cx))),
                    )
                    .child(div().flex_1().min_w(px(8.0)))
                    .child(
                        Button::new("studio-publish")
                            .primary()
                            .disabled(update_blocked)
                            .h(px(studio_control_height()))
                            .tab_stop(true)
                            .label(if bound {
                                pick(lang, "更新到 Steam", "Update on Steam")
                            } else {
                                pick(lang, "上传到 Steam", "Upload to Steam")
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.request_studio_publish(cx))),
                    ),
            )
            .when(studio.studio_publish_pending, |editor| {
                editor.child(
                    div()
                        .id("studio-publish-pending")
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .pt_2()
                        .border_t_1()
                        .border_color(border)
                        .child(
                            div()
                                .min_w_0()
                                .text_size(px(typography.helper()))
                                .text_color(muted)
                                .child(pick(
                                    lang,
                                    "确认把这个 Mod 上传到 Steam 工坊？",
                                    "Upload this mod to the Steam Workshop?",
                                )),
                        )
                        .child(
                            Button::new("studio-publish-confirm")
                                .primary()
                                .h(px(studio_control_height()))
                                .tab_stop(true)
                                .label(pick(lang, "确认上传", "Upload now"))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.confirm_studio_publish(cx)),
                                ),
                        )
                        .child(
                            Button::new("studio-publish-cancel")
                                .ghost()
                                .h(px(studio_control_height()))
                                .tab_stop(true)
                                .label(pick(lang, "取消", "Cancel"))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.cancel_studio_publish(cx)),
                                ),
                        ),
                )
            })
            .when_some(studio.studio_published_id.as_ref(), |editor, id| {
                editor.child(
                    div()
                        .text_size(px(typography.helper()))
                        .text_color(muted)
                        .pt_2()
                        .child(format!(
                            "{} {}",
                            pick(lang, "当前工坊条目：", "Current Workshop item:"),
                            id
                        )),
                )
            })
            .when_some(studio.studio_preview.as_ref(), |editor, preview| {
                editor.child(studio_publish_preview(preview, lang, cx))
            })
    }
    fn studio_recovery_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .pt_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(typography.table()))
                            .font_semibold()
                            .child(pick(lang, "项目备份与恢复", "Project backup and recovery")),
                    )
                    .child(
                        Button::new("studio-recovery-refresh")
                            .ghost()
                            .disabled(self.studio_ui.studio_recovery_busy)
                            .h(px(studio_control_height()))
                            .tab_stop(true)
                            .label(pick(lang, "刷新恢复状态", "Refresh recovery"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_studio_recovery(cx)
                            })),
                    ),
            );
        if let Some(error) = self.studio_ui.studio_recovery_error.clone() {
            panel = panel.child(
                div()
                    .text_size(px(typography.helper()))
                    .text_color(cx.theme().danger)
                    .child(error),
            );
        }
        if self.studio_ui.studio_recoveries.is_empty() {
            panel = panel.child(
                div()
                    .text_size(px(typography.helper()))
                    .text_color(cx.theme().muted_foreground)
                    .child(pick(lang, "尚无已登记项目快照；发布前会创建快照。", "No registered project snapshot yet; publishing creates one first.")),
            );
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
            panel = panel.child(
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
                            Button::new(format!("studio-restore-{restore_id}"))
                                .secondary()
                                .h(px(studio_control_height()))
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
            panel = panel.child(
                div()
                    .text_size(px(typography.helper()))
                    .text_color(cx.theme().warning)
                    .child(format!(
                        "{} {}",
                        pick(lang, "检测到丢失或损坏的快照：", "Unusable snapshots detected:"),
                        self.studio_ui
                            .studio_missing_snapshots
                            .iter()
                            .map(|snapshot| snapshot.reason.label())
                            .collect::<Vec<_>>()
                            .join("、")
                    )),
            );
        }
        if self.studio_ui.studio_restore_pending.is_some() {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(typography.helper()))
                            .child(pick(lang, "恢复只会在目标不存在时写入，已有目录不会被覆盖。确认恢复？", "Restore never overwrites an existing target. Restore now?")),
                    )
                    .child(
                        Button::new("studio-restore-confirm")
                            .primary()
                            .h(px(studio_control_height()))
                            .tab_stop(true)
                            .label(pick(lang, "确认恢复", "Confirm restore"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.restore_studio_snapshot(window, cx);
                            })),
                    )
                    .child(
                        Button::new("studio-restore-cancel")
                            .ghost()
                            .h(px(studio_control_height()))
                            .tab_stop(true)
                            .label(pick(lang, "取消", "Cancel"))
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_studio_restore(cx))),
                    ),
            );
        }
        if self.studio_ui.studio_restore_can_retry {
            let last = self.studio_ui.studio_restore_last_project.clone();
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(typography.helper()))
                            .text_color(cx.theme().warning)
                            .child(pick(lang, "上次恢复失败（冲突或校验未通过），未改动现有目录；可重试。", "The last restore failed (conflict or verification); existing folders were not changed. Retry is available.")),
                    )
                    .when_some(last, |row, project_id| {
                        row.child(
                            Button::new("studio-restore-retry")
                                .secondary()
                                .h(px(studio_control_height()))
                                .tab_stop(true)
                                .label(pick(lang, "重试恢复", "Retry restore"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.confirm_studio_restore(project_id.clone(), cx)
                                })),
                        )
                    }),
            );
        }
        panel
            .when(!self.studio_ui.studio_own_items.is_empty(), |panel| {
                panel.child(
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
                )
            })
            .into_any_element()
    }

    fn studio_ownership_label(&self, draft: &ModDraft) -> String {
        let lang = self.lang;
        if self.studio_ui.studio_ownership_checking {
            return pick(lang, "正在核验 Steam 工坊条目归属…", "Checking Steam Workshop ownership…").to_string();
        }
        if draft.workshop_id.as_deref().is_none_or(|id| id.trim().is_empty()) {
            return pick(lang, "未绑定工坊条目：发布时将创建新条目。", "No Workshop item bound: publishing will create a new item.").to_string();
        }
        match self.studio_ui.studio_ownership {
            Some(mod_studio::WorkshopOwnership::Owned) => pick(lang, "归属已核验：当前 Steam 账号与当前游戏，可更新。", "Ownership verified for the current Steam account and game; update allowed.").to_string(),
            Some(mod_studio::WorkshopOwnership::OtherAccount) => pick(lang, "归属不符：条目属于其他 Steam 账号，不能更新。", "Ownership mismatch: the item belongs to another Steam account; update blocked.").to_string(),
            Some(mod_studio::WorkshopOwnership::OtherApp) => pick(lang, "归属不符：条目属于其他游戏，不能更新。", "Ownership mismatch: the item belongs to another game; update blocked.").to_string(),
            Some(mod_studio::WorkshopOwnership::Unverified) => pick(lang, "归属未核验：更新前需点击核验。", "Ownership unverified: verify before updating.").to_string(),
            Some(mod_studio::WorkshopOwnership::Unbound) | None => pick(lang, "已有工坊 ID 尚未核验：点击“核验并绑定”后更新。", "Existing Workshop ID not verified yet: verify before updating.").to_string(),
        }
    }

    fn studio_tag_candidates(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let typography = theme::typography();
        let game_id = self.studio_ui.studio_game_id.as_deref().unwrap_or("");
        let selected = split_tags(self.studio_ui.tags_input.read(cx).value().as_ref());
        let options = mod_studio::tag_options(game_id, &selected);
        if options.is_empty() {
            return div();
        }
        // Keep every chip in one ToggleGroup so layout, hit-testing and the
        // checked state share the same geometry; the row only wraps at the
        // available width instead of overflowing.
        let group = ToggleGroup::new("studio-tag-candidates")
            .flex_wrap()
            .w_full()
            .children(options.iter().enumerate().map(|(index, tag)| {
                Toggle::new(format!("studio-tag-{index}"))
                    .label(tag.clone())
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
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(typography.helper()))
                    .text_color(cx.theme().muted_foreground)
                    .child(pick(lang, "候选标签（点击加入或移除，自定义标签保留）", "Suggested tags (toggle; custom tags are kept)")),
            )
            .child(group)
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
        let mut list = div().flex().flex_col().gap_1();
        for (index, item) in media.iter().enumerate() {
            let bad = item.problem.is_some();
            let meta = if item.is_preview {
                format!(
                    "{} · {} KB{}",
                    pick(lang, "附加预览图片", "Additional preview image"),
                    item.bytes / 1024,
                    item.problem.as_ref().map(|problem| format!(" · {problem}")).unwrap_or_default()
                )
            } else {
                format!(
                    "{} · {} KB{}",
                    pick(lang, "附加文件", "Additional file"),
                    item.bytes / 1024,
                    item.problem.as_ref().map(|problem| format!(" · {problem}")).unwrap_or_default()
                )
            };
            let file_name = item.file_name.clone();
            list = list.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(typography.body()))
                                    .text_color(if bad { cx.theme().danger } else { cx.theme().foreground })
                                    .child(file_name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(typography.helper()))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(meta),
                            ),
                    )
                    .child(
                        Button::new(format!("studio-media-remove-{index}"))
                            .ghost()
                            .h(px(studio_control_height()))
                            .tab_stop(true)
                            .label(pick(lang, "移除", "Remove"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_studio_media(index, cx)
                            })),
                    ),
            );
        }
        let preview_count = media.iter().filter(|item| item.is_preview && item.problem.is_none()).count();
        if media.is_empty() {
            list = list.child(
                div()
                    .text_size(px(typography.helper()))
                    .text_color(cx.theme().muted_foreground)
                    .child(pick(lang, "尚未添加媒体文件。", "No media files yet.")),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                studio_row()
                    .items_center()
                    .child(
                        studio_field(pick(lang, "媒体与预览", "Media and previews"), cx)
                            .flex_shrink_0()
                            .child(
                                Button::new("studio-media-pick")
                                    .secondary()
                                    .h(px(studio_control_height()))
                                    .tab_stop(true)
                                    .label(pick(lang, "添加媒体文件", "Add media files"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.pick_studio_media(window, cx)
                                    })),
                            ),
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
                                    "PNG/JPG/GIF 会作为附加预览（每张小于 1 MB 且非空）；其他文件仅随草稿保留。当前预览：",
                                    "PNG/JPG/GIF become extra previews (each non-empty and under 1 MB); other files stay draft-only. Current previews:",
                                ),
                                preview_count.min(8)
                            )),
                    ),
            )
            .child(list)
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
