use super::*;
use crate::paradox_mods::{
    account::{AccountLease, AccountService},
    sdk::LegalDocument,
    service::client,
};
use crate::ui::shared::{kit_button, ButtonKind};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::WindowExt as _;
use std::path::PathBuf;

struct Review {
    service: AccountService,
    lease: Option<AccountLease>,
    root: PathBuf,
    game: String,
    lang: Lang,
    busy: bool,
    confirming: bool,
    documents: Vec<LegalDocument>,
    error: Option<String>,
}

impl AppView {
    pub(crate) fn open_paradox_legal(
        &self,
        game: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let service = self.paradox_account(cx);
        let lang = self.lang;
        let review = cx.new(|cx| {
            let mut review = Review {
                lease: service.lease().ok(),
                service,
                game,
                lang,
                root: self.data_root.clone(),
                busy: false,
                confirming: false,
                documents: vec![],
                error: None,
            };
            review.load(None, cx);
            review
        });
        window.open_sheet(cx, move |sheet, _, _| {
            sheet
                .size(px(720.))
                .overlay(true)
                .overlay_closable(true)
                .title(pick(lang, "Paradox 法律文件", "Paradox legal documents"))
                .child(review.clone())
        });
    }
}

impl Review {
    fn load(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(lease) = self.lease.clone() else {
            self.error = Some(
                pick(
                    self.lang,
                    "请先登录 Paradox 账号。",
                    "Sign in to Paradox first.",
                )
                .into(),
            );
            return;
        };
        if crate::paradox_mods::catalog_game_id(&self.game).is_none() {
            self.error = Some(
                pick(
                    self.lang,
                    "请先选择支持 Paradox Mods 的游戏。",
                    "Select a game with Paradox Mods support.",
                )
                .into(),
            );
            return;
        }
        self.busy = true;
        self.confirming = key.is_some();
        self.error = None;
        self.documents.clear();
        let (service, game, root) = (self.service.clone(), self.game.clone(), self.root.clone());
        cx.spawn(async move |review, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    service
                        .with_authorized(&lease, |account| {
                            client(&root, &game, account).legal_documents(key.as_deref())
                        })
                        .and_then(|result| result)
                })
                .await;
            let _ = review.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(documents) => this.documents = documents,
                    Err(error) => this.error = Some(error.message),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

// The sheet must render at most one status banner, including after the last confirmation.
fn review_notice(lang: Lang, confirmed: bool, pending: bool) -> Option<&'static str> {
    match (confirmed, pending) {
        (true, false) => Some(pick(
            lang,
            "确认已保存，所有文件均已确认。可以重新打开云端播放集。",
            "Confirmation saved. All documents are complete. You can reopen cloud playsets.",
        )),
        (true, true) => Some(pick(
            lang,
            "确认已保存，请继续查看下一份文件。",
            "Confirmation saved. Please review the next document.",
        )),
        (false, false) => Some(pick(
            lang,
            "当前没有待确认的文件。请重新打开云端播放集。",
            "No pending documents. Reopen cloud playsets.",
        )),
        (false, true) => None,
    }
}

impl Render for Review {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let mut body = div().size_full().min_h_0().flex().flex_col().gap_3();
        if self.busy {
            if self.confirming {
                return body.child(muted(pick(
                    lang,
                    "正在提交确认并重新核对，请勿重复点击…",
                    "Submitting and verifying your confirmation…",
                )));
            }
            return body.child(muted(pick(
                lang,
                "正在向 Paradox 核对文件…",
                "Checking documents with Paradox…",
            )));
        }
        if let Some(error) = &self.error {
            return body.child(Alert::error("accounts-legal-error", error.clone()).w_full()).child(
                kit_button("legal-refresh", ButtonKind::Secondary)
                    .label(pick(lang, "重新查询", "Refresh"))
                    .on_click(cx.listener(|this, _, _, cx| this.load(None, cx))),
            );
        }
        let next = self.documents.first();
        if let Some(message) = review_notice(lang, self.confirming, next.is_some()) {
            body = body.child(Alert::success("accounts-legal-notice", message).w_full());
        }
        let Some(doc) = next else {
            return body;
        };
        let key = doc.key.clone();
        let url = doc.url.clone();
        let agreement = doc.kind.eq_ignore_ascii_case("eula");
        body = body
            .child(div().text_lg().child(doc.title.clone()))
            .child(muted(format!(
                "{} · {} · {} · {} {}",
                self.game,
                doc.kind,
                doc.language,
                self.documents.len(),
                pick(lang, "份待确认", "pending")
            )));
        if url.starts_with("https://legal.paradoxplaza.com/") {
            body = body.child(
                kit_button("legal-link", ButtonKind::Ghost)
                    .label(pick(lang, "在浏览器打开官方原文", "Open official document"))
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            );
        }
        let mut text = div()
            .id(SharedString::from(doc.key.clone()))
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar();
        for paragraph in doc.text.split("\n\n") {
            text = text.child(div().mb_3().child(paragraph.to_owned()));
        }
        body.child(text)
            .child(muted(pick(
                lang,
                "仅确认上方这一份文件。Paradox SDK 会将它标记为已查看。",
                "Only this document will be marked as viewed by the Paradox SDK.",
            )))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        kit_button("legal-later", ButtonKind::Secondary)
                            .label(pick(lang, "暂不确认", "Not now"))
                            .on_click(|_, window, cx| window.close_sheet(cx)),
                    )
                    .child(
                        kit_button("legal-confirm", ButtonKind::Primary)
                            .disabled(doc.text.trim().is_empty())
                            .label(if agreement {
                                pick(lang, "我已阅读并同意", "I have read and agree")
                            } else {
                                pick(lang, "我已阅读", "I have read this document")
                            })
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.load(Some(key.clone()), cx)),
                            ),
                    ),
            )
    }
}
