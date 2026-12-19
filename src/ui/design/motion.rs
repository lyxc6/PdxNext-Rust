//! Shared motion system for the PdxNext shell and pages.
//!
//! The shell owns this module; pages only declare intent ("fade and slide in",
//! "expand", "content changed") and never build their own animation loops.
//! Everything rides on GPUI's element animation:
//!
//! * Frames are requested only while an animated element is mounted, so
//!   leaving a page stops its animation with no timer to cancel.
//! * Animations are keyed by a stable [`MotionSlot`] identity. A new content
//!   key interrupts the running animation and starts from the value that is
//!   currently on screen, so reversing mid-flight never jumps.
//! * Reduced motion is resolved once per call from the user setting and
//!   [`gpui::App::reduce_motion`] (the Windows animation setting).
//!
//! Durations are the shared ladder in milliseconds: 0 / 80 / 120 / 160 /
//! 200 / 280 / 350. Offsets are DIP. Opacity is 0..=1.

use std::cell::Cell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::*;

// The official GPUI motion primitives stay available from this one import
// point. Pages with a `Window` use `Presence` for mount/unmount presence and
// `MotionReveal` for measured height reveals; `MotionSlot` covers the rest.
#[allow(unused_imports)]
pub use gpui_kit::base::motion::{
    MotionReveal, MotionStatus, Presence, PresencePhase, PresenceSample, ReducedMotion, Stagger,
    Timing, Transition,
};

/// The canonical duration ladder in milliseconds.
pub const DURATION_LADDER_MS: [u64; 7] = [0, 80, 120, 160, 200, 280, 350];

/// Semantic duration presets mapped onto [`DURATION_LADDER_MS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MotionPreset {
    /// 0 ms: no transition.
    Instant,
    /// 80 ms: press, toggle and other direct feedback.
    Micro,
    /// 120 ms: hover, focus and image reveal.
    Quick,
    /// 160 ms: standard content and sidebar transition.
    Standard,
    /// 200 ms: page-level or overlay emphasis.
    Emphasized,
    /// 280 ms: large surface expansion.
    Slow,
    /// 350 ms: the longest allowed transition.
    Deliberate,
}

impl MotionPreset {
    /// Duration in milliseconds.
    pub fn duration_ms(self) -> u64 {
        DURATION_LADDER_MS[self as usize]
    }

    /// Duration as a [`Duration`].
    pub fn duration(self) -> Duration {
        Duration::from_millis(self.duration_ms())
    }
}

/// Easing curves available to motion specs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Easing {
    Linear,
    EaseIn,
    #[default]
    EaseOut,
    EaseInOut,
}

impl Easing {
    /// Map a linear 0..=1 progress through this curve.
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::EaseIn => t * t,
            Self::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            Self::EaseInOut => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    let x = -2.0 * t + 2.0;
                    1.0 - x * x / 2.0
                }
            }
        }
    }
}

/// The persisted interface motion preference (`settings.ui_motion`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MotionMode {
    /// Follow the Windows animation setting.
    #[default]
    FollowWindows,
    /// Always animate.
    Full,
    /// Keep essential feedback (opacity) but drop movement.
    Reduced,
    /// Complete every transition immediately.
    Off,
}

impl MotionMode {
    /// Parse the persisted value; unknown values follow Windows.
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "full" => Self::Full,
            "reduced" => Self::Reduced,
            "off" => Self::Off,
            _ => Self::FollowWindows,
        }
    }

    /// The persisted key for this mode.
    pub fn key(self) -> &'static str {
        match self {
            Self::FollowWindows => "system",
            Self::Full => "full",
            Self::Reduced => "reduced",
            Self::Off => "off",
        }
    }
}

/// How a transition should run after preferences are applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MotionResolution {
    /// Full duration, easing, offset, scale, colour and size.
    Animate,
    /// Opacity and colour only, capped at [`MotionPreset::Micro`].
    Essential,
    /// Jump straight to the end state.
    Snap,
}

/// Resolve the user setting together with GPUI's reduced-motion flag.
///
/// `app_reduce_motion` is `cx.reduce_motion() || settings.reduced_motion`.
/// `full` deliberately overrides it: the user asked for motion explicitly.
/// `reduced` keeps a short fade even when Windows animations are on. When
/// Windows asks for reduced motion, `system` degrades to the same short fade.
pub fn resolution(ui_motion: &str, app_reduce_motion: bool) -> MotionResolution {
    match MotionMode::parse(ui_motion) {
        MotionMode::Off => MotionResolution::Snap,
        MotionMode::Reduced => MotionResolution::Essential,
        MotionMode::Full => MotionResolution::Animate,
        MotionMode::FollowWindows => {
            if app_reduce_motion {
                MotionResolution::Essential
            } else {
                MotionResolution::Animate
            }
        }
    }
}

/// A declarative transition: duration, easing, delay and the properties it
/// interpolates. Build one from a preset and override only what the intent
/// needs.
#[derive(Clone, Copy, Debug)]
pub struct MotionSpec {
    /// Transition duration.
    pub duration: Duration,
    /// Easing curve.
    pub easing: Easing,
    /// Delay before the transition starts.
    pub delay: Duration,
    /// Opacity from/to.
    pub opacity: (f32, f32),
    /// Vertical/horizontal offset from/to in DIP.
    pub offset: ((f32, f32), (f32, f32)),
    /// Scale from/to.
    pub scale: (f32, f32),
    /// Optional colour from/to as `0xRRGGBB` tokens.
    pub color: Option<(u32, u32)>,
    /// Optional size from/to in DIP.
    pub size: Option<(f32, f32)>,
}

impl MotionSpec {
    /// A plain fade using the preset duration.
    pub fn preset(preset: MotionPreset) -> Self {
        Self {
            duration: preset.duration(),
            easing: Easing::EaseOut,
            delay: Duration::ZERO,
            opacity: (0.0, 1.0),
            offset: ((0.0, 0.0), (0.0, 0.0)),
            scale: (1.0, 1.0),
            color: None,
            size: None,
        }
    }

    /// A fade with a duration outside the ladder (for example 140 ms).
    pub fn custom(duration: Duration) -> Self {
        Self::preset(MotionPreset::Instant).duration(duration)
    }

    /// A fade plus a vertical slide, the common "content arrived" intent.
    ///
    /// `offset_y` is the starting offset in DIP; the content settles at 0.
    pub fn fade_slide(offset_y: f32) -> Self {
        Self::preset(MotionPreset::Standard)
            .easing(Easing::EaseInOut)
            .offset((0.0, offset_y), (0.0, 0.0))
            .opacity(0.0, 1.0)
    }

    /// Replace the duration.
    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    /// Replace the easing curve.
    pub fn easing(mut self, easing: Easing) -> Self {
        self.easing = easing;
        self
    }

    /// Replace the delay.
    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    /// Set the opacity range.
    pub fn opacity(mut self, from: f32, to: f32) -> Self {
        self.opacity = (from, to);
        self
    }

    /// Set the offset range in DIP.
    pub fn offset(mut self, from: (f32, f32), to: (f32, f32)) -> Self {
        self.offset = (from, to);
        self
    }

    /// Set the scale range.
    pub fn scale(mut self, from: f32, to: f32) -> Self {
        self.scale = (from, to);
        self
    }

    /// Set the colour range as `0xRRGGBB` tokens.
    pub fn color(mut self, from: u32, to: u32) -> Self {
        self.color = Some((from, to));
        self
    }

    /// Set the size range in DIP.
    pub fn size(mut self, from: f32, to: f32) -> Self {
        self.size = Some((from, to));
        self
    }

    /// Apply the resolution rules and return the concrete transition.
    pub fn resolve(self, resolution: MotionResolution) -> ResolvedMotion {
        match resolution {
            MotionResolution::Animate => ResolvedMotion::from(self),
            MotionResolution::Essential => ResolvedMotion::from(
                MotionSpec {
                    duration: self.duration.min(MotionPreset::Micro.duration()),
                    delay: Duration::ZERO,
                    easing: self.easing,
                    opacity: self.opacity,
                    offset: ((0.0, 0.0), (0.0, 0.0)),
                    scale: (1.0, 1.0),
                    color: self.color,
                    size: None,
                },
            ),
            MotionResolution::Snap => ResolvedMotion::from(MotionSpec {
                duration: Duration::ZERO,
                delay: Duration::ZERO,
                ..self
            }),
        }
    }
}

/// A concrete transition with the preference already applied.
///
/// All property getters take the raw animation delta (0..=1) and return the
/// interpolated value.
#[derive(Clone, Copy, Debug)]
pub struct ResolvedMotion {
    duration: Duration,
    delay: Duration,
    easing: Easing,
    opacity: (f32, f32),
    offset: ((f32, f32), (f32, f32)),
    scale: (f32, f32),
    color: Option<(u32, u32)>,
    size: Option<(f32, f32)>,
}

impl From<MotionSpec> for ResolvedMotion {
    fn from(spec: MotionSpec) -> Self {
        Self {
            duration: spec.duration,
            delay: spec.delay,
            easing: spec.easing,
            opacity: spec.opacity,
            offset: spec.offset,
            scale: spec.scale,
            color: spec.color,
            size: spec.size,
        }
    }
}

impl ResolvedMotion {
    /// Whether the transition completes without any frames.
    pub fn is_static(&self) -> bool {
        self.duration.is_zero()
    }

    /// Total time including the delay.
    pub fn total(&self) -> Duration {
        self.delay + self.duration
    }

    /// Eased 0..=1 progress for the raw animation delta, honouring the delay.
    pub fn progress(&self, raw: f32) -> f32 {
        if self.is_static() {
            return 1.0;
        }
        let raw = raw.clamp(0.0, 1.0);
        let total = self.total().as_secs_f32();
        let delay = self.delay.as_secs_f32();
        let duration = self.duration.as_secs_f32();
        let local = ((raw * total - delay) / duration).clamp(0.0, 1.0);
        self.easing.apply(local)
    }

    /// Interpolated opacity.
    pub fn opacity(&self, raw: f32) -> f32 {
        lerp(self.opacity.0, self.opacity.1, self.progress(raw))
    }

    /// Interpolated offset in DIP.
    pub fn offset(&self, raw: f32) -> (f32, f32) {
        let t = self.progress(raw);
        (
            lerp(self.offset.0 .0, self.offset.1 .0, t),
            lerp(self.offset.0 .1, self.offset.1 .1, t),
        )
    }

    /// Interpolated vertical offset in DIP.
    pub fn offset_y(&self, raw: f32) -> f32 {
        self.offset(raw).1
    }

    /// Interpolated scale.
    pub fn scale(&self, raw: f32) -> f32 {
        lerp(self.scale.0, self.scale.1, self.progress(raw))
    }

    /// Interpolated colour as `0xRRGGBB`, if configured.
    pub fn color(&self, raw: f32) -> Option<u32> {
        self.color
            .map(|(from, to)| lerp_color(from, to, self.progress(raw)))
    }

    /// Interpolated size in DIP, if configured.
    pub fn size(&self, raw: f32) -> Option<f32> {
        self.size.map(|(from, to)| lerp(from, to, self.progress(raw)))
    }
}

fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

fn lerp_color(from: u32, to: u32, t: f32) -> u32 {
    let channel = |shift: u32| {
        let a = ((from >> shift) & 0xff) as f32;
        let b = ((to >> shift) & 0xff) as f32;
        (lerp(a, b, t).round() as u32).min(0xff) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// A stable animation slot owned by a page or shared component.
///
/// Keep one slot per animated target in the view state. Call
/// [`MotionSlot::advance`] during render with a key derived from the content
/// and the target value. Identical keys reuse the running animation; a changed
/// key or target starts a new generation from the currently painted value.
#[derive(Clone, Debug)]
pub struct MotionSlot {
    name: &'static str,
    key: u64,
    epoch: u64,
    from: f32,
    target: f32,
    painted: Rc<Cell<f32>>,
}

impl MotionSlot {
    /// A new slot. The first [`MotionSlot::advance`] animates in from 0.
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            key: 0,
            epoch: 0,
            from: 0.0,
            target: 0.0,
            painted: Rc::new(Cell::new(0.0)),
        }
    }

    /// Hash a slot name and any content snapshot into a stable key.
    ///
    /// Use the values that identify the rendered content (status, text,
    /// selected id) plus the visibility flag for enter/exit motion.
    pub fn key(slot: &'static str, content: impl Hash) -> u64 {
        let mut hasher = DefaultHasher::new();
        slot.hash(&mut hasher);
        content.hash(&mut hasher);
        hasher.finish()
    }

    /// Advance to `key`, targeting `target` (1.0 = shown, 0.0 = hidden).
    ///
    /// Returns a run whose id is stable until the next real change, so a
    /// repeated render with the same key and target does not replay.
    pub fn advance(&mut self, key: u64, target: f32) -> MotionRun {
        let target = target.clamp(0.0, 1.0);
        if key != self.key || (target - self.target).abs() > f32::EPSILON {
            if self.epoch > 0 {
                self.from = self.painted.get();
            }
            self.key = key;
            self.target = target;
            self.epoch = self.epoch.wrapping_add(1);
        }
        MotionRun {
            id: (self.name, self.epoch),
            from: self.from,
            target: self.target,
            painted: self.painted.clone(),
        }
    }

    /// The generation currently displayed; useful for tests.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// The last painted progress; useful for tests and interruption checks.
    pub fn painted(&self) -> f32 {
        self.painted.get()
    }
}

/// One generation of a [`MotionSlot`], consumed by [`MotionRun::animate`].
#[derive(Clone, Debug)]
pub struct MotionRun {
    id: (&'static str, u64),
    from: f32,
    target: f32,
    painted: Rc<Cell<f32>>,
}

impl MotionRun {
    /// The stable element id: slot name plus generation.
    pub fn id(&self) -> (&'static str, u64) {
        self.id
    }

    /// The value the run started from.
    pub fn from(&self) -> f32 {
        self.from
    }

    /// The value the run is heading to.
    pub fn target(&self) -> f32 {
        self.target
    }

    /// Interpolated slot value at eased progress `t`.
    pub fn value(&self, t: f32) -> f32 {
        lerp(self.from, self.target, t)
    }

    /// Wrap `content` in this run's animation.
    ///
    /// `animator` receives the content and the eased slot value. The run is
    /// keyed by [`MotionRun::id`], so a new generation interrupts the old one
    /// from the value currently on screen. If the resolved transition is
    /// static (motion off) the content is returned at its end state without
    /// scheduling a frame. The animation stops as soon as the element leaves
    /// the tree, which is what "leaving the page stops the frames" means.
    pub fn animate<T>(
        self,
        spec: MotionSpec,
        resolution: MotionResolution,
        content: T,
        animator: impl Fn(T, f32) -> T + 'static,
    ) -> AnyElement
    where
        T: IntoElement + 'static,
    {
        let resolved = spec.resolve(resolution);
        if resolved.is_static() {
            self.painted.set(self.target);
            return animator(content, self.target).into_any_element();
        }
        let from = self.from;
        let target = self.target;
        let painted = self.painted;
        content
            .with_animation(
                self.id,
                // Linear here: the delay and the semantic easing are applied
                // inside `resolved.progress`, which needs the raw timeline.
                Animation::new(resolved.total()).with_easing(|t| t),
                move |this, raw| {
                    let t = resolved.progress(raw);
                    let value = lerp(from, target, t);
                    painted.set(value);
                    animator(this, value)
                },
            )
            .into_any_element()
    }
}

/// Keeps a collapsible child mounted until its exit transition finishes.
///
/// One per menu, drawer, detail panel or notification group, owned by the
/// view state. Call [`Collapsible::update`] during render with the desired
/// open state:
/// - the child stays mounted while exiting, so the close animation plays
///   instead of the content vanishing on the same frame;
/// - [`CollapseFrame::interactive`] is false during exit, so a half-closed
///   panel cannot be clicked;
/// - reversing mid-flight continues from the currently painted value;
/// - [`CollapseFrame::generation`] changes on every reversal, so element ids
///   and callbacks from an older generation cannot delete newer content.
#[derive(Clone, Debug)]
pub struct Collapsible {
    name: &'static str,
    open: bool,
    started: Option<Instant>,
    from: f32,
    content_key: u64,
    generation: u64,
}

/// What to mount for one frame of a [`Collapsible`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CollapseFrame {
    /// Mount the child while true: open, or still exiting.
    pub mounted: bool,
    /// Progress, 0.0 closed .. 1.0 open.
    pub value: f32,
    /// Input allowed: only when fully open.
    pub interactive: bool,
    /// Changes on every open/close reversal.
    pub generation: u64,
}

impl Collapsible {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            open: false,
            started: None,
            from: 0.0,
            content_key: 0,
            generation: 0,
        }
    }

    /// Advance using the current clock.
    pub fn update(
        &mut self,
        open: bool,
        content_key: impl Hash,
        spec: MotionSpec,
        resolution: MotionResolution,
    ) -> CollapseFrame {
        self.update_at(Instant::now(), open, content_key, spec, resolution)
    }

    /// [`Collapsible::update`] with an explicit clock, for tests.
    pub fn update_at(
        &mut self,
        now: Instant,
        open: bool,
        content_key: impl Hash,
        spec: MotionSpec,
        resolution: MotionResolution,
    ) -> CollapseFrame {
        let resolved = spec.resolve(resolution);
        let mut hasher = DefaultHasher::new();
        self.name.hash(&mut hasher);
        content_key.hash(&mut hasher);
        let key = hasher.finish();
        let painted = self.current(now, &resolved);
        // A real state change (open/close) or new content while open starts a
        // new generation from whatever is painted right now.
        if open != self.open || (open && key != self.content_key) {
            self.open = open;
            self.from = painted;
            self.started = Some(now);
            self.content_key = key;
            self.generation = self.generation.wrapping_add(1);
        }
        let value = self.current(now, &resolved);
        let settled = if self.open { value >= 1.0 } else { value <= 0.0 };
        CollapseFrame {
            mounted: self.open || !settled,
            value,
            interactive: self.open && value >= 1.0,
            generation: self.generation,
        }
    }

    /// Current generation, for element ids and stale-callback checks.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn current(&self, now: Instant, resolved: &ResolvedMotion) -> f32 {
        let target = if self.open { 1.0 } else { 0.0 };
        let Some(started) = self.started else {
            return target;
        };
        if resolved.is_static() {
            return target;
        }
        let total = resolved.total().as_secs_f32();
        let raw = if total <= 0.0 {
            1.0
        } else {
            (now.saturating_duration_since(started).as_secs_f32() / total).clamp(0.0, 1.0)
        };
        let eased = resolved.progress(raw);
        self.from + (target - self.from) * eased
    }
}

#[cfg(test)]
mod tests {
    // Import only the motion items: a glob of the parent would also bring in
    // GPUI's `test` attribute macro and make `#[test]` recurse.
    use super::{
        resolution, Collapsible, Duration, Easing, Instant, MotionPreset, MotionResolution,
        MotionSlot, MotionSpec, DURATION_LADDER_MS,
    };

    #[test]
    fn ladder_is_canonical() {
        let ms: Vec<u64> = [
            MotionPreset::Instant,
            MotionPreset::Micro,
            MotionPreset::Quick,
            MotionPreset::Standard,
            MotionPreset::Emphasized,
            MotionPreset::Slow,
            MotionPreset::Deliberate,
        ]
        .iter()
        .map(|preset| preset.duration_ms())
        .collect();
        assert_eq!(ms, DURATION_LADDER_MS);
    }

    #[test]
    fn easing_endpoints_are_stable() {
        for easing in [
            Easing::Linear,
            Easing::EaseIn,
            Easing::EaseOut,
            Easing::EaseInOut,
        ] {
            assert_eq!(easing.apply(0.0), 0.0);
            assert_eq!(easing.apply(1.0), 1.0);
        }
    }

    #[test]
    fn delay_holds_the_start_value() {
        let motion = MotionSpec::preset(MotionPreset::Standard)
            .delay(Duration::from_millis(80))
            .resolve(MotionResolution::Animate);
        assert_eq!(motion.opacity(0.0), 0.0);
        // 80 ms of a 240 ms total is exactly the delay.
        assert_eq!(motion.opacity(80.0 / 240.0), 0.0);
        assert_eq!(motion.opacity(1.0), 1.0);
    }

    #[test]
    fn reduced_drops_movement_and_caps_duration() {
        let motion = MotionSpec::preset(MotionPreset::Slow)
            .offset((0.0, 12.0), (0.0, 0.0))
            .resolve(MotionResolution::Essential);
        assert_eq!(motion.offset_y(0.0), 0.0);
        assert!(motion.total() <= MotionPreset::Micro.duration());
    }

    #[test]
    fn off_snaps_to_the_end_state() {
        let motion = MotionSpec::fade_slide(4.0).resolve(MotionResolution::Snap);
        assert!(motion.is_static());
        assert_eq!(motion.opacity(0.0), 1.0);
        assert_eq!(motion.offset_y(0.0), 0.0);
    }

    #[test]
    fn system_mode_follows_windows_and_full_overrides() {
        assert_eq!(
            resolution("system", true),
            MotionResolution::Essential
        );
        assert_eq!(resolution("system", false), MotionResolution::Animate);
        assert_eq!(resolution("full", true), MotionResolution::Animate);
        assert_eq!(resolution("reduced", false), MotionResolution::Essential);
        assert_eq!(resolution("off", false), MotionResolution::Snap);
    }

    #[test]
    fn slot_does_not_restart_for_an_unchanged_key() {
        let mut slot = MotionSlot::new("status");
        let key = MotionSlot::key("status", "connected");
        let first = slot.advance(key, 1.0);
        let second = slot.advance(key, 1.0);
        assert_eq!(first.id(), second.id());
        assert_eq!(slot.epoch(), 1);
    }

    #[test]
    fn slot_interrupts_from_the_painted_value() {
        let mut slot = MotionSlot::new("status");
        let first = slot.advance(MotionSlot::key("status", "a"), 1.0);
        // Simulate a partially painted frame.
        first.painted.set(0.6);
        let second = slot.advance(MotionSlot::key("status", "b"), 1.0);
        assert_ne!(first.id(), second.id());
        assert_eq!(second.from(), 0.6);
        assert_eq!(second.value(0.0), 0.6);
    }

    #[test]
    fn slot_reverses_mid_flight_without_a_jump() {
        let mut slot = MotionSlot::new("panel");
        let open = slot.advance(MotionSlot::key("panel", true), 1.0);
        open.painted.set(0.4);
        let close = slot.advance(MotionSlot::key("panel", true), 0.0);
        assert_eq!(close.from(), 0.4);
        assert_eq!(close.target(), 0.0);
    }

    #[test]
    fn collapsible_keeps_content_mounted_until_the_exit_finishes() {
        let now = Instant::now();
        let spec = MotionSpec::preset(MotionPreset::Standard);
        let mut collapsible = Collapsible::new("menu");
        let opened =
            collapsible.update_at(now, true, "a", spec, MotionResolution::Animate);
        assert!(opened.mounted);
        let shown = collapsible.update_at(
            now + Duration::from_millis(200),
            true,
            "a",
            spec,
            MotionResolution::Animate,
        );
        assert!(shown.interactive);
        let closing = collapsible.update_at(
            now + Duration::from_millis(250),
            false,
            "a",
            spec,
            MotionResolution::Animate,
        );
        assert!(closing.mounted, "exit must stay mounted");
        assert!(!closing.interactive, "exit must not accept clicks");
        let mid = collapsible.update_at(
            now + Duration::from_millis(330),
            false,
            "a",
            spec,
            MotionResolution::Animate,
        );
        assert!(mid.mounted && mid.value > 0.0 && mid.value < 1.0, "{mid:?}");
        let done = collapsible.update_at(
            now + Duration::from_millis(500),
            false,
            "a",
            spec,
            MotionResolution::Animate,
        );
        assert!(!done.mounted);
    }

    #[test]
    fn collapsible_reversal_continues_from_the_painted_value() {
        let now = Instant::now();
        let spec = MotionSpec::preset(MotionPreset::Standard);
        let mut collapsible = Collapsible::new("drawer");
        collapsible.update_at(now, true, "a", spec, MotionResolution::Animate);
        collapsible.update_at(
            now + Duration::from_millis(1000),
            true,
            "a",
            spec,
            MotionResolution::Animate,
        );
        let closing = collapsible.update_at(
            now + Duration::from_millis(1080),
            false,
            "a",
            spec,
            MotionResolution::Animate,
        );
        let mid = collapsible.update_at(
            now + Duration::from_millis(1160),
            false,
            "a",
            spec,
            MotionResolution::Animate,
        );
        assert!(mid.value > 0.0 && mid.value < 1.0, "{mid:?}");
        let reversed = collapsible.update_at(
            now + Duration::from_millis(1160),
            true,
            "a",
            spec,
            MotionResolution::Animate,
        );
        assert_eq!(reversed.generation, closing.generation + 1);
        assert!((reversed.value - mid.value).abs() < 0.001, "{reversed:?}");
        assert!(!reversed.interactive);
    }

    #[test]
    fn collapsible_snap_unmounts_immediately() {
        let now = Instant::now();
        let spec = MotionSpec::preset(MotionPreset::Standard);
        let mut collapsible = Collapsible::new("toast");
        collapsible.update_at(now, true, "a", spec, MotionResolution::Snap);
        let closed = collapsible.update_at(
            now + Duration::from_millis(1),
            false,
            "a",
            spec,
            MotionResolution::Snap,
        );
        assert!(!closed.mounted);
        assert_eq!(closed.value, 0.0);
    }
}
