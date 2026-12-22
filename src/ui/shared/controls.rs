//! Shared higher-level control wrappers over `gpui_kit::component::*`.
//!
//! Pure UI primitives live here under `src/ui/shared/` instead of inside
//! `src/ui/pages/shared_page.rs`, so every page and shell module imports them
//! from a single canonical layer.

use gpui_kit::component::button::{Toggle as KitToggle, ToggleGroup as KitToggleGroup};
use gpui_kit::*;

use super::{kit_button, ButtonKind};
use crate::ui::motion;
use crate::ui::shell::AppView;
use crate::ui::theme;

/// Shared compact button with explicit accessibility label.
#[track_caller]
pub(crate) fn dense_button<F>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    aria_label: impl Into<SharedString>,
    kind: ButtonKind,
    on_click: F,
) -> AnyElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    kit_button(id, kind)
        .label(label)
        .accessibility_label(aria_label)
        .tab_stop(true)
        .on_click(on_click)
        .into_any_element()
}

/// Keep native single selection and focus while sharing the frame across pages.
#[track_caller]
pub(crate) fn segmented_group(id: impl Into<ElementId>) -> KitToggleGroup {
    KitToggleGroup::new(id)
        .segmented()
        .single()
        .flex_shrink_0()
        .p(px(2.0))
        .rounded_md()
        .overflow_hidden()
        .border_1()
        .border_color(gpui::rgb(theme::BORDER()))
        .bg(gpui::rgb(theme::SURFACE()))
}

/// One segment inside [`segmented_group`].
#[track_caller]
pub(crate) fn segment_item(id: impl Into<ElementId>, checked: bool) -> KitToggle {
    let height = (theme::typography().control_height() - 6.0).max(20.0);
    let toggle = KitToggle::new(id)
        .checked(checked)
        .h(px(height))
        .px_3()
        .flex_shrink_0();
    // Keep the selected fill distinct from the kit's soft hover color.
    if checked {
        toggle.bg(gpui::rgb(theme::ACCENT()))
    } else {
        toggle
    }
}

/// Convenience builder for a single-choice segmented control bound to `AppView`.
pub(crate) fn segmented_choice(
    id: &'static str,
    options: Vec<(String, bool)>,
    fill: bool,
    cx: &mut Context<AppView>,
    on_pick: impl Fn(&mut AppView, usize, &mut Context<AppView>) + 'static,
) -> AnyElement {
    let weak = cx.weak_entity();
    let mut group = segmented_group(id);
    if fill {
        group = group.w_full().flex_shrink_1().min_w_0().justify_between();
    }
    for (index, (label, checked)) in options.into_iter().enumerate() {
        let mut toggle = segment_item(format!("{id}-{index}"), checked).label(label);
        if fill {
            toggle = toggle.flex_1().min_w_0();
        }
        group = group.child(toggle);
    }
    group
        .on_click(move |states: &Vec<bool>, _, app| {
            let Some(index) = states.iter().position(|on| *on) else {
                return;
            };
            let _ = weak.update(app, |this, cx| on_pick(this, index, cx));
        })
        .into_any_element()
}

/// Wraps content in the shared motion spec for pages that do not own a
/// [`motion::MotionSlot`] yet.
pub(crate) fn page_motion<T>(
    content: T,
    id: impl Into<ElementId>,
    resolved: motion::ResolvedMotion,
    animator: impl Fn(T, &motion::ResolvedMotion, f32) -> T + 'static,
) -> AnyElement
where
    T: IntoElement + 'static,
{
    if resolved.is_static() {
        return animator(content, &resolved, 1.0).into_any_element();
    }
    content
        .with_animation(
            id,
            motion::timed_animation(resolved.total(), true),
            move |this, raw| animator(this, &resolved, raw),
        )
        .into_any_element()
}
