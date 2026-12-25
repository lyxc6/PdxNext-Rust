use pdxnext_rust::contracts::UpdateChannel;
use pdxnext_rust::store::{Store, UpdateCheck};
use pdxnext_rust::updates::{prepare_staged, save_check, take_install_result, valid_sha256, InstallMode, Installation};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(label: &str) -> std::path::PathBuf {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let dir = std::env::temp_dir().join(format!("pdxnext-updates-{label}-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn detects_all_install_modes() {
    let dir = temp_dir("modes");
    let executable = dir.join("pdxnext-rust.exe");
    fs::write(&executable, b"fixture").unwrap();
    assert_eq!(Installation::detect(&executable).unwrap().mode, InstallMode::Portable);
    fs::write(dir.join("install-mode.txt"), "perUser\n").unwrap();
    assert_eq!(Installation::detect(&executable).unwrap().mode, InstallMode::PerUser);
    fs::write(dir.join("install-mode.txt"), "perMachine\n").unwrap();
    assert_eq!(Installation::detect(&executable).unwrap().mode, InstallMode::PerMachine);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn install_result_is_only_consumed_once() {
    let dir = temp_dir("result");
    fs::create_dir_all(dir.join("updates")).unwrap();
    fs::write(dir.join("updates").join("last-install.txt"), "failed\ninstaller exit code 5\n").unwrap();
    let first = take_install_result(&dir).unwrap();
    assert!(!first.0);
    assert_eq!(first.1, "installer exit code 5");
    assert!(take_install_result(&dir).is_none());
    let store = Store::open(&dir).unwrap();
    let consumed: i64 = store.raw_connection().unwrap().query_row(
        "SELECT COUNT(*) FROM update_results WHERE consumed_at IS NOT NULL", [], |row| row.get(0)).unwrap();
    assert_eq!(consumed, 1);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn validates_manifest_hash_format() {
    assert!(valid_sha256(&"a".repeat(64)));
    assert!(!valid_sha256("abc"));
    assert!(!valid_sha256(&"z".repeat(64)));
}

#[test]
fn manifest_change_during_download_discards_the_unregistered_package() {
    let dir = temp_dir("manifest-change");
    let payload_source = dir.join("source").join("PdxNext-Setup.exe");
    fs::create_dir_all(payload_source.parent().unwrap()).unwrap();
    fs::write(&payload_source, b"verified manifest-bound payload").unwrap();
    let expected = {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(b"verified manifest-bound payload"))
    };
    let store = Store::open(&dir).unwrap();
    let repo = store.repos().updates;
    let manifest_url = "https://example.invalid/update.json?channel=beta";
    let channel = UpdateChannel {
        channel: "beta".to_string(),
        manifest_url: manifest_url.to_string(),
        current_version: "0.1.0".to_string(),
        available_version: Some("0.3.0".to_string()),
        checked_at: Some("1700000000".to_string()),
        notes: String::new(),
        download_url: Some(payload_source.to_string_lossy().to_string()),
        sha256: Some(expected.clone()),
        portable_download_url: None,
        portable_sha256: None,
    };
    save_check(&repo, &channel, "available").unwrap();
    let directory = dir.join("updates").join("package-manifest-change");
    let error = prepare_staged(
        &payload_source.to_string_lossy(), &expected, Some("0.3.0"), manifest_url,
        Some(&repo), &dir, &directory,
        |_| {
            repo.save_check(&UpdateCheck {
                manifest_url: manifest_url.to_string(), sha256: Some("b".repeat(64)),
                available_version: Some("0.4.0".to_string()), status: "available".to_string(),
                checked_at: 1_700_000_001_000, ..UpdateCheck::default()
            }).unwrap();
            true
        },
    ).unwrap_err();
    assert!(error.to_string().contains("清单已变化"));
    assert!(!directory.exists());
    assert!(repo.find_ready(&expected).unwrap().is_none());
    let _ = fs::remove_dir_all(&dir);
}
#[test]
fn portable_update_is_staged_and_recovered_with_its_own_checksum() {
    use pdxnext_rust::updates::{parse_manifest, recover_ready_package, sha256_file};

    let dir = temp_dir("portable");
    let payload = dir.join("source-portable.zip");
    fs::write(&payload, b"verified portable fixture").unwrap();
    let sha256 = sha256_file(&payload).unwrap();
    let source = dir.join("update.json");
    let source = source.to_str().unwrap();
    let manifest = serde_json::json!({
        "product": "pdxnext-rust",
        "version": "99.0.0",
        "url": dir.join("setup.exe"),
        "sha256": "a".repeat(64),
        "portable": {"url": payload, "sha256": sha256},
    });
    let channel = parse_manifest(source, &manifest.to_string()).unwrap();
    let store = Store::open(&dir).unwrap();
    let repo = store.repos().updates;
    save_check(&repo, &channel, "available").unwrap();
    let staging = dir.join("updates").join("package-portable");
    let package = prepare_staged(
        channel.portable_download_url.as_deref().unwrap(), &sha256, Some("99.0.0"),
        source, Some(&repo), &dir, &staging, |_| true,
    ).unwrap();
    assert_eq!(package.extension().and_then(|ext| ext.to_str()), Some("zip"));
    save_check(&repo, &channel, "available").unwrap();
    assert_eq!(recover_ready_package(&repo, Some(&sha256), &dir).unwrap(), Some(package));
    assert!(recover_ready_package(&repo, channel.sha256.as_deref(), &dir).unwrap().is_none());
    drop(repo);
    drop(store);
    let _ = fs::remove_dir_all(dir);
}
