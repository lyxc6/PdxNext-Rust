use super::super::*;
use super::state::{ItemDetail, MediaSource};
use gpui_kit::base::text::TextView;
use gpui_kit::base::TextSelection;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use std::rc::Rc;

pub(super) fn copy_item(label: impl Into<SharedString>, text: String) -> PopupMenuItem {
    PopupMenuItem::new(label).on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
    })
}

pub(super) fn web_items(
    menu: PopupMenu,
    url: &str,
    open_label: &str,
    copy_label: &str,
) -> PopupMenu {
    if !is_web_url(url) {
        return menu;
    }
    menu.item(PopupMenuItem::link(open_label.to_owned(), url.to_owned()))
        .item(copy_item(copy_label.to_owned(), url.to_owned()))
}

pub(super) fn is_web_url(url: &str) -> bool {
    url.strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .is_some_and(|host| !host.is_empty())
        && !url.chars().any(char::is_whitespace)
}

pub(super) fn image_items(menu: PopupMenu, url: &str, lang: Lang) -> PopupMenu {
    if !is_web_url(url) {
        return menu;
    }
    menu.item(copy_item(
        pick(lang, "复制图片链接", "Copy image link"),
        url.to_owned(),
    ))
}

pub(super) fn with_selection(
    menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
    lang: Lang,
) -> PopupMenu {
    if TextSelection::is_selectable_at(window.mouse_position(), window, cx) {
        let selection = TextSelection::selected_text(window, cx);
        if !selection.is_empty() {
            return menu.item(copy_item(
                pick(lang, "复制选中文本", "Copy selected text"),
                selection,
            ));
        }
    }
    menu
}

pub(super) fn steam_translate_item(
    detail: &ItemDetail,
    lang: Lang,
    cx: &Context<AppView>,
) -> impl Fn() -> PopupMenuItem + 'static {
    let busy = detail.translation_busy || !detail.translating_segments.is_empty();
    let loading = detail.detail_loading
        || matches!(detail.tab, super::state::DetailTab::Updates) && detail.changelog_loading;
    let view = cx.entity().downgrade();
    move || {
        let view = view.clone();
        PopupMenuItem::new(if busy {
            pick(lang, "正在翻译…", "Translating…")
        } else {
            pick(lang, "翻译本页", "Translate this page")
        })
        .disabled(busy || loading)
        .on_click(move |_, _, cx| {
            let _ = view.update(cx, |this, cx| this.translate_workshop_detail(cx));
        })
    }
}

pub(super) fn steam_page_items(
    menu: PopupMenu,
    translate: PopupMenuItem,
    url: &str,
    lang: Lang,
) -> PopupMenu {
    web_items(
        menu.item(translate).separator(),
        url,
        pick(lang, "浏览器查看", "Open in browser"),
        pick(lang, "复制模组链接", "Copy mod link"),
    )
}

pub(super) fn append_translate(menu: PopupMenu, translate: PopupMenuItem) -> PopupMenu {
    if menu.is_empty() {
        menu.item(translate)
    } else {
        menu.separator().item(translate)
    }
}

pub(super) fn steam_image_menu(
    detail: &ItemDetail,
    url: String,
    expand: Option<(MediaSource, usize)>,
    lang: Lang,
    cx: &Context<AppView>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    let translate = steam_translate_item(detail, lang, cx);
    let view = cx.entity().downgrade();
    move |mut menu, _, _| {
        if let Some((source, index)) = expand {
            let view = view.clone();
            menu = menu.item(
                PopupMenuItem::new(pick(lang, "查看大图", "View full image"))
                    .on_click(move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.workshop_ui.media_source = source;
                            this.workshop_ui.media_index = index;
                            this.workshop_ui.media_open = true;
                            cx.notify();
                        });
                    }),
            );
        }
        append_translate(image_items(menu, &url, lang), translate())
    }
}

pub(super) fn steam_link_menu(
    detail: &ItemDetail,
    url: String,
    lang: Lang,
    cx: &Context<AppView>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    let translate = steam_translate_item(detail, lang, cx);
    move |menu, window, cx| {
        let menu = web_items(
            with_selection(menu, window, cx, lang),
            &url,
            pick(lang, "打开链接", "Open link"),
            pick(lang, "复制链接", "Copy link"),
        );
        append_translate(menu, translate())
    }
}

type MarkdownMenuBuilder =
    dyn Fn(PopupMenu, Option<&str>, &mut Window, &mut Context<PopupMenu>) -> PopupMenu;

/// Rich text resolves links during mouse-up, after Kit's usual right-button trigger.
#[derive(IntoElement)]
pub(super) struct MarkdownMenu {
    id: ElementId,
    text: TextView,
    build: Rc<MarkdownMenuBuilder>,
}

impl MarkdownMenu {
    pub(super) fn new(
        id: impl Into<ElementId>,
        text: TextView,
        build: impl Fn(PopupMenu, Option<&str>, &mut Window, &mut Context<PopupMenu>) -> PopupMenu
            + 'static,
    ) -> Self {
        Self { id: id.into(), text, build: Rc::new(build) }
    }
}

struct MarkdownMenuState {
    build: Rc<MarkdownMenuBuilder>,
    open_menu: Option<(Point<Pixels>, Entity<PopupMenu>)>,
}

impl RenderOnce for MarkdownMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| MarkdownMenuState {
            build: self.build.clone(),
            open_menu: None,
        });
        state.update(cx, |state, _| state.build = self.build);
        let open_menu = state.read(cx).open_menu.clone();
        let link_state = state.downgrade();
        let plain_state = state.downgrade();
        div()
            .id(self.id)
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                show_markdown_menu(&plain_state, None, event.position, window, cx);
            })
            .child(self.text.on_link_click(move |url, event, window, cx| {
                if event.is_right_click() {
                    show_markdown_menu(&link_state, Some(url.as_ref()), event.position(), window, cx);
                } else if is_web_url(url) {
                    cx.open_url(url);
                }
            }))
            .when_some(open_menu, |element, (position, menu)| {
                element.child(
                    deferred(
                        anchored()
                            .position(position)
                            .snap_to_window_with_margin(px(8.))
                            .child(menu),
                    )
                    .with_priority(gpui_kit::base::POPUP_PRIORITY),
                )
            })
    }
}

fn show_markdown_menu(
    state: &WeakEntity<MarkdownMenuState>,
    link: Option<&str>,
    position: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(state) = state.upgrade() else { return };
    let build = state.read(cx).build.clone();
    let previous_focus = window.focused(cx);
    let menu = PopupMenu::build(window, cx, |menu, window, cx| {
        let menu = build(menu, link, window, cx);
        match previous_focus {
            Some(focus) => menu.action_context(focus),
            None => menu,
        }
    });
    menu.focus_handle(cx).focus(window, cx);
    let state = state.downgrade();
    let menu_id = menu.entity_id();
    window.subscribe(&menu, cx, {
        let state = state.clone();
        move |_, _: &DismissEvent, window, cx| {
            let _ = state.update(cx, |state, _| {
                if state.open_menu.as_ref().is_some_and(|(_, active)| active.entity_id() == menu_id) {
                    state.open_menu = None;
                }
            });
            window.refresh();
        }
    }).detach();
    let _ = state.update(cx, |state, _| state.open_menu = Some((position, menu)));
    window.refresh();
}
