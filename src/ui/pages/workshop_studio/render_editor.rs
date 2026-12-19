use std::path::PathBuf;
use gpui_kit::component::{ActiveTheme as _, Selectable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use crate::contracts::*;
use crate::mod_studio;
use crate::ui::motion::{self, MotionResolution, MotionSlot};
use gpui_kit::base::StyledExt as _;
use crate::ui::shell::AppView;
use super::super::*;
use super::actions_edit::{normalize_visibility_choice, visibility_label};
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
                                    .label(pick(lang, "本地绑定", "Bind locally"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.bind_studio_workshop(window, cx)
                                    })),
                            ),
                    ),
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
                            .h(px(studio_control_height()))
                            .tab_stop(true)
                            .label(pick(lang, "上传到 Steam", "Upload to Steam"))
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
