//! Achievement state isolation, save selection and fingerprint cache expiry.

use pdxnext_rust::store::{AchievementScope, ParseCacheKey, Store};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

fn temp_root(label: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let root = std::env::temp_dir().join(format!(
        "pdxnext-achievements-{label}-{}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn key(save: &str, script: &str, parser: &str) -> ParseCacheKey {
    ParseCacheKey {
        save_fingerprint: save.to_string(),
        script_version: script.to_string(),
        parser_version: parser.to_string(),
    }
}

#[test]
fn progress_is_isolated_by_game_and_user() {
    let root = temp_root("isolation");
    let store = Store::open(root.join("app")).unwrap();
    let achievements = store.repos().achievements;
    let a = AchievementScope::new("ck3", "steam:a");
    let b = AchievementScope::new("ck3", "steam:b");
    let other_game = AchievementScope::new("victoria3", "steam:a");

    achievements
        .record_progress(&a, "ach-1", true, Some(10), None)
        .unwrap();
    achievements
        .record_progress(&b, "ach-1", false, None, Some(r#"{"n":1}"#))
        .unwrap();
    achievements
        .record_progress(&other_game, "ach-1", true, Some(20), None)
        .unwrap();

    let progress_a = achievements.progress(&a).unwrap();
    assert_eq!(progress_a.len(), 1);
    assert!(progress_a[0].unlocked);
    assert_eq!(progress_a[0].unlocked_at, Some(10));

    let progress_b = achievements.progress(&b).unwrap();
    assert_eq!(progress_b.len(), 1);
    assert!(!progress_b[0].unlocked);
    assert_eq!(progress_b[0].progress_json.as_deref(), Some(r#"{"n":1}"#));

    assert!(achievements.progress(&other_game).unwrap()[0].unlocked);
    achievements
        .set_profile(&a, r#"{"tracking":true}"#)
        .unwrap();
    assert_eq!(
        achievements.profile(&a).unwrap().as_deref(),
        Some(r#"{"tracking":true}"#)
    );
    assert!(achievements.profile(&b).unwrap().is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn save_selection_is_per_scope_and_replaceable() {
    let root = temp_root("save");
    let store = Store::open(root.join("app")).unwrap();
    let achievements = store.repos().achievements;
    let a = AchievementScope::new("ck3", "steam:a");
    let b = AchievementScope::new("ck3", "steam:b");

    let first = achievements
        .select_save(&a, "save-1", Some("C:/saves/one.ck3"))
        .unwrap();
    assert_eq!(first.save_key, "save-1");
    assert_eq!(
        achievements.selected_save(&a).unwrap().unwrap().save_key,
        "save-1"
    );
    assert!(achievements.selected_save(&b).unwrap().is_none());

    achievements.select_save(&a, "save-2", None).unwrap();
    let latest = achievements.selected_save(&a).unwrap().unwrap();
    assert_eq!(latest.save_key, "save-2");
    assert_eq!(latest.save_path, None);

    assert!(achievements.clear_save_selection(&a).unwrap());
    assert!(!achievements.clear_save_selection(&a).unwrap());
    assert!(achievements.selected_save(&a).unwrap().is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn parse_cache_expires_on_any_fingerprint_change() {
    let root = temp_root("cache");
    let store = Store::open(root.join("app")).unwrap();
    let achievements = store.repos().achievements;
    let scope = AchievementScope::new("ck3", "steam:a");
    let base = key("save-hash", "script-1", "parser-1");

    achievements.cache_put(&scope, &base, "parsed").unwrap();
    assert_eq!(
        achievements.cache_get(&scope, &base).unwrap().as_deref(),
        Some("parsed")
    );
    // Any changed fingerprint is a different key: automatic miss.
    assert!(achievements
        .cache_get(&scope, &key("save-hash-2", "script-1", "parser-1"))
        .unwrap()
        .is_none());
    assert!(achievements
        .cache_get(&scope, &key("save-hash", "script-2", "parser-1"))
        .unwrap()
        .is_none());
    assert!(achievements
        .cache_get(&scope, &key("save-hash", "script-1", "parser-2"))
        .unwrap()
        .is_none());
    // Another user never sees it.
    assert!(achievements
        .cache_get(&AchievementScope::new("ck3", "steam:b"), &base)
        .unwrap()
        .is_none());

    assert!(achievements.cache_invalidate(&scope, &base).unwrap());
    assert!(achievements
        .cache_get(&scope, &base)
        .unwrap()
        .is_none());
    assert!(!achievements.cache_invalidate(&scope, &base).unwrap());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn parse_cache_can_be_invalidated_by_save_or_scope_and_trimmed() {
    let root = temp_root("invalidate");
    let store = Store::open(root.join("app")).unwrap();
    let achievements = store.repos().achievements;
    let scope = AchievementScope::new("ck3", "steam:a");

    achievements
        .cache_put(&scope, &key("save-1", "s1", "p1"), "one")
        .unwrap();
    achievements
        .cache_put(&scope, &key("save-1", "s2", "p1"), "two")
        .unwrap();
    achievements
        .cache_put(&scope, &key("save-2", "s1", "p1"), "three")
        .unwrap();
    assert_eq!(achievements.cache_invalidate_save(&scope, "save-1").unwrap(), 2);
    assert!(achievements
        .cache_get(&scope, &key("save-1", "s1", "p1"))
        .unwrap()
        .is_none());
    assert!(achievements
        .cache_get(&scope, &key("save-2", "s1", "p1"))
        .unwrap()
        .is_some());

    achievements
        .cache_put(&scope, &key("save-3", "s1", "p1"), "four")
        .unwrap();
    assert_eq!(achievements.cache_invalidate_scope(&scope).unwrap(), 2);
    achievements
        .cache_put(&scope, &key("save-4", "s1", "p1"), "five")
        .unwrap();
    assert_eq!(achievements.cache_trim(1).unwrap(), 0);
    assert_eq!(achievements.cache_trim(0).unwrap(), 1);
    let _ = fs::remove_dir_all(&root);
}
