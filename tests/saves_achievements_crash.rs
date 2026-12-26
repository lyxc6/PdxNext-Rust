use pdxnext_rust::achievements::{self, AchievementAvailability, AchievementFilter};
use pdxnext_rust::contracts::{Capabilities, GameInstallation};
use pdxnext_rust::crash;
use pdxnext_rust::games;
use pdxnext_rust::saves;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

const COMPRESSED_SAV_BASE64: &str = "UEsDBBQAAAAIABgikl1Er9w1EAAAAAgAAAAJAAAAZ2FtZXN0YXRlyssvUShKTUwBAAAA//8DAFBLAwQUAAAACAAYIpJdRldIII8AAADyBQAABAAAAG1ldGEqSy0qzszPs1XyqSxKVCgz0TPUM1fiykvMTbVVera1+8X6qU93zH06e68SV0piSaqtkpGRqZmeoaGegaUSV0FOYmVqUTyy4ud9K5+u26bElZxfmldSVAk3Y/ZesHBmUX5ebmKebWVqMVdBYkpKZl66bVliTmnqKG80JEZTQcpoKhhNBSk0TgUAAAAA//8DAFBLAQIUABQAAAAIABgikl1Er9w1EAAAAAgAAAAJAAAAAAAAAAAAAAAAAAAAAABnYW1lc3RhdGVQSwECFAAUAAAACAAYIpJdRldIII8AAADyBQAABAAAAAAAAAAAAAAAAAA3AAAAbWV0YVBLBQYAAAAAAgACAGkAAADoAAAAAAA=";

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
            "pdxnext-line-d-{name}-{}-{sequence}-{stamp}",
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

fn copy_dir_recursive(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap().flatten() {
        let from = entry.path();
        let to = destination.join(entry.file_name());
        if from.is_dir() {
            copy_dir_recursive(&from, &to);
        } else {
            fs::copy(&from, &to).unwrap();
        }
    }
}

fn fixture_game(
    _root: &Path,
    id: &str,
    user_data_dir: PathBuf,
    install_root: PathBuf,
) -> GameInstallation {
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

fn decode_base64(input: &str) -> Vec<u8> {
    fn value(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut output = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0u8;
    for byte in input.bytes() {
        if byte == b'=' || byte.is_ascii_whitespace() {
            continue;
        }
        let Some(value) = value(byte) else {
            panic!("invalid base64 byte");
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push(((buffer >> bits) & 0xFF) as u8);
        }
    }
    output
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut output = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let name = name.as_bytes();
        let offset = output.len() as u32;
        let crc = crc32(data);
        output.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        output.extend_from_slice(&20u16.to_le_bytes());
        output.extend_from_slice(&0x0800u16.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&crc.to_le_bytes());
        output.extend_from_slice(&(data.len() as u32).to_le_bytes());
        output.extend_from_slice(&(data.len() as u32).to_le_bytes());
        output.extend_from_slice(&(name.len() as u16).to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(name);
        output.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let central_offset = output.len() as u32;
    let central_size = central.len() as u32;
    output.extend_from_slice(&central);
    output.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    output.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    output.extend_from_slice(&central_size.to_le_bytes());
    output.extend_from_slice(&central_offset.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output
}

fn setup_ck3_game(temp: &TempDir) -> (GameInstallation, PathBuf, PathBuf) {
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
        fixture_game(temp.path(), "ck3", user, install),
        data_root,
        save_dir,
    )
}

#[test]
fn saves_scan_backup_restore_trash_and_cleanup_are_conflict_safe() {
    let temp = TempDir::new("saves-flow");
    let (game, data_root, save_dir) = setup_ck3_game(&temp);
    let original_path = save_dir.join("sample.ck3");
    let original_bytes = fs::read(&original_path).unwrap();

    let entries = saves::scan_saves(&game, &data_root).unwrap();
    assert_eq!(entries.len(), 1);
    let original = entries[0].clone();
    assert_eq!(original.game_id, "ck3");
    assert_eq!(original.file_name, "sample.ck3");
    assert_eq!(original.in_game_date, "867.1.1");
    assert_eq!(original.version, "1.21.0.3");
    assert_eq!(original.player, "酋长君士坦斯");
    assert_eq!(original.country, "德斯蒙德");
    assert!(!original.is_backup);
    assert!(original.id.starts_with("save-"));

    let backup = saves::backup_save(&game, &original.id, &data_root).unwrap();
    assert!(backup.is_backup);
    assert!(backup.backup_path.as_ref().unwrap().is_file());
    assert_eq!(fs::read(&original_path).unwrap(), original_bytes);
    let backup_path = backup.backup_path.clone().unwrap();
    let sidecar_path = PathBuf::from(format!("{}.json", backup_path.display()));
    assert!(sidecar_path.is_file());
    let sidecar: Value = serde_json::from_slice(&fs::read(&sidecar_path).unwrap()).unwrap();
    assert_eq!(sidecar["schemaVersion"], 1);
    assert_eq!(sidecar["gameId"], "ck3");
    assert_eq!(sidecar["originalFileName"], "sample.ck3");
    assert!(sidecar["sha256"].as_str().unwrap().len() == 64);
    assert_eq!(saves::backup_quota_bytes(), 2 * 1024 * 1024 * 1024);
    let usage = saves::backup_usage(&data_root).unwrap();
    assert_eq!(usage.backup_count, 1);
    assert_eq!(usage.total_bytes, backup.size_bytes);
    assert_eq!(usage.quota.limit_bytes, saves::DEFAULT_BACKUP_QUOTA_BYTES);
    assert!(!usage.quota.exceeded);

    let backups = saves::list_backups(&data_root).unwrap();
    assert_eq!(backups.len(), 1);
    assert_eq!(backups[0].id, backup.id);
    let restored = saves::restore_backup(&backup.id, &data_root).unwrap();
    assert_ne!(restored.path, original_path);
    assert!(restored.path.is_file());
    assert!(restored.file_name.contains("(恢复 "));
    assert_eq!(fs::read(&restored.path).unwrap(), original_bytes);
    assert_eq!(fs::read(&original_path).unwrap(), original_bytes);

    let restored_again = saves::restore_backup(&backup.id, &data_root).unwrap();
    assert_ne!(restored_again.path, restored.path);
    assert_ne!(restored_again.path, original_path);
    assert_eq!(fs::read(&restored_again.path).unwrap(), original_bytes);

    let trashed = saves::trash_save(&game, &original.id, &data_root).unwrap();
    assert!(!original_path.exists());
    assert!(trashed.is_backup);
    let trash_path = trashed.backup_path.clone().unwrap();
    assert!(trash_path.is_file());
    assert!(trash_path.starts_with(data_root.join("save-backups").join("trash").join("ck3")));
    assert_eq!(fs::read(&trash_path).unwrap(), original_bytes);
    assert_eq!(saves::list_trash(&data_root).unwrap().len(), 1);

    let restored_trash = saves::restore_backup(&trashed.id, &data_root).unwrap();
    assert_eq!(fs::read(&restored_trash.path).unwrap(), original_bytes);
    assert!(!original_path.exists());

    // Backup cleanup is explicit, keeps the newest N per game, and removes
    // orphan bodies/sidecars/temp files only when invoked.
    let _second = saves::backup_save(
        &game,
        &saves::scan_saves(&game, &data_root)
            .unwrap()
            .into_iter()
            .find(|entry| entry.path == restored.path)
            .unwrap()
            .id,
        &data_root,
    )
    .unwrap();
    let third = saves::backup_save(
        &game,
        &saves::scan_saves(&game, &data_root)
            .unwrap()
            .into_iter()
            .find(|entry| entry.path == restored.path)
            .unwrap()
            .id,
        &data_root,
    )
    .unwrap();
    let backup_game_dir = saves::backup_dir_for_game(&data_root, "ck3");
    let orphan_body = backup_game_dir.join("orphan.bak");
    let orphan_sidecar = backup_game_dir.join("orphan.bak.json");
    let stray_tmp = backup_game_dir.join("stray.tmp");
    let orphan_body_sidecar = backup_game_dir.join("dangling.bak.json");
    write(&orphan_body, b"orphan");
    write(&orphan_sidecar, b"not json");
    write(&stray_tmp, b"temp");
    write(&orphan_body_sidecar, b"{}");
    assert_eq!(saves::list_backups(&data_root).unwrap().len(), 5);

    let deleted = saves::cleanup_backups(&data_root, 2).unwrap();
    assert!(!deleted.is_empty());
    assert!(!orphan_body.exists());
    assert!(!orphan_sidecar.exists());
    assert!(!stray_tmp.exists());
    assert!(!orphan_body_sidecar.exists());
    let remaining = saves::list_backup_records(&data_root).unwrap();
    assert_eq!(remaining.len(), 2);
    assert!(remaining.iter().all(|record| record.parse_error.is_none()));
    assert!(remaining.iter().any(|record| record.id == third.id));
}

#[test]
fn save_containers_cover_zip_deflate_colossal_binary_and_degraded() {
    let temp = TempDir::new("containers");

    // Compressed Stellaris-style ZIP metadata (deflate + CRC).
    let stellaris_user = temp.path().join("stellaris-user");
    let stellaris_save_dir = stellaris_user.join("save games");
    fs::create_dir_all(&stellaris_save_dir).unwrap();
    let compressed_path = stellaris_save_dir.join("compressed.sav");
    fs::write(&compressed_path, decode_base64(COMPRESSED_SAV_BASE64)).unwrap();
    let stellaris = fixture_game(
        temp.path(),
        "stellaris",
        stellaris_user,
        temp.path().join("stellaris-install"),
    );
    let rows = saves::scan_saves(&stellaris, &temp.path().join("data")).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].file_name, "compressed.sav");
    assert_eq!(rows[0].in_game_date, "2256.11.09");
    assert_eq!(rows[0].version, "Lyra v4.1.7");
    assert_eq!(rows[0].player, "测试玩家");
    assert_eq!(rows[0].country, "测试国家");
    let summary = saves::save_summary(&compressed_path).unwrap();
    assert_eq!(summary.parse_state, "ok");
    assert_eq!(summary.save_name, "测试帝国");

    // Stored ZIP with CS2 SaveGameMetadata JSON.
    let cs2_user = temp.path().join("cs2-user");
    let cs2_save_path = cs2_user
        .join("Saves")
        .join("76561198000000000")
        .join("阿伦德尔 2.cok");
    let metadata = r#"{
        "cityName": "阿伦德尔",
        "version": 1,
        "playerName": "市长",
        "country": "阿伦德尔",
        "simulationDate": {"year": 2027, "month": 3, "day": 9},
        "ironman": true
    }"#;
    let cs2_zip = stored_zip(&[
        ("阿伦德尔 2.SaveGameMetadata", metadata.as_bytes()),
        ("Texture", b"not metadata"),
    ]);
    write(&cs2_save_path, cs2_zip);
    let cs2 = fixture_game(
        temp.path(),
        "cities_skylines_2",
        cs2_user,
        temp.path().join("cs2-install"),
    );
    let cs2_rows = saves::scan_saves(&cs2, &temp.path().join("data")).unwrap();
    assert_eq!(cs2_rows.len(), 1);
    assert_eq!(cs2_rows[0].file_name, "阿伦德尔 2.cok");
    assert_eq!(cs2_rows[0].in_game_date, "2027.03.09");
    assert_eq!(cs2_rows[0].version, "1");
    assert_eq!(cs2_rows[0].player, "市长");
    assert_eq!(cs2_rows[0].country, "阿伦德尔");

    // Victoria 3 SAV0 + raw Jomini token stream.
    let v3_user = temp.path().join("v3-user");
    let v3_path = v3_user.join("save games").join("浡泥_1855_09_30.v3");
    let mut v3_bytes = b"SAV01058e26565200000000\n".to_vec();
    v3_bytes.extend_from_slice(&0x0003u16.to_le_bytes());
    for value in ["1.15.3", "浡泥"] {
        v3_bytes.extend_from_slice(&0x000fu16.to_le_bytes());
        v3_bytes.extend_from_slice(&(value.len() as u16).to_le_bytes());
        v3_bytes.extend_from_slice(value.as_bytes());
    }
    v3_bytes.extend_from_slice(&0x0004u16.to_le_bytes());
    write(&v3_path, v3_bytes);
    let v3 = fixture_game(
        temp.path(),
        "victoria3",
        v3_user,
        temp.path().join("v3-install"),
    );
    let v3_rows = saves::scan_saves(&v3, &temp.path().join("data")).unwrap();
    assert_eq!(v3_rows.len(), 1);
    assert_eq!(v3_rows[0].version, "1.15.3");
    assert_eq!(v3_rows[0].in_game_date, "1855.09.30");
    assert!(v3_rows[0].player.contains("浡泥") || v3_rows[0].country.contains("浡泥"));

    // Corrupt bytes never abort the scan; the row degrades to filename/time.
    let corrupt_user = temp.path().join("corrupt-user");
    let corrupt_path = corrupt_user.join("save games").join("broken.ck3");
    write(&corrupt_path, b"this is not a valid save");
    let corrupt = fixture_game(
        temp.path(),
        "ck3",
        corrupt_user,
        temp.path().join("corrupt-install"),
    );
    let corrupt_rows = saves::scan_saves(&corrupt, &temp.path().join("data")).unwrap();
    assert_eq!(corrupt_rows.len(), 1);
    assert_eq!(corrupt_rows[0].file_name, "broken.ck3");
    assert_eq!(corrupt_rows[0].in_game_date, "");
    assert_eq!(
        saves::save_summary(&corrupt_path).unwrap().parse_state,
        "degraded"
    );
}

#[test]
fn achievements_load_localized_definitions_icons_cache_and_fallback() {
    let temp = TempDir::new("achievements");
    let install = fixture_path("fixtures/full/achievements/install");
    let user = fixture_path("fixtures/full/achievements/user");
    let game = fixture_game(temp.path(), "ck3", user, install.clone());
    let data_root = temp.path().join("data");

    // The fixture must not see the Steam client data of this machine: an
    // empty Steam root keeps the source on the game's own definitions.
    let empty_steam_root = temp.path().join("steam-root");
    std::fs::create_dir_all(&empty_steam_root).expect("empty steam root");
    std::env::set_var("PDXNEXT_STEAM_ROOT", &empty_steam_root);
    std::env::set_var("PDXNEXT_STEAMWORKS", "0");
    assert_eq!(
        achievements::availability(&game),
        AchievementAvailability::LocalDefinitionsOnly
    );
    let state = achievements::load_achievements_state(&game, &data_root).unwrap();
    assert_eq!(state.language, "simp_chinese");
    assert_eq!(state.requested_language, "simp_chinese");
    assert_eq!(
        state.availability,
        AchievementAvailability::LocalDefinitionsOnly
    );
    assert!(state.warning.as_deref().unwrap().contains("Steam"));
    assert_eq!(state.entries.len(), 3);
    let first = state
        .entries
        .iter()
        .find(|entry| entry.api_name == "first_achievement")
        .unwrap();
    assert_eq!(first.name, "初试锋芒");
    assert_eq!(first.description, "完成你的第一步。");
    assert!(!first.unlocked);
    assert!(!first.hidden);
    assert_eq!(
        first.icon_path.as_ref().unwrap().file_name().unwrap(),
        "first_achievement.dds"
    );
    let second = state
        .entries
        .iter()
        .find(|entry| entry.api_name == "second_achievement")
        .unwrap();
    assert_eq!(
        second.icon_path.as_ref().unwrap().file_name().unwrap(),
        "second_achievement_notachieved.jpg"
    );
    let secret = state
        .entries
        .iter()
        .find(|entry| entry.api_name == "secret_achievement")
        .unwrap();
    assert!(secret.hidden);
    assert_eq!(
        secret.icon_path.as_ref().unwrap().file_name().unwrap(),
        "secret_achievement_locked.png"
    );

    assert_eq!(
        achievements::filter_achievements(&state.entries, AchievementFilter::Unlocked).len(),
        0
    );
    assert_eq!(
        achievements::filter_achievements(&state.entries, AchievementFilter::Locked).len(),
        3
    );
    assert_eq!(
        achievements::filter_achievements(&state.entries, AchievementFilter::Hidden).len(),
        1
    );
    assert_eq!(
        achievements::search_achievements(&state.entries, "梅开").len(),
        1
    );
    let summary = achievements::summarize_achievements(&state.entries);
    assert_eq!(summary.total, 3);
    assert_eq!(summary.unlocked, 0);
    assert_eq!(summary.hidden, 1);

    let mut cache_entries = state.entries.clone();
    let cached_first = cache_entries
        .iter_mut()
        .find(|entry| entry.api_name == "first_achievement")
        .unwrap();
    cached_first.unlocked = true;
    cached_first.unlock_time = Some("2026-12-18T09:00:00Z".to_string());
    cached_first.global_percent = Some(23.5);
    let cache_path =
        achievements::write_achievement_cache(&game, &data_root, &cache_entries).unwrap();
    assert!(cache_path.is_file());

    let cached_state = achievements::load_achievements_state(&game, &data_root).unwrap();
    assert_eq!(cached_state.availability, AchievementAvailability::Cached);
    assert!(cached_state.warning.as_deref().unwrap().contains("缓存"));
    let cached_first = cached_state
        .entries
        .iter()
        .find(|entry| entry.api_name == "first_achievement")
        .unwrap();
    assert!(cached_first.unlocked);
    assert_eq!(
        cached_first.unlock_time.as_deref(),
        Some("2026-12-18T09:00:00Z")
    );
    assert_eq!(cached_first.global_percent, Some(23.5));
    assert_eq!(cached_first.name, "初试锋芒");

    // Missing requested localization falls back to english with an explicit warning.
    let fallback_install = temp.path().join("fallback-install");
    copy_dir_recursive(&install, &fallback_install);
    fs::remove_dir_all(
        fallback_install
            .join("game")
            .join("localization")
            .join("simp_chinese"),
    )
    .unwrap();
    let fallback_game = fixture_game(
        temp.path(),
        "ck3",
        fixture_path("fixtures/full/achievements/user"),
        fallback_install,
    );
    let fallback_state =
        achievements::load_achievements_state(&fallback_game, &temp.path().join("data2")).unwrap();
    assert_eq!(fallback_state.language, "english");
    assert_eq!(fallback_state.requested_language, "simp_chinese");
    assert!(fallback_state.warning.as_deref().unwrap().contains("回退"));
    let fallback_first = fallback_state
        .entries
        .iter()
        .find(|entry| entry.api_name == "first_achievement")
        .unwrap();
    assert_eq!(fallback_first.name, "First Steps");
    std::env::remove_var("PDXNEXT_STEAMWORKS");
    std::env::remove_var("PDXNEXT_STEAM_ROOT");
}

fn setup_crash_game(temp: &TempDir, name: &str, include_errors: bool) -> GameInstallation {
    let user = temp.path().join(format!("{name}-user"));
    let install = temp.path().join(format!("{name}-install"));
    copy_dir_recursive(&fixture_path("fixtures/full/crash/install"), &install);
    copy_dir_recursive(&fixture_path("fixtures/full/crash/user"), &user);
    for (desc, dir) in [("mod_a_a.mod", "mod_a"), ("mod_a_b.mod", "mod_b")] {
        let mod_file = user.join("mod").join(desc);
        let mod_dir = user.join("mod").join(dir).to_string_lossy().replace('\\', "/");
        let text = fs::read_to_string(&mod_file).unwrap();
        let rewritten = text
            .lines()
            .map(|line| {
                if line.starts_with("path=") {
                    format!("path=\"{mod_dir}\"")
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        write(mod_file, rewritten);
    }
    if include_errors {
        copy_dir_recursive(
            &fixture_path("fixtures/full/crash/logs"),
            &user.join("logs"),
        );
        copy_dir_recursive(
            &fixture_path("fixtures/full/crash/bundle"),
            &user.join("crashes").join("ck3_1218120004"),
        );
    } else {
        write(
            user.join("logs").join("clean.log"),
            fs::read(fixture_path("fixtures/full/crash/logs/clean.log")).unwrap(),
        );
    }
    fixture_game(temp.path(), "ck3", user, install)
}

fn mod_ids(findings: &[pdxnext_rust::contracts::CrashFinding]) -> Vec<String> {
    findings
        .iter()
        .filter_map(|finding| finding.mod_id.clone())
        .collect()
}

#[test]
fn crash_analysis_is_clean_when_empty_and_reports_multiple_mod_candidates() {
    let temp = TempDir::new("crash");
    let clean = setup_crash_game(&temp, "clean", false);
    let clean_logs = crash::list_logs(&clean).unwrap();
    assert!(clean_logs.iter().any(|log| log.name.ends_with("clean.log")));
    assert!(clean_logs.iter().all(|log| log.error_count == 0));
    let clean_findings = crash::analyze_crash(&clean, &temp.path().join("data")).unwrap();
    assert!(clean_findings.is_empty());
    let tail = crash::tail_log(&clean.user_data_dir.join("logs").join("clean.log"), 80).unwrap();
    assert!(tail.contains("Shutdown cleanly"));
    assert!(tail.starts_with("[12:00:0"));

    let full = setup_crash_game(&temp, "full", true);
    let logs = crash::list_logs(&full).unwrap();
    assert!(logs.iter().any(|log| log.kind == "exception"));
    assert!(logs.iter().any(|log| log.kind == "minidump"));
    assert!(logs
        .iter()
        .any(|log| log.from_crash_bundle && log.name.ends_with("logs/error.log")));
    assert!(!crash::list_crash_bundles(&full).is_empty());

    let findings = crash::analyze_crash(&full, &temp.path().join("data")).unwrap();
    assert!(findings.len() >= 6, "findings: {findings:#?}");
    assert_eq!(findings[0].severity, "critical");
    assert!(findings[0].title.contains("崩溃"));
    assert!(findings
        .iter()
        .any(|finding| finding.title.contains("数据库")));
    assert!(findings
        .iter()
        .any(|finding| finding.title.contains("脚本错误")));
    let ids = mod_ids(&findings);
    assert!(ids.iter().any(|id| id == "mod/mod_a_a.mod"));
    assert!(ids.iter().any(|id| id == "mod/mod_a_b.mod"));
    for finding in &findings {
        assert_eq!(finding.confidence, "medium");
        assert!(finding.evidence_path.as_ref().unwrap().is_file());
        assert!(finding.detail.contains("Alpha Mod") || finding.detail.contains("Beta Mod"));
        assert!(finding.detail.contains("候选"));
    }

    // Disable Beta; the same evidence now has one candidate at high confidence.
    write(
        full.user_data_dir.join("dlc_load.json"),
        r#"{"enabled_mods":["mod/mod_a_a.mod"],"unknown_key":"preserved"}"#,
    );
    let single = crash::analyze_crash(&full, &temp.path().join("data")).unwrap();
    assert!(!single.is_empty());
    assert!(single
        .iter()
        .all(|finding| finding.mod_id.as_deref() == Some("mod/mod_a_a.mod")));
    assert!(single.iter().all(|finding| finding.confidence == "high"));
}

#[test]
#[ignore = "reads installed games and real user log/save directories read-only"]
fn real_machine_read_only_smoke() {
    let temp = TempDir::new("real");
    let data_root = temp.path().join("data");
    let discovered = games::discover_games().unwrap();
    assert!(
        !discovered.is_empty(),
        "expected at least one installed game"
    );
    let mut save_total = 0usize;
    let mut achievement_total = 0usize;
    let mut crash_total = 0usize;

    for game in &discovered {
        if game.capabilities.saves {
            let before: Vec<(PathBuf, u64, String)> = saves::scan_saves(game, &data_root)
                .unwrap()
                .into_iter()
                .map(|entry| {
                    let metadata = fs::metadata(&entry.path).unwrap();
                    let modified = saves::save_summary(&entry.path).unwrap().modified;
                    (entry.path, metadata.len(), modified)
                })
                .collect();
            let rows = saves::scan_saves(game, &data_root).unwrap();
            save_total += rows.len();
            eprintln!(
                "REAL_SAVES game={} dirs={} count={} first={:?}",
                game.id,
                saves::save_dirs(game).unwrap().len(),
                rows.len(),
                rows.first().map(|row| {
                    (
                        row.file_name.clone(),
                        row.in_game_date.clone(),
                        row.version.clone(),
                    )
                })
            );
            for (path, len, modified) in before {
                let after = fs::metadata(&path).unwrap();
                assert_eq!(after.len(), len);
                assert_eq!(saves::save_summary(&path).unwrap().modified, modified);
            }
        }
        if game.capabilities.achievements {
            let state = achievements::load_achievements_state(game, &data_root).unwrap();
            achievement_total += state.entries.len();
            eprintln!(
                "REAL_ACHIEVEMENTS game={} availability={:?} language={} count={} warning={:?}",
                game.id,
                state.availability,
                state.language,
                state.entries.len(),
                state.warning
            );
        }
        let logs = crash::list_logs(game).unwrap();
        let findings = crash::analyze_crash(game, &data_root).unwrap();
        crash_total += findings.len();
        eprintln!(
            "REAL_CRASH game={} logs={} findings={} top={:?}",
            game.id,
            logs.len(),
            findings.len(),
            findings.first().map(|finding| {
                (
                    finding.title.clone(),
                    finding.mod_name.clone(),
                    finding.confidence.clone(),
                )
            })
        );
    }
    eprintln!(
        "REAL_TOTALS saves={save_total} achievements={achievement_total} crash_findings={crash_total}"
    );
}
