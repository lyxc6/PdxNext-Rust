//! Performance and rendering preferences shared by the shell, Store and pages.
//!
//! The persisted profile is one nested document inside [`AppSettings`], so the
//! usual SQLite/JSON migration keeps it. Consumers that cannot receive the
//! settings handle read the last published snapshot from [`current`].

use serde::{Deserialize, Serialize};
use std::sync::RwLock;
use std::time::Duration;

/// Memory budgets offered by the presets, in megabytes.
pub const MEMORY_CHOICES: [u32; 3] = [128, 256, 512];
/// A foreground frame rate of zero follows the display refresh rate.
pub const FOREGROUND_FOLLOW: u32 = 0;
/// Frame scale limits for the motion-speed multiplier, in percent.
pub const MOTION_SPEED_MIN: u32 = 50;
pub const MOTION_SPEED_MAX: u32 = 200;

/// The four values a named preset pins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerformanceTargets {
    pub foreground_fps: u32,
    pub background_fps: u32,
    pub memory_mb: u32,
    pub download_concurrency: u32,
}

/// User-selectable performance presets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PerformancePreset {
    Saver,
    #[default]
    Balanced,
    High,
    Custom,
}

impl PerformancePreset {
    /// Parse the persisted value; unknown values fall back to balanced.
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "saver" | "eco" => Self::Saver,
            "high" | "performance" => Self::High,
            "custom" => Self::Custom,
            _ => Self::Balanced,
        }
    }

    /// Persisted key.
    pub fn key(self) -> &'static str {
        match self {
            Self::Saver => "saver",
            Self::Balanced => "balanced",
            Self::High => "high",
            Self::Custom => "custom",
        }
    }

    /// The pinned values, or `None` for a custom profile.
    pub fn targets(self) -> Option<PerformanceTargets> {
        match self {
            Self::Saver => Some(PerformanceTargets {
                foreground_fps: 60,
                background_fps: 5,
                memory_mb: 128,
                download_concurrency: 3,
            }),
            Self::Balanced => Some(PerformanceTargets {
                foreground_fps: FOREGROUND_FOLLOW,
                background_fps: 15,
                memory_mb: 256,
                download_concurrency: 6,
            }),
            Self::High => Some(PerformanceTargets {
                foreground_fps: FOREGROUND_FOLLOW,
                background_fps: 30,
                memory_mb: 512,
                download_concurrency: 10,
            }),
            Self::Custom => None,
        }
    }
}

/// Every persisted performance and rendering preference.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PerformanceSettings {
    /// `saver`, `balanced`, `high` or `custom`.
    pub preset: String,
    /// Foreground frame cap; zero follows the display.
    pub foreground_fps: u32,
    /// Frame cap while the window is not focused.
    pub background_fps: u32,
    /// Shared in-memory cache budget in megabytes.
    pub memory_mb: u32,
    /// Parallel Workshop downloads.
    pub download_concurrency: u32,
    /// Stop requesting frames while minimized.
    pub minimize_pause: bool,
    /// Stop frames when nothing is animating.
    pub idle_pause: bool,
    /// Reduce work while a game is running.
    pub game_eco: bool,
    /// Decoded image quality: `saver`, `balanced` or `high`.
    pub image_quality: String,
    /// Motion speed in percent, 50 to 200.
    pub motion_speed: u32,
    pub page_motion: bool,
    pub hover_motion: bool,
    pub sidebar_motion: bool,
    pub popup_motion: bool,
    pub image_motion: bool,
    pub skeleton_motion: bool,
    pub scroll_motion: bool,
    pub sort_motion: bool,
}

impl Default for PerformanceSettings {
    fn default() -> Self {
        let targets = PerformancePreset::Balanced
            .targets()
            .expect("balanced has targets");
        Self {
            preset: PerformancePreset::Balanced.key().to_string(),
            foreground_fps: targets.foreground_fps,
            background_fps: targets.background_fps,
            memory_mb: targets.memory_mb,
            download_concurrency: targets.download_concurrency,
            minimize_pause: true,
            idle_pause: true,
            game_eco: true,
            image_quality: "balanced".to_string(),
            motion_speed: 100,
            page_motion: true,
            hover_motion: true,
            sidebar_motion: true,
            popup_motion: true,
            image_motion: true,
            skeleton_motion: true,
            scroll_motion: true,
            sort_motion: true,
        }
    }
}

impl PerformanceSettings {
    /// The preset in use.
    pub fn preset(&self) -> PerformancePreset {
        PerformancePreset::parse(&self.preset)
    }

    /// Apply a preset. Custom keeps every detailed value as it is.
    pub fn apply_preset(&mut self, preset: PerformancePreset) {
        self.preset = preset.key().to_string();
        if let Some(targets) = preset.targets() {
            self.foreground_fps = targets.foreground_fps;
            self.background_fps = targets.background_fps;
            self.memory_mb = targets.memory_mb;
            self.download_concurrency = targets.download_concurrency;
        }
    }

    /// Mark the profile custom after one detailed value changed.
    pub fn mark_custom(&mut self) {
        self.preset = PerformancePreset::Custom.key().to_string();
    }

    /// Clamp every value and re-pin a named preset.
    pub fn normalized(mut self) -> Self {
        let preset = PerformancePreset::parse(&self.preset);
        self.foreground_fps = if self.foreground_fps == FOREGROUND_FOLLOW {
            FOREGROUND_FOLLOW
        } else {
            self.foreground_fps.clamp(30, 240)
        };
        self.background_fps = self.background_fps.clamp(1, 60);
        self.memory_mb = self.memory_mb.clamp(64, 2048);
        self.download_concurrency = self.download_concurrency.clamp(1, 16);
        self.motion_speed = self.motion_speed.clamp(MOTION_SPEED_MIN, MOTION_SPEED_MAX);
        if !matches!(self.image_quality.as_str(), "saver" | "balanced" | "high") {
            self.image_quality = "balanced".to_string();
        }
        self.preset = preset.key().to_string();
        if let Some(targets) = preset.targets() {
            self.foreground_fps = targets.foreground_fps;
            self.background_fps = targets.background_fps;
            self.memory_mb = targets.memory_mb;
            self.download_concurrency = targets.download_concurrency;
        }
        self
    }

    /// Whether motion is enabled for one surface.
    pub fn motion_enabled(&self, surface: MotionSurface) -> bool {
        match surface {
            MotionSurface::Page => self.page_motion,
            MotionSurface::Hover => self.hover_motion,
            MotionSurface::Sidebar => self.sidebar_motion,
            MotionSurface::Popup => self.popup_motion,
            MotionSurface::Image => self.image_motion,
            MotionSurface::Skeleton => self.skeleton_motion,
            MotionSurface::Scroll => self.scroll_motion,
            MotionSurface::Sort => self.sort_motion,
        }
    }

    /// Scale a canonical motion duration by the user's speed preference.
    ///
    /// 100% returns the exact input. Faster speeds shorten, slower speeds
    /// lengthen, clamped to the 0..=350 ms ladder ceiling. Reduced/off
    /// resolution is applied by the caller before or after this helper.
    pub fn scaled_motion_duration(&self, base_ms: u64) -> Duration {
        motion_duration_for(base_ms, self.motion_speed)
    }

    /// Whether the user asked for an explicit reduced/off experience in any
    /// part of the app; the shell can push this into GPUI's global flag so
    /// official Kit controls honour it too.
    pub fn forces_reduced_gpui_motion(&self, ui_motion: &str, windows_reduced: bool) -> bool {
        !matches!(ui_motion, "full")
            && (windows_reduced
                || matches!(ui_motion, "reduced" | "off")
                || !self.page_motion)
    }

    /// The number of entries the shared hot caches should hold at this budget.
    pub fn hot_entry_allowance(&self) -> usize {
        (self.memory_mb as usize)
            .saturating_mul(32)
            .clamp(64, 65_536)
    }

    /// Target animation frame cap for `gpui::Animation::with_max_fps`.
    ///
    /// Returns `None` while focused with `FOREGROUND_FOLLOW`, letting GPUI
    /// follow the display VSync. While unfocused, `background_fps` always caps
    /// animation scheduling.
    pub fn animation_max_fps(&self, window_active: bool) -> Option<f32> {
        let fps = if window_active {
            self.foreground_fps
        } else {
            self.background_fps
        };
        (fps > 0).then_some(fps as f32)
    }

    /// Effective polling interval for background tasks after applying
    /// `background_fps` and `game_eco`.
    pub fn poll_interval_for(
        &self,
        base: Duration,
        window_active: bool,
        game_running: bool,
    ) -> Duration {
        let mut interval = base;
        if !window_active {
            let factor = if self.background_fps <= 5 {
                4
            } else if self.background_fps <= 15 {
                2
            } else {
                1
            };
            interval = interval.saturating_mul(factor);
        }
        if self.game_eco && game_running {
            interval = interval.saturating_mul(4).max(Duration::from_secs(5));
        }
        interval
    }

    /// Maximum concurrent background downloads / remote fetches.
    pub fn effective_download_concurrency(&self, game_running: bool) -> usize {
        let base = self.download_concurrency.clamp(1, 16) as usize;
        if self.game_eco && game_running {
            (base / 2).max(1)
        } else {
            base
        }
    }

    /// Whether proactive background work should pause while the window is
    /// minimized/paused.
    pub fn should_pause_background_work(&self, window_paused: bool) -> bool {
        self.minimize_pause && window_paused
    }

    /// Coalescing window for image-decode / async UI notifications.
    pub fn notify_coalesce(&self, window_active: bool) -> Duration {
        if !window_active {
            return Duration::from_millis(120);
        }
        let min_frame = if self.foreground_fps > 0 {
            Duration::from_secs_f64(1.0 / self.foreground_fps as f64)
        } else {
            Duration::from_millis(16)
        };
        min_frame.max(Duration::from_millis(32))
    }
}

/// Scale one motion duration by a 50–200% speed value, clamped to the ladder.
pub fn motion_duration_for(base_ms: u64, motion_speed: u32) -> Duration {
    let speed = motion_speed.clamp(MOTION_SPEED_MIN, MOTION_SPEED_MAX) as f64;
    let scaled = ((base_ms as f64) * 100.0 / speed).round() as u64;
    Duration::from_millis(scaled.min(350))
}

/// Resolve duration for a UI surface after its independent switch, the
/// four-mode motion preference, Windows' reduced-motion flag and speed.
/// Returns `None` exactly when the surface must snap without a time curve.
pub fn surface_motion(
    settings: &super::AppSettings,
    surface: MotionSurface,
    app_reduce_motion: bool,
    base_ms: u64,
) -> (crate::ui::motion::MotionResolution, Duration) {
    use crate::ui::motion::{MotionPreset, MotionResolution};
    if !settings.performance.motion_enabled(surface) {
        return (MotionResolution::Snap, Duration::ZERO);
    }
    let resolution = crate::ui::motion::resolution(&settings.ui_motion, app_reduce_motion);
    let scaled = settings.performance.scaled_motion_duration(base_ms);
    let duration = match resolution {
        MotionResolution::Animate => scaled,
        MotionResolution::Essential => scaled.min(MotionPreset::Micro.duration()),
        MotionResolution::Snap => Duration::ZERO,
    };
    (resolution, duration)
}

/// One animated surface that can be switched independently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionSurface {
    Page,
    Hover,
    Sidebar,
    Popup,
    Image,
    Skeleton,
    Scroll,
    Sort,
}

static CURRENT: RwLock<Option<PerformanceSettings>> = RwLock::new(None);

/// Publish the profile for consumers without a settings handle.
pub fn publish(settings: &PerformanceSettings) {
    let Ok(mut guard) = CURRENT.write() else { return };
    let budget_changed = guard.as_ref().map(|previous| previous.memory_mb) != Some(settings.memory_mb);
    *guard = Some(settings.clone());
    drop(guard);
    if budget_changed {
        super::content_translation::resize_translation_caches();
    }
}

/// The last published profile, or the balanced defaults.
pub fn current() -> PerformanceSettings {
    CURRENT
        .read()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or_default()
}

/// Shared cache budget in bytes.
pub fn memory_bytes() -> u64 {
    u64::from(current().memory_mb) * 1024 * 1024
}

/// Entry allowance for the shared cache at the current budget.
pub fn hot_entries() -> usize {
    current().hot_entry_allowance()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balanced_is_the_default() {
        let settings = PerformanceSettings::default();
        assert_eq!(settings.preset(), PerformancePreset::Balanced);
        assert_eq!(settings.foreground_fps, FOREGROUND_FOLLOW);
        assert_eq!(settings.background_fps, 15);
        assert_eq!(settings.memory_mb, 256);
        assert_eq!(settings.download_concurrency, 6);
        assert_eq!(settings.motion_speed, 100);
    }

    #[test]
    fn presets_pin_the_approved_values() {
        let mut settings = PerformanceSettings::default();
        settings.apply_preset(PerformancePreset::Saver);
        assert_eq!(settings.foreground_fps, 60);
        assert_eq!(settings.background_fps, 5);
        assert_eq!(settings.memory_mb, 128);
        assert_eq!(settings.download_concurrency, 3);

        settings.apply_preset(PerformancePreset::High);
        assert_eq!(settings.foreground_fps, FOREGROUND_FOLLOW);
        assert_eq!(settings.background_fps, 30);
        assert_eq!(settings.memory_mb, 512);
        assert_eq!(settings.download_concurrency, 10);

        settings.mark_custom();
        settings.apply_preset(PerformancePreset::Custom);
        assert_eq!(settings.memory_mb, 512);
    }

    #[test]
    fn normalization_clamps_and_repairs_the_preset() {
        let mut settings = PerformanceSettings::default();
        settings.preset = "turbo".into();
        settings.foreground_fps = 5;
        settings.background_fps = 0;
        settings.memory_mb = 1;
        settings.download_concurrency = 99;
        settings.motion_speed = 900;
        settings.image_quality = "ultra".into();
        let settings = settings.normalized();
        assert_eq!(settings.preset(), PerformancePreset::Balanced);
        assert_eq!(settings.foreground_fps, FOREGROUND_FOLLOW);
        assert_eq!(settings.background_fps, 15);
        assert_eq!(settings.memory_mb, 256);
        assert_eq!(settings.download_concurrency, 6);
        assert_eq!(settings.motion_speed, 200);
        assert_eq!(settings.image_quality, "balanced");
    }

    #[test]
    fn every_motion_surface_reads_its_own_switch() {
        let mut settings = PerformanceSettings::default();
        settings.hover_motion = false;
        assert!(!settings.motion_enabled(MotionSurface::Hover));
        assert!(settings.motion_enabled(MotionSurface::Page));
        settings.page_motion = false;
        assert!(!settings.motion_enabled(MotionSurface::Page));
    }

    #[test]
    fn motion_speed_scales_durations_without_exceeding_the_ladder() {
        let mut settings = PerformanceSettings::default();
        assert_eq!(settings.scaled_motion_duration(160), Duration::from_millis(160));
        settings.motion_speed = 200;
        assert_eq!(settings.scaled_motion_duration(160), Duration::from_millis(80));
        settings.motion_speed = 50;
        assert_eq!(settings.scaled_motion_duration(160), Duration::from_millis(320));
        assert_eq!(settings.scaled_motion_duration(350), Duration::from_millis(350));
        settings.motion_speed = 125;
        assert_eq!(settings.scaled_motion_duration(160), Duration::from_millis(128));
    }

    #[test]
    fn a_saved_memory_budget_changes_the_published_cache_allowance() {
        let low = PerformanceSettings { memory_mb: 128, ..PerformanceSettings::default() };
        publish(&low);
        assert_eq!(memory_bytes(), 128 * 1024 * 1024);
        assert_eq!(hot_entries(), 128 * 32);
        let high = PerformanceSettings { memory_mb: 512, ..low };
        publish(&high);
        assert_eq!(memory_bytes(), 512 * 1024 * 1024);
        assert_eq!(hot_entries(), 512 * 32);
    }

    #[test]
    fn animation_fps_and_polling_follow_profile_and_window_state() {
        let mut perf = PerformanceSettings::default();
        assert_eq!(perf.animation_max_fps(true), None);
        assert_eq!(perf.animation_max_fps(false), Some(15.0));

        perf.foreground_fps = 60;
        perf.background_fps = 5;
        assert_eq!(perf.animation_max_fps(true), Some(60.0));
        assert_eq!(perf.animation_max_fps(false), Some(5.0));

        let base = Duration::from_secs(1);
        assert_eq!(perf.poll_interval_for(base, true, false), base);
        assert_eq!(
            perf.poll_interval_for(base, false, false),
            Duration::from_secs(4)
        );
        assert_eq!(
            perf.poll_interval_for(base, true, true),
            Duration::from_secs(5)
        );

        perf.download_concurrency = 6;
        assert_eq!(perf.effective_download_concurrency(false), 6);
        assert_eq!(perf.effective_download_concurrency(true), 3);
        assert!(perf.should_pause_background_work(true));
        assert!(!perf.should_pause_background_work(false));
        assert_eq!(perf.notify_coalesce(false), Duration::from_millis(120));
    }
}
