//! Reusable GPUI building blocks shared by all PdxNext pages.

use gpui_kit::base::StyledExt as _;
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::label::Label;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::theme;

pub use tab_swap::{tab_bar, TabSwap, TAB_SWAP_TRAVEL};
mod tab_swap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    pub fn toggled(self) -> Self {
        match self {
            Self::Zh => Self::En,
            Self::En => Self::Zh,
        }
    }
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
    Teal,
    Blue,
    Green,
    Red,
    Purple,
}

impl Tone {
    pub fn colors(self) -> (u32, u32) {
        match self {
            Self::Neutral => (theme::SURFACE_ACTIVE(), theme::MUTED()),
            Self::Accent => (theme::ACCENT_SOFT(), theme::ACCENT()),
            Self::Gold => (theme::GOLD_SOFT(), theme::GOLD()),
            Self::Teal => (theme::TEAL_SOFT(), theme::TEAL()),
            Self::Blue => (theme::BLUE_SOFT(), theme::BLUE()),
            Self::Green => (theme::GREEN_SOFT(), theme::GREEN()),
            Self::Red => (theme::RED_SOFT(), theme::RED()),
            Self::Purple => (theme::PURPLE_SOFT(), theme::PURPLE()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKind {
    Display,
    H1,
    H2,
    H3,
    Body,
    Small,
    Tiny,
    Kicker,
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
        TextKind::H1 => label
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
        TextKind::Kicker => label.text_size(px(typography.helper())),
    };
    if semibold {
        label.font_semibold()
    } else {
        label
    }
}

#[track_caller]
pub fn title(value: impl Into<SharedString>) -> Label {
    styled_text(value, TextKind::Display, theme::TEXT(), true)
}

#[track_caller]
pub fn heading(value: impl Into<SharedString>) -> Label {
    styled_text(value, TextKind::H2, theme::TEXT(), true)
}

#[track_caller]
pub fn subheading(value: impl Into<SharedString>) -> Label {
    styled_text(value, TextKind::H3, theme::TEXT(), true)
}

#[track_caller]
pub fn body(value: impl Into<SharedString>) -> Label {
    styled_text(value, TextKind::Body, theme::TEXT(), false)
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

#[track_caller]
pub fn kicker(value: impl Into<SharedString>) -> Label {
    styled_text(value, TextKind::Kicker, theme::ACCENT(), true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeTone {
    Neutral,
    Accent,
    Gold,
    Teal,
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
            Tone::Teal => Self::Teal,
            Tone::Blue => Self::Blue,
            Tone::Green => Self::Green,
            Tone::Red => Self::Red,
            Tone::Purple => Self::Purple,
        }
    }
}

impl BadgeTone {
    pub fn colors(self) -> (u32, u32) {
        match self {
            Self::Neutral => (theme::SURFACE_ACTIVE(), theme::MUTED()),
            Self::Accent => (theme::ACCENT_SOFT(), theme::ACCENT()),
            Self::Gold => (theme::GOLD_SOFT(), theme::GOLD()),
            Self::Teal => (theme::TEAL_SOFT(), theme::TEAL()),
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

pub fn flat_card() -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .p_4()
        .rounded_lg()
        .bg(gpui::rgb(theme::SURFACE()))
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
}

pub fn section_header(
    k: impl Into<SharedString>,
    h: impl Into<SharedString>,
    sub: impl Into<SharedString>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(kicker(k))
        .child(heading(h))
        .child(muted(sub))
}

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

impl ButtonKind {
    /// (background, foreground, border, hover). Hover is a distinct surface
    /// from the border so every kind stays legible in both themes instead of
    /// collapsing into one grey.
    fn style(self) -> (u32, u32, u32, u32) {
        match self {
            Self::Primary => (theme::ACCENT(), theme::TEXT(), theme::ACCENT(), theme::ACCENT_HOVER()),
            Self::Secondary => (
                theme::SURFACE_HI(),
                theme::TEXT(),
                theme::BORDER(),
                theme::SURFACE_ACTIVE(),
            ),
            Self::Ghost => (theme::SURFACE(), theme::MUTED(), theme::SURFACE(), theme::SURFACE_HI()),
            Self::Danger => (theme::RED_SOFT(), theme::RED(), theme::RED(), theme::RED()),
            Self::SoftAccent => (
                theme::ACCENT_SOFT(),
                theme::ACCENT(),
                theme::ACCENT_SOFT(),
                theme::SELECTED(),
            ),
        }
    }
}

pub fn action_button<F>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    on_click: F,
) -> AnyElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let (bg, fg, border, hover) = kind.style();
    let typography = theme::typography();
    let label: SharedString = label.into();
    let aria = label.clone();
    let access = format!("button.{aria}");
    div()
        .id(id)
        .role(gpui_kit::accesskit::Role::Button)
        .aria_label(aria)
        .accessibility_id(access)
        .flex()
        .items_center()
        .justify_center()
        .h(px(typography.control_height()))
        .px_3()
        .rounded_md()
        .bg(gpui::rgb(bg))
        .border_1()
        .border_color(gpui::rgb(border))
        .text_color(gpui::rgb(fg))
        .text_size(px(typography.button()))
        .font_semibold()
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(|style| style.border_color(gpui::rgb(theme::ACCENT_HOVER())))
        .hover(|style| style.bg(gpui::rgb(hover)))
        .active(|style| style.bg(gpui::rgb(hover)).opacity(0.88))
        .on_click(on_click)
        .child(
            Label::new(label)
                .text_color(gpui::rgb(fg))
                .text_size(px(typography.button()))
                .font_semibold(),
        )
        .into_any_element()
}

pub fn disabled_button(label: impl Into<SharedString>, kind: ButtonKind) -> AnyElement {
    let (bg, fg, border, _) = kind.style();
    let typography = theme::typography();
    let label: SharedString = label.into();
    div()
        .flex()
        .items_center()
        .justify_center()
        .h(px(typography.control_height()))
        .px_3()
        .rounded_md()
        .bg(gpui::rgb(bg))
        .border_1()
        .border_color(gpui::rgb(border))
        .text_color(gpui::rgb(fg))
        .text_size(px(typography.button()))
        .font_semibold()
        .opacity(0.52)
        .child(
            Label::new(label)
                .text_color(gpui::rgb(fg))
                .text_size(px(typography.button()))
                .font_semibold(),
        )
        .into_any_element()
}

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
            Label::new(label)
                .text_color(gpui::rgb(if active { theme::TEXT() } else { theme::MUTED() }))
                .text_size(px(typography.button()))
                .font_semibold(),
        )
        // Selected segments carry the accent surface plus an explicit mark,
        // so selection never relies on a subtle grey difference alone.
        .when(active, |this| {
            this.child(
                Label::new("✓")
                    .text_color(gpui::rgb(theme::ACCENT_HOVER()))
                    .text_size(px(typography.button())),
            )
        })
        .into_any_element()
}

/// A boolean switch: a thin wrapper over the kit `Switch`.
///
/// The handler receives the requested value, so the owner writes it and
/// notifies; no second click binding is layered on top of the control.
pub fn switch<F>(id: impl Into<ElementId>, checked: bool, on_change: F) -> AnyElement
where
    F: Fn(&bool, &mut Window, &mut App) + 'static,
{
    gpui_kit::component::switch::Switch::new(id)
        .checked(checked)
        .on_change(on_change)
        .into_any_element()
}

/// A text tab: only the label plus a two pixel underline marks the current
/// page. Used by the settings and diagnostics pages.
pub fn text_tab<F>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    on_click: F,
) -> AnyElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let label: SharedString = label.into();
    let typography = theme::typography();
    div()
        .id(id)
        .role(gpui_kit::accesskit::Role::Button)
        .aria_label(label.clone())
        .h(px(typography.control_height() + 6.0))
        .px_3()
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(|style| style.text_color(gpui::rgb(theme::ACCENT_HOVER())))
        .hover(|style| style.text_color(gpui::rgb(theme::TEXT())))
        .on_click(on_click)
        .child(
            Label::new(label)
                .text_color(gpui::rgb(if active { theme::TEXT() } else { theme::MUTED() }))
                .text_size(px(typography.button())),
        )
        .child(
            div()
                .mt(px(6.0))
                .h(px(2.0))
                .w_full()
                .rounded_full()
                .bg(if active {
                    gpui::rgb(theme::ACCENT())
                } else {
                    gpui::rgba(0x00000000)
                }),
        )
        .into_any_element()
}

/// A tooltip for any element.
pub fn tooltip(text: impl Into<SharedString>) -> impl IntoElement {
    let text: SharedString = text.into();
    div()
        .absolute()
        .top(px(4.0))
        .left_0()
        .px_2()
        .py_1()
        .rounded_md()
        .bg(gpui::rgba(0x16171cf2))
        .border_1()
        .border_color(gpui::rgba(0xffffff1f))
        .child(
            Label::new(text)
                .text_color(gpui::rgb(theme::TEXT()))
                .text_size(px(theme::typography().helper())),
        )
}

pub fn stat_card(
    k: impl Into<SharedString>,
    value: impl Into<SharedString>,
    note: impl Into<SharedString>,
    tone: Tone,
) -> Div {
    let (soft, fg) = tone.colors();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .flex_1()
        .min_w(px(150.0))
        .p_4()
        .rounded_lg()
        .bg(gpui::rgb(theme::SURFACE()))
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(styled_text(k, TextKind::Tiny, theme::MUTED(), true))
                .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(gpui::rgb(fg))),
        )
        .child(styled_text(value, TextKind::H1, theme::TEXT(), true))
        .child(
            div()
                .px_2()
                .py_1()
                .rounded_md()
                .bg(gpui::rgb(soft))
                .text_color(gpui::rgb(fg))
                .text_xs()
                .child(note.into()),
        )
}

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
        .child(styled_text(label, TextKind::Small, theme::MUTED(), false))
        .child(styled_text(value, TextKind::Small, theme::TEXT(), true))
}

pub fn progress_bar(fraction: f32, color: u32) -> Div {
    let width = fraction.clamp(0.0, 1.0) * 200.0;
    div()
        .w_full()
        .h(px(8.0))
        .rounded_full()
        .bg(gpui::rgb(theme::SURFACE_ACTIVE()))
        .child(
            div()
                .w(px(width))
                .h(px(8.0))
                .rounded_full()
                .bg(gpui::rgb(color)),
        )
}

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
        .py_10()
        .px_6()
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
        .child(styled_text(title_text, TextKind::H2, theme::TEXT(), true))
        .child(div().max_w(px(460.0)).text_center().child(muted(body_text)))
        .when_some(action, |this, action| this.child(action))
}

pub fn loading_state(text: impl Into<SharedString>) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .py_10()
        .rounded_md()
        .bg(gpui::rgb(theme::SURFACE()))
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(
            div()
                .w(px(22.0))
                .h(px(22.0))
                .rounded_full()
                .border_2()
                .border_color(gpui::rgb(theme::ACCENT())),
        )
        .child(muted(text))
}

pub fn error_state(
    title_text: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    retry: Option<AnyElement>,
) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded_md()
        .bg(gpui::rgb(theme::RED_SOFT()))
        .border_1()
        .border_color(gpui::rgb(theme::RED()))
        .child(styled_text(title_text, TextKind::H2, theme::RED(), true))
        .child(styled_text(detail, TextKind::Small, theme::TEXT(), false))
        .when_some(retry, |this, retry| this.child(retry))
}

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
        .child(styled_text(text, TextKind::Small, fg, true))
}

#[derive(Clone, Debug)]
pub struct ConfirmState {
    pub title: String,
    pub body: String,
    pub confirm_label: String,
    pub success_toast: String,
}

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
        .bg(gpui::rgba(0x05080DCC))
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
                .child(styled_text(state.title.clone(), TextKind::H2, theme::TEXT(), true))
                .child(muted(state.body.clone()))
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
pub fn toast_timeout(tone: Tone) -> std::time::Duration {
    use std::time::Duration;
    match tone {
        Tone::Green => Duration::from_secs(2),
        Tone::Gold => Duration::from_secs(5),
        Tone::Red => Duration::from_secs(8),
        Tone::Blue | Tone::Teal | Tone::Purple | Tone::Neutral | Tone::Accent => {
            Duration::from_secs(3)
        }
    }
}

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

pub fn form_field(
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    hint: impl Into<SharedString>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .flex_1()
        .min_w(px(180.0))
        .child(styled_text(label, TextKind::Tiny, theme::MUTED(), true))
        .child(
            div()
                .w_full()
                .min_h(px(38.0))
                .px_3()
                .py_2()
                .rounded_md()
                .bg(gpui::rgb(theme::BG()))
                .border_1()
                .border_color(gpui::rgb(theme::BORDER()))
                .text_color(gpui::rgb(theme::TEXT()))
                .text_sm()
                .child(value.into()),
        )
        .child(styled_text(hint, TextKind::Tiny, theme::MUTED(), false))
}

pub fn table_header(columns: Vec<(SharedString, f32)>) -> Div {
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER()))
        .children(columns.into_iter().map(|(label, width)| {
            div().w(px(width)).flex_shrink_0().child(styled_text(
                label,
                TextKind::Tiny,
                theme::MUTED(),
                true,
            ))
        }))
}

pub fn pending_row(
    index: usize,
    title_text: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    status_text: impl Into<SharedString>,
    tone: Tone,
) -> Div {
    let (soft, fg) = tone.colors();
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap_4()
        .px_4()
        .py_4()
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(
            div()
                .w(px(42.0))
                .h(px(42.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .bg(gpui::rgb(soft))
                .text_color(gpui::rgb(fg))
                .font_semibold()
                .child(format!("{:02}", index + 1)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(styled_text(title_text, TextKind::Body, theme::TEXT(), true))
                .child(styled_text(detail, TextKind::Tiny, theme::MUTED(), false)),
        )
        .child(badge(status_text, tone.into()))
}

pub fn pending_rows_panel(rows: Vec<(&'static str, &'static str, &'static str, Tone)>) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .rounded_lg()
        .bg(gpui::rgb(theme::SURFACE()))
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .overflow_hidden()
        .children(rows.into_iter().enumerate().map(
            |(index, (title_text, detail, status_text, tone))| {
                pending_row(index, title_text, detail, status_text, tone)
            },
        ))
}

