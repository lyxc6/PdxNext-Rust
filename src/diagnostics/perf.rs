//! Runtime performance sampling for the diagnostics page and the optional
//! performance overlay.
//!
//! Frames are only recorded when the UI actually draws one. Nothing in this
//! module schedules a frame, so an idle window is reported as idle instead of
//! being kept awake just to measure FPS.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Frames kept for percentiles. At 240 FPS this still covers the five-second
/// window, and at 60 FPS it covers twenty seconds.
pub const FRAME_CAPACITY: usize = 1_200;

/// Recent image events kept for the cache hit rate and decode average.
const IMAGE_EVENT_CAPACITY: usize = 256;

/// Two observations closer together than this belong to the same drawn frame.
/// It makes a second call site harmless instead of doubling the FPS.
const MIN_FRAME_GAP: Duration = Duration::from_millis(1);

/// A typical gap above this is a one-off redraw, not an animation. Treating it
/// as idle keeps a self-refreshing status line from reporting "1 FPS" when
/// nothing is actually moving.
const IDLE_INTERVAL_MS: f64 = 250.0;

/// How often the performance view refreshes its numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SampleInterval {
    Half,
    #[default]
    One,
    Two,
    Five,
}

impl SampleInterval {
    pub const ALL: [SampleInterval; 4] = [
        SampleInterval::Half,
        SampleInterval::One,
        SampleInterval::Two,
        SampleInterval::Five,
    ];

    pub fn duration(self) -> Duration {
        match self {
            SampleInterval::Half => Duration::from_millis(500),
            SampleInterval::One => Duration::from_secs(1),
            SampleInterval::Two => Duration::from_secs(2),
            SampleInterval::Five => Duration::from_secs(5),
        }
    }

    /// Language-neutral label. The page adds the localized unit.
    pub fn label(self) -> &'static str {
        match self {
            SampleInterval::Half => "0.5",
            SampleInterval::One => "1",
            SampleInterval::Two => "2",
            SampleInterval::Five => "5",
        }
    }

    pub fn index(self) -> usize {
        match self {
            SampleInterval::Half => 0,
            SampleInterval::One => 1,
            SampleInterval::Two => 2,
            SampleInterval::Five => 3,
        }
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL[index.min(Self::ALL.len() - 1)]
    }
}

/// Whether the window drew anything recently. An idle window has no FPS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Activity {
    #[default]
    Idle,
    Active,
}

impl Activity {
    pub fn is_idle(self) -> bool {
        self == Activity::Idle
    }
}

/// One window's worth of frame statistics.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameSummary {
    pub activity: Activity,
    pub fps: Option<f64>,
    pub p95_ms: Option<f64>,
    pub p99_ms: Option<f64>,
    pub max_ms: Option<f64>,
    /// Intervals above twice the median interval, the frames the eye notices.
    pub jank: u64,
    /// Frames inside the window.
    pub frames: usize,
}

/// Bounded history of drawn frames. Pure so it can be tested without the
/// global recorder.
#[derive(Debug)]
pub struct FrameHistory {
    stamps: VecDeque<Instant>,
    capacity: usize,
}

impl FrameHistory {
    pub fn new(capacity: usize) -> Self {
        Self {
            stamps: VecDeque::new(),
            capacity: capacity.max(2),
        }
    }

    pub fn record(&mut self, at: Instant) {
        if let Some(last) = self.stamps.back() {
            if at <= *last || at.saturating_duration_since(*last) < MIN_FRAME_GAP {
                return;
            }
        }
        if self.stamps.len() == self.capacity {
            self.stamps.pop_front();
        }
        self.stamps.push_back(at);
    }

    pub fn len(&self) -> usize {
        self.stamps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.stamps.is_empty()
    }

    pub fn clear(&mut self) {
        self.stamps.clear();
    }

    /// Summarizes the frames inside `window` ending at `now`.
    ///
    /// A frame just before the window is kept as the starting point of the
    /// first interval, so the first in-window frame still has a duration.
    pub fn summary(&self, now: Instant, window: Duration) -> FrameSummary {
        let window = window.max(Duration::from_millis(500));
        let Some(newest) = self.stamps.back().copied() else {
            return FrameSummary::default();
        };
        // No frame for a full second (or the whole window at longer
        // intervals) means the UI is idle, not running at zero FPS.
        let idle_after = window.max(Duration::from_secs(1));
        if now.saturating_duration_since(newest) > idle_after {
            return FrameSummary::default();
        }
        let start = now.checked_sub(window).unwrap_or(now);
        let in_window = self
            .stamps
            .iter()
            .copied()
            .filter(|stamp| *stamp >= start && *stamp <= now);
        let mut previous = self
            .stamps
            .iter()
            .copied()
            .filter(|stamp| *stamp < start)
            .next_back();
        let mut intervals = Vec::new();
        let mut frames = 0usize;
        for stamp in in_window {
            frames += 1;
            if let Some(previous) = previous {
                intervals.push(stamp.saturating_duration_since(previous).as_secs_f64() * 1000.0);
            }
            previous = Some(stamp);
        }
        let seconds = window.as_secs_f64();
        let fps = (frames >= 2 && seconds > 0.0).then(|| frames as f64 / seconds);
        intervals.sort_by(|left, right| left.total_cmp(right));
        let median = median(&intervals);
        if median.map_or(true, |value| value > IDLE_INTERVAL_MS) {
            return FrameSummary {
                frames,
                ..FrameSummary::default()
            };
        }
        let jank_threshold = median.map(|value| (value * 2.0).max(8.0));
        FrameSummary {
            activity: Activity::Active,
            fps,
            p95_ms: percentile(&intervals, 0.95),
            p99_ms: percentile(&intervals, 0.99),
            max_ms: intervals.last().copied(),
            jank: jank_threshold
                .map(|threshold| {
                    intervals
                        .iter()
                        .filter(|interval| **interval > threshold)
                        .count() as u64
                })
                .unwrap_or_default(),
            frames,
        }
    }
}

/// Nearest-rank percentile over an ascending slice. `fraction` is clamped to
/// (0, 1].
pub fn percentile(sorted: &[f64], fraction: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let fraction = fraction.clamp(f64::MIN_POSITIVE, 1.0);
    let rank = (fraction * sorted.len() as f64).ceil() as usize;
    sorted.get(rank.clamp(1, sorted.len()) - 1).copied()
}

fn median(sorted: &[f64]) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let middle = sorted.len() / 2;
    Some(if sorted.len() % 2 == 0 {
        (sorted[middle - 1] + sorted[middle]) / 2.0
    } else {
        sorted[middle]
    })
}

/// Bounded image cache and decode tallies.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImageStats {
    pub hits: u64,
    pub misses: u64,
    pub decode_samples: u64,
    pub decode_avg_ms: f64,
    pub decode_peak_ms: f64,
}

impl ImageStats {
    pub fn hit_rate(&self) -> Option<f64> {
        let total = self.hits + self.misses;
        (total > 0).then(|| self.hits as f64 / total as f64)
    }
}

#[derive(Debug, Default)]
struct ImageTally {
    hits: VecDeque<bool>,
    decodes_us: VecDeque<u64>,
}

impl ImageTally {
    fn record_cache(&mut self, hit: bool) {
        if self.hits.len() == IMAGE_EVENT_CAPACITY {
            self.hits.pop_front();
        }
        self.hits.push_back(hit);
    }

    fn record_decode(&mut self, elapsed: Duration) {
        if self.decodes_us.len() == IMAGE_EVENT_CAPACITY {
            self.decodes_us.pop_front();
        }
        self.decodes_us
            .push_back(elapsed.as_micros().min(u64::MAX as u128) as u64);
    }

    fn stats(&self) -> ImageStats {
        let hits = self.hits.iter().filter(|hit| **hit).count() as u64;
        let misses = self.hits.len() as u64 - hits;
        let samples = self.decodes_us.len() as u64;
        let total_us: u64 = self.decodes_us.iter().sum();
        let peak_us = self.decodes_us.iter().copied().max().unwrap_or_default();
        ImageStats {
            hits,
            misses,
            decode_samples: samples,
            decode_avg_ms: if samples == 0 {
                0.0
            } else {
                total_us as f64 / samples as f64 / 1000.0
            },
            decode_peak_ms: peak_us as f64 / 1000.0,
        }
    }
}

/// Everything the page and the overlay need in one value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PerfSnapshot {
    pub interval: SampleInterval,
    pub activity: Activity,
    pub fps: Option<f64>,
    pub p95_ms: Option<f64>,
    pub p99_ms: Option<f64>,
    pub max_ms: Option<f64>,
    pub jank: u64,
    pub frames: usize,
    pub images: ImageStats,
    pub background_tasks: usize,
}

impl PerfSnapshot {
    pub fn is_idle(&self) -> bool {
        self.activity.is_idle()
    }
}

struct PerfState {
    frames: Mutex<FrameHistory>,
    images: Mutex<ImageTally>,
    background: AtomicUsize,
    interval: AtomicU64,
}

fn state() -> &'static PerfState {
    static STATE: OnceLock<PerfState> = OnceLock::new();
    STATE.get_or_init(|| PerfState {
        frames: Mutex::new(FrameHistory::new(FRAME_CAPACITY)),
        images: Mutex::new(ImageTally::default()),
        background: AtomicUsize::new(0),
        interval: AtomicU64::new(SampleInterval::One.index() as u64),
    })
}

/// Records one drawn frame. Call this exactly once per rendered frame from
/// the root render path. It never requests another frame.
pub fn record_frame() {
    record_frame_at(Instant::now());
}

/// Records a frame observed at `at`. Useful for modules that already hold the
/// frame timestamp.
pub fn record_frame_at(at: Instant) {
    let state = state();
    let mut frames = state
        .frames
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    frames.record(at);
}

pub fn record_image_cache(hit: bool) {
    let state = state();
    let mut images = state
        .images
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    images.record_cache(hit);
}

pub fn record_image_decode(elapsed: Duration) {
    let state = state();
    let mut images = state
        .images
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    images.record_decode(elapsed);
}

/// Counts a background task for as long as the guard lives.
#[must_use = "the task is counted until the guard is dropped"]
pub struct BackgroundTaskGuard {
    counted: bool,
}

impl BackgroundTaskGuard {
    pub fn finish(mut self) {
        self.release();
    }

    fn release(&mut self) {
        if self.counted {
            state().background.fetch_sub(1, Ordering::Relaxed);
            self.counted = false;
        }
    }
}

impl Drop for BackgroundTaskGuard {
    fn drop(&mut self) {
        self.release();
    }
}

pub fn background_task() -> BackgroundTaskGuard {
    state().background.fetch_add(1, Ordering::Relaxed);
    BackgroundTaskGuard { counted: true }
}

pub fn background_tasks() -> usize {
    state().background.load(Ordering::Relaxed)
}

pub fn interval() -> SampleInterval {
    SampleInterval::from_index(state().interval.load(Ordering::Relaxed) as usize)
}

pub fn set_interval(value: SampleInterval) {
    state()
        .interval
        .store(value.index() as u64, Ordering::Relaxed);
}

/// Reads the current numbers. Cheap enough for a render pass: it sorts at
/// most a few hundred intervals under a short mutex.
pub fn snapshot() -> PerfSnapshot {
    let state = state();
    let interval = interval();
    let frames = {
        let history = state
            .frames
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        history.summary(Instant::now(), interval.duration())
    };
    let images = {
        let tally = state
            .images
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        tally.stats()
    };
    PerfSnapshot {
        interval,
        activity: frames.activity,
        fps: frames.fps,
        p95_ms: frames.p95_ms,
        p99_ms: frames.p99_ms,
        max_ms: frames.max_ms,
        jank: frames.jank,
        frames: frames.frames,
        images,
        background_tasks: state.background.load(Ordering::Relaxed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_percentiles_use_the_sorted_values() {
        let values = [4.0, 8.0, 16.0, 33.0, 50.0];
        assert_eq!(percentile(&values, 0.95), Some(50.0));
        assert_eq!(percentile(&values, 0.5), Some(16.0));
        assert_eq!(percentile(&[], 0.95), None);
    }

    #[test]
    fn no_frames_is_idle_not_zero_fps() {
        let history = FrameHistory::new(8);
        let summary = history.summary(Instant::now(), Duration::from_secs(1));
        assert_eq!(summary.activity, Activity::Idle);
        assert_eq!(summary.fps, None);
        assert_eq!(summary.frames, 0);
    }

    #[test]
    fn stale_frames_become_idle() {
        let now = Instant::now();
        let mut history = FrameHistory::new(8);
        history.record(now - Duration::from_secs(3));
        let summary = history.summary(now, Duration::from_secs(1));
        assert_eq!(summary.activity, Activity::Idle);
        assert_eq!(summary.fps, None);
    }

    #[test]
    fn sparse_one_off_redraws_are_idle() {
        let now = Instant::now();
        let mut history = FrameHistory::new(16);
        // One status tick per second: real frames, but nothing is animating.
        for offset in [3000, 2000, 1000, 0] {
            history.record(now - Duration::from_millis(offset));
        }
        let summary = history.summary(now, Duration::from_secs(5));
        assert_eq!(summary.activity, Activity::Idle);
        assert_eq!(summary.fps, None);
    }

    #[test]
    fn steady_frames_report_fps_and_percentiles() {
        let now = Instant::now();
        let mut history = FrameHistory::new(64);
        // 40 frames of 16 ms ending at `now`.
        for index in 0..40u32 {
            history.record(now - Duration::from_millis(16 * (39 - index) as u64));
        }
        let summary = history.summary(now, Duration::from_secs(1));
        assert_eq!(summary.activity, Activity::Active);
        assert!(summary.frames >= 39);
        let fps = summary.fps.expect("fps");
        assert!((fps - summary.frames as f64).abs() < 1.0, "fps {fps}");
        let p95 = summary.p95_ms.expect("p95");
        assert!((p95 - 16.0).abs() < 0.5, "p95 {p95}");
        assert_eq!(summary.jank, 0);
    }

    #[test]
    fn one_long_interval_counts_as_jank() {
        let now = Instant::now();
        let mut history = FrameHistory::new(16);
        for offset in [1000, 984, 968, 952, 900] {
            history.record(now - Duration::from_millis(offset));
        }
        let summary = history.summary(now, Duration::from_secs(2));
        assert_eq!(summary.activity, Activity::Active);
        assert!(summary.jank >= 1);
        assert!(summary.max_ms.unwrap_or_default() >= 50.0);
    }

    #[test]
    fn duplicate_observations_of_one_frame_are_collapsed() {
        let now = Instant::now();
        let mut history = FrameHistory::new(8);
        history.record(now);
        history.record(now + Duration::from_micros(200));
        assert_eq!(history.len(), 1);
    }

    #[test]
    fn the_history_is_bounded() {
        let now = Instant::now();
        let mut history = FrameHistory::new(4);
        for index in 0..10u32 {
            history.record(now + Duration::from_millis(index as u64 * 10));
        }
        assert_eq!(history.len(), 4);
    }

    #[test]
    fn image_stats_average_the_recent_events() {
        let mut tally = ImageTally::default();
        tally.record_cache(true);
        tally.record_cache(false);
        tally.record_cache(true);
        tally.record_decode(Duration::from_millis(10));
        tally.record_decode(Duration::from_millis(30));
        let stats = tally.stats();
        assert_eq!(stats.hits, 2);
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.hit_rate(), Some(2.0 / 3.0));
        assert_eq!(stats.decode_samples, 2);
        assert!((stats.decode_avg_ms - 20.0).abs() < 0.001);
        assert!((stats.decode_peak_ms - 30.0).abs() < 0.001);
    }

    #[test]
    fn an_empty_image_tally_has_no_hit_rate() {
        assert_eq!(ImageStats::default().hit_rate(), None);
    }

    #[test]
    fn sample_intervals_round_trip_through_their_index() {
        for interval in SampleInterval::ALL {
            assert_eq!(SampleInterval::from_index(interval.index()), interval);
        }
        assert_eq!(SampleInterval::from_index(99), SampleInterval::Five);
        assert_eq!(SampleInterval::default(), SampleInterval::One);
    }
}
