use super::*;
use crate::paradox_mods::account::{AccountErrorKind, AccountService, AccountStatus};
use crate::ui::shared::{kit_button, ButtonKind};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::input::{Input, InputContentType, InputState};

struct ParadoxAccountService(AccountService);

impl Global for ParadoxAccountService {}

struct Fields {
    email: Entity<InputState>,
    password: Entity<InputState>,
    busy: bool,
    feedback: Option<AccountErrorKind>,
    status: AccountStatus,
    switch: bool,
}

impl Global for Fields {}

enum Action {
    Refresh,
    Logout,
    Login { email: String, password: String },
}

impl AppView {
    pub(crate) fn paradox_account(&self, cx: &mut Context<Self>) -> AccountService {
        if cx.try_global::<ParadoxAccountService>().is_none() {
            cx.set_global(ParadoxAccountService(AccountService::new(&self.data_root)));
        }
        cx.global::<ParadoxAccountService>().0.clone()
    }

    pub(super) fn render_paradox_account(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let service = self.paradox_account(cx);
        let lang = self.lang;
        if cx.try_global::<Fields>().is_none() {
            let email = cx.new(|cx| InputState::new(window, cx));
            let password = cx.new(|cx| InputState::new(window, cx).masked(true));
            let status = service.status();
            let needs_refresh = status.needs_refresh && status.can_refresh;
            cx.set_global(Fields {
                email,
                password,
                busy: false,
                feedback: None,
                status,
                switch: false,
            });
            if needs_refresh {
                self.run_paradox_account(Action::Refresh, cx);
            }
        }
        let state = cx.global::<Fields>();
        let mut section = group("Paradox", group_title_height(), None);
        if state.status.signed_in {
            let account = state
                .status
                .display_name
                .as_deref()
                .or(state.status.email.as_deref())
                .unwrap_or("Paradox")
                .to_owned();
            let caption = if state.status.needs_refresh {
                pick(lang, "会话需要续期", "Session requires renewal")
            } else {
                pick(lang, "已保存的会话", "Saved session")
            };
            section = section
                .child(row(
                    pick(lang, "Paradox 登录账号", "Signed in to Paradox"),
                    Some(caption.into()),
                    div().child(account),
                ))
                .child(row(
                    pick(lang, "会话", "Session"),
                    None,
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .when(state.status.can_refresh, |buttons| {
                            buttons.child(
                                kit_button("paradox-account-renew", ButtonKind::Secondary)
                                    .label(pick(lang, "续期", "Renew"))
                                    .disabled(state.busy)
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.run_paradox_account(Action::Refresh, cx)
                                    })),
                            )
                        })
                        .child(
                            kit_button("paradox-account-switch", ButtonKind::Ghost)
                                .label(pick(lang, "切换账号", "Switch account"))
                                .disabled(state.busy)
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.global_mut::<Fields>().switch = true;
                                    cx.notify();
                                })),
                        )
                        .child(
                            kit_button("paradox-account-logout", ButtonKind::Ghost)
                                .label(pick(lang, "退出登录", "Sign out"))
                                .disabled(state.busy)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    let password = cx.global::<Fields>().password.clone();
                                    password
                                        .update(cx, |value, cx| value.set_value("", window, cx));
                                    view.run_paradox_account(Action::Logout, cx);
                                })),
                        ),
                ));
        }
        if state.status.signed_in && !state.switch {
            section = section.child(row(
                pick(lang, "法律文件", "Legal documents"),
                Some(pick(lang, "查看当前游戏的待确认文件。", "Review pending documents for the current game.").into()),
                kit_button("paradox-legal", ButtonKind::Secondary)
                    .label(pick(lang, "查看法律文件", "Review documents"))
                    .disabled(state.busy)
                    .on_click(cx.listener(|view, _, window, cx| {
                        let game = view.active_game().map(|g| g.id).unwrap_or_default();
                        view.open_paradox_legal(game, window, cx);
                    })),
            ));
        }
        if !state.status.signed_in || state.switch {
            section = section
                .child(row(
                    pick(lang, "邮箱", "Email"),
                    None,
                    Input::new(&state.email)
                        .content_type(InputContentType::EmailAddress)
                        .aria_label(pick(lang, "Paradox 登录邮箱", "Paradox sign-in email"))
                        .w(px(CONTROL_MIN))
                        .max_w(relative(1.0)),
                ))
                .child(row(
                    pick(lang, "密码", "Password"),
                    None,
                    Input::new(&state.password)
                        .content_type(InputContentType::Password)
                        .aria_label(pick(lang, "Paradox 密码", "Paradox password"))
                        .w(px(CONTROL_MIN))
                        .max_w(relative(1.0)),
                ))
                .child(row(
                    pick(lang, "Paradox 会话", "Paradox session"),
                    Some(
                        pick(
                            lang,
                            "会话保存在这台电脑，受 Windows 保护。",
                            "Windows protects your saved session on this computer.",
                        )
                        .into(),
                    ),
                    kit_button("paradox-account-login", ButtonKind::Primary)
                        .label(pick(lang, "登录", "Sign in"))
                        .loading(state.busy)
                        .disabled(state.busy)
                        .on_click(cx.listener(|view, _, window, cx| {
                            let fields = cx.global::<Fields>();
                            let email = fields.email.read(cx).value().to_string();
                            let password_input = fields.password.clone();
                            let password = password_input.read(cx).value().to_string();
                            password_input.update(cx, |value, cx| value.set_value("", window, cx));
                            view.run_paradox_account(Action::Login { email, password }, cx);
                        })),
                ));
        }
        if let Some(error) = state
            .feedback
            .or_else(|| state.status.restore_error.as_ref().map(|error| error.kind))
        {
            section = section.child(Alert::error("accounts-paradox-error", feedback(error, lang)).w_full());
        }
        section.into_any_element()
    }

    fn run_paradox_account(&self, action: Action, cx: &mut Context<Self>) {
        let service = self.paradox_account(cx);
        let state = cx.global_mut::<Fields>();
        if state.busy {
            return;
        }
        state.busy = true;
        state.feedback = None;
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    match action {
                        Action::Refresh => service.refresh(),
                        Action::Logout => service.sign_out(),
                        Action::Login { email, password } => service.login(&email, &password, true),
                    }
                })
                .await;
            let _ = view.update(cx, |_, cx| {
                let state = cx.global_mut::<Fields>();
                state.busy = false;
                match result {
                    Ok(status) => {
                        state.status = status;
                        state.switch = false;
                    }
                    Err(error) => {
                        state.feedback = Some(match error.kind {
                            crate::contracts::ErrorKind::Permission => {
                                AccountErrorKind::Unauthorized
                            }
                            crate::contracts::ErrorKind::Conflict => AccountErrorKind::StaleSession,
                            crate::contracts::ErrorKind::Path => AccountErrorKind::Storage,
                            crate::contracts::ErrorKind::InvalidData => {
                                AccountErrorKind::InvalidInput
                            }
                            _ => AccountErrorKind::Network,
                        })
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn feedback(error: AccountErrorKind, lang: Lang) -> &'static str {
    match error {
        AccountErrorKind::InvalidInput => pick(
            lang,
            "请输入有效的邮箱和密码。",
            "Enter a valid email and password.",
        ),
        AccountErrorKind::Unauthorized => pick(
            lang,
            "Paradox 拒绝了登录或续期，请检查账号后重试。",
            "Paradox rejected sign-in or renewal. Check the account and retry.",
        ),
        AccountErrorKind::Storage => pick(
            lang,
            "无法读取或保存受保护的会话。",
            "Could not read or save the protected session.",
        ),
        AccountErrorKind::StaleSession => pick(
            lang,
            "Paradox 账号已改变，请重新操作。",
            "The Paradox account changed. Try again.",
        ),
        _ => pick(
            lang,
            "无法连接 Paradox 账号服务，请稍后重试。",
            "Could not reach the Paradox account service. Try again.",
        ),
    }
}
