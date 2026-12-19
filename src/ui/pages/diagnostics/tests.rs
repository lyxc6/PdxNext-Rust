    use super::helpers::{cache_display_name, format_size, format_size_parts};
    use super::model::{axis_label, MonitorWindow};
    use super::state::DiagnosticsView;
    use crate::diagnostics::runtime::{ProcessSample, CLEARABLE_CACHES};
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
                ProcessSample::default(),
                Some(1.0),
                Some((1024.0, 2048.0)),
            );
        }
        assert_eq!(view.monitor.len(), MonitorWindow::Sec30.seconds());
        let latest = view.monitor.last().expect("one sample");
        assert_eq!(latest.cpu, Some(1.0));
        assert_eq!(latest.read_bps, Some(1024.0));
        assert_eq!(latest.write_bps, Some(2048.0));
    }

    #[test]
    fn clearing_the_monitor_drops_the_series_and_readout() {
        let mut view = DiagnosticsView::default();
        view.push_sample(ProcessSample::default(), Some(2.0), Some((1.0, 2.0)));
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
        view.push_sample(ProcessSample::default(), Some(1.0), None);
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
