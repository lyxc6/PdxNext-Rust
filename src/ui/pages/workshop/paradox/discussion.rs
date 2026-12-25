use super::*;
use crate::contracts::{AppError, ErrorKind};
use crate::paradox_mods::{sdk, service};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::menu::PopupMenuItem;

#[derive(Default)]
pub(super) struct Discussion {
    thread: usize,
    posts: Vec<sdk::ForumPost>,
    page: u32,
    count: u32,
    loading: bool,
    failed_page: Option<u32>,
    owner: Option<(String, u64)>,
    can_post: bool,
    draft: Option<Entity<TextareaState>>,
    reply: Option<sdk::ForumPost>,
    pub(super) sending: bool,
    unconfirmed: Option<String>,
    notice: Option<String>,
}

impl Discussion {
    pub(super) fn translation_segments(&self) -> impl Iterator<Item = String> + '_ {
        self.posts.iter().map(|post| display_message(&post.message).trim().to_owned())
    }
}

fn thread_id(item: &catalog::Item, index: usize) -> Option<i32> {
    let id = item
        .forum_threads
        .get(index)?
        .thread_id
        .as_deref()?
        .parse::<i32>()
        .ok()?;
    (id > 0 && !item.platform_version.is_empty()).then_some(id)
}

fn forum_url(url: &str) -> bool {
    url.starts_with("https://forum.paradoxplaza.com/")
}

fn display_message(message: &str) -> String {
    let mut lines = Vec::new();
    let mut depth = 0usize;
    for line in message.lines() {
        if let Some(header) = line
            .strip_prefix("[QUOTE=\"")
            .and_then(|line| line.strip_suffix("\"]"))
        {
            let author = header
                .rsplit_once(", post: ")
                .map_or(header, |(author, _)| author);
            lines.push(format!("{}{}", "› ".repeat(depth.min(4)), author));
            depth = depth.saturating_add(1);
        } else if line.eq_ignore_ascii_case("[/QUOTE]") {
            depth = depth.saturating_sub(1);
        } else {
            lines.push(format!("{}{}", "› ".repeat(depth.min(4)), line));
        }
    }
    lines.join("\n")
}

fn reply_message(post: &sdk::ForumPost, message: &str) -> String {
    let author = post.username.replace(['"', '[', ']', '\r', '\n'], " ");
    format!(
        "[QUOTE=\"{author}, post: {}, member: {}\"]\n{}\n[/QUOTE]\n{message}",
        post.post_id,
        post.user_id,
        post.message.trim()
    )
}

impl AppView {
    pub(super) fn load_paradox_discussion(
        &mut self,
        page: u32,
        authenticated: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(game) = self.active_game() else {
            return;
        };
        let account = authenticated.then(|| self.paradox_account(cx));
        let ui = &mut self.workshop_ui.paradox;
        let Some(item) = &ui.detail else { return };
        let state = &mut ui.discussion;
        let Some(thread_id) = thread_id(item, state.thread) else {
            return;
        };
        let Ok(mod_id) = service::numeric_id(&item.id) else {
            return;
        };
        if state.loading || state.sending {
            return;
        }
        let version = item.platform_version.clone();
        let epoch = ui.detail_epoch;
        let thread = state.thread;
        let root = self.data_root.clone();
        state.loading = true;
        state.failed_page = None;
        if authenticated {
            state.notice = None;
            state.can_post = false;
            state.owner = None;
        }
        cx.spawn(async move |view, cx| {
            let result = cx.background_executor().spawn(async move {
                let Some(account) = account else {
                    return catalog::forum_page(&root, mod_id, &version, thread_id, page).map(|response| (response, None));
                };
                let lease = account.lease()?;
                let account = account.authorize(&lease)?;
                let response = service::client(&root, &game.id, &account).call(sdk::Action::ForumRead, sdk::Target {
                    mod_id, version: Some(&version), thread_id, page, limit: sdk::FORUM_PAGE_SIZE,
                    ..sdk::Target::default()
                })?;
                Ok((response, Some((account.user_id, account.revision))))
            }).await;
            let _ = view.update(cx, |this, cx| {
                let ui = &mut this.workshop_ui.paradox;
                let state = &mut ui.discussion;
                if ui.detail_epoch != epoch || state.thread != thread { return; }
                state.loading = false;
                match result {
                    Ok((response, account)) => {
                        if let Some(account) = account {
                            state.owner = Some(account);
                            state.can_post = response.can_post;
                        }
                        if page == 1 {
                            if let Some(message) = &state.unconfirmed {
                                let found = response.posts.iter().any(|post| post.message.trim() == message.trim());
                                state.notice = Some(if found {
                                    pick(this.lang, "最新讨论中有相同正文，请核对后取消草稿。", "A matching message appears in the latest posts. Verify it and discard the draft.")
                                } else {
                                    state.unconfirmed = None;
                                    pick(this.lang, "最新讨论中未找到相同正文。可以检查后重新发送。", "No matching message appears in the latest posts. Review them before resending.")
                                }.into());
                            }
                            state.posts.clear();
                        }
                        let mut seen: HashSet<i32> = state.posts.iter().map(|post| post.post_id).collect();
                        state.posts.extend(response.posts.into_iter().filter(|post| post.post_id > 0 && seen.insert(post.post_id)));
                        state.page = page;
                        state.count = response.count;
                    }
                    Err(error) if authenticated => state.notice = Some(error.to_string()),
                    Err(_) => state.failed_page = Some(page),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn send_paradox_post(&mut self, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        let account = self.paradox_account(cx);
        let ui = &mut self.workshop_ui.paradox;
        let state = &mut ui.discussion;
        let (Some(item), Some(draft), Some(owner)) = (&ui.detail, &state.draft, &state.owner)
        else {
            return;
        };
        if state.sending || state.loading || !state.can_post || state.unconfirmed.is_some() {
            return;
        }
        let Some(thread_id) = thread_id(item, state.thread) else {
            return;
        };
        let Ok(mod_id) = service::numeric_id(&item.id) else {
            return;
        };
        let input = draft.read(cx).value();
        let body = input.trim();
        if body.is_empty() {
            return;
        }
        let message = state
            .reply
            .as_ref()
            .map_or_else(|| body.to_owned(), |post| reply_message(post, body));
        if message.encode_utf16().count() > 10000 {
            state.notice = Some(
                pick(
                    self.lang,
                    "留言和引用合计不能超过 10000 字符。",
                    "The message and quote exceed 10,000 characters.",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        let owner = owner.clone();
        let root = self.data_root.clone();
        let version = item.platform_version.clone();
        let epoch = ui.detail_epoch;
        let thread = state.thread;
        let submitted = message.clone();
        state.sending = true;
        state.notice = None;
        cx.spawn(async move |view, cx| {
            let result = cx.background_executor().spawn(async move {
                let lease = account.lease()?;
                account.with_authorized(&lease, |account| {
                    if owner != (account.user_id.clone(), account.revision) {
                        return Err(AppError::new(ErrorKind::Permission, "Paradox 账号已改变，请重新检查发帖权限"));
                    }
                    service::client(&root, &game.id, account).call::<sdk::ForumPost>(sdk::Action::ForumPost, sdk::Target {
                        mod_id, version: Some(&version), thread_id, message: Some(&message), ..sdk::Target::default()
                    })
                })?
            }).await;
            let _ = view.update(cx, |this, cx| {
                let ui = &mut this.workshop_ui.paradox;
                let state = &mut ui.discussion;
                if ui.detail_epoch != epoch || state.thread != thread { return; }
                state.sending = false;
                match result {
                    Ok(post) => {
                        if !state.posts.iter().any(|row| row.post_id == post.post_id) {
                            state.posts.insert(0, post);
                            state.count = state.count.saturating_add(1);
                        }
                        state.draft = None;
                        state.reply = None;
                        state.notice = Some(pick(this.lang, "留言已发表", "Message posted").into());
                    }
                    Err(error) if error.kind == ErrorKind::Permission => {
                        state.can_post = false;
                        state.notice = Some(error.to_string());
                    }
                    Err(_) => {
                        state.unconfirmed = Some(submitted);
                        state.notice = Some(pick(this.lang, "发送结果未确认，请查看最新讨论。草稿已保留。", "Posting could not be confirmed. Check the latest posts. Your draft is intact.").into());
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn edit_paradox_post(
        &mut self,
        reply: Option<sdk::ForumPost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.workshop_ui.paradox.discussion;
        if !state.can_post || state.sending || state.unconfirmed.is_some() {
            return;
        }
        state.reply = reply;
        if state.draft.is_none() {
            let lang = self.lang;
            state.draft = Some(cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 8)
                    .placeholder(pick(lang, "写下你的留言", "Write a message"))
            }));
        }
        if let Some(input) = &state.draft {
            input.read(cx).focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn render_paradox_discussion(
        &self,
        item: &catalog::Item,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let ui = &self.workshop_ui.paradox;
        if ui.detail_loading || ui.detail_error {
            return None;
        }
        let state = &ui.discussion;
        let lang = self.lang;
        let mut section = card()
            .min_w_0()
            .child(paradox_section(pick(lang, "讨论", "Discussion")));
        let Some(thread) = item.forum_threads.get(state.thread) else {
            return Some(section.child(muted(pick(
                lang,
                "此 Mod 暂无论坛主题",
                "No forum thread for this mod",
            ))));
        };
        let url = thread.url.clone();
        section = section.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .when(item.forum_threads.len() > 1, |bar| {
                    bar.children(item.forum_threads.iter().enumerate().map(|(index, _)| {
                        kit_button(("paradox-discussion-thread", index), ButtonKind::Secondary)
                            .tab_stop(true)
                            .disabled(
                                state.thread == index
                                    || state.loading
                                    || state.sending
                                    || state.draft.is_some(),
                            )
                            .label(format!("{} {}", pick(lang, "主题", "Thread"), index + 1))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.workshop_ui.paradox.discussion = Discussion {
                                    thread: index,
                                    ..Discussion::default()
                                };
                                this.load_paradox_discussion(1, false, cx);
                            }))
                    }))
                })
                .when(forum_url(&url), |bar| {
                    bar.child(
                        kit_button("paradox-discussion-original", ButtonKind::Ghost)
                            .tab_stop(true)
                            .label(pick(lang, "查看完整讨论", "Open forum thread"))
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    )
                }),
        );
        if thread_id(item, state.thread).is_none() {
            return Some(section);
        }
        let current = state.owner.is_some();
        let can_post = current && state.can_post;
        section = section.when_some(state.notice.as_ref(), |col, notice| {
            col.child(muted(notice.clone()))
        });
        if can_post {
            section = section.child(self.paradox_composer(state, cx));
        } else {
            section = section.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        kit_button("paradox-discussion-check", ButtonKind::Secondary)
                            .tab_stop(true)
                            .disabled(state.loading)
                            .label(pick(lang, "检查发帖权限", "Check posting access"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_paradox_discussion(1, true, cx)
                            })),
                    )
                    .when(current, |row| {
                        row.child(
                            kit_button("paradox-discussion-link-account", ButtonKind::Ghost)
                                .tab_stop(true)
                                .label(pick(lang, "关联论坛账号", "Link forum account"))
                                .on_click(|_, _, cx| {
                                    cx.open_url("https://forum.paradoxplaza.com/forum/login")
                                }),
                        )
                    }),
            );
            if current {
                section = section.child(muted(pick(lang, "此账号当前没有发帖权限。关联论坛账号后可再次检查。", "Posting is unavailable for this account. Check again after linking your forum account.")));
            }
            section = section.child(
                kit_button("paradox-discussion-accounts", ButtonKind::Ghost)
                    .tab_stop(true)
                    .label(pick(lang, "打开账号页", "Open Accounts"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.goto(Route::Accounts, window, cx)),
                    ),
            );
        }
        if state.unconfirmed.is_some() {
            section = section.child(
                kit_button("paradox-discussion-refresh", ButtonKind::Secondary)
                    .tab_stop(true)
                    .disabled(state.loading)
                    .label(pick(lang, "刷新最新讨论", "Refresh latest posts"))
                    .on_click(
                        cx.listener(|this, _, _, cx| this.load_paradox_discussion(1, false, cx)),
                    ),
            );
        }
        if state.loading {
            section = section.child(muted(pick(lang, "正在读取讨论…", "Loading discussion…")));
        }
        if let Some(page) = state.failed_page {
            section = section
                .child(muted(pick(lang, "讨论读取失败", "Discussion unavailable")))
                .child(
                    kit_button("paradox-discussion-retry", ButtonKind::Secondary)
                        .tab_stop(true)
                        .label(pick(lang, "重试", "Retry"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.load_paradox_discussion(page, false, cx)
                        })),
                );
        } else if state.page > 0 && state.posts.is_empty() {
            section = section.child(muted(pick(lang, "暂无留言", "No messages yet")));
        }
        let translating = ui.translation.busy();
        section = section.children(state.posts.iter().map(|post| {
            let message = display_message(&post.message);
            let url = post.url.clone();
            let row_url = forum_url(&url).then(|| url.clone());
            let reply = post.clone();
            let menu_reply = reply.clone();
            let can_reply = can_post;
            let reply_disabled = state.sending || state.unconfirmed.is_some();
            let view = cx.entity().downgrade();
            let date = post
                .created
                .split_once('T')
                .map_or(post.created.as_str(), |(date, _)| date);
            div()
                .id(("paradox-discussion-row", post.post_id as usize))
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .py_2()
                .border_t_1()
                .border_color(rgb(theme::BORDER_SOFT()))
                .context_menu(move |menu, window, cx| {
                    let translate = translation::paradox_translate_item(
                        view.clone(),
                        lang,
                        translating,
                        false,
                    );
                    let menu = with_selection(menu, window, cx, lang);
                    let menu = if let Some(url) = &row_url {
                        web_items(menu, url, pick(lang, "查看原帖", "Open original post"), pick(lang, "复制帖子链接", "Copy post link"))
                    } else {
                        menu
                    };
                    let menu = if can_reply {
                        let weak = view.clone();
                        let target = menu_reply.clone();
                        menu.item(
                            PopupMenuItem::new(pick(lang, "回复", "Reply"))
                                .disabled(reply_disabled)
                                .on_click(move |_, window, app| {
                                    let _ = weak.update(app, |this, cx| {
                                        this.edit_paradox_post(Some(target.clone()), window, cx);
                                    });
                                }),
                        )
                    } else {
                        menu
                    };
                    append_translate(menu, translate)
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(styled_text(
                            post.username.clone(),
                            TextKind::Body,
                            theme::TEXT(),
                            true,
                        ))
                        .child(muted(date.to_owned())),
                )
                .child(
                    div()
                        .whitespace_normal()
                        .child(message.clone()),
                )
                .children(self.paradox_translation_line(&message))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .when(forum_url(&url), |row| {
                            row.child(
                                kit_button(
                                    ("paradox-discussion-post", post.post_id as usize),
                                    ButtonKind::Ghost,
                                )
                                .tab_stop(true)
                                .label(pick(lang, "查看原帖", "Open original post"))
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                            )
                        })
                        .when(can_post, |row| {
                            row.child(
                                kit_button(
                                    ("paradox-discussion-reply", post.post_id as usize),
                                    ButtonKind::Ghost,
                                )
                                .tab_stop(true)
                                .disabled(state.sending || state.unconfirmed.is_some())
                                .label(pick(lang, "回复", "Reply"))
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.edit_paradox_post(Some(reply.clone()), window, cx)
                                    },
                                )),
                            )
                        }),
                )
        }));
        if state.failed_page.is_none()
            && state.page > 0
            && state.page.saturating_mul(sdk::FORUM_PAGE_SIZE) < state.count
        {
            let next = state.page + 1;
            section = section.child(
                kit_button("paradox-discussion-more", ButtonKind::Secondary)
                    .tab_stop(true)
                    .disabled(state.loading || state.sending)
                    .label(pick(lang, "加载更多", "Load more"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_paradox_discussion(next, false, cx)
                    })),
            );
        }
        Some(section)
    }

    fn paradox_composer(&self, state: &Discussion, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let Some(draft) = &state.draft else {
            return kit_button("paradox-discussion-compose", ButtonKind::Primary)
                .tab_stop(true)
                .label(pick(lang, "写留言", "Write a message"))
                .on_click(
                    cx.listener(|this, _, window, cx| this.edit_paradox_post(None, window, cx)),
                )
                .into_any_element();
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .when_some(state.reply.as_ref(), |col, reply| {
                col.child(muted(format!(
                    "{} {}",
                    pick(lang, "回复", "Reply to"),
                    reply.username
                )))
            })
            .child(
                Textarea::new(draft)
                    .w_full()
                    .disabled(state.sending)
                    .aria_label(pick(lang, "留言正文", "Message text")),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        kit_button("paradox-discussion-send", ButtonKind::Primary)
                            .tab_stop(true)
                            .disabled(state.sending || state.loading || state.unconfirmed.is_some())
                            .label(if state.sending {
                                pick(lang, "发送中…", "Posting…")
                            } else {
                                pick(lang, "发表留言", "Post message")
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.send_paradox_post(cx))),
                    )
                    .when(state.reply.is_some(), |bar| {
                        bar.child(
                            kit_button("paradox-discussion-clear-reply", ButtonKind::Ghost)
                                .tab_stop(true)
                                .disabled(state.sending || state.unconfirmed.is_some())
                                .label(pick(lang, "取消引用", "Remove quote"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.workshop_ui.paradox.discussion.reply = None;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        kit_button("paradox-discussion-cancel", ButtonKind::Ghost)
                            .tab_stop(true)
                            .disabled(state.sending)
                            .label(pick(lang, "取消", "Cancel"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let state = &mut this.workshop_ui.paradox.discussion;
                                state.draft = None;
                                state.reply = None;
                                state.unconfirmed = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{display_message, reply_message};
    use crate::paradox_mods::sdk;

    #[test]
    fn forum_reply_uses_the_post_and_member_in_the_reference() {
        let post = sdk::ForumPost {
            post_id: 31655435,
            user_id: 1761783,
            username: "QuantumSing".into(),
            message: "Quoted text".into(),
            created: String::new(),
            url: String::new(),
        };
        let message = reply_message(&post, "您好\nthanks");
        assert_eq!(message, "[QUOTE=\"QuantumSing, post: 31655435, member: 1761783\"]\nQuoted text\n[/QUOTE]\n您好\nthanks");
        assert_eq!(
            display_message(&message),
            "QuantumSing\n› Quoted text\n您好\nthanks"
        );
    }
}
