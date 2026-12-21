//! Regression coverage for the "Saves & backups" page.
//!
//! Every case runs against an isolated copy of a game save directory and an
//! isolated application data root, so no test touches the real profile. The
//! assertions mirror what the page shows: staged discovery, filterable rows,
//! backup quota accounting, restore-as-copy, trash and manual deletion.

use pdxnext_rust::contracts::{
    Capabilities, ErrorKind, GameInstallation, ModEntry, ModSource, PlaySet, PlaySetMod,
};
use pdxnext_rust::games;
use pdxnext_rust::playsets::PlaySetService;
use pdxnext_rust::saves;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(name: &str) -> Self {
        let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pdxnext-saves-page-{name}-{}-{sequence}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn fixture_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)
}

fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn fixture_game(id: &str, user_data_dir: PathBuf, install_root: PathBuf) -> GameInstallation {
    let support = games::known_support(id);
    GameInstallation {
        id: id.to_string(),
        raw_game_id: id.to_string(),
        display_name: games::known_display_name(id).unwrap_or(id).to_string(),
        version: "1.0.0".to_string(),
        raw_version: "1.0.0".to_string(),
        install_root: install_root.clone(),
        launcher_settings_path: install_root.join("launcher-settings.json"),
        user_data_dir: user_data_dir.clone(),
        exe_path: install_root.join("game.exe"),
        exe_args: Vec::new(),
        format_version: "0".to_string(),
        support,
        capabilities: Capabilities::for_game(id, support),
        app_id: games::known_steam_app_id(id),
        theme_file: None,
        dlc_path: install_root.clone(),
        mod_path: user_data_dir.join("mod"),
        discovery_source: "fixture".to_string(),
        missing: false,
    }
}

/// A CK3 installation whose save folder holds one real save file.
fn setup_ck3(temp: &TempDir) -> (GameInstallation, PathBuf, PathBuf) {
    let user = temp.path().join("ck3-user");
    let install = temp.path().join("ck3-install");
    fs::create_dir_all(&install).unwrap();
    let save_dir = user.join("save games");
    fs::create_dir_all(&save_dir).unwrap();
    fs::copy(
        fixture_path("fixtures/full/saves/ck3/sample.ck3"),
        save_dir.join("sample.ck3"),
    )
    .unwrap();
    let data_root = temp.path().join("data");
    (
        fixture_game("ck3", user, install),
        data_root,
        save_dir,
    )
}

struct BackupFixture {
    game: GameInstallation,
    data_root: PathBuf,
    save_dir: PathBuf,
    original_path: PathBuf,
    original_bytes: Vec<u8>,
    backup_id: String,
    backup_body: PathBuf,
    sidecar: PathBuf,
}

fn backup_fixture(temp: &TempDir) -> BackupFixture {
    let (game, data_root, save_dir) = setup_ck3(temp);
    let original_path = save_dir.join("sample.ck3");
    let original_bytes = fs::read(&original_path).unwrap();
    let original = saves::scan_save_files(&game, &data_root).unwrap()[0].clone();
    let backup = saves::backup_save(&game, &original.id, &data_root).unwrap();
    let backup_body = backup.backup_path.clone().unwrap();
    let sidecar = PathBuf::from(format!("{}.json", backup_body.display()));
    BackupFixture {
        game,
        data_root,
        save_dir,
        original_path,
        original_bytes,
        backup_id: backup.id,
        backup_body,
        sidecar,
    }
}

fn update_sidecar(path: &Path, update: impl FnOnce(&mut serde_json::Value)) {
    let mut sidecar: serde_json::Value =
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    update(&mut sidecar);
    fs::write(path, serde_json::to_vec_pretty(&sidecar).unwrap()).unwrap();
}

fn assert_original_untouched(fixture: &BackupFixture) {
    assert_eq!(
        fs::read(&fixture.original_path).unwrap(),
        fixture.original_bytes
    );
    assert_eq!(fs::read_dir(&fixture.save_dir).unwrap().count(), 1);
}

fn seed_backup(
    directory: &Path,
    body_name: &str,
    original_file_name: &str,
    original_path: &Path,
    created_utc: &str,
) {
    let body = directory.join(body_name);
    write(&body, b"xx");
    write(
        PathBuf::from(format!("{}.json", body.display())),
        format!(
            concat!(
                r#"{{"schemaVersion":1,"originalPath":"{}","originalFileName":"{}","#,
                r#""sizeBytes":2,"sha256":"{}","gameId":"ck3","createdUtc":"{}"}}"#
            ),
            original_path.to_string_lossy().replace('\\', "\\\\"),
            original_file_name,
            "0".repeat(64),
            created_utc
        ),
    );
}

#[test]
fn page_lists_rows_before_metadata_is_parsed_and_then_fills_them_in() {
    let temp = TempDir::new("staged");
    let (game, data_root, save_dir) = setup_ck3(&temp);

    // Stage one only touches the file system metadata, so the row is usable
    // right away but the in-game summary is still empty.
    let mut staged = saves::scan_save_files(&game, &data_root).unwrap();
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0].file_name, "sample.ck3");
    assert_eq!(staged[0].game_id, "ck3");
    assert_eq!(
        staged[0].size_bytes,
        fs::metadata(save_dir.join("sample.ck3")).unwrap().len()
    );
    assert!(!staged[0].modified.is_empty());
    assert!(staged[0].version.is_empty());
    assert!(staged[0].player.is_empty());
    assert!(staged[0].country.is_empty());
    assert!(staged[0].backup_path.is_none());

    // Stage two reads the save body and fills the summary in.
    saves::enrich_save_files(&mut staged);
    assert_eq!(staged[0].in_game_date, "867.1.1");
    assert_eq!(staged[0].version, "1.21.0.3");
    assert_eq!(staged[0].player, "酋长君士坦斯");
    assert_eq!(staged[0].country, "德斯蒙德");

    // The combined scan is what the page uses for a full refresh.
    let combined = saves::scan_saves(&game, &data_root).unwrap();
    assert_eq!(combined.len(), 1);
    assert_eq!(combined[0].version, "1.21.0.3");
}

#[test]
fn page_keeps_unreadable_saves_visible_instead_of_hiding_them() {
    let temp = TempDir::new("degraded");
    let (game, data_root, save_dir) = setup_ck3(&temp);
    write(save_dir.join("broken.ck3"), b"this is not a save file");

    let mut rows = saves::scan_save_files(&game, &data_root).unwrap();
    assert_eq!(rows.len(), 2);
    let broken = rows
        .iter_mut()
        .find(|row| row.file_name == "broken.ck3")
        .expect("the unreadable save is still listed");
    assert!(broken.version.is_empty());

    // Enriching never fails the page: the row simply keeps its empty summary.
    saves::enrich_save_files(&mut rows);
    let broken = rows
        .iter()
        .find(|row| row.file_name == "broken.ck3")
        .unwrap();
    assert!(broken.version.is_empty());
    assert!(broken.player.is_empty());
}

#[test]
fn page_discovers_the_cities_skylines_crp_layout() {
    let temp = TempDir::new("crp");
    let user = temp.path().join("cities-skylines");
    let install = temp.path().join("cities-install");
    fs::create_dir_all(&install).unwrap();
    let save_dir = user.join("Saves");
    fs::create_dir_all(&save_dir).unwrap();
    write(save_dir.join("city.crp"), b"colossal save payload");
    let game = fixture_game("cities_skylines", user, install);
    let data_root = temp.path().join("data");

    assert!(saves::supports_local_saves(&game));
    let rows = saves::scan_save_files(&game, &data_root).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].file_name, "city.crp");
    assert_eq!(rows[0].game_id, "cities_skylines");
}

#[test]
fn page_only_enables_continue_when_the_game_advertised_a_resume_target() {
    let temp = TempDir::new("continue");
    let user = temp.path().join("ck3-user");
    let install = temp.path().join("ck3-install");
    fs::create_dir_all(&install).unwrap();
    fs::create_dir_all(&user).unwrap();
    let game = fixture_game("ck3", user.clone(), install);

    assert!(!saves::has_continue_marker(&game));

    write(user.join("continue_game.json"), br#"{"title":"   "}"#);
    assert!(!saves::has_continue_marker(&game));

    write(user.join("continue_game.json"), b"not json at all");
    assert!(!saves::has_continue_marker(&game));

    write(user.join("continue_game.json"), br#"{"title":"Autosave 867.1.1"}"#);
    assert!(saves::has_continue_marker(&game));

    fs::remove_file(user.join("continue_game.json")).unwrap();
    assert!(!saves::has_continue_marker(&game));
}

#[test]
fn page_backup_restore_trash_and_delete_work_on_an_isolated_copy() {
    let temp = TempDir::new("roundtrip");
    let (game, data_root, save_dir) = setup_ck3(&temp);
    let original_path = save_dir.join("sample.ck3");
    let original_bytes = fs::read(&original_path).unwrap();

    // Backup keeps the game file untouched and stores a verified copy.
    let original = saves::scan_save_files(&game, &data_root).unwrap()[0].clone();
    let backup = saves::backup_save(&game, &original.id, &data_root).unwrap();
    assert!(backup.is_backup);
    assert_eq!(fs::read(&original_path).unwrap(), original_bytes);
    let backup_body = backup.backup_path.clone().unwrap();
    assert!(backup_body.is_file());
    assert!(fs::read_to_string(format!("{}.json", backup_body.display()))
        .unwrap()
        .contains("\"schemaVersion\""));

    // Restore writes a copy next to the original and never overwrites it.
    let restored = saves::restore_backup(&backup.id, &data_root).unwrap();
    assert_ne!(restored.path, original_path);
    assert_eq!(fs::read(&restored.path).unwrap(), original_bytes);
    assert_eq!(fs::read(&original_path).unwrap(), original_bytes);

    // The backup list is what the "Backups" tab renders.
    let records = saves::list_backup_records(&data_root).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].id, backup.id);
    assert_eq!(records[0].game_id, "ck3");
    assert!(!records[0].in_trash);
    assert!(records[0].parse_error.is_none());

    // Trash removes the game file but keeps a recoverable copy.
    let trashed = saves::trash_save(&game, &original.id, &data_root).unwrap();
    assert!(!original_path.exists());
    assert!(trashed.backup_path.clone().unwrap().is_file());
    let trash_records = saves::list_backup_records(&data_root).unwrap();
    assert_eq!(trash_records.len(), 2);
    assert_eq!(trash_records.iter().filter(|record| record.in_trash).count(), 1);
    // Trash still occupies disk, but only the regular backup counts against
    // the quota that blocks new backups.
    let after_trash = saves::backup_usage(&data_root).unwrap();
    assert_eq!(after_trash.backup_count, 1);
    assert_eq!(after_trash.trash_count, 1);
    assert_eq!(after_trash.quota.used_bytes, backup.size_bytes);
    assert_eq!(after_trash.total_bytes, backup.size_bytes * 2);

    // Restoring from trash writes a new copy into the original folder.
    let restored_trash = saves::restore_backup(&trashed.id, &data_root).unwrap();
    assert!(restored_trash.path.is_file());
    assert_eq!(fs::read(&restored_trash.path).unwrap(), original_bytes);
    assert!(!original_path.exists());

    // Manual deletion removes the selected record and keeps the rest.
    saves::backup::delete_backup(&trashed.id, &data_root).unwrap();
    let body = trashed.backup_path.clone().unwrap();
    assert!(!body.exists());
    assert!(!PathBuf::from(format!("{}.json", body.display())).exists());
    let remaining = saves::list_backup_records(&data_root).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, backup.id);
    assert!(saves::backup::delete_backup("missing-id", &data_root).is_err());
}

#[test]
fn page_refuses_to_restore_a_backup_without_a_readable_sidecar() {
    let temp = TempDir::new("damaged");
    let (game, data_root, save_dir) = setup_ck3(&temp);
    let original_path = save_dir.join("sample.ck3");
    let original_bytes = fs::read(&original_path).unwrap();

    let original = saves::scan_save_files(&game, &data_root).unwrap()[0].clone();
    let backup = saves::backup_save(&game, &original.id, &data_root).unwrap();
    let sidecar = PathBuf::from(format!(
        "{}.json",
        backup.backup_path.clone().unwrap().display()
    ));
    write(&sidecar, b"{ this is not valid json");

    // The page marks the record as damaged and disables the restore action.
    let records = saves::list_backup_records(&data_root).unwrap();
    assert_eq!(records.len(), 1);
    assert!(records[0].parse_error.is_some());

    // The restore itself fails and the game save is left alone.
    let error = saves::restore_backup(&backup.id, &data_root).unwrap_err();
    assert!(error.to_string().contains("无法恢复") || error.to_string().contains("校验"));
    assert_eq!(fs::read(&original_path).unwrap(), original_bytes);
    assert_eq!(fs::read_dir(&save_dir).unwrap().count(), 1);
}

#[test]
fn page_reports_backup_quota_and_frees_it_on_cleanup() {
    let temp = TempDir::new("quota");
    let (game, data_root, _save_dir) = setup_ck3(&temp);

    let empty = saves::backup_usage(&data_root).unwrap();
    assert_eq!(empty.backup_count, 0);
    assert_eq!(empty.trash_count, 0);
    assert_eq!(empty.quota.limit_bytes, saves::DEFAULT_BACKUP_QUOTA_BYTES);
    assert!(!empty.quota.exceeded);

    let original = saves::scan_save_files(&game, &data_root).unwrap()[0].clone();
    let backup = saves::backup_save(&game, &original.id, &data_root).unwrap();
    let used = saves::backup_usage(&data_root).unwrap();
    assert_eq!(used.backup_count, 1);
    assert_eq!(used.total_bytes, backup.size_bytes);
    assert_eq!(used.quota.used_bytes, used.total_bytes);
    assert!(!used.quota.exceeded);

    // Manual cleanup is the only way the quota is released again.
    let removed = saves::cleanup_backups(&data_root, 0).unwrap();
    assert!(!removed.is_empty());
    let after = saves::backup_usage(&data_root).unwrap();
    assert_eq!(after.backup_count, 0);
    assert_eq!(after.total_bytes, 0);
    assert!(saves::list_backup_records(&data_root).unwrap().is_empty());
}

#[test]
fn page_rejects_a_new_backup_once_the_per_game_quota_is_reached() {
    let temp = TempDir::new("per-game-limit");
    let (game, data_root, save_dir) = setup_ck3(&temp);
    // A one byte save keeps the fixture cheap.
    let small = save_dir.join("tiny.ck3");
    write(&small, b"x");

    let id = saves::scan_save_files(&game, &data_root)
        .unwrap()
        .into_iter()
        .find(|entry| entry.file_name == "tiny.ck3")
        .unwrap()
        .id;

    // Seed the store with the per-game maximum minus one so the limit is
    // reached without writing two hundred bodies through the full flow.
    let directory = saves::backup_dir_for_game(&data_root, "ck3");
    for index in 0..(saves::MAX_BACKUPS_PER_GAME - 1) {
        let body = directory.join(format!("seed-{index}.bak"));
        write(&body, b"x");
        write(
            PathBuf::from(format!("{}.json", body.display())),
            format!(
                concat!(
                    r#"{{"schemaVersion":1,"originalPath":"{}","originalFileName":"tiny.ck3","#,
                    r#""sizeBytes":1,"sha256":"{}","gameId":"ck3","createdUtc":"2026-01-01T00:{:02}:{:02}Z"}}"#
                ),
                small.to_string_lossy().replace('\\', "\\\\"),
                "0".repeat(64),
                index / 60,
                index % 60
            ),
        );
    }
    let usage = saves::backup_usage(&data_root).unwrap();
    assert_eq!(usage.backup_count, saves::MAX_BACKUPS_PER_GAME - 1);

    // The last free slot still works.
    saves::backup_save(&game, &id, &data_root).unwrap();
    assert_eq!(
        saves::backup_usage(&data_root).unwrap().backup_count,
        saves::MAX_BACKUPS_PER_GAME
    );

    // The next one is refused with the quota message the page shows.
    let error = saves::backup_save(&game, &id, &data_root).unwrap_err();
    assert!(error.to_string().contains("配额"));
    assert_eq!(
        saves::backup_usage(&data_root).unwrap().backup_count,
        saves::MAX_BACKUPS_PER_GAME
    );
}

#[test]
fn page_distinguishes_a_missing_save_folder_from_an_empty_one() {
    let temp = TempDir::new("scan-state");
    // Keep the documented fallback inside this fixture instead of looking at
    // the real Documents folder on the test machine.
    let previous_documents = std::env::var_os("PDX_DOCUMENTS");
    std::env::set_var("PDX_DOCUMENTS", temp.path().join("documents"));
    let user = temp.path().join("ck3-user");
    let install = temp.path().join("ck3-install");
    fs::create_dir_all(&install).unwrap();
    let data_root = temp.path().join("data");
    let expected = user.join("save games");
    let game = fixture_game("ck3", user, install);

    // The install is known but the folder has never been created.
    assert_eq!(
        saves::expected_save_dir(&game).unwrap(),
        expected,
        "the expected path is shown before the folder exists"
    );
    assert!(saves::save_dirs(&game).unwrap().is_empty());
    let (rows, state) = saves::scan_save_files_with_state(&game, &data_root).unwrap();
    assert!(rows.is_empty());
    assert_eq!(state, saves::SaveScanState::NoDirectory);

    // An existing folder with no matching save is a different state.
    fs::create_dir_all(&expected).unwrap();
    let (rows, state) = saves::scan_save_files_with_state(&game, &data_root).unwrap();
    assert!(rows.is_empty());
    assert_eq!(state, saves::SaveScanState::Empty);

    // Unrelated extensions do not count as saves.
    write(expected.join("notes.txt"), b"not a save");
    let (rows, state) = saves::scan_save_files_with_state(&game, &data_root).unwrap();
    assert!(rows.is_empty());
    assert_eq!(state, saves::SaveScanState::Empty);

    // One real save flips the state and the legacy API keeps returning rows.
    fs::copy(
        fixture_path("fixtures/full/saves/ck3/sample.ck3"),
        expected.join("sample.ck3"),
    )
    .unwrap();
    let (rows, state) = saves::scan_save_files_with_state(&game, &data_root).unwrap();
    assert_eq!(state, saves::SaveScanState::Ready);
    assert_eq!(rows.len(), 1);
    assert_eq!(saves::scan_save_files(&game, &data_root).unwrap().len(), 1);
    match previous_documents {
        Some(value) => std::env::set_var("PDX_DOCUMENTS", value),
        None => std::env::remove_var("PDX_DOCUMENTS"),
    }
}

#[test]
fn page_lists_saves_newest_first_with_a_stable_tie_break() {
    let temp = TempDir::new("order");
    let (game, data_root, save_dir) = setup_ck3(&temp);
    fs::remove_file(save_dir.join("sample.ck3")).unwrap();
    let base = SystemTime::now() - Duration::from_secs(600);
    for name in ["b-older.ck3", "a-older.ck3", "newest.ck3"] {
        let path = save_dir.join(name);
        write(&path, b"x");
        let modified = if name == "newest.ck3" {
            base + Duration::from_secs(300)
        } else {
            base + Duration::from_secs(100)
        };
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    }

    let rows = saves::scan_save_files(&game, &data_root).unwrap();
    let names: Vec<&str> = rows.iter().map(|row| row.file_name.as_str()).collect();
    assert_eq!(names, vec!["newest.ck3", "a-older.ck3", "b-older.ck3"]);
    // A second scan returns the same order.
    let again = saves::scan_save_files(&game, &data_root).unwrap();
    let again_names: Vec<&str> = again.iter().map(|row| row.file_name.as_str()).collect();
    assert_eq!(names, again_names);
}

#[test]
fn page_marks_a_backup_damaged_when_its_body_or_sidecar_disagrees() {
    let temp = TempDir::new("sidecar-mismatch");
    let fixture = backup_fixture(&temp);

    // A body whose size no longer matches the sidecar cannot be restored.
    fs::write(&fixture.backup_body, b"truncated").unwrap();
    let records = saves::list_backup_records(&fixture.data_root).unwrap();
    assert_eq!(records.len(), 1);
    assert!(
        records[0]
            .parse_error
            .as_deref()
            .is_some_and(|reason| reason.contains("大小")),
        "unexpected reason: {:?}",
        records[0].parse_error
    );
    assert!(saves::restore_backup(&fixture.backup_id, &fixture.data_root).is_err());
    assert_original_untouched(&fixture);

    // A malformed checksum is rejected before any file is written.
    fs::write(&fixture.backup_body, &fixture.original_bytes).unwrap();
    update_sidecar(&fixture.sidecar, |sidecar| {
        sidecar["sha256"] = "not-a-hash".into();
    });
    let records = saves::list_backup_records(&fixture.data_root).unwrap();
    assert!(records[0].parse_error.is_some());
    assert!(saves::restore_backup(&fixture.backup_id, &fixture.data_root).is_err());
    assert_original_untouched(&fixture);

    // A relative original path is never used as a restore target.
    update_sidecar(&fixture.sidecar, |sidecar| {
        sidecar["sha256"] = fixture_sha256(&fixture.original_bytes).into();
        sidecar["originalPath"] = "relative/sample.ck3".into();
    });
    let records = saves::list_backup_records(&fixture.data_root).unwrap();
    assert!(records[0].parse_error.is_some());
    assert!(saves::restore_backup(&fixture.backup_id, &fixture.data_root).is_err());
    assert_original_untouched(&fixture);
}

fn fixture_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn page_rejects_a_backup_whose_body_changed_after_the_sidecar_was_written() {
    let temp = TempDir::new("hash-mismatch");
    let fixture = backup_fixture(&temp);
    let mut tampered = fixture.original_bytes.clone();
    tampered.extend_from_slice(b"tampered");
    fs::write(&fixture.backup_body, &tampered).unwrap();
    update_sidecar(&fixture.sidecar, |sidecar| {
        sidecar["sizeBytes"] = serde_json::json!(tampered.len() as u64);
    });

    // The sidecar now describes the tampered size, so the record looks fine;
    // only the SHA-256 check can catch the changed body.
    let records = saves::list_backup_records(&fixture.data_root).unwrap();
    assert_eq!(records.len(), 1);
    assert!(records[0].parse_error.is_none());
    let error = saves::restore_backup(&fixture.backup_id, &fixture.data_root).unwrap_err();
    assert!(error.to_string().contains("校验"), "unexpected: {error}");
    assert_original_untouched(&fixture);
}

#[test]
fn page_restore_does_not_overwrite_and_leaves_no_partial_file() {
    let temp = TempDir::new("restore-collision");
    let fixture = backup_fixture(&temp);
    let first = saves::restore_backup(&fixture.backup_id, &fixture.data_root).unwrap();
    let second = saves::restore_backup(&fixture.backup_id, &fixture.data_root).unwrap();
    assert_ne!(first.path, second.path);
    assert_ne!(first.path, fixture.original_path);
    assert_eq!(fs::read(&first.path).unwrap(), fixture.original_bytes);
    assert_eq!(fs::read(&second.path).unwrap(), fixture.original_bytes);
    assert_eq!(
        fs::read(&fixture.original_path).unwrap(),
        fixture.original_bytes
    );
    assert_eq!(fs::read_dir(&fixture.save_dir).unwrap().count(), 3);
    let partials: Vec<_> = fs::read_dir(&fixture.save_dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
        .collect();
    assert!(partials.is_empty(), "restore left a partial file");
}

#[test]
fn page_trash_failure_rolls_back_the_recovery_copy() {
    let temp = TempDir::new("trash-rollback");
    let fixture = backup_fixture(&temp);
    let entry = saves::scan_save_files(&fixture.game, &fixture.data_root)
        .unwrap()
        .into_iter()
        .find(|entry| entry.path == fixture.original_path)
        .unwrap();

    // Hold the source open without delete sharing so removing it fails after
    // the recovery copy has already been written.
    use std::os::windows::fs::OpenOptionsExt;
    let _locked = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&fixture.original_path)
        .unwrap();
    assert!(saves::trash_save(&fixture.game, &entry.id, &fixture.data_root).is_err());
    assert_eq!(fs::read(&fixture.original_path).unwrap(), fixture.original_bytes);
    // Only the earlier backup remains; the half-finished Trash copy is gone.
    let records = saves::list_backup_records(&fixture.data_root).unwrap();
    assert_eq!(records.len(), 1);
    assert!(records.iter().all(|record| !record.in_trash));
}

#[test]
fn page_cleanup_prunes_orphans_and_old_backups_only() {
    let temp = TempDir::new("cleanup-candidates");
    let (game, data_root, save_dir) = setup_ck3(&temp);
    let original_path = save_dir.join("sample.ck3");
    let directory = saves::backup_dir_for_game(&data_root, "ck3");
    for index in 0..12 {
        seed_backup(
            &directory,
            &format!("seed-{index:02}.bak"),
            "sample.ck3",
            &original_path,
            &format!("2026-01-01T00:{index:02}:00Z"),
        );
    }
    write(directory.join("orphan.bak.json"), b"{}");
    write(directory.join("stale.tmp"), b"x");
    let trash_directory = saves::trash_dir_for_game(&data_root, "ck3");
    seed_backup(
        &trash_directory,
        "trashed.bak",
        "sample.ck3",
        &original_path,
        "2026-02-01T00:00:00Z",
    );

    let candidates = saves::cleanup_candidate_count(&data_root, 10).unwrap();
    assert_eq!(candidates, 2 * 2 + 1 + 1 + 2);

    let removed = saves::cleanup_backups(&data_root, 10).unwrap();
    assert_eq!(removed.len(), candidates);
    let remaining = saves::list_backup_records(&data_root).unwrap();
    assert_eq!(remaining.len(), 10);
    assert!(remaining.iter().all(|record| !record.in_trash));
    let newest: Vec<&str> = remaining.iter().map(|record| record.created_utc.as_str()).collect();
    assert!(newest.contains(&"2026-01-01T00:11:00Z"));
    assert!(!newest.contains(&"2026-01-01T00:00:00Z"));
    assert_eq!(saves::cleanup_candidate_count(&data_root, 10).unwrap(), 0);
    // A game with no candidates keeps its saves.
    assert_eq!(saves::scan_save_files(&game, &data_root).unwrap().len(), 1);
}

#[test]
fn page_reports_a_missing_source_with_not_found() {
    let temp = TempDir::new("missing-source");
    let (game, data_root, save_dir) = setup_ck3(&temp);
    let entry = saves::scan_save_files(&game, &data_root).unwrap()[0].clone();
    fs::remove_file(save_dir.join("sample.ck3")).unwrap();

    // The page rescans on this kind, so the stale row disappears.
    let error = saves::backup_save(&game, &entry.id, &data_root).unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotFound);
    let error = saves::trash_save(&game, &entry.id, &data_root).unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotFound);
}

fn save_mod_entry(reference: &str) -> saves::SaveModEntry {
    saves::SaveModEntry {
        reference: reference.to_string(),
        name: None,
        version: None,
    }
}

fn mod_entry(
    id: &str,
    name: &str,
    workshop_id: Option<&str>,
    version: &str,
) -> ModEntry {
    ModEntry {
        id: id.to_string(),
        game_id: "ck3".to_string(),
        name: name.to_string(),
        version: version.to_string(),
        supported_version: "1.*".to_string(),
        path: None,
        archive_path: None,
        thumbnail_path: None,
        size_bytes: 0,
        workshop_id: workshop_id.map(str::to_string),
        source: ModSource::Local,
        description: String::new(),
        tags: Vec::new(),
        enabled: false,
        in_playset: false,
        unregistered: false,
        warning: None,
    }
}

fn playset_with_mods(id: &str, name: &str, mods: &[&str]) -> PlaySet {
    PlaySet {
        id: id.to_string(),
        game_id: "ck3".to_string(),
        name: name.to_string(),
        active: false,
        mods: mods
            .iter()
            .enumerate()
            .map(|(position, mod_id)| PlaySetMod {
                mod_id: (*mod_id).to_string(),
                enabled: true,
                position,
            })
            .collect(),
        disabled_dlcs: Vec::new(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn write_text_save(directory: &Path, name: &str, meta_body: &str) -> PathBuf {
    let path = directory.join(name);
    write(
        &path,
        format!("SAV0header\nmeta_data={{\n{meta_body}\n}}\ngamestate={{\n}}\n"),
    );
    path
}

#[test]
fn page_reads_save_mods_and_keeps_unknown_separate_from_empty() {
    let temp = TempDir::new("save-mods");
    let directory = temp.path().join("saves");
    fs::create_dir_all(&directory).unwrap();
    let with_mods = write_text_save(
        &directory,
        "with_mods.ck3",
        "version=\"1.0\"\nmods={\n \"mod/ugc_111.mod\"\n \"222\"\n}\n",
    );
    match saves::read_save_mods(&with_mods, None).unwrap() {
        saves::SaveModList::Known { source, mods } => {
            assert_eq!(source, "meta_data.mods");
            let references: Vec<&str> =
                mods.iter().map(|entry| entry.reference.as_str()).collect();
            assert_eq!(references, vec!["mod/ugc_111.mod", "222"]);
        }
        other => panic!("expected a known mod list, got {other:?}"),
    }

    let without_mods = write_text_save(&directory, "without_mods.ck3", "version=\"1.0\"\n");
    assert!(matches!(
        saves::read_save_mods(&without_mods, None).unwrap(),
        saves::SaveModList::Unknown { .. }
    ));

    let empty = write_text_save(&directory, "empty.ck3", "mods={\n}\n");
    match saves::read_save_mods(&empty, None).unwrap() {
        saves::SaveModList::Known { mods, .. } => assert!(mods.is_empty()),
        other => panic!("an explicit empty block must stay known, got {other:?}"),
    }
}

#[test]
fn page_reads_save_mods_from_a_binary_token_meta() {
    let temp = TempDir::new("save-mods-binary");
    let directory = temp.path().join("saves");
    fs::create_dir_all(&directory).unwrap();
    fn push_string(bytes: &mut Vec<u8>, value: &str) {
        bytes.extend_from_slice(&0x000fu16.to_le_bytes());
        bytes.extend_from_slice(&(value.len() as u16).to_le_bytes());
        bytes.extend_from_slice(value.as_bytes());
    }
    let mut bytes = b"SAV0header\n".to_vec();
    bytes.extend_from_slice(&0x0003u16.to_le_bytes());
    push_string(&mut bytes, "mods");
    bytes.extend_from_slice(&0x0003u16.to_le_bytes());
    push_string(&mut bytes, "mod/ugc_333.mod");
    push_string(&mut bytes, "mod/ugc_444.mod");
    bytes.extend_from_slice(&0x0004u16.to_le_bytes());
    bytes.extend_from_slice(&0x0004u16.to_le_bytes());
    let path = directory.join("binary.v3");
    write(&path, bytes);
    match saves::read_save_mods(&path, None).unwrap() {
        saves::SaveModList::Known { source, mods } => {
            assert_eq!(source, "meta.mods");
            let references: Vec<&str> =
                mods.iter().map(|entry| entry.reference.as_str()).collect();
            assert_eq!(references, vec!["mod/ugc_333.mod", "mod/ugc_444.mod"]);
        }
        other => panic!("expected a known binary mod list, got {other:?}"),
    }
}

#[test]
fn page_analyzes_a_ck3_save_and_marks_unverifiable_fields_unknown() {
    let temp = TempDir::new("analysis");
    let directory = temp.path().join("saves");
    fs::create_dir_all(&directory).unwrap();
    let path = write_text_save(
        &directory,
        "analyzed.ck3",
        concat!(
            "version=\"1.21.0.3\"\n",
            "meta_date=867.1.1\n",
            "meta_player_name=\"Player\"\n",
            "meta_title_name=\"Title\"\n",
            "meta_country=\"Country\"\n",
            "game_start_date=867.1.1\n",
            "game_rules={\n \"rule_a\"\n \"value_a\"\n}\n",
            "mods={\n \"mod/ugc_111.mod\"\n}\n"
        ),
    );
    let analysis = saves::analyze_save(&path, "ck3", None).unwrap();
    assert_eq!(analysis.character.text(), Some("Player"));
    assert_eq!(analysis.realm.text(), Some("Country · Title"));
    assert_eq!(analysis.date.text(), Some("867.1.1"));
    assert_eq!(analysis.start_date.text(), Some("867.1.1"));
    assert!(analysis.rules.is_known());
    assert!(!analysis.history.is_known());
    assert!(analysis.ironman.is_known());
    match analysis.mods {
        saves::SaveModList::Known { mods, .. } => assert_eq!(mods.len(), 1),
        other => panic!("expected the embedded mod list, got {other:?}"),
    }

    // Another game keeps the summary and mods but marks the CK3-only detail
    // fields unknown instead of pretending they are empty.
    let other = saves::analyze_save(&path, "victoria3", None).unwrap();
    assert!(!other.character.is_known());
    assert!(other.character.reason().is_some());
    assert!(matches!(other.mods, saves::SaveModList::Known { .. }));
}

#[test]
fn page_reports_an_unreadable_save_as_unknown_with_a_reason() {
    let temp = TempDir::new("analysis-unreadable");
    let directory = temp.path().join("saves");
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join("encrypted.ck3");
    write(&path, b"\x01\x02\x03\x04");
    let analysis = saves::analyze_save(&path, "ck3", None).unwrap();
    assert!(!analysis.date.is_known());
    assert!(!analysis.character.is_known());
    assert!(!analysis.notes.is_empty());
}

#[test]
fn page_resolves_save_mods_and_reports_playset_differences() {
    let library = vec![
        mod_entry("mod/alpha.mod", "Alpha", Some("111111111"), "1.0"),
        mod_entry("mod/beta.mod", "Beta", Some("222222222"), "2.0"),
        mod_entry("mod/gamma.mod", "Gamma", None, "3.0"),
    ];
    let save_mods = saves::SaveModList::Known {
        source: "meta_data.mods".to_string(),
        mods: vec![
            save_mod_entry("mod/alpha.mod"),
            save_mod_entry("222222222"),
            save_mod_entry("Gamma"),
            save_mod_entry("unknown.mod"),
        ],
    };
    let game = fixture_game(
        "ck3",
        PathBuf::from("user"),
        PathBuf::from("install"),
    );
    let playset = playset_with_mods(
        "set-1",
        "Main",
        &["mod/beta.mod", "mod/alpha.mod", "mod/extra.mod"],
    );
    let comparison = saves::playset::compare_with_playset(
        &game,
        &library,
        Some(&playset),
        &save_mods,
        "9.9.9",
    );
    assert!(comparison.known);
    assert_eq!(comparison.matched.len(), 2);
    assert_eq!(comparison.missing.len(), 1);
    assert_eq!(comparison.missing[0].mod_id.as_deref(), Some("mod/gamma.mod"));
    assert_eq!(comparison.extra.len(), 1);
    assert_eq!(comparison.extra[0].mod_id.as_str(), "mod/extra.mod");
    assert_eq!(comparison.unresolved.len(), 1);
    assert!(comparison.order_mismatch);
    assert!(comparison
        .version_notes
        .iter()
        .any(|note| note.contains("游戏版本")));

    let unknown = saves::SaveModList::Unknown {
        reason: "no mods field".to_string(),
    };
    let comparison =
        saves::playset::compare_with_playset(&game, &library, Some(&playset), &unknown, "");
    assert!(!comparison.known);
    assert!(comparison.missing.is_empty());
    assert!(comparison.extra.is_empty());
}

#[test]
fn page_creates_a_local_playset_from_a_save() {
    let temp = TempDir::new("playset-from-save");
    let data_root = temp.path().join("data");
    let service = PlaySetService::new(data_root);
    let game = fixture_game(
        "ck3",
        temp.path().join("user"),
        temp.path().join("install"),
    );
    let library = vec![
        mod_entry("mod/alpha.mod", "Alpha", Some("111"), "1.0"),
        mod_entry("mod/beta.mod", "Beta", Some("222"), "2.0"),
    ];
    let save_mods = saves::SaveModList::Known {
        source: "meta_data.mods".to_string(),
        mods: vec![
            save_mod_entry("mod/beta.mod"),
            save_mod_entry("mod/alpha.mod"),
            save_mod_entry("unknown.mod"),
        ],
    };
    let created = saves::playset::create_playset_from_save(
        &service,
        &game,
        "My Save.ck3",
        &library,
        &save_mods,
    )
    .unwrap();
    assert_eq!(created.added, 2);
    assert_eq!(created.unresolved, vec!["unknown.mod".to_string()]);
    assert_eq!(created.playset.name, "My Save");
    let stored = service.get(&created.playset.id).unwrap();
    let ids: Vec<&str> = stored
        .mods
        .iter()
        .map(|item| item.mod_id.as_str())
        .collect();
    assert_eq!(ids, vec!["mod/beta.mod", "mod/alpha.mod"]);

    let second = saves::playset::create_playset_from_save(
        &service,
        &game,
        "My Save.ck3",
        &library,
        &save_mods,
    )
    .unwrap();
    assert_eq!(second.playset.name, "My Save (2)");
}

#[test]
fn page_does_not_report_a_save_referenced_mod_as_extra_when_the_library_lacks_it() {
    // The save names a mod that is no longer installed, so it cannot be
    // resolved against the local library. The playset still enables it: the
    // raw reference proves the save used it, so it is not "extra".
    let library = vec![mod_entry("mod/alpha.mod", "Alpha", Some("111111111"), "1.0")];
    let save_mods = saves::SaveModList::Known {
        source: "meta_data.mods".to_string(),
        mods: vec![
            save_mod_entry("mod/alpha.mod"),
            save_mod_entry("mod/uninstalled.mod"),
        ],
    };
    let game = fixture_game("ck3", PathBuf::from("user"), PathBuf::from("install"));
    let playset = playset_with_mods(
        "set-1",
        "Main",
        &["mod/alpha.mod", "mod/uninstalled.mod"],
    );
    let comparison = saves::playset::compare_with_playset(
        &game,
        &library,
        Some(&playset),
        &save_mods,
        "",
    );
    assert!(comparison.known);
    assert_eq!(comparison.matched.len(), 1);
    assert_eq!(comparison.unresolved.len(), 1);
    assert_eq!(comparison.unresolved[0].reference, "mod/uninstalled.mod");
    assert!(
        comparison.extra.is_empty(),
        "unexpected extra mods: {:?}",
        comparison.extra
    );
    assert!(!comparison.order_mismatch);

    // The same holds when the save stores the bare workshop id while the
    // playset stores the descriptor id for that id.
    let library = vec![mod_entry(
        "mod/alpha.mod",
        "Alpha",
        Some("111111111"),
        "1.0",
    )];
    let save_mods = saves::SaveModList::Known {
        source: "meta_data.mods".to_string(),
        mods: vec![save_mod_entry("mod/alpha.mod"), save_mod_entry("222222222")],
    };
    let playset = playset_with_mods(
        "set-2",
        "Main",
        &["mod/alpha.mod", "mod/workshop_222222222.mod"],
    );
    let comparison = saves::playset::compare_with_playset(
        &game,
        &library,
        Some(&playset),
        &save_mods,
        "",
    );
    assert!(
        comparison.extra.is_empty(),
        "a workshop-id reference in the save must suppress the matching playset row: {:?}",
        comparison.extra
    );
}
