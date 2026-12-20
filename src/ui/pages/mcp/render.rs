//! MCP page entry and shared form primitives.

use crate::ui::pages::shared_page::{segment_item, segmented_group};
use super::prelude::*;
use super::state::*;
use super::service::*;
use super::keys::*;
use super::client::*;
use super::history::*;

/// Renders the AI / MCP page.
pub(crate) fn render(
    view: &mut AppView,
    viewport: Size<Pixels>,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let program = mcp_program();
    ensure_page_data(view, cx);
    let keys = view.mcp_page.keys.clone();
    let keys_error = view.mcp_page.keys_error.clone();
    let calls = view.mcp_page.calls.clone();
    let layout = layout(view, viewport);

    let content = div()
        .w_full()
        .flex()
        .flex_col()
        .gap_6()
        .child(service_group(&mut *view, &program, &layout, cx))
        .child(keys_group(&*view, &keys, keys_error.as_deref(), &layout, cx))
        .child(client_group(&mut *view, &program, &keys, &layout, cx))
        .child(history_group(&*view, &calls, &layout, cx));

    view.settings_section(SettingsSection::Mcp, content.into_any_element(), cx)
}

pub(super) fn ensure_page_data(view: &mut AppView, cx: &mut Context<AppView>) {
    if view.mcp_page.data_loaded || view.mcp_page.data_loading {
        return;
    }
    view.mcp_page.data_loading = true;
    let generation = view.mcp_page.data_generation;
    let data_root = view.data_root.clone();
    let repo = view.mcp_page.mcp_repo.clone();
    cx.spawn(async move |this, cx| {
        let (keys, calls) = cx
            .background_executor()
            .spawn(async move {
                match repo {
                    Some(repo) => (
                        mcp::keys::list_access_keys_in_repo(&repo),
                        mcp::read_recent_calls_from_repo(&repo, HISTORY_LIMIT)
                            .unwrap_or_default(),
                    ),
                    None => (
                        mcp::keys::list_access_keys(&data_root),
                        mcp::read_recent_calls(&data_root, HISTORY_LIMIT),
                    ),
                }
            })
            .await;
        let _ = this.update(cx, |this, cx| {
            if this.mcp_page.data_generation != generation {
                return;
            }
            this.mcp_page.data_loading = false;
            this.mcp_page.data_loaded = true;
            match keys {
                Ok(keys) => {
                    this.mcp_page.keys = keys;
                    this.mcp_page.keys_error = None;
                }
                Err(error) => {
                    this.mcp_page.keys.clear();
                    this.mcp_page.keys_error = Some(error.to_string());
                }
            }
            this.mcp_page.calls = calls;
            cx.notify();
        });
    })
    .detach();
}

pub(super) fn mcp_program() -> PathBuf {
    std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name("pdxnext-mcp.exe"))
        .unwrap_or_else(|| PathBuf::from("pdxnext-mcp.exe"))
}

/// Group heading with the hairline that separates it from the next group.
pub(super) fn group(
    title: impl Into<SharedString>,
    layout: &Layout,
    trailing: Option<AnyElement>,
) -> Div {
    let mut header = div()
        .min_h(px(layout.group_height))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .child(styled_text(title, TextKind::H3, theme::TEXT(), true));
    if let Some(trailing) = trailing {
        header = header.child(trailing);
    }
    div()
        .w_full()
        .flex()
        .flex_col()
        .pb_2()
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(header)
}

/// A label, an optional description and one right-aligned control.
pub(super) fn row(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    control: impl IntoElement,
    layout: &Layout,
) -> Div {
    let description = description.into();
    let height = if description.is_empty() { 44.0 } else { 60.0 };
    div()
        .w_full()
        .flex()
        .gap_3()
        .min_h(px(height))
        .py_2()
        .when(layout.narrow, |row| row.flex_col().items_start())
        .when(!layout.narrow, |row| row.items_center().justify_between().gap_5())
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .min_w_0()
                .when(!layout.narrow, |label| {
                    label.w(px(LABEL_COLUMN)).flex_shrink_0()
                })
                .child(styled_text(title, TextKind::Body, theme::TEXT(), false))
                .when(!description.is_empty(), |label| {
                    label.child(styled_text(description, TextKind::Small, theme::MUTED(), false))
                }),
        )
        .child(
            div()
                .min_w_0()
                .when(layout.narrow, |area| area.w_full())
                .when(!layout.narrow, |area| {
                    area.flex_1().flex().items_center().justify_end()
                })
                .child(control),
        )
}

/// A label, an optional description and content that spans the full width.
pub(super) fn block_row(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    content: impl IntoElement,
) -> Div {
    let description = description.into();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .py_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(styled_text(title, TextKind::Body, theme::TEXT(), false))
                .when(!description.is_empty(), |label| {
                    label.child(styled_text(description, TextKind::Small, theme::MUTED(), false))
                }),
        )
        .child(content)
}

/// Single-choice dropdown built on the official menu button.
pub(super) fn select_menu(
    id: &'static str,
    label: &'static str,
    value: impl Into<SharedString>,
    options: Vec<(String, bool)>,
    on_pick: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let on_pick: Rc<dyn Fn(&usize, &mut Window, &mut App)> = Rc::new(on_pick);
    Button::new(id)
        .label(value)
        .accessibility_label(label)
        .dropdown_caret(true)
        .outline()
        .min_w(px(200.0))
        .max_w(px(280.0))
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            options
                .iter()
                .enumerate()
                .fold(menu, |menu, (index, (label, checked))| {
                    let on_pick = on_pick.clone();
                    menu.item(
                        PopupMenuItem::new(label.to_string())
                            .checked(*checked)
                            .on_click(move |_, window, app| on_pick(&index, window, app)),
                    )
                })
        })
        .into_any_element()
}

/// One connected segmented control for a small set of mutually exclusive
/// options. The official toggle group owns hover, press and focus.
pub(super) fn segmented(
    id: &'static str,
    items: Vec<(&'static str, &'static str, bool)>,
    on_pick: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let on_pick: Rc<dyn Fn(&usize, &mut Window, &mut App)> = Rc::new(on_pick);
    segmented_group(id)
        .children(items.into_iter().enumerate().map(|(index, (item_id, label, selected))| {
            segment_item(format!("{item_id}-{index}"), selected)
                .label(label)
        }))
        .on_click(move |states, window, app| {
            if let Some(index) = states.iter().position(|checked| *checked) {
                on_pick(&index, window, app);
            }
        })
        .into_any_element()
}

/// Switch bound to a shared toggle callback.
pub(super) fn toggle<F>(id: impl Into<ElementId>, label: &'static str, on: bool, on_change: F) -> AnyElement
where
    F: Fn(&bool, &mut Window, &mut App) + 'static,
{
    Switch::new(id)
        .accessibility_label(label)
        .checked(on)
        .color(gpui::rgb(theme::ACCENT()))
        .on_change(on_change)
        .into_any_element()
}
