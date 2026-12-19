//! Custom theme CRUD, id-based selection and safe fallbacks.

use pdxnext_rust::store::{CustomTheme, Store, ThemeMode};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

fn temp_root(label: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let root = std::env::temp_dir().join(format!(
        "pdxnext-themes-{label}-{}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn colors(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(token, color)| (token.to_string(), color.to_string()))
        .collect()
}

#[test]
fn themes_are_created_listed_updated_and_deleted() {
    let root = temp_root("crud");
    let store = Store::open(&root).unwrap();
    let themes = store.repos().themes;

    let first = themes
        .create(
            "Ocean",
            ThemeMode::Dark,
            colors(&[("BG", "#101820"), ("accent", "#2EC4B6")]),
        )
        .unwrap();
    assert!(!first.id.is_empty());
    // Token names and colors are canonicalized on write.
    assert_eq!(first.colors["bg"], "#101820");
    assert_eq!(first.colors["accent"], "#2ec4b6");
    let second = themes
        .create("Sunrise", ThemeMode::Light, colors(&[("bg", "#fff8e7")]))
        .unwrap();

    let listed = themes.list().unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].name, "Ocean");
    assert_eq!(listed[1].name, "Sunrise");

    let mut edited = first.clone();
    edited.name = "Deep Ocean".to_string();
    edited
        .colors
        .insert("text".to_string(), "#FFFFFF".to_string());
    let saved = themes.upsert(&edited).unwrap();
    assert_eq!(saved.id, first.id);
    assert_eq!(saved.created_at, first.created_at);
    assert!(saved.updated_at >= first.updated_at);
    assert_eq!(saved.colors["text"], "#ffffff");
    assert_eq!(
        themes.get(&first.id).unwrap().unwrap().name,
        "Deep Ocean"
    );

    assert!(themes.delete(&second.id).unwrap());
    assert!(!themes.delete(&second.id).unwrap());
    assert_eq!(themes.list().unwrap().len(), 1);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn selection_is_an_id_and_survives_restart() {
    let root = temp_root("select");
    let theme = {
        let store = Store::open(&root).unwrap();
        let themes = store.repos().themes;
        let theme = themes
            .create("Mine", ThemeMode::Dark, colors(&[("bg", "#000000")]))
            .unwrap();
        assert!(themes.select(Some(theme.id.as_str())).unwrap());
        assert_eq!(
            themes.selected_id().unwrap().as_deref(),
            Some(theme.id.as_str())
        );
        assert_eq!(themes.selected().unwrap().unwrap().id, theme.id);
        // Selecting a missing id changes nothing.
        assert!(!themes.select(Some("th-missing")).unwrap());
        assert_eq!(
            themes.selected_id().unwrap().as_deref(),
            Some(theme.id.as_str())
        );
        theme
    };

    let store = Store::open(&root).unwrap();
    let themes = store.repos().themes;
    assert_eq!(themes.selected().unwrap().unwrap().id, theme.id);
    themes.clear_selection().unwrap();
    assert!(themes.selected().unwrap().is_none());
    assert!(themes.selected_id().unwrap().is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn deleting_the_selected_theme_clears_the_selection() {
    let root = temp_root("delete-selected");
    let store = Store::open(&root).unwrap();
    let themes = store.repos().themes;
    let theme = themes
        .create("Mine", ThemeMode::Dark, colors(&[("bg", "#000000")]))
        .unwrap();
    assert!(themes.select(Some(theme.id.as_str())).unwrap());
    assert!(themes.delete(&theme.id).unwrap());
    assert!(themes.selected_id().unwrap().is_none());
    assert!(themes.selected().unwrap().is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invalid_names_tokens_and_colors_are_rejected() {
    let root = temp_root("invalid");
    let store = Store::open(&root).unwrap();
    let themes = store.repos().themes;
    assert!(themes
        .create("", ThemeMode::Dark, BTreeMap::new())
        .is_err());
    assert!(themes
        .create("Bad", ThemeMode::Dark, colors(&[("bg", "not-a-color")]))
        .is_err());
    assert!(themes
        .create("Bad", ThemeMode::Dark, colors(&[("a b", "#fff")]))
        .is_err());
    assert!(themes
        .create("Bad", ThemeMode::Dark, colors(&[("bg", "#12345")]))
        .is_err());
    assert!(themes.list().unwrap().is_empty());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn corrupt_rows_are_skipped_and_selection_falls_back() {
    let root = temp_root("corrupt");
    let store = Store::open(&root).unwrap();
    let themes = store.repos().themes;
    let good = themes
        .create("Good", ThemeMode::Dark, colors(&[("bg", "#111111")]))
        .unwrap();
    let bad = themes
        .create("Bad", ThemeMode::Dark, colors(&[("bg", "#222222")]))
        .unwrap();
    let raw = store.raw_connection().unwrap();
    raw.execute(
        "UPDATE custom_themes SET colors_json = '{oops' WHERE theme_id = ?1",
        rusqlite::params![bad.id],
    )
    .unwrap();

    // A corrupt theme cannot be selected and is hidden from the list.
    assert!(!themes.select(Some(bad.id.as_str())).unwrap());
    let listed = themes.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, good.id);

    // A dangling stored id falls back to the built-in theme without deleting
    // anything.
    raw.execute(
        "INSERT INTO theme_selection (id, theme_id, updated_at) VALUES (1, ?1, 0)",
        rusqlite::params![bad.id],
    )
    .unwrap();
    assert!(themes.selected().unwrap().is_none());
    assert_eq!(themes.selected_id().unwrap().as_deref(), Some(bad.id.as_str()));

    // Invalid entries inside a readable row are dropped, not fatal.
    raw.execute(
        "UPDATE custom_themes SET colors_json = '{\"bg\":\"#123\",\"bad\":\"nope\"}'
         WHERE theme_id = ?1",
        rusqlite::params![good.id],
    )
    .unwrap();
    let repaired = themes.get(&good.id).unwrap().unwrap();
    assert_eq!(repaired.colors.len(), 1);
    assert_eq!(repaired.colors["bg"], "#123");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn v8_migration_keeps_existing_data() {
    let root = temp_root("v8");
    {
        let store = Store::open(&root).unwrap();
        store
            .repos()
            .documents
            .put("probe", "{\"ok\":true}")
            .unwrap();
        // Pretend the file predates the custom-theme tables.
        store
            .raw_connection()
            .unwrap()
            .pragma_update(None, "user_version", 7)
            .unwrap();
    }
    let store = Store::open(&root).unwrap();
    assert_eq!(
        store.repos().documents.get("probe").unwrap().as_deref(),
        Some("{\"ok\":true}")
    );
    let themes = store.repos().themes;
    let theme = themes
        .create("After v8", ThemeMode::Dark, BTreeMap::new())
        .unwrap();
    assert_eq!(themes.get(&theme.id).unwrap().unwrap().name, "After v8");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn custom_theme_exposes_mode_and_colors() {
    let theme = CustomTheme::new(
        "Shape",
        ThemeMode::Light,
        colors(&[("bg", "#ffffff")]),
    );
    assert_eq!(theme.mode, ThemeMode::Light);
    assert_eq!(theme.color("bg"), Some("#ffffff"));
    assert_eq!(theme.color("missing"), None);
}
