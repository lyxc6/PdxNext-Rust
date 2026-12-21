use super::prelude::*;
use super::model::*;
use super::helpers::*;

impl AppView {
    /// The actual interactive packet that drives a performance choice. Split
    /// from GPUI rendering so the write path can be regression-tested without
    /// creating a window.
    pub(super) fn apply_performance_persist(
        &mut self,
        mutator: impl FnOnce(&mut AppSettings),
        cx: &mut Context<Self>,
    ) {
        match self.settings_store.update(mutator) {
            Ok(settings) => {
                self.settings = settings;
                crate::settings::publish_performance(&self.settings.performance);
                self.after_performance_change(cx);
                self.notify_toast(
                    pick(self.lang, "设置已保存", "Preference saved"),
                    Tone::Green,
                    cx,
                );
            }
            Err(error) => self.notify_toast(error.to_string(), Tone::Red, cx),
        }
        cx.notify();
    }

    /// The complete live performance and motion profile beneath the three
    /// primary rows owned by `render_settings`.
    pub(super) fn render_performance_controls(
        &self,
        mut section: Div,
        form_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.lang;
        let locale = |zh, en| pick(lang, zh, en);
        let performance = &self.settings.performance;
        for (id, choice, label, description, values) in [
            (
                "setting-performance-foreground",
                Choice::PerformanceForegroundFps,
                locale("前台帧率上限", "Foreground frame cap"),
                locale(
                    "前台渲染的刷新上限；跟随显示器或选择常用值。",
                    "The upper refresh limit while focused; follow the display or pick a cap.",
                ),
                vec![
                    ChoiceOption::new(locale("跟随显示器", "Follow display"), "0"),
                    ChoiceOption::new("60 Hz", "60"),
                    ChoiceOption::new("90 Hz", "90"),
                    ChoiceOption::new("120 Hz", "120"),
                    ChoiceOption::new("165 Hz", "165"),
                    ChoiceOption::new("240 Hz", "240"),
                ],
            ),
            (
                "setting-performance-background",
                Choice::PerformanceBackgroundFps,
                locale("后台帧率上限", "Background frame cap"),
                locale("窗口失焦时放慢绘制，但界面仍会更新。", "Slows drawing when unfocused while still updating the UI."),
                vec![
                    ChoiceOption::new("5 Hz", "5"),
                    ChoiceOption::new("10 Hz", "10"),
                    ChoiceOption::new("15 Hz", "15"),
                    ChoiceOption::new("30 Hz", "30"),
                    ChoiceOption::new(locale("不限制", "Unlimited"), "60"),
                ],
            ),
            (
                "setting-performance-downloads",
                Choice::PerformanceDownloads,
                locale("下载并发", "Download concurrency"),
                locale("同时进行的工坊与在线图片传输数量（最多 16）。", "Concurrent Workshop and online image transfers, up to 16."),
                vec![
                    ChoiceOption::new("3", "3"),
                    ChoiceOption::new("6", "6"),
                    ChoiceOption::new("10", "10"),
                    ChoiceOption::new("16", "16"),
                ],
            ),
            (
                "setting-performance-image-quality",
                Choice::PerformanceImageQuality,
                locale("图片质量", "Image quality"),
                locale("封面与详情图的解码档位。", "Decode tier for covers and detail images."),
                vec![
                    ChoiceOption::new(locale("节省内存", "Saver"), "saver"),
                    ChoiceOption::new(locale("均衡", "Balanced"), "balanced"),
                    ChoiceOption::new(locale("清晰", "High"), "high"),
                ],
            ),
            (
                "setting-performance-motion-speed",
                Choice::PerformanceMotionSpeed,
                locale("动效速度", "Motion speed"),
                locale("50%–200%；只缩放时长，仍遵守减少与关闭。", "50%–200%; scales duration only and still honours reduced or off."),
                vec![
                    ChoiceOption::new("50%", "50"),
                    ChoiceOption::new("75%", "75"),
                    ChoiceOption::new("100%", "100"),
                    ChoiceOption::new("125%", "125"),
                    ChoiceOption::new("150%", "150"),
                    ChoiceOption::new("200%", "200"),
                ],
            ),
        ] {
            section = section.child(row(
                label,
                description,
                self.settings_dropdown(id, choice, values, window, cx),
                form_narrow,
            ));
        }
        section = section
            .child(row(
                locale("界面动效", "Interface motion"),
                self.motion_description(),
                self.settings_dropdown(
                    "setting-motion",
                    Choice::Motion,
                    vec![
                        ChoiceOption::new(
                            locale("跟随系统", "System"),
                            MotionMode::FollowWindows.key(),
                        ),
                        ChoiceOption::new(locale("完整", "Full"), MotionMode::Full.key()),
                        ChoiceOption::new(locale("减少", "Reduced"), MotionMode::Reduced.key()),
                        ChoiceOption::new(locale("关闭", "Off"), MotionMode::Off.key()),
                    ],
                    window,
                    cx,
                ),
                form_narrow,
            ))
            .child(row(
                locale("最小化暂停", "Pause when minimized"),
                locale("窗口最小化后停止主动请求绘制。", "Stop requesting paint work while minimized."),
                self.settings_switch(
                    "setting-performance-minimize-pause",
                    locale("最小化暂停", "Pause when minimized"),
                    performance.minimize_pause,
                    Choice::PerformanceMinimizePause,
                    cx,
                ),
                form_narrow,
            ))
            .child(row(
                locale("空闲停帧", "Pause when idle"),
                locale("没有动效在播放时不持续请求帧。", "Do not keep requesting frames when nothing animates."),
                self.settings_switch(
                    "setting-performance-idle-pause",
                    locale("空闲停帧", "Pause when idle"),
                    performance.idle_pause,
                    Choice::PerformanceIdlePause,
                    cx,
                ),
                form_narrow,
            ))
            .child(row(
                locale("游戏运行时节能", "Save power during games"),
                locale("游戏运行时延后自动存档扫描，退出后补扫一次。", "Defers automatic save scans while a game runs, then scans once on exit."),
                self.settings_switch(
                    "setting-performance-game-eco",
                    locale("游戏运行时节能", "Save power during games"),
                    performance.game_eco,
                    Choice::PerformanceGameEco,
                    cx,
                ),
                form_narrow,
            ))
            .child(group(locale("分面动效", "Per-surface motion")))
            .children(MOTION_SURFACES.iter().enumerate().map(|(index, (zh, en))| {
                let label = locale(zh, en);
                row(
                    label,
                    "",
                    self.settings_switch(
                        motion_surface_id(index),
                        label,
                        motion_surface_enabled(performance, index).unwrap_or(false),
                        Choice::PerformanceSurface(index),
                        cx,
                    ),
                    form_narrow,
                )
            }));
        section
    }

    /// Persist a performance choice, publish the normalized profile, and
    /// refresh the runtime decisions (including the open Settings route).
    pub(super) fn apply_performance_choice(
        &mut self,
        mutator: impl FnOnce(&mut AppSettings),
        cx: &mut Context<Self>,
    ) {
        self.apply_performance_persist(mutator, cx);
    }

    /// A switch bound to a live performance row.
    pub(super) fn apply_performance_toggle(
        &mut self,
        choice: Choice,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        self.apply_performance_choice(move |settings| write_toggle(settings, choice, on), cx);
    }

    /// Hook point for another open page to react to a profile change.
    pub(crate) fn after_performance_change(&mut self, cx: &mut Context<Self>) {
        self.apply_save_performance(cx);
    }

    /// Category-switch fade/slide using the live Page surface, UI motion mode,
    /// Windows' reduced-motion flag and speed multiplier. Mid-flight reversals
    /// keep the painted opacity and offset; reduced drops movement; off or a
    /// disabled Page surface immediately returns the end state.
    /// Unified gentle fade-in for the right settings content pane only,
    /// shared across all 9 categories (including Accounts, AI / MCP and
    /// Updates). The left category column stays pinned and never flashes.
    pub(super) fn settings_content_motion(
        &self,
        section: SettingsSection,
        content: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (resolution, duration) = crate::settings::surface_motion(
            &self.settings,
            crate::settings::MotionSurface::Page,
            self.prefs.reduced_motion || cx.reduce_motion(),
            MotionPreset::Quick.duration_ms(),
        );
        let resolved = MotionSpec::preset(MotionPreset::Quick)
            .duration(duration)
            .easing(Easing::EaseInOut)
            .resolve(resolution);
        page_motion(
            div().w_full().min_w_0().child(content),
            ("settings-content-fade", section.index() as u64),
            resolved,
            move |content, resolved, raw| {
                let progress = resolved.progress(raw);
                content.opacity(progress)
            },
        )
    }

    #[allow(dead_code)]
    pub(super) fn performance_section_motion(
        &self,
        content: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.settings_fields.section_generation == 0 {
            return content;
        }
        let (resolution, duration) = crate::settings::surface_motion(
            &self.settings,
            crate::settings::MotionSurface::Page,
            self.prefs.reduced_motion || cx.reduce_motion(),
            MotionPreset::Quick.duration_ms(),
        );
        let resolved = MotionSpec::preset(MotionPreset::Quick)
            .duration(duration)
            .easing(Easing::EaseInOut)
            .resolve(resolution);
        let from = self.settings_fields.section_from.clamp(0.0, 1.0);
        let start_offset = if resolution == MotionResolution::Animate {
            self.settings_fields.section_offset
        } else {
            0.0
        };
        let painted = self.settings_fields.section_painted.clone();
        page_motion(
            div().w_full().child(content),
            ("settings-section", self.settings_fields.section_generation),
            resolved,
            move |content, resolved, raw| {
                let progress = resolved.progress(raw);
                let opacity = from + (1.0 - from) * progress;
                painted.set(opacity);
                content
                    .relative()
                    .left(px(start_offset * (1.0 - progress)))
                    .opacity(opacity)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::helpers::{
        is_category_active, motion_surface_enabled, motion_surface_id, set_motion_surface,
        write_choice, write_toggle,
    };
    use super::super::model::{Choice, SettingsSection, SETTINGS_NAV_ORDER};
    use crate::contracts::Route;
    use crate::settings::{AppSettings, MotionSurface, PerformancePreset};
    use std::collections::BTreeSet;

    #[test]
    fn nine_categories_are_active_only_on_their_own_route() {
        for (route, active) in [
            (Route::Settings, SettingsSection::Performance),
            (Route::Accounts, SettingsSection::Accounts),
            (Route::Mcp, SettingsSection::Mcp),
            (Route::Updates, SettingsSection::Updates),
        ] {
            for section in SETTINGS_NAV_ORDER {
                assert_eq!(
                    is_category_active(section, active, route),
                    section == active,
                    "{section:?} on {route:?}"
                );
            }
        }
        for local in &SETTINGS_NAV_ORDER[..6] {
            assert!(!is_category_active(*local, *local, Route::Accounts));
        }
        assert!(!is_category_active(
            SettingsSection::Mcp,
            SettingsSection::Mcp,
            Route::Updates
        ));
    }

    #[test]
    fn eight_surface_switches_have_unique_ids_and_independent_writes() {
        let ids: BTreeSet<_> = (0..8).map(motion_surface_id).collect();
        assert_eq!(ids.len(), 8);
        assert!(!ids.contains(motion_surface_id(8)));
        for index in 0..8 {
            let mut settings = AppSettings::default();
            write_toggle(&mut settings, Choice::PerformanceSurface(index), false);
            assert_eq!(settings.performance.preset(), PerformancePreset::Custom);
            for other in 0..8 {
                assert_eq!(
                    motion_surface_enabled(&settings.performance, other),
                    Some(other != index),
                    "surface {index} changed surface {other}"
                );
            }
            let mut direct = crate::settings::PerformanceSettings::default();
            set_motion_surface(&mut direct, index, false);
            assert!(!direct.motion_enabled(surface_for(index)));
        }
        assert_eq!(
            motion_surface_enabled(&AppSettings::default().performance, 8),
            None
        );
    }

    #[test]
    fn performance_choices_reach_every_persisted_field() {
        let mut settings = AppSettings::default();
        write_choice(&mut settings, Choice::PerformancePreset, "saver");
        assert_eq!(settings.performance.foreground_fps, 60);
        assert_eq!(settings.performance.background_fps, 5);
        write_choice(&mut settings, Choice::PerformanceForegroundFps, "165");
        write_choice(&mut settings, Choice::PerformanceBackgroundFps, "10");
        write_choice(&mut settings, Choice::PerformanceDownloads, "10");
        write_choice(&mut settings, Choice::PerformanceImageQuality, "high");
        write_choice(&mut settings, Choice::PerformanceMotionSpeed, "150");
        write_toggle(&mut settings, Choice::PerformanceMinimizePause, false);
        write_toggle(&mut settings, Choice::PerformanceIdlePause, false);
        write_toggle(&mut settings, Choice::PerformanceGameEco, false);
        write_choice(&mut settings, Choice::Motion, "off");
        assert_eq!(settings.performance.foreground_fps, 165);
        assert_eq!(settings.performance.background_fps, 10);
        assert_eq!(settings.performance.download_concurrency, 10);
        assert_eq!(settings.performance.image_quality, "high");
        assert_eq!(settings.performance.motion_speed, 150);
        assert!(!settings.performance.minimize_pause);
        assert!(!settings.performance.idle_pause);
        assert!(!settings.performance.game_eco);
        assert_eq!(settings.ui_motion, "off");
        assert!(Choice::Motion.is_performance());
        assert_eq!(settings.performance.preset(), PerformancePreset::Custom);
    }

    fn surface_for(index: usize) -> MotionSurface {
        [
            MotionSurface::Page,
            MotionSurface::Hover,
            MotionSurface::Sidebar,
            MotionSurface::Popup,
            MotionSurface::Image,
            MotionSurface::Skeleton,
            MotionSurface::Scroll,
            MotionSurface::Sort,
        ][index]
    }
}
