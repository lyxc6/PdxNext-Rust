#![cfg(test)]
use super::*;
use super::state::RefreshPolicy;
use super::state::PagePreferences;


#[cfg(test)]
mod tests {
    // Import only the items under test: a glob of the parent also brings in
    // GPUI's `test` attribute macro and makes `#[test]` recurse.
    use super::{PagePreferences, RefreshPolicy};
    use crate::ui::pages::achievements::render::detail_layout;
    use crate::ui::pages::achievements::text::{
        detail_language_is_fallback, detail_language_text, detail_source_text,
    };
    use crate::ui::pages::achievements::translation::translation_request_wanted;
    use crate::ui::shared::Lang;

    #[test]
    fn page_preferences_default_to_full_prewarm_and_after_exit() {
        let preferences: PagePreferences = serde_json::from_str("{}").unwrap();
        assert!(preferences.icon_prewarm);
        assert_eq!(preferences.refresh_policy, RefreshPolicy::AfterExit);
        assert_eq!(preferences.refresh_minutes, 30);
    }

    #[test]
    fn detail_source_and_language_fallback_are_explicit() {
        assert_eq!(
            detail_source_text("本地定义 · 游戏安装", "Crusader Kings III"),
            "本地定义 · 游戏安装 · Crusader Kings III"
        );
        assert_eq!(detail_source_text("", "Crusader Kings III"), "Crusader Kings III");
        assert!(detail_language_text(Lang::Zh, "english", false).contains("暂无中文"));
        assert!(!detail_language_is_fallback(Lang::Zh, "simp_chinese", false));
        assert!(!detail_language_is_fallback(Lang::En, "english", false));
        assert_eq!(detail_language_text(Lang::Zh, "simp_chinese", true), "简体中文");
    }

    #[test]
    fn detail_is_a_right_drawer_below_1040_and_a_side_column_above() {
        let narrow = detail_layout(true, 900.0, 650.0);
        assert!(!narrow.side_by_side);
        assert!((narrow.drawer_width - 380.0).abs() < 0.01);
        let edge = detail_layout(false, 1039.0, 900.0);
        assert!(!edge.side_by_side);
        let wide = detail_layout(false, 1040.0, 1000.0);
        assert!(wide.side_by_side);
        assert!((wide.detail_width - 300.0).abs() < 0.01);
        let small = detail_layout(true, 900.0, 500.0);
        assert!((small.drawer_width - 380.0).abs() < 0.01);
        let tiny = detail_layout(true, 900.0, 300.0);
        assert!((tiny.drawer_width - 276.0).abs() < 0.01);
        // Even below the usual minimum the drawer stays inside the content
        // area instead of hanging off the window edge.
        let narrower = detail_layout(true, 900.0, 250.0);
        assert!((narrower.drawer_width - 226.0).abs() < 0.01);
        let smallest = detail_layout(true, 900.0, 100.0);
        assert!((smallest.drawer_width - 76.0).abs() < 0.01);
        let fallback = detail_layout(false, 0.0, 0.0);
        assert!(fallback.side_by_side);
        assert_eq!(fallback.detail_width, 340.0);
    }

    #[test]
    fn chinese_text_never_triggers_a_translation_request() {
        assert!(!translation_request_wanted(Lang::Zh, false, "英文", true));
        // Chinese source text is skipped even in the English interface.
        assert!(!translation_request_wanted(Lang::En, false, "获得一个王国头衔", true));
        assert!(translation_request_wanted(Lang::En, false, "Hold a kingdom", true));
        assert!(!translation_request_wanted(Lang::En, true, "Hold a kingdom", true));
        assert!(!translation_request_wanted(Lang::En, false, "  ", true));
        assert!(!translation_request_wanted(Lang::En, false, "Hold a kingdom", false));
    }

    #[test]
    fn refresh_policy_round_trips_through_json() {
        for (policy, text) in [
            (RefreshPolicy::Off, "\"off\""),
            (RefreshPolicy::AfterExit, "\"after_exit\""),
            (RefreshPolicy::Interval, "\"interval\""),
        ] {
            assert_eq!(serde_json::to_string(&policy).unwrap(), text);
            assert_eq!(serde_json::from_str::<RefreshPolicy>(text).unwrap(), policy);
        }
    }
}
