//! Acceptance coverage for the achievements page data path.
//!
//! The product page renders what `load_achievements_state` returns, so these
//! checks pin the real contract: the complete data set for the game, the
//! account's unlock state, unlock times and the global unlock percentages,
//! plus the states that must stay distinguishable when Steam is unavailable.

use std::collections::HashSet;
use std::path::PathBuf;

use pdxnext_rust::achievements::{
    load_achievements_state, matching_indices, summarize_achievements,
    summarize_achievements_with_unknown, AchievementAvailability, AchievementFilter,
    AchievementIssue, AchievementSource,
};
use pdxnext_rust::contracts::AchievementEntry;

fn row(
    api_name: &str,
    name: &str,
    description: &str,
    unlocked: bool,
    hidden: bool,
) -> AchievementEntry {
    AchievementEntry {
        api_name: api_name.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        unlocked,
        unlock_time: None,
        global_percent: None,
        icon_path: None,
        icon_url: None,
        hidden,
    }
}

#[test]
fn visible_rows_follow_the_filter_the_query_and_the_unknown_set() {
    let entries = vec![
        row("alpha", "Alpha", "first", true, false),
        row("beta", "Beta", "second", false, true),
        row("gamma", "Gamma", "third", false, false),
    ];
    let unknown: HashSet<String> = ["gamma".to_string()].into_iter().collect();
    assert_eq!(
        matching_indices(&entries, AchievementFilter::All, "", &unknown),
        vec![0, 1, 2]
    );
    assert_eq!(
        matching_indices(&entries, AchievementFilter::Unlocked, "", &unknown),
        vec![0]
    );
    // A row whose state could not be read is neither locked nor unlocked.
    assert_eq!(
        matching_indices(&entries, AchievementFilter::Locked, "", &unknown),
        vec![1]
    );
    assert_eq!(
        matching_indices(&entries, AchievementFilter::Hidden, "", &unknown),
        vec![1]
    );
    assert_eq!(
        matching_indices(&entries, AchievementFilter::Visible, "", &unknown),
        vec![0, 2]
    );
    // The search is case insensitive and covers names, descriptions and ids.
    // A locked hidden achievement stays masked, so its text is not searchable
    // until the user reveals it.
    assert!(matching_indices(&entries, AchievementFilter::All, "SECOND", &unknown).is_empty());
    assert_eq!(
        matching_indices(&entries, AchievementFilter::All, "gamma", &unknown),
        vec![2]
    );
    assert!(matching_indices(&entries, AchievementFilter::Locked, "beta", &unknown).is_empty());
}

fn installed_game(id: &str) -> Option<pdxnext_rust::contracts::GameInstallation> {
    let games = pdxnext_rust::games::discover_games().ok()?;
    games.into_iter().find(|game| game.id == id)
}

#[test]
#[ignore = "reads the signed in Steam account; counts change with account progress"]
fn reads_real_achievements_from_the_steam_client_cache() {
    let temp = std::env::temp_dir().join("pdxnext-achievements-steam");
    std::fs::create_dir_all(&temp).expect("temp data root");
    for (id, total, unlocked) in [
        ("cities_skylines", 135usize, 22usize),
        ("victoria3", 152, 27),
        ("ck3", 218, 55),
    ] {
        let Some(game) = installed_game(id) else {
            eprintln!("{id}: not installed, skipped");
            continue;
        };
        // The read path never initializes Steamworks for the game.
        let state = load_achievements_state(&game, &temp).expect("achievement state");
        assert_eq!(state.game_id, id);
        assert_eq!(
            state.entries.len(),
            total,
            "{id}: the complete achievement set must be present"
        );
        let summary = summarize_achievements(&state.entries);
        assert_eq!(summary.total, total);
        assert_eq!(summary.unlocked, unlocked, "{id}: unlock count");
        assert!(
            state.entries.iter().any(|entry| entry.unlocked),
            "{id}: unlocked entries must be present"
        );
        assert!(
            state
                .entries
                .iter()
                .any(|entry| entry.unlock_time.is_some()),
            "{id}: unlock times must come from the account data"
        );
        assert!(
            state
                .entries
                .iter()
                .any(|entry| entry.global_percent.is_some()),
            "{id}: global percentages must come from the client cache"
        );
        assert!(
            state
                .entries
                .iter()
                .any(|entry| !entry.name.trim().is_empty()),
            "{id}: display names must be resolved"
        );
        assert!(
            matches!(
                state.source,
                AchievementSource::SteamClientCache | AchievementSource::Steamworks
            ),
            "{id}: unexpected source {:?}",
            state.source
        );
        assert!(state.complete, "{id}: the data set must be complete");
    }
}

#[test]
fn game_without_achievement_support_is_reported_as_not_supported() {
    let games = pdxnext_rust::games::discover_games().expect("discover games");
    let Some(game) = games
        .into_iter()
        .find(|game| !game.capabilities.achievements)
    else {
        eprintln!("no game without achievement support installed, skipped");
        return;
    };
    let temp = std::env::temp_dir().join("pdxnext-achievements-unsupported");
    std::fs::create_dir_all(&temp).expect("temp data root");
    let state = load_achievements_state(&game, &temp).expect("achievement state");
    assert_eq!(state.availability, AchievementAvailability::NotSupported);
    assert!(state.entries.is_empty());
    assert_eq!(state.issue, None);
}

#[test]
fn missing_install_reports_missing_resources() {
    let temp = std::env::temp_dir().join("pdxnext-achievements-missing");
    std::fs::create_dir_all(&temp).expect("temp data root");
    let Some(mut game) = installed_game("ck3") else {
        eprintln!("ck3 not installed, skipped");
        return;
    };
    game.install_root = PathBuf::from("Z:\\not-installed");
    let state = load_achievements_state(&game, &temp).expect("achievement state");
    // The Steam client cache is independent of the install directory, so the
    // data can still be complete; only a game that has neither source left
    // reports missing resources.
    if state.entries.is_empty() {
        assert_eq!(
            state.issue,
            Some(AchievementIssue::InstallResourcesUnavailable)
        );
    } else {
        assert!(state.complete);
    }
}

#[test]
fn locked_view_never_shows_unknown_states() {
    let temp = std::env::temp_dir().join("pdxnext-achievements-filter");
    std::fs::create_dir_all(&temp).expect("temp data root");
    let Some(game) = installed_game("ck3") else {
        eprintln!("ck3 not installed, skipped");
        return;
    };
    let state = load_achievements_state(&game, &temp).expect("achievement state");
    let unknown = state.unknown.clone();
    let summary = summarize_achievements_with_unknown(&state.entries, &unknown);
    assert_eq!(
        summary.unlocked + summary.locked + summary.unknown,
        summary.total,
        "every achievement is unlocked, locked or unknown"
    );
    let locked = matching_indices(&state.entries, AchievementFilter::Locked, "", &unknown);
    for index in locked {
        let entry = &state.entries[index];
        assert!(!entry.unlocked);
        assert!(
            !unknown.contains(&entry.api_name),
            "an unknown achievement must not be listed as locked"
        );
    }
    let all = matching_indices(&state.entries, AchievementFilter::All, "", &unknown);
    assert_eq!(all.len(), state.entries.len());
}

#[test]
fn a_game_without_steam_data_reports_unknown_states() {
    let temp = std::env::temp_dir().join("pdxnext-achievements-nosource");
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).expect("temp data root");
    // A game the client has no achievement data for keeps only the
    // definitions the game itself ships.
    let install_root = temp.join("game");
    let definitions = install_root
        .join("game")
        .join("common")
        .join("achievements");
    std::fs::create_dir_all(&definitions).expect("achievement definitions");
    std::fs::write(
        definitions.join("test_achievements.txt"),
        "first_achievement = {\n\tid = 1\n}\nsecond_achievement = {\n\tid = 2\n}\n",
    )
    .expect("achievement definitions");
    let game = pdxnext_rust::contracts::GameInstallation {
        id: "ck3".to_string(),
        raw_game_id: "ck3".to_string(),
        display_name: "Achievement Fixture".to_string(),
        version: "1.0".to_string(),
        raw_version: "1.0".to_string(),
        install_root: install_root.clone(),
        launcher_settings_path: install_root.join("launcher-settings.json"),
        user_data_dir: temp.join("userdata"),
        exe_path: install_root.join("game.exe"),
        exe_args: Vec::new(),
        format_version: "1".to_string(),
        support: pdxnext_rust::contracts::SupportLevel::Full,
        capabilities: pdxnext_rust::contracts::Capabilities::for_game(
            "ck3",
            pdxnext_rust::contracts::SupportLevel::Full,
        ),
        // An app id the Steam client knows nothing about.
        app_id: Some(999_999_999),
        theme_file: None,
        dlc_path: install_root.clone(),
        mod_path: temp.join("mod"),
        discovery_source: "test".to_string(),
        missing: false,
    };
    let state = load_achievements_state(&game, &temp).expect("achievement state");
    assert_eq!(state.source, AchievementSource::LocalGame);
    // Reading must never initialize Steamworks for the target game.
    assert_ne!(state.source, AchievementSource::Steamworks);
    // The reason distinguishes a missing Steam install from missing data.
    assert!(
        matches!(
            state.issue,
            Some(AchievementIssue::SteamNotRunning)
                | Some(AchievementIssue::AccountDataUnavailable)
        ),
        "unexpected issue: {:?}",
        state.issue
    );
    assert_eq!(state.entries.len(), 2, "both definitions must be listed");
    assert_eq!(
        state.unknown.len(),
        state.entries.len(),
        "without account data every achievement state is unknown"
    );
}
