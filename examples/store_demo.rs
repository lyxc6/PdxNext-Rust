//! Small end-to-end example of the unified store.
//!
//! Run with `cargo run --example store_demo --offline`.

use pdxnext_rust::contracts::{PlaySet, PlaySetMod};
use pdxnext_rust::store::Store;
use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let root = std::env::temp_dir().join(format!("pdxnext-store-demo-{stamp}"));
    std::fs::create_dir_all(&root)?;

    let store = Store::open(&root)?;
    let repos = store.repos();

    repos.settings.save(&json!({
        "language": "zh-CN",
        "theme": "midnight",
        "translation_api_key": "demo-secret"
    }))?;

    repos.playsets.save(&PlaySet {
        id: "demo-playset".to_string(),
        game_id: "ck3".to_string(),
        name: "Demo".to_string(),
        active: true,
        mods: vec![PlaySetMod {
            mod_id: "mod/ugc_2218867072.mod".to_string(),
            enabled: true,
            position: 0,
        }],
        disabled_dlcs: vec!["dlc001".to_string()],
        updated_at: "2026-12-18T00:00:00Z".to_string(),
    })?;

    println!("database: {}", store.path().display());
    println!("settings: {:?}", repos.settings.load()?);
    println!("active playset: {:?}", repos.playsets.active("ck3")?);
    println!("search hits: {}", repos.mods.search("ck3", "demo", 10)?.len());

    drop(repos);
    drop(store);
    // The writer thread may still be closing its WAL handles for a moment.
    for _ in 0..20 {
        if std::fs::remove_dir_all(&root).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(())
}
