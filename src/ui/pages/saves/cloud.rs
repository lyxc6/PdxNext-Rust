//! Steam Cloud status strip for the Saves page.
//!
//! Displays Steam's account-scoped client cache metadata and explicitly
//! separates it from a confirmed cloud synchronization. Rendering and state
//! labels live here so the page stays focused on local save operations.

use gpui_kit::base::Disableable as _;
use gpui_kit::component::alert::Alert;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::saves::{SteamCloudState, SteamCloudStatus, SteamSyncOutcome};
use crate::steam::cloud::LiveCloudSnapshot;
use crate::ui::shared::{pick, ButtonKind, Lang};

use super::util::{compact_time, format_save_size};

pub(super) fn cloud_status_alert(
    status: Option<&SteamCloudStatus>,
    loading: bool,
    live_checking: bool,
    live: Option<&LiveCloudSnapshot>,
    live_error: Option<&str>,
    lang: Lang,
    cx: &mut Context<crate::ui::shell::AppView>,
) -> Option<AnyElement> {
    let status = status?;
    let (title, body, id) = match status.state {
        SteamCloudState::Unsupported => (
            pick(lang, "Steam Cloud：不支持", "Steam Cloud: unsupported"),
            pick(
                lang,
                "此游戏没有已知的 Steam AppID，无法核对云存档状态。",
                "This game has no known Steam AppID, so its cloud save status cannot be checked.",
            )
            .to_string(),
            "saves-steam-cloud-unsupported",
        ),
        SteamCloudState::Unknown => (
            pick(
                lang,
                "Steam Cloud：本机缓存状态未知",
                "Steam Cloud: local cache status unknown",
            ),
            match lang {
                Lang::Zh => "当前游戏没有可读取的 Steam 客户端云缓存。".to_string(),
                Lang::En => "No Steam Cloud cache could be read for the current game.".to_string(),
            },
            "saves-steam-cloud-unknown",
        ),
        SteamCloudState::Cached => {
            let account = pick(lang, "当前 Steam 账号", "active Steam account");
            let app = status
                .app_id
                .map(|id| format!("AppID {id}"))
                .unwrap_or_else(|| "AppID —".to_string());
            let files = match lang {
                Lang::Zh => format!("{} 个缓存条目", status.file_count),
                Lang::En => format!("{} cached item(s)", status.file_count),
            };
            let size = format_save_size(status.total_cache_bytes);
            let remote_format = crate::saves::formatted_remote_time(status.latest_remote_unix_secs);
            let remote = compact_time(&remote_format);
            let timestamp = if remote == "—" {
                pick(lang, "时间未知", "time unknown").to_string()
            } else {
                match lang {
                    Lang::Zh => format!("最近远端记录 {remote}"),
                    Lang::En => format!("latest remote record {remote}"),
                }
            };
            (
                pick(
                    lang,
                    "Steam Cloud：客户端缓存信息",
                    "Steam Cloud: cached client metadata",
                ),
                match lang {
                    Lang::Zh => format!(
                        "{account} · {app} · {files} · {size} · {timestamp}。这是 Steam 客户端写入的本地缓存记录，不代表已确认同步完成。"
                    ),
                    Lang::En => format!(
                        "{account} · {app} · {files} · {size} · {timestamp}. This is local cache metadata written by the Steam client, not confirmed synchronization."
                    ),
                },
                "saves-steam-cloud-cached",
            )
        }
        SteamCloudState::EmptyCache => (
            pick(
                lang,
                "Steam Cloud：没有缓存的云文件记录",
                "Steam Cloud: no cached cloud entries",
            ),
            match lang {
                Lang::Zh => "当前 Steam 账号的 AppID 缓存存在，但没有可核对的条目；这不能证明云端为空。".to_string(),
                Lang::En => "The active Steam account's cache exists for this AppID but has no entries to review. This does not prove that the cloud copy is empty.".to_string(),
            },
            "saves-steam-cloud-empty-cache",
        ),
    };

    let show_cache = live.is_none() || status.state == SteamCloudState::Cached;
    let mut container = div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .when(show_cache, |container| container.child(
                Alert::info(id, body)
                    .title(title)
                    .w_full(),
            ))
            .child(
                crate::ui::shared::kit_button(
                    "saves-steam-cloud-check",
                    ButtonKind::Secondary,
                )
                .compact()
                .tab_stop(true)
                .label(pick(
                    lang,
                    "检查 Steam Cloud 状态",
                    "Check Steam Cloud status",
                ))
                .disabled(live_checking || loading || status.state == SteamCloudState::Unsupported)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.check_steam_cloud(cx);
                })),
            )
            .when(loading || live_checking, |this| {
                this.child(
                    div().w_full().child(
                        crate::ui::shared::styled_text(
                            pick(lang, "正在重新读取 Steam 云状态…", "Refreshing Steam cloud status…"),
                            crate::ui::shared::TextKind::Tiny,
                            crate::ui::theme::MUTED(),
                            false,
                        ),
                    ),
                )
            });
    if let Some(error) = live_error {
        container = container.child(
            Alert::error("saves-steam-cloud-check-error", error.to_string())
                .title(pick(lang, "Steam Cloud 检查失败", "Steam Cloud check failed"))
                .w_full(),
        );
    } else if let Some(live) = live {
        let account_enabled = live
            .account_cloud_enabled
            .map(|enabled| pick(lang, if enabled { "账号已启用" } else { "账号未启用" }, if enabled { "account enabled" } else { "account disabled" }))
            .unwrap_or(pick(lang, "账号开关未知", "account setting unknown"));
        let app_enabled = live
            .app_cloud_enabled
            .map(|enabled| pick(lang, if enabled { "游戏已启用" } else { "游戏未启用" }, if enabled { "game enabled" } else { "game disabled" }))
            .unwrap_or(pick(lang, "游戏开关未知", "game setting unknown"));
        let latest = compact_time(&crate::saves::formatted_remote_time(live.latest_unix_secs));
        let body = match lang {
            Lang::Zh => format!(
                "{account_enabled} · {app_enabled} · Steam 当前账号/此 AppID 索引 {} 个文件 · {} · {}。这是客户端当前视图，仍不代表云传输已经完成。",
                live.file_count,
                format_save_size(live.total_bytes),
                if latest == "—" { "时间未知".to_string() } else { format!("最近文件记录 {latest}") }
            ),
            Lang::En => format!(
                "{account_enabled} · {app_enabled} · Steam indexes {} file(s) for this account/AppID · {} · {}. This is the client's current view, not proof that a cloud transfer has completed.",
                live.file_count,
                format_save_size(live.total_bytes),
                if latest == "—" { "time unknown".to_string() } else { format!("latest file record {latest}") }
            ),
        };
        container = container.child(
            Alert::info("saves-steam-cloud-live", body)
                .title(pick(
                    lang,
                    "Steam Cloud：Steam 客户端当前配置与索引",
                    "Steam Cloud: live client configuration and index",
                ))
                .w_full(),
        );
    }
    if status.state != SteamCloudState::Unsupported {
        container = container.child(sync_status(status, lang));
    }
    Some(container.into_any_element())
}

fn sync_status(status: &SteamCloudStatus, lang: Lang) -> AnyElement {
    let Some(event) = &status.sync_event else {
        let label = pick(lang, "Steam 云同步：暂无可核实的日志记录", "Steam Cloud sync: no verifiable log entry");
        return crate::ui::shared::styled_text(label, crate::ui::shared::TextKind::Tiny, crate::ui::theme::MUTED(), false).into_any_element();
    };
    let label = match event.outcome {
        SteamSyncOutcome::Completed => pick(lang, "同步完成", "Sync completed"),
        SteamSyncOutcome::NothingToDownload => pick(lang, "无需下载", "No download needed"),
        SteamSyncOutcome::Conflict => pick(lang, "发现同步冲突", "Sync conflict detected"),
        SteamSyncOutcome::Unconfirmed => pick(lang, "需要同步，结果未确认", "Sync needed, outcome unconfirmed"),
    };
    let source = pick(lang, "最近可核实的 Steam 日志", "Latest attributable Steam log entry");
    let text = format!("{source} · {label} · {}", event.time);
    if event.outcome == SteamSyncOutcome::Conflict {
        return Alert::warning("saves-steam-cloud-conflict", text).w_full().into_any_element();
    }
    crate::ui::shared::styled_text(text, crate::ui::shared::TextKind::Tiny, crate::ui::theme::MUTED(), false).into_any_element()
}

