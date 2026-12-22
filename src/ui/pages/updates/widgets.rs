//! Shared update settings row widgets.

use super::prelude::*;
use super::state::*;
use super::lifecycle::*;
use super::download::*;
use super::sections::*;

#[track_caller]
pub(super) fn group(label: impl Into<SharedString>) -> Div {
    let label = label.into();
    let title_id = ElementId::Name(format!("updates-group-{label}").into());
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .min_h(px(group_title_height()))
        .justify_end()
        .pb_2()
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(styled_text(label, TextKind::H3, theme::TEXT(), true).id(title_id))
}

/// Height of a group heading, matching the other settings pages.
pub(super) fn group_title_height() -> f32 {
    match theme::typography().density {
        theme::Density::Compact => 44.0,
        _ => 60.0,
    }
}

#[track_caller]
pub(super) fn row(label: impl Into<SharedString>, description: Option<String>, value: AnyElement) -> Div {
    let label = label.into();
    let title_id = ElementId::Name(format!("updates-row-title-{label}").into());
    let desc_id = ElementId::Name(format!("updates-row-desc-{label}").into());
    let height = if description.is_some() {
        ROW_HEIGHT_WITH_DETAIL
    } else {
        ROW_HEIGHT
    };
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_start()
        .gap_5()
        .min_h(px(height))
        .py_2()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .min_w_0()
                .w(px(LABEL_WIDTH))
                .flex_shrink_0()
                .child(styled_text(label, TextKind::Body, theme::TEXT(), false).id(title_id))
                .when(description.is_some(), |column| {
                    column.child(
                        styled_text(
                            description.clone().unwrap_or_default(),
                            TextKind::Small,
                            theme::MUTED(),
                            false,
                        )
                        .id(desc_id),
                    )
                }),
        )
        .child(
            div()
                .min_w(px(CONTROL_MIN_WIDTH))
                .flex_1()
                .flex()
                .items_center()
                .justify_end()
                .child(value),
        )
}

pub(super) fn primary_action(
    lang: Lang,
    phase: Phase,
    checking: bool,
    has_package: bool,
    can_download: bool,
    cancelling: bool,
    retrying: bool,
    retry_check: bool,
    reduced_motion: bool,
    cx: &mut Context<AppView>,
) -> AnyElement {
    if checking {
        let label = pick(lang, "正在检查…", "Checking…");
        return div()
            .id("updates-checking")
            .flex()
            .items_center()
            .gap_2()
            .accessibility_id("updates.checking")
            .aria_label(label)
            .when(!reduced_motion, |row| row.child(Spinner::new()))
            .child(
                styled_text(label, TextKind::Small, theme::MUTED(), false)
                    .id("updates-checking-label"),
            )
            .into_any_element();
    }
    if matches!(phase, Phase::Downloading | Phase::Verifying) {
        if cancelling {
            return disabled_page_button(
                "updates-cancelling",
                pick(lang, "正在取消…", "Cancelling…"),
                ButtonKind::Secondary,
            )
            .into_any_element();
        }
        return page_button(
            "updates-cancel",
            pick(lang, "取消下载", "Cancel download"),
            ButtonKind::Secondary,
            cx.listener(|this, _, _, cx| cancel_download(this, cx)),
        )
        .into_any_element();
    }
    if matches!(phase, Phase::Installing) {
        return disabled_page_button(
            "updates-installing",
            pick(lang, "正在安装…", "Installing…"),
            ButtonKind::Primary,
        )
        .into_any_element();
    }
    if has_package {
        return page_button(
            "updates-install",
            if retrying {
                pick(lang, "重试安装", "Retry install")
            } else {
                pick(lang, "安装并重启", "Install and restart")
            },
            ButtonKind::Primary,
            cx.listener(|this, _, window, cx| confirm_install(this, window, cx)),
        )
        .into_any_element();
    }
    if can_download {
        return page_button(
            "updates-download",
            if retrying {
                pick(lang, "重试下载", "Retry download")
            } else {
                pick(lang, "下载更新", "Download update")
            },
            ButtonKind::Primary,
            cx.listener(|this, _, _, cx| begin_download(this, cx)),
        )
        .into_any_element();
    }
    page_button(
        "updates-check",
        if retry_check {
            pick(lang, "重试检查", "Retry check")
        } else {
            pick(lang, "检查更新", "Check for updates")
        },
        ButtonKind::Primary,
        cx.listener(|this, _, _, cx| check(this, cx)),
    )
    .into_any_element()
}
