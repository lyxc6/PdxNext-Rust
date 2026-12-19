//! Update status, progress and notes.

use super::prelude::*;
use super::state::*;
use super::widgets::*;

pub(super) fn status_text(
    lang: Lang,
    channel: &UpdateChannel,
    phase: Phase,
    checking: bool,
    has_package: bool,
) -> String {
    if checking {
        return pick(lang, "正在检查更新", "Checking for updates").to_string();
    }
    match phase {
        Phase::Downloading => pick(lang, "正在下载安装包", "Downloading the installer").to_string(),
        Phase::Verifying => pick(lang, "正在校验安装包", "Verifying the installer").to_string(),
        Phase::Ready if has_package => pick(lang, "更新已就绪", "Update ready").to_string(),
        Phase::Installing => pick(lang, "正在安装更新", "Installing the update").to_string(),
        _ => match channel.available_version.as_ref() {
            Some(version) => format!("{} · v{version}", pick(lang, "有新版本可用", "Update available")),
            None if channel.checked_at.is_some() => {
                pick(lang, "当前已是最新版本", "PdxNext is up to date").to_string()
            }
            None => pick(lang, "尚未检查更新", "Not checked yet").to_string(),
        },
    }
}

pub(super) fn status_note(
    lang: Lang,
    channel: &UpdateChannel,
    phase: Phase,
    received: u64,
    total: Option<u64>,
) -> String {
    match phase {
        Phase::Downloading => match total {
            Some(total) => format!("{} / {}", format_size(received), format_size(total)),
            None => format_size(received),
        },
        Phase::Verifying => pick(
            lang,
            "SHA-256 校验通过后才会允许安装。",
            "Installation is enabled only after SHA-256 verification.",
        )
        .to_string(),
        Phase::Ready => pick(
            lang,
            "SHA-256 校验通过，安装包已就绪。",
            "SHA-256 verification passed and the package is ready.",
        )
        .to_string(),
        Phase::Installing => pick(
            lang,
            "请稍候，不要手动关闭安装进程。",
            "Please wait and leave the installer running.",
        )
        .to_string(),
        _ if channel.checked_at.is_some() => format!(
            "{} · {} {}",
            channel.channel,
            pick(lang, "上次检查", "Last checked"),
            pick(lang, "刚刚", "just now")
        ),
        _ => "Windows x64".to_string(),
    }
}

pub(super) fn progress_row(lang: Lang, phase: Phase, received: u64, total: Option<u64>) -> Div {
    let fraction = total
        .filter(|total| *total > 0)
        .map(|total| received as f32 / total as f32)
        .unwrap_or(0.0);
    let percent = (fraction * 100.0).round() as u32;
    let detail = if total.is_some() {
        format!("{} · {percent}%", format_size(received))
    } else {
        format_size(received)
    };
    row(
        match phase {
            Phase::Verifying => pick(lang, "校验安装包", "Verifying package"),
            _ => pick(lang, "下载进度", "Download progress"),
        },
        None,
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_end()
            .gap_1()
            .child(
                Progress::new("updates-progress")
                    .value(fraction * 100.0)
                    .loading(matches!(phase, Phase::Verifying))
                    .accessibility_label(match phase {
                        Phase::Verifying => {
                            pick(lang, "正在校验安装包", "Verifying the installer")
                        }
                        _ => pick(lang, "安装包下载进度", "Installer download progress"),
                    })
                    .w_full(),
            )
            .child(styled_text(detail, TextKind::Tiny, theme::MUTED(), false))
            .into_any_element(),
    )
}
