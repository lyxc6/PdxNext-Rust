use super::*;
use super::definitions::strip_line_comment;
use super::localization_refs::loc_lookup;
use super::types::Definition;


fn stellaris_api_mapping(
    id: Option<u32>,
    localization: &HashMap<String, String>,
) -> Option<(String, String, String)> {
    let id = id?;
    let mut keys: Vec<&String> = localization.keys().collect();
    keys.sort();
    for key in keys {
        let Some(base) = key.strip_suffix("_name") else {
            continue;
        };
        if !base.starts_with("new_achievement_") {
            continue;
        }
        let Some(number) = base
            .rsplit('_')
            .next()
            .and_then(|part| part.parse::<u32>().ok())
        else {
            continue;
        };
        if number != id.saturating_sub(1) && number != id {
            continue;
        }
        // Recover the original casing from a canonical localization key shape.
        let api = base.to_ascii_uppercase();
        let name_key = format!("{api}_NAME");
        let description_key = format!("{api}_DESC");
        if loc_lookup(localization, &name_key).is_some() {
            return Some((api, name_key, description_key));
        }
    }
    None
}

pub(super) fn enrich_definitions(
    game: &GameInstallation,
    mut definitions: Vec<Definition>,
    localization: &HashMap<String, String>,
) -> Vec<Definition> {
    let is_stellaris = game.id.eq_ignore_ascii_case("stellaris");
    for definition in &mut definitions {
        if is_stellaris {
            if let Some((api, name_key, description_key)) =
                stellaris_api_mapping(definition.id, localization)
            {
                definition.api_name = api;
                definition.name_key = Some(name_key);
                definition.description_key = Some(description_key);
                continue;
            }
        }
        let block = definition.block_name.clone();
        let name_candidates = [
            format!("ACHIEVEMENT_{block}"),
            format!("ACHIEVEMENT_NAME_{block}"),
            format!("ACHIEVEMENT_TITLE_{block}"),
            block.clone(),
        ];
        let desc_candidates = [
            format!("ACHIEVEMENT_DESC_{block}"),
            format!("ACHIEVEMENT_DESCRIPTION_{block}"),
            format!("{block}_DESC"),
            format!("{block}_DESCRIPTION"),
        ];
        definition.name_key = name_candidates
            .iter()
            .find(|key| loc_lookup(localization, key).is_some())
            .cloned();
        definition.description_key = desc_candidates
            .iter()
            .find(|key| loc_lookup(localization, key).is_some())
            .cloned();
    }
    definitions
}

/// Build the structured detail for one achievement definition.
pub(super) fn achievement_detail(
    definition: &Definition,
    localization: &HashMap<String, String>,
) -> AchievementDetail {
    let possible_script = assignment_block(&definition.script, "possible").unwrap_or_default();
    let happened_script = assignment_block(&definition.script, "happened").unwrap_or_default();
    let (possible, possible_summary) = if possible_script.trim().is_empty() {
        (Vec::new(), None)
    } else {
        parse_engine_conditions(&possible_script, localization)
    };
    let (happened, happened_summary) = if happened_script.trim().is_empty() {
        (Vec::new(), None)
    } else {
        parse_engine_conditions(&happened_script, localization)
    };
    let mut dlc = Vec::new();
    for condition in possible.iter().chain(happened.iter()) {
        if condition.key.to_ascii_lowercase().contains("dlc")
            && !dlc.contains(&condition.key)
        {
            dlc.push(condition.key.clone());
        }
    }
    let mut guide = Vec::new();
    for key in custom_description_text_keys(&definition.script) {
        let Some(text) = loc_lookup(localization, &key) else {
            continue;
        };
        if !text.trim().is_empty()
            && !guide.iter().any(|value: &String| value.as_str() == text)
        {
            guide.push(text.to_string());
        }
    }
    AchievementDetail {
        possible,
        happened,
        possible_script,
        happened_script,
        possible_summary,
        happened_summary,
        dlc,
        guide,
        raw_script: definition.script.clone(),
    }
}

/// Evaluate an achievement's start and completion conditions against a
/// read-only save or installation context.
///
/// The shared engine returns `Unknown` for anything it cannot decide, so the
/// page never presents a guessed percentage as progress.
pub fn evaluate_achievement(
    detail: &AchievementDetail,
    context: &dyn crate::conditions::ConditionContext,
) -> AchievementEvaluation {
    let evaluator = crate::conditions::Evaluator::default();
    let evaluate = |script: &str| match crate::conditions::parse_script(script) {
        Ok(nodes) => evaluator.evaluate(&nodes, context),
        Err(_) => crate::conditions::ConditionResult {
            outcome: crate::conditions::Tristate::Unknown,
            analyzed: false,
            evidence: Vec::new(),
        },
    };
    AchievementEvaluation {
        possible: evaluate(&detail.possible_script),
        happened: evaluate(&detail.happened_script),
    }
}

/// The first `key = { ... }` block inside a script body.
fn assignment_block(block: &str, key: &str) -> Option<String> {
    // Comments in the block often mention the trigger names; remove them so
    // only real assignments are matched.
    let cleaned: String = block
        .lines()
        .map(strip_line_comment)
        .collect::<Vec<_>>()
        .join("\n");
    let block = cleaned.as_str();
    let lower = block.to_ascii_lowercase();
    let wanted = key.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut search = 0;
    while let Some(found) = lower[search..].find(&wanted) {
        let start = search + found;
        let after = start + wanted.len();
        let boundary_before = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let boundary_after = after >= bytes.len() || !bytes[after].is_ascii_alphanumeric();
        if boundary_before && boundary_after {
            let rest = block[after..].trim_start();
            if let Some(rest) = rest.strip_prefix('=') {
                let rest = rest.trim_start();
                if let Some(open) = rest.find('{') {
                    let mut depth = 0usize;
                    for (index, ch) in rest[open..].char_indices() {
                        match ch {
                            '{' => depth += 1,
                            '}' => {
                                depth = depth.saturating_sub(1);
                                if depth == 0 {
                                    return Some(rest[open + 1..open + index].to_string());
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        search = after;
    }
    None
}

/// Parse a trigger block with the shared condition engine and flatten it for
/// display. The engine keeps `>`, `<`, `>=` and `!=`, which a plain `=` split
/// would lose.
fn parse_engine_conditions(
    block: &str,
    localization: &HashMap<String, String>,
) -> (Vec<AchievementCondition>, Option<String>) {
    match crate::conditions::parse_script(block) {
        Ok(nodes) => {
            let mut conditions = Vec::new();
            flatten_condition_nodes(&nodes, 0, false, &mut conditions, localization);
            (conditions, Some(describe_condition_nodes(&nodes)))
        }
        Err(error) => (
            Vec::new(),
            Some(format!("条件解析失败：{error} / Could not parse conditions")),
        ),
    }
}

/// Describe the condition tree the way the game packs it. CK3 uses
/// `custom_description = { text = ... and = { ... } }`; passing that outer
/// wrapper to the shared engine would hide every nested rule behind one
/// "cannot determine" line. Unwrap those metadata wrappers, drop their
/// `text`/`tooltip` metadata, then describe the real conditions. Unknown
/// leaves still come through as unknown; nothing is guessed.
fn describe_condition_nodes(nodes: &[crate::conditions::Node]) -> String {
    use crate::conditions::Node;
    fn collect(nodes: &[Node], output: &mut Vec<Node>) {
        for node in nodes {
            match node {
                Node::Key { name, values, .. } => {
                    let lower = name.to_ascii_lowercase();
                    if matches!(
                        lower.as_str(),
                        "custom_description" | "custom_tooltip" | "custom_trigger_tooltip"
                    ) {
                        collect(values, output);
                    } else if !matches!(lower.as_str(), "text" | "tooltip") {
                        output.push(node.clone());
                    }
                }
                Node::Atom(_) => output.push(node.clone()),
            }
        }
    }
    let mut display = Vec::new();
    collect(nodes, &mut display);
    if display.is_empty() {
        crate::conditions::describe(nodes)
    } else {
        crate::conditions::describe(&display)
    }
}

fn flatten_condition_nodes(
    nodes: &[crate::conditions::Node],
    depth: usize,
    negated: bool,
    output: &mut Vec<AchievementCondition>,
    localization: &HashMap<String, String>,
) {
    use crate::conditions::Node;
    for node in nodes {
        match node {
            Node::Atom(text) => output.push(AchievementCondition {
                key: text.clone(),
                value: None,
                depth,
                negated,
                group: false,
                display: None,
            }),
            Node::Key {
                name,
                operator,
                values,
                ..
            } => {
                let atoms: Vec<String> = values
                    .iter()
                    .filter_map(|value| match value {
                        Node::Atom(text) => Some(text.clone()),
                        Node::Key { .. } => None,
                    })
                    .collect();
                let joined = atoms.join(" ");
                let group = values
                    .iter()
                    .any(|value| matches!(value, Node::Key { .. }));
                let value = if joined.is_empty() {
                    None
                } else {
                    Some(match operator.as_deref() {
                        Some(operator) => format!("{operator} {joined}"),
                        None => joined.clone(),
                    })
                };
                let display = if group {
                    None
                } else {
                    localize_condition_leaf(
                        name,
                        operator.as_deref(),
                        &joined,
                        negated,
                        localization,
                    )
                };
                output.push(AchievementCondition {
                    key: name.clone(),
                    value,
                    depth,
                    negated,
                    group,
                    display,
                });
                let child_negated = negated
                    || matches!(name.to_ascii_lowercase().as_str(), "not" | "none");
                flatten_condition_nodes(
                    values,
                    depth + 1,
                    child_negated,
                    output,
                    localization,
                );
            }
        }
    }
}

/// Turn one leaf trigger into a natural-language sentence only when the
/// installed game explicitly localizes it. An absent mapping stays `None`
/// so the raw trigger remains the fallback instead of guessed prose.
fn localize_condition_leaf(
    key: &str,
    operator: Option<&str>,
    raw_value: &str,
    negated: bool,
    localization: &HashMap<String, String>,
) -> Option<String> {
    let key_lower = key.to_ascii_lowercase();
    if matches!(
        key_lower.as_str(),
        "text"
            | "tooltip"
            | "custom_description"
            | "custom_tooltip"
            | "custom_trigger_tooltip"
            | "exists"
    ) {
        return None;
    }
    let value = raw_value.trim().trim_matches('"').trim_matches('\'').trim();
    if value.is_empty() {
        return None;
    }
    let arg = if matches!(value.to_ascii_lowercase().as_str(), "yes" | "no" | "1") {
        String::new()
    } else {
        value.to_string()
    };
    // A negated leaf uses the game's dedicated negative wording. Without one
    // it falls back to the raw trigger instead of dropping the negation.
    let hint_name = if negated {
        format!("trigger_not::{key_lower}")
    } else {
        format!("trigger::{key_lower}")
    };
    let (template_key, from_hint) = if let Some(target) = loc_lookup(localization, &hint_name) {
        (target.trim().to_ascii_lowercase(), true)
    } else if !negated && loc_lookup(localization, &key_lower).is_some() {
        (key_lower.clone(), false)
    } else {
        return None;
    };
    let raw_template = loc_lookup(localization, &template_key)?;
    let template = if from_hint {
        // trigger_localization target strings are localization keys, not
        // display text. A direct value may still be a literal alias.
        loc_lookup(localization, raw_template.trim()).unwrap_or(raw_template)
    } else {
        raw_template
    };
    if template.trim().is_empty() || template.trim_start().starts_with(&format!("{key_lower} ")) {
        return None;
    }
    let rendered = fill_condition_placeholders(
        template,
        &arg,
        operator,
        &key_lower,
        localization,
    )?;
    let rendered = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
    if rendered.is_empty() {
        return None;
    }
    if negated && !from_hint {
        return None;
    }
    Some(rendered)
}

/// Fill the placeholder vocabulary used by CK3 condition descriptions. If a
/// placeholder cannot be resolved from the game's own text or the leaf
/// value, the whole sentence is withheld rather than showing a half sentence.
fn fill_condition_placeholders(
    template: &str,
    value: &str,
    operator: Option<&str>,
    key: &str,
    localization: &HashMap<String, String>,
) -> Option<String> {
    if !template.contains('$') && !template.contains('[') {
        return Some(template.to_string());
    }
    let chars: Vec<char> = template.chars().collect();
    let mut output = String::with_capacity(template.len());
    let mut index = 0usize;
    while index < chars.len() {
        match chars[index] {
            '$' => {
                let mut end = index + 1;
                while end < chars.len() && chars[end] != '$' && chars[end] != '\n' {
                    end += 1;
                }
                if end >= chars.len() || chars[end] != '$' {
                    return None;
                }
                let token: String = chars[index + 1..end].iter().collect();
                output.push_str(&resolve_condition_placeholder(
                    token.trim(),
                    value,
                    operator,
                    key,
                    localization,
                )?);
                index = end + 1;
            }
            '[' => {
                let mut end = index + 1;
                while end < chars.len() && chars[end] != ']' {
                    end += 1;
                }
                if end >= chars.len() {
                    return None;
                }
                let content: String = chars[index + 1..end].iter().collect();
                let base = content
                    .split('|')
                    .next()
                    .unwrap_or(&content)
                    .rsplit('.')
                    .next()
                    .unwrap_or(&content)
                    .trim()
                    .to_ascii_lowercase();
                let noun = loc_lookup(localization, &format!("game_concept_{base}"))
                    .or_else(|| loc_lookup(localization, &base))?;
                output.push_str(noun);
                index = end + 1;
            }
            other => {
                output.push(other);
                index += 1;
            }
        }
    }
    if output.contains('$') || output.contains('[') || output.contains(']') {
        return None;
    }
    Some(output)
}

fn resolve_condition_placeholder(
    token: &str,
    value: &str,
    operator: Option<&str>,
    key: &str,
    localization: &HashMap<String, String>,
) -> Option<String> {
    let base = token
        .split('|')
        .next()
        .unwrap_or(token)
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "num" => Some(if value.is_empty() { "1" } else { value }.to_string()),
        "value" => Some(if value.is_empty() { "yes" } else { value }.to_string()),
        "comparator" => Some(match operator {
            Some(">=") => "at least",
            Some("<=") => "at most",
            Some(">") => "more than",
            Some("<") => "less than",
            Some("!=") => "not",
            _ => "",
        }.to_string()),
        "flag" => Some(super::localization_refs::humanize_identifier(value)),
        _ => {
            if let Some(found) = loc_lookup(localization, &base) {
                if !found.contains('$') && !found.contains('[') {
                    return Some(found.to_string());
                }
            }
            let prefixed = format!("{key}_{base}");
            loc_lookup(localization, &prefixed)
                .filter(|text| !text.contains('$') && !text.contains('['))
                .map(str::to_string)
        }
    }
}

/// `text = KEY` values used by `custom_description` trigger blocks.
fn custom_description_text_keys(script: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for raw in script.lines() {
        let line = strip_line_comment(raw).trim();
        let Some(equals) = line.find('=') else {
            continue;
        };
        if !line[..equals].trim().eq_ignore_ascii_case("text") {
            continue;
        }
        let value = line[equals + 1..].trim().trim_matches('"');
        if !value.is_empty()
            && !value.starts_with('{')
            && !keys.iter().any(|key: &String| key.as_str() == value)
        {
            keys.push(value.to_string());
        }
    }
    keys
}
