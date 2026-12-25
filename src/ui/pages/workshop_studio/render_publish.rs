use std::path::PathBuf;
use gpui_kit::component::input::{Input, InputState, Textarea};
use gpui_kit::component::input::TextareaState;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::*;
use crate::contracts::*;
use gpui_kit::base::StyledExt as _;
use crate::ui::shell::AppView;
use super::super::*;
use super::actions_edit::visibility_label;
use super::state::studio_control_height;
use crate::ui::theme;
use crate::mod_studio::paradox_publish::{ParadoxPublishPreflight, ParadoxPublishProgress};

impl AppView {
    pub(super) fn studio_description_editor(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let typography = theme::typography();
        let description = pick(lang, "描述", "Description");
        let value = self.studio_ui.description_input.read(cx).value();
        let is_empty = value.trim().is_empty();
        let show_preview = self.studio_ui.desc_preview_open;
        let height = px(180.0);
        let header = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .text_size(px(typography.helper()))
                    .text_color(cx.theme().muted_foreground)
                    .child(description),
            )
            .child(
                kit_button("studio-desc-preview-toggle", ButtonKind::Ghost)
                    .tab_stop(true)
                    .label(if show_preview {
                        pick(lang, "隐藏预览", "Hide preview")
                    } else {
                        pick(lang, "分栏预览", "Split preview")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.studio_ui.desc_preview_open = !this.studio_ui.desc_preview_open;
                        cx.notify();
                    })),
            );
        let mut row = studio_row().items_start().child(
            div().min_w_0().flex_1().child(
                Textarea::new(&self.studio_ui.description_input)
                    .aria_label(description)
                    .w_full()
                    .h(height),
            ),
        );
        if show_preview {
            row = row.child(
                studio_field(pick(lang, "描述预览", "Description preview"), cx)
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .h(height)
                            .w_full()
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().background)
                            .overflow_y_scrollbar()
                            .px_3()
                            .py_2()
                            .text_size(px(typography.body()))
                            .text_color(if is_empty {
                                cx.theme().muted_foreground
                            } else {
                                cx.theme().foreground
                            })
                            .child(if is_empty {
                                SharedString::from(pick(lang, "尚未填写描述", "No description yet"))
                            } else {
                                value
                            }),
                    ),
            );
        }
        div().w_full().flex().flex_col().gap_1().child(header).child(row)
    }
}

pub(super) fn studio_publish_preview(preview: &PublishPreview, lang: Lang, cx: &App) -> Div {
    let typography = theme::typography();
    let (status, color) = if preview.can_publish {
        (pick(lang, "校验通过", "Valid"), cx.theme().muted_foreground)
    } else {
        (pick(lang, "存在阻塞", "Blocked"), cx.theme().danger)
    };
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .text_size(px(typography.body()))
                .child(div().font_semibold().min_w_0().child(preview.title.clone()))
                .child(div().text_color(color).child(status))
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(visibility_label(&preview.visibility, lang)),
                )
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(if lang == Lang::Zh {
                            format!(
                                "{} 个资源 · {} 个附件",
                                preview.asset_count, preview.attachment_count
                            )
                        } else {
                            format!(
                                "Assets {} · Attachments {}",
                                preview.asset_count, preview.attachment_count
                            )
                        }),
                ),
        )
        .children(preview.warnings.iter().map(|warning| {
            div()
                .text_size(px(typography.body()))
                .text_color(cx.theme().warning)
                .child(warning.clone())
        }))
        .child(
            div()
                .w_full()
                .max_h(px(200.0))
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .overflow_y_scrollbar()
                .p_2()
                .font_family(typography.mono())
                .text_size(px(typography.helper()))
                .child(preview.payload_json.clone()),
        )
}

pub(super) fn studio_paradox_preview(preview: &ParadoxPublishPreflight, lang: Lang, cx: &App) -> Div {
    let typography = theme::typography();
    let status = if preview.can_publish {
        pick(lang, "可以发布", "Ready to publish")
    } else {
        pick(lang, "需要修正", "Needs attention")
    };
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .text_size(px(typography.body()))
                .child(div().font_semibold().min_w_0().child(preview.title.clone()))
                .child(div().text_color(if preview.can_publish { cx.theme().muted_foreground } else { cx.theme().danger }).child(status))
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(match (preview.update, preview.mod_id, lang) {
                            (true, Some(id), Lang::Zh) => format!("更新 Mod #{id}"),
                            (true, Some(id), Lang::En) => format!("Update Mod #{id}"),
                            (_, _, Lang::Zh) => "首次发布".to_string(),
                            (_, _, Lang::En) => "First publish".to_string(),
                        }),
                )
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(if lang == Lang::Zh {
                            format!("{} 个资源 · {} 张截图 · {} 个依赖", preview.asset_count, preview.screenshots.len(), preview.dependencies.len())
                        } else {
                            format!("{} assets · {} screenshots · {} dependencies", preview.asset_count, preview.screenshots.len(), preview.dependencies.len())
                        }),
                ),
        )
        .children(preview.warnings.iter().map(|warning| {
            div()
                .text_size(px(typography.body()))
                .text_color(cx.theme().warning)
                .child(warning.clone())
        }))
        .child(
            div()
                .w_full()
                .max_h(px(200.0))
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .overflow_y_scrollbar()
                .p_2()
                .font_family(typography.mono())
                .text_size(px(typography.helper()))
                .child(preview.payload_json.clone()),
        )
}

pub(super) fn studio_paradox_progress(progress: &ParadoxPublishProgress, cx: &App) -> Div {
    let typography = theme::typography();
    let detail = progress
        .processed_bytes
        .zip(progress.total_bytes)
        .map(|(done, total)| format!("{} / {}", human_bytes(done), human_bytes(total)))
        .unwrap_or_else(|| format!("{}%", progress.fraction));
    div()
        .flex()
        .items_center()
        .justify_between()
        .text_size(px(typography.helper()))
        .text_color(cx.theme().muted_foreground)
        .child(detail)
        .child(format!("{}, {}%", progress.stage, progress.fraction))
}

fn human_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

pub(super) fn draft_picture_path(draft: &ModDraft) -> Option<PathBuf> {
    let picture = draft.picture.as_deref()?.trim();
    if picture.is_empty() {
        return None;
    }
    let raw = std::path::Path::new(picture);
    let candidates = if raw.is_absolute() {
        vec![raw.to_path_buf()]
    } else {
        vec![draft.path.join(raw), draft.path.join(".metadata").join(raw)]
    };
    candidates.into_iter().find(|path| path.is_file())
}

pub(super) fn studio_input_field(
    label: &'static str,
    input: &Entity<InputState>,
    width: f32,
    cx: &App,
) -> Div {
    studio_field(label, cx)
        .w(px(width))
        .max_w(relative(1.))
        .flex_grow(1.0)
        .child(
            Input::new(input)
                .aria_label(label)
                .w_full()
                .h(px(studio_control_height())),
        )
}

pub(super) fn studio_changelog_field(
    label: &'static str,
    input: &Entity<TextareaState>,
    cx: &App,
) -> Div {
    studio_field(label, cx)
        .w_full()
        .child(
            Textarea::new(input)
                .aria_label(label)
                .w_full()
                .h(px(96.0)),
        )
}

pub(super) fn studio_field(label: &'static str, cx: &App) -> Div {
    let typography = theme::typography();
    div().min_w_0().flex().flex_col().gap_1().child(
        div()
            .text_size(px(typography.helper()))
            .text_color(cx.theme().muted_foreground)
            .child(label),
    )
}

pub(super) fn studio_row() -> Div {
    div().w_full().flex().flex_wrap().items_end().gap_2()
}
