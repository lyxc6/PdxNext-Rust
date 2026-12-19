//! Saves page policy tests.

use super::{AppView, AutoScanGate, Row, SortKey};
use std::path::PathBuf;


    fn row(name: &str, time: &str, size: u64, date: &str) -> Row {
        Row {
            id: name.to_string(),
            name: name.to_string(),
            time: time.to_string(),
            size,
            date: date.to_string(),
            version: String::new(),
            player: String::new(),
            country: String::new(),
            path: PathBuf::new(),
            backup_path: None,
            backed_up: false,
            damaged: false,
            damaged_reason: None,
        }
    }

    #[test]
    fn running_game_defers_and_resumes_with_one_merged_scan() {
        let mut gate = AutoScanGate::new();
        assert!(gate.request(), "the first scan runs while idle");
        assert!(!gate.set_game_running(true), "nothing is pending yet");
        assert!(!gate.request(), "running game defers automatic scans");
        assert!(!gate.request(), "repeat requests stay deferred");
        assert!(gate.deferred());
        assert!(gate.set_game_running(false), "exit flushes one catch-up");
        assert!(!gate.deferred());
        assert!(gate.request(), "the next request runs normally");
    }

    #[test]
    fn auto_scan_off_defers_until_enabled_again() {
        let mut gate = AutoScanGate::new();
        gate.set_auto_scan(false);
        assert!(!gate.request());
        assert!(gate.deferred());
        assert!(gate.set_auto_scan(true));
        assert!(!gate.deferred());
        assert!(gate.request());
    }

    #[test]
    fn exit_does_not_flush_while_auto_scan_is_off() {
        let mut gate = AutoScanGate::new();
        gate.set_auto_scan(false);
        gate.set_game_running(true);
        assert!(!gate.request());
        assert!(!gate.set_game_running(false), "still disabled");
        assert!(gate.deferred());
        assert!(gate.set_auto_scan(true), "enabling flushes the deferred scan");
    }

    #[test]
    fn nothing_is_deferred_without_a_request() {
        let mut gate = AutoScanGate::new();
        gate.set_game_running(true);
        assert!(!gate.set_game_running(false));
        assert!(!gate.deferred());
    }

    #[test]
    fn unknown_game_dates_sort_last() {
        let mut rows = vec![
            row("a", "2026-01-01T00:00:00Z", 1, ""),
            row("b", "2026-01-01T00:00:00Z", 1, "1066-09-15"),
            row("c", "2026-01-01T00:00:00Z", 1, "1200-01-01"),
        ];
        AppView::sort_rows(&mut rows, SortKey::GameDateNewest);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["c", "b", "a"]);
    }

    #[test]
    fn names_sort_case_insensitively() {
        let mut rows = vec![
            row("beta", "2026-01-01T00:00:00Z", 1, ""),
            row("Alpha", "2026-01-01T00:00:00Z", 1, ""),
        ];
        AppView::sort_rows(&mut rows, SortKey::NameAsc);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "beta"]);
    }

    #[test]
    fn size_sort_puts_the_largest_first() {
        let mut rows = vec![
            row("small", "2026-01-01T00:00:00Z", 10, ""),
            row("large", "2026-01-01T00:00:00Z", 900, ""),
        ];
        AppView::sort_rows(&mut rows, SortKey::SizeLargest);
        assert_eq!(rows[0].name, "large");
    }

    #[test]
    fn modified_time_sorts_both_directions() {
        let mut rows = vec![
            row("old", "2020-01-01T00:00:00Z", 1, ""),
            row("new", "2026-01-01T00:00:00Z", 1, ""),
        ];
        AppView::sort_rows(&mut rows, SortKey::ModifiedNewest);
        assert_eq!(rows[0].name, "new");
        AppView::sort_rows(&mut rows, SortKey::ModifiedOldest);
        assert_eq!(rows[0].name, "old");
    }

    #[test]
    fn descending_name_and_ascending_size_are_the_mirror() {
        let mut rows = vec![
            row("alpha", "2026-01-01T00:00:00Z", 50, ""),
            row("zeta", "2026-01-01T00:00:00Z", 10, ""),
        ];
        AppView::sort_rows(&mut rows, SortKey::NameDesc);
        assert_eq!(rows[0].name, "zeta");
        AppView::sort_rows(&mut rows, SortKey::SizeSmallest);
        assert_eq!(rows[0].name, "zeta");
    }
