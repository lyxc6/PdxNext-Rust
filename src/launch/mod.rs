//! Game launch planning and detached process startup.

pub mod args;
pub mod session;
pub mod checked;

use crate::contracts::{
    AppError, AppResult, ErrorKind, GameInstallation, LaunchOutcome, LaunchPlan, ModEntry,
};
use crate::games::{fs_util, loadfile};
use crate::playsets::PlaySetService;
use crate::store::repo::documents::DocumentRepo;
use std::path::Path;
use std::process::{Command, Stdio};

pub const CONTINUE_LAST_SAVE_ARG: &str = "--continuelastsave";

fn validate_argument(arg: &str) -> AppResult<()> {
    if arg.contains('\0') {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "启动参数包含非法 NUL 字符",
        ));
    }
    if arg.len() > 32_000 {
        return Err(AppError::new(ErrorKind::InvalidData, "启动参数过长"));
    }
    Ok(())
}

/// Build and validate a launch plan without spawning anything.
pub fn build_plan(
    game: &GameInstallation,
    extra_args: &[String],
    continue_save: bool,
) -> AppResult<LaunchPlan> {
    build_plan_inner(game, None, extra_args, continue_save)
}

/// Like [`build_plan`], composing structured catalogue options alongside
/// `game.exe_args` and manual `extra_args`.
pub fn build_plan_with_selection(
    game: &GameInstallation,
    selection: &args::LaunchArgsSelection,
    extra_args: &[String],
    continue_save: bool,
) -> AppResult<LaunchPlan> {
    build_plan_inner(game, Some(selection), extra_args, continue_save)
}

fn build_plan_inner(
    game: &GameInstallation,
    selection: Option<&args::LaunchArgsSelection>,
    extra_args: &[String],
    continue_save: bool,
) -> AppResult<LaunchPlan> {
    if game.exe_path.as_os_str().is_empty() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("{} 未配置可执行文件", game.display_name),
        ));
    }
    if !game.exe_path.is_file() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("找不到可执行文件: {}", game.exe_path.display()),
        ));
    }
    let working_dir = game
        .exe_path
        .parent()
        .filter(|parent| parent.is_dir())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| game.install_root.clone());
    if !working_dir.is_dir() {
        return Err(AppError::new(
            ErrorKind::Path,
            format!("工作目录不存在: {}", working_dir.display()),
        ));
    }

    let default_selection = args::LaunchArgsSelection::default();
    let composed = args::compose_launch_args(
        &game.id,
        &game.exe_args,
        selection.unwrap_or(&default_selection),
        extra_args,
        continue_save,
    );
    let args = composed.args;
    let mut arg_warnings = composed.warnings;
    arg_warnings.extend(composed.notes);
    for arg in &args {
        validate_argument(arg)?;
    }

    let mut preflight = vec![
        format!("executable={}", game.exe_path.display()),
        format!("working_dir={}", working_dir.display()),
        format!("arguments={}", args.len()),
    ];
    let mut warnings = arg_warnings;
    if game.user_data_dir.as_os_str().is_empty() {
        warnings.push("未配置用户数据目录，将依赖游戏默认位置".to_string());
    } else if game.user_data_dir.is_dir() {
        preflight.push(format!("user_data_dir={}", game.user_data_dir.display()));
    } else {
        warnings.push(format!(
            "用户数据目录尚不存在，将由游戏创建: {}",
            game.user_data_dir.display()
        ));
    }
    if game.missing {
        warnings.push("发现记录标记为安装不完整".to_string());
    }
    if let Some(theme) = game.theme_file.as_ref() {
        if theme.is_file() {
            preflight.push(format!("theme={}", theme.display()));
        }
    }

    Ok(LaunchPlan {
        game_id: game.id.clone(),
        executable: game.exe_path.clone(),
        args,
        working_dir,
        preflight,
        warnings,
    })
}

/// Re-validate a plan that may have been edited or deserialized.
pub fn validate_plan(plan: &LaunchPlan) -> AppResult<()> {
    if plan.executable.as_os_str().is_empty() || !plan.executable.is_file() {
        return Err(AppError::new(
            ErrorKind::NotFound,
            format!("找不到可执行文件: {}", plan.executable.display()),
        ));
    }
    if !plan.working_dir.is_dir() {
        return Err(AppError::new(
            ErrorKind::Path,
            format!("工作目录不存在: {}", plan.working_dir.display()),
        ));
    }
    for arg in &plan.args {
        validate_argument(arg)?;
    }
    Ok(())
}

/// Align the active playset's load file (when available) and build the plan.
pub fn prepare_plan_aligned(
    game: &GameInstallation,
    service: &PlaySetService,
    mods: &[ModEntry],
    extra_args: &[String],
    continue_save: bool,
) -> AppResult<LaunchPlan> {
    prepare_plan_aligned_inner(game, service, mods, None, extra_args, continue_save)
}

fn prepare_plan_aligned_inner(
    game: &GameInstallation,
    service: &PlaySetService,
    mods: &[ModEntry],
    selection: Option<&args::LaunchArgsSelection>,
    extra_args: &[String],
    continue_save: bool,
) -> AppResult<LaunchPlan> {
    let mut plan = build_plan_inner(game, selection, extra_args, continue_save)?;
    if crate::mods::cities1::is_cities1(game) {
        return prepare_cities1_plan_inner(
            game,
            service,
            mods,
            selection,
            extra_args,
            continue_save,
        );
    }
    if !game.capabilities.playsets {
        plan.preflight
            .push("content_management=launch_only".to_string());
        return Ok(plan);
    }
    if service.get_active_for_game(&game.id)?.is_some() {
        let preview = service.sync_active(game, mods)?;
        plan.preflight.push("active_playset=aligned".to_string());
        plan.preflight
            .push(format!("load_file={}", preview.path.display()));
    } else {
        plan.warnings
            .push("当前游戏没有激活的播放集，沿用游戏现有加载文件".to_string());
    }
    Ok(plan)
}

fn prepare_cities1_plan_inner(
    game: &GameInstallation,
    service: &PlaySetService,
    mods: &[ModEntry],
    selection: Option<&args::LaunchArgsSelection>,
    extra_args: &[String],
    continue_save: bool,
) -> AppResult<LaunchPlan> {
    let mut plan = build_plan_inner(game, selection, extra_args, continue_save)?;
    match service.get_active_for_game(&game.id) {
        Ok(None) => plan
            .warnings
            .push("当前游戏没有激活的播放集，沿用一代现有 userGameState.cgs".to_string()),
        Ok(Some(_)) => {
            // A configured active set whose native state cannot be applied must
            // not launch with a different set that looks active in the store.
            validate_cities1_prelaunch(game)?;
            let preview = service.sync_active(game, mods)?;
            plan.preflight.push("active_playset=aligned".to_string());
            plan.preflight.push("cities1_native_state=cgsf".to_string());
            plan.preflight.push(format!("load_file={}", preview.path.display()));
        }
        Err(error) => return Err(error),
    }
    Ok(plan)
}

fn validate_cities1_prelaunch(game: &GameInstallation) -> AppResult<()> {
    let inventory = crate::mods::cities1::discover_inventory(game, &[])?;
    if inventory.has_assets_dll() {
        return Err(AppError::new(
            ErrorKind::Unsupported,
            "Addons/Assets 中发现 DLL；无法安全映射原生启用键，拒绝对齐",
        ));
    }
    if let Some(error) = inventory.state_error {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!("userGameState.cgs 无法安全读取或无损往返: {error}"),
        ));
    }
    for package in &inventory.packages {
        if package.conflict.is_some() {
            return Err(AppError::new(
                ErrorKind::Conflict,
                format!("一代库存存在身份或启用键歧义: {}", package.name),
            ));
        }
    }
    Ok(())
}

/// Spawn the executable detached and return immediately without waiting.
pub fn launch(plan: &LaunchPlan) -> AppResult<LaunchOutcome> {
    validate_plan(plan)?;
    let mut command = Command::new(&plan.executable);
    command
        .args(&plan.args)
        .current_dir(&plan.working_dir)
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP: no console window, and
        // the game keeps running after the launcher exits.
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS);
    }
    let child = command
        .spawn()
        .map_err(|error| AppError::io(format!("启动进程 {}", plan.executable.display()), error))?;
    let pid = child.id();
    drop(child);
    Ok(LaunchOutcome {
        pid,
        executable: plan.executable.clone(),
        args: plan.args.clone(),
        started_at: fs_util::now_iso(),
    })
}

pub fn launch_aligned(
    game: &GameInstallation,
    service: &PlaySetService,
    mods: &[ModEntry],
    extra_args: &[String],
    continue_save: bool,
) -> AppResult<(LaunchPlan, LaunchOutcome)> {
    let plan = prepare_plan_aligned(game, service, mods, extra_args, continue_save)?;
    let outcome = launch(&plan)?;
    Ok((plan, outcome))
}

pub fn align_and_launch(
    game: &GameInstallation,
    service: &PlaySetService,
    mods: &[ModEntry],
    extra_args: &[String],
    continue_save: bool,
) -> AppResult<LaunchOutcome> {
    align_and_launch_inner(game, service, mods, None, extra_args, continue_save)
}

pub fn align_and_launch_with_selection(
    game: &GameInstallation,
    service: &PlaySetService,
    mods: &[ModEntry],
    selection: &args::LaunchArgsSelection,
    extra_args: &[String],
    continue_save: bool,
) -> AppResult<LaunchOutcome> {
    align_and_launch_inner(game, service, mods, Some(selection), extra_args, continue_save)
}

fn align_and_launch_inner(
    game: &GameInstallation,
    service: &PlaySetService,
    mods: &[ModEntry],
    selection: Option<&args::LaunchArgsSelection>,
    extra_args: &[String],
    continue_save: bool,
) -> AppResult<LaunchOutcome> {
    if let Some(repo) = service.document_repo() {
        let data_root = service.data_root().to_path_buf();
        let (_plan, outcome, _session) = launch_with_session_inner(
            game,
            service,
            mods,
            selection,
            extra_args,
            continue_save,
            &data_root,
            &repo,
            session::ApplyMode::Manual,
        )?;
        return Ok(outcome);
    }
    let plan = prepare_plan_aligned_inner(game, service, mods, selection, extra_args, continue_save)?;
    let outcome = launch(&plan)?;
    Ok(outcome)
}

/// Align the active playset and launch, recording a reversible session.
///
/// The load file is archived and the session is written to the shared store
/// before the process starts. If spawning fails, the previous file is
/// restored at once; otherwise the session stays `Running` so a later
/// completion (process exit or app restart) can restore it safely.
#[allow(clippy::too_many_arguments)]
pub fn launch_with_session(
    game: &GameInstallation,
    service: &PlaySetService,
    mods: &[ModEntry],
    extra_args: &[String],
    continue_save: bool,
    data_root: &Path,
    repo: &DocumentRepo,
    mode: session::ApplyMode,
) -> AppResult<(LaunchPlan, LaunchOutcome, Option<session::LaunchSession>)> {
    launch_with_session_inner(
        game,
        service,
        mods,
        None,
        extra_args,
        continue_save,
        data_root,
        repo,
        mode,
    )
}

#[allow(clippy::too_many_arguments)]
fn launch_with_session_inner(
    game: &GameInstallation,
    service: &PlaySetService,
    mods: &[ModEntry],
    selection: Option<&args::LaunchArgsSelection>,
    extra_args: &[String],
    continue_save: bool,
    data_root: &Path,
    repo: &DocumentRepo,
    mode: session::ApplyMode,
) -> AppResult<(LaunchPlan, LaunchOutcome, Option<session::LaunchSession>)> {
    if crate::mods::cities1::is_cities1(game) {
        let plan = prepare_plan_aligned_inner(game, service, mods, selection, extra_args, continue_save)?;
        let outcome = launch(&plan)?;
        return Ok((plan, outcome, None));
    }
    let mut plan = build_plan_inner(game, selection, extra_args, continue_save)?;
    // Finish earlier sessions whose game already exited (app restart or a
    // crashed launch) before writing a new configuration for this launch.
    let _ = session::recover_all(repo, session::process_alive);
    let previous = session::pending(repo, &game.id)?;
    let previous_still_running = previous.as_ref().is_some_and(|previous| {
        previous.state == session::SessionState::Running
            && previous.pid.is_some_and(session::process_alive)
    });
    let mut recorded = None;
    if !game.capabilities.playsets {
        plan.preflight
            .push("content_management=launch_only".to_string());
    } else if previous_still_running {
        return Err(AppError::new(ErrorKind::Conflict, "游戏正在运行，请先退出游戏"));
    } else if service.get_active_for_game(&game.id)?.is_some() {
        let pending = session::prepare(game, data_root, mode)?;
        let preview = match service.sync_active(game, mods) {
            Ok(preview) => preview,
            Err(error) => {
                session::discard(pending);
                return Err(error);
            }
        };
        let expected = match preview.revision {
            Some(revision) => revision,
            None => fs_util::file_revision(&preview.path)?,
        };
        recorded = Some(session::confirm(repo, pending, &expected)?);
        plan.preflight.push("active_playset=aligned".to_string());
        plan.preflight
            .push(format!("load_file={}", preview.path.display()));
    } else {
        plan.warnings
            .push("当前游戏没有激活的播放集，沿用游戏现有加载文件".to_string());
    }

    match launch(&plan) {
        Ok(outcome) => {
            if let Some(launch_session) = recorded.as_mut() {
                if let Err(error) = session::mark_running(repo, launch_session, outcome.pid) {
                    plan.warnings
                        .push(format!("启动会话进程记录失败: {error}"));
                }
            }
            Ok((plan, outcome, recorded))
        }
        Err(error) => {
            if let Some(mut launch_session) = recorded.take() {
                // The game never started: put the previous file back now,
                // whatever the after-exit policy would have been. `complete`
                // still refuses to overwrite bytes an external writer changed.
                launch_session.mode = session::ApplyMode::Manual;
                let _ = session::complete(repo, launch_session, |_| false);
            }
            Err(error)
        }
    }
}

pub fn load_file_preview_for_launch(
    game: &GameInstallation,
) -> AppResult<Option<crate::contracts::LoadFilePreview>> {
    if crate::mods::cities1::is_cities1(game) {
        return loadfile::state_preview(game);
    }
    if !game.capabilities.playsets {
        return Ok(None);
    }
    loadfile::load_file_preview(game).map(Some)
}
