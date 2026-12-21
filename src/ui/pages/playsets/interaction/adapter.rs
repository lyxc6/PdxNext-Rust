//! Persistence adapter: turns an interaction `PlaysetChange` into one
//! `PlaySetService` write and maps failures back into the state machine.


use crate::contracts::{AppError, AppResult, ErrorKind, PlaySet};
use crate::playsets::PlaySetService;

use super::model::{key, normalize_set, ordered_mods};
use super::state::{PlaysetChange, PlaysetInteraction};

/// Persist `change.after` only if the stored playset still equals
/// `change.before`. Membership, enable flags and order are written together
/// through `commit_snapshot`; no library file or Descriptor is deleted.
pub fn persist_change(
    service: &PlaySetService,
    change: &PlaysetChange,
) -> AppResult<PlaySet> {
    let before = normalize_set(&change.before);
    let desired = normalize_set(&change.after);
    if !same_set_identity(&before, &desired) {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "播放集变更前后身份不一致，已拒绝写入",
        ));
    }
    let snapshot = service.snapshot()?;
    let Some(current) = snapshot
        .playsets
        .iter()
        .find(|set| set.id.eq_ignore_ascii_case(&before.id))
    else {
        return Err(AppError::new(ErrorKind::NotFound, "找不到要保存的播放集"));
    };
    if !same_content(current, &before) {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "播放集已被其他操作修改，请重新加载后再试",
        ));
    }
    let mut next = desired.clone();
    next.updated_at = crate::games::fs_util::now_iso();
    let mut playsets = snapshot.playsets.clone();
    for item in playsets.iter_mut() {
        if item.id.eq_ignore_ascii_case(&next.id) {
            *item = next.clone();
        }
    }
    let mut committed = snapshot.clone();
    committed.playsets = playsets;
    service.commit_snapshot(&committed)?;
    Ok(service.get(&next.id)?)
}

fn same_set_identity(left: &PlaySet, right: &PlaySet) -> bool {
    left.id.eq_ignore_ascii_case(&right.id)
        && left.game_id.eq_ignore_ascii_case(&right.game_id)
        && left.name == right.name
}

fn same_content(stored: &PlaySet, expected: &PlaySet) -> bool {
    let left = ordered_mods(&stored.mods);
    let right = ordered_mods(&expected.mods);
    stored.id.eq_ignore_ascii_case(&expected.id)
        && stored.game_id.eq_ignore_ascii_case(&expected.game_id)
        && stored.name == expected.name
        && stored.active == expected.active
        && stored.disabled_dlcs == expected.disabled_dlcs
        && left.len() == right.len()
        && left
            .iter()
            .zip(right.iter())
            .all(|(a, b)| key(&a.mod_id) == key(&b.mod_id) && a.enabled == b.enabled)
}

/// Execute a change and feed the outcome back into `state`. Returns the
/// persisted playset on success. Call from the background executor, then
/// notify the UI; state methods here are pure and thread-safe as long as the
/// caller owns `state` during the call.
pub fn commit_interaction(
    service: &PlaySetService,
    state: &mut PlaysetInteraction,
    change: &PlaysetChange,
) -> AppResult<PlaySet> {
    match persist_change(service, change) {
        Ok(saved) => {
            state.mark_write_success(change.generation, Some(&saved));
            Ok(saved)
        }
        Err(error) => {
            state.mark_write_failed(change.generation, error.to_string());
            Err(error)
        }
    }
}

#[cfg(test)]
mod interaction_adapter_tests {
    use super::*;
    use crate::contracts::{ErrorKind, ModEntry, ModSource};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "pdxnext-interaction-{name}-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn entry(id: &str, name: &str) -> ModEntry {
        ModEntry {
            id: id.to_string(),
            game_id: "ck3".to_string(),
            name: name.to_string(),
            version: "1.0".to_string(),
            supported_version: "1.15.*".to_string(),
            path: None,
            archive_path: None,
            thumbnail_path: None,
            size_bytes: 0,
            workshop_id: None,
            source: ModSource::Local,
            description: String::new(),
            tags: Vec::new(),
            enabled: false,
            in_playset: false,
            unregistered: false,
            warning: None,
        }
    }

    fn seed(service: &PlaySetService) -> PlaySet {
        let set = service.create("ck3", "Set").unwrap();
        service
            .add_mods(&set.id, &["a".to_string(), "b".to_string()])
            .unwrap()
    }

    #[test]
    fn cities1_import_checks_game_and_plugin_identity_and_picker_keeps_indexes() {
        let temp = TempRoot::new("cities-import");
        let service = PlaySetService::new(temp.path());
        let game = "cities_skylines";
        let mut library = vec![entry("asset", "Asset"), entry("plugin", "Plugin")];
        for (i, row) in library.iter_mut().enumerate() {
            row.game_id = game.into();
            row.workshop_id = Some((i + 1).to_string());
        }
        library[0].tags = vec!["asset".into()];
        library[1].tags = vec!["plugin".into(), "required".into()];
        let file = temp.path().join("share.json");
        std::fs::write(&file, r#"{"game":"cities_skylines","name":"Set","mods":[
            {"steamId":"1"},{"steamId":"2","enabled":false},{"steamId":"3","displayName":"Plugin"}
        ]}"#).unwrap();
        assert!(service.import_for_game(&file, &library, "ck3").is_err());
        assert!(service.list_for_game(game).unwrap().is_empty());
        let empty = service.create(game, "Empty").unwrap();
        let mut state = PlaysetInteraction::new();
        state.select_set(&empty);
        state.load_library(library.clone(), |_| Vec::new());
        state.open_add_picker().unwrap();
        let rows = state.picker_rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].local_index, 1);
        let imported = service.import_for_game(&file, &library, game).unwrap();
        assert_eq!(imported.missing.len(), 2);
        let set = service.get(&imported.play_set_id).unwrap();
        assert_eq!(set.mods.len(), 1);
        assert_eq!(set.mods[0].mod_id, "plugin");
        assert!(set.mods[0].enabled);
    }

    #[test]
    fn persists_enabled_flag_and_membership_through_the_service() {
        let root = TempRoot::new("persist");
        let service = PlaySetService::new(root.path());
        let set = seed(&service);
        let mut state = PlaysetInteraction::new();
        state.load_library(vec![entry("a", "Alpha"), entry("b", "Beta")], |_| Vec::new());
        state.select_set(&set);
        let change = state.set_member_enabled("a", false).unwrap().unwrap();
        let saved = commit_interaction(&service, &mut state, &change).unwrap();
        assert!(!saved.mods.iter().find(|item| item.mod_id == "a").unwrap().enabled);
        let reloaded = service.get(&set.id).unwrap();
        assert_eq!(reloaded.mods.len(), 2);
        assert!(!reloaded.mods.iter().find(|item| item.mod_id == "a").unwrap().enabled);
        assert!(state.last_write_error().is_none());
    }

    #[test]
    fn stale_change_is_rejected_as_conflict_and_store_keeps_the_newer_edit() {
        let root = TempRoot::new("conflict");
        let service = PlaySetService::new(root.path());
        let set = seed(&service);
        let mut state = PlaysetInteraction::new();
        state.load_library(
            vec![entry("a", "Alpha"), entry("b", "Beta"), entry("c", "Gamma")],
            |_| Vec::new(),
        );
        state.select_set(&set);
        let change = state.set_member_enabled("a", false).unwrap().unwrap();
        service.add_mod(&set.id, "c").unwrap();
        let error = persist_change(&service, &change).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Conflict);
        let stored = service.get(&set.id).unwrap();
        assert_eq!(stored.mods.len(), 3);
        assert!(stored.mods.iter().find(|item| item.mod_id == "a").unwrap().enabled);
        assert!(state.mark_write_failed(change.generation, error.to_string()));
        assert_eq!(state.working_set().unwrap().mods.len(), 2);
        assert!(state.last_write_error().is_some());
        let refreshed = service.get(&set.id).unwrap();
        state.select_set(&refreshed);
        assert_eq!(state.working_set().unwrap().mods.len(), 3);
    }
}
