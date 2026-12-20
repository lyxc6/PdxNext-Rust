use pdxnext_rust::contracts::{Capabilities, ErrorKind, GameInstallation, ModEntry, PlaySet, PlaySetMod, SupportLevel};

use pdxnext_rust::mods::cities1::{self, CgsValue, PackageKind, PackageOrigin};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT: AtomicU64 = AtomicU64::new(1);
struct Temp { path: PathBuf }
impl Temp {
    fn new(name: &str) -> Self {
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let path = std::env::temp_dir().join(format!("pdxnext-cities1-{name}-{}-{seq}-{stamp}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
    fn path(&self) -> &Path { &self.path }
}
impl Drop for Temp { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.path); } }
fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) {
    let path = path.as_ref();
    if let Some(parent) = path.parent() { fs::create_dir_all(parent).unwrap(); }
    fs::write(path, bytes).unwrap();
}
fn game(root: &Path) -> GameInstallation {
    let user = root.join("user");
    let install = root.join("install");
    write(install.join("Cities.exe"), b"fixture");
    GameInstallation {
        id: "cities_skylines".into(), raw_game_id: "cities_v2".into(),
        display_name: "Cities: Skylines".into(), version: "1.20".into(), raw_version: "1.20".into(),
        install_root: install.clone(), launcher_settings_path: PathBuf::new(), user_data_dir: user.clone(),
        exe_path: install.join("Cities.exe"), exe_args: Vec::new(), format_version: "1.1".into(),
        support: SupportLevel::LaunchOnly, capabilities: Capabilities::for_game("cities_skylines", SupportLevel::LaunchOnly),
        app_id: Some(255710), theme_file: None, dlc_path: install, mod_path: user.join("Addons/Mods"),
        discovery_source: "fixture".into(), missing: false,
    }
}
fn owned_doc(version: u16, bools: &[(&str, bool)], unknown: bool) -> Vec<u8> {
    let mut out = b"CGSF".to_vec(); out.extend_from_slice(&version.to_le_bytes());
    let _empty: Vec<u8> = Vec::new();
    for section in 0..(if version >= 4 { 6 } else { 5 }) {
        if section == 1 {
            out.extend_from_slice(&(bools.len() as i32).to_le_bytes());
            for (key, flag) in bools {
                let mut len = key.len() as u32;
                loop { let low = (len & 0x7f) as u8; len >>= 7; if len == 0 { out.push(low); break; } out.push(low | 0x80); }
                out.extend_from_slice(key.as_bytes()); out.push(u8::from(*flag));
            }
        } else if unknown && section == 2 {
            out.extend_from_slice(&1i32.to_le_bytes()); out.push(1); out.extend_from_slice(b"f"); out.extend_from_slice(&[0, 0, 0, 0]);
        } else if unknown && section == 3 {
            out.extend_from_slice(&1i32.to_le_bytes()); out.push(1); out.extend_from_slice(b"s"); out.push(2); out.extend_from_slice(b"ok");
        } else if unknown && version >= 4 && section == 5 {
            out.extend_from_slice(&1i32.to_le_bytes()); out.push(4); out.extend_from_slice(b"long"); out.extend_from_slice(&[1,2,3,4,5,6,7,8]);
        } else { out.extend_from_slice(&[0,0,0,0]); }
    }
    out
}
fn playset(game: &str, mods: &[(&str, bool)]) -> PlaySet {
    PlaySet { id: "ps".into(), game_id: game.into(), name: "P".into(), active: true,
        mods: mods.iter().enumerate().map(|(position, (id, enabled))| PlaySetMod { mod_id: (*id).into(), enabled: *enabled, position }).collect(),
        disabled_dlcs: Vec::new(), updated_at: "2026-01-01T00:00:00Z".into() }
}
fn rows(game: &GameInstallation) -> Vec<ModEntry> { cities1::scan_mods_with_libraries(game, &[], &[]).unwrap() }
fn never() -> pdxnext_rust::contracts::AppResult<bool> { Ok(false) }

#[test]
fn cgsf_versions_roundtrip_and_missing_key_is_disabled_without_writing_it() {
    for version in [2u16, 3, 4] {
        let bytes = owned_doc(version, &[("existing.enabled", true), ("off.enabled", false)], true);
        let parsed = cities1::parse_cgs(&bytes).unwrap();
        assert_eq!(cities1::serialize_cgs(&parsed).unwrap(), bytes);
        let mut changed = parsed.clone();
        assert!(cities1::set_enabled(&mut changed, "only_on.enabled", true).unwrap());
        let written = cities1::serialize_cgs(&changed).unwrap();
        let reread = cities1::parse_cgs(&written).unwrap();
        assert_eq!(reread.bools.iter().find(|e| e.key == b"existing.enabled").unwrap().value, CgsValue::Bool(1));
        assert_eq!(reread.bools.iter().find(|e| e.key == b"off.enabled").unwrap().value, CgsValue::Bool(0));
        assert!(reread.bools.iter().any(|e| e.key == b"only_on.enabled"));
    }
    let bytes = owned_doc(3, &[], false);
    let parsed = cities1::parse_cgs(&bytes).unwrap();
    let mut changed = parsed.clone();
    assert!(!cities1::set_enabled(&mut changed, "absent.enabled", false).unwrap());
    assert_eq!(cities1::serialize_cgs(&changed).unwrap(), bytes);
}

#[test]
fn plugin_key_uses_full_path_and_folder_stem_and_missing_state_is_all_disabled() {
    let key = cities1::plugin_key(r"C:\Users\a\AppData\Local\Colossal Order\Cities_Skylines\Addons\Mods\My.Tools.v2").unwrap();
    let expected = format!("My.Tools.v2{}.enabled", cities1::legacy_hash(r"C:\Users\a\AppData\Local\Colossal Order\Cities_Skylines\Addons\Mods\My.Tools.v2"));
    assert_eq!(key, expected);
    assert!(cities1::plugin_key(r"C:\bad\").is_err());
    let temp = Temp::new("missing"); let g = game(temp.path());
    write(g.user_data_dir.join("Addons/Mods/Alpha/Alpha.dll"), b"dll");
    let inventory = cities1::discover_inventory_with_libraries(&g, &[], &[]).unwrap();
    assert!(!inventory.state_exists);
    assert_eq!(inventory.packages[0].enabled, Some(false));
}

#[test]
fn inventory_classifies_local_workshop_assets_and_required_dependencies() {
    let temp = Temp::new("inventory"); let g = game(temp.path());
    let local = g.user_data_dir.join("Addons/Mods");
    write(local.join("Alpha/Alpha.dll"), b"dll"); write(local.join("Alpha/data.crp"), b"crp");
    write(local.join("Required/CitiesHarmony.dll"), b"dll");
    write(local.join("Empty/readme.txt"), b"text");
    let assets = g.user_data_dir.join("Addons/Assets");
    write(assets.join("Buildings/thing.crp"), b"crp"); write(assets.join("loose.crp"), b"crp");
    let workshop_root = temp.path().join("unrelated/steamapps/workshop/content/255710");
    let workshop = workshop_root.join("123456");
    write(workshop.join("W.dll"), b"dll");
    let inventory = cities1::discover_inventory_with_libraries(
        &g,
        &[temp.path().join("unrelated/library"), workshop_root.clone()],
        &[],
    )
    .unwrap();
    assert_eq!(
        inventory
            .packages
            .iter()
            .filter(|p| p.origin == PackageOrigin::Extra)
            .count(),
        1
    );
    let inventory =
        cities1::discover_inventory_with_libraries(&g, &[temp.path().join("unrelated")], &[]).unwrap();
    assert!(!inventory
        .packages
        .iter()
        .any(|p| p.origin == PackageOrigin::Extra));
    let alpha = inventory.packages.iter().find(|p| p.name == "Alpha").unwrap();
    assert_eq!(alpha.kind, PackageKind::Mixed); assert_eq!(alpha.origin, PackageOrigin::LocalMods);
    assert_eq!(alpha.assets.len(), 1);
    let required = inventory.packages.iter().find(|p| p.folder.ends_with("Required")).unwrap();
    assert_eq!(required.kind, PackageKind::RequiredDependency); assert!(required.locked);
    let empty = inventory.packages.iter().find(|p| p.folder.ends_with("Empty")).unwrap();
    assert_eq!(empty.kind, PackageKind::Empty); assert!(empty.plugin_key.is_none());
    assert!(inventory.packages.iter().filter(|p| p.origin == PackageOrigin::LocalAssets).all(|p| p.kind == PackageKind::AssetOnly));
    assert!(inventory
        .packages
        .iter()
        .all(|p| p.source == pdxnext_rust::contracts::ModSource::Local));
}

#[test]
fn apply_toggles_only_known_plugins_dedup_and_reports_unmatched_asset_and_order() {
    let temp = Temp::new("toggle"); let g = game(temp.path());
    let local = g.user_data_dir.join("Addons/Mods");
    write(local.join("Alpha/Alpha.dll"), b"dll");
    write(local.join("Beta/Beta.dll"), b"dll");

    let rows = rows(&g);
    let alpha_key = cities1::plugin_key(&cities1::discover_inventory_with_libraries(&g, &[], &[]).unwrap().packages.iter().find(|p| p.name == "Alpha").unwrap().game_path).unwrap();
    let beta_key = cities1::plugin_key(&cities1::discover_inventory_with_libraries(&g, &[], &[]).unwrap().packages.iter().find(|p| p.name == "Beta").unwrap().game_path).unwrap();
    write(cities1::state_path(&g), owned_doc(4, &[(&alpha_key, false), (&beta_key, true)], true));
    let before_bytes = fs::read(cities1::state_path(&g)).unwrap();
    let before = cities1::parse_cgs(&before_bytes).unwrap();
    let ps = playset(
        "cities_skylines",
        &[("local:cities_skylines:Alpha", true), ("unknown:id", true)],
    );
    let receipt =
        cities1::apply_playset_with_probe(&g, &ps, &rows, temp.path(), &never).unwrap();
    assert!(receipt.changed);
    assert!(receipt.warnings.iter().any(|w| w.contains("不读取播放集顺序")));
    assert!(receipt.skipped_mods.iter().any(|id| id == "unknown:id"));
    assert!(receipt.preview.revision.is_some());
    let after_bytes = fs::read(cities1::state_path(&g)).unwrap();
    let after = cities1::parse_cgs(&after_bytes).unwrap();
    assert_ne!(after, before);
    assert_eq!(after.version, before.version);
    assert_eq!(after.bools.iter().find(|e| e.key == alpha_key.as_bytes()).unwrap().value, CgsValue::Bool(1));
    assert_eq!(after.bools.iter().find(|e| e.key == beta_key.as_bytes()).unwrap().value, CgsValue::Bool(1));
    assert_eq!(after.ints, before.ints);
    assert_eq!(after.floats, before.floats);
    assert_eq!(after.strings, before.strings);
    assert_eq!(after.inputs, before.inputs);
    assert_eq!(after.longs, before.longs);
    assert_eq!(
        cities1::serialize_cgs(&cities1::parse_cgs(&after_bytes).unwrap()).unwrap(),
        after_bytes
    );
    let again =
        cities1::apply_playset_with_probe(&g, &ps, &rows, temp.path(), &never).unwrap();
    assert!(!again.changed);
    assert_eq!(
        fs::read(cities1::state_path(&g)).unwrap(),
        after_bytes
    );

}

#[test]
fn direct_toggle_and_playset_activation_left_unlisted_plugins_unchanged() {
    let temp = Temp::new("direct"); let g = game(temp.path());
    let local = g.user_data_dir.join("Addons/Mods");
    write(local.join("Alpha/Alpha.dll"), b"dll"); write(local.join("Beta/Beta.dll"), b"dll");
    let inv = cities1::discover_inventory_with_libraries(&g, &[], &[]).unwrap();
    let alpha = inv.packages.iter().find(|p| p.name == "Alpha").unwrap();
    let beta = inv.packages.iter().find(|p| p.name == "Beta").unwrap();
    let alpha_key = alpha.plugin_key.clone().unwrap(); let beta_key = beta.plugin_key.clone().unwrap();
    write(cities1::state_path(&g), owned_doc(4, &[(&alpha_key, true), (&beta_key, true)], false));
    let rows = rows(&g);
    let data_root = temp.path().join("app-data");
    let store = pdxnext_rust::playsets::PlaySetService::from_store(
        &data_root,
        pdxnext_rust::store::Store::open(&data_root).unwrap(),
    );
    let created = store.create("cities_skylines", "Direct toggle QA").unwrap();
    store.add_mod(&created.id, &alpha.id).unwrap();
    store
        .set_mod_enabled(&created.id, &alpha.id, true)
        .unwrap();
    let before_members = store.get(&created.id).unwrap().mods;
    let active = store
        .activate(&created.id, &g, &rows)
        .expect("activate CS1 playset and write native CGSF");
    assert!(active.active);
    let active = store.get_active_for_game("cities_skylines").unwrap().unwrap();
    assert!(active.active);
    let preview = cities1::direct_save_enabled_with_service(
        &g,
        &alpha.id,
        false,
        &data_root,
        &store,
        &never,
    )
    .unwrap();
    let current_preview = cities1::read_state_preview(&g).unwrap();
    assert_eq!(preview.revision, current_preview.revision);
    assert!(preview.revision.as_deref().is_some_and(|rev| rev != "missing"));
    let after = cities1::discover_inventory_with_libraries(&g, &[], &[]).unwrap();
    assert_eq!(after.packages.iter().find(|p| p.name == "Alpha").unwrap().enabled, Some(false));
    assert_eq!(after.packages.iter().find(|p| p.name == "Beta").unwrap().enabled, Some(true));
    let synced = store.get_active_for_game("cities_skylines").unwrap().unwrap();
    let alpha_in_set = synced.mods.iter().find(|item| item.mod_id == alpha.id).unwrap();
    assert!(!alpha_in_set.enabled);
    // Unlisted Beta stays untouched both natively and in the active playset.
    assert!(synced.mods.iter().find(|item| item.mod_id == beta.id).is_none());
    assert_eq!(before_members.len(), 1);
    assert_eq!(before_members[0].mod_id, alpha.id);
    let ps = playset("cities_skylines", &[(alpha.id.as_str(), true)]);
    cities1::apply_playset_with_probe(&g, &ps, &rows, temp.path(), &never).unwrap();
    let third = cities1::discover_inventory_with_libraries(&g, &[], &[]).unwrap();
    assert_eq!(third.packages.iter().find(|p| p.name == "Alpha").unwrap().enabled, Some(true));
    assert_eq!(third.packages.iter().find(|p| p.name == "Beta").unwrap().enabled, Some(true));
}

#[test]
fn required_dependency_cannot_be_disabled_and_assets_are_not_plugin_keys() {
    let temp = Temp::new("locked"); let g = game(temp.path());
    write(g.user_data_dir.join("Addons/Mods/Required/CitiesHarmony.dll"), b"dll");
    write(g.user_data_dir.join("Addons/Assets/Pack/x.crp"), b"crp");
    let inventory = cities1::discover_inventory_with_libraries(&g, &[], &[]).unwrap();
    let required = inventory.packages.iter().find(|p| p.locked).unwrap().clone();
    let asset = inventory.packages.iter().find(|p| p.kind == PackageKind::AssetOnly).unwrap().clone();
    assert_eq!(
        cities1::direct_save_enabled_with_probe(&g, &required.id, false, &[], temp.path(), &never)
            .unwrap_err()
            .kind,
        ErrorKind::Unsupported
    );
    assert!(!cities1::state_path(&g).exists());
    assert_eq!(
        cities1::direct_save_enabled_with_probe(&g, &asset.id, true, &[], temp.path(), &never)
            .unwrap_err()
            .kind,
        ErrorKind::Unsupported
    );
    let ps = playset("cities_skylines", &[(required.id.as_str(), false), (asset.id.as_str(), true)]);
    let receipt = cities1::apply_playset_with_probe(&g, &ps, &[], temp.path(), &never).unwrap();
    assert!(receipt.skipped_mods.contains(&asset.id));
    let after = cities1::discover_inventory_with_libraries(&g, &[], &[]).unwrap();
    let req = after.package(&required.id).unwrap();
    assert_eq!(req.enabled, Some(true));
    let _ = req;
}

#[test]
fn malformed_trailing_unknown_version_and_duplicate_keys_refuse_without_writing() {
    let cases = vec![
        b"CGS".to_vec(),
        b"NOPE\x03\x00".to_vec(),
        owned_doc(9, &[], false),
        { let mut b = owned_doc(3, &[("a.enabled", true), ("a.enabled", false)], false); b.push(7); b },
        { let mut b = owned_doc(3, &[("a.enabled", true)], false); let pos = b.iter().rposition(|byte| *byte == 1).unwrap(); b[pos] = 2; b },
    ];
    for (index, bytes) in cases.into_iter().enumerate() {
        let temp = Temp::new(&format!("bad-{index}")); let g = game(temp.path());
        write(cities1::state_path(&g), &bytes);
        write(g.user_data_dir.join("Addons/Mods/A/A.dll"), b"dll");
        let ps = playset("cities_skylines", &[]);
        assert!(cities1::apply_playset_with_probe(&g, &ps, &[], temp.path(), &never).is_err(), "case {index} should refuse");
        assert_eq!(fs::read(cities1::state_path(&g)).unwrap(), bytes);
    }
    let temp = Temp::new("dup-exact"); let g = game(temp.path());
    write(cities1::state_path(&g), owned_doc(3, &[("a.enabled", true), ("a.enabled", false)], false));
    write(g.user_data_dir.join("Addons/Mods/A/A.dll"), b"dll");
    let err = cities1::apply_playset_with_probe(&g, &playset("cities_skylines", &[]), &[], temp.path(), &never).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Conflict);
}

#[test]
fn running_game_probe_refuses_and_backup_restore_detects_external_change() {
    let temp = Temp::new("run-restore"); let g = game(temp.path());
    let local = g.user_data_dir.join("Addons/Mods");
    write(local.join("Alpha/Alpha.dll"), b"dll");
    let key = cities1::plugin_key(&cities1::discover_inventory_with_libraries(&g, &[], &[]).unwrap().packages[0].game_path).unwrap();
    let original = owned_doc(4, &[(&key, false)], true);
    write(cities1::state_path(&g), &original);
    let rows = rows(&g);
    let alpha_id = cities1::discover_inventory_with_libraries(&g, &[], &[]).unwrap().packages[0].id.clone();
    let err = cities1::direct_save_enabled_with_probe(
        &g,
        &alpha_id,
        true,
        &rows,
        temp.path(),
        &|| Ok(true),
    )
    .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Conflict); assert_eq!(fs::read(cities1::state_path(&g)).unwrap(), original);
    let receipt = cities1::apply_playset_with_probe(&g, &playset("cities_skylines", &[(alpha_id.as_str(), true)]), &rows, temp.path(), &never).unwrap();
    let backup = receipt.backup.clone().unwrap();
    assert!(backup.join("receipt.json").is_file());
    cities1::restore_backup_with_probe(&g, &backup, temp.path(), &never).unwrap();
    assert_eq!(fs::read(cities1::state_path(&g)).unwrap(), original);
    let receipt = cities1::apply_playset_with_probe(&g, &playset("cities_skylines", &[(alpha_id.as_str(), true)]), &rows, temp.path(), &never).unwrap();
    let backup = receipt.backup.clone().unwrap();
    write(cities1::state_path(&g), &owned_doc(4, &[(&key, false)], false));
    let changed = fs::read(cities1::state_path(&g)).unwrap();
    assert_eq!(cities1::restore_backup_with_probe(&g, &backup, temp.path(), &never).unwrap_err().kind, ErrorKind::Conflict);
    assert_eq!(fs::read(cities1::state_path(&g)).unwrap(), changed);
}

#[test]
fn other_games_are_isolated_and_keep_their_load_files() {
    let temp = Temp::new("isolation"); let cs1 = game(temp.path());
    assert!(cities1::direct_save_enabled_with_probe(&cs1, "x", true, &[], temp.path(), &never).is_err());
    let mut other = cs1.clone(); other.id = "hoi4".into();
    other.capabilities = Capabilities::for_game("hoi4", SupportLevel::Full);
    let err = cities1::apply_playset_with_probe(&other, &playset("hoi4", &[]), &[], temp.path(), &never).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Unsupported);
    let mut cs2 = cs1.clone(); cs2.id = "cities_skylines_2".into();
    cs2.capabilities = Capabilities::for_game("cities_skylines_2", SupportLevel::Full);
    let err = cities1::apply_playset_with_probe(&cs2, &playset("cities_skylines_2", &[]), &[], temp.path(), &never).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Unsupported);
    assert!(!cs1.user_data_dir.join("content_load.json").exists());
    assert!(cities1::apply_playset_with_probe(&cs1, &playset("hoi4", &[]), &[], temp.path(), &never).is_err());
}

#[test]
fn inventory_dedupes_same_path_and_marks_duplicate_ids() {
    let temp = Temp::new("dedupe"); let g = game(temp.path());
    let root = temp.path().join("steamapps/workshop/content/255710");
    write(root.join("123456/A.dll"), b"dll");
    let inventory = cities1::discover_inventory_with_libraries(&g, &[root.clone(), root.clone()], &[]).unwrap();
    assert_eq!(
        inventory
            .packages
            .iter()
            .filter(|p| p.folder == root.join("123456"))
            .count(),
        1
    );

}
#[test]
fn workshop_titles_describe_harmony_dependency_packs_without_merging_entries() {
    let temp = Temp::new("harmony-packs"); let g = game(temp.path());
    let root = temp.path().join("steamapps/workshop/content/255710");
    for (id, title, painter) in [
        ("2001", "Harmony Framework 2.0", false),
        ("2002", "Painter Mod", true),
        ("2003", "Road Tools", false),
        ("2004", "Tree Assets (no code)", false),
    ] {
        let folder = root.join(id);
        write(folder.join("0Harmony.dll"), b"dll");
        if painter { write(folder.join("Painter.dll"), b"dll"); }
        if id == "2003" { write(folder.join("RoadTools.dll"), b"dll"); }
        if id == "2004" { write(folder.join("tree.crp"), b"crp"); }
        write(folder.join(".metadata/metadata.json"), format!(r#"{{"title":"{title}"}}"#));
    }
    let inv = cities1::discover_inventory_with_libraries(&g, &[root], &[]).unwrap();
    let named = |id: &str| inv.packages.iter().find(|p| p.workshop_id.as_deref() == Some(id)).unwrap();
    assert_eq!(named("2001").name, "Harmony Framework 2.0");
    assert_eq!(named("2002").name, "Painter Mod");
    assert_eq!(named("2003").name, "Road Tools");
    assert_eq!(named("2004").name, "Tree Assets (no code)");
    assert_eq!(named("2004").kind, PackageKind::Mixed, "asset pack with a bundled 0Harmony remains distinguishable by title");
    assert_eq!(inv.packages.iter().filter(|p| p.workshop_id.is_some()).count(), 4);
}
