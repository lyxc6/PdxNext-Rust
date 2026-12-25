//! Update status, progress and notes.

use super::prelude::*;
use super::state::*;
use super::widgets::*;

fn rollback_status(detail: &str) -> &'static str {
    if detail.contains("full rollback failed") { "failed" }
    else if detail.contains("full rollback succeeded") { "succeeded" }
    else if detail.contains("executable rollback failed") { "failed" }
    else if detail.contains("executable rollback succeeded") { "succeeded" }
    else { "" }
}

pub fn format_install_result(detail: &str, lang: Lang) -> String {
    if rollback_status(detail) != "failed" {
        return detail.to_string();
    }
    format!(
        "{detail}\n\n{}",
        pick(
            lang,
            "自动回滚未能恢复原程序。请保留更新备份，并按提示手动恢复。",
            "Automatic rollback did not complete. Keep the update backup and follow the recovery message."
        )
    )
}

pub fn install_result_title(ok: bool, detail: &str, lang: Lang) -> &'static str {
    if ok {
        pick(lang, "上次更新已安装", "The last update was installed")
    } else if rollback_status(detail) == "succeeded" {
        pick(lang, "上次更新失败，已回滚", "The last update failed and was rolled back")
    } else if rollback_status(detail) == "failed" {
        pick(lang, "上次更新失败，回滚未完成", "The last update failed; rollback did not complete")
    } else {
        pick(lang, "上次更新未完成", "The last update did not complete")
    }
}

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
            .child(
                styled_text(detail, TextKind::Tiny, theme::MUTED(), false)
                    .id("updates-progress-detail"),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = "ok\ninstalled 1.2.3\nfinished: 2026-12-20T00:00:00Z";
    const ROLLED_BACK: &str = "failed\nrun setup: Installer exit code 5\nexecutable rollback succeeded; original executable restored and verified.\nfinished: 2026-12-20T00:00:01Z";
    const ROLLBACK_FAILED: &str = "failed\nrun setup: Installer exit code 5\nexecutable rollback failed; backup retained at C:\\data\\package-1\\previous.exe\nbackup mismatch";
    const PLAIN_FAILED: &str = "failed\ninstaller exit code 5";

    #[::core::prelude::v1::test]
    fn install_result_titles_keep_success_rollback_and_plain_failure_distinct() {
        assert_eq!(install_result_title(true, OK, Lang::Zh), "上次更新已安装");
        assert_eq!(install_result_title(false, ROLLED_BACK, Lang::Zh), "上次更新失败，已回滚");
        assert_eq!(install_result_title(false, ROLLBACK_FAILED, Lang::Zh), "上次更新失败，回滚未完成");
        assert_eq!(install_result_title(false, PLAIN_FAILED, Lang::Zh), "上次更新未完成");
        assert_eq!(install_result_title(false, ROLLED_BACK, Lang::En), "The last update failed and was rolled back");
    }

    #[::core::prelude::v1::test]
    fn install_result_detail_explains_unrecovered_rollback_without_dropping_cause() {
        for lang in [Lang::Zh, Lang::En] {
            assert_eq!(format_install_result(OK, lang), OK);
            assert_eq!(format_install_result(ROLLED_BACK, lang), ROLLED_BACK);
            assert_eq!(format_install_result(PLAIN_FAILED, lang), PLAIN_FAILED);
        }
        let zh = format_install_result(ROLLBACK_FAILED, Lang::Zh);
        assert!(zh.contains("backup retained at C:\\data\\package-1\\previous.exe"));
        assert!(zh.contains("自动回滚未能恢复原程序"));
        let en = format_install_result(ROLLBACK_FAILED, Lang::En);
        assert!(en.contains("backup mismatch"));
        assert!(en.contains("Automatic rollback did not complete"));
    }
}
