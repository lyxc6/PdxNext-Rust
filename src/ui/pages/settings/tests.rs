    // Narrow imports keep the `#[test]` expansion small enough; the module
    // scope is far too wide to glob import here.
    use super::helpers::{
        font_choices, settings_form_narrow, settings_form_width, settings_nav_compact,
        settings_row_columns, settings_shell_width, LABEL_MIN_WIDTH, MIN_CONTROL_WIDTH,
        NARROW_FORM_WIDTH, PREFERRED_CONTROL_WIDTH, ROW_GAP,
    };
    use super::inputs::section_motion_seed;
    use super::model::{SettingsSection, SECTION_TRAVEL, SETTINGS_NAV_ORDER};
    use super::prelude::Lang;
    use super::theme_model::{
        delete_theme_from_repo, normalize_theme_draft, palette_from_theme, palette_theme_colors,
        parse_theme_color, publish_theme, save_theme_to_repo, theme_contrast_warnings,
        theme_to_palette, unique_theme_name, ThemeToken,
    };
    use crate::store::{CustomTheme, Store, ThemeMode};
    use crate::ui::palette::{self, Appearance, Palette};
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn close(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() < 0.001
    }

    /// The runtime palette is process-global; these tests run one at a time.
    fn palette_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    fn temp_root(label: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "pdxnext-theme-regression-{label}-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create isolated theme root");
        root
    }

    fn sample_custom_theme() -> CustomTheme {
        let mut theme = CustomTheme::new("Ocean Night", ThemeMode::Dark, BTreeMap::new());
        for (token, value) in [
            (ThemeToken::Background, "#15202b"),
            (ThemeToken::Sidebar, "#1b2733"),
            (ThemeToken::Card, "#22303d"),
            (ThemeToken::Text, "#f0f3f6"),
            (ThemeToken::SecondaryText, "#b9c2cc"),
            (ThemeToken::Accent, "#e0a64b"),
            (ThemeToken::Border, "#4c5d70"),
        ] {
            token.set(&mut theme, value);
        }
        theme
    }

    /// Derived tokens differ from the built-in dark palette for every key, so
    /// equality here proves they were rebuilt rather than left as defaults.
    fn assert_derived_tokens_were_rebuilt(restored: &Palette) {
        let dark = Palette::dark();
        assert_ne!(restored.topbar, dark.topbar);
        assert_ne!(restored.surface_hi, dark.surface_hi);
        assert_ne!(restored.surface_active, dark.surface_active);
        assert_ne!(restored.selected, dark.selected);
        assert_ne!(restored.border_soft, dark.border_soft);
        assert_ne!(restored.dim, dark.dim);
        assert_ne!(restored.accent_hover, dark.accent_hover);
        assert_ne!(restored.accent_soft, dark.accent_soft);
    }

    fn reset_palette() {
        palette::cancel_preview();
        palette::set_custom(None);
        palette::set_system_light(false);
        palette::set_appearance(Appearance::System);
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
    fn settings_layout_adapts_to_the_content_box_not_the_window() {
        for (content, compact, form) in [
            (400.0, true, 400.0),
            (520.0, true, 520.0),
            (560.0, true, 560.0),
            (720.0, true, 680.0),
            (899.0, true, 680.0),
            (900.0, false, 680.0),
            (1080.0, false, 680.0),
            (1100.0, false, 680.0),
            (1920.0, false, 680.0),
        ] {
            assert_eq!(settings_nav_compact(content), compact, "width {content}");
            assert_eq!(settings_form_width(content), form, "width {content}");
            assert!(settings_shell_width(content) <= content);
        }
        assert!(settings_form_narrow(520.0 - 0.1, true));
        assert!(!settings_form_narrow(520.0, true));
        assert!(settings_row_columns(519.9).2 == 0.0);
        assert_eq!(settings_row_columns(520.0).2, ROW_GAP);
    }

    #[test]
    fn shared_rows_keep_one_control_axis_without_overflow() {
        for width in [520.0, 560.0, 680.0] {
            let (label, control, gap) = settings_row_columns(width);
            assert!(label >= LABEL_MIN_WIDTH, "label too narrow at {width}");
            assert!(control >= MIN_CONTROL_WIDTH, "control too narrow at {width}");
            assert!(control <= PREFERRED_CONTROL_WIDTH);
            assert!((label + control + gap - width).abs() < 0.001);
        }
        // The available width is already DIP after the parent layout. Text
        // scaling changes glyph measure, not a second engineering-unit scale.
        for scale in [1.0_f32, 1.5, 2.0] {
            let available = 680.0 / scale;
            let (label, control, gap) = settings_row_columns(available);
            assert!(label <= available && control <= available);
            if available < NARROW_FORM_WIDTH {
                assert_eq!((label, control, gap), (available, available, 0.0));
            } else {
                assert!((label + control + gap - available).abs() < 0.001);
            }
        }
    }

    #[test]
    fn system_font_choices_follow_the_interface_language() {
        let names = vec!["Noto Sans".to_string()];
        let zh = font_choices(&names, "", true, Lang::Zh);
        let en = font_choices(&names, "", true, Lang::En);
        assert_eq!(zh[0].label, "系统默认");
        assert_eq!(en[0].label, "System default");
        let mono = font_choices(&names, "", false, Lang::Zh);
        assert_eq!(mono[0].label, "跟随系统等宽");
        assert!(mono.iter().all(|choice| !choice.label.contains(" / ")));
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
        assert_eq!(palette_from_theme(&stored), palette);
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

    #[test]
    fn all_seven_tokens_round_trip_through_the_restart_palette() {
        let mut theme = CustomTheme::new("Roundtrip", ThemeMode::Light, BTreeMap::new());
        for (token, value) in [
            (ThemeToken::Background, "#15202b"),
            (ThemeToken::Sidebar, "#1b2733"),
            (ThemeToken::Card, "#22303d"),
            (ThemeToken::Text, "#f0f3f6"),
            (ThemeToken::SecondaryText, "#b9c2cc"),
            (ThemeToken::Accent, "#e0a64b"),
            (ThemeToken::Border, "#4c5d70"),
        ] {
            token.set(&mut theme, value);
        }
        let live = theme_to_palette(&theme);
        let restored = palette_from_theme(&theme.colors);
        assert_eq!(live, restored);
        assert_eq!(restored.bg, 0x15_20_2b_ff);
        assert_eq!(restored.sidebar, 0x1b_27_33_ff);
        assert_eq!(restored.topbar, 0x1b_27_33_ff);
        assert_eq!(restored.surface, 0x22_30_3d_ff);
        assert_eq!(restored.text, 0xf0_f3_f6_ff);
        assert_eq!(restored.muted, 0xb9_c2_cc_ff);
        assert_eq!(restored.accent, 0xe0_a6_4b_ff);
        assert_eq!(restored.border, 0x4c_5d_70_ff);
    }
    #[test]
    fn derived_restart_colours_match_a_non_default_live_preview() {
        let mut theme = CustomTheme::new("Derived", ThemeMode::Light, BTreeMap::new());
        for (token, value) in [
            (ThemeToken::Background, "#f7f2e8"),
            (ThemeToken::Sidebar, "#ece1cf"),
            (ThemeToken::Card, "#fffaf2"),
            (ThemeToken::Text, "#2a2118"),
            (ThemeToken::SecondaryText, "#6b5c48"),
            (ThemeToken::Accent, "#b3541e"),
            (ThemeToken::Border, "#cbb99d"),
        ] {
            token.set(&mut theme, value);
        }
        let live = theme_to_palette(&theme);
        let restored = palette_from_theme(&theme.colors);
        assert_eq!(restored, live);
        assert_eq!(
            (restored.accent, restored.accent_hover, restored.selected),
            (live.accent, live.accent_hover, live.selected)
        );
        assert_eq!((restored.text, restored.bg), (live.text, live.bg));
        // The stored map only has the seven user tokens; every derived colour
        // must still be recomputed identically after a restart.
        for (name, derived) in [
            ("topbar", restored.topbar),
            ("surface_hi", restored.surface_hi),
            ("selected", restored.selected),
            ("accent_hover", restored.accent_hover),
            ("accent_soft", restored.accent_soft),
            ("dim", restored.dim),
            ("border_soft", restored.border_soft),
        ] {
            assert_ne!(derived, 0, "{name} must be derived");
        }
        assert_ne!(restored.accent_hover, restored.accent);
        assert_ne!(restored.surface_hi, restored.surface);
    }

    #[test]
    fn missing_tokens_fall_back_to_the_editor_defaults_on_restart() {
        let mut colors = BTreeMap::new();
        colors.insert("bg".to_string(), "#101114".to_string());
        colors.insert("unknown".to_string(), "#ff00ff".to_string());
        let restored = palette_from_theme(&colors);
        let mut theme = CustomTheme::new("Partial", ThemeMode::Dark, colors);
        assert_eq!(restored, theme_to_palette(&theme));
        assert_eq!(
            restored.text,
            parse_theme_color(ThemeToken::Text.fallback()).map(|c| (c << 8) | 0xff).unwrap()
        );
        theme.colors.insert("bg".to_string(), "not-a-color".to_string());
        let malformed = palette_from_theme(&theme.colors);
        assert_eq!(
            malformed.bg,
            parse_theme_color(ThemeToken::Background.fallback()).map(|c| (c << 8) | 0xff).unwrap()
        );
    }

    #[test]
    fn secondary_text_and_card_contrast_are_checked_at_the_spec_threshold() {
        let mut theme = CustomTheme::new("Contrast", ThemeMode::Dark, BTreeMap::new());
        ThemeToken::Background.set(&mut theme, "#1e1f24");
        ThemeToken::Card.set(&mut theme, "#2b2d33");
        // 5.1:1 on BG passes the old 3.0 secondary-text floor, but only
        // 4.24:1 on the card: the card pair must still warn at 4.5:1.
        ThemeToken::SecondaryText.set(&mut theme, "#8a8f99");
        let warnings = theme_contrast_warnings(&theme);
        assert!(warnings
            .iter()
            .all(|warning| warning.pair.0 != "次要文字 / 背景"));
        let card = warnings
            .iter()
            .find(|warning| warning.pair.0 == "次要文字 / 卡片")
            .expect("secondary text on cards must be checked");
        assert_eq!(card.minimum, 4.5);
        // Below 4.5:1 on the page background itself.
        ThemeToken::SecondaryText.set(&mut theme, "#7d828b");
        assert!(theme_contrast_warnings(&theme)
            .iter()
            .any(|warning| warning.pair.0 == "次要文字 / 背景"));
    }

    #[test]
    fn save_reopen_and_palette_from_theme_match_every_derived_preview_colour() {
        let _serial = palette_lock().lock().unwrap_or_else(|error| error.into_inner());
        reset_palette();
        let root = temp_root("roundtrip");
        let theme = sample_custom_theme();
        let previewed = theme_to_palette(&theme);
        assert_derived_tokens_were_rebuilt(&previewed);

        palette::preview(previewed.clone());
        assert_eq!(palette::effective(), previewed);

        {
            let store = Store::open(&root).expect("open isolated store");
            let snapshot = save_theme_to_repo(
                &store.repos().themes,
                theme.clone(),
                Lang::Zh,
            )
            .expect("save draft");
            let id = snapshot.selected.expect("saved theme selected");
            assert_eq!(snapshot.themes.len(), 1);
            assert_eq!(snapshot.themes[0].id, id);
        }

        // Reopen the same isolated SQLite file and read through the public repo.
        let reopened = Store::open(&root)
            .expect("reopen isolated store")
            .repos()
            .themes
            .selected()
            .expect("read selected theme")
            .expect("selected theme persisted");
        let restored = palette_from_theme(&reopened.colors);
        assert_eq!(restored, previewed, "restart must match the live preview");
        assert_eq!(restored, theme_to_palette(&reopened));
        assert_derived_tokens_were_rebuilt(&restored);
        for token in ThemeToken::ALL {
            let key = token.key();
            assert_eq!(
                (restored_field(&restored, key) >> 8) & 0x00FF_FFFF,
                parse_theme_color(token.color(&reopened))
                    .map(|c| c & 0x00FF_FFFF)
                    .unwrap_or(0),
                "token {key} must survive the save/reopen round trip"
            );
        }
        // The editor draft was not selected as a side effect of reopening.
        let _ = fs::remove_dir_all(&root);
        reset_palette();
    }

    fn restored_field(value: &Palette, key: &str) -> u32 {
        match key {
            "bg" => value.bg,
            "sidebar" => value.sidebar,
            "surface" => value.surface,
            "text" => value.text,
            "muted" => value.muted,
            "accent" => value.accent,
            "border" => value.border,
            _ => 0,
        }
    }

    #[test]
    fn cancelling_a_preview_restores_the_saved_theme_and_publish_drops_it() {
        let _serial = palette_lock().lock().unwrap_or_else(|error| error.into_inner());
        reset_palette();
        let saved_theme = sample_custom_theme();
        let saved = theme_to_palette(&saved_theme);
        publish_theme(Some(&saved_theme));
        assert_eq!(palette::effective(), saved);
        assert_eq!(palette::appearance(), Appearance::Custom);

        let mut candidate = saved_theme.clone();
        ThemeToken::Accent.set(&mut candidate, "#e05b6a");
        let previewed = palette_from_theme(&candidate.colors);
        assert_ne!(previewed, saved);
        palette::preview(previewed.clone());
        assert_eq!(palette::effective(), previewed);

        palette::cancel_preview();
        assert_eq!(palette::effective(), saved, "cancel restores the last saved theme");
        let shown = palette::effective();
        let derived = palette_theme_colors(&shown);
        assert_eq!(palette_from_theme(&derived), saved);
        reset_palette();
    }

    #[test]
    fn publishing_none_clears_the_preview_and_the_saved_palette() {
        let _serial = palette_lock().lock().unwrap_or_else(|error| error.into_inner());
        reset_palette();
        let theme = sample_custom_theme();
        publish_theme(Some(&theme));
        palette::preview(Palette::light());
        assert_eq!(palette::effective(), Palette::light());

        publish_theme(None);
        assert_eq!(palette::effective(), Palette::dark(), "None falls back to built-in dark");
        assert_eq!(palette::appearance(), Appearance::Custom);
        palette::set_appearance(Appearance::Light);
        assert_eq!(palette::effective(), Palette::light());
        reset_palette();
    }

    #[test]
    fn deleting_every_theme_clears_the_selection_and_after_publish_the_palette() {
        let _serial = palette_lock().lock().unwrap_or_else(|error| error.into_inner());
        reset_palette();
        let root = temp_root("delete");
        let store = Store::open(&root).expect("open isolated store");
        let repo = store.repos().themes;
        let saved = save_theme_to_repo(&repo, sample_custom_theme(), Lang::Zh)
            .expect("save first theme");
        let id = saved.selected.expect("selected id");
        let first = saved.themes[0].clone();
        publish_theme(Some(&first));
        assert_eq!(palette::effective(), theme_to_palette(&first));
        palette::preview(Palette::light());

        let after = delete_theme_from_repo(&repo, &id, Lang::Zh).expect("delete selected theme");
        assert!(after.themes.is_empty());
        assert!(after.selected.is_none());
        publish_theme(None);
        let reopened = Store::open(&root)
            .expect("reopen isolated store")
            .repos()
            .themes;
        assert!(reopened.selected().expect("selected read").is_none());
        assert!(reopened.list().expect("list read").is_empty());
        palette::set_appearance(Appearance::Light);
        assert_eq!(palette::effective(), Palette::light());
        let _ = fs::remove_dir_all(&root);
        reset_palette();
    }

    #[test]
    fn deleting_the_current_theme_falls_back_to_the_first_remaining_theme() {
        let _serial = palette_lock().lock().unwrap_or_else(|error| error.into_inner());
        reset_palette();
        let root = temp_root("delete-fallback");
        let store = Store::open(&root).expect("open isolated store");
        let repo = store.repos().themes;
        let first = save_theme_to_repo(&repo, sample_custom_theme(), Lang::Zh)
            .expect("save first");
        let first_id = first.selected.expect("first selected");
        let mut second_theme = sample_custom_theme();
        second_theme.name = "Sunset".to_string();
        ThemeToken::Accent.set(&mut second_theme, "#e05b6a");
        ThemeToken::Background.set(&mut second_theme, "#f4f5f7");
        ThemeToken::Card.set(&mut second_theme, "#ffffff");
        ThemeToken::Text.set(&mut second_theme, "#14151a");
        ThemeToken::SecondaryText.set(&mut second_theme, "#4a4d57");
        ThemeToken::Sidebar.set(&mut second_theme, "#eceef2");
        ThemeToken::Border.set(&mut second_theme, "#cbd0d8");
        let second = save_theme_to_repo(&repo, second_theme, Lang::Zh).expect("save second");
        let second_id = second.selected.expect("second selected");
        let second_theme = second.themes.iter().find(|t| t.id == second_id).unwrap().clone();
        publish_theme(Some(&second_theme));
        palette::preview(Palette::dark());

        let after = delete_theme_from_repo(&repo, &second_id, Lang::Zh).expect("delete second");
        assert_eq!(after.selected.as_deref(), Some(first_id.as_str()));
        assert_eq!(after.themes.len(), 1);
        assert_eq!(after.themes[0].id, first_id);
        assert_eq!(after.notice.as_ref().map(|notice| notice.1), Some(true));
        let remaining = after.themes[0].clone();
        publish_theme(Some(&remaining));
        assert_eq!(palette::effective(), theme_to_palette(&remaining));
        assert_eq!(palette::appearance(), Appearance::Custom);
        let _ = fs::remove_dir_all(&root);
        reset_palette();
    }

    #[test]
    fn invalid_drafts_and_unusable_ids_are_rejected_without_writing() {
        let root = temp_root("invalid");
        let store = Store::open(&root).expect("open isolated store");
        let repo = store.repos().themes;

        let mut empty_name = sample_custom_theme();
        empty_name.name = "   ".to_string();
        assert!(normalize_theme_draft(empty_name, Lang::Zh).is_err());
        assert!(save_theme_to_repo(&repo, CustomTheme::new("  ", ThemeMode::Dark, sample_custom_theme().colors), Lang::Zh).is_err());

        let mut bad_color = sample_custom_theme();
        bad_color.colors.insert("accent".to_string(), "not-a-colour".to_string());
        assert!(normalize_theme_draft(bad_color.clone(), Lang::Zh).is_err());
        assert!(save_theme_to_repo(&repo, bad_color, Lang::Zh).is_err());

        let mut bad_bg = sample_custom_theme();
        ThemeToken::Background.set(&mut bad_bg, "#12".to_string());
        assert!(normalize_theme_draft(bad_bg.clone(), Lang::Zh).is_err());
        assert!(save_theme_to_repo(&repo, bad_bg, Lang::Zh).is_err());

        assert!(repo.list().expect("list").is_empty(), "rejected drafts must not be written");

        // A valid save then an unknown id must leave the selection unchanged.
        let snapshot = save_theme_to_repo(&repo, sample_custom_theme(), Lang::Zh).expect("save valid");
        let id = snapshot.selected.expect("selected");
        assert!(!repo.select(Some("th-missing")).expect("select missing"));
        assert_eq!(repo.selected_id().expect("selected id").as_deref(), Some(id.as_str()));
        assert_eq!(repo.list().expect("list").len(), 1);

        // Mixed-case and short hex values are canonicalized, not rejected.
        let mut short = sample_custom_theme();
        short.name = "  Short Hex  ".to_string();
        for token in ThemeToken::ALL {
            token.set(&mut short, token.fallback().to_ascii_uppercase());
        }
        let normalized = normalize_theme_draft(short, Lang::En).expect("canonicalize");
        assert_eq!(normalized.name, "Short Hex");
        assert!(normalized.colors.values().all(|value| {
            value.starts_with('#') && value.len() == 7 && value == &value.to_ascii_lowercase()
        }));
        assert_eq!(normalized.mode, ThemeMode::Dark);
        let _ = fs::remove_dir_all(&root);
    }
