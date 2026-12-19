//! User-defined themes and the id-based current selection.
//!
//! A theme is a named set of semantic color tokens. Only the selection id is
//! persisted, so deleting the selected theme (or finding a corrupt row) falls
//! back to the built-in theme instead of rendering half a palette.

use super::super::error::StoreError;
use super::super::{now_ms, Store};
use crate::contracts::AppResult;
use rusqlite::{params, OptionalExtension};
use std::collections::BTreeMap;

/// Whether a theme was designed on a dark or light base.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

impl ThemeMode {
    /// Parse the persisted value; unknown values fall back to `Dark`.
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "light" => Self::Light,
            _ => Self::Dark,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
}

/// One user-created theme.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CustomTheme {
    /// Stable id; empty before the first save.
    pub id: String,
    pub name: String,
    pub mode: ThemeMode,
    /// Semantic token name -> hex color (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`).
    pub colors: BTreeMap<String, String>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl CustomTheme {
    pub fn new(
        name: &str,
        mode: ThemeMode,
        colors: BTreeMap<String, String>,
    ) -> Self {
        Self {
            name: name.to_string(),
            mode,
            colors,
            ..Default::default()
        }
    }

    /// Trim the name and normalize every token name and color.
    ///
    /// Returns a user-facing message when the theme is unusable.
    pub fn normalized(mut self) -> Result<Self, String> {
        self.name = self.name.trim().to_string();
        if self.name.is_empty() {
            return Err("主题名称不能为空".to_string());
        }
        if self.name.chars().count() > 120 {
            return Err("主题名称过长（最多 120 个字符）".to_string());
        }
        if !self.id.is_empty() && !valid_id(&self.id) {
            return Err(format!("主题 id 无效: {}", self.id));
        }
        let mut colors = BTreeMap::new();
        for (token, color) in &self.colors {
            let token = normalize_token(token)?;
            let color = normalize_color(color)?;
            colors.insert(token, color);
        }
        self.colors = colors;
        Ok(self)
    }

    /// One color by token name.
    pub fn color(&self, token: &str) -> Option<&str> {
        self.colors.get(token).map(String::as_str)
    }
}

/// Validate and canonicalize a color.
///
/// Accepted: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa` (case-insensitive).
/// Everything else is rejected; the returned value is lowercase.
pub fn normalize_color(value: &str) -> Result<String, String> {
    let text = value.trim();
    let hex = text
        .strip_prefix('#')
        .ok_or_else(|| format!("颜色必须是 #hex 格式: {text}"))?;
    if !matches!(hex.len(), 3 | 4 | 6 | 8) {
        return Err(format!("颜色位数无效（需 3/4/6/8 位）: {text}"));
    }
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("颜色含非十六进制字符: {text}"));
    }
    Ok(format!("#{}", hex.to_ascii_lowercase()))
}

/// Validate and canonicalize a token name (lowercase, `[a-z0-9_-]`, max 64).
pub fn normalize_token(name: &str) -> Result<String, String> {
    let token = name.trim().to_ascii_lowercase();
    if token.is_empty() {
        return Err("颜色 token 名不能为空".to_string());
    }
    if token.len() > 64 {
        return Err(format!("颜色 token 名过长: {token}"));
    }
    if !token
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(format!("颜色 token 名含非法字符: {token}"));
    }
    Ok(token)
}

/// Custom theme persistence.
#[derive(Clone)]
pub struct ThemeRepo {
    store: Store,
}

impl ThemeRepo {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }

    /// Every readable theme, by name. Rows with unreadable color JSON are
    /// skipped so one corrupt theme cannot break the page.
    pub fn list(&self) -> AppResult<Vec<CustomTheme>> {
        self.store.read(|connection| {
            let mut statement = connection.prepare(
                "SELECT theme_id, name, mode, colors_json, created_at, updated_at
                 FROM custom_themes ORDER BY name COLLATE NOCASE, theme_id",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            })?;
            let mut themes = Vec::new();
            for row in rows {
                let (id, name, mode, colors, created_at, updated_at) = row?;
                if let Some(theme) = decode_theme(&id, &name, &mode, &colors, created_at, updated_at)
                {
                    themes.push(theme);
                }
            }
            Ok(themes)
        })
    }

    /// One theme; `None` when it is missing or its colors cannot be read.
    pub fn get(&self, id: &str) -> AppResult<Option<CustomTheme>> {
        let id = id.to_string();
        self.store.read(move |connection| {
            let row = connection
                .query_row(
                    "SELECT theme_id, name, mode, colors_json, created_at, updated_at
                     FROM custom_themes WHERE theme_id = ?1",
                    params![id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, i64>(4)?,
                            row.get::<_, i64>(5)?,
                        ))
                    },
                )
                .optional()?;
            Ok(row.and_then(|(id, name, mode, colors, created_at, updated_at)| {
                decode_theme(&id, &name, &mode, &colors, created_at, updated_at)
            }))
        })
    }

    /// Insert or replace a theme and return the stored copy.
    ///
    /// An empty id gets a generated one; `created_at` is kept on update.
    pub fn upsert(&self, theme: &CustomTheme) -> AppResult<CustomTheme> {
        let theme = theme
            .clone()
            .normalized()
            .map_err(|message| StoreError::Invalid(message).into_app())?;
        let now = now_ms();
        let id = if theme.id.is_empty() {
            new_theme_id()
        } else {
            theme.id.clone()
        };
        let colors_json =
            serde_json::to_string(&theme.colors).map_err(|error| StoreError::Json(error).into_app())?;
        self.store.write_tx(move |transaction| {
            let created_at: Option<i64> = transaction
                .query_row(
                    "SELECT created_at FROM custom_themes WHERE theme_id = ?1",
                    params![id],
                    |row| row.get(0),
                )
                .optional()?;
            let created_at = created_at.unwrap_or(now);
            transaction.execute(
                "INSERT INTO custom_themes
                    (theme_id, name, mode, colors_json, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(theme_id) DO UPDATE SET
                    name = excluded.name,
                    mode = excluded.mode,
                    colors_json = excluded.colors_json,
                    updated_at = excluded.updated_at",
                params![
                    id,
                    theme.name,
                    theme.mode.key(),
                    colors_json,
                    created_at,
                    now
                ],
            )?;
            Ok(CustomTheme {
                id,
                name: theme.name,
                mode: theme.mode,
                colors: theme.colors,
                created_at,
                updated_at: now,
            })
        })
    }

    /// Create a theme with a generated id.
    pub fn create(
        &self,
        name: &str,
        mode: ThemeMode,
        colors: BTreeMap<String, String>,
    ) -> AppResult<CustomTheme> {
        self.upsert(&CustomTheme::new(name, mode, colors))
    }

    /// Delete a theme. If it was selected, the selection is cleared in the
    /// same transaction so the UI falls back to the built-in theme.
    pub fn delete(&self, id: &str) -> AppResult<bool> {
        let id = id.to_string();
        self.store.write_tx(move |transaction| {
            let removed = transaction.execute(
                "DELETE FROM custom_themes WHERE theme_id = ?1",
                params![id],
            )?;
            if removed > 0 {
                transaction.execute(
                    "UPDATE theme_selection SET theme_id = NULL, updated_at = ?1
                     WHERE id = 1 AND theme_id = ?2",
                    params![now_ms(), id],
                )?;
            }
            Ok(removed > 0)
        })
    }

    /// Persisted selection id (may point at a theme that no longer exists).
    pub fn selected_id(&self) -> AppResult<Option<String>> {
        self.store.read(|connection| {
            let id: Option<Option<String>> = connection
                .query_row(
                    "SELECT theme_id FROM theme_selection WHERE id = 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(id
                .flatten()
                .filter(|value| !value.trim().is_empty()))
        })
    }

    /// The selected theme, or `None` for the built-in theme.
    ///
    /// A dangling id or an unreadable row also returns `None` (safe fallback).
    pub fn selected(&self) -> AppResult<Option<CustomTheme>> {
        match self.selected_id()? {
            Some(id) => self.get(&id),
            None => Ok(None),
        }
    }

    /// Select a theme by id, or `None` for the built-in theme.
    ///
    /// Returns `false` (and changes nothing) when the id does not name a
    /// readable theme.
    pub fn select(&self, id: Option<&str>) -> AppResult<bool> {
        let id = id
            .map(str::to_string)
            .filter(|value| !value.trim().is_empty());
        self.store.write_tx(move |transaction| {
            if let Some(id) = &id {
                let row = transaction
                    .query_row(
                        "SELECT theme_id, name, mode, colors_json, created_at, updated_at
                         FROM custom_themes WHERE theme_id = ?1",
                        params![id],
                        |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, String>(2)?,
                                row.get::<_, String>(3)?,
                                row.get::<_, i64>(4)?,
                                row.get::<_, i64>(5)?,
                            ))
                        },
                    )
                    .optional()?;
                let readable = row.is_some_and(
                    |(id, name, mode, colors, created_at, updated_at)| {
                        decode_theme(&id, &name, &mode, &colors, created_at, updated_at)
                            .is_some()
                    },
                );
                if !readable {
                    return Ok(false);
                }
            }
            transaction.execute(
                "INSERT INTO theme_selection (id, theme_id, updated_at)
                 VALUES (1, ?1, ?2)
                 ON CONFLICT(id) DO UPDATE SET
                    theme_id = excluded.theme_id,
                    updated_at = excluded.updated_at",
                params![id, now_ms()],
            )?;
            Ok(true)
        })
    }

    /// Go back to the built-in theme.
    pub fn clear_selection(&self) -> AppResult<()> {
        self.select(None).map(|_| ())
    }
}

fn decode_theme(
    id: &str,
    name: &str,
    mode: &str,
    colors_json: &str,
    created_at: i64,
    updated_at: i64,
) -> Option<CustomTheme> {
    let raw: BTreeMap<String, String> = serde_json::from_str(colors_json).ok()?;
    let mut colors = BTreeMap::new();
    for (token, color) in raw {
        let Ok(token) = normalize_token(&token) else {
            continue;
        };
        let Ok(color) = normalize_color(&color) else {
            continue;
        };
        colors.insert(token, color);
    }
    Some(CustomTheme {
        id: id.to_string(),
        name: name.to_string(),
        mode: ThemeMode::parse(mode),
        colors,
        created_at,
        updated_at,
    })
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn new_theme_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("th-{:x}-{:x}-{sequence:x}", now_ms(), std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_and_tokens_are_canonicalized() {
        assert_eq!(normalize_color("#AbC").unwrap(), "#abc");
        assert_eq!(normalize_color("#11223344").unwrap(), "#11223344");
        assert!(normalize_color("red").is_err());
        assert!(normalize_color("#12").is_err());
        assert!(normalize_color("#gggggg").is_err());
        assert_eq!(normalize_token(" BG ").unwrap(), "bg");
        assert!(normalize_token("a b").is_err());
        assert!(normalize_token("").is_err());
    }

    #[test]
    fn theme_normalization_rejects_empty_names() {
        let theme = CustomTheme::new("  ", ThemeMode::Dark, BTreeMap::new());
        assert!(theme.normalized().is_err());
        let theme = CustomTheme::new(" Mine ", ThemeMode::Light, BTreeMap::new());
        assert_eq!(theme.normalized().unwrap().name, "Mine");
    }
}
