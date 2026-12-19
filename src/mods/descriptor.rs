//! Paradox `.mod` / `descriptor.mod` text parser.

use std::collections::BTreeMap;

#[derive(Clone, Debug, Default)]
pub struct DescriptorData {
    pub name: Option<String>,
    pub version: Option<String>,
    pub supported_version: Option<String>,
    pub path: Option<String>,
    pub archive: Option<String>,
    pub remote_file_id: Option<String>,
    pub picture: Option<String>,
    pub tags: Vec<String>,
    pub dependencies: Vec<String>,
    pub replace_paths: Vec<String>,
    pub description: Option<String>,
    pub raw_fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    String(String),
    Word(String),
    Open,
    Close,
    Equals,
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let characters: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < characters.len() {
        let ch = characters[index];
        if ch.is_whitespace() {
            index += 1;
        } else if ch == '#' {
            while index < characters.len() && characters[index] != '\n' {
                index += 1;
            }
        } else if ch == '{' {
            tokens.push(Token::Open);
            index += 1;
        } else if ch == '}' {
            tokens.push(Token::Close);
            index += 1;
        } else if ch == '=' {
            tokens.push(Token::Equals);
            index += 1;
        } else if ch == '"' {
            index += 1;
            let mut value = String::new();
            let mut closed = false;
            while index < characters.len() {
                match characters[index] {
                    '\\' if index + 1 < characters.len() => {
                        let escaped = characters[index + 1];
                        value.push(match escaped {
                            'n' => '\n',
                            't' => '\t',
                            'r' => '\r',
                            other => other,
                        });
                        index += 2;
                    }
                    '"' => {
                        index += 1;
                        closed = true;
                        break;
                    }
                    other => {
                        value.push(other);
                        index += 1;
                    }
                }
            }
            if !closed {
                return Err("字符串没有结束引号".to_string());
            }
            tokens.push(Token::String(value));
        } else {
            let start = index;
            while index < characters.len() {
                let current = characters[index];
                if current.is_whitespace() || matches!(current, '{' | '}' | '=' | '"' | '#') {
                    break;
                }
                index += 1;
            }
            if index == start {
                index += 1;
                continue;
            }
            tokens.push(Token::Word(characters[start..index].iter().collect()));
        }
    }
    Ok(tokens)
}

fn token_text(token: Token) -> String {
    match token {
        Token::String(value) | Token::Word(value) => value,
        Token::Open => "{".to_string(),
        Token::Close => "}".to_string(),
        Token::Equals => "=".to_string(),
    }
}

fn collect_block(tokens: &[Token], start: usize) -> Result<(Vec<String>, usize), String> {
    let mut values = Vec::new();
    let mut depth = 1usize;
    let mut index = start;
    while index < tokens.len() {
        match &tokens[index] {
            Token::Open => depth += 1,
            Token::Close => {
                depth -= 1;
                if depth == 0 {
                    return Ok((values, index + 1));
                }
            }
            Token::String(value) | Token::Word(value) if depth == 1 => {
                values.push(value.clone());
            }
            _ => {}
        }
        index += 1;
    }
    Err("块缺少结束 }".to_string())
}

pub fn parse(text: &str) -> Result<DescriptorData, String> {
    let tokens = tokenize(text)?;
    let mut data = DescriptorData::default();
    let mut index = 0usize;
    while index < tokens.len() {
        let key = match &tokens[index] {
            Token::String(value) | Token::Word(value) => value.clone(),
            Token::Close => {
                index += 1;
                continue;
            }
            other => {
                return Err(format!("意外的标记 {}", token_text(other.clone())));
            }
        };
        let key_lower = key.to_ascii_lowercase();
        index += 1;
        if index >= tokens.len() || tokens[index] != Token::Equals {
            continue;
        }
        index += 1;
        if index >= tokens.len() {
            return Err(format!("{key} 缺少值"));
        }
        if tokens[index] == Token::Open {
            let (values, next) = collect_block(&tokens, index + 1)?;
            index = next;
            match key_lower.as_str() {
                "tags" => data.tags = values,
                "dependencies" => data.dependencies = values,
                "replace_path" => data.replace_paths.extend(values),
                _ => {
                    data.raw_fields.insert(key_lower, values.join(" "));
                }
            }
            continue;
        }
        if tokens[index] == Token::Close {
            return Err(format!("{key} 缺少值"));
        }
        let value = token_text(tokens[index].clone());
        index += 1;
        data.raw_fields.insert(key_lower.clone(), value.clone());
        match key_lower.as_str() {
            "name" => data.name = Some(value),
            "version" => data.version = Some(value),
            "supported_version" => data.supported_version = Some(value),
            "path" => data.path = Some(value),
            "archive" => data.archive = Some(value),
            "remote_file_id" | "steamid" => data.remote_file_id = Some(value),
            "picture" | "thumbnail" => data.picture = Some(value),
            "description" | "short_description" => data.description = Some(value),
            "replace_path" => data.replace_paths.push(value),
            _ => {}
        }
    }
    Ok(data)
}
