//! Game launch planning and detached process startup.

pub mod session;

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

    let mut args = Vec::new();
    for arg in extra_args {
        if arg.is_empty() {
            continue;
        }
        validate_argument(arg)?;
        args.push(arg.clone());
    }
    if continue_save {
        args.push(CONTINUE_LAST_SAVE_ARG.to_string());
    }
    for arg in &game.exe_args {
        if arg.is_empty() {
            continue;
        }
        validate_argument(arg)?;
        args.push(arg.clone());
    }

    let mut preflight = vec![
        format!("executable={}", game.exe_path.display()),
        format!("working_dir={}", working_dir.display()),
        format!("arguments={}", args.len()),
    ];
    let mut warnings = Vec::new();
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
    let mut plan = build_plan(game, extra_args, continue_save)?;
    if !game.capabilities.playsets {
        plan.preflight
            .push("content_management=launch_only".to_string());
        return Ok(plan);
    }
    match service.get_active_for_game(&game.id) {
        Ok(Some(_playset)) => match service.sync_active(game, mods) {
            Ok(preview) => {
                plan.preflight.push("active_playset=aligned".to_string());
                plan.preflight
                    .push(format!("load_file={}", preview.path.display()));
            }
            Err(error) => {
                plan.warnings
                    .push(format!("启动前加载文件对齐失败，继续使用现有配置: {error}"));
            }
        },
        Ok(None) => {
            plan.warnings
                .push("当前游戏没有激活的播放集，沿用游戏现有加载文件".to_string());
        }
        Err(error) => {
            plan.warnings
                .push(format!("读取激活播放集失败，沿用现有配置: {error}"));
        }
    }
    Ok(plan)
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
    Ok(launch_aligned(game, service, mods, extra_args, continue_save)?.1)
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
    let mut plan = build_plan(game, extra_args, continue_save)?;
    let mut recorded = None;
    if game.capabilities.playsets {
        match service.get_active_for_game(&game.id) {
            Ok(Some(_)) => {
                let pending = session::prepare(game, data_root, mode)?;
                match service.sync_active(game, mods) {
                    Ok(preview) => match session::confirm(repo, pending) {
                        Ok(launch_session) => {
                            plan.preflight.push("active_playset=aligned".to_string());
                            plan.preflight
                                .push(format!("load_file={}", preview.path.display()));
                            recorded = Some(launch_session);
                        }
                        Err(error) => {
                            plan.warnings.push(format!(
                                "启动会话记录失败，继续使用现有配置: {error}"
                            ));
                        }
                    },
                    Err(error) => {
                        session::discard(pending);
                        plan.warnings.push(format!(
                            "启动前加载文件对齐失败，继续使用现有配置: {error}"
                        ));
                    }
                }
            }
            Ok(None) => {
                plan.warnings
                    .push("当前游戏没有激活的播放集，沿用游戏现有加载文件".to_string());
            }
            Err(error) => {
                plan.warnings
                    .push(format!("读取激活播放集失败，沿用现有配置: {error}"));
            }
        }
    } else {
        plan.preflight
            .push("content_management=launch_only".to_string());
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
            if let Some(launch_session) = recorded.take() {
                // The game never started: put the previous file back now.
                let _ = session::complete(repo, launch_session, |_| false);
            }
            Err(error)
        }
    }
}

pub fn load_file_preview_for_launch(
    game: &GameInstallation,
) -> AppResult<Option<crate::contracts::LoadFilePreview>> {
    if !game.capabilities.playsets {
        return Ok(None);
    }
    loadfile::load_file_preview(game).map(Some)
}
