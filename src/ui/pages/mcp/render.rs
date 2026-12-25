//! MCP page entry and shared form primitives.

use crate::ui::shared::kit_select;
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
    window: &mut Window,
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
        .child(keys_group(&*view, &keys, keys_error.as_deref(), &layout, window, cx))
        .child(client_group(&mut *view, &program, &keys, &layout, window, cx))
        .child(history_group(&*view, &calls, &layout, window, cx));

    view.settings_section(SettingsSection::Mcp, content.into_any_element(), window, cx)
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
#[track_caller]
pub(super) fn group(
    title: impl Into<SharedString>,
    layout: &Layout,
    trailing: Option<AnyElement>,
) -> Div {
    let title = title.into();
    let title_id = ElementId::Name(format!("mcp-group-{title}").into());
    let mut header = div()
        .min_h(px(layout.group_height))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .child(styled_text(title, TextKind::H3, theme::TEXT(), true).id(title_id));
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
#[track_caller]
pub(super) fn row(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    control: impl IntoElement,
    layout: &Layout,
) -> Div {
    let title = title.into();
    let description = description.into();
    let title_id = ElementId::Name(format!("mcp-row-title-{title}").into());
    let desc_id = ElementId::Name(format!("mcp-row-desc-{title}").into());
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
                .child(styled_text(title, TextKind::Body, theme::TEXT(), false).id(title_id))
                .when(!description.is_empty(), |label| {
                    label.child(
                        styled_text(description, TextKind::Small, theme::MUTED(), false)
                            .id(desc_id),
                    )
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
#[track_caller]
pub(super) fn block_row(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    content: impl IntoElement,
) -> Div {
    let title = title.into();
    let description = description.into();
    let title_id = ElementId::Name(format!("mcp-block-title-{title}").into());
    let desc_id = ElementId::Name(format!("mcp-block-desc-{title}").into());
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
                .child(styled_text(title, TextKind::Body, theme::TEXT(), false).id(title_id))
                .when(!description.is_empty(), |label| {
                    label.child(
                        styled_text(description, TextKind::Small, theme::MUTED(), false)
                            .id(desc_id),
                    )
                }),
        )
        .child(content)
}

/// Single-choice dropdown built on the official GPUI Kit `Select`.
#[track_caller]
pub(super) fn select_menu(
    registry: &crate::ui::shared::SelectRegistry,
    id: &'static str,
    label: &'static str,
    options: Vec<(String, bool)>,
    window: &mut Window,
    cx: &mut Context<AppView>,
    on_pick: impl Fn(usize, &mut AppView, &mut Window, &mut Context<AppView>) + 'static,
) -> AnyElement {
    let items: Vec<SelectOption> = options
        .iter()
        .enumerate()
        .map(|(index, (text, _))| SelectOption::new(index.to_string(), text.clone()))
        .collect();
    let selected = options
        .iter()
        .position(|(_, checked)| *checked)
        .map(|index| index.to_string());
    kit_select(&kit_select_state(registry, id, items, selected, window, cx, move |value, this, window, cx| {
        if let Ok(index) = value.parse::<usize>() {
            on_pick(index, this, window, cx);
        }
    })).id(id)
    .accessibility_label(label)
    .min_w(px(200.0))
    .max_w(px(280.0))
    .into_any_element()
}

/// One connected segmented control for a small set of mutually exclusive
/// options. The official toggle group owns hover, press and focus.
#[track_caller]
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
#[track_caller]
pub(super) fn toggle<F>(id: impl Into<ElementId>, label: &'static str, on: bool, on_change: F) -> AnyElement
where
    F: Fn(&bool, &mut Window, &mut App) + 'static,
{
    kit_switch(id, label, on, on_change)
}
