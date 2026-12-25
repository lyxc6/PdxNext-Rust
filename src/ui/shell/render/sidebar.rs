use super::super::AppView;
use super::super::prelude::*;
use gpui_kit::component::scroll::ScrollableElement as _;

#[cfg(test)]
#[path = "sidebar_tests.rs"]
mod sidebar_tests;

const NAV_ROW_HEIGHT: f32 = 36.0;
const NAV_ROW_GAP: f32 = 4.0;
const NAV_GROUP_GAP: f32 = 16.0;
const NAV_DIVIDER_HEIGHT: f32 = 1.0;
const NAV_DIVIDER_BOTTOM_GAP: f32 = 7.0;
const NAV_INDICATOR_HEIGHT: f32 = 16.0;

#[derive(Clone, Copy)]
struct NavRowPlacement {
    route: Route,
    group: u8,
    top: f32,
    height: f32,
}

const MAIN_NAV_ROUTES: [Route; 11] = [
    Route::Home,
    Route::Library,
    Route::Playsets,
    Route::ModLibrary,
    Route::Workshop,
    Route::Downloads,
    Route::Multiplayer,
    Route::ModStudio,
    Route::Dlc,
    Route::Saves,
    Route::Achievements,
];
const FOOTER_NAV_ROUTES: [Route; 2] = [Route::Diagnostics, Route::Settings];

fn nav_row_placements(routes: &[Route]) -> Vec<NavRowPlacement> {
    let mut placements = Vec::with_capacity(routes.len());
    let mut top = 0.0_f32;
    let mut previous_group = None;
    for &route in routes {
        let group = route_group(route);
        if let Some(previous) = previous_group {
            if previous == group {
                top += NAV_ROW_GAP;
            } else {
                // The group break already contains its own spacing around the
                // divider. The 4 DIP sibling gap must not be added on top.
                top += NAV_GROUP_GAP + NAV_DIVIDER_HEIGHT + NAV_DIVIDER_BOTTOM_GAP;
            }
        }
        placements.push(NavRowPlacement { route, group, top, height: NAV_ROW_HEIGHT });
        top += NAV_ROW_HEIGHT;
        previous_group = Some(group);
    }
    placements
}

fn route_is_footer(route: Route) -> bool {
    matches!(route, Route::Diagnostics | Route::Settings)
}

fn indicator_top_for_row(row_top: f32) -> f32 {
    row_top + (NAV_ROW_HEIGHT - NAV_INDICATOR_HEIGHT) * 0.5
}

fn indicator_animation_top(from: f32, target: f32, delta: f32) -> f32 {
    from + (target - from) * delta
}

/// Whether the width change is large enough to animate. Reduced motion and a
/// sub-pixel difference snap straight to the target.
fn sidebar_width_animates(reduced_motion: bool, target_width: f32, anim_from: f32) -> bool {
    !reduced_motion && (target_width - anim_from).abs() >= 0.5
}

/// Width painted at delta of the 160 ms sidebar animation. Starting from the
/// currently painted width keeps a mid-flight toggle reversible.
fn sidebar_animation_width(anim_from: f32, target_width: f32, delta: f32) -> f32 {
    anim_from + (target_width - anim_from) * delta
}

/// One-shot hover lift: a damped half-cycle peaking near 2 DIP, falling
/// back through zero with a tiny rebound and exactly zero at the end.
fn hover_bounce_offset(delta: f32) -> f32 {
    let taper = 1.0 - delta.clamp(0.0, 1.0);
    -(std::f32::consts::TAU * delta).sin() * taper * 2.6
}

/// Hover bookkeeping for one navigation row. The returned flag starts a new
/// bounce only when the pointer enters a different row, never on re-render.
fn sidebar_hover_transition(
    current: Option<Route>,
    route: Route,
    hovered: bool,
) -> (Option<Route>, bool) {
    if hovered {
        if current == Some(route) {
            (current, false)
        } else {
            (Some(route), true)
        }
    } else if current == Some(route) {
        (None, false)
    } else {
        (current, false)
    }
}

fn sidebar_indicator(
    visible: bool,
    from: f32,
    target: f32,
    epoch: u64,
    painted: Rc<Cell<f32>>,
    animate: bool,
) -> Option<AnyElement> {
    if !visible {
        return None;
    }
    let bar = div()
        .absolute()
        .left(px(0.0))
        .top(px(target))
        .w(px(2.0))
        .h(px(NAV_INDICATOR_HEIGHT))
        .rounded_full()
        .bg(gpui::rgb(theme::ACCENT()));
    Some(if animate && crate::settings::current_performance().sidebar_motion {
        bar.with_animation(
            ("sidebar-indicator", epoch as usize),
            crate::ui::motion::timed_animation(Duration::from_millis(160), true)
                .with_easing(gpui::ease_in_out),
            move |this, delta| {
                let y = indicator_animation_top(from, target, delta);
                painted.set(y);
                this.top(px(y))
            },
        )
        .into_any_element()
    } else {
        painted.set(target);
        bar.into_any_element()
    })
}

impl AppView {

    pub(super) fn render_nav_item(&self, route: Route, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let active = self.route == route
            || matches!(
                (route, self.route),
                (Route::Diagnostics, Route::Crash)
                    | (Route::Settings, Route::Accounts | Route::Mcp | Route::Updates)
            );
        let label = route_label(route, self.lang);
        let count = if route == Route::Downloads { self.active_download_count() } else { 0 };
        let label = if count > 0 { format!("{label} ({count})") } else { label.to_owned() };
        let nav_tip = format!(
            "{} · {}",
            if count > 0 { format!("{} ({count})", route_label(route, Lang::Zh)) } else { route_label(route, Lang::Zh).to_owned() },
            route_label(route, Lang::En),
        );
        let (ink, muted_ink) = self.home_ink();
        let color = if active { ink } else { muted_ink };
        let bg_color = if active {
            gpui::rgba((theme::ACCENT() << 8) | 0x24)
        } else {
            gpui::transparent_black().into()
        };
        let mut item = div()
            .id(("nav", route as usize))
            .role(gpui_kit::accesskit::Role::Button)
            .aria_label(nav_tip.clone())
            .accessibility_id(format!("nav.{}", route as usize))
            .tab_index(0)
            .w_full()
            .h(px(36.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .rounded(px(6.0))
            .bg(bg_color)
            .pl(px(8.0))
            .pr(px(8.0))
            .cursor_pointer()
            .hover(|style| style.bg(gpui::rgba((theme::ACCENT() << 8) | 0x14)))
            .active(|style| style.bg(gpui::rgb(theme::SURFACE_ACTIVE())))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let (next, bounce) = sidebar_hover_transition(this.sidebar_hover, route, *hovered);
                this.sidebar_hover = next;
                if bounce {
                    this.sidebar_hover_epoch = this.sidebar_hover_epoch.wrapping_add(1);
                }
                cx.notify();
            }))
            .focus_visible(|style| style.border_color(gpui::rgb(theme::ACCENT_HOVER())))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "enter" | "space" => this.goto(route, window, cx),
                    "down" | "up" => {
                        let len = ALL_NAV_ROUTES.len();
                        let current = ALL_NAV_ROUTES
                            .iter()
                            .position(|entry| *entry == route)
                            .unwrap_or(0);
                        let next = if event.keystroke.key == "down" {
                            (current + 1) % len
                        } else {
                            (current + len - 1) % len
                        };
                        this.goto(ALL_NAV_ROUTES[next], window, cx);
                    }
                    _ => {}
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.goto(route, window, cx)));
        if compact {
            item = item
                .tooltip_show_delay(Duration::from_millis(400))
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(nav_tip.clone()).build(window, cx)
                });
        }
        let glyph = if route == Route::Achievements { "\u{e734}" } else { route_icon(route) };
        let icon = div()
            .w(px(18.0))
            .h(px(18.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                Label::new(glyph)
                    .font_family("Segoe Fluent Icons")
                    .text_color(gpui::rgb(color))
                    .text_size(px(18.0)),
            );
        let (hover_resolution, hover_duration) = crate::settings::surface_motion(
            &self.settings,
            crate::settings::MotionSurface::Hover,
            self.prefs.reduced_motion || cx.reduce_motion(),
            380,
        );
        let icon = if self.sidebar_hover == Some(route)
            && hover_resolution == crate::ui::motion::MotionResolution::Animate
        {
            let epoch = self.sidebar_hover_epoch;
            icon.with_animation(
                ("nav-icon-bounce", epoch as usize),
                crate::ui::motion::timed_animation(hover_duration, true)
                    .with_easing(gpui::ease_out_quint()),
                move |this, delta| this.mt(px(hover_bounce_offset(delta))),
            )
            .into_any_element()
        } else {
            icon.into_any_element()
        };
        item = item.child(icon);
        if !compact {
            item = item.child(
                Label::new(label)
                    .font_family(self.typography.font_family.clone())
                    .text_color(gpui::rgb(color))
                    .text_size(px(14.0)),
            );
        }
        item.into_any_element()
    }


    /// 18 DIP three-line collapse control (32x32 DIP hit area) in the first
    /// row of the sidebar. It stays visible and clickable in both widths so an
    /// in-flight width animation can be reversed.
    pub(super) fn sidebar_hamburger(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let zh = if compact { "展开导航" } else { "收起导航" };
        let en = if compact { "Expand navigation" } else { "Collapse navigation" };
        let tip = format!("{zh} · {en}");
        let (line_color, _) = self.home_ink();
        let line = || {
            div()
                .w(px(16.0))
                .h(px(1.5))
                .rounded_full()
                .bg(gpui::rgb(line_color))
        };
        div()
            .id("sidebar-toggle")
            .role(gpui_kit::accesskit::Role::Button)
            .aria_label(tip.clone())
            .accessibility_id("sidebar.toggle")
            .tab_index(0)
            .w(px(32.0))
            .h(px(32.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(|style| style.bg(gpui::rgba((theme::SURFACE_HI() << 8) | 0x24)))
            .active(|style| style.bg(gpui::rgb(theme::SURFACE_ACTIVE())))
            .focus_visible(|style| style.border_color(gpui::rgb(theme::ACCENT_HOVER())))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.toggle_sidebar(cx);
                }
            }))
            .tooltip_show_delay(Duration::from_millis(400))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(3.5))
                    .child(line())
                    .child(line())
                    .child(line()),
            )
            .into_any_element()
    }


    fn render_nav_rows(
        &self,
        placements: &[NavRowPlacement],
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut nav = div().w_full().flex().flex_col();
        let mut painted_top = 0.0_f32;
        let mut painted_group = None;
        for placement in placements {
            let group_changed =
                painted_group.is_some_and(|group| group != placement.group);
            if group_changed {
                let leading = (placement.top
                    - painted_top
                    - NAV_DIVIDER_HEIGHT
                    - NAV_DIVIDER_BOTTOM_GAP)
                    .max(0.0);
                nav = nav
                    .child(div().h(px(leading)).w_full())
                    .child(
                        div()
                            .h(px(NAV_DIVIDER_HEIGHT))
                            .mx(px(8.0))
                            .mb(px(NAV_DIVIDER_BOTTOM_GAP))
                            .bg(gpui::rgb(theme::BORDER_SOFT())),
                    );
            } else if placement.top > painted_top {
                nav = nav.child(div().h(px(placement.top - painted_top)).w_full());
            }
            nav = nav.child(self.render_nav_item(placement.route, compact, cx));
            painted_top = placement.top + placement.height;
            painted_group = Some(placement.group);
        }
        nav
    }

    pub(super) fn sidebar_inner(&mut self, compact: bool, layout_width: f32, cx: &mut Context<Self>) -> AnyElement {

        let selected = ALL_NAV_ROUTES.iter().copied().find(|route| {
            *route == self.route
                || matches!(
                    (*route, self.route),
                    (Route::Diagnostics, Route::Crash)
                        | (Route::Settings, Route::Accounts | Route::Mcp | Route::Updates)
                )
        });
        let main_placements = nav_row_placements(&MAIN_NAV_ROUTES);
        let footer_placements = nav_row_placements(&FOOTER_NAV_ROUTES);
        let target_for = |placements: &[NavRowPlacement]| {
            selected
                .and_then(|route| placements.iter().find(|placement| placement.route == route))
                .map(|placement| indicator_top_for_row(placement.top))
        };
        let main_target = target_for(&main_placements);
        let footer_target = target_for(&footer_placements);
        let selected_in_footer = selected.is_some_and(route_is_footer);
        let indicator_target = main_target.or(footer_target).unwrap_or(0.0);
        if self.sidebar_indicator_route != selected {
            let previous_in_footer = self.sidebar_indicator_route.is_some_and(route_is_footer);
            self.sidebar_indicator_route = selected;
            self.sidebar_indicator_from = if previous_in_footer != selected_in_footer {
                indicator_target
            } else {
                self.sidebar_indicator_y.get()
            };
            self.sidebar_indicator_target = indicator_target;
            self.sidebar_indicator_epoch = self.sidebar_indicator_epoch.wrapping_add(1);
        }
        let motion = crate::ui::motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        );
        let animate = motion == crate::ui::motion::MotionResolution::Animate;
        let from = self.sidebar_indicator_from;
        let target = self.sidebar_indicator_target;
        let epoch = self.sidebar_indicator_epoch;
        let painted = self.sidebar_indicator_y.clone();
        let main_nav = div()
            .relative()
            .w_full()
            .child(self.render_nav_rows(&main_placements, compact, cx))
            .when_some(
                sidebar_indicator(
                    main_target.is_some(),
                    from,
                    target,
                    epoch,
                    painted.clone(),
                    animate,
                ),
                |this, indicator| this.child(indicator),
            );
        let footer_nav = div()
            .relative()
            .w_full()
            .child(self.render_nav_rows(&footer_placements, compact, cx))
            .when_some(
                sidebar_indicator(
                    footer_target.is_some(),
                    from,
                    target,
                    epoch,
                    painted,
                    animate,
                ),
                |this, indicator| this.child(indicator),
            );
        let collapse_row = div()
            .w_full()
            .h(px(NAV_ROW_HEIGHT))
            .flex()
            .items_center()
            // The 32 DIP hit area plus this 1 DIP offset centers its glyph at
            // x=25, the same axis as the 18 DIP navigation icons after the
            // sidebar's 8 DIP inset and each row's 8 DIP leading padding.
            .pl(px(1.0))
            .child(self.sidebar_hamburger(compact, cx));

        div()
            .w(px(layout_width))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(gpui::rgb(theme::SIDEBAR()))
            .border_r_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(8.0))
                    .pt(px(8.0))
                    .child(collapse_row),
            )
            .child(
                div()
                    .id("sidebar-nav")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px(px(8.0))
                    .pb(px(12.0))
                    .overflow_y_scrollbar()
                    .child(main_nav),
            )
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .px(px(8.0))
                    .pt(px(8.0))
                    .pb(px(12.0))
                    .child(
                        div()
                            .h(px(NAV_DIVIDER_HEIGHT))
                            .w_full()
                            .mb(px(8.0))
                            .bg(gpui::rgb(theme::BORDER_SOFT())),
                    )
                    .child(footer_nav),
            )
            .into_any_element()
    }




    pub(super) fn render_sidebar_v2(
        &mut self,
        collapsed: bool,
        anim_from: f32,
        epoch: u64,
        anim_width: Rc<Cell<f32>>,
        reduced_motion: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target_width = if collapsed { 56.0 } else { 192.0 };
        let inner = self.sidebar_inner(collapsed, target_width, cx);
        let outer = div()
            .h_full()
            .flex_shrink_0()
            .overflow_hidden()
            .bg(gpui::rgb(theme::SIDEBAR()))
            .border_r_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()));
        if !sidebar_width_animates(reduced_motion, target_width, anim_from)
            || !crate::settings::current_performance().sidebar_motion
        {
            anim_width.set(target_width);
            return outer.w(px(target_width)).child(inner).into_any_element();
        }
        let animation = crate::ui::motion::timed_animation(Duration::from_millis(160), true)
            .with_easing(gpui::ease_in_out);
        outer
            .w(px(anim_from))
            .child(inner)
            .with_animation(
                ("sidebar-width-anim", epoch as usize),
                animation,
                move |this, delta| {
                    let width = sidebar_animation_width(anim_from, target_width, delta);
                    anim_width.set(width);
                    this.w(px(width))
                },
            )
            .into_any_element()
    }


    pub(super) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let next = !self.sidebar_collapsed;
        self.set_sidebar_collapsed(next, cx);
    }
}
