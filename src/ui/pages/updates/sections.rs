//! Release, installation and result sections.

use super::prelude::*;
use super::state::*;
use super::widgets::*;
use super::status::{format_install_result, install_result_title};

pub(super) fn release_group(lang: Lang, channel: &UpdateChannel) -> Div {
    let version = channel
        .available_version
        .clone()
        .unwrap_or_else(|| channel.current_version.clone());
    let notes = if channel.notes.trim().is_empty() {
        pick(lang, "此版本没有提供发布说明。", "No release notes were provided.").to_string()
    } else {
        channel.notes.clone()
    };
    let mut lines = div().flex().flex_col().gap_2().py_3();
    for (index, line) in notes.lines().enumerate() {
        if !line.trim().is_empty() {
            lines = lines.child(
                styled_text(
                    line.to_string(),
                    TextKind::Small,
                    theme::TEXT(),
                    false,
                )
                .id(ElementId::Name(format!("updates-release-line-{index}").into())),
            );
        }
    }
    group(format!(
        "{} · v{version}",
        pick(lang, "更新日志", "Release notes")
    ))
    .child(lines)
}

pub(super) fn installation_group(
    app: &AppView,
    lang: Lang,
    installation: Option<&Installation>,
    loaded: bool,
) -> Div {
    let mode = match installation.map(|installation| installation.mode) {
        Some(InstallMode::Portable) => pick(lang, "便携运行", "Portable"),
        Some(InstallMode::PerUser) => pick(lang, "当前用户安装", "Per-user install"),
        Some(InstallMode::PerMachine) => pick(lang, "所有用户安装", "All-users install"),
        None if !loaded => pick(lang, "正在检测…", "Detecting…"),
        None => pick(lang, "无法确定", "Unknown"),
    };
    let machine_note = installation
        .filter(|installation| installation.mode == InstallMode::PerMachine)
        .map(|_| {
            pick(
                lang,
                "自动更新不会提权。请手动运行安装包并选择当前用户安装；如需全局安装，由安装器明确请求管理员权限。",
                "Automatic updates never elevate. Run the setup manually for a current-user install; an all-users install only elevates when explicitly chosen.",
            )
        });
    let mut section = group(pick(lang, "安装", "Installation"))
        .child(plain_row(
            pick(lang, "当前版本", "Current version"),
            format!("v{} · Windows x64", app.update_channel.current_version),
        ))
        .child(plain_row(pick(lang, "安装模式", "Install mode"), mode));
    if let Some(note) = machine_note {
        section = section.child(
            div()
                .w_full()
                .py_2()
                .child(
                    styled_text(note, TextKind::Small, theme::MUTED(), false)
                        .id("updates-installation-machine-note"),
                ),
        );
    }
    section
}

#[track_caller]
pub(super) fn plain_row(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Div {
    let label = label.into();
    let value = value.into();
    let label_id = ElementId::Name(format!("updates-plain-label-{label}").into());
    let value_id = ElementId::Name(format!("updates-plain-value-{label}").into());
    div()
        .flex()
        .w_full()
        .flex_wrap()
        .items_start()
        .gap_5()
        .min_h(px(ROW_HEIGHT))
        .py_2()
        .child(
            div()
                .min_w_0()
                .w(px(LABEL_WIDTH))
                .flex_shrink_0()
                .child(styled_text(label, TextKind::Body, theme::TEXT(), false).id(label_id)),
        )
        .child(
            div()
                .min_w(px(CONTROL_MIN_WIDTH))
                .flex_1()
                .flex()
                .items_center()
                .justify_end()
                .child(styled_text(value, TextKind::Small, theme::MUTED(), false).id(value_id)),
        )
}

pub(super) fn page_button<F>(
    id: &'static str,
    label: &'static str,
    kind: ButtonKind,
    on_click: F,
) -> Button
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    kit_button(id, kind)
        .accessibility_id(format!("updates.{id}"))
        .label(label)
        .on_click(on_click)
}

pub(super) fn disabled_page_button(
    id: &'static str,
    label: &'static str,
    kind: ButtonKind,
) -> Button {
    kit_button(id, kind)
        .accessibility_id(format!("updates.{id}"))
        .label(label)
        .disabled(true)
}

pub(super) fn install_result_alert(
    app: &AppView,
    ok: bool,
    detail: String,
    cx: &mut Context<AppView>,
) -> Alert {
    let lang = app.lang;
    let title = install_result_title(ok, &detail, lang);
    let detail = format_install_result(&detail, lang);
    let rolled_back = detail.contains("executable rollback succeeded");
    let message = if detail.is_empty() {
        pick(
            lang,
            "安装程序未返回更多信息。",
            "The installer did not return more information.",
        )
        .to_string()
    } else {
        detail
    };
    let alert = if ok {
        Alert::success("updates-last-installed", message)
    } else if rolled_back {
        Alert::warning("updates-last-rolled-back", message)
    } else {
        Alert::error("updates-last-failed", message)
    };
    alert
        .title(title)
        .w_full()
        .on_close(cx.listener(|_this, _, _, cx| {
            cx.global_mut::<UpdatesPage>().last_result = None;
            cx.notify();
        }))
}
