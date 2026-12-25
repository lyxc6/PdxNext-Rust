//! UI launches use a fresh, game-specific inventory. Never persist a partial playset.
use super::{align_and_launch_with_selection, build_plan_with_selection, launch, session};
use crate::contracts::{
    AppError, AppResult, ErrorKind, GameInstallation, LaunchOutcome, ModEntry, PlaySet,
};
use crate::games::{
    self, fs_util,
    loadfile::{self, LoadFileKind},
};
use crate::{mods, playsets::PlaySetService};
use std::{fs, io::Write, path::Path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub playset: PlaySet,
    pub missing: Vec<String>,
    pub available: Vec<String>,
}

pub enum ResultState {
    Review(Review),
    Started(LaunchOutcome, Option<(String, usize)>),
}

fn conflict(message: &str) -> AppError {
    AppError::new(ErrorKind::Conflict, message)
}

// The source must be a Steam item for this app. Never use the playset ID as a path.
fn register(
    game: &GameInstallation,
    entry: &ModEntry,
    libraries: &[std::path::PathBuf],
) -> Result<(), String> {
    let invalid = || "无法核实创意工坊来源".to_string();
    let app = game.app_id.ok_or_else(invalid)?;
    let id = entry
        .workshop_id
        .as_deref()
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(invalid)?;
    let dir = entry.path.as_deref().ok_or_else(invalid)?;
    let filename = format!("ugc_{id}.mod");
    if entry.id != format!("mod/{filename}")
        || !libraries.iter().any(|root| {
            root.join("steamapps/workshop/content")
                .join(app.to_string())
                .join(id)
                == dir
        })
    {
        return Err(invalid());
    }
    let text = fs_util::read_text(&dir.join("descriptor.mod")).map_err(|e| e.to_string())?;
    let data = mods::descriptor::parse(&text)?;
    if data.name.as_deref().is_none_or(|s| s.trim().is_empty())
        || data
            .remote_file_id
            .as_deref()
            .is_some_and(|remote| remote != id)
        || data.path.is_some()
        || data.archive.is_some()
    {
        return Err(invalid());
    }
    let path = dir.to_str().ok_or_else(invalid)?.replace('\\', "/");
    if path.contains(['"', '\n', '\r']) {
        return Err(invalid());
    }
    let body = format!("{text}\npath=\"{path}\"\n");
    let target = game.mod_path.join(filename);
    fs::create_dir_all(&game.mod_path).map_err(|e| e.to_string())?;
    let mut file = fs::File::create_new(&target).map_err(|e| e.to_string())?;
    if let Err(e) = file
        .write_all(body.as_bytes())
        .and_then(|_| file.sync_all())
    {
        drop(file);
        let _ = fs::remove_file(target);
        return Err(e.to_string());
    }
    Ok(())
}

fn check_entry(
    game: &GameInstallation,
    entry: &mut ModEntry,
    kind: LoadFileKind,
    libraries: &[std::path::PathBuf],
    repairs: &mut Vec<(std::path::PathBuf, String, Vec<u8>)>,
) -> Result<(), String> {
    let dir = entry.path.as_deref().is_some_and(Path::is_dir);
    let archive = entry.archive_path.as_deref().is_some_and(Path::is_file);
    if !archive && (!dir || kind == LoadFileKind::ContentLoadV1) {
        return Err("找不到可加载的目录或压缩包".into());
    }
    if kind == LoadFileKind::DlcLoadV0 {
        if entry.unregistered {
            register(game, entry, libraries)?;
            entry.unregistered = false;
        }
        let file = mods::descriptor_path_for(game, entry).ok_or("缺少注册文件")?;
        let bytes = fs::read(&file).map_err(|e| e.to_string())?;
        let text = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
        let source = text.trim_start_matches('\u{feff}');
        let parsed = mods::descriptor::parse(source)?;
        let valid = parsed
            .path
            .as_deref()
            .is_some_and(|p| fs_util::resolve_relative(&game.user_data_dir, p).is_dir())
            || parsed
                .archive
                .as_deref()
                .is_some_and(|p| fs_util::resolve_relative(&game.user_data_dir, p).is_file());
        if !valid {
            let invalid = || "注册文件中的路径无效".to_string();
            let old = parsed.path.as_deref().ok_or_else(invalid)?;
            let id = entry.workshop_id.as_deref().ok_or_else(invalid)?;
            let new = mods::repair::moved_workshop_dir(game, entry, Path::new(old), libraries)
                .ok_or_else(invalid)?;
            if entry.id != format!("mod/ugc_{id}.mod")
                || parsed.remote_file_id.as_deref() != Some(id)
                || parsed.archive.is_some()
                || entry.path.as_ref() != Some(&new)
                || text.matches(old).count() != 1
                || file.is_symlink()
            {
                return Err(invalid());
            }
            let path = new.to_str().ok_or_else(invalid)?.replace('\\', "/");
            let updated = text.replacen(old, &path, 1);
            if mods::descriptor::parse(updated.trim_start_matches('\u{feff}'))?
                .path
                .as_deref()
                != Some(path.as_str())
            {
                return Err(invalid());
            }
            repairs.push((
                file,
                fs_util::revision_of_bytes(Some(&bytes)),
                updated.into_bytes(),
            ));
        }
    }
    Ok(())
}

pub fn run(
    game: &GameInstallation,
    service: &PlaySetService,
    extra: &[String],
    resume: bool,
    accepted: Option<&Review>,
) -> AppResult<ResultState> {
    run_with_selection(
        game,
        service,
        &super::args::LaunchArgsSelection::default(),
        extra,
        resume,
        accepted,
    )
}

/// Run a checked launch with structured launch options layered with `extra`.
pub fn run_with_selection(
    game: &GameInstallation,
    service: &PlaySetService,
    selection: &super::args::LaunchArgsSelection,
    extra: &[String],
    resume: bool,
    accepted: Option<&Review>,
) -> AppResult<ResultState> {
    let plan = build_plan_with_selection(game, selection, extra, resume)?;
    let kind = loadfile::format_for_game(game);
    if !game.capabilities.playsets
        || mods::cities1::is_cities1(game)
        || matches!(
            kind,
            LoadFileKind::PlaysetsJsonV1 | LoadFileKind::PlaysetConfigV1
        )
    {
        let rows = if game.capabilities.playsets {
            mods::scan_for_launch(game)?
        } else {
            vec![]
        };
        return align_and_launch_with_selection(game, service, &rows, selection, extra, resume)
            .map(|o| ResultState::Started(o, None));
    }
    let repo = service
        .document_repo()
        .ok_or_else(|| conflict("无法打开播放集数据库"))?;
    let finish_previous = || -> AppResult<()> {
        if let Some(previous) = session::pending(&repo, &game.id)? {
            if session::complete(&repo, previous, session::process_alive)?
                == session::SessionOutcome::StillRunning
            {
                return Err(conflict("游戏正在运行，请先退出游戏"));
            }
        }
        Ok(())
    };
    if session::pending(&repo, &game.id)?
        .and_then(|s| s.pid)
        .is_some_and(session::process_alive)
    {
        return Err(conflict("游戏正在运行，请先退出游戏"));
    }
    service.import_official_once(game)?;
    let Some(active) = service.get_active_for_game(&game.id)? else {
        if accepted.is_some() {
            return Err(conflict("播放集已变化，请重新启动"));
        }
        finish_previous()?;
        return launch(&plan).map(|o| ResultState::Started(o, None));
    };
    let mut rows = mods::scan_for_launch(game)?;
    let mut selected = active.clone();
    selected.mods.sort_by_key(|m| m.position);
    let mut review = Review {
        playset: active,
        available: vec![],
        missing: vec![],
    };
    let mut repairs = Vec::new();
    let libraries = if kind == LoadFileKind::DlcLoadV0 {
        games::steam_libraries()
    } else {
        vec![]
    };
    for item in selected.mods.iter_mut().filter(|m| m.enabled) {
        let error = match rows.iter_mut().find(|r| r.id == item.mod_id) {
            Some(row) => check_entry(game, row, kind, &libraries, &mut repairs)
                .err()
                .map(|e| format!("{} · {e}", row.name)),
            None => Some(format!("{} · 未找到 MOD", item.mod_id)),
        };
        if let Some(reason) = error {
            item.enabled = false;
            review.missing.push(reason);
        } else {
            review.available.push(item.mod_id.clone());
        }
    }
    if !review.missing.is_empty() && accepted != Some(&review) {
        return Ok(ResultState::Review(review));
    }
    if accepted.is_some_and(|old| old.playset != review.playset)
        || service.get_active_for_game(&game.id)?.as_ref() != Some(&review.playset)
    {
        return Err(conflict("播放集已变化，请重新启动"));
    }
    // Cancelling the review must leave even the previous session's file untouched.
    finish_previous()?;
    let existing = loadfile::read_load_file(&loadfile::load_file_path(game))?;
    let (raw, _, skipped) = loadfile::standard_contents(game, &selected, &rows, &existing, kind)?;
    let key = if kind == LoadFileKind::DlcLoadV0 {
        "enabled_mods"
    } else {
        "enabledMods"
    };
    if !skipped.is_empty() || raw[key].as_array().map(Vec::len) != Some(review.available.len()) {
        return Err(conflict("可加载的 MOD 已变化，请重新检查"));
    }
    // A cancelled missing-mod review must not change existing descriptors.
    for (file, revision, updated) in repairs {
        fs_util::atomic_write(&file, &updated, Some(&revision), true)?;
    }
    let content = serde_json::to_vec(&raw).map_err(|e| conflict(&e.to_string()))?;
    let backup = session::prepare(game, service.data_root(), session::ApplyMode::Manual)?;
    let mut recorded =
        session::apply_checked(&repo, backup, existing.revision.as_deref(), &content)?;
    let result = loadfile::read_load_file(&existing.path).and_then(|file| {
        if file.raw != raw {
            return Err(conflict("加载配置回读不一致"));
        }
        launch(&plan)
    });
    match result {
        Ok(outcome) => {
            session::mark_running(&repo, &mut recorded, outcome.pid)?;
            Ok(ResultState::Started(
                outcome,
                Some((selected.name, review.available.len())),
            ))
        }
        Err(error) => {
            session::complete(&repo, recorded, |_| false)?;
            Err(error)
        }
    }
}
