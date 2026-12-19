use pdxnext_rust::updates::{take_install_result, valid_sha256, InstallMode, Installation};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(label: &str) -> std::path::PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "pdxnext-updates-{label}-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn detects_all_install_modes() {
    let dir = temp_dir("modes");
    let executable = dir.join("pdxnext-rust.exe");
    fs::write(&executable, b"fixture").unwrap();
    assert_eq!(
        Installation::detect(&executable).unwrap().mode,
        InstallMode::Portable
    );
    fs::write(dir.join("install-mode.txt"), "perUser\n").unwrap();
    assert_eq!(
        Installation::detect(&executable).unwrap().mode,
        InstallMode::PerUser
    );
    fs::write(dir.join("install-mode.txt"), "perMachine\n").unwrap();
    assert_eq!(
        Installation::detect(&executable).unwrap().mode,
        InstallMode::PerMachine
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn install_result_is_only_consumed_once() {
    let dir = temp_dir("result");
    fs::create_dir_all(dir.join("updates")).unwrap();
    fs::write(
        dir.join("updates").join("last-install.txt"),
        "failed\ninstaller exit code 5\n",
    )
    .unwrap();
    let first = take_install_result(&dir).unwrap();
    assert!(!first.0);
    assert_eq!(first.1, "installer exit code 5");
    assert!(take_install_result(&dir).is_none());
    // Consumption is recorded in the store (`update_results.consumed_at`),
    // not by renaming the legacy file to `last-install-shown.txt`.
    let store = pdxnext_rust::store::Store::open(&dir).unwrap();
    let consumed: i64 = store
        .raw_connection()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM update_results WHERE consumed_at IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(consumed, 1);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn validates_manifest_hash_format() {
    assert!(valid_sha256(&"a".repeat(64)));
    assert!(!valid_sha256("abc"));
    assert!(!valid_sha256(&"z".repeat(64)));
}
