#![cfg(test)]
use super::*;
use super::time::format_unlock_time_local;
use super::cache::parse_cache_entries;
use super::cache::read_cache;
use super::conditions::achievement_detail;
use super::definitions::parse_top_level_blocks;
use super::definitions::assignment_value;
use super::localization::parse_localization_line;
use super::localization::finalize_localization;
use super::localization::load_localization_with_fallback;
use super::localization_refs::resolve_localization_references;
use super::state::persist_steam_snapshot;
use super::state::achievement_icon_url;
use super::time::parse_utc_iso;
use super::types::Definition;


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_level_achievement_blocks_skip_comments_and_nested_blocks() {
        let text = r#"
# header
first = {
    id = 7
    possible = { hidden_trigger = { is_ironman = yes } }
    happened = { foo = bar }
}
second = {
    hidden = yes
    happened = { x = y }
}
"#;
        let blocks = parse_top_level_blocks(text);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].0, "first");
        assert_eq!(assignment_value(&blocks[0].1, "id").as_deref(), Some("7"));
        assert_eq!(assignment_value(&blocks[0].1, "hidden"), None);
        assert_eq!(
            assignment_value(&blocks[1].1, "hidden").as_deref(),
            Some("yes")
        );
    }

    #[test]
    fn localization_parser_strips_paradox_markup() {
        let parsed = parse_localization_line(
            " ACHIEVEMENT_test:1 \"#V Hello\\n#! [faith|E] §YWorld§!\"",
        )
        .unwrap();
        assert_eq!(parsed.0, "ACHIEVEMENT_test");
        let mut map: HashMap<String, String> = [(parsed.0.to_ascii_lowercase(), parsed.1)]
            .into_iter()
            .collect();
        finalize_localization(&mut map);
        assert_eq!(map["achievement_test"], "Hello faith World");
    }

    #[test]
    fn localization_resolves_nested_references_and_concepts() {
        let mut map = HashMap::new();
        map.insert(
            "achievement_plague".to_string(),
            "获得 [legitimacy|E] 并遭遇 $trait_bubonic_plague$".to_string(),
        );
        map.insert(
            "game_concept_legitimacy".to_string(),
            "$game_concept_legitimacy_name$".to_string(),
        );
        map.insert(
            "game_concept_legitimacy_name".to_string(),
            "合法性".to_string(),
        );
        map.insert(
            "trait_bubonic_plague".to_string(),
            "腺鼠疫".to_string(),
        );
        finalize_localization(&mut map);
        assert_eq!(map["achievement_plague"], "获得 合法性 并遭遇 腺鼠疫");
    }

    #[test]
    fn trigger_localization_aliases_are_loaded_and_followed_into_localized_text() {
        let root = std::env::temp_dir().join(format!(
            "pdxnext-achievements-trigger-hints-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let game = temp_game(&root);
        let hints = game
            .install_root
            .join("game")
            .join("common")
            .join("trigger_localization");
        let zh = game
            .install_root
            .join("game")
            .join("localization")
            .join("simp_chinese");
        fs::create_dir_all(&hints).unwrap();
        fs::create_dir_all(&zh).unwrap();
        fs::write(
            hints.join("00_achievement_triggers.txt"),
            "realm_trigger = {\n    global = ACHIEVEMENT_TRIGGER_REALM\n    global_not = ACHIEVEMENT_TRIGGER_REALM_NOT\n}\n",
        )
        .unwrap();
        fs::write(
            zh.join("trigger_l_simp_chinese.yml"),
            "l_simp_chinese:\n ACHIEVEMENT_TRIGGER_REALM:0 \"拥有 $NUM$ 个$realm_noun$\"\n ACHIEVEMENT_TRIGGER_REALM_NOT:0 \"没有$realm_noun$\"\n realm_noun:0 \"伯爵领\"\n",
        )
        .unwrap();
        let (localization, language, _) = load_localization_with_fallback(&game, "english");
        assert_eq!(language, "simp_chinese");
        assert_eq!(
            localization.get("trigger::realm_trigger").map(String::as_str),
            Some("achievement_trigger_realm")
        );
        let definition = Definition {
            api_name: "hinted".to_string(),
            block_name: "hinted".to_string(),
            id: None,
            hidden: false,
            name_key: None,
            description_key: None,
            script: "happened = { realm_trigger = 2 not = { realm_trigger = 1 } }".into(),
        };
        let detail = achievement_detail(&definition, &localization);
        let positive = detail
            .happened
            .iter()
            .find(|c| c.key == "realm_trigger" && !c.negated)
            .unwrap();
        assert_eq!(positive.display.as_deref(), Some("拥有 2 个伯爵领"));
        let negative = detail
            .happened
            .iter()
            .find(|c| c.key == "realm_trigger" && c.negated)
            .unwrap();
        assert_eq!(negative.display.as_deref(), Some("没有伯爵领"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn detail_turns_only_explicit_localization_into_natural_language() {
        let mut localization = HashMap::new();
        localization.insert(
            "trigger::realm_size".to_string(),
            "realm_size_trigger".to_string(),
        );
        localization.insert(
            "realm_size_trigger".to_string(),
            "你的领地至少有 $NUM$ 个伯爵领".to_string(),
        );
        localization.insert(
            "trigger::has_gdp_dlc_trigger".to_string(),
            "gdp_dlc_trigger".to_string(),
        );
        localization.insert(
            "gdp_dlc_trigger".to_string(),
            "启用了经济 DLC，且你的[faith|E]拥有[strong_hook|E]".to_string(),
        );
        localization.insert("game_concept_faith".to_string(), "信仰".to_string());
        localization.insert(
            "game_concept_strong_hook".to_string(),
            "强牵制".to_string(),
        );
        localization.insert("tier".to_string(), "必须是伯国".to_string());
        let definition = Definition {
            api_name: "localized".to_string(),
            block_name: "localized".to_string(),
            id: None,
            hidden: false,
            name_key: None,
            description_key: None,
            script: r#"
possible = {
    has_gdp_dlc_trigger = yes
}
happened = {
    OR = {
        realm_size >= 3
        AND = {
            not = { tier = baron }
            mystery_trigger = yes
        }
    }
}
"#
            .to_string(),
        };
        let detail = achievement_detail(&definition, &localization);
        let dlc = detail
            .possible
            .iter()
            .find(|condition| condition.key == "has_gdp_dlc_trigger")
            .expect("DLC trigger");
        assert_eq!(
            dlc.display.as_deref(),
            Some("启用了经济 DLC，且你的信仰拥有强牵制")
        );
        let realm = detail
            .happened
            .iter()
            .find(|condition| condition.key == "realm_size")
            .expect("comparison");
        assert_eq!(
            realm.display.as_deref(),
            Some("你的领地至少有 3 个伯爵领")
        );
        let negated = detail
            .happened
            .iter()
            .find(|condition| condition.key == "tier")
            .expect("negated leaf");
        // There is no explicit negative wording for this trigger, so it must
        // stay raw instead of dropping NOT or reusing the positive sentence.
        assert!(negated.negated);
        assert_eq!(negated.display, None);
        let unknown = detail
            .happened
            .iter()
            .find(|condition| condition.key == "mystery_trigger")
            .expect("unmapped trigger");
        assert_eq!(unknown.display, None);
        assert!(detail.happened_summary.unwrap().contains("全部满足"));
        assert!(detail.raw_script.contains("realm_size >= 3"));
    }

    #[derive(Default)]
    struct ConditionFacts {
        values: HashMap<String, String>,
        dlcs: HashSet<String>,
        triggers: HashMap<String, Vec<crate::conditions::Node>>,
    }

    impl crate::conditions::ConditionContext for ConditionFacts {
        fn lookup(&self, key: &str) -> Option<String> {
            self.values.get(key).cloned()
        }
        fn has_dlc(&self, dlc: &str) -> bool {
            self.dlcs.contains(dlc)
        }
        fn rule(&self, _rule: &str) -> Option<String> {
            None
        }
        fn scripted_trigger(&self, name: &str) -> Option<Vec<crate::conditions::Node>> {
            self.triggers.get(name).cloned()
        }
    }

    #[test]
    fn real_condition_sample_covers_nested_logic_scopes_and_unknown() {
        // Shape taken from CK3 achievement scripts: a wrapper, a scope with
        // nested OR/NOT, a scripted trigger, a rule the context lacks and a
        // game-localized leaf. This exercises the same nested shape the
        // old baseline's above-god achievement sample uses.
        let mut localization = HashMap::new();
        localization.insert(
            "achievement_desc_title".to_string(),
            "拥有一个王国级头衔".to_string(),
        );
        localization.insert(
            "trigger::tier".to_string(),
            "tier_trigger".to_string(),
        );
        localization.insert(
            "tier_trigger".to_string(),
            "你的头衔等级为$NUM$级".to_string(),
        );
        let definition = Definition {
            api_name: "nested_real".to_string(),
            block_name: "nested_real".to_string(),
            id: None,
            hidden: false,
            name_key: None,
            description_key: None,
            script: r#"
possible = {
    is_ironman = yes
}
happened = {
    custom_description = {
        text = achievement_desc_title
        and = {
            primary_title = {
                tier = kingdom
            }
            or = {
                has_dlc = royal_court
                not = { has_country_flag = tutorial }
            }
            completed_scripted_goal = yes
            has_game_rule = { difficulty = hard }
            tier = kingdom
        }
    }
}
"#
            .to_string(),
        };
        let detail = achievement_detail(&definition, &localization);
        assert_eq!(detail.guide, vec!["拥有一个王国级头衔"]);
        let keys: Vec<&str> = detail.happened.iter().map(|c| c.key.as_str()).collect();
        assert!(keys.contains(&"and"), "{keys:?}");
        assert!(keys.contains(&"primary_title"), "{keys:?}");
        assert!(keys.contains(&"or"), "{keys:?}");
        assert!(keys.contains(&"not"), "{keys:?}");
        assert!(keys.contains(&"tier"), "{keys:?}");
        assert!(keys.contains(&"has_dlc"), "{keys:?}");
        let tier_rows: Vec<_> = detail
            .happened
            .iter()
            .filter(|c| c.key == "tier")
            .collect();
        assert_eq!(tier_rows.len(), 2);
        let localized_tier = tier_rows
            .iter()
            .find(|c| c.depth > 1 && c.display.is_some())
            .expect("explicit trigger_localization leaf");
        let localized = localized_tier.display.as_deref().unwrap();
        assert!(!localized.contains('$'), "{localized}");
        let tier = detail.happened.iter().find(|c| c.key == "tier").unwrap();
        // The shared convention keeps the comparison operator in `value`\n        // (`">= 3"` elsewhere in this test); an equality leaf is `"= kingdom"`.\n        assert_eq!(tier.value.as_deref(), Some("= kingdom"));
        assert!(tier.depth > 1);
        let summary = detail.happened_summary.as_deref().unwrap();
        assert!(summary.contains("全部满足"), "{summary}");
        assert!(summary.contains("任一满足"), "{summary}");
        assert!(summary.contains("不满足"), "{summary}");
        assert!(summary.contains("已安装 DLC「royal_court」"), "{summary}");
        assert!(summary.contains("无法判断"), "{summary}");

        let mut facts = ConditionFacts::default();
        facts.values.insert("is_ironman".into(), "yes".into());
        facts.values.insert("tier".into(), "kingdom".into());
        facts.values.insert("has_country_flag".into(), "none".into());
        facts.dlcs.insert("royal_court".into());
        facts.values.insert("completed_scripted_goal".into(), "yes".into());
        facts.triggers.insert(
            "completed_scripted_goal".into(),
            crate::conditions::parse_script("has_completed_goal = yes").unwrap(),
        );
        facts.values.insert("has_completed_goal".into(), "yes".into());
        let evaluation = evaluate_achievement(&detail, &facts);
        assert_eq!(
            evaluation.possible.outcome,
            crate::conditions::Tristate::Satisfied
        );
        // has_game_rule has no context value: the whole AND must stay
        // Unknown rather than being reported as satisfied.
        assert_eq!(
            evaluation.happened.outcome,
            crate::conditions::Tristate::Unknown
        );
        // The shared engine reports Unknown for an unreadable rule; the
        // achievement layer must not turn that into a percentage or failure.


        // A missing save value for an otherwise decidable branch is Unknown,
        // never false.
        facts.values.remove("tier");
        facts.values.remove("has_completed_goal");
        let evaluation = evaluate_achievement(&detail, &facts);
        assert_eq!(
            evaluation.happened.outcome,
            crate::conditions::Tristate::Unknown
        );
        // And a definitely false DLC-only branch in OR is known false.
        let only_or = Definition {
            api_name: "or_only".to_string(),
            block_name: "or_only".to_string(),
            id: None,
            hidden: false,
            name_key: None,
            description_key: None,
            script: "happened = { or = { has_dlc = missing_dlc has_country_flag = absent } }".to_string(),
        };
        let detail = achievement_detail(&only_or, &HashMap::new());
        let mut facts = ConditionFacts::default();
        facts.dlcs.insert("installed".into());
        facts.values.insert("has_country_flag".into(), "other".into());
        let evaluation = evaluate_achievement(&detail, &facts);
        assert_eq!(
            evaluation.happened.outcome,
            crate::conditions::Tristate::Unsatisfied
        );
    }

    #[test]
    fn achievement_detail_keeps_conditions_dlc_and_guide() {
        let mut localization = HashMap::new();
        localization.insert("ach_desc".to_string(), "拥有三个伯爵领".to_string());
        let definition = Definition {
            api_name: "ach".to_string(),
            block_name: "ach".to_string(),
            id: None,
            hidden: false,
            name_key: None,
            description_key: None,
            script: r#"
possible = {
	has_gdp_dlc_trigger = yes
}
happened = {
	custom_description = {
		text = ach_desc
		NOT = {
			tier = baron
		}
		OR = {
			realm_size >= 3
			capital = { tier = county }
		}
	}
}
"#
            .to_string(),
        };
        let detail = achievement_detail(&definition, &localization);
        assert_eq!(detail.dlc, vec!["has_gdp_dlc_trigger"]);
        assert_eq!(detail.guide, vec!["拥有三个伯爵领"]);
        assert!(detail
            .possible
            .iter()
            .any(|condition| condition.key == "has_gdp_dlc_trigger"));
        let not_group = detail
            .happened
            .iter()
            .find(|condition| condition.key == "NOT")
            .expect("NOT group");
        assert!(not_group.group);
        let tier = detail
            .happened
            .iter()
            .find(|condition| condition.key == "tier")
            .expect("nested condition");
        assert!(tier.negated);
        assert!(!tier.group);
        assert!(tier.depth > 0);
        let or_group = detail
            .happened
            .iter()
            .find(|condition| condition.key == "OR")
            .expect("OR group");
        assert!(or_group.group);
        let comparison = detail
            .happened
            .iter()
            .find(|condition| condition.key == "realm_size")
            .expect("comparison");
        assert_eq!(comparison.value.as_deref(), Some(">= 3"));
        let scope = detail
            .happened
            .iter()
            .find(|condition| condition.key == "capital")
            .expect("scope");
        assert!(scope.group);
        assert!(detail.raw_script.contains("has_gdp_dlc_trigger"));
    }

    #[test]
    fn cities_skylines_style_achievement_without_script_keeps_official_text_only() {
        // Cities: Skylines achievements come from Steam metadata and have no
        // local condition script; the page must not invent steps.
        let definition = Definition {
            api_name: "ACHIEVEMENT_WITHOUT_SCRIPT".to_string(),
            block_name: "achievement_without_script".to_string(),
            id: None,
            hidden: false,
            name_key: None,
            description_key: None,
            script: String::new(),
        };
        let detail = achievement_detail(&definition, &HashMap::new());
        assert!(detail.possible.is_empty());
        assert!(detail.happened.is_empty());
        assert!(detail.guide.is_empty());
        assert!(detail.raw_script.is_empty());
        assert_eq!(detail.possible_summary, None);
        assert_eq!(detail.happened_summary, None);
    }

    #[test]
    fn a_snapshot_without_unlock_state_stays_unknown() {
        let missing = parse_cache_entries(&serde_json::json!([
            { "apiName": "ach_a", "name": "A" }
        ]));
        assert_eq!(missing.len(), 1);
        assert!(!missing[0].state_known);

        let known = parse_cache_entries(&serde_json::json!([
            { "apiName": "ach_b", "name": "B", "unlocked": true }
        ]));
        assert_eq!(known.len(), 1);
        assert!(known[0].state_known);
        assert!(known[0].unlocked);
    }

    #[test]
    fn localization_references_resolve_recursively_with_a_cycle_guard() {
        let mut map = HashMap::new();
        map.insert("achievement_a".to_string(), "$achievement_b$ 城".to_string());
        map.insert("achievement_b".to_string(), "$achievement_c$".to_string());
        map.insert("achievement_c".to_string(), "第一座".to_string());
        map.insert(
            "achievement_loop".to_string(),
            "$achievement_loop$".to_string(),
        );
        map.insert(
            "achievement_missing".to_string(),
            "前缀 $achievement_absent$".to_string(),
        );
        resolve_localization_references(&mut map);
        assert_eq!(map["achievement_a"], "第一座 城");
        // A cycle keeps the visible reference instead of looping forever.
        assert!(map["achievement_loop"].contains("achievement_loop"));
        // A missing key is not silently deleted.
        assert_eq!(map["achievement_missing"], "前缀 $achievement_absent$");
    }

    #[test]
    fn filter_and_summary_helpers_work() {
        let entries = vec![
            AchievementEntry {
                api_name: "a".into(),
                name: "Alpha".into(),
                description: "first".into(),
                unlocked: true,
                unlock_time: Some("2026-01-01T00:00:00Z".into()),
                global_percent: Some(10.0),
                icon_path: None,
                icon_url: None,
                hidden: false,
            },
            AchievementEntry {
                api_name: "b".into(),
                name: "Beta".into(),
                description: "second".into(),
                unlocked: false,
                unlock_time: None,
                global_percent: None,
                icon_path: None,
                icon_url: None,
                hidden: true,
            },
        ];
        assert_eq!(
            filter_achievements(&entries, AchievementFilter::Unlocked).len(),
            1
        );
        assert_eq!(
            filter_achievements(&entries, AchievementFilter::Hidden).len(),
            1
        );
        assert_eq!(search_achievements(&entries, "alpha").len(), 1);
        let summary = summarize_achievements(&entries);
        assert_eq!(summary.total, 2);
        assert_eq!(summary.unlocked, 1);
        assert_eq!(summary.hidden, 1);
        assert_eq!(summary.completion_percent, 50.0);
    }

    #[test]
    fn unknown_states_are_never_counted_as_locked() {
        let entries = vec![
            AchievementEntry {
                api_name: "a".into(),
                name: "Alpha".into(),
                description: "first".into(),
                unlocked: true,
                unlock_time: None,
                global_percent: None,
                icon_path: None,
                icon_url: None,
                hidden: false,
            },
            AchievementEntry {
                api_name: "b".into(),
                name: "Beta".into(),
                description: "second".into(),
                unlocked: false,
                unlock_time: None,
                global_percent: None,
                icon_path: None,
                icon_url: None,
                hidden: false,
            },
        ];
        let unknown: HashSet<String> = ["b".to_string()].into_iter().collect();
        let locked =
            filter_achievements_with_unknown(&entries, AchievementFilter::Locked, &unknown);
        assert!(
            locked.is_empty(),
            "an unreadable unlock state must not show up as locked"
        );
        let all = filter_achievements_with_unknown(&entries, AchievementFilter::All, &unknown);
        assert_eq!(all.len(), 2);
        let summary = summarize_achievements_with_unknown(&entries, &unknown);
        assert_eq!(summary.total, 2);
        assert_eq!(summary.unlocked, 1);
        assert_eq!(summary.locked, 0);
        assert_eq!(summary.unknown, 1);
    }

    #[test]
    fn matching_indices_follows_filter_and_search() {
        let entries = vec![
            AchievementEntry {
                api_name: "alpha_one".into(),
                name: "Alpha".into(),
                description: "first".into(),
                unlocked: true,
                unlock_time: None,
                global_percent: None,
                icon_path: None,
                icon_url: None,
                hidden: false,
            },
            AchievementEntry {
                api_name: "beta_two".into(),
                name: "Beta".into(),
                description: "second".into(),
                unlocked: false,
                unlock_time: None,
                global_percent: None,
                icon_path: None,
                icon_url: None,
                hidden: false,
            },
        ];
        let unknown: HashSet<String> = HashSet::new();
        assert_eq!(
            matching_indices(&entries, AchievementFilter::All, "", &unknown),
            vec![0, 1]
        );
        assert_eq!(
            matching_indices(&entries, AchievementFilter::Unlocked, "", &unknown),
            vec![0]
        );
        assert_eq!(
            matching_indices(&entries, AchievementFilter::All, "beta", &unknown),
            vec![1]
        );
        assert_eq!(
            matching_indices(&entries, AchievementFilter::All, "second", &unknown),
            vec![1]
        );
        assert!(matching_indices(&entries, AchievementFilter::All, "zzz", &unknown).is_empty());
    }

    #[test]
    fn an_unlocked_achievement_is_not_counted_as_unknown() {
        let entries = vec![entry("a", true), entry("b", false)];
        let unknown: HashSet<String> = ["a".to_string(), "b".to_string()].into_iter().collect();
        let summary = summarize_achievements_with_unknown(&entries, &unknown);
        assert_eq!(summary.total, 2);
        assert_eq!(summary.unlocked, 1);
        assert_eq!(summary.unknown, 1);
        assert_eq!(summary.locked, 0);
        assert_eq!(
            summary.unlocked + summary.locked + summary.unknown,
            summary.total
        );
    }

    #[test]
    fn icon_url_prefers_the_unlocked_or_locked_variant() {
        let unlocked = achievement_icon_url(255710, Some(true), Some("a.jpg"), Some("b.jpg"));
        assert_eq!(
            unlocked.as_deref(),
            Some("https://shared.steamstatic.com/community_assets/images/apps/255710/a.jpg")
        );
        let locked = achievement_icon_url(255710, Some(false), Some("a.jpg"), Some("b.jpg"));
        assert_eq!(
            locked.as_deref(),
            Some("https://shared.steamstatic.com/community_assets/images/apps/255710/b.jpg")
        );
        assert!(achievement_icon_url(255710, Some(true), None, None).is_none());
        assert!(achievement_icon_url(255710, Some(true), Some("  "), None).is_none());
    }

    #[test]
    fn unlock_time_is_parsed_from_the_utc_iso_form() {
        assert_eq!(
            parse_utc_iso("2026-01-01T00:00:00Z"),
            Some((2026, 1, 1, 0, 0, 0))
        );
        assert_eq!(
            parse_utc_iso("2024-11-05T21:13:42Z"),
            Some((2024, 11, 5, 21, 13, 42))
        );
        assert_eq!(parse_utc_iso("not a timestamp"), None);
        assert_eq!(parse_utc_iso("2026-13-01T00:00:00Z"), None);
        assert_eq!(parse_utc_iso("2026-01-01T25:00:00Z"), None);
        assert_eq!(parse_utc_iso(""), None);
    }

    #[test]
    fn unlock_time_falls_back_to_the_original_text() {
        assert_eq!(format_unlock_time_local("not a timestamp"), "not a timestamp");
        // A parsable timestamp keeps the `YYYY-MM-DD HH:MM` shape whatever
        // the machine time zone is. When the platform cannot convert, the
        // original UTC text is kept.
        let local = format_unlock_time_local("2026-01-01T00:00:00Z");
        if local != "2026-01-01T00:00:00Z" {
            assert_eq!(local.len(), 16, "{local}");
            assert_eq!(&local[4..5], "-");
            assert_eq!(&local[10..11], " ");
        }
    }

    /// A game rooted in a temporary directory, for the cache tests.
    fn temp_game(root: &Path) -> GameInstallation {
        let install = root.join("install");
        let user = root.join("user");
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&user).unwrap();
        let support = crate::games::known_support("ck3");
        GameInstallation {
            id: "ck3".to_string(),
            raw_game_id: "ck3".to_string(),
            display_name: "Crusader Kings III".to_string(),
            version: "1.0.0".to_string(),
            raw_version: "1.0.0".to_string(),
            install_root: install.clone(),
            launcher_settings_path: install.join("launcher-settings.json"),
            user_data_dir: user.clone(),
            exe_path: install.join("ck3.exe"),
            exe_args: Vec::new(),
            format_version: "0".to_string(),
            support,
            capabilities: crate::contracts::Capabilities::for_game("ck3", support),
            app_id: crate::games::known_steam_app_id("ck3"),
            theme_file: None,
            dlc_path: install.clone(),
            mod_path: user.join("mod"),
            discovery_source: "test".to_string(),
            missing: false,
        }
    }

    fn entry(api_name: &str, unlocked: bool) -> AchievementEntry {
        AchievementEntry {
            api_name: api_name.to_string(),
            name: api_name.to_string(),
            description: String::new(),
            unlocked,
            unlock_time: unlocked.then(|| "2026-01-01T00:00:00Z".to_string()),
            global_percent: unlocked.then_some(12.5),
            icon_path: None,
            icon_url: None,
            hidden: false,
        }
    }

    #[test]
    fn a_successful_steam_read_is_saved_for_offline_use() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pdxnext-achievements-persist-{}-{stamp}",
            std::process::id()
        ));
        let game = temp_game(&root);
        let entries = vec![
            entry("first", true),
            entry("second", false),
            entry("third", false),
        ];
        let unknown: HashSet<String> = ["third".to_string()].into_iter().collect();

        let data_root = root.join("data");
        persist_steam_snapshot(
            &game,
            &data_root,
            AchievementSource::Steamworks,
            &entries,
            &unknown,
        );
        let (path, cached) = read_cache(&game, &data_root);
        assert!(path.is_some(), "the snapshot is written for offline use");
        let ids: Vec<&str> = cached.iter().map(|value| value.api_name.as_str()).collect();
        // The entry with an unreadable state stays out of the cache.
        assert_eq!(ids, vec!["first", "second"]);
        assert!(cached[0].unlocked);
        assert_eq!(cached[0].unlock_time.as_deref(), Some("2026-01-01T00:00:00Z"));
        assert_eq!(cached[0].global_percent, Some(12.5));
        assert!(!cached[1].unlocked);

        // Local definitions carry no unlock state and never overwrite the
        // Steam snapshot.
        let local_root = root.join("data-local");
        persist_steam_snapshot(
            &game,
            &local_root,
            AchievementSource::LocalGame,
            &entries,
            &unknown,
        );
        assert!(read_cache(&game, &local_root).0.is_none());

        // A snapshot whose states are all unreadable writes nothing.
        let all_unknown: HashSet<String> =
            entries.iter().map(|value| value.api_name.clone()).collect();
        let unknown_root = root.join("data-unknown");
        persist_steam_snapshot(
            &game,
            &unknown_root,
            AchievementSource::SteamClientCache,
            &entries,
            &all_unknown,
        );
        assert!(read_cache(&game, &unknown_root).0.is_none());

        // The shared store registry keeps this root's SQLite handle for the
        // process lifetime by design, so removal can fail on Windows. The
        // temp directory is disposable; never fail the test for it.
        let _ = fs::remove_dir_all(&root);
    }

    fn sample_entry(
        id: &str,
        name: &str,
        description: &str,
        unlocked: bool,
        global_percent: Option<f64>,
        hidden: bool,
        unlock_time: Option<&str>,
    ) -> AchievementEntry {
        AchievementEntry {
            api_name: id.to_string(),
            name: name.to_string(),
            description: description.to_string(),
            unlocked,
            unlock_time: unlock_time.map(str::to_string),
            global_percent,
            icon_path: None,
            icon_url: None,
            hidden,
        }
    }

    #[test]
    fn rarity_boundaries_belong_to_the_rarer_band() {
        assert_eq!(Rarity::from_global_percent(Some(100.0)), Rarity::Common);
        assert_eq!(Rarity::from_global_percent(Some(50.1)), Rarity::Common);
        assert_eq!(Rarity::from_global_percent(Some(50.0)), Rarity::Uncommon);
        assert_eq!(Rarity::from_global_percent(Some(20.1)), Rarity::Uncommon);
        assert_eq!(Rarity::from_global_percent(Some(20.0)), Rarity::Rare);
        assert_eq!(Rarity::from_global_percent(Some(5.1)), Rarity::Rare);
        assert_eq!(Rarity::from_global_percent(Some(5.0)), Rarity::VeryRare);
        assert_eq!(Rarity::from_global_percent(Some(1.1)), Rarity::VeryRare);
        assert_eq!(Rarity::from_global_percent(Some(1.0)), Rarity::Legendary);
        assert_eq!(Rarity::from_global_percent(Some(0.0)), Rarity::Legendary);
        // A missing rate is unknown and never treated as zero.
        assert_eq!(Rarity::from_global_percent(None), Rarity::Unknown);
        assert_eq!(Rarity::from_global_percent(Some(f64::NAN)), Rarity::Unknown);
    }

    #[test]
    fn unknown_rows_are_separate_and_do_not_lower_completion() {
        let entries = vec![
            sample_entry("a", "Alpha", "", true, None, false, None),
            sample_entry("b", "Beta", "", false, None, false, None),
            sample_entry("c", "Gamma", "", false, None, false, None),
        ];
        let unknown: HashSet<String> = ["c".to_string()].into_iter().collect();
        let summary = summarize_achievements_with_unknown(&entries, &unknown);
        assert_eq!(summary.total, 3);
        assert_eq!(summary.unlocked, 1);
        assert_eq!(summary.locked, 1);
        assert_eq!(summary.unknown, 1);
        // One of two confirmed achievements, not one of three.
        assert_eq!(summary.completion_percent, 50.0);
        let unknown_rows =
            filter_achievements_with_unknown(&entries, AchievementFilter::Unknown, &unknown);
        assert_eq!(
            unknown_rows
                .iter()
                .map(|entry| entry.api_name.as_str())
                .collect::<Vec<_>>(),
            vec!["c"]
        );
        let locked_rows =
            filter_achievements_with_unknown(&entries, AchievementFilter::Locked, &unknown);
        assert_eq!(
            locked_rows
                .iter()
                .map(|entry| entry.api_name.as_str())
                .collect::<Vec<_>>(),
            vec!["b"]
        );
    }

    #[test]
    fn search_never_leaks_masked_hidden_text() {
        let entries = vec![
            sample_entry(
                "secret",
                "Secret Dragon",
                "Hatch a dragon",
                false,
                None,
                true,
                None,
            ),
            sample_entry(
                "done",
                "Dragon Rider",
                "Ride a dragon",
                true,
                None,
                true,
                None,
            ),
        ];
        let empty = HashSet::new();
        let matched = matching_indices_with_options(
            &entries,
            AchievementFilter::All,
            RarityFilter::All,
            "dragon",
            &empty,
            &empty,
            AchievementSort::Default,
        );
        // Only the unlocked hidden achievement matches: the locked one is
        // covered until it is revealed.
        assert_eq!(matched, vec![1]);
        let revealed: HashSet<String> = ["secret".to_string()].into_iter().collect();
        let matched = matching_indices_with_options(
            &entries,
            AchievementFilter::All,
            RarityFilter::All,
            "dragon",
            &empty,
            &revealed,
            AchievementSort::Default,
        );
        assert_eq!(matched, vec![0, 1]);
    }

    #[test]
    fn sorting_keeps_missing_values_last() {
        let entries = vec![
            sample_entry("common", "Common", "", true, Some(60.0), false, Some("2024-01-01T00:00:00Z")),
            sample_entry("rare", "Rare", "", true, Some(10.0), false, Some("2025-01-01T00:00:00Z")),
            sample_entry("none", "No rate", "", false, None, false, None),
        ];
        let empty = HashSet::new();
        let mut indices = vec![0, 1, 2];
        sort_achievement_indices(
            &entries,
            &mut indices,
            AchievementSort::RarityRarest,
            &empty,
            &empty,
        );
        assert_eq!(indices, vec![1, 0, 2]);
        let mut indices = vec![0, 1, 2];
        sort_achievement_indices(
            &entries,
            &mut indices,
            AchievementSort::RarityCommonest,
            &empty,
            &empty,
        );
        assert_eq!(indices, vec![0, 1, 2]);
        let mut indices = vec![0, 1, 2];
        sort_achievement_indices(
            &entries,
            &mut indices,
            AchievementSort::UnlockNewest,
            &empty,
            &empty,
        );
        assert_eq!(indices, vec![1, 0, 2]);
        let mut indices = vec![0, 1, 2];
        sort_achievement_indices(
            &entries,
            &mut indices,
            AchievementSort::LockedFirst,
            &empty,
            &empty,
        );
        assert_eq!(indices, vec![2, 0, 1]);
    }

    #[test]
    fn masked_hidden_rows_have_no_rarity_filter_or_sort_oracle() {
        let entries = vec![
            sample_entry("secret_legend", "Secret", "", false, Some(0.4), true, Some("2030-01-01T00:00:00Z")),
            sample_entry("public_rare", "Public", "", false, Some(12.0), false, Some("2024-01-01T00:00:00Z")),
            sample_entry("public_common", "Common", "", false, Some(64.0), false, Some("2025-01-01T00:00:00Z")),
        ];
        let empty = HashSet::new();
        let revealed: HashSet<String> = ["secret_legend".to_string()].into_iter().collect();
        for filter in [
            RarityFilter::Common,
            RarityFilter::Uncommon,
            RarityFilter::Rare,
            RarityFilter::VeryRare,
            RarityFilter::Legendary,
            RarityFilter::Unknown,
        ] {
            let listed = matching_indices_with_options(
                &entries,
                AchievementFilter::All,
                filter,
                "",
                &empty,
                &empty,
                AchievementSort::Default,
            );
            assert!(!listed.contains(&0), "masked hidden leaked {filter:?}");
            let shown = matching_indices_with_options(
                &entries,
                AchievementFilter::All,
                filter,
                "",
                &empty,
                &revealed,
                AchievementSort::Default,
            );
            if filter == RarityFilter::Legendary {
                assert!(shown.contains(&0), "revealed hidden row should match");
            }
        }
        let rarest = matching_indices_with_options(
            &entries,
            AchievementFilter::All,
            RarityFilter::All,
            "",
            &empty,
            &empty,
            AchievementSort::RarityRarest,
        );
        // The masked hidden row is treated like an unknown rate (last), not
        // like a 0.4% achievement that would reveal its rarity by position.
        assert_eq!(rarest, vec![1, 2, 0]);
        let commonest = matching_indices_with_options(
            &entries,
            AchievementFilter::All,
            RarityFilter::All,
            "",
            &empty,
            &empty,
            AchievementSort::RarityCommonest,
        );
        assert_eq!(commonest, vec![2, 1, 0]);
        let newest = matching_indices_with_options(
            &entries,
            AchievementFilter::All,
            RarityFilter::All,
            "",
            &empty,
            &empty,
            AchievementSort::UnlockNewest,
        );
        // Masked rows sort with undated rows (last); among equal missing
        // values they keep their order, independent of their real date.
        assert_eq!(newest, vec![2, 1, 0]);
        let revealed_rarest = matching_indices_with_options(
            &entries,
            AchievementFilter::All,
            RarityFilter::All,
            "",
            &empty,
            &revealed,
            AchievementSort::RarityRarest,
        );
        assert_eq!(revealed_rarest, vec![0, 1, 2]);
    }

    #[test]
    fn achievement_snapshots_roundtrip_through_the_store() {
        let root = std::env::temp_dir().join(format!(
            "pdxnext-achievement-store-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let store = crate::store::Store::open(&root).expect("open the unified store");
        let entries = vec![entry("ACH_A", true), entry("ACH_B", false)];
        write_achievement_cache_to_store(&store, "ck3", &entries).expect("write snapshot");
        let read = read_achievement_cache_from_store(&store, "ck3", None).expect("read snapshot");
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].api_name, "ACH_A");
        assert!(read[0].unlocked);
        assert!(!read[1].unlocked);

        // The Steam app-id document stays readable as the alias when the
        // game-id document is absent.
        write_achievement_cache_to_store(&store, "1158310", &entries[..1]).expect("alias write");
        let documents = store.repos().documents;
        documents
            .delete(&snapshot_document_key("ck3"))
            .expect("delete the primary document");
        let alias = read_achievement_cache_from_store(&store, "ck3", Some(1_158_310))
            .expect("read the alias");
        assert_eq!(alias.len(), 1);

        // A corrupt document is a cache miss, never a page failure.
        documents
            .put(&snapshot_document_key("ck3"), "not json")
            .expect("store a corrupt document");
        assert!(read_achievement_cache_from_store(&store, "ck3", None)
            .expect("skip the corrupt document")
            .is_empty());

        drop(store);
        let _ = fs::remove_dir_all(&root);
    }
}
