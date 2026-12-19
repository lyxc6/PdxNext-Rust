//! Product pages. Each page family owns its render and interaction code.

mod accounts;
pub(crate) mod home_page;
pub(crate) mod diagnostics;
pub(crate) mod crash;
pub(crate) mod settings;
pub(crate) mod workshop;
pub(crate) mod workshop_studio;
pub(crate) mod achievements;
pub(crate) mod mcp;
pub(crate) mod dlc;
pub(crate) mod updates;
pub(crate) mod saves;


pub(crate) mod library;
pub(crate) mod mod_library;
pub(crate) mod playsets;
pub(crate) mod shared_page;

use gpui_kit::*;

use crate::contracts::*;

use super::shared::*;
use super::shell::AppView;

impl AppView {
    pub(crate) fn page_mod_studio(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.page_mod_studio_real(cx)
    }

    pub(crate) fn page_dlc(&mut self, cx: &mut Context<Self>) -> AnyElement {
        dlc::render(self, cx)
    }

    pub(crate) fn page_saves(&mut self, cx: &mut Context<Self>) -> AnyElement {
        saves::render(self, cx)
    }

    pub(crate) fn page_achievements(&mut self, cx: &mut Context<Self>) -> AnyElement {
        achievements::render(self, cx)
    }
    pub(crate) fn page_crash(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.render_crash_page(cx)
    }
    pub(crate) fn page_settings(
        &mut self,
        _viewport: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ensure_theme_editor_loaded(cx);
        let game_id = self.active_game_id.as_deref();
        let section = self.settings_category;
        self.settings_fields.sync(
            game_id,
            section.index(),
            &self.settings,
            &self.settings_input,
            window,
            cx,
        );
        self.render_settings(cx)
    }

    pub(crate) fn page_accounts(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.render_accounts(cx)
    }

    pub(crate) fn page_mcp(&mut self, viewport: Size<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        mcp::render(self, viewport, cx)
    }

    pub(crate) fn page_updates(&mut self, cx: &mut Context<Self>) -> AnyElement {
        updates::render(self, cx)
    }

    fn pending_page(
        &mut self,
        kicker_text: &'static str,
        heading_text: &'static str,
        sub_text: &'static str,
        panel_kicker: &'static str,
        pending_title: &'static str,
        pending_body: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        self.page_shell(
            div()
                .flex()
                .flex_col()
                .gap_5()
                .child(page_heading(
                    kicker_text,
                    heading_text,
                    sub_text,
                    badge(pick(lang, "待接入", "Pending"), BadgeTone::Gold),
                ))
                .child(
                    card()
                        .child(kicker(panel_kicker))
                        .child(heading(pending_title))
                        .child(muted(pending_body))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap_2()
                                .child(badge(pick(lang, "真实能力接入后开放", "Opens with live backend"), BadgeTone::Gold))
                                .child(badge(pick(lang, "不会伪造成功状态", "No fabricated success"), BadgeTone::Neutral)),
                        )
                        .child(action_button(
                            "pending-info",
                            pick(lang, "了解接入状态", "View integration status"),
                            ButtonKind::Secondary,
                            cx.listener(|this, _, window, cx| {
                                this.notify_toast(
                                    pick(this.lang, "该模块正在接入；当前不写入或伪造业务结果", "This module is being integrated; no writes or fabricated results yet"),
                                    Tone::Gold,
                                    cx,
                                );
                                let _ = window;
                            }),
                        )),
                )
                .into_any_element(),
        )
    }
}

