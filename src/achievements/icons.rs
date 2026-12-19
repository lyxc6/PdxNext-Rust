use super::*;


pub(super) fn icon_directories(install_root: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for layout in ICON_LAYOUTS {
        let mut path = install_root.to_path_buf();
        for component in layout {
            path.push(component);
        }
        if path.is_dir() {
            dirs.push(path);
        }
    }
    dirs
}

pub(super) fn normalize_icon_name(raw: &str) -> String {
    raw.chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

pub(super) fn icon_stems(api_name: &str, block_name: &str) -> Vec<String> {
    let mut stems = Vec::new();
    for raw in [api_name, block_name] {
        if raw.trim().is_empty() {
            continue;
        }
        let mut candidates = vec![raw.to_string()];
        for prefix in ["achievement_", "ach_"] {
            if raw.len() > prefix.len() && raw[..prefix.len()].eq_ignore_ascii_case(prefix) {
                candidates.push(raw[prefix.len()..].to_string());
                break;
            }
        }
        if !raw.to_ascii_lowercase().starts_with("achievement_") {
            candidates.push(format!("achievement_{raw}"));
        }
        if !raw.to_ascii_lowercase().starts_with("ach_") {
            candidates.push(format!("ach_{raw}"));
        }
        for candidate in candidates {
            if !stems
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(&candidate))
            {
                stems.push(candidate);
            }
        }
    }
    stems
}

pub(super) fn build_icon_index(install_root: &Path) -> (Vec<PathBuf>, HashMap<String, PathBuf>) {
    let directories = icon_directories(install_root);
    let mut by_stem: HashMap<String, PathBuf> = HashMap::new();
    for directory in &directories {
        for entry in read_dir_sorted(directory) {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_file() {
                continue;
            }
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .map(|value| format!(".{}", value.to_ascii_lowercase()))
                .unwrap_or_default();
            let extension_rank = ICON_EXTENSIONS
                .iter()
                .position(|candidate| *candidate == extension)
                .unwrap_or(usize::MAX);
            if extension_rank == usize::MAX {
                continue;
            }
            let stem = path
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("");
            let normalized = normalize_icon_name(stem);
            if normalized.is_empty() {
                continue;
            }
            let replace = match by_stem.get(&normalized) {
                None => true,
                Some(existing) => {
                    let existing_ext = existing
                        .extension()
                        .and_then(|value| value.to_str())
                        .map(|value| format!(".{}", value.to_ascii_lowercase()))
                        .unwrap_or_default();
                    ICON_EXTENSIONS
                        .iter()
                        .position(|candidate| *candidate == extension)
                        < ICON_EXTENSIONS
                            .iter()
                            .position(|candidate| *candidate == existing_ext)
                }
            };
            if replace {
                by_stem.insert(normalized, path);
            }
        }
    }
    (directories, by_stem)
}

pub(super) fn resolve_icon_with_index(
    directories: &[PathBuf],
    by_stem: &HashMap<String, PathBuf>,
    stems: &[String],
    unlocked: bool,
) -> Option<PathBuf> {
    let find_exact = |stem: &str| -> Option<PathBuf> {
        for extension in ICON_EXTENSIONS {
            for directory in directories {
                let candidate = directory.join(format!("{stem}{extension}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    };
    if !unlocked {
        for stem in stems {
            for suffix in LOCKED_SUFFIXES {
                let wanted = format!("{stem}{suffix}");
                if let Some(path) = find_exact(&wanted) {
                    return Some(path);
                }
                if let Some(path) = by_stem.get(&normalize_icon_name(&wanted)) {
                    return Some(path.clone());
                }
            }
        }
    }
    for stem in stems {
        if let Some(path) = find_exact(stem) {
            return Some(path);
        }
        if let Some(path) = by_stem.get(&normalize_icon_name(stem)) {
            return Some(path.clone());
        }
    }
    None
}

/// Resolve one achievement icon. Locked entries prefer `_notachieved`,
/// `_locked` or `_grey`, falling back to the base artwork when no grey variant
/// exists. `.jpg`/`.png` are preferred over `.dds`.
pub fn resolve_icon(
    install_root: &Path,
    api_name: &str,
    block_name: &str,
    unlocked: bool,
) -> Option<PathBuf> {
    let (directories, by_stem) = build_icon_index(install_root);
    resolve_icon_with_index(
        &directories,
        &by_stem,
        &icon_stems(api_name, block_name),
        unlocked,
    )
}
