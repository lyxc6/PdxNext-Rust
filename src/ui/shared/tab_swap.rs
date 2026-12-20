//! Content tabs that move horizontally in the direction of the selected index.
//!
//! The label strip stays the official `TabBar::underline`; this module owns
//! the selected page's horizontal transition, its direction and interruption.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::base::Tabs;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::motion::{Easing, MotionPreset, MotionResolution, MotionSpec, ResolvedMotion};

/// Horizontal travel for a content tab change, in DIP.
pub const TAB_SWAP_TRAVEL: f32 = 8.0;

/// The content transition for one horizontal tab strip.
///
/// Own this in the view state, one per strip. Call [`TabSwap::select`] from
/// the same handler that changes the selected index, then render the content
/// through [`TabSwap::render`]. A settled strip
/// starts from the travel distance in the target direction. An interrupted
/// strip starts at the position and opacity actually painted on the previous
/// frame, so a fast reversal never jumps. Only the selected page is mounted:
/// this runtime cannot remove controls inside an already-built element from
/// the window tab order, so a visual exit copy would leak keyboard focus and
/// duplicate business controls.
#[derive(Clone, Debug)]
pub struct TabSwap {
    state: Rc<RefCell<TabSwapState>>,
    painted_opacity: Rc<Cell<f32>>,
    painted_offset: Rc<Cell<f32>>,
}

/// The incoming layer's pose actually painted on the previous frame.
#[derive(Clone, Copy, Debug)]
struct PaintedPose {
    opacity: f32,
    offset: f32,
}

#[derive(Clone, Copy, Debug)]
struct TabSwapState {
    selected: usize,
    previous: usize,
    epoch: u64,
    from_opacity: f32,
    from_offset: f32,
    direction: f32,
}

impl TabSwap {
    pub fn new() -> Self {
        Self {
            state: Rc::new(RefCell::new(TabSwapState {
                selected: 0,
                previous: 0,
                epoch: 0,
                from_opacity: 1.0,
                from_offset: 0.0,
                direction: 1.0,
            })),
            painted_opacity: Rc::new(Cell::new(1.0)),
            painted_offset: Rc::new(Cell::new(0.0)),
        }
    }

    /// Seed the transition for a selection change and return its generation.
    ///
    /// Selecting the current index is a no-op. Direction is derived from the
    /// selected index rather than trusted from the caller. A settled strip
    /// starts from `travel * direction`; an interrupted one resumes from its
    /// own last painted opacity and position. Only the selected page is
    /// mounted, so no retired controls remain in the focus tree.
    pub fn select(&self, selected: usize, _direction: f32) -> u64 {
        let mut state = self.state.borrow_mut();
        if selected == state.selected {
            return state.epoch;
        }
        let direction = if selected > state.selected { 1.0 } else { -1.0 };
        let in_flight = state.epoch > 0;
        let incoming = PaintedPose {
            opacity: self.painted_opacity.get().clamp(0.0, 1.0),
            offset: self.painted_offset.get(),
        };
        state.previous = state.selected;
        state.selected = selected;
        state.direction = direction;
        if in_flight {
            // A single painted pose cannot preserve a returning page's old
            // pose independently. Resuming the visible page is continuous
            // for fast reversal and a third target; the target never travels
            // opposite its index direction.
            state.from_opacity = incoming.opacity;
            state.from_offset = incoming.offset;
        } else {
            state.from_opacity = 0.0;
            state.from_offset = TAB_SWAP_TRAVEL * direction;
        }
        self.painted_opacity.set(state.from_opacity);
        self.painted_offset.set(state.from_offset);
        state.epoch = state.epoch.wrapping_add(1);
        state.epoch
    }

    /// Reseed an externally changed selection. Same-index sync is a no-op and
    /// never restarts or cancels the running transition. A different index
    /// comes from outside this strip and paints its settled end pose directly.
    pub fn sync(&self, selected: usize) {
        let mut state = self.state.borrow_mut();
        if selected != state.selected {
            state.previous = selected;
            state.selected = selected;
            state.from_opacity = 1.0;
            state.from_offset = 0.0;
            self.painted_opacity.set(1.0);
            self.painted_offset.set(0.0);
            state.previous = state.selected;
            state.epoch = 0;
        }
    }

    pub fn epoch(&self) -> u64 {
        self.state.borrow().epoch
    }

    /// Index that was selected before the current transition.
    pub fn previous(&self) -> usize {
        self.state.borrow().previous
    }

    /// Opacity painted by the latest frame, retained for interruption checks.
    pub fn painted(&self) -> f32 {
        self.painted_opacity.get()
    }

    /// Horizontal position painted by the latest frame, in DIP.
    pub fn painted_offset(&self) -> f32 {
        self.painted_offset.get()
    }

    fn settle(&self) {
        let mut state = self.state.borrow_mut();
        state.previous = state.selected;
        state.epoch = 0;
        state.from_opacity = 1.0;
        state.from_offset = 0.0;
        self.painted_opacity.set(1.0);
        self.painted_offset.set(0.0);
    }

    /// Record one rendered frame. Shared by the mounted animation closure and
    /// the frame-level unit checks, so interruption uses exactly what was last
    /// painted. The final frame retires the epoch and removes the animation.
    fn paint_frame(&self, epoch: u64, raw: f32, resolved: ResolvedMotion) {
        {
            let state = self.state.borrow();
            if state.epoch != epoch {
                return;
            }
        }
        let opacity = resolved.opacity(raw);
        let offset = resolved.offset(raw).0;
        self.painted_opacity.set(opacity);
        self.painted_offset.set(offset);
        if raw >= 1.0 || resolved.total().is_zero() {
            let mut state = self.state.borrow_mut();
            if state.epoch == epoch {
                state.epoch = 0;
                state.previous = state.selected;
                state.from_opacity = 1.0;
                state.from_offset = 0.0;
            }
        }
    }

    /// Render the selected content with the pending horizontal transition.
    ///
    /// Normal motion uses 8 DIP travel plus fade; reduced motion uses only the
    /// short fade; motion off paints the end state and clears the epoch so a
    /// later re-enable cannot replay it. The animation is mounted only while
    /// its element is drawn, so leaving the page stops requesting frames.
    /// Render the selected content in its transition layer.
    ///
    /// The retired page is not mounted. Mounting it would put off-screen
    /// controls into the window tab order and repeat page interactions.
    pub fn render<T>(
        &self,
        id: &'static str,
        resolution: MotionResolution,
        content: T,
    ) -> AnyElement
    where
        T: IntoElement + 'static,
    {
        let state = *self.state.borrow();
        if state.epoch == 0 {
            return content.into_any_element();
        }
        let resolved = swap_spec(state.from_opacity, state.from_offset).resolve(resolution);
        if resolved.is_static() {
            self.settle();
            return content.into_any_element();
        }
        let tracker = self.clone();
        let epoch = state.epoch;
        let essential = resolution == MotionResolution::Essential;
        let new_content: AnyElement = content.into_any_element();
        let layer = new_content
            .with_animation(
                (id, epoch.wrapping_mul(4)),
                gpui::Animation::new(resolved.total()).with_easing(|t| t),
                move |content: AnyElement, raw| {
                    tracker.paint_frame(epoch, raw, resolved);
                    div()
                        .relative()
                        .opacity(resolved.opacity(raw))
                        .when(!essential, |layer| layer.left(px(resolved.offset(raw).0)))
                        .child(content)
                        .into_any_element()
                },
            );
        div()
            .relative()
            .w_full()
            .overflow_hidden()
            .child(layer)
            .into_any_element()
    }
    /// Drop a pending transition without replaying it, used when leaving a route.
    pub fn finish(&self) {
        self.settle();
    }

    /// The source index for the transition currently on screen.
    pub fn source(&self) -> usize {
        self.state.borrow().previous
    }

    /// The target index for the transition currently on screen.
    pub fn target(&self) -> usize {
        self.state.borrow().selected
    }

    /// Whether a transition still needs frames for the current resolution.
    pub fn is_active(&self, resolution: MotionResolution) -> bool {
        if self.epoch() == 0 {
            return false;
        }
        let state = *self.state.borrow();
        !swap_spec(state.from_opacity, state.from_offset).resolve(resolution).is_static()
    }
}

impl Default for TabSwap {
    fn default() -> Self {
        Self::new()
    }
}

fn swap_spec(from_opacity: f32, from_offset: f32) -> MotionSpec {
    MotionSpec::preset(MotionPreset::Quick)
        .easing(Easing::EaseInOut)
        .opacity(from_opacity, 1.0)
        .offset((from_offset, 0.0), (0.0, 0.0))
}

struct RevealState {
    scroll: ScrollHandle,
    last: Rc<Cell<usize>>,
    rendered_selected: Rc<Cell<usize>>,
}

#[derive(IntoElement)]
struct RevealingTabBar {
    id: ElementId,
    labels: Vec<SharedString>,
    selected_index: usize,
    on_select: Rc<dyn Fn(&usize, &mut Window, &mut App) + 'static>,
}

impl RenderOnce for RevealingTabBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let selected = self.selected_index;
        let (scroll, last, rendered_selected) = {
            let state = window.use_keyed_state(self.id.clone(), cx, |_, _| RevealState {
                scroll: ScrollHandle::new(),
                last: Rc::new(Cell::new(selected)),
                rendered_selected: Rc::new(Cell::new(selected)),
            });
            let state = state.read(cx);
            (state.scroll.clone(), state.last.clone(), state.rendered_selected.clone())
        };
        if rendered_selected.get() != selected {
            rendered_selected.set(selected);
            last.set(selected);
        }
        let count = self.labels.len();
        let key_scroll = scroll.clone();
        let key_last = last.clone();
        let click_last = last.clone();
        let click_rendered = rendered_selected.clone();
        let on_select = self.on_select.clone();
        let bar = TabBar::new(self.id.clone())
            .underline()
            .track_scroll(&scroll)
            .selected_index(selected)
            .children(self.labels.into_iter().map(|label| Tab::new().label(label)))
            .on_click(move |index, window, cx| {
                click_last.set(*index);
                click_rendered.set(*index);
                on_select(index, window, cx);
            });
        // Capture runs before the official Tab handler moves focus. Selecting
        // the same target here reveals it without consuming the key, so the
        // component still owns roving focus and activation exactly once.
        let roving = Tabs::new(format!("{}-roving", self.id)).child(bar);
        // The official base Tabs owns arrow/Home/End focus movement and
        // Enter/Space activation. Only reveal the destination on key-down;
        // this never consumes the key or registers a second activation path.
        div().capture_key_down(move |event: &KeyDownEvent, _, _| {
            if event.keystroke.modifiers.modified() || count == 0 {
                return;
            }
            let current = key_last.get().min(count - 1);
            let target = match event.keystroke.key.as_str() {
                "right" => (current + 1) % count,
                "left" => (current + count - 1) % count,
                "home" => 0,
                "end" => count - 1,
                _ => return,
            };
            key_last.set(target);
            key_scroll.scroll_to_item(target);
        })
        .child(roving)
    }
}

/// The shared underline tab strip. The component `TabBar` draws labels and
/// indicator; the official base `Tabs` list owns roving focus and activation.
/// Arrow, Home and End also reveal the incoming focus target; click reveal
/// remains the component's own.
pub fn tab_bar(
    id: impl Into<ElementId>,
    labels: impl IntoIterator<Item = SharedString>,
    selected_index: usize,
    on_select: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> AnyElement {
    RevealingTabBar {
        id: id.into(),
        labels: labels.into_iter().collect(),
        selected_index,
        on_select: Rc::new(on_select),
    }
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::motion;

    fn resolution(ui_motion: &str, app_reduced: bool) -> MotionResolution {
        motion::resolution(ui_motion, app_reduced)
    }

    fn spec(swap: &TabSwap) -> MotionSpec {
        let state = *swap.state.borrow();
        swap_spec(state.from_opacity, state.from_offset)
    }

    fn frame(swap: &TabSwap, raw: f32) -> (f32, f32) {
        let epoch = swap.epoch();
        let resolved = spec(swap).resolve(MotionResolution::Animate);
        swap.paint_frame(epoch, raw, resolved);
        (swap.painted(), swap.painted_offset())
    }

    #[::core::prelude::v1::test]
    fn direction_follows_the_selected_index() {
        let mut swap = TabSwap::new();
        swap.sync(0);
        swap.select(2, 1.0);
        assert!(frame(&swap, 0.0).1 > 0.0);
        let mut back = TabSwap::new();
        back.sync(2);
        back.select(1, -1.0);
        assert!(frame(&back, 0.0).1 < 0.0);
        assert_eq!(swap.epoch(), 1);
        assert_eq!(back.epoch(), 1, "the first selection starts epoch one");
    }

    #[::core::prelude::v1::test]
    fn direction_is_derived_from_the_selected_index() {
        let mut down = TabSwap::new();
        down.sync(2);
        down.select(1, 1.0);
        assert!(frame(&down, 0.0).1 < 0.0, "caller direction cannot invert index order");
        let mut up = TabSwap::new();
        up.sync(1);
        up.select(4, -1.0);
        assert!(frame(&up, 0.0).1 > 0.0);
    }

    #[::core::prelude::v1::test]
    fn same_index_select_and_sync_do_not_restart_or_clear_a_transition() {
        let mut swap = TabSwap::new();
        swap.sync(1);
        let epoch = swap.select(2, 1.0);
        let painted = frame(&swap, 0.35);
        assert_eq!(swap.select(2, -1.0), epoch);
        swap.sync(2);
        assert_eq!(swap.epoch(), epoch);
        assert_eq!((swap.painted(), swap.painted_offset()), painted);
        swap.sync(0);
        assert_eq!(swap.epoch(), 0, "an external selection change settles without replay");
        assert_eq!(swap.target(), 0);
        assert_eq!(swap.source(), 0);
    }

    #[::core::prelude::v1::test]
    fn settled_selection_enters_from_the_target_side_without_a_retired_layer() {
        let mut swap = TabSwap::new();
        let epoch = swap.select(3, -1.0);
        let resolved = spec(&swap).resolve(MotionResolution::Animate);
        assert_eq!((resolved.opacity(0.0), resolved.offset(0.0).0), (0.0, TAB_SWAP_TRAVEL));
        let mounted = swap.render(
            "tabs-under-test",
            MotionResolution::Animate,
            div().child("current page"),
        );
        let _ = mounted;
        assert_eq!(swap.epoch(), epoch);
        let _ = frame(&swap, 1.0);
        assert_eq!(swap.epoch(), 0);
        assert_eq!((swap.painted(), swap.painted_offset()), (1.0, 0.0));
    }

    #[::core::prelude::v1::test]
    fn third_selection_replaces_the_run_without_queueing_or_jumping() {
        let mut swap = TabSwap::new();
        swap.select(1, 1.0);
        let (before_opacity, before_offset) = frame(&swap, 0.4);
        let epoch = swap.select(2, 1.0);
        let (after_opacity, after_offset) = frame(&swap, 0.0);
        assert_eq!((after_opacity, after_offset), (before_opacity, before_offset));
        let (incoming, incoming_x) = frame(&swap, 0.3);
        let painted = (swap.painted(), swap.painted_offset());
        assert_eq!(painted, (incoming, incoming_x));
        let third = swap.select(0, -1.0);
        assert_eq!(third, epoch.wrapping_add(1));
        assert_eq!((swap.painted(), swap.painted_offset()), painted);
        assert_eq!(swap.source(), 2);
        assert_eq!(swap.target(), 0);
        let next = frame(&swap, 0.0);
        assert_eq!(next, painted, "the third selection starts on the painted pose");
        let _ = frame(&swap, 1.0);
        assert_eq!(swap.epoch(), 0, "only the latest run remains; it finishes once");
    }

    #[::core::prelude::v1::test]
    fn stale_frame_callbacks_cannot_overwrite_a_newer_run() {
        let mut swap = TabSwap::new();
        swap.select(1, 1.0);
        let old_epoch = swap.epoch();
        swap.select(2, 1.0);
        let resolved = spec(&swap).resolve(MotionResolution::Animate);
        swap.paint_frame(old_epoch, 0.9, resolved);
        assert_eq!(swap.epoch(), 2, "the newer run is still active");
        assert_eq!((swap.painted(), swap.painted_offset()), (0.0, TAB_SWAP_TRAVEL));
    }

    #[::core::prelude::v1::test]
    fn rapid_reversal_keeps_the_previous_frame_position_and_opacity() {
        for raw in [0.0_f32, 0.1, 0.25, 0.4, 0.6, 0.75, 0.9, 0.99] {
            for (first, reverse) in [(1usize, -1.0_f32), (2usize, 1.0_f32)] {
                let mut swap = TabSwap::new();
                swap.select(first, 1.0);
                let (before_opacity, before_offset) = frame(&swap, raw);
                let epoch = swap.select(if first == 1 { 2 } else { 1 }, reverse);
                assert_eq!(swap.epoch(), epoch);
                let (after_opacity, after_offset) = frame(&swap, 0.0);
                assert!((after_opacity - before_opacity).abs() < 1e-6, "raw={raw} opacity jumped");
                assert!((after_offset - before_offset).abs() < 1e-6, "raw={raw} position jumped");
                let epoch_before_sync = swap.epoch();
                swap.sync(if first == 1 { 2 } else { 1 });
                assert_eq!(swap.epoch(), epoch_before_sync, "same-index sync must not reset");
                let (after_sync_opacity, after_sync_offset) = frame(&swap, 0.25);
                assert!((after_sync_opacity - before_opacity).abs() <= 1.0 + 1e-6);
                assert!((after_sync_offset - before_offset).abs() <= TAB_SWAP_TRAVEL + 1e-6);
                assert_ne!(swap.epoch(), 0);
            }
        }
    }

    #[::core::prelude::v1::test]
    fn every_sample_reaches_rest_once_after_animation_ends() {
        for raw in [0.0_f32, 0.1, 0.25, 0.4, 0.6, 0.75, 0.9, 0.99, 1.0] {
            let mut swap = TabSwap::new();
            swap.select(2, 0.0);
            let _ = frame(&swap, raw);
            assert_eq!(swap.epoch() == 0, raw == 1.0, "raw={raw}");
        }
    }

    #[::core::prelude::v1::test]
    fn reversal_moves_from_the_painted_position_toward_zero() {
        let mut swap = TabSwap::new();
        swap.select(1, 1.0);
        let (o40, x40) = frame(&swap, 0.4);
        assert!(x40 > 0.0 && x40 < TAB_SWAP_TRAVEL && o40 > 0.0 && o40 < 1.0);
        swap.select(2, -1.0);
        let (o0, x0) = frame(&swap, 0.0);
        let (_, xmid) = frame(&swap, 0.3);
        let (o1, x1) = frame(&swap, 1.0);
        assert_eq!((o0, x0), (o40, x40));
        assert!(xmid.abs() < x40.abs() && xmid > 0.0, "continues toward zero: {xmid}");
        assert_eq!(x1, 0.0);
        assert_eq!(o1, 1.0);
        assert_eq!(swap.epoch(), 0, "the final frame releases the animation");
    }

    #[::core::prelude::v1::test]
    fn reduced_motion_is_a_short_fade_without_travel() {
        let mut swap = TabSwap::new();
        swap.select(1, 1.0);
        assert_eq!(resolution("reduced", false), MotionResolution::Essential);
        let resolved = spec(&swap).resolve(MotionResolution::Essential);
        assert_eq!(resolved.offset(0.0), (0.0, 0.0));
        assert_eq!(resolved.offset(0.5), (0.0, 0.0));
        assert_eq!(resolved.opacity(0.0), 0.0);
        assert_eq!(resolved.opacity(1.0), 1.0);
        assert!(resolved.total() <= std::time::Duration::from_millis(80));
        let epoch = swap.epoch();
        swap.paint_frame(epoch, 0.5, resolved);
        assert_eq!(swap.painted_offset(), 0.0);
        swap.paint_frame(epoch, 1.0, resolved);
        assert_eq!(swap.epoch(), 0);
        assert_eq!(resolution("full", true), MotionResolution::Animate);
    }

    #[::core::prelude::v1::test]
    fn motion_off_clears_the_epoch_and_cannot_replay_when_reenabled() {
        let mut swap = TabSwap::new();
        swap.select(3, 1.0);
        assert_eq!(resolution("off", false), MotionResolution::Snap);
        let resolved = spec(&swap).resolve(MotionResolution::Snap);
        assert!(resolved.is_static());
        let _ = swap.render("tab-swap", MotionResolution::Snap, div().child("body"));
        assert_eq!(swap.painted(), 1.0);
        assert_eq!(swap.epoch(), 0);
        assert_eq!(swap.painted_offset(), 0.0);
        let _ = swap.render("tab-swap", MotionResolution::Animate, div().child("body"));
        assert_eq!(swap.epoch(), 0, "re-enabling motion must not replay the cleared run");
        assert_eq!(swap.painted(), 1.0);
    }

    #[::core::prelude::v1::test]
    fn system_follows_windows_and_full_overrides_it() {
        assert_eq!(resolution("system", true), MotionResolution::Essential);
        assert_eq!(resolution("full", true), MotionResolution::Animate);
        assert_eq!(resolution("off", true), MotionResolution::Snap);
    }
}
