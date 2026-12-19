use super::*;


pub fn availability(game: &GameInstallation) -> AchievementAvailability {
    if !game.capabilities.achievements {
        return AchievementAvailability::NotSupported;
    }
    if !game.install_root.is_dir() {
        return AchievementAvailability::SteamUnavailable;
    }
    if collect_script_files(game).is_empty() {
        AchievementAvailability::SteamUnavailable
    } else {
        AchievementAvailability::LocalDefinitionsOnly
    }
}

pub(super) fn push_unique_dir(candidates: &mut Vec<PathBuf>, path: PathBuf) {
    if !candidates.iter().any(|existing| existing == &path) {
        candidates.push(path);
    }
}

pub(super) fn collect_script_files(game: &GameInstallation) -> Vec<PathBuf> {
    let root = &game.install_root;
    if !root.is_dir() {
        return Vec::new();
    }
    let mut files = Vec::new();
    let mut direct_files = Vec::new();
    let mut directories = Vec::new();
    let game_id = game.id.to_ascii_lowercase();
    match game_id.as_str() {
        "ck3" | "victoria3" => {
            directories.push(root.join("game").join("common").join("achievements"));
        }
        "eu5" => {
            directories.push(
                root.join("game")
                    .join("main_menu")
                    .join("common")
                    .join("achievements"),
            );
            directories.push(root.join("game").join("common").join("achievements"));
        }
        _ => {
            direct_files.push(root.join("common").join("achievements.txt"));
            directories.push(root.join("common").join("achievements"));
            direct_files.push(root.join("game").join("common").join("achievements.txt"));
        }
    }
    for file in direct_files {
        if file.is_file() {
            files.push(file);
        }
    }
    for directory in directories {
        collect_txt_recursive(&directory, 0, &mut files);
    }
    files.sort();
    files.dedup_by(|left, right| {
        left.to_string_lossy().to_ascii_lowercase() == right.to_string_lossy().to_ascii_lowercase()
    });
    files
}

fn collect_txt_recursive(directory: &Path, depth: usize, output: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    for entry in read_dir_sorted(directory) {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_file() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.ends_with(".txt") && !name.starts_with('_') {
                output.push(path);
            }
        } else if kind.is_dir() {
            collect_txt_recursive(&path, depth + 1, output);
        }
    }
}

pub(super) fn strip_line_comment(line: &str) -> &str {
    let mut in_quote = false;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_quote {
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quote = false;
            }
            continue;
        }
        match ch {
            '"' => in_quote = true,
            '#' => return &line[..index],
            _ => {}
        }
    }
    line
}

pub(super) fn parse_top_level_blocks(text: &str) -> Vec<(String, String)> {
    let mut blocks = Vec::new();
    parse_blocks_into(text, 0, &mut blocks);
    blocks
}

fn parse_blocks_into(text: &str, start: usize, output: &mut Vec<(String, String)>) {
    let bytes = text.as_bytes();
    let mut cursor = start;
    while cursor < bytes.len() {
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() {
            break;
        }
        if bytes[cursor] == b'#' {
            while cursor < bytes.len() && bytes[cursor] != b'\n' {
                cursor += 1;
            }
            continue;
        }
        if bytes[cursor] == b'}' {
            cursor += 1;
            continue;
        }
        let name_start = cursor;
        if !(bytes[cursor].is_ascii_alphanumeric()
            || bytes[cursor] == b'_'
            || bytes[cursor] == b'-')
        {
            cursor += 1;
            continue;
        }
        while cursor < bytes.len()
            && (bytes[cursor].is_ascii_alphanumeric()
                || matches!(bytes[cursor], b'_' | b'-' | b'.'))
        {
            cursor += 1;
        }
        let name = text[name_start..cursor].to_string();
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'=' {
            continue;
        }
        cursor += 1;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'{' {
            continue;
        }
        let body_start = cursor + 1;
        let mut depth = 1i32;
        let mut in_quote = false;
        let mut escaped = false;
        cursor = body_start;
        while cursor < bytes.len() && depth > 0 {
            let byte = bytes[cursor];
            if escaped {
                escaped = false;
            } else if in_quote {
                if byte == b'\\' {
                    escaped = true;
                } else if byte == b'"' {
                    in_quote = false;
                }
            } else {
                match byte {
                    b'"' => in_quote = true,
                    b'#' => {
                        while cursor < bytes.len() && bytes[cursor] != b'\n' {
                            cursor += 1;
                        }
                        continue;
                    }
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    _ => {}
                }
            }
            cursor += 1;
        }
        let body_end = cursor.saturating_sub(1).max(body_start);
        let body = text[body_start..body_end.min(text.len())].to_string();
        if name == "achievements" || name == "achievement" {
            parse_blocks_into(&body, 0, output);
        } else {
            output.push((name, body));
        }
    }
}

pub(super) fn assignment_value(block: &str, key: &str) -> Option<String> {
    let wanted = key.to_ascii_lowercase();
    for raw_line in block.lines() {
        let line = strip_line_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        let Some(equals) = line.find('=') else {
            continue;
        };
        if !line[..equals].trim().eq_ignore_ascii_case(&wanted) {
            continue;
        }
        let value = line[equals + 1..].trim().trim_matches('"').trim();
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

pub(super) fn definition_is_hidden(block: &str) -> bool {
    for key in ["hidden", "is_hidden", "hide"] {
        if let Some(value) = assignment_value(block, key) {
            if matches!(value.to_ascii_lowercase().as_str(), "yes" | "true" | "1") {
                return true;
            }
        }
    }
    false
}
