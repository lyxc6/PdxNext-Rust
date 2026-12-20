use super::*;
use super::language::localization_bases;
use super::localization::find_language_directory;
use super::localization::collect_yml_files;
use super::localization::parse_localization_line;


/// Load keys referenced by the achievement text but defined in another
/// localization file, such as `$trait_bubonic_plague$` or the concept behind
/// `[legitimacy|E]`.
///
/// The achievement files are loaded first, then only the referenced keys are
/// read from the rest of the language folder. Inserted values may reference
/// further keys, so the scan repeats a few times.
pub(super) fn augment_referenced_localization(
    game: &GameInstallation,
    language: &str,
    map: &mut HashMap<String, String>,
) {
    let mut files: Option<Vec<PathBuf>> = None;
    for _ in 0..2 {
        let mut wanted = HashSet::new();
        for value in map.values() {
            collect_localization_references(value, &mut wanted);
        }
        wanted.retain(|key| !map.contains_key(key));
        if wanted.is_empty() {
            return;
        }
        let paths = files.get_or_insert_with(|| {
            let mut files = Vec::new();
            for base in localization_bases(game) {
                if let Some(directory) = find_language_directory(&base, language) {
                    // The referenced-key scan keeps only a few keys, so it
                    // may read the whole language folder instead of the
                    // first 600 files.
                    collect_yml_files(&directory, 0, 4000, &mut files);
                }
            }
            files
        });
        // Prefer files whose name shares a token with a wanted key, such as
        // `traits_l_*` for `$trait_bubonic_plague$` or `game_concepts_l_*`
        // for `[legitimacy|E]`. Without a match every file is considered.
        let tokens: HashSet<String> = wanted
            .iter()
            .flat_map(|key| key.split(|ch: char| !ch.is_ascii_alphanumeric()))
            .filter(|token| token.len() >= 4)
            .map(str::to_string)
            .collect();
        let relevant: Vec<PathBuf> = paths
            .iter()
            .filter(|path| {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                tokens.iter().any(|token| name.contains(token))
            })
            .cloned()
            .collect();
        let targets: Vec<PathBuf> = if relevant.is_empty() {
            paths.clone()
        } else {
            relevant
        };
        let before = map.len();
        for path in targets.iter() {
            merge_wanted_localization_file(path, map, &mut wanted);
        }
        if map.len() == before {
            return;
        }
    }
}

/// The `$KEY$` and `[expression]` references inside one localization value.
fn collect_localization_references(text: &str, wanted: &mut HashSet<String>) {
    let mut rest = text;
    while let Some(start) = rest.find('$') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('$') else {
            break;
        };
        let reference = &after[..end];
        if is_simple_identifier(reference) {
            wanted.insert(reference.to_ascii_lowercase());
        }
        rest = &after[end + 1..];
    }
    let mut rest = text;
    while let Some(start) = rest.find('[') {
        let Some(end) = rest[start + 1..].find(']') else {
            break;
        };
        let content = &rest[start + 1..start + 1 + end];
        let expression = content.split('|').next().unwrap_or(content);
        let base = expression
            .rsplit('.')
            .next()
            .unwrap_or(expression)
            .trim();
        if is_simple_identifier(base) {
            let base = base.to_ascii_lowercase();
            wanted.insert(format!("game_concept_{base}"));
            wanted.insert(base);
        }
        rest = &rest[start + 1 + end + 1..];
    }
}

fn is_simple_identifier(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
}

/// Load explicitly requested keys from the rest of a language folder.
///
/// Used for `trigger_localization` targets: those keys live in ordinary game
/// localization files, not in the achievement YAML. Nested `$KEY$` references
/// are followed for a few passes, and the scan is bounded like the other
/// lookups.
pub(super) fn augment_localization_keys(
    game: &GameInstallation,
    language: &str,
    map: &mut HashMap<String, String>,
    wanted_keys: &HashSet<String>,
) {
    if wanted_keys.is_empty() {
        return;
    }
    let mut wanted = wanted_keys.clone();
    let mut files = None;
    for _ in 0..8 {
        wanted.retain(|key| !map.contains_key(&key.to_ascii_lowercase()));
        if wanted.is_empty() {
            return;
        }
        let paths = files.get_or_insert_with(|| {
            let mut files = Vec::new();
            for base in localization_bases(game) {
                if let Some(directory) = find_language_directory(&base, language) {
                    collect_yml_files(&directory, 0, 4000, &mut files);
                }
            }
            files
        });
        let before = map.len();
        for path in paths.iter() {
            merge_wanted_localization_file(path, map, &mut wanted);
            if wanted.is_empty() {
                break;
            }
        }
        if map.len() == before {
            return;
        }
    }
}

/// Insert only the wanted keys of one localization file.
fn merge_wanted_localization_file(
    path: &Path,
    map: &mut HashMap<String, String>,
    wanted: &mut HashSet<String>,
) {
    let Ok(metadata) = fs::metadata(path) else {
        return;
    };
    if metadata.len() > MAX_LOCALIZATION_FILE_BYTES {
        return;
    }
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    let text = String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes));
    for line in text.lines() {
        if wanted.is_empty() {
            break;
        }
        let Some((key, value)) = parse_localization_line(line) else {
            continue;
        };
        let key = key.to_ascii_lowercase();
        if !wanted.remove(&key) {
            continue;
        }
        collect_localization_references(&value, wanted);
        map.entry(key).or_insert(value);
    }
}

/// Resolve Paradox `$KEY$` references inside localization values.
///
/// Definitions in the wild point at other keys, sometimes several levels
/// deep, so every value is expanded against the same merged map (Simplified
/// Chinese first, then the original language, then English). Cycles and
/// missing keys keep the reference text visible instead of deleting it.
pub(super) fn resolve_localization_references(map: &mut HashMap<String, String>) {
    let keys: Vec<String> = map.keys().cloned().collect();
    for key in keys {
        let mut visiting = HashSet::new();
        if let Some(value) = resolve_localization_value(&key, map, &mut visiting, 0) {
            map.insert(key, value);
        }
    }
}

fn resolve_localization_value(
    key: &str,
    map: &HashMap<String, String>,
    visiting: &mut HashSet<String>,
    depth: usize,
) -> Option<String> {
    let raw = map.get(key)?.clone();
    if depth >= 8 || !visiting.insert(key.to_string()) {
        return Some(raw);
    }
    let mut output = String::with_capacity(raw.len());
    let mut rest = raw.as_str();
    while let Some(start) = rest.find('$') {
        output.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('$') else {
            output.push_str(&rest[start..]);
            visiting.remove(key);
            return Some(output);
        };
        let reference = &after[..end];
        if reference.is_empty() {
            output.push('$');
        } else {
            let reference_key = reference.to_ascii_lowercase();
            match resolve_localization_value(&reference_key, map, visiting, depth + 1) {
                Some(value) => output.push_str(&value),
                None => {
                    output.push('$');
                    output.push_str(reference);
                    output.push('$');
                }
            }
        }
        rest = &after[end + 1..];
    }
    output.push_str(rest);
    visiting.remove(key);
    Some(output)
}

/// Expand `[concept|E]` links against the merged map.
///
/// Paradox localization writes a concept as `[legitimacy|E]` and defines the
/// visible text under `game_concept_legitimacy`. A simple identifier is looked
/// up that way. Dynamic expressions such as `[GetActivityType(...).GetName]`
/// keep the readable fallback.
pub(super) fn resolve_localization_concepts(map: &mut HashMap<String, String>) {
    let keys: Vec<String> = map.keys().cloned().collect();
    for key in keys {
        let resolved = map.get(&key).map(|raw| {
            expand_localization_brackets(raw, map, &mut HashSet::new(), 0)
        });
        if let Some(value) = resolved {
            map.insert(key, value);
        }
    }
}

fn expand_localization_brackets(
    text: &str,
    map: &HashMap<String, String>,
    visiting: &mut HashSet<String>,
    depth: usize,
) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut output = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '[' {
            if let Some(offset) = chars[index + 1..].iter().position(|ch| *ch == ']') {
                let end = index + 1 + offset;
                let content: String = chars[index + 1..end].iter().collect();
                match concept_localization(&content, map, visiting, depth) {
                    Some(value) => output.push_str(&value),
                    None => output.push_str(&humanize_localization_expression(&content)),
                }
                index = end + 1;
                continue;
            }
        }
        output.push(chars[index]);
        index += 1;
    }
    output
}

fn concept_localization(
    content: &str,
    map: &HashMap<String, String>,
    visiting: &mut HashSet<String>,
    depth: usize,
) -> Option<String> {
    if depth >= 4 {
        return None;
    }
    let expression = content.split('|').next().unwrap_or(content);
    let base = expression
        .rsplit('.')
        .next()
        .unwrap_or(expression)
        .trim();
    if !is_simple_identifier(base) {
        return None;
    }
    let base = base.to_ascii_lowercase();
    for candidate in [
        format!("game_concept_{base}"),
        base.clone(),
        format!("concept_{base}"),
    ] {
        if !visiting.insert(candidate.clone()) {
            continue;
        }
        if let Some(value) = map.get(&candidate) {
            let expanded = expand_localization_brackets(value, map, visiting, depth + 1);
            visiting.remove(&candidate);
            return Some(expanded);
        }
        visiting.remove(&candidate);
    }
    None
}

/// The readable text kept when a `[...]` expression cannot be resolved.
fn humanize_localization_expression(content: &str) -> String {
    content
        .split('|')
        .next()
        .unwrap_or(content)
        .rsplit('.')
        .next()
        .unwrap_or(content)
        .replace('_', " ")
        .trim()
        .to_string()
}

pub(super) fn loc_lookup<'a>(map: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    map.get(&key.to_ascii_lowercase()).map(String::as_str)
}

pub(super) fn humanize_identifier(identifier: &str) -> String {
    let trimmed = identifier
        .strip_prefix("ACHIEVEMENT_")
        .or_else(|| identifier.strip_prefix("achievement_"))
        .unwrap_or(identifier);
    let trimmed = trimmed.strip_suffix("_achievement").unwrap_or(trimmed);
    let mut words = Vec::new();
    for word in trimmed.split('_').filter(|word| !word.is_empty()) {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            let mut value = first.to_uppercase().collect::<String>();
            value.push_str(&chars.as_str().to_ascii_lowercase());
            words.push(value);
        }
    }
    if words.is_empty() {
        identifier.to_string()
    } else {
        words.join(" ")
    }
}
