//! Place a verified SDK package into the CS2 numeric mod directory.

use crate::contracts::{AppError, AppResult, ErrorKind, GameInstallation};
use std::{
    fs::{self, FileType},
    path::{Path, PathBuf},
};

pub(super) fn mod_directory(
    game: &GameInstallation,
    id: &str,
    version: &str,
) -> AppResult<PathBuf> {
    if game.id != "cities_skylines_2" {
        return Err(AppError::unsupported(
            "此游戏的 Paradox Mods 安装格式尚未验证",
        ));
    }
    let numeric =
        |value: &str| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit());
    if !numeric(id) || !numeric(version) {
        return Err(AppError::new(ErrorKind::InvalidData, "Mod ID 或版本无效"));
    }
    Ok(game
        .mod_path
        .join("pdx_mods")
        .join(format!("{id}_{version}")))
}

pub(super) fn actual_bytes(path: &Path) -> AppResult<Option<u64>> {
    let Some(kind) = kind(path)? else {
        return Ok(None);
    };
    if !kind.is_dir() {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "Mod 安装路径不是目录",
        ));
    }
    let bytes = payload_tree(path, None)?;
    Ok((bytes > 0).then_some(bytes))
}

pub(super) fn install(
    game: &GameInstallation,
    id: &str,
    version: &str,
    package: &Path,
) -> AppResult<()> {
    let target = mod_directory(game, id, version)?;
    if !game.mod_path.is_absolute() {
        return Err(AppError::new(ErrorKind::InvalidData, "游戏 Mod 目录无效"));
    }
    let base = target.parent().expect("mod directory has a parent");
    for ancestor in base.ancestors() {
        kind(ancestor)?;
    }
    if actual_bytes(&target)?.is_some() {
        return Ok(());
    }
    if target.exists() {
        return Err(AppError::new(
            ErrorKind::Conflict,
            "目标版本有不完整目录，已保留现有文件",
        ));
    }
    if actual_bytes(package)?.is_none() {
        return Err(AppError::new(ErrorKind::NotFound, "SDK 安装包没有可用文件"));
    }
    fs::create_dir_all(base).map_err(|error| AppError::path(base, error))?;
    let staging = base.join(format!(
        ".pdxnext-install-{}",
        crate::games::fs_util::new_uuid()
    ));
    fs::create_dir(&staging).map_err(|error| AppError::path(&staging, error))?;
    // Rename on the destination volume after all payload files are copied.
    // The content is never read from a symlink or reparse point.
    let result = payload_tree(package, Some(&staging)).and_then(|_| {
        fs::rename(&staging, &target).map_err(|error| AppError::path(&target, error))
    });
    if result.is_err() {
        // The staging path was created above as our own unique sibling.
        let _ = fs::remove_dir_all(staging);
    }
    result
}

fn kind(path: &Path) -> AppResult<Option<FileType>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(AppError::path(path, error)),
    };
    #[cfg(windows)]
    let reparse = {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let reparse = false;
    if metadata.file_type().is_symlink() || reparse {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "Mod 安装路径包含链接或重解析点",
        ));
    }
    Ok(Some(metadata.file_type()))
}

fn payload_tree(source: &Path, destination: Option<&Path>) -> AppResult<u64> {
    let entries = fs::read_dir(source).map_err(|error| AppError::path(source, error))?;
    let mut bytes = 0u64;
    for entry in entries {
        let entry = entry.map_err(|error| AppError::path(source, error))?;
        let path = entry.path();
        let kind =
            kind(&path)?.ok_or_else(|| AppError::new(ErrorKind::NotFound, "下载内容已变更"))?;
        let target = destination.map(|destination| destination.join(entry.file_name()));
        if kind.is_dir() {
            if let Some(target) = &target {
                fs::create_dir(target).map_err(|error| AppError::path(target, error))?;
            }
            let child_bytes = payload_tree(&path, target.as_deref())?;
            if entry.file_name() != ".metadata" {
                bytes = bytes.saturating_add(child_bytes);
            }
        } else if kind.is_file() {
            let size = match target {
                Some(target) => {
                    fs::copy(&path, &target).map_err(|error| AppError::path(&target, error))?
                }
                None => entry
                    .metadata()
                    .map_err(|error| AppError::path(&path, error))?
                    .len(),
            };
            bytes = bytes.saturating_add(size);
        } else {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "Mod 包含不支持的文件类型",
            ));
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::{Capabilities, SupportLevel};

    #[test]
    fn isolated_package_install_preserves_existing_version_and_requires_payload() {
        let root = std::env::temp_dir().join(crate::games::fs_util::new_uuid());
        let package = root.join("package");
        let game = GameInstallation {
            id: "cities_skylines_2".into(),
            raw_game_id: "cities_skylines_2".into(),
            display_name: "Cities II fixture".into(),
            version: String::new(),
            raw_version: String::new(),
            install_root: root.join("game"),
            launcher_settings_path: root.join("game/launcher-settings.json"),
            user_data_dir: root.join("user"),
            exe_path: root.join("game/sample.exe"),
            exe_args: Vec::new(),
            format_version: "1.1".into(),
            support: SupportLevel::Full,
            capabilities: Capabilities::for_game("cities_skylines_2", SupportLevel::Full),
            app_id: None,
            theme_file: None,
            dlc_path: root.join("game/dlc"),
            mod_path: root.join("user/.cache/Mods"),
            discovery_source: "fixture".into(),
            missing: false,
        };
        fs::create_dir_all(package.join(".metadata")).unwrap();
        fs::write(package.join(".metadata/metadata.json"), b"{}").unwrap();
        assert!(install(&game, "42", "2", &package).is_err());
        let target = mod_directory(&game, "42", "2").unwrap();
        assert!(!target.exists());
        fs::write(package.join("fixture.txt"), b"mock mod").unwrap();
        install(&game, "42", "2", &package).unwrap();
        assert_eq!(actual_bytes(&target).unwrap(), Some(8));
        fs::write(package.join("fixture.txt"), b"replacement").unwrap();
        install(&game, "42", "2", &package).unwrap();
        assert_eq!(fs::read(target.join("fixture.txt")).unwrap(), b"mock mod");
        assert!(mod_directory(&game, "../42", "2").is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
