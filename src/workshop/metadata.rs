//! Parsing helpers for local Workshop metadata and Steam's appworkshop ACF.

use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ParsedMetadata {
    pub title: Option<String>,
    pub version: Option<String>,
    pub supported_version: Option<String>,
    pub description: Option<String>,
    pub creator: Option<String>,
    pub picture: Option<String>,
    pub preview_url: String,
    pub tags: Vec<String>,
    pub dependency_ids: Vec<String>,
    pub views: Option<u64>,
    pub subscriptions: Option<u64>,
    pub favorited: Option<u64>,
    pub vote_score: Option<i64>,
    pub created: Option<u64>,
    pub updated: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ParsedDescriptor {
    pub name: Option<String>,
    pub version: Option<String>,
    pub supported_version: Option<String>,
    pub picture: Option<String>,
    pub tags: Vec<String>,
    pub remote_file_id: Option<String>,
    pub path: Option<String>,
    pub dependencies: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct InstalledWorkshopInfo {
    pub time_updated: u64,
    pub size: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WorkshopAcfState {
    pub installed: BTreeMap<String, InstalledWorkshopInfo>,
    pub details_updated: BTreeMap<String, u64>,
    pub details_subscribed_by: BTreeMap<String, String>,
}

impl WorkshopAcfState {
    pub fn needs_update(&self, id: &str) -> bool {
        match (
            self.installed.get(id).map(|item| item.time_updated),
            self.details_updated.get(id).copied(),
        ) {
            (Some(installed), Some(details)) => details > installed && installed > 0,
            _ => false,
        }
    }
}

pub(crate) fn parse_metadata_json(text: &str) -> Option<ParsedMetadata> {
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let root: Value = serde_json::from_str(stripped).ok()?;
    let object = root.as_object()?;
    let mut parsed = ParsedMetadata::default();
    parsed.title = string_field(object, &["name", "title"]);
    parsed.version = string_field(object, &["version"]);
    parsed.supported_version =
        string_field(object, &["supported_game_version", "supported_version"]);
    parsed.description = string_field(object, &["short_description", "description"]);
    parsed.creator = string_field(object, &["creator", "author"]);
    parsed.picture = string_field(object, &["picture", "thumbnail"]);
    parsed.preview_url =
        string_field(object, &["preview_url", "thumbnail_url", "cover_url"]).unwrap_or_default();
    parsed.tags = tag_list(object.get("tags"));
    parsed.dependency_ids = metadata_dependencies(&root);
    parsed.views = u64_field(object, &["views"]);
    parsed.subscriptions = u64_field(object, &["subscriptions", "subscription_count"]);
    parsed.favorited = u64_field(object, &["favorited", "favorites"]);
    parsed.vote_score = i64_field(object, "vote_score");
    parsed.created = u64_field(object, &["created", "time_created"]);
    parsed.updated = u64_field(object, &["updated", "time_updated", "timeupdated"]);
    Some(parsed)
}

fn string_field(object: &serde_json::Map<String, Value>, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| {
        object
            .get(*name)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    })
}

fn u64_field(object: &serde_json::Map<String, Value>, names: &[&str]) -> Option<u64> {
    names.iter().find_map(|name| match object.get(*name)? {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    })
}

fn i64_field(object: &serde_json::Map<String, Value>, name: &str) -> Option<i64> {
    match object.get(name)? {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|value| value.round() as i64)),
        Value::String(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn tag_list(value: Option<&Value>) -> Vec<String> {
    let mut tags = Vec::new();
    match value {
        Some(Value::Array(items)) => {
            for item in items {
                match item {
                    Value::String(text) => push_unique(&mut tags, text),
                    Value::Object(object) => {
                        if let Some(text) = object
                            .get("tag")
                            .or_else(|| object.get("display_name"))
                            .or_else(|| object.get("name"))
                            .and_then(Value::as_str)
                        {
                            push_unique(&mut tags, text);
                        }
                    }
                    _ => {}
                }
            }
        }
        Some(Value::String(text)) => {
            for item in text.split(',') {
                push_unique(&mut tags, item);
            }
        }
        _ => {}
    }
    tags
}

fn metadata_dependencies(root: &Value) -> Vec<String> {
    let mut result = Vec::new();
    if let Some(relationships) = root.get("relationships").and_then(Value::as_array) {
        for relationship in relationships {
            let Some(object) = relationship.as_object() else {
                continue;
            };
            let relation_type = object
                .get("rel_type")
                .or_else(|| object.get("relation"))
                .or_else(|| object.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("dependency");
            if !relation_type.eq_ignore_ascii_case("dependency") {
                continue;
            }
            if let Some(target) = object
                .get("id")
                .or_else(|| object.get("steam_id"))
                .or_else(|| object.get("workshop_id"))
                .and_then(value_to_id)
            {
                push_unique(&mut result, &target);
            }
        }
    }
    if let Some(dependencies) = root.get("dependency_ids").and_then(Value::as_array) {
        for dependency in dependencies {
            if let Some(target) = value_to_id(dependency) {
                push_unique(&mut result, &target);
            }
        }
    }
    result
}

fn value_to_id(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Number(number) => number.as_u64().map(|id| id.to_string()),
        _ => None,
    }
}

pub(crate) fn parse_descriptor_text(text: &str) -> ParsedDescriptor {
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let tokens = match tokenize(stripped) {
        Ok(tokens) => tokens,
        Err(_) => return ParsedDescriptor::default(),
    };
    let mut descriptor = ParsedDescriptor::default();
    let mut position = 0usize;
    while position < tokens.len() {
        let key = match &tokens[position] {
            Token::Text(text) => text.clone(),
            _ => {
                position += 1;
                continue;
            }
        };
        position += 1;
        if matches!(tokens.get(position), Some(Token::Equals)) {
            position += 1;
        }
        let Some(value) = tokens.get(position) else {
            break;
        };
        let lowered = key.to_ascii_lowercase();
        match value {
            Token::Open => {
                position += 1;
                let start = position;
                let mut depth = 1usize;
                while position < tokens.len() && depth > 0 {
                    match &tokens[position] {
                        Token::Open => depth += 1,
                        Token::Close => depth -= 1,
                        _ => {}
                    }
                    position += 1;
                }
                let end = position.saturating_sub(1);
                let inner = &tokens[start.min(end)..end.min(tokens.len())];
                if lowered == "tags" {
                    for token in inner {
                        if let Token::Text(text) = token {
                            if text != "=" {
                                push_unique(&mut descriptor.tags, text);
                            }
                        }
                    }
                } else if lowered == "dependencies" {
                    descriptor.dependencies =
                        dependencies_from_tokens(inner, &mut descriptor.dependencies);
                }
            }
            Token::Text(value) => {
                position += 1;
                match lowered.as_str() {
                    "name" => descriptor.name = nonempty(value),
                    "version" => descriptor.version = nonempty(value),
                    "supported_version" => descriptor.supported_version = nonempty(value),
                    "picture" | "thumbnail" => descriptor.picture = nonempty(value),
                    "remote_file_id" => descriptor.remote_file_id = nonempty(value),
                    "path" => descriptor.path = nonempty(value),
                    _ => {}
                }
            }
            Token::Close | Token::Equals => position += 1,
        }
    }
    descriptor
}

fn dependencies_from_tokens(inner: &[Token], seed: &mut Vec<String>) -> Vec<String> {
    let mut dependency_ids = seed.clone();
    let mut index = 0usize;
    while index < inner.len() {
        let Token::Text(text) = &inner[index] else {
            index += 1;
            continue;
        };
        if text != "workshop_item_id" && text.contains("workshop_item_id") {
            if let Some((_, tail)) = text.split_once("workshop_item_id") {
                let tail = tail.trim_start_matches([' ', '\t', '=']);
                let digits: String = tail.chars().take_while(|ch| ch.is_ascii_digit()).collect();
                if !digits.is_empty() {
                    push_unique(&mut dependency_ids, &digits);
                }
            }
            index += 1;
            continue;
        }
        if text == "workshop_item_id" {
            index += 1;
            if matches!(inner.get(index), Some(Token::Equals)) {
                index += 1;
            }
            if let Some(Token::Text(value)) = inner.get(index) {
                let digits: String = value.chars().filter(|ch| ch.is_ascii_digit()).collect();
                if !digits.is_empty() {
                    push_unique(&mut dependency_ids, &digits);
                }
            }
        }
        index += 1;
    }
    dependency_ids
}

/// Extract Workshop item ids from a descriptor `dependencies = { ... }` block.
///
/// Supports both quoted (`"workshop_item_id = 123"`) and multiline unquoted
/// forms, ignores ids outside the block, preserves first-seen order, dedupes,
/// and rejects non-numeric noise.
pub fn parse_dependency_ids(text: &str) -> Vec<String> {
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lower = stripped.to_ascii_lowercase();
    let mut ids = Vec::new();
    let mut search_from = 0usize;
    while let Some(relative) = lower[search_from..].find("dependencies") {
        let key_start = search_from + relative;
        let mut cursor = key_start + "dependencies".len();
        let bytes = stripped.as_bytes();
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'=' {
            search_from = cursor;
            continue;
        }
        cursor += 1;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'{' {
            search_from = cursor;
            continue;
        }
        cursor += 1;
        let block_start = cursor;
        let mut depth = 1usize;
        let mut in_quote = false;
        let mut escaped = false;
        let chars: Vec<(usize, char)> = stripped[block_start..].char_indices().collect();
        let mut block_end = stripped.len();
        for (offset, ch) in chars {
            if in_quote {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_quote = false;
                }
                continue;
            }
            match ch {
                '"' => in_quote = true,
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        block_end = block_start + offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        let block = if block_end >= block_start {
            &stripped[block_start..block_end]
        } else {
            ""
        };
        for id in dependency_ids_in_block(block) {
            push_unique(&mut ids, &id);
        }
        search_from = block_end.saturating_add(1).min(stripped.len().max(1));
        if search_from >= stripped.len() {
            break;
        }
    }
    ids
}

fn dependency_ids_in_block(block: &str) -> Vec<String> {
    let normalized: String = block
        .chars()
        .filter(|ch| *ch != '"' && *ch != '\'' && *ch != '\\')
        .collect();
    let lower = normalized.to_ascii_lowercase();
    let mut ids = Vec::new();
    let mut search_from = 0usize;
    while let Some(relative) = lower[search_from..].find("workshop_item_id") {
        let mut cursor = search_from + relative + "workshop_item_id".len();
        let bytes = normalized.as_bytes();
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor < bytes.len() && bytes[cursor] == b'=' {
            cursor += 1;
        }
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let start = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        let digits = &normalized[start..cursor];
        if !digits.is_empty() {
            push_unique(&mut ids, digits);
        }
        search_from = cursor.max(search_from + relative + 1);
    }
    ids
}

pub(crate) fn parse_appworkshop(text: &str) -> WorkshopAcfState {
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let tokens = match tokenize(stripped) {
        Ok(tokens) => tokens,
        Err(_) => return WorkshopAcfState::default(),
    };
    let mut tree = Vec::new();
    let mut position = 0usize;
    let _ = parse_pairs(&tokens, &mut position, false, &mut tree);
    let root = find_object(&tree, "AppWorkshop").unwrap_or(&tree);
    let mut state = WorkshopAcfState::default();
    if let Some(installed) = find_object(root, "WorkshopItemsInstalled") {
        for (id, children) in installed {
            if id.chars().all(|ch| ch.is_ascii_digit()) {
                if let Some(info) = children_object(children) {
                    state.installed.insert(
                        id.clone(),
                        InstalledWorkshopInfo {
                            time_updated: find_string(info, "timeupdated")
                                .and_then(|text| text.parse().ok())
                                .unwrap_or(0),
                            size: find_string(info, "size")
                                .and_then(|text| text.parse().ok())
                                .unwrap_or(0),
                        },
                    );
                }
            }
        }
    }
    if let Some(details) = find_object(root, "WorkshopItemDetails") {
        for (id, children) in details {
            if id.chars().all(|ch| ch.is_ascii_digit()) {
                if let Some(info) = children_object(children) {
                    if let Some(updated) =
                        find_string(info, "timeupdated").and_then(|text| text.parse::<u64>().ok())
                    {
                        state.details_updated.insert(id.clone(), updated);
                    }
                    if let Some(subscriber) = find_string(info, "subscribedby") {
                        state
                            .details_subscribed_by
                            .insert(id.clone(), subscriber.to_string());
                    }
                }
            }
        }
    }
    state
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Text(String),
    Equals,
    Open,
    Close,
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() {
            index += 1;
            continue;
        }
        if ch == '/' && index + 1 < chars.len() && chars[index + 1] == '/' {
            index += 2;
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        if ch == '#' {
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        match ch {
            '{' => {
                tokens.push(Token::Open);
                index += 1;
            }
            '}' => {
                tokens.push(Token::Close);
                index += 1;
            }
            '=' => {
                tokens.push(Token::Equals);
                index += 1;
            }
            '"' => {
                index += 1;
                let mut value = String::new();
                let mut closed = false;
                while index < chars.len() {
                    let current = chars[index];
                    if current == '\\' && index + 1 < chars.len() {
                        let next = chars[index + 1];
                        value.push(match next {
                            'n' => '\n',
                            't' => '\t',
                            other => other,
                        });
                        index += 2;
                        continue;
                    }
                    if current == '"' {
                        index += 1;
                        closed = true;
                        break;
                    }
                    value.push(current);
                    index += 1;
                }
                if !closed {
                    return Err("unterminated quoted string".to_string());
                }
                tokens.push(Token::Text(value));
            }
            _ => {
                let start = index;
                while index < chars.len()
                    && !chars[index].is_whitespace()
                    && !matches!(chars[index], '{' | '}' | '=' | '"' | '#')
                {
                    index += 1;
                }
                if index == start {
                    index += 1;
                } else {
                    tokens.push(Token::Text(chars[start..index].iter().collect()));
                }
            }
        }
    }
    Ok(tokens)
}

type Pairs = Vec<(String, Node)>;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Node {
    Text(String),
    Object(Pairs),
}

fn parse_pairs(
    tokens: &[Token],
    position: &mut usize,
    expect_close: bool,
    out: &mut Pairs,
) -> Result<(), String> {
    while *position < tokens.len() {
        match &tokens[*position] {
            Token::Close => {
                if !expect_close {
                    return Err("unexpected closing brace".to_string());
                }
                *position += 1;
                return Ok(());
            }
            Token::Open | Token::Equals => {
                *position += 1;
            }
            Token::Text(key) => {
                let key = key.clone();
                *position += 1;
                if matches!(tokens.get(*position), Some(Token::Equals)) {
                    *position += 1;
                }
                match tokens.get(*position) {
                    Some(Token::Open) => {
                        *position += 1;
                        let mut children = Vec::new();
                        parse_pairs(tokens, position, true, &mut children)?;
                        out.push((key, Node::Object(children)));
                    }
                    Some(Token::Text(value)) => {
                        *position += 1;
                        out.push((key, Node::Text(value.clone())));
                    }
                    _ => return Err("missing value".to_string()),
                }
            }
        }
    }
    if expect_close {
        Err("unterminated object".to_string())
    } else {
        Ok(())
    }
}

fn find_object<'a>(pairs: &'a Pairs, key: &str) -> Option<&'a Pairs> {
    pairs.iter().find_map(|(candidate, node)| match node {
        Node::Object(children) if candidate.eq_ignore_ascii_case(key) => Some(children),
        _ => None,
    })
}

fn find_string<'a>(pairs: &'a Pairs, key: &str) -> Option<&'a str> {
    pairs.iter().find_map(|(candidate, node)| match node {
        Node::Text(text) if candidate.eq_ignore_ascii_case(key) => Some(text.as_str()),
        _ => None,
    })
}

fn children_object(node: &Node) -> Option<&Pairs> {
    match node {
        Node::Object(children) => Some(children),
        Node::Text(_) => None,
    }
}

fn nonempty(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn push_unique(values: &mut Vec<String>, value: &str) {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return;
    }
    if !values
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(trimmed))
    {
        values.push(trimmed.to_string());
    }
}
