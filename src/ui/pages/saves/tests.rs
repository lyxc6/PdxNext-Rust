//! Saves page policy tests.

use super::state::{EmptyListState, SavesChrome};
use super::{AppView, AutoScanGate, Row, SortKey};
use crate::saves::SaveScanState;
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

    #[test]
    fn game_dates_sort_numerically_not_as_text() {
        let mut rows = vec![
            row("medieval", "2026-01-01T00:00:00Z", 1, "1066.9.29"),
            row("early", "2026-01-01T00:00:00Z", 1, "867.1.1"),
            row("late", "2026-01-01T00:00:00Z", 1, "1200.1.1"),
            row("unknown", "2026-01-01T00:00:00Z", 1, ""),
        ];
        AppView::sort_rows(&mut rows, SortKey::GameDateNewest);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        // "867" is a later string than "1066" but an earlier year.
        assert_eq!(names, ["late", "medieval", "early", "unknown"]);
    }

    #[test]
    fn equal_sort_keys_fall_back_to_the_row_id() {
        let mut rows = vec![
            row("b", "2026-01-01T00:00:00Z", 5, ""),
            row("a", "2026-01-01T00:00:00Z", 5, ""),
        ];
        for key in [
            SortKey::ModifiedNewest,
            SortKey::SizeLargest,
            SortKey::GameDateNewest,
        ] {
            rows.reverse();
            AppView::sort_rows(&mut rows, key);
            assert_eq!(rows[0].name, "a", "unstable order for {key:?}");
        }
    }

    fn chrome(
        has_rows: bool,
        all_empty: bool,
        has_query: bool,
        settled: bool,
        has_error: bool,
    ) -> SavesChrome {
        SavesChrome {
            has_rows,
            all_empty,
            has_query,
            settled,
            has_error,
        }
    }

    #[test]
    fn empty_page_collapses_and_hides_row_only_controls() {
        let collapsed = chrome(false, true, false, true, false);
        assert!(collapsed.collapsed_empty());
        assert!(!collapsed.section_empty());
        assert!(!collapsed.show_sort());
        assert!(!collapsed.show_detail_column());
        assert!(!collapsed.show_clear_search());
    }

    #[test]
    fn loading_and_error_keep_the_normal_chrome() {
        let loading = chrome(false, true, false, false, false);
        assert!(!loading.collapsed_empty());
        assert!(loading.section_empty());
        assert!(!loading.show_sort());
        assert!(!loading.show_detail_column());

        let failed = chrome(false, true, false, true, true);
        assert!(!failed.collapsed_empty());
        assert!(failed.section_empty());
        assert!(!failed.show_sort());
        assert!(!failed.show_detail_column());
    }

    #[test]
    fn stored_backups_keep_the_tabs_available_when_local_list_is_empty() {
        let backups_only = chrome(false, false, false, true, false);
        assert!(!backups_only.collapsed_empty());
        assert!(backups_only.section_empty());
        assert!(!backups_only.show_sort());
        assert!(!backups_only.show_detail_column());
    }

    #[test]
    fn filtered_empty_keeps_clear_search_and_hides_sort_and_detail_placeholder() {
        let filtered = chrome(false, false, true, true, false);
        assert!(!filtered.collapsed_empty());
        assert!(filtered.section_empty());
        assert!(filtered.show_clear_search());
        assert!(!filtered.show_sort());
        assert!(!filtered.show_detail_column());
    }

    #[test]
    fn rows_present_restore_sort_clear_search_and_detail_column() {
        let with_rows = chrome(true, false, true, true, false);
        assert!(!with_rows.collapsed_empty());
        assert!(!with_rows.section_empty());
        assert!(!with_rows.show_clear_search());
        assert!(with_rows.show_sort());
        assert!(with_rows.show_detail_column());
    }

    #[test]
    fn empty_state_wording_separates_missing_directory_from_read_failure() {
        let empty = chrome(false, false, false, true, false);
        assert_eq!(
            empty.empty_state(SaveScanState::NoDirectory),
            EmptyListState::DirectoryMissing
        );
        assert_eq!(
            empty.empty_state(SaveScanState::Failed),
            EmptyListState::ReadFailed
        );
        assert_eq!(
            empty.empty_state(SaveScanState::Empty),
            EmptyListState::NoSaves
        );
        assert_ne!(
            empty.empty_state(SaveScanState::NoDirectory),
            empty.empty_state(SaveScanState::Failed),
            "a missing folder and a failed read must never share wording"
        );
    }

    #[test]
    fn a_search_query_wins_over_directory_and_failure_explanations() {
        let filtered = chrome(false, false, true, true, false);
        assert_eq!(
            filtered.empty_state(SaveScanState::NoDirectory),
            EmptyListState::NoMatch
        );
        assert_eq!(
            filtered.empty_state(SaveScanState::Failed),
            EmptyListState::NoMatch
        );
    }