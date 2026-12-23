//! Reusable GPUI building blocks shared by all PdxNext pages.

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::theme;

pub(crate) use controls::{
    dense_button, page_motion, segment_item, segmented_choice, segmented_group,
};
pub use image_cache::BoundedImageCache;
pub use search_suggest::{
    search_suggest_state, SearchSuggestRegistry, SuggestItem,
};
pub use select::{kit_select, kit_select_state, SelectOption, SelectRegistry};
pub use tab_swap::{tab_bar, TabSwap};
mod controls;
mod image_cache;
mod search_suggest;
mod select;
mod tab_swap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

pub fn pick(lang: Lang, zh: &'static str, en: &'static str) -> &'static str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Gold,
    Blue,
    Green,
    Red,
}

impl Tone {
    pub fn colors(self) -> (u32, u32) {
        match self {
            Self::Neutral => (theme::SURFACE_ACTIVE(), theme::MUTED()),
            Self::Accent => (theme::ACCENT_SOFT(), theme::ACCENT()),
            Self::Gold => (theme::GOLD_SOFT(), theme::GOLD()),
            Self::Blue => (theme::BLUE_SOFT(), theme::BLUE()),
            Self::Green => (theme::GREEN_SOFT(), theme::GREEN()),
            Self::Red => (theme::RED_SOFT(), theme::RED()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKind {
    Display,
    H2,
    H3,
    Body,
    Small,
    Tiny,
}

// Preserve each label's call site for GPUI's default accessibility ID.
#[track_caller]
pub fn styled_text(
    value: impl Into<SharedString>,
    kind: TextKind,
    color: u32,
    semibold: bool,
) -> Label {
    let typography = theme::typography();
    let label = Label::new(value).text_color(gpui::rgb(color));
    // Headings follow the interface family the user picked, so a custom
    // interface font reaches the whole product and not only body text. The
    // product display face still wins while the interface is on the system
    // font, which keeps the default typography unchanged.
    let display_family = if typography.font_family == theme::FONT_UI {
        theme::FONT_DISPLAY.to_string()
    } else {
        typography.font_family.clone()
    };
    let label = match kind {
        TextKind::Display => label
            .text_size(px(typography.title_size()))
            .font_family(display_family.clone()),
        TextKind::H2 => label
            .text_size(px(typography.section_size()))
            .font_family(display_family.clone()),
        TextKind::H3 => label
            .text_size(px(typography.section_size()))
            .font_family(display_family),
        TextKind::Body => label.text_size(px(typography.body())),
        TextKind::Small => label.text_size(px(typography.table())),
        TextKind::Tiny => label.text_size(px(typography.helper())),
    };
    if semibold {
        label.font_semibold()
    } else {
        label
    }
}

#[track_caller]
pub fn muted(value: impl Into<SharedString>) -> Label {
    styled_text(value, TextKind::Small, theme::MUTED(), false)
}

#[track_caller]
pub fn tiny(value: impl Into<SharedString>) -> Label {
    styled_text(value, TextKind::Tiny, theme::MUTED(), false)
}

/// Monospace text for paths, numbers and log lines.
///
/// The family follows the resolved typography, so a user who picks another
/// monospace font in the settings sees it everywhere.
#[track_caller]
pub fn mono_text(value: impl Into<SharedString>) -> Label {
    let typography = theme::typography();
    Label::new(value)
        .font_family(typography.mono().to_string())
        .text_color(gpui::rgb(theme::TEXT()))
        .text_size(px(typography.body()))
}

/// Monospace secondary text, for units and quiet metadata.
#[track_caller]
pub fn mono_muted(value: impl Into<SharedString>) -> Label {
    let typography = theme::typography();
    Label::new(value)
        .font_family(typography.mono().to_string())
        .text_color(gpui::rgb(theme::MUTED()))
        .text_size(px(typography.body()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeTone {
    Neutral,
    Accent,
    Gold,
    Blue,
    Green,
    Red,
    Purple,
}

impl From<Tone> for BadgeTone {
    fn from(value: Tone) -> Self {
        match value {
            Tone::Neutral => Self::Neutral,
            Tone::Accent => Self::Accent,
            Tone::Gold => Self::Gold,
            Tone::Blue => Self::Blue,
            Tone::Green => Self::Green,
            Tone::Red => Self::Red,
        }
    }
}

impl BadgeTone {
    pub fn colors(self) -> (u32, u32) {
        match self {
            Self::Neutral => (theme::SURFACE_ACTIVE(), theme::MUTED()),
            Self::Accent => (theme::ACCENT_SOFT(), theme::ACCENT()),
            Self::Gold => (theme::GOLD_SOFT(), theme::GOLD()),
            Self::Blue => (theme::BLUE_SOFT(), theme::BLUE()),
            Self::Green => (theme::GREEN_SOFT(), theme::GREEN()),
            Self::Red => (theme::RED_SOFT(), theme::RED()),
            Self::Purple => (theme::PURPLE_SOFT(), theme::PURPLE()),
        }
    }
}

pub fn badge(text: impl Into<SharedString>, tone: BadgeTone) -> Div {
    let (bg, fg) = tone.colors();
    let typography = theme::typography();
    div()
        .flex()
        .items_center()
        .px_2()
        .py_1()
        .rounded_full()
        .bg(gpui::rgb(bg))
        .text_color(gpui::rgb(fg))
        .text_size(px(typography.helper()))
        .font_semibold()
        .child(text.into())
}

pub fn dot(color: u32, size: f32) -> Div {
    div()
        .w(px(size))
        .h(px(size))
        .rounded_full()
        .bg(gpui::rgb(color))
}

pub fn card() -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded_md()
        .bg(gpui::rgb(theme::SURFACE()))
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
}

#[track_caller]
pub fn page_heading(
    _k: impl Into<SharedString>,
    _h: impl Into<SharedString>,
    sub: impl Into<SharedString>,
    right: impl IntoElement,
) -> Div {
    // The page title lives in the window's title row; the page keeps its
    // subtitle and its toolbar so nothing is repeated.
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w_0()
                .child(muted(sub)),
        )
        .child(right.into_any_element())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
    SoftAccent,
}

/// Shared visual base for every standard `gpui_kit::component::button::Button`
/// across pages so height, rounding, border, typography and interaction states
/// stay consistent everywhere.
#[track_caller]
pub fn kit_button(id: impl Into<ElementId>, kind: ButtonKind) -> KitButton {
    let typography = theme::typography();
    let button = KitButton::new(id)
        .small()
        .h(px(typography.control_height()))
        .px_3()
        .rounded_md()
        .gap_1()
        .whitespace_nowrap();
    match kind {
        ButtonKind::Primary => button.primary(),
        ButtonKind::Secondary => button
            .secondary()
            .border_1()
            .border_color(gpui::rgb(theme::BORDER())),
        ButtonKind::Ghost => button.ghost(),
        ButtonKind::Danger => button
            .danger()
            .border_1()
            .border_color(gpui::rgb(theme::RED())),
        ButtonKind::SoftAccent => button
            .ghost()
            .bg(gpui::rgb(theme::ACCENT_SOFT()))
            .text_color(gpui::rgb(theme::ACCENT_HOVER())),
    }
}

#[track_caller]
pub fn action_button<F>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    on_click: F,
) -> AnyElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let label: SharedString = label.into();
    kit_button(id, kind)
        .label(label.clone())
        .accessibility_label(label)
        .tab_stop(true)
        .on_click(on_click)
        .into_any_element()
}

#[track_caller]
pub fn filter_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    let typography = theme::typography();
    div()
        .id(id)
        .role(gpui_kit::accesskit::Role::Button)
        .aria_label(label.clone())
        .tab_index(0)
        .focus_visible(|style| style.border_color(gpui::rgb(theme::ACCENT_HOVER())))
        .h(px((typography.control_height() - 4.0).max(24.0)))
        .flex()
        .items_center()
        .gap_1()
        .px_3()
        .rounded_md()
        .bg(gpui::rgb(if active {
            theme::SELECTED()
        } else {
            theme::SURFACE()
        }))
        .border_1()
        .border_color(gpui::rgb(if active {
            theme::ACCENT()
        } else {
            theme::BORDER_SOFT()
        }))
        .text_size(px(typography.button()))
        .font_semibold()
        .cursor_pointer()
        .hover(|style| {
            style.bg(gpui::rgb(if active {
                theme::SELECTED()
            } else {
                theme::SURFACE_HI()
            }))
        })
        .on_click(on_click)
        .child(
            div()
                .text_color(gpui::rgb(if active { theme::TEXT() } else { theme::MUTED() }))
                .text_size(px(typography.button()))
                .font_semibold()
                .child(label),
        )
        // Selected segments carry the accent surface plus an explicit mark,
        // so selection never relies on a subtle grey difference alone.
        .when(active, |this| {
            this.child(
                div()
                    .text_color(gpui::rgb(theme::ACCENT_HOVER()))
                    .text_size(px(typography.button()))
                    .child("✓"),
            )
        })
        .into_any_element()
}

/// Shared square icon button using [`kit_button`] height, border and tooltip.
#[track_caller]
pub fn kit_icon_button(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    kind: ButtonKind,
) -> KitButton {
    let label: SharedString = label.into();
    let size = theme::typography().control_height();
    kit_button(id, kind)
        .w(px(size))
        .h(px(size))
        .px_0()
        .flex_shrink_0()
        .icon(icon)
        .accessibility_label(label.clone())
        .tooltip(label)
}

/// Shared boolean switch over the official `gpui_kit::component::switch::Switch`
/// with accent color and accessibility label.
#[track_caller]
pub fn kit_switch<F>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    on_change: F,
) -> AnyElement
where
    F: Fn(&bool, &mut Window, &mut App) + 'static,
{
    gpui_kit::component::switch::Switch::new(id)
        .accessibility_label(label.into())
        .checked(checked)
        .color(gpui::rgb(theme::ACCENT()))
        .on_change(on_change)
        .into_any_element()
}

/// A boolean switch: a thin wrapper over the kit `Switch`.
///
/// The handler receives the requested value, so the owner writes it and
/// notifies; no second click binding is layered on top of the control.
#[track_caller]
pub fn switch<F>(id: impl Into<ElementId>, checked: bool, on_change: F) -> AnyElement
where
    F: Fn(&bool, &mut Window, &mut App) + 'static,
{
    gpui_kit::component::switch::Switch::new(id)
        .checked(checked)
        .color(gpui::rgb(theme::ACCENT()))
        .on_change(on_change)
        .into_any_element()
}

#[track_caller]
pub fn key_value(label: impl Into<SharedString>, value: impl Into<SharedString>) -> impl IntoElement {
    let label = label.into();
    div()
        .id(label.clone())
        .w_full()
        .flex()
        .flex_row()
        .items_start()
        .justify_between()
        .gap_4()
        .py_2()
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(styled_text(label, TextKind::Small, theme::MUTED(), false).id("key-value-label"))
        .child(styled_text(value, TextKind::Small, theme::TEXT(), true).id("key-value-value"))
}

#[track_caller]
pub fn empty_state(
    icon: impl Into<SharedString>,
    title_text: impl Into<SharedString>,
    body_text: impl Into<SharedString>,
    action: Option<AnyElement>,
) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .min_h(px(160.0))
        .py_6()
        .px_4()
        .rounded_md()
        .bg(gpui::rgb(theme::SURFACE()))
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(
            div()
                .w(px(44.0))
                .h(px(44.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(gpui::rgb(theme::SURFACE_ACTIVE()))
                .text_color(gpui::rgb(theme::ACCENT()))
                .text_xl()
                .child(icon.into()),
        )
        .child(div().text_center().child(styled_text(title_text, TextKind::H2, theme::TEXT(), true).id("empty-state-title")))
        .child(div().max_w(px(460.0)).text_center().child(muted(body_text).id("empty-state-body")))
        .when_some(action, |this, action| this.child(action))
}

#[track_caller]
pub fn loading_state(text: impl Into<SharedString>) -> Div {
    div()
        .w_full()
        .flex_1()
        .min_h(px(160.0))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .py_6()
        .px_4()
        .child(
            Spinner::new()
                .large()
                .color(gpui::rgb(theme::ACCENT()).into()),
        )
        .child(div().text_center().child(muted(text).id("loading-state-text")))
}

#[track_caller]
pub fn error_state(
    title_text: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    retry: Option<AnyElement>,
) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .p_4()
        .rounded_md()
        .bg(gpui::rgb(theme::RED_SOFT()))
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(styled_text(title_text, TextKind::H2, theme::RED(), true).id("error-state-title"))
        .child(styled_text(detail, TextKind::Small, theme::TEXT(), false).id("error-state-detail"))
        .when_some(retry, |this, retry| this.child(retry))
}

#[track_caller]
pub fn info_banner(text: impl Into<SharedString>, tone: Tone) -> Div {
    let (bg, fg) = tone.colors();
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(gpui::rgb(bg))
        .border_1()
        .border_color(gpui::rgb(fg))
        .child(styled_text(text, TextKind::Small, fg, true).id("info-banner-text"))
}

#[derive(Clone, Debug)]
pub struct ConfirmState {
    pub title: String,
    pub body: String,
    pub confirm_label: String,
    pub success_toast: String,
}

#[track_caller]
pub fn confirm_modal<C, X, M>(
    state: &ConfirmState,
    on_cancel: C,
    on_confirm: X,
    on_backdrop: M,
) -> AnyElement
where
    C: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    X: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    M: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    div()
        .id("confirm-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        // Keep the card inside narrow windows instead of a fixed 480 DIP.
        .px_4()
        .bg(gpui::rgba(theme::MODAL_BACKDROP()))
        .occlude()
        .on_click(on_backdrop)
        .child(
            div()
                .id("confirm-card")
                .w_full()
                .max_w(px(480.0))
                .flex()
                .flex_col()
                .gap_3()
                .p_5()
                .rounded_md()
                .bg(gpui::rgb(theme::SURFACE_HI()))
                .border_1()
                .border_color(gpui::rgb(theme::BORDER()))
                .occlude()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(styled_text(state.title.clone(), TextKind::H2, theme::TEXT(), true).id("confirm-title"))
                .child(
                    div().id("confirm-body-scroll").max_h(px(240.)).overflow_y_scroll()
                        .child(muted(state.body.clone()).id("confirm-body"))
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(action_button(
                            "modal-cancel",
                            "取消",
                            ButtonKind::Secondary,
                            on_cancel,
                        ))
                        .child(action_button(
                            "modal-confirm",
                            state.confirm_label.clone(),
                            ButtonKind::Primary,
                            on_confirm,
                        )),
                ),
        )
        .into_any_element()
}

#[derive(Clone, Debug)]
pub struct ToastState {
    pub message: String,
    pub tone: Tone,
}

/// How long a transient toast stays before it closes itself.
///
/// Success is the lightest acknowledgement, information and warnings need a
/// little longer, and an error stays long enough to be read or copied.
#[allow(dead_code)]
pub fn toast_timeout(tone: Tone) -> std::time::Duration {
    use std::time::Duration;
    match tone {
        Tone::Green => Duration::from_secs(2),
        Tone::Gold => Duration::from_secs(5),
        Tone::Red => Duration::from_secs(8),
        Tone::Blue | Tone::Neutral | Tone::Accent => {
            Duration::from_secs(3)
        }
    }
}

/// Legacy custom toast banner; runtime notifications are rendered by
/// `gpui_kit::component::notification::NotificationList`.
#[allow(dead_code)]
#[track_caller]
pub fn toast<C>(state: &ToastState, on_close: C) -> AnyElement
where
    C: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let (bg, fg) = state.tone.colors();
    div()
        .absolute()
        .bottom_5()
        .right_5()
        // Anchor both sides so the toast can shrink in narrow windows; the
        // auto left margin keeps it pinned right until the 460 DIP cap.
        .left_5()
        .ml_auto()
        .max_w(px(460.0))
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(gpui::rgb(bg))
        .border_1()
        .border_color(gpui::rgb(fg))
        .text_color(gpui::rgb(theme::TEXT()))
        .child(dot(fg, 8.0))
        .child(styled_text(
            state.message.clone(),
            TextKind::Small,
            theme::TEXT(),
            true,
        ))
        .child(action_button(
            "toast-close",
            "关闭",
            ButtonKind::Ghost,
            on_close,
        ))
        .into_any_element()
}

#[cfg(test)]
mod toast_timing_tests {
    use super::{toast_timeout, Tone};
    use std::time::Duration;

    #[test]
    fn transient_durations_follow_the_shared_ladder() {
        assert_eq!(toast_timeout(Tone::Green), Duration::from_secs(2));
        assert_eq!(toast_timeout(Tone::Blue), Duration::from_secs(3));
        assert_eq!(toast_timeout(Tone::Neutral), Duration::from_secs(3));
        assert_eq!(toast_timeout(Tone::Gold), Duration::from_secs(5));
        assert_eq!(toast_timeout(Tone::Red), Duration::from_secs(8));
    }
}

