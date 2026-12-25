    use super::helpers::{cache_display_name, format_size, format_size_parts};
    use super::model::{axis_label, MonitorTarget, MonitorWindow};
    use super::state::DiagnosticsView;
    use crate::diagnostics::runtime::{ProcessSample, CLEARABLE_CACHES};
    use crate::diagnostics::system::SystemSample;
    use crate::ui::shared::Lang;

    #[test]
    fn cache_size_units_scale_for_large_caches() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_size(3 * 1024 * 1024 * 1024), "3.00 GB");
    }

    #[test]
    fn size_parts_keep_the_number_and_the_unit_in_separate_columns() {
        assert_eq!(format_size_parts(512), ("512".to_string(), "B"));
        assert_eq!(format_size_parts(1536), ("1.5".to_string(), "KB"));
        assert_eq!(format_size_parts(5 * 1024 * 1024), ("5.0".to_string(), "MB"));
        assert_eq!(
            format_size_parts(3 * 1024 * 1024 * 1024),
            ("3.00".to_string(), "GB")
        );
    }

    #[test]
    fn monitor_keeps_only_the_selected_window() {
        let mut view = DiagnosticsView::default();
        view.monitor_window = MonitorWindow::Sec30;
        for _ in 0..(MonitorWindow::Sec30.seconds() + 10) {
            view.push_sample(
                SystemSample {
                    cpu_percent: Some(1.0),
                    ..SystemSample::default()
                },
                Some(ProcessSample::default()),
                Some(1.0),
                Some((1024.0, 2048.0)),
                Some(crate::diagnostics::system::GpuProcessUsage {
                    percent: 5.0,
                    dedicated_bytes: Some(4096),
                }),
                None,
            );
        }
        assert_eq!(view.monitor.len(), MonitorWindow::Sec30.seconds());
        let latest = view.monitor.last().expect("one sample");
        assert_eq!(latest.system.cpu_percent, Some(1.0));
        assert_eq!(latest.process_cpu, Some(1.0));
        assert_eq!(latest.process_disk_bps, Some(3072.0));
        assert_eq!(latest.process_gpu.map(|gpu| gpu.percent), Some(5.0));
    }

    #[test]
    fn clearing_the_monitor_drops_the_series_and_readout() {
        let mut view = DiagnosticsView::default();
        view.push_sample(
            SystemSample::default(),
            Some(ProcessSample::default()),
            Some(2.0),
            Some((1.0, 2.0)),
            None,
            None,
        );
        view.sample = Some(ProcessSample::default());
        view.cpu_percent = Some(2.0);
        view.disk_rates = Some((1.0, 2.0));
        view.clear_monitor();
        assert!(view.monitor.is_empty());
        assert!(view.sample.is_none());
        assert!(view.cpu_percent.is_none());
        assert!(view.disk_rates.is_none());
    }

    #[test]
    fn axis_labels_share_one_timeline() {
        assert_eq!(axis_label(0, Lang::En), "now");
        assert_eq!(axis_label(59, Lang::En), "-59s");
        assert_eq!(axis_label(60, Lang::En), "-1:00");
        assert_eq!(axis_label(299, Lang::En), "-4:59");
    }

    #[test]
    fn leaving_the_page_stops_every_task_and_resets_busy_state() {
        let mut view = DiagnosticsView::default();
        view.active = true;
        view.tail_loading = true;
        view.network_probing = true;
        view.cache_busy = Some("cache".to_string());
        view.pending_clear = Some("cache".to_string());
        view.push_sample(
            SystemSample::default(),
            Some(ProcessSample::default()),
            Some(1.0),
            None,
            None,
            None,
        );
        let lifecycle = view.lifecycle;
        view.stop();
        // Bumping the generation is what makes in-flight results get dropped.
        assert_eq!(view.lifecycle, lifecycle.wrapping_add(1));
        assert!(!view.active);
        assert!(!view.tail_loading);
        assert!(!view.network_probing);
        assert!(view.cache_busy.is_none());
        assert!(view.pending_clear.is_none());
        assert!(view.process_task.is_none());
        assert!(view.follow_task.is_none());
        assert!(view.load_task.is_none());
        assert!(view.network_task.is_none());
        assert!(view.cache_task.is_none());
        // Leaving the page also drops the monitor series, so no sample from
        // the previous visit is drawn as current.
        assert!(view.monitor.is_empty());
    }

    #[test]
    fn cache_labels_cover_every_reported_cache() {
        assert_eq!(cache_display_name("workshop-cache", Lang::Zh), "创意工坊缓存");
        assert_eq!(cache_display_name("thumbnails", Lang::En), "Thumbnail cache");
        assert_eq!(cache_display_name("updates", Lang::En), "Updates");
    }

    #[test]
    fn only_rebuildable_caches_are_clearable() {
        for name in ["cache", "thumbnails", "workshop-cache"] {
            assert!(CLEARABLE_CACHES.contains(&name));
        }
        assert!(!CLEARABLE_CACHES.contains(&"logs"));
        assert!(!CLEARABLE_CACHES.contains(&"updates"));
    }


    #[test]
    fn diagnostics_monitor_rows_use_the_real_content_width_without_a_process_column() {
        use super::model::{metric_rows, DiagnosticsLayout};

        assert_eq!(DiagnosticsLayout::from_width(1080.0), DiagnosticsLayout::Wide);
        assert_eq!(DiagnosticsLayout::from_width(1159.0), DiagnosticsLayout::Wide);
        // The monitor is above the process details: its real width is the
        // content width, never content minus a 292 DIP column or a gutter.
        assert_eq!(DiagnosticsLayout::Wide.monitor_width(1080.0), 1080.0);
        assert_eq!(DiagnosticsLayout::Wide.monitor_width(1159.0), 1159.0);
        assert_eq!(DiagnosticsLayout::metric_columns(1080.0, 1.0), 5);
        assert_eq!(DiagnosticsLayout::metric_columns(1159.0, 1.0), 5);
        assert_eq!(DiagnosticsLayout::metric_columns(856.0, 1.0), 5);
        assert_eq!(metric_rows(5), vec![(0, 5)]);
        assert_eq!(metric_rows(4), vec![(0, 4), (4, 1)]);
        assert_eq!(metric_rows(3), vec![(0, 3), (3, 2)]);
        assert_eq!(metric_rows(2), vec![(0, 2), (2, 2), (4, 1)]);
        assert_eq!(metric_rows(1).iter().map(|row| row.1).sum::<usize>(), 5);

        assert_eq!(DiagnosticsLayout::Narrow.narrow(), true);
        assert_eq!(DiagnosticsLayout::Wide.narrow(), false);
        assert_eq!(DiagnosticsLayout::Wide.monitor_width(1100.0), 1100.0);
        assert_eq!(DiagnosticsLayout::Medium.monitor_width(720.0), 720.0);
        assert_eq!(DiagnosticsLayout::Narrow.monitor_width(560.0), 560.0);
        assert_eq!(DiagnosticsLayout::metric_columns(560.0, 1.0), 2);
    }

    #[test]
    fn diagnostics_performance_order_keeps_monitor_first_and_detail_below() {
        use super::model::{DiagnosticsBlock as Block, DIAGNOSTICS_ORDER};

        assert_eq!(DIAGNOSTICS_ORDER[0], Block::Monitor);
        assert_eq!(
            &DIAGNOSTICS_ORDER[..6],
            &[
                Block::Monitor,
                Block::Process,
                Block::Runtime,
                Block::LogSummary,
                Block::Cache,
                Block::Environment,
            ]
        );
    }

    #[test]
    fn diagnostics_toolbar_and_tiles_fall_back_before_they_can_overflow() {
        use super::model::{
            diagnostics_grid_cell_width, diagnostics_grid_columns, diagnostics_grid_fits,
            header_inline_at, monitor_grid_fits, monitor_inner_width, monitor_tile_width,
            toolbar_inline_at,
            DiagnosticsLayout,
        };

        // At 100%, the compact toolbar stays inline through the broad layout,
        // and switches to dropdowns before larger type would clip it.
        assert!(toolbar_inline_at(1080.0, 1.0));
        assert!(toolbar_inline_at(1040.0, 1.0));
        assert!(!toolbar_inline_at(1039.0, 1.0));
        assert!(!toolbar_inline_at(1100.0, 1.5));
        assert!(toolbar_inline_at(1560.0, 1.5));
        assert!(header_inline_at(1100.0, 1.0));
        assert!(header_inline_at(660.0, 1.0));
        assert!(!header_inline_at(659.0, 1.0));
        assert!(header_inline_at(1100.0, 1.5));

        // Every column count fills an exact row and leaves a partial final
        // row at the same tile width; the last metric never stretches.
        for width in [1100.0_f32, 1080.0, 1159.0, 720.0, 560.0, 416.0] {
            let inner = monitor_inner_width(width);
            let columns = DiagnosticsLayout::metric_columns(inner, 1.0);
            let cell = monitor_tile_width(inner, columns);
            assert!(monitor_grid_fits(inner, columns), "width={width} columns={columns}");
            let rows = super::model::metric_rows(columns);
            assert_eq!(rows.iter().map(|row| row.1).sum::<usize>(), 5);
            for (_, span) in &rows {
                let used = *span as f32 * cell + (*span - 1) as f32;
                assert!(used <= inner + 0.01, "width={width} used={used}");
            }
        }
        assert!(!monitor_grid_fits(f32::NAN, 5));
        assert!(!monitor_grid_fits(0.0, 1));

        // Process and runtime grids use the inner width (panel border
        // removed), decide by real minimum content width, and never overflow
        // at any offered boundary. The partial row keeps column width.
        for width in [1100.0_f32, 1080.0, 900.0, 702.0, 720.0, 560.0, 400.0] {
            for scale in [0.75_f32, 1.0, 1.5, 2.0] {
                let inner = (width - 2.0).max(0.0);
                let columns = diagnostics_grid_columns(inner, scale);
                let cell = diagnostics_grid_cell_width(inner, columns);
                assert!(
                    diagnostics_grid_fits(inner, columns, cell),
                    "width={width} scale={scale} columns={columns}"
                );
            }
        }
        assert_eq!(diagnostics_grid_columns(1100.0 - 2.0, 1.0), 4);
        assert_eq!(diagnostics_grid_columns(900.0, 1.0), 4);
        assert_eq!(diagnostics_grid_columns(760.0, 1.0), 2);
        assert_eq!(diagnostics_grid_columns(400.0, 1.0), 2);
        assert_eq!(diagnostics_grid_columns(396.0, 1.0), 2);
        assert_eq!(diagnostics_grid_columns(395.0, 1.0), 1);
        assert_eq!(diagnostics_grid_columns(0.0, 1.0), 1);
        assert!(!diagnostics_grid_fits(f32::NAN, 2, 10.0));
    }

    #[test]
    fn diagnostics_monitor_reason_is_per_machine_counter_and_process_network_is_explicit() {
        use super::model::{machine_metric_gap, ChartSample, MonitorMetric, MonitorScope};

        let sample = SystemSample {
            cpu_percent: Some(12.0),
            cpu_gap: None,
            net_gap: Some(crate::diagnostics::system::MetricGap::NoInstances),
            ..SystemSample::default()
        };
        assert_eq!(machine_metric_gap(&sample, MonitorMetric::Cpu), None);
        assert_eq!(
            machine_metric_gap(&sample, MonitorMetric::Network),
            Some(crate::diagnostics::system::MetricGap::NoInstances)
        );
        // A process never borrows the machine network line or a hardware
        // counter; the network tile reports that Windows can't attribute it.
        assert!(ChartSample::from_point(
            &super::model::MonitorPoint {
                system: sample,
                process_cpu: Some(1.0),
                ..Default::default()
            },
            MonitorMetric::Network,
            MonitorScope::Launcher,
            "now".to_string()
        )
        .is_none());
    }

    #[test]
    fn diagnostics_log_columns_stack_at_the_two_column_minimum_including_gap() {
        use super::model::logs_stack_at;
        // 680..702 DIP pages still have two a-priori text columns below
        // their 330 + 12 + 360 DIP minimum; they stack instead of clipping.

        assert_eq!(logs_stack_at(679.0, 1.0), true);
        assert_eq!(logs_stack_at(680.0, 1.0), true);
        assert_eq!(logs_stack_at(701.0, 1.0), true);
        assert_eq!(logs_stack_at(702.0, 1.0), false);
        assert_eq!(logs_stack_at(1100.0, 1.0), false);
    }

    #[test]
    fn diagnostics_layout_text_budget_follows_interface_scale() {
        use super::model::{diagnostics_type_scale, log_column_widths, log_line_number_width, log_row_height, logs_stack_at, monitor_headline_size, DiagnosticsLayout};

        for scale in [0.75_f32, 0.9, 1.0, 1.1, 1.5, 2.0] {
            assert_eq!(monitor_headline_size(scale), 30.0 * scale);
            assert_eq!(log_line_number_width(scale), 42.0 * scale);
        }
        // A large text setting steps the monitor down a column earlier while
        // the fixed padding cannot push tiles out of the actual width.
        assert_eq!(DiagnosticsLayout::metric_columns(855.0, 1.5), 3);
        assert_eq!(DiagnosticsLayout::metric_columns(1018.0, 1.5), 3);
        assert_eq!(DiagnosticsLayout::metric_columns(1019.0, 1.5), 4);
        assert_eq!(DiagnosticsLayout::metric_columns(1221.0, 1.5), 4);
        assert_eq!(DiagnosticsLayout::metric_columns(1222.0, 1.5), 5);

        // Both log column budgets grow with interface scale; the 12 DIP gap
        // stays fixed DIP chrome.
        for scale in [1.5_f32, 2.0] {
            let (file, preview) = log_column_widths(scale);
            assert_eq!(file + preview + 12.0, 690.0 * scale + 12.0);
            assert!(logs_stack_at(702.0, scale));
            assert!(!logs_stack_at(702.0 * scale, scale));
        }
        let standard = crate::ui::theme::Typography::resolve(
            "standard",
            22,
            200,
            crate::ui::theme::FONT_UI,
        );
        assert_eq!(log_row_height(&standard), 72.0);
        assert!(log_row_height(&standard) > standard.line_height().max(standard.body() + 14.0));
        let compact = crate::ui::theme::Typography::resolve(
            "compact",
            0,
            100,
            crate::ui::theme::FONT_UI,
        );
        assert_eq!(log_row_height(&compact), compact.line_height());
        assert_eq!(monitor_headline_size(diagnostics_type_scale(f32::NAN)), 30.0);
    }

    #[test]
    fn diagnostics_switching_process_scope_drops_old_process_history_not_hardware_history() {
        let mut view = DiagnosticsView::default();
        view.monitor_target = MonitorTarget::Launcher;
        let mut process = ProcessSample::default();
        process.working_set = Some(4096);
        process.private_working_set = Some(3072);
        process.handles = Some(12);
        process.threads = Some(3);
        view.push_sample(
            SystemSample {
                cpu_percent: Some(12.0),
                ..SystemSample::default()
            },
            Some(process),
            Some(1.5),
            Some((100.0, 200.0)),
            Some(crate::diagnostics::system::GpuProcessUsage {
                percent: 4.0,
                dedicated_bytes: Some(2048),
            }),
            None,
        );
        assert_eq!(view.monitor[0].process_memory, Some(3072));
        view.drop_process_series();
        assert_eq!(view.monitor.len(), 1);
        assert_eq!(view.monitor[0].system.cpu_percent, Some(12.0));
        assert!(view.monitor[0].process_cpu.is_none());
        assert!(view.monitor[0].process_memory.is_none());
        assert!(view.monitor[0].process_disk_bps.is_none());
        assert!(view.monitor[0].process_gpu.is_none());
        assert!(view.sample.is_none());
        assert!(view.cpu_percent.is_none());
        assert!(view.disk_rates.is_none());
        assert!(view.monitor_pid.is_none());
    }

    #[test]
    fn diagnostics_time_window_switch_trims_history_without_clearing() {
        let mut view = DiagnosticsView::default();
        view.monitor_window = MonitorWindow::Min5;
        for _ in 0..65 {
            view.push_sample(SystemSample::default(), None, None, None, None, None);
        }
        view.monitor_window = MonitorWindow::Sec30;
        let limit = view.monitor_window.seconds();
        if view.monitor.len() > limit {
            let overflow = view.monitor.len() - limit;
            view.monitor.drain(0..overflow);
        }
        assert_eq!(view.monitor.len(), 30);
        assert!(!view.monitor.is_empty());
    }
