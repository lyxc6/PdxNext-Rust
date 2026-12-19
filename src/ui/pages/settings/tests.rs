    // Narrow imports keep the `#[test]` expansion small enough; the module
    // scope is far too wide to glob import here.
    use super::helpers::{settings_form_narrow, settings_nav_compact};
    use super::inputs::section_motion_seed;
    use super::model::{SettingsSection, SECTION_TRAVEL, SETTINGS_NAV_ORDER};
    use super::prelude::Lang;
    use super::theme_model::{
        palette_theme_colors, parse_theme_color, theme_contrast_warnings, theme_to_palette,
        unique_theme_name, ThemeToken,
    };
    use crate::store::{CustomTheme, ThemeMode};
    use std::collections::BTreeMap;

    fn close(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() < 0.001
    }

    /// The stacking threshold is 520 DIP of form width, so these content widths
    /// stay on the same side of it whatever the current density padding is.
    #[test]
    fn the_form_stacks_only_when_it_is_narrower_than_the_spec() {
        assert!(!settings_form_narrow(800.0, false));
        assert!(!settings_form_narrow(1920.0, false));
        assert!(settings_form_narrow(480.0, true));
        assert!(!settings_form_narrow(560.0, true));
        assert!(!settings_nav_compact(900.0));
        assert!(settings_nav_compact(899.0));
        assert!(SettingsSection::General.is_local());
    }

    #[test]
    fn every_settings_category_is_listed_once_in_order() {
        for (index, section) in SETTINGS_NAV_ORDER.iter().enumerate() {
            assert_eq!(section.index(), index);
            assert_eq!(
                SETTINGS_NAV_ORDER
                    .iter()
                    .filter(|other| *other == section)
                    .count(),
                1
            );
            assert!(!section.label(Lang::Zh).is_empty());
            assert!(!section.label(Lang::En).is_empty());
        }
        for section in &SETTINGS_NAV_ORDER[..6] {
            assert!(section.is_local());
        }
        for section in &SETTINGS_NAV_ORDER[6..] {
            assert!(!section.is_local());
        }
    }


    #[test]
    fn a_settled_category_switch_starts_in_the_new_direction() {
        let (from, offset) = section_motion_seed(1.0, 0.0, SECTION_TRAVEL, -1.0);
        assert!(close(from, 0.0));
        assert!(close(offset, -SECTION_TRAVEL));
    }

    #[test]
    fn an_interrupted_category_switch_keeps_its_painted_state() {
        let (from, offset) = section_motion_seed(0.6, 0.0, SECTION_TRAVEL, -1.0);
        assert!(close(from, 0.6));
        assert!(close(offset, SECTION_TRAVEL * 0.4));

        let (from, offset) = section_motion_seed(0.72, from, offset, 1.0);
        assert!(close(from, 0.72));
        assert!(close(offset, SECTION_TRAVEL * 0.4 * 0.7));
    }

    #[test]
    fn theme_colours_round_trip_through_the_palette() {
        let colors = BTreeMap::from([
            ("bg".to_string(), "#101114".to_string()),
            ("sidebar".to_string(), "#15161a".to_string()),
            ("surface".to_string(), "#1b1c21".to_string()),
            ("text".to_string(), "#f5f5f7".to_string()),
            ("muted".to_string(), "#b0b3bc".to_string()),
            ("accent".to_string(), "#7c8cf8".to_string()),
            ("border".to_string(), "#3c3f47".to_string()),
        ]);
        let theme = CustomTheme::new("Mine", ThemeMode::Dark, colors);
        let palette = theme_to_palette(&theme);
        let stored = palette_theme_colors(&palette);
        assert_eq!(stored.get("bg").map(String::as_str), Some("#101114"));
        assert_eq!(stored.get("surface").map(String::as_str), Some("#1b1c21"));
        assert_eq!(stored.get("accent").map(String::as_str), Some("#7c8cf8"));
    }

    #[test]
    fn theme_hex_parsing_accepts_store_colours() {
        assert_eq!(parse_theme_color("#abc"), Some(0xAA_BB_CC));
        assert_eq!(parse_theme_color("#11223344"), Some(0x11_22_33));
        assert_eq!(parse_theme_color("red"), None);
    }

    #[test]
    fn low_contrast_theme_pairs_are_reported() {
        let mut theme = CustomTheme::new("Low", ThemeMode::Dark, BTreeMap::new());
        ThemeToken::Text.set(&mut theme, "#202020");
        ThemeToken::Background.set(&mut theme, "#1e1f24");
        let warnings = theme_contrast_warnings(&theme);
        assert!(warnings
            .iter()
            .any(|warning| warning.pair.0 == "文字 / 背景"));
    }

    #[test]
    fn theme_names_do_not_collide() {
        let themes = vec![
            CustomTheme::new("Mine", ThemeMode::Dark, BTreeMap::new()),
            CustomTheme::new("Mine", ThemeMode::Light, BTreeMap::new()),
        ];
        assert_eq!(unique_theme_name(&themes, "Mine"), "Mine 2");
        assert_eq!(unique_theme_name(&themes, "Other"), "Other");
    }
