//! The account page: the Steam sign-in state and the session marker PdxNext
//! keeps for itself.
//!
//! docs/design/UI-SPEC.md §4 (Linear, grouped form + session state) and §5
//! (settings form): one centred column of 760 DIP shared with the other
//! settings categories, the shared tab bar and the groups on the same axis,
//! hairlines only under the group titles, rows of 44 or 60 DIP, a 200 DIP
//! label column and a control column that is right aligned and moves under the
//! label below 520 DIP. The single page title lives in the shell's window bar.
//!
//! Every interactive element comes from GPUI Kit / gpui-component: the shared
//! category navigation uses `tab_bar` / `TabSwap`, and both actions are the
//! component `Button`. Only the flat group/row layout is local, which UI-SPEC
//! allows for layout containers.

use std::time::{Duration, Instant};

use gpui_kit::base::Disableable as _;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::accounts::{AccountStatus, LocalSession, SteamStatus};
use crate::store::Store;
use crate::ui::motion::{self, MotionSlot};
use crate::ui::shared::{dot, muted, pick, styled_text, Lang, TextKind, Tone};
use crate::ui::shell::AppView;
use crate::ui::theme;

use super::settings::SettingsSection;

mod paradox;
mod legal;

/// Width of the label column of a form row.
const LABEL_COLUMN: f32 = 200.0;
/// Distance between the label column and the control column.
const COLUMN_GAP: f32 = 12.0;
/// Form width below which the control moves under the label.
const STACK_WIDTH: f32 = 520.0;
/// Minimum width of the control column, derived from the stacking width.
const CONTROL_MIN: f32 = STACK_WIDTH - LABEL_COLUMN - COLUMN_GAP;
/// Height of a row without and with a description.
const ROW_HEIGHT: f32 = 44.0;
const ROW_HEIGHT_WITH_DETAIL: f32 = 60.0;
/// Vertical displacement of a content reveal, in DIP.
const REVEAL_OFFSET: f32 = 4.0;
/// How long a read stays fresh. The next render after this revalidates once,
/// at most once per interval, with no timer.
const STALE_AFTER: Duration = Duration::from_secs(30);

/// The one operation the page may be running.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Busy {
    #[default]
    Idle,
    Refreshing,
    Clearing,
}

/// A real read or clear failure, kept language-neutral until rendering.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum Failure {
    SteamUnavailable,
    ConnectionUnavailable,
    SessionUnreadable,
    ClearFailed,
}

impl Failure {
    /// The inline message and tone for the current language.
    fn feedback(self, lang: Lang) -> (SharedString, Tone) {
        match self {
            Self::SteamUnavailable => (
                pick(
                    lang,
                    "无法读取 Steam 客户端状态，请确认 Steam 已安装并可访问后重试。",
                    "Could not read the Steam client state. Make sure Steam is installed and accessible, then retry.",
                )
                .into(),
                Tone::Neutral,
            ),
            Self::ConnectionUnavailable => (
                pick(
                    lang,
                    "已找到 Steam 账号，但无法读取连接状态。",
                    "Found the Steam account but could not read its connection state.",
                )
                .into(),
                Tone::Neutral,
            ),
            Self::SessionUnreadable => (
                pick(
                    lang,
                    "无法读取本地会话记录，请检查保存位置是否可访问。",
                    "Could not read the local session record. Check that its location is accessible.",
                )
                .into(),
                Tone::Neutral,
            ),
            Self::ClearFailed => (
                pick(
                    lang,
                    "无法清除会话记录，请稍后重试。",
                    "Could not clear the session record. Try again.",
                )
                .into(),
                Tone::Red,
            ),
        }
    }
}

/// Page state. It lives in a GPUI global so the snapshot survives navigation
/// and a refresh does not rebuild the shell.
struct AccountsPage {
    snapshot: Option<AccountStatus>,
    busy: Busy,
    /// Id of the newest operation. A completion carrying an older id is
    /// dropped, so a slow read can never overwrite a newer one.
    generation: u64,
    last_refresh: Option<Instant>,
    /// One inline message for the last read or clear failure.
    failure: Option<Failure>,
    /// Shared motion slot of the connection value.
    connection_motion: MotionSlot,
    /// Shared motion slot of the inline failure banner.
    feedback_motion: MotionSlot,
    /// Unified storage handle, opened off the UI thread and reused after.
    store: Option<Store>,
}

impl Default for AccountsPage {
    fn default() -> Self {
        Self {
            snapshot: None,
            busy: Busy::Idle,
            generation: 0,
            last_refresh: None,
            failure: None,
            connection_motion: MotionSlot::new("accounts-connection"),
            feedback_motion: MotionSlot::new("accounts-feedback"),
            store: None,
        }
    }
}

impl Global for AccountsPage {}

impl AppView {
    pub(super) fn render_accounts(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        revalidate(self, cx);
        let lang = self.lang;
        let group_height = group_title_height();
        let (snapshot, busy, failure) = {
            let state = cx.global::<AccountsPage>();
            (state.snapshot.clone(), state.busy, state.failure)
        };
        let pending = busy != Busy::Idle;
        let status = snapshot
            .as_ref()
            .map(|snapshot| snapshot.steam)
            .unwrap_or(SteamStatus::Unknown);
        // A background revalidation keeps the last known state visible; only
        // the first read has nothing to show yet.
        let checking = pending && snapshot.is_none();
        let motion_resolution = motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        );
        let connection_key = MotionSlot::key(
            "accounts-connection",
            (
                status,
                snapshot.as_ref().and_then(|snapshot| snapshot.persona.as_deref()),
                checking,
            ),
        );

        let connection_run = cx
            .global_mut::<AccountsPage>()
            .connection_motion
            .advance(connection_key, 1.0);
        let connection = connection_run.animate(
            motion::MotionSpec::fade_slide(REVEAL_OFFSET),
            motion_resolution,
            connection_state(lang, snapshot.as_ref(), checking),
            move |this, value| reveal_style(this, value, motion_resolution, REVEAL_OFFSET),
        );

        let steam_group = group(
            pick(lang, "Steam 账号", "Steam account"),
            group_height,
            Some(refresh_button(lang, busy, cx).into_any_element()),
        )
        .child(row(
            pick(lang, "登录账号", "Signed in account"),
            None,
            identity(lang, snapshot.as_ref(), status, checking),
        ))
        .child(row(
            pick(lang, "连接状态", "Connection"),
            None,
            connection,
        ));

        let session_group = group(pick(lang, "本应用", "This app"), group_height, None).child(
            row(
                pick(lang, "本地会话", "Local session"),
                Some(session_detail(lang, snapshot.as_ref())),
                session_action(lang, snapshot.as_ref(), busy, cx),
            ),
        );

        let mut body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_6()
            .child(steam_group)
            .child(self.render_paradox_account(window, cx))
            .child(session_group);
        if let Some(failure) = failure {
            let (message, tone) = failure.feedback(lang);
            let feedback_run = cx
                .global_mut::<AccountsPage>()
                .feedback_motion
                .advance(MotionSlot::key("accounts-feedback", failure), 1.0);
            let alert = match tone {
                Tone::Red => Alert::error("accounts-feedback", message),
                Tone::Gold => Alert::warning("accounts-feedback", message),
                Tone::Green => Alert::success("accounts-feedback", message),
                Tone::Blue | Tone::Neutral | Tone::Accent => Alert::info("accounts-feedback", message),
            }
            .w_full();
            body = body.child(feedback_run.animate(
                motion::MotionSpec::fade_slide(REVEAL_OFFSET),
                motion_resolution,
                div().w_full().child(alert),
                move |this, value| reveal_style(this, value, motion_resolution, REVEAL_OFFSET),
            ));
        }
        self.settings_section(SettingsSection::Accounts, body.into_any_element(), window, cx)
    }
}

/// Creates the page state and revalidates a snapshot that is older than
/// [`STALE_AFTER`]. The window is event driven, so this runs on the next render
/// after the page is shown or touched, at most once per interval, and never
/// from a timer.
fn revalidate(view: &mut AppView, cx: &mut Context<AppView>) {
    if cx.try_global::<AccountsPage>().is_none() {
        cx.set_global(AccountsPage::default());
    }
    let stale = {
        let state = cx.global::<AccountsPage>();
        state.busy == Busy::Idle
            && match state.last_refresh {
                Some(last) => last.elapsed() >= STALE_AFTER,
                None => true,
            }
    };
    if stale {
        refresh_accounts(view, cx);
    }
}

/// Reads the account state off the UI thread and publishes the snapshot.
fn refresh_accounts(view: &mut AppView, cx: &mut Context<AppView>) {
    let generation = {
        let state = cx.global_mut::<AccountsPage>();
        if state.busy != Busy::Idle {
            return;
        }
        state.busy = Busy::Refreshing;
        state.failure = None;
        state.generation = state.generation.wrapping_add(1);
        state.generation
    };
    let data_root = view.data_root.clone();
    let cached = cx.global::<AccountsPage>().store.clone();
    cx.spawn(async move |this, cx| {
        let (snapshot, store) = cx
            .background_executor()
            .spawn(async move {
                let store = match cached {
                    Some(store) => Some(store),
                    None => Store::open(&data_root).ok(),
                };
                let snapshot = match &store {
                    Some(store) => crate::accounts::status_with_store(store, &data_root),
                    // The database cannot be opened: recover by reading the
                    // legacy marker until it is available again.
                    None => crate::accounts::status(&data_root),
                };
                (snapshot, store)
            })
            .await;
        let updated = this.update(cx, |_, cx| {
            let state = cx.global_mut::<AccountsPage>();
            if state.generation != generation {
                return;
            }
            if store.is_some() {
                state.store = store;
            }
            state.failure = probe_failure(snapshot.steam, snapshot.local_session);
            state.snapshot = Some(snapshot);
            state.busy = Busy::Idle;
            state.last_refresh = Some(Instant::now());
            cx.notify();
        });
        if updated.is_err() {
            // The page was dropped while the read ran. Leave the shared state
            // idle so the next view is not blocked forever.
            cx.update_global::<AccountsPage, _>(|state, _| {
                if state.generation == generation {
                    state.busy = Busy::Idle;
                    state.last_refresh = Some(Instant::now());
                }
            });
        }
    })
    .detach();
}

/// Removes the session marker of this app and refreshes the snapshot.
fn clear_local_session(view: &mut AppView, cx: &mut Context<AppView>) {
    let generation = {
        let state = cx.global_mut::<AccountsPage>();
        if state.busy != Busy::Idle {
            return;
        }
        state.busy = Busy::Clearing;
        state.failure = None;
        state.generation = state.generation.wrapping_add(1);
        state.generation
    };
    let data_root = view.data_root.clone();
    let lang = view.lang;
    let cached = cx.global::<AccountsPage>().store.clone();
    cx.notify();
    cx.spawn(async move |this, cx| {
        let outcome = cx
            .background_executor()
            .spawn(async move {
                let store = match cached {
                    Some(store) => Some(store),
                    None => Store::open(&data_root).ok(),
                };
                let cleared = match &store {
                    Some(store) => {
                        crate::accounts::clear_local_session_with_store(store, &data_root)
                    }
                    None => crate::accounts::clear_local_session(&data_root),
                };
                let snapshot = match &store {
                    Some(store) => crate::accounts::status_with_store(store, &data_root),
                    None => crate::accounts::status(&data_root),
                };
                (cleared, snapshot, store)
            })
            .await;
        let updated = this.update(cx, |view, cx| {
            let (cleared, snapshot, store) = outcome;
            let (toast, tone) = match &cleared {
                Ok(true) => (
                    pick(
                        lang,
                        "已清除本应用的会话记录",
                        "Cleared this app's session record",
                    ),
                    Tone::Green,
                ),
                Ok(false) => (
                    pick(lang, "本应用没有会话记录", "This app has no session record"),
                    Tone::Neutral,
                ),
                Err(_) => (
                    pick(
                        lang,
                        "无法清除会话记录，请稍后重试",
                        "Could not clear the session record. Try again.",
                    ),
                    Tone::Red,
                ),
            };
            {
                let state = cx.global_mut::<AccountsPage>();
                if state.generation != generation {
                    return;
                }
                if store.is_some() {
                    state.store = store;
                }
                state.snapshot = Some(snapshot);
                state.busy = Busy::Idle;
                state.last_refresh = Some(Instant::now());
                state.failure = cleared.is_err().then_some(Failure::ClearFailed);
            }
            view.notify_toast(toast, tone, cx);
        });
        if updated.is_err() {
            cx.update_global::<AccountsPage, _>(|state, _| {
                if state.generation == generation {
                    state.busy = Busy::Idle;
                    state.last_refresh = Some(Instant::now());
                }
            });
        }
    })
    .detach();
}

/// The one inline hint a read can produce, without showing a fake error.
fn probe_failure(status: SteamStatus, local_session: LocalSession) -> Option<Failure> {
    match status {
        SteamStatus::Unknown => Some(Failure::SteamUnavailable),
        SteamStatus::ConnectionUnknown => Some(Failure::ConnectionUnavailable),
        _ if local_session == LocalSession::Unknown => Some(Failure::SessionUnreadable),
        _ => None,
    }
}

/// Applies the page's motion values to one element.
///
/// Movement is dropped when the shared resolution asks for reduced motion, so
/// only the opacity stays. The offset never changes layout because it is a
/// relative paint offset.
fn reveal_style(
    this: Div,
    value: f32,
    resolution: motion::MotionResolution,
    offset: f32,
) -> Div {
    let this = this.opacity(value);
    if resolution == motion::MotionResolution::Animate {
        this.relative().top(px(offset * (1.0 - value)))
    } else {
        this
    }
}

/// The refresh action of the Steam group.
fn refresh_button(lang: Lang, busy: Busy, cx: &mut Context<AppView>) -> Button {
    let pending = busy != Busy::Idle;
    let button = crate::ui::shared::kit_button("accounts-refresh", crate::ui::shared::ButtonKind::Secondary)
        .accessibility_id("accounts.refresh")
        .label(pick(lang, "刷新", "Refresh"))
        .loading(busy == Busy::Refreshing)
        .disabled(pending);
    if pending {
        button
    } else {
        button.on_click(cx.listener(|view, _, _, cx| {
            refresh_accounts(view, cx);
            cx.notify();
        }))
    }
}

/// The public name of the signed in Steam account.
fn identity(
    lang: Lang,
    snapshot: Option<&AccountStatus>,
    status: SteamStatus,
    checking: bool,
) -> AnyElement {
    let persona = snapshot
        .and_then(|snapshot| snapshot.persona.as_deref())
        .filter(|persona| !persona.is_empty());
    if let Some(persona) = persona {
        return styled_text(persona.to_owned(), TextKind::Body, theme::TEXT(), false)
            .id("accounts-identity-name")
            .whitespace_nowrap()
            .text_ellipsis()
            .into_any_element();
    }
    let text = if checking {
        pick(lang, "正在读取…", "Reading…")
    } else {
        match status {
            SteamStatus::NotRunning => pick(lang, "未检测到 Steam", "Steam not detected"),
            SteamStatus::SignedOut => pick(lang, "未登录到 Steam", "Not signed in to Steam"),
            SteamStatus::Online | SteamStatus::Offline | SteamStatus::Connecting => {
                pick(lang, "账号名称不可用", "Account name unavailable")
            }
            SteamStatus::ConnectionUnknown | SteamStatus::Unknown => {
                pick(lang, "无法读取 Steam 账号", "Could not read the Steam account")
            }
        }
    };
    muted(text)
        .id("accounts-identity-fallback")
        .into_any_element()
}

/// The one place the login state is shown.
fn connection_state(lang: Lang, snapshot: Option<&AccountStatus>, checking: bool) -> Div {
    let status = snapshot
        .map(|snapshot| snapshot.steam)
        .unwrap_or(SteamStatus::Unknown);
    let running = snapshot.is_some_and(|snapshot| snapshot.steam_running);
    let (text, dot_color) = login_state(lang, status, running, checking);
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .child(dot(dot_color, 6.0))
        .child(
            styled_text(text, TextKind::Body, theme::MUTED(), false)
                .id("accounts-connection-state"),
        )
}

/// One sentence about the session marker of this app.
fn session_detail(lang: Lang, snapshot: Option<&AccountStatus>) -> SharedString {
    let session = snapshot.map(|snapshot| snapshot.local_session);
    match session {
        Some(LocalSession::Present) => {
            pick(lang, "已保存本地会话记录", "A local session record is saved").into()
        }
        Some(LocalSession::Absent) => {
            pick(lang, "没有本地会话记录", "No local session record").into()
        }
        Some(LocalSession::Unknown) => pick(
            lang,
            "无法读取会话记录",
            "The session record could not be read",
        )
        .into(),
        None => pick(lang, "正在检查…", "Checking…").into(),
    }
}

/// The action that clears the session marker of this app.
fn session_action(
    lang: Lang,
    snapshot: Option<&AccountStatus>,
    busy: Busy,
    cx: &mut Context<AppView>,
) -> Button {
    let can_clear =
        snapshot.is_some_and(|snapshot| snapshot.local_session == LocalSession::Present);
    let pending = busy != Busy::Idle;
    let button = crate::ui::shared::kit_button("accounts-clear-session", crate::ui::shared::ButtonKind::Danger)
        .accessibility_id("accounts.clear-session")
        .label(pick(lang, "清除会话记录", "Clear session record"))
        .loading(busy == Busy::Clearing)
        .disabled(!can_clear || pending);
    if can_clear && !pending {
        button.on_click(cx.listener(|view, _, _, cx| clear_local_session(view, cx)))
    } else {
        button
    }
}

/// A group of rows: a title with a hairline under it, then the rows.
///
/// `trailing` holds an optional action on the header's right edge, so a group
/// action such as Refresh lives with the group it refreshes.
fn group(
    label: impl Into<SharedString>,
    title_height: f32,
    trailing: Option<AnyElement>,
) -> Div {
    let label = label.into();
    let title_id = ElementId::Name(format!("accounts-group-{label}").into());
    let header = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .min_h(px(title_height))
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(styled_text(label, TextKind::H3, theme::TEXT(), true).id(title_id));
    let header = match trailing {
        Some(trailing) => header.child(trailing),
        None => header,
    };
    div().flex().flex_col().w_full().child(header)
}

/// A labelled row: the label on the left, the value or the action on the right.
///
/// The control column keeps a minimum width, so a form narrower than
/// `STACK_WIDTH` moves the control under the label instead of squeezing it.
fn row(
    label: impl Into<SharedString>,
    description: Option<SharedString>,
    value: impl IntoElement,
) -> Div {
    let label = label.into();
    let title_id = ElementId::Name(format!("accounts-row-label-{label}").into());
    let desc_id = ElementId::Name(format!("accounts-row-desc-{label}").into());
    let height = if description.is_some() {
        ROW_HEIGHT_WITH_DETAIL
    } else {
        ROW_HEIGHT
    };
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .w_full()
        .gap_3()
        .min_h(px(height))
        .py_2()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .w(px(LABEL_COLUMN))
                .flex_shrink_0()
                .min_w_0()
                .child(styled_text(label, TextKind::Body, theme::TEXT(), false).id(title_id))
                .when_some(description, |column, description| {
                    column.child(
                        styled_text(description, TextKind::Small, theme::MUTED(), false)
                            .id(desc_id),
                    )
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(CONTROL_MIN))
                .flex()
                .justify_end()
                .child(
                    // Keep a long value inside the control column so the
                    // single-line ellipsis of the identity has a bound.
                    div()
                        .min_w_0()
                        .max_w(relative(1.0))
                        .overflow_hidden()
                        .child(value),
                ),
        )
}

/// The login state of the Steam client, as one label and one status dot colour.
fn login_state(
    lang: Lang,
    status: SteamStatus,
    running: bool,
    checking: bool,
) -> (&'static str, u32) {
    if checking {
        return (pick(lang, "正在检查…", "Checking…"), theme::DIM());
    }
    match status {
        SteamStatus::Online => (pick(lang, "已连接", "Connected"), theme::GREEN()),
        SteamStatus::Offline => (pick(lang, "已断开", "Disconnected"), theme::MUTED()),
        SteamStatus::Connecting => (pick(lang, "连接中", "Connecting"), theme::GOLD()),
        SteamStatus::SignedOut => (pick(lang, "未登录", "Signed out"), theme::MUTED()),
        SteamStatus::NotRunning => (pick(lang, "Steam 未运行", "Steam not running"), theme::DIM()),
        SteamStatus::ConnectionUnknown => (
            pick(lang, "连接状态未知", "Connection unknown"),
            theme::DIM(),
        ),
        SteamStatus::Unknown if running => (
            pick(lang, "Steam 运行中，状态未知", "Steam is running, state unknown"),
            theme::DIM(),
        ),
        SteamStatus::Unknown => (pick(lang, "状态未知", "Unknown"), theme::DIM()),
    }
}

/// Group title height for the current density.
fn group_title_height() -> f32 {
    match theme::typography().density {
        theme::Density::Compact => 44.0,
        theme::Density::Standard | theme::Density::Loose => 60.0,
    }
}

#[cfg(test)]
mod tests {
    // No glob import: the parent brings in GPUI's `test` attribute macro,
    // which would make `#[test]` expand into itself.
    use super::{login_state, probe_failure, Failure};
    use crate::accounts::{LocalSession, SteamStatus};
    use crate::ui::motion::MotionSlot;
    use crate::ui::shared::Lang;
    use crate::ui::theme;

    #[test]
    fn login_state_separates_running_signed_out_and_unknown() {
        assert_eq!(
            login_state(Lang::Zh, SteamStatus::NotRunning, false, false),
            ("Steam 未运行", theme::DIM())
        );
        assert_eq!(
            login_state(Lang::Zh, SteamStatus::SignedOut, true, false),
            ("未登录", theme::MUTED())
        );
        assert_eq!(
            login_state(Lang::Zh, SteamStatus::Online, true, false),
            ("已连接", theme::GREEN())
        );
        assert_eq!(
            login_state(Lang::Zh, SteamStatus::Offline, true, false),
            ("已断开", theme::MUTED())
        );
        assert_eq!(
            login_state(Lang::Zh, SteamStatus::Unknown, true, false).0,
            "Steam 运行中，状态未知"
        );
        assert_eq!(
            login_state(Lang::Zh, SteamStatus::Unknown, false, false).0,
            "状态未知"
        );
        assert_eq!(
            login_state(Lang::Zh, SteamStatus::Online, true, true).0,
            "正在检查…"
        );
    }

    #[test]
    fn probe_failure_only_reports_unreadable_states() {
        assert_eq!(
            probe_failure(SteamStatus::Unknown, LocalSession::Absent),
            Some(Failure::SteamUnavailable)
        );
        assert_eq!(
            probe_failure(SteamStatus::ConnectionUnknown, LocalSession::Absent),
            Some(Failure::ConnectionUnavailable)
        );
        assert_eq!(
            probe_failure(SteamStatus::Online, LocalSession::Unknown),
            Some(Failure::SessionUnreadable),
            "an unreadable local session must not look like an empty one"
        );
        for status in [
            SteamStatus::NotRunning,
            SteamStatus::SignedOut,
            SteamStatus::Online,
            SteamStatus::Offline,
            SteamStatus::Connecting,
        ] {
            assert_eq!(probe_failure(status, LocalSession::Absent), None);
        }
    }

    #[test]
    fn failure_feedback_follows_the_current_language() {
        assert!(
            Failure::ClearFailed
                .feedback(Lang::En)
                .0
                .contains("Could not clear")
        );
        assert!(
            Failure::SessionUnreadable
                .feedback(Lang::Zh)
                .0
                .contains("无法读取本地会话记录")
        );
    }

    #[test]
    fn motion_keys_track_only_their_slot_content() {
        fn connection(status: SteamStatus, persona: Option<&str>, checking: bool) -> u64 {
            MotionSlot::key("accounts-connection", (status, persona, checking))
        }

        let base = connection(SteamStatus::Online, Some("Player"), false);
        assert_eq!(
            base,
            connection(SteamStatus::Online, Some("Player"), false),
            "an unchanged slot must keep its animation key"
        );
        assert_ne!(base, connection(SteamStatus::Offline, Some("Player"), false));
        assert_ne!(base, connection(SteamStatus::Online, Some("Other"), false));
        assert_ne!(base, connection(SteamStatus::Online, Some("Player"), true));

        let feedback = MotionSlot::key("accounts-feedback", Some(Failure::ClearFailed));
        assert_eq!(
            feedback,
            MotionSlot::key("accounts-feedback", Some(Failure::ClearFailed))
        );
        assert_ne!(
            feedback,
            MotionSlot::key("accounts-feedback", None::<Failure>),
            "the banner key follows the failure, not the Steam status"
        );
        assert_ne!(
            MotionSlot::key("accounts-connection", 7u64),
            MotionSlot::key("accounts-feedback", 7u64),
            "the two slots must never share an element id"
        );
    }
}
