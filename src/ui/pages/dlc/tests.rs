//! DLC page tests.

use crate::contracts::DlcEntry;
use super::state::*;

    use std::path::PathBuf;

    fn entry(name: &str, description: &str, steam_id: Option<&str>, owned: Option<bool>) -> DlcEntry {
        DlcEntry {
            id: name.to_ascii_lowercase(),
            name: name.to_string(),
            description: description.to_string(),
            path: PathBuf::new(),
            relative_path: format!("{name}.dlc"),
            thumbnail_path: None,
            steam_id: steam_id.map(str::to_string),
            pops_id: name.to_string(),
            owned,
            content_state: String::new(),
            enabled: true,
            manageable: true,
            third_party: false,
        }
    }

    #[test]
    fn ownership_filters_keep_each_verdict_separate() {
        let rows = [
            entry("Owned", "", None, Some(true)),
            entry("Missing", "", None, Some(false)),
            entry("Offline", "", None, None),
        ];
        let visible = |filter: Filter| {
            rows.iter()
                .filter(|row| entry_visible(row, filter, "", None))
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(visible(Filter::All), vec!["Owned", "Missing", "Offline"]);
        assert_eq!(visible(Filter::Owned), vec!["Owned"]);
        assert_eq!(visible(Filter::NotOwned), vec!["Missing"]);
        assert_eq!(visible(Filter::Unknown), vec!["Offline"]);
    }

    #[test]
    fn search_matches_name_description_and_steam_id() {
        let row = entry("Tours & Tournaments", "Adds grand tours", Some("1158311"), None);
        assert!(entry_visible(&row, Filter::All, "tours", None));
        assert!(entry_visible(&row, Filter::All, "grand", None));
        assert!(entry_visible(&row, Filter::All, "1158311", None));
        assert!(entry_visible(&row, Filter::All, "盛大", Some("盛大巡游")));
        assert!(!entry_visible(&row, Filter::All, "stellaris", None));
        // A filter still applies to a matching query.
        assert!(!entry_visible(&row, Filter::Owned, "tours", None));
    }

    #[test]
    fn grid_columns_match_the_rendered_rows() {
        assert_eq!(grid_columns(false), 4);
        assert_eq!(grid_columns(true), 2);
    }

    #[test]
    fn translation_is_offered_only_for_non_chinese_copy() {
        assert!(needs_translation("Adds grand tours and tournaments"));
        assert!(!needs_translation("新增盛大巡游与锦标赛"));
        assert!(!needs_translation("  "));
    }

    #[test]
    fn paragraphs_split_on_blank_lines_and_keep_single_newlines() {
        assert_eq!(
            split_paragraphs("First line\nstill first\r\n\r\nSecond"),
            vec!["First line\nstill first".to_string(), "Second".to_string()]
        );
        assert!(split_paragraphs(" \n\n ").is_empty());
    }

    #[test]
    fn arrow_selection_starts_at_the_first_cover_and_clamps_at_the_edges() {
        assert_eq!(next_selection(None, -1, 5), Some(0));
        assert_eq!(next_selection(Some(0), -1, 5), Some(0));
        assert_eq!(next_selection(Some(2), 4, 5), Some(4));
        assert_eq!(next_selection(Some(4), 1, 5), Some(4));
        assert_eq!(next_selection(Some(3), -2, 5), Some(1));
        assert_eq!(next_selection(Some(1), 4, 5), Some(4));
        assert_eq!(next_selection(Some(1), 1, 0), None, "an empty filtered grid clears the selection");
    }

    #[test]
    fn cover_motion_only_runs_for_loaded_artwork_and_stays_stable() {
        let mut row = entry("American Dream", "", None, Some(true));
        assert_eq!(cover_motion_key(&row), None, "a placeholder does not fade");
        row.thumbnail_path = Some(PathBuf::from("cover-a.jpg"));
        let first = cover_motion_key(&row);
        assert_eq!(first, cover_motion_key(&row), "re-rendering does not replay");
        row.thumbnail_path = Some(PathBuf::from("cover-b.jpg"));
        assert_ne!(first, cover_motion_key(&row), "new artwork starts a new fade");
    }

    #[test]
    fn details_motion_replays_only_when_the_selection_changes() {
        let row = entry("Together for Victory", "", None, Some(true));
        assert_eq!(details_motion_key(&row), details_motion_key(&row));
        let mut toggled = row.clone();
        toggled.enabled = false;
        assert_eq!(
            details_motion_key(&row),
            details_motion_key(&toggled),
            "a switch change keeps the open panel"
        );
        let other = entry("Man the Guns", "", None, Some(true));
        assert_ne!(details_motion_key(&row), details_motion_key(&other));
    }
