//! Minimal Paradox-script descriptor reader.

use std::fs;
use std::io;
use std::path::Path;

/// Extract `name = "…"` from a `.mod` descriptor, with a single pass that
/// ignores `#` comments and supports `\"` escapes inside quoted values.
pub fn display_name(path: &Path) -> Result<String, String> {
    let raw = fs::read(path).map_err(|error| io_message(&error))?;
    let bytes = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&raw);
    let text = std::str::from_utf8(bytes).map_err(|_| "不是有效的 UTF-8 文本".to_string())?;
    parse_name(text)
}

fn io_message(error: &io::Error) -> String {
    error.to_string()
}

pub fn parse_name(text: &str) -> Result<String, String> {
    let characters: Vec<char> = text.chars().collect();
    let mut index = 0usize;
    while index < characters.len() {
        match characters[index] {
            '#' => {
                while index < characters.len() && characters[index] != '\n' {
                    index += 1;
                }
            }
            '=' => {
                let mut key_end = index;
                while key_end > 0 && characters[key_end - 1].is_whitespace() {
                    key_end -= 1;
                }
                let before: String = characters[..key_end]
                    .iter()
                    .rev()
                    .take_while(|ch| ch.is_alphanumeric() || **ch == '_')
                    .copied()
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                if before == "name" {
                    index += 1;
                    while index < characters.len() && characters[index].is_whitespace() {
                        index += 1;
                    }
                    if index >= characters.len() || characters[index] != '"' {
                        return Err("name 字段缺少引号字符串".to_string());
                    }
                    index += 1;
                    let mut value = String::new();
                    while index < characters.len() {
                        let ch = characters[index];
                        if ch == '\\' && index + 1 < characters.len() {
                            match characters[index + 1] {
                                'n' => value.push('\n'),
                                't' => value.push('\t'),
                                other => value.push(other),
                            }
                            index += 2;
                            continue;
                        }
                        if ch == '"' {
                            if value.trim().is_empty() {
                                return Err("name 字段为空".to_string());
                            }
                            return Ok(value);
                        }
                        value.push(ch);
                        index += 1;
                    }
                    return Err("name 字符串没有结束引号".to_string());
                }
                index += 1;
            }
            other => {
                if other == '"' {
                    index += 1;
                    while index < characters.len() {
                        if characters[index] == '\\' {
                            index += 2;
                        } else if characters[index] == '"' {
                            index += 1;
                            break;
                        } else {
                            index += 1;
                        }
                    }
                } else {
                    index += 1;
                }
            }
        }
    }
    Err("未找到 name 字段".to_string())
}

#[cfg(test)]
mod tests {
    use super::parse_name;

    #[test]
    fn reads_name_with_comments() {
        let text = "# comment with name=\"wrong\"\nname = \"测试 Mod\" # trailing\n";
        assert_eq!(parse_name(text).unwrap(), "测试 Mod");
    }

    #[test]
    fn reads_escaped_quote() {
        assert_eq!(parse_name("name=\"a \\\" quote\"").unwrap(), "a \" quote");
    }

    #[test]
    fn missing_name_is_error() {
        assert!(parse_name("version=\"1\"\npath=\"mod/x\"").is_err());
    }
}
