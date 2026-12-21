//! Offline Workshop filter catalog lookup and draft-selection rules.

use super::catalog_data::{self as catalog, CatalogGame};
use crate::workshop::online::{FilterGroup, FilterOption};

pub fn game(app_id: u32) -> Option<&'static CatalogGame> {
    catalog::CATALOG.iter().find(|game| game.app_id == app_id)
}

/// Convert the static catalog into runtime rows. A game with no verified
/// groups returns an empty list rather than inventing generic tags.
pub fn filter_groups(app_id: u32, zh: bool) -> Vec<FilterGroup> {
    game(app_id)
        .map(|game| {
            game.groups
                .iter()
                .map(|group| FilterGroup {
                    title: if zh { group.title_zh } else { group.title_en }.to_string(),
                    options: group
                        .options
                        .iter()
                        .map(|option| FilterOption {
                            value: option.value.to_string(),
                            label: if zh { option.label_zh } else { option.label_en }.to_string(),
                            app_id: None,
                        })
                        .collect(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Days Steam actually accepts for a game browse request. An empty slice
/// means Steam offers no time filter on that app's browse page.
pub fn time_windows(app_id: u32) -> &'static [i32] {
    game(app_id).map(|game| game.time_windows).unwrap_or(&[])
}

/// Apply a changed game id to the persistent draft selection. Any group or
/// tag that is not part of the new game's verified catalog is dropped; a
/// selected time window survives only when the new game also offers it.
pub fn retain_valid_selection_for(
    app_id: u32,
    selected_tags: &mut Vec<String>,
    days: &mut Option<i32>,
) {
    let groups = filter_groups(app_id, false);
    let valid: Vec<&str> = groups
        .iter()
        .flat_map(|group| group.options.iter())
        .filter(|option| option.app_id.is_none())
        .map(|option| option.value.as_str())
        .collect();
    selected_tags.retain(|tag| valid.contains(&tag.as_str()));
    // A window is only usable when this app's verified catalog still has a
    // time-window experience. Unknown apps and empty catalogs cannot keep a
    // stale window from the previous game.
    if groups.is_empty() || !time_windows(app_id).contains(&days.unwrap_or(-1)) {
        *days = None;
    }
}

/// Group indices already selected in the current draft, in display order,
/// used by the filter button's "已选 N" counter.
pub fn selected_option_count(selected_tags: &[String], required_app_ids: &[u32]) -> usize {
    selected_tags.len() + required_app_ids.len()
}

/// Normalize a pending filter draft when Apply is pressed. Apply assigns the
/// draft to the committed filters, closes the panel, and callers request page
/// one. Clear only clears the draft; committed filters stay intact until the
/// user presses Apply, so dismissing the panel never mutates results.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilterDraft {
    pub tags: Vec<String>,
    pub required_app_ids: Vec<u32>,
    pub days: Option<i32>,
}

impl FilterDraft {
    pub fn from_committed(tags: &[String], required_app_ids: &[u32], days: Option<i32>) -> Self {
        let mut draft = Self {
            tags: tags.to_vec(),
            required_app_ids: required_app_ids.to_vec(),
            days,
        };
        draft.normalize();
        draft
    }

    pub fn normalize(&mut self) {
        self.tags.sort();
        self.tags.dedup();
        self.required_app_ids.sort_unstable();
        self.required_app_ids.dedup();
    }

    pub fn clear(&mut self) {
        self.tags.clear();
        self.required_app_ids.clear();
        self.days = None;
    }
}

/// Toggle one option in the pending draft instead of mutating the committed
/// request immediately. This is the multi-select behavior of a filter group.
pub fn toggle_draft_option(
    draft: &mut FilterDraft,
    value: &str,
    app_id: Option<u32>,
    checked: bool,
) {
    if let Some(app_id) = app_id {
        draft.required_app_ids.retain(|id| *id != app_id);
        if checked {
            draft.required_app_ids.push(app_id);
        }
    } else {
        draft.tags.retain(|tag| tag != value);
        if checked {
            draft.tags.push(value.to_string());
        }
    }
    draft.normalize();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_workshop_app_is_covered_without_inventing_groups() {
        for app_id in [
            1158310, 529340, 281990, 236850, 3450310, 394360, 859580, 255710, 203770, 233450,
            1669000, 718850, 464920, 3215050, 684450, 983870, 1622900, 1268590, 604540, 1380910,
        ] {
            assert!(game(app_id).is_some(), "missing catalog game {app_id}");
            assert_eq!(time_windows(app_id), catalog::COMMON_TIME_WINDOWS);
        }
        assert!(game(999_999).is_none());
        assert!(filter_groups(999_999, true).is_empty());
    }

    #[test]
    fn ck3_uses_steam_raw_tag_values_and_chinese_labels() {
        let groups = filter_groups(1158310, true);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].title, "类别");
        let map = groups[0]
            .options
            .iter()
            .find(|option| option.value == "Map")
            .unwrap();
        assert_eq!((map.value.as_str(), map.label.as_str()), ("Map", "地图"));
        assert!(
            groups[0]
                .options
                .iter()
                .any(|option| option.value == "Balance")
        );
        assert!(
            groups[0]
                .options
                .iter()
                .any(|option| option.value == "Total Conversion")
        );
        assert_eq!(groups[1].title, "兼容版本");
        assert!(
            groups[1]
                .options
                .iter()
                .any(|option| option.value == "1.18 'Crane'")
        );
        let english = filter_groups(1158310, false);
        assert!(
            english[0]
                .options
                .iter()
                .any(|option| option.label == "Map")
        );
    }

    #[test]
    fn v3_and_cities_groups_stay_distinct() {
        let v3 = filter_groups(529340, false);
        assert!(v3.iter().any(|group| group.title == "Update Compatibility"));
        assert!(
            v3.iter()
                .flat_map(|group| &group.options)
                .any(|option| option.value == "Economy and Buildings")
        );
        let cities = filter_groups(255710, true);
        assert_eq!(
            cities
                .iter()
                .map(|group| group.title.as_str())
                .collect::<Vec<_>>(),
            ["类别", "资产", "其他"]
        );
        assert!(cities[1].options.iter().any(
            |option| option.value == "Residential High Eco" && option.label == "生态高密度住宅"
        ));
    }

    #[test]
    fn games_without_declared_groups_do_not_get_fabricated_rows() {
        assert!(filter_groups(203770, true).is_empty());
        assert!(filter_groups(684450, false).is_empty());
        assert!(filter_groups(1268590, true).is_empty());
    }

    #[test]
    fn catalog_has_no_duplicate_raw_values_within_a_group() {
        for game in catalog::CATALOG {
            for group in game.groups {
                let mut seen = std::collections::HashSet::new();
                for option in group.options {
                    assert!(!option.value.trim().is_empty(), "{} empty tag", game.title);
                    assert!(
                        seen.insert(option.value),
                        "{} duplicate {}",
                        game.title,
                        option.value
                    );
                }
            }
        }
    }

    #[test]
    fn multi_select_toggles_draft_without_mutating_committed_filters() {
        let committed = vec!["Balance".to_string()];
        let mut draft = FilterDraft::from_committed(&committed, &[], None);
        toggle_draft_option(&mut draft, "Culture", None, true);
        toggle_draft_option(&mut draft, "Map", None, true);
        toggle_draft_option(&mut draft, "Balance", None, false);
        assert_eq!(draft.tags, ["Culture", "Map"]);
        assert_eq!(committed, ["Balance"]);
        toggle_draft_option(&mut draft, "Map", None, false);
        assert_eq!(draft.tags, ["Culture"]);
    }

    #[test]
    fn clear_only_clears_the_draft_until_apply() {
        let mut draft = FilterDraft::from_committed(
            &["Balance".into(), "Culture".into()],
            &[3315550],
            Some(30),
        );
        draft.clear();
        assert!(draft.tags.is_empty());
        assert!(draft.required_app_ids.is_empty());
        assert_eq!(draft.days, None);
    }

    #[test]
    fn switching_games_drops_tags_the_new_catalog_does_not_verify() {
        let _ck3 = filter_groups(1158310, true);
        let mut tags = vec!["Balance".into(), "Culture".into(), "Overhaul".into()];
        let mut days = Some(30);
        retain_valid_selection_for(1158310, &mut tags, &mut days);
        assert_eq!(tags, ["Balance", "Culture"]);
        assert_eq!(days, Some(30));

        let mut tags = vec!["Balance".into()];
        let mut days = Some(30);
        retain_valid_selection_for(0, &mut tags, &mut days);
        assert!(tags.is_empty());
        assert_eq!(days, None);
    }

    #[test]
    fn selected_counter_is_the_committed_unique_count() {
        let draft = FilterDraft::from_committed(
            &["Culture".into(), "Culture".into(), "Map".into()],
            &[3315550, 3315550],
            None,
        );
        assert_eq!(
            selected_option_count(&draft.tags, &draft.required_app_ids),
            3
        );
    }
}
