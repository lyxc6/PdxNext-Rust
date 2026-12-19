//! Generic JSON documents plus the settings/session singletons.

use super::super::error::StoreError;
use super::super::secret;
use super::super::{now_ms, Store};
use crate::contracts::AppResult;
use crate::settings::{PerformancePreset, PerformanceSettings};
use rusqlite::{params, OptionalExtension};
use serde_json::Value;

/// Keys of `settings.json` that are secrets. `proxy_url` is only treated as a
/// secret when it embeds credentials (`user:pass@host`).
const SETTINGS_SECRETS: &[&str] = &["translation_api_key", "proxy_url"];

/// Appearance modes accepted by [`SettingsRepo::set_appearance_mode`].
pub const APPEARANCE_MODES: &[&str] = &["system", "light", "dark"];

/// Default appearance when no preference was stored.
pub const DEFAULT_APPEARANCE_MODE: &str = "system";

/// Whole-document storage (`app_state`) for drafts, cache indexes and markers.
#[derive(Clone)]
pub struct DocumentRepo {
    store: Store,
}

impl DocumentRepo {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }

    /// Read a document by key.
    pub fn get(&self, key: &str) -> AppResult<Option<String>> {
        let key = key.to_string();
        self.store.read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT json FROM app_state WHERE key = ?1",
                    params![key],
                    |row| row.get::<_, String>(0),
                )
                .optional()?)
        })
    }

    /// Insert or replace a document.
    pub fn put(&self, key: &str, json: &str) -> AppResult<()> {
        let key = key.to_string();
        let json = json.to_string();
        let updated = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO app_state (key, json, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET json = excluded.json,
                                               updated_at = excluded.updated_at",
                params![key, json, updated],
            )?;
            Ok(())
        })
    }

    /// Delete a document; missing keys succeed.
    pub fn delete(&self, key: &str) -> AppResult<()> {
        let key = key.to_string();
        self.store.write_tx(move |transaction| {
            transaction.execute("DELETE FROM app_state WHERE key = ?1", params![key])?;
            Ok(())
        })
    }

    /// Keys starting with `prefix`, sorted.
    pub fn list(&self, prefix: &str) -> AppResult<Vec<String>> {
        let pattern = escape_like(prefix) + "%";
        self.store.read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT key FROM app_state WHERE key LIKE ?1 ESCAPE '\\' ORDER BY key",
            )?;
            let rows = statement.query_map(params![pattern], |row| row.get::<_, String>(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Total UTF-8 bytes of documents under `prefix`.
    pub fn measure(&self, prefix: &str) -> AppResult<u64> {
        let pattern = escape_like(prefix) + "%";
        self.store.read(move |connection| {
            let bytes: i64 = connection.query_row(
                "SELECT COALESCE(SUM(length(json)), 0) FROM app_state
                 WHERE key LIKE ?1 ESCAPE '\\'",
                params![pattern],
                |row| row.get(0),
            )?;
            Ok(bytes.max(0) as u64)
        })
    }
}

/// Preferences and the local session document.
///
/// Secret fields are stripped from the JSON and kept as DPAPI ciphertext in
/// the `secrets` table; the two writes share one transaction.
#[derive(Clone)]
pub struct SettingsRepo {
    store: Store,
}

impl SettingsRepo {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }

    /// Load settings with secrets restored, or `None` when nothing is stored.
    pub fn load(&self) -> AppResult<Option<Value>> {
        self.store.read(|connection| {
            let json = connection
                .query_row(
                    "SELECT json FROM settings WHERE key = 'settings'",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let Some(json) = json else {
                return Ok(None);
            };
            let mut value: Value = serde_json::from_str(&json)?;
            restore_secrets(connection, &mut value)?;
            Ok(Some(value))
        })
    }

    /// Stored appearance preference (`system`, `light` or `dark`).
    pub fn appearance_mode(&self) -> AppResult<String> {
        Ok(self
            .load()?
            .and_then(|value| {
                value
                    .get("appearance_mode")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| DEFAULT_APPEARANCE_MODE.to_string()))
    }

    /// Update only `appearance_mode`, inside one write transaction.
    ///
    /// Reading and writing happen on the same transaction, so concurrent
    /// settings writes cannot lose each other and DPAPI secrets stay intact.
    pub fn set_appearance_mode(&self, mode: &str) -> AppResult<()> {
        if !APPEARANCE_MODES.contains(&mode) {
            return Err(StoreError::Invalid(format!("未知外观模式: {mode}")).into_app());
        }
        let mode = mode.to_string();
        self.store.write_tx(move |transaction| {
            let mut value = read_settings_tx(transaction)?
                .filter(Value::is_object)
                .unwrap_or_else(|| Value::Object(Default::default()));
            value["appearance_mode"] = Value::String(mode);
            write_settings_tx(transaction, &value)
        })
    }

    /// GPUI performance profile from the main settings document.
    ///
    /// The shape is owned by `crate::settings::performance`; this repo only
    /// guarantees an atomic read-modify-write of that subtree. A missing or
    /// corrupt object falls back to the model's default instead of failing.
    pub fn performance(&self) -> AppResult<PerformanceSettings> {
        self.store.read(|connection| {
            let json: Option<String> = connection
                .query_row(
                    "SELECT json FROM settings WHERE key = 'settings'",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(json
                .and_then(|json| serde_json::from_str::<Value>(&json).ok())
                .and_then(|value| value.get("performance").cloned())
                .and_then(|value| serde_json::from_value::<PerformanceSettings>(value).ok())
                .unwrap_or_default()
                .normalized())
        })
    }

    /// Replace only the `performance` object in one write transaction,
    /// preserving every other setting and DPAPI secret.
    ///
    /// Values are normalized by the settings model (clamped, preset re-pinned)
    /// before they are stored; the normalized copy is returned.
    pub fn save_performance(
        &self,
        settings: &PerformanceSettings,
    ) -> AppResult<PerformanceSettings> {
        let settings = settings.clone().normalized();
        let value = serde_json::to_value(&settings).map_err(|error| {
            StoreError::Invalid(format!("encode performance settings: {error}")).into_app()
        })?;
        self.store.write_tx(move |transaction| {
            let mut document = read_settings_tx(transaction)?
                .filter(Value::is_object)
                .unwrap_or_else(|| Value::Object(Default::default()));
            document["performance"] = value;
            write_settings_tx(transaction, &document)?;
            Ok(settings)
        })
    }

    /// Apply a preset and persist the result.
    pub fn set_performance_preset(
        &self,
        preset: PerformancePreset,
    ) -> AppResult<PerformanceSettings> {
        let mut settings = self.performance()?;
        settings.apply_preset(preset);
        self.save_performance(&settings)
    }

    /// Remove the stored profile so the settings model's default applies.
    pub fn reset_performance(&self) -> AppResult<PerformanceSettings> {
        self.store.write_tx(|transaction| {
            if let Some(mut document) = read_settings_tx(transaction)? {
                if let Some(object) = document.as_object_mut() {
                    object.remove("performance");
                    write_settings_tx(transaction, &document)?;
                }
            }
            Ok(())
        })?;
        self.performance()
    }

    /// Save settings, protecting secret fields before they touch the file.
    pub fn save(&self, value: &Value) -> AppResult<()> {
        let value = value.clone();
        self.store.write_tx(move |transaction| {
            write_settings_tx(transaction, &value)
        })
    }

    /// Read the session document (credentials stay DPAPI-protected JSON).
    pub fn load_session(&self) -> AppResult<Option<String>> {
        self.store.read(|connection| {
            Ok(connection
                .query_row(
                    "SELECT json FROM session WHERE key = 'session'",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .optional()?)
        })
    }

    /// Store the session document.
    pub fn save_session(&self, json: &str) -> AppResult<()> {
        let json = json.to_string();
        let updated = now_ms();
        self.store.write_tx(move |transaction| {
            transaction.execute(
                "INSERT INTO session (key, json, updated_at) VALUES ('session', ?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET json = excluded.json,
                                               updated_at = excluded.updated_at",
                params![json, updated],
            )?;
            Ok(())
        })
    }

    /// Remove the session document.
    pub fn clear_session(&self) -> AppResult<()> {
        self.store.write_tx(|transaction| {
            transaction.execute("DELETE FROM session WHERE key = 'session'", [])?;
            Ok(())
        })
    }
}

fn restore_secrets(connection: &rusqlite::Connection, value: &mut Value) -> Result<(), StoreError> {
    let Some(object) = value.as_object_mut() else {
        return Ok(());
    };
    for field in SETTINGS_SECRETS {
        let empty = matches!(object.get(*field), Some(Value::String(text)) if text.is_empty());
        if !empty {
            continue;
        }
        let key = format!("settings.{field}");
        let cipher: Option<Vec<u8>> = connection
            .query_row(
                "SELECT value FROM secrets WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(cipher) = cipher {
            let plain = secret::unprotect(&cipher)?;
            let text = String::from_utf8(plain)
                .map_err(|_| StoreError::Invalid("凭据不是 UTF-8".to_string()))?;
            object.insert((*field).to_string(), Value::String(text));
        }
    }
    Ok(())
}

/// Read the settings JSON inside a transaction with secrets restored, so a
/// read-modify-write does not blank them.
fn read_settings_tx(
    transaction: &rusqlite::Transaction<'_>,
) -> Result<Option<Value>, StoreError> {
    let json: Option<String> = transaction
        .query_row(
            "SELECT json FROM settings WHERE key = 'settings'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let Some(json) = json else {
        return Ok(None);
    };
    let mut value: Value = serde_json::from_str(&json)?;
    restore_secrets(transaction, &mut value)?;
    Ok(Some(value))
}

fn escape_like(prefix: &str) -> String {
    prefix
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// Write settings and their DPAPI-protected secrets inside an existing
/// transaction (also used by the one-time JSON import).
pub(crate) fn write_settings_tx(
    transaction: &rusqlite::Transaction<'_>,
    value: &Value,
) -> Result<(), StoreError> {
    let mut value = value.clone();
    let mut protected: Vec<(String, Vec<u8>)> = Vec::new();
    let mut cleared: Vec<String> = Vec::new();
    if let Some(object) = value.as_object_mut() {
        for field in SETTINGS_SECRETS {
            let Some(Value::String(text)) = object.get(*field) else {
                continue;
            };
            let key = format!("settings.{field}");
            if text.is_empty() {
                cleared.push(key);
            } else if *field != "proxy_url" || text.contains('@') {
                protected.push((key, secret::protect(text.as_bytes())?));
                object.insert((*field).to_string(), Value::String(String::new()));
            }
        }
    }
    let json = serde_json::to_string(&value)?;
    let updated = now_ms();
    transaction.execute(
        "INSERT INTO settings (key, json, updated_at) VALUES ('settings', ?1, ?2)
         ON CONFLICT(key) DO UPDATE SET json = excluded.json,
                                       updated_at = excluded.updated_at",
        params![json, updated],
    )?;
    for (key, value) in protected {
        transaction.execute(
            "INSERT INTO secrets (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value,
                                           updated_at = excluded.updated_at",
            params![key, value, updated],
        )?;
    }
    for key in cleared {
        transaction.execute("DELETE FROM secrets WHERE key = ?1", params![key])?;
    }
    Ok(())
}
