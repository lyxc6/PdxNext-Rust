use super::prelude::*;
use super::helpers::*;

impl AppView {
    /// Runtime frame and cache health. Frames come from real draws only, so
    /// an idle window reads "idle" instead of a fabricated zero.
    pub(super) fn render_runtime_perf(&mut self, lang: Lang, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = perf::snapshot();
        let unavailable = pick(lang, "不可用", "n/a");
        let idle = snapshot.is_idle();
        let fps = if idle {
            pick(lang, "空闲", "Idle").to_string()
        } else {
            snapshot
                .fps
                .map(|value| format!("{value:.0}"))
                .unwrap_or_else(|| unavailable.to_string())
        };
        let fps_unit = if idle { "" } else { "fps" };
        let ms = |value: Option<f64>| {
            value
                .map(|value| format!("{value:.1}"))
                .unwrap_or_else(|| unavailable.to_string())
        };
        let hit_rate = snapshot
            .images
            .hit_rate()
            .map(|value| format!("{:.0}", value * 100.0))
            .unwrap_or_else(|| unavailable.to_string());
        let decode = (snapshot.images.decode_samples > 0)
            .then(|| format!("{:.1}", snapshot.images.decode_avg_ms))
            .unwrap_or_else(|| unavailable.to_string());
        let page_switch = ms(timing_stat(TimingPhase::PageSwitch).average_ms());
        let sqlite = ms(timing_stat(TimingPhase::Sqlite).average_ms());
        let interval_control = segmented_choice(
            "diagnostics-perf-interval",
            SampleInterval::ALL
                .iter()
                .map(|value| {
                    (
                        format!("{} {}", value.label(), pick(lang, "秒", "s")),
                        *value == snapshot.interval,
                    )
                })
                .collect(),
            |_this, index, cx| {
                perf::set_interval(SampleInterval::from_index(index));
                cx.notify();
            },
            cx,
        );

        div()
            .w_full()
            .flex()
            .flex_col()
            .child(section_head(
                pick(lang, "运行时性能", "Runtime performance"),
                Some(interval_control),
            ))
            .child(metric_line(
                pick(lang, "绘制 FPS", "Draw FPS"),
                fps,
                fps_unit,
            ))
            .child(metric_line(
                pick(lang, "帧时间 P95", "Frame P95"),
                ms(snapshot.p95_ms),
                "ms",
            ))
            .child(metric_line(
                pick(lang, "帧时间 P99", "Frame P99"),
                ms(snapshot.p99_ms),
                "ms",
            ))
            .child(metric_line(
                pick(lang, "最长帧", "Longest frame"),
                ms(snapshot.max_ms),
                "ms",
            ))
            .child(metric_line(
                pick(lang, "卡顿帧", "Jank frames"),
                snapshot.jank.to_string(),
                pick(lang, "帧", "fr"),
            ))
            .child(metric_line(
                pick(lang, "图片缓存命中率", "Image cache hit rate"),
                hit_rate,
                "%",
            ))
            .child(metric_line(
                pick(lang, "图片解码均值", "Image decode average"),
                decode,
                "ms",
            ))
            .child(metric_line(
                pick(lang, "后台任务", "Background tasks"),
                snapshot.background_tasks.to_string(),
                "",
            ))
            .child(metric_line(
                pick(lang, "切页均值", "Page switch average"),
                page_switch,
                "ms",
            ))
            .child(metric_line(
                pick(lang, "SQLite 均值", "SQLite average"),
                sqlite,
                "ms",
            ))
            .child(
                styled_text(
                    pick(
                        lang,
                        "仅统计实际绘制的帧；界面空闲时显示空闲，不额外请求重绘。",
                        "Only drawn frames are counted. An idle window reads idle and is never redrawn just to measure FPS.",
                    ),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                )
                .py_2(),
            )
            .into_any_element()
    }

    /// Measured phases. The section only appears once something has been
    /// instrumented, so it never shows a table of zeros.
    pub(super) fn render_timings(&self, lang: Lang) -> Option<AnyElement> {
        let labels = [
            pick(lang, "启动阶段", "Startup"),
            pick(lang, "帧时间", "Frame"),
            pick(lang, "主线程卡顿", "Main-thread stall"),
            pick(lang, "切页", "Page switch"),
            pick(lang, "Mod 扫描", "Mod scan"),
            pick(lang, "图片加载", "Image load"),
            pick(lang, "SQLite", "SQLite"),
        ];
        let mut rows = div().w_full().flex().flex_col();
        let mut any = false;
        for (phase, label) in TimingPhase::ALL.into_iter().zip(labels) {
            let stat = timing_stat(phase);
            if stat.samples == 0 {
                continue;
            }
            any = true;
            let average = stat.average_ms().unwrap_or_default();
            rows = rows.child(metric_line(label, format!("{average:.1}"), "ms"));
        }
        any.then(|| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .child(section_head(pick(lang, "实测耗时", "Measured timings"), None))
                .child(rows)
                .into_any_element()
        })
    }
}
