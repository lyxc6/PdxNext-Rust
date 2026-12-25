//! Schema version and migrations for the unified database.

use super::error::StoreError;
use rusqlite::{params, Connection, Transaction, TransactionBehavior};

/// Current schema version stored in `PRAGMA user_version`.
pub const SCHEMA_VERSION: i64 = 11;

/// Bring the database to [`SCHEMA_VERSION`].
///
/// The migration runs inside one `BEGIN IMMEDIATE` transaction: a crash leaves
/// the old version intact and the next start retries from there.
pub fn migrate(connection: &mut Connection) -> Result<(), StoreError> {
    let current: i64 =
        connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if current >= SCHEMA_VERSION {
        return Ok(());
    }

    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if current < 1 {
        v1(&transaction)?;
    }
    if current < 2 {
        v2(&transaction)?;
    }
    if current < 3 {
        v3(&transaction)?;
    }
    if current < 4 {
        v4(&transaction)?;
    }
    if current < 5 {
        v5(&transaction)?;
    }
    if current < 6 {
        v6(&transaction)?;
    }
    if current < 7 {
        v7(&transaction)?;
    }
    if current < 8 {
        v8(&transaction)?;
    }
    if current < 9 {
        v9(&transaction)?;
    }
    if current < 10 {
        v10(&transaction)?;
    }
    if current < 11 {
        v11(&transaction)?;
    }
    transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    transaction.commit()?;
    Ok(())
}

/// v2: remember which legacy install result a row came from so a repeated
/// import can never show the same outcome twice.
fn v2(transaction: &Transaction<'_>) -> Result<(), StoreError> {
    transaction.execute_batch(
        "ALTER TABLE update_results ADD COLUMN source_hash TEXT;
         CREATE UNIQUE INDEX IF NOT EXISTS ix_update_results_source
             ON update_results (source_hash) WHERE source_hash IS NOT NULL;",
    )?;
    Ok(())
}

/// v3: move token-bearing manifest URLs out of plaintext columns.
///
/// Rows written before the keying rule are rewritten to `sha256:<hex>` and the
/// full URL is stored as DPAPI ciphertext in `secrets`. Runs in the schema
/// transaction, so a failure leaves every URL untouched.
fn v3(transaction: &Transaction<'_>) -> Result<(), StoreError> {
    rekey_manifest_urls(transaction)?;
    Ok(())
}

/// Rewrite token-bearing manifest URLs to their hashed key and keep the full
/// value as DPAPI ciphertext. Returns how many rows were rewritten.
///
/// Exposed for maintenance and regression tests; the schema migration calls
/// the same function inside its transaction.
pub fn rekey_manifest_urls(transaction: &Transaction<'_>) -> Result<usize, StoreError> {
    let mut rewritten = 0usize;
    for table in ["update_checks", "update_packages", "update_transfers"] {
        let urls: Vec<String> = {
            let mut statement = transaction.prepare(&format!(
                "SELECT DISTINCT manifest_url FROM {table}
                 WHERE manifest_url LIKE '%?%'
                    OR manifest_url LIKE '%@%'
                    OR manifest_url LIKE '%#%'"
            ))?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            let mut urls = Vec::new();
            for row in rows {
                urls.push(row?);
            }
            urls
        };
        for url in urls {
            let key = super::secret::manifest_key(&url);
            if key == url {
                continue;
            }
            let cipher = super::secret::protect(url.as_bytes())?;
            transaction.execute(
                "INSERT INTO secrets (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value,
                                               updated_at = excluded.updated_at",
                params![
                    format!("updates.manifest.{key}"),
                    cipher,
                    super::now_ms()
                ],
            )?;
            transaction.execute(
                &format!("UPDATE {table} SET manifest_url = ?1 WHERE manifest_url = ?2"),
                params![key, url],
            )?;
            rewritten += 1;
        }
    }
    Ok(rewritten)
}

/// v4: official-snapshot cache, copy-on-write playset metadata, history,
/// per-game rules and launch-session snapshots.
fn v4(transaction: &Transaction<'_>) -> Result<(), StoreError> {
    transaction.execute_batch(
        "ALTER TABLE playsets ADD COLUMN origin TEXT NOT NULL DEFAULT 'local';
         ALTER TABLE playsets ADD COLUMN official_id TEXT;
         ALTER TABLE playsets ADD COLUMN official_fingerprint TEXT;
         ALTER TABLE playsets ADD COLUMN conflict INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE playsets ADD COLUMN conflict_json TEXT;

         CREATE UNIQUE INDEX IF NOT EXISTS ix_playsets_official
             ON playsets (game_id, official_id) WHERE official_id IS NOT NULL;

         CREATE TABLE IF NOT EXISTS official_snapshots (
             game_id      TEXT PRIMARY KEY,
             status       TEXT NOT NULL,
             fingerprint  TEXT,
             captured_at  INTEGER NOT NULL,
             payload      TEXT,
             last_ready_at INTEGER
         );

         CREATE TABLE IF NOT EXISTS playset_history (
             id         INTEGER PRIMARY KEY AUTOINCREMENT,
             game_id    TEXT NOT NULL,
             playset_id TEXT,
             action     TEXT NOT NULL,
             detail     TEXT,
             payload    TEXT,
             created_at INTEGER NOT NULL
         );

         CREATE INDEX IF NOT EXISTS ix_playset_history_game
             ON playset_history (game_id, created_at DESC);

         CREATE TABLE IF NOT EXISTS playset_rules (
             game_id    TEXT PRIMARY KEY,
             json       TEXT NOT NULL,
             updated_at INTEGER NOT NULL
         );

         CREATE TABLE IF NOT EXISTS launch_sessions (
             id             INTEGER PRIMARY KEY AUTOINCREMENT,
             game_id        TEXT NOT NULL,
             playset_id     TEXT,
             load_file_path TEXT,
             load_file_hash TEXT,
             snapshot_json  TEXT NOT NULL,
             created_at     INTEGER NOT NULL,
             restored_at    INTEGER
         );

         CREATE INDEX IF NOT EXISTS ix_launch_sessions_game
             ON launch_sessions (game_id, created_at DESC);",
    )?;
    Ok(())
}

/// v5: Mod Studio projects, fingerprints, publication history, snapshot
/// index and idempotent restore tasks.
fn v5(transaction: &Transaction<'_>) -> Result<(), StoreError> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS studio_projects (
             project_id   TEXT PRIMARY KEY,
             game_id      TEXT NOT NULL,
             account_id   TEXT NOT NULL,
             project_path TEXT NOT NULL,
             name         TEXT NOT NULL,
             workshop_id  TEXT,
             published    INTEGER NOT NULL DEFAULT 0,
             sidecar_json TEXT,
             created_at   INTEGER NOT NULL,
             updated_at   INTEGER NOT NULL,
             UNIQUE (game_id, account_id, project_path)
         );

         -- A local folder belongs to exactly one account per game; binding it
         -- to a second account is a conflict, never a silent overwrite.
         CREATE UNIQUE INDEX IF NOT EXISTS ix_studio_projects_path
             ON studio_projects (game_id, project_path);

         CREATE TABLE IF NOT EXISTS studio_project_files (
             project_id    TEXT NOT NULL,
             relative_path TEXT NOT NULL,
             size          INTEGER NOT NULL,
             mtime         INTEGER NOT NULL,
             fingerprint   TEXT NOT NULL,
             scanned_at    INTEGER NOT NULL,
             PRIMARY KEY (project_id, relative_path)
         );

         CREATE TABLE IF NOT EXISTS studio_publications (
             id          INTEGER PRIMARY KEY AUTOINCREMENT,
             project_id  TEXT NOT NULL,
             workshop_id TEXT,
             action      TEXT NOT NULL,
             status      TEXT NOT NULL,
             payload     TEXT,
             created_at  INTEGER NOT NULL
         );

         CREATE INDEX IF NOT EXISTS ix_studio_publications_project
             ON studio_publications (project_id, created_at DESC);

         CREATE TABLE IF NOT EXISTS studio_snapshots (
             id           INTEGER PRIMARY KEY AUTOINCREMENT,
             project_id   TEXT NOT NULL,
             path         TEXT NOT NULL,
             fingerprint  TEXT NOT NULL,
             bytes        INTEGER,
             created_at   INTEGER NOT NULL,
             validated_at INTEGER
         );

         CREATE INDEX IF NOT EXISTS ix_studio_snapshots_project
             ON studio_snapshots (project_id, created_at DESC);

         CREATE TABLE IF NOT EXISTS studio_restore_tasks (
             id              INTEGER PRIMARY KEY AUTOINCREMENT,
             project_id      TEXT NOT NULL,
             snapshot_id     INTEGER NOT NULL,
             target_path     TEXT NOT NULL,
             state           TEXT NOT NULL,
             attempts        INTEGER NOT NULL DEFAULT 0,
             last_error      TEXT,
             idempotency_key TEXT NOT NULL UNIQUE,
             created_at      INTEGER NOT NULL,
             updated_at      INTEGER NOT NULL,
             completed_at    INTEGER
         );

         CREATE INDEX IF NOT EXISTS ix_studio_restore_state
             ON studio_restore_tasks (state, updated_at);

         CREATE TABLE IF NOT EXISTS studio_migrations (
             source_path TEXT PRIMARY KEY,
             sha256      TEXT,
             status      TEXT NOT NULL,
             message     TEXT,
             imported_at INTEGER NOT NULL
         );",
    )?;
    Ok(())
}

/// v6: achievement tracking isolated by game and user, save selection and a
/// parse cache keyed by parser/script/save fingerprints.
fn v6(transaction: &Transaction<'_>) -> Result<(), StoreError> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS achievement_profiles (
             game_id    TEXT NOT NULL,
             account_id TEXT NOT NULL,
             json       TEXT,
             updated_at INTEGER NOT NULL,
             PRIMARY KEY (game_id, account_id)
         );

         CREATE TABLE IF NOT EXISTS achievement_save_selection (
             game_id    TEXT NOT NULL,
             account_id TEXT NOT NULL,
             save_key   TEXT NOT NULL,
             save_path  TEXT,
             selected_at INTEGER NOT NULL,
             PRIMARY KEY (game_id, account_id)
         );

         CREATE TABLE IF NOT EXISTS achievement_progress (
             game_id        TEXT NOT NULL,
             account_id     TEXT NOT NULL,
             achievement_id TEXT NOT NULL,
             unlocked       INTEGER NOT NULL DEFAULT 0,
             unlocked_at    INTEGER,
             progress_json  TEXT,
             updated_at     INTEGER NOT NULL,
             PRIMARY KEY (game_id, account_id, achievement_id)
         );

         CREATE INDEX IF NOT EXISTS ix_achievement_progress_scope
             ON achievement_progress (game_id, account_id, unlocked);

         CREATE TABLE IF NOT EXISTS achievement_parse_cache (
             cache_key        TEXT PRIMARY KEY,
             game_id          TEXT NOT NULL,
             account_id       TEXT NOT NULL,
             save_fingerprint TEXT NOT NULL,
             script_version   TEXT NOT NULL,
             parser_version   TEXT NOT NULL,
             payload          TEXT NOT NULL,
             created_at       INTEGER NOT NULL,
             accessed_at      INTEGER NOT NULL
         );

         CREATE INDEX IF NOT EXISTS ix_achievement_parse_scope
             ON achievement_parse_cache (game_id, account_id, accessed_at);
         CREATE INDEX IF NOT EXISTS ix_achievement_parse_save
             ON achievement_parse_cache (game_id, account_id, save_fingerprint);",
    )?;
    Ok(())
}

/// v7: include `game_id` in the child primary keys so the same playset id in
/// two games can never merge or shadow each other's mods/DLC rows.
fn v7(transaction: &Transaction<'_>) -> Result<(), StoreError> {
    transaction.execute_batch(
        "CREATE TABLE playset_mods_v7 (
             game_id    TEXT NOT NULL,
             playset_id TEXT NOT NULL,
             mod_id     TEXT NOT NULL,
             enabled    INTEGER NOT NULL DEFAULT 1,
             position   INTEGER NOT NULL DEFAULT 0,
             PRIMARY KEY (game_id, playset_id, mod_id)
         );
         INSERT OR IGNORE INTO playset_mods_v7 (game_id, playset_id, mod_id, enabled, position)
             SELECT game_id, playset_id, mod_id, enabled, position FROM playset_mods;
         DROP TABLE playset_mods;
         ALTER TABLE playset_mods_v7 RENAME TO playset_mods;
         CREATE INDEX IF NOT EXISTS ix_playset_mods_order
             ON playset_mods (game_id, playset_id, position);

         CREATE TABLE playset_dlcs_v7 (
             game_id    TEXT NOT NULL,
             playset_id TEXT NOT NULL,
             dlc_id     TEXT NOT NULL,
             enabled    INTEGER NOT NULL DEFAULT 1,
             PRIMARY KEY (game_id, playset_id, dlc_id)
         );
         INSERT OR IGNORE INTO playset_dlcs_v7 (game_id, playset_id, dlc_id, enabled)
             SELECT game_id, playset_id, dlc_id, enabled FROM playset_dlcs;
         DROP TABLE playset_dlcs;
         ALTER TABLE playset_dlcs_v7 RENAME TO playset_dlcs;
         CREATE INDEX IF NOT EXISTS ix_playset_dlcs
             ON playset_dlcs (game_id, playset_id);",
    )?;
    Ok(())
}

/// v8: user-defined themes and the id-based current selection.
fn v8(transaction: &Transaction<'_>) -> Result<(), StoreError> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS custom_themes (
             theme_id    TEXT PRIMARY KEY,
             name        TEXT NOT NULL,
             mode        TEXT NOT NULL DEFAULT 'dark',
             colors_json TEXT NOT NULL,
             created_at  INTEGER NOT NULL,
             updated_at  INTEGER NOT NULL
         );

         CREATE INDEX IF NOT EXISTS ix_custom_themes_name
             ON custom_themes (name COLLATE NOCASE);

         -- Single row: the selected custom theme id, or NULL for the built-in
         -- theme. Keeping only the id means a deleted or corrupt theme falls
         -- back instead of leaving a stale copy of its colors.
         CREATE TABLE IF NOT EXISTS theme_selection (
             id         INTEGER PRIMARY KEY CHECK (id = 1),
             theme_id   TEXT,
             updated_at INTEGER NOT NULL
         );",
    )?;
    Ok(())
}

/// v9: persistent crash-analysis index of Mod files and script definitions.
fn v9(transaction: &Transaction<'_>) -> Result<(), StoreError> {
    transaction.execute_batch(crate::store::repo::CRASH_INDEX_SCHEMA_SQL)?;
    Ok(())
}

/// v10: persistent per-scope recent search history.
fn v10(transaction: &Transaction<'_>) -> Result<(), StoreError> {
    transaction.execute_batch(crate::store::repo::SEARCH_HISTORY_SCHEMA_SQL)?;
    Ok(())
}

fn v1(transaction: &Transaction<'_>) -> Result<(), StoreError> {
    transaction.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS meta (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS app_state (
            key        TEXT PRIMARY KEY,
            json       TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS settings (
            key        TEXT PRIMARY KEY,
            json       TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS session (
            key        TEXT PRIMARY KEY,
            json       TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS secrets (
            key        TEXT PRIMARY KEY,
            value      BLOB NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS mods (
            game_id           TEXT NOT NULL,
            mod_id            TEXT NOT NULL,
            display_name      TEXT NOT NULL DEFAULT '',
            json              TEXT NOT NULL,
            dir_path          TEXT,
            registry_id       TEXT,
            steam_id          TEXT,
            updated_at        INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (game_id, mod_id)
        );

        CREATE INDEX IF NOT EXISTS ix_mods_game ON mods (game_id);
        CREATE INDEX IF NOT EXISTS ix_mods_steam ON mods (game_id, steam_id);

        CREATE TABLE IF NOT EXISTS playsets (
            game_id     TEXT NOT NULL,
            playset_id  TEXT NOT NULL,
            name        TEXT NOT NULL,
            is_active   INTEGER NOT NULL DEFAULT 0,
            load_order  INTEGER NOT NULL DEFAULT 0,
            created_at  INTEGER,
            updated_at  TEXT,
            PRIMARY KEY (game_id, playset_id)
        );

        CREATE INDEX IF NOT EXISTS ix_playsets_active
            ON playsets (game_id, is_active, load_order);

        CREATE TABLE IF NOT EXISTS playset_mods (
            game_id    TEXT NOT NULL,
            playset_id TEXT NOT NULL,
            mod_id     TEXT NOT NULL,
            enabled    INTEGER NOT NULL DEFAULT 1,
            position   INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (playset_id, mod_id)
        );

        CREATE INDEX IF NOT EXISTS ix_playset_mods_order
            ON playset_mods (game_id, playset_id, position);

        CREATE TABLE IF NOT EXISTS playset_dlcs (
            game_id    TEXT NOT NULL,
            playset_id TEXT NOT NULL,
            dlc_id     TEXT NOT NULL,
            enabled    INTEGER NOT NULL DEFAULT 1,
            PRIMARY KEY (playset_id, dlc_id)
        );

        CREATE INDEX IF NOT EXISTS ix_playset_dlcs
            ON playset_dlcs (game_id, playset_id);

        CREATE TABLE IF NOT EXISTS workshop_items (
            source                TEXT NOT NULL,
            id                    TEXT NOT NULL,
            game_id               TEXT,
            name                  TEXT,
            author                TEXT,
            rating                REAL,
            ratings_total         INTEGER,
            subscriptions         INTEGER,
            updated_at            INTEGER,
            size_bytes            INTEGER,
            cover_url             TEXT,
            cover_file            TEXT,
            cover_fetched_at      INTEGER,
            detail_text           TEXT,
            detail_screenshots    TEXT,
            detail_fetched_at     INTEGER,
            fetched_at            INTEGER NOT NULL,
            creator_steam_id      TEXT,
            tags                  TEXT,
            views                 INTEGER,
            lifetime_subscriptions INTEGER,
            is_collection         INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (source, id)
        );

        CREATE INDEX IF NOT EXISTS ix_workshop_items_game
            ON workshop_items (game_id, fetched_at);
        CREATE INDEX IF NOT EXISTS ix_workshop_items_fetched
            ON workshop_items (fetched_at);

        CREATE TABLE IF NOT EXISTS workshop_covers (
            source           TEXT NOT NULL,
            id               TEXT NOT NULL,
            cover_file       TEXT,
            cover_url        TEXT,
            cover_fetched_at INTEGER,
            fetched_at       INTEGER NOT NULL,
            PRIMARY KEY (source, id)
        );

        CREATE TABLE IF NOT EXISTS workshop_pages (
            published_file_id TEXT PRIMARY KEY,
            fetched_at        INTEGER NOT NULL,
            payload           TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS mcp_access_keys (
            id           TEXT PRIMARY KEY,
            display_name TEXT NOT NULL,
            key_hash     TEXT NOT NULL,
            key_prefix   TEXT NOT NULL,
            enabled      INTEGER NOT NULL DEFAULT 1,
            allowed_tools TEXT NOT NULL DEFAULT '*',
            expires_at   INTEGER,
            created_at   INTEGER NOT NULL,
            last_used_at INTEGER
        );

        CREATE INDEX IF NOT EXISTS ix_mcp_access_keys_prefix
            ON mcp_access_keys (key_prefix);

        CREATE TABLE IF NOT EXISTS mcp_calls (
            id              INTEGER PRIMARY KEY AUTOINCREMENT,
            started_at      INTEGER NOT NULL,
            duration_ms     INTEGER NOT NULL,
            tool_name       TEXT NOT NULL,
            outcome         TEXT NOT NULL,
            error_code      TEXT,
            permission_mode TEXT NOT NULL,
            key_id          TEXT
        );

        CREATE INDEX IF NOT EXISTS ix_mcp_calls_started
            ON mcp_calls (started_at DESC);
        CREATE INDEX IF NOT EXISTS ix_mcp_calls_key
            ON mcp_calls (key_id, started_at DESC);

        CREATE TABLE IF NOT EXISTS update_checks (
            manifest_url TEXT PRIMARY KEY,
            channel      TEXT,
            current_version TEXT,
            available_version TEXT,
            notes        TEXT,
            download_url TEXT,
            sha256       TEXT,
            status       TEXT NOT NULL,
            checked_at   INTEGER NOT NULL,
            last_error   TEXT
        );

        CREATE TABLE IF NOT EXISTS update_transfers (
            id           TEXT PRIMARY KEY,
            manifest_url TEXT NOT NULL,
            target_sha256 TEXT NOT NULL,
            version      TEXT,
            temp_path    TEXT,
            target_path  TEXT,
            received     INTEGER NOT NULL DEFAULT 0,
            total        INTEGER,
            stage        TEXT NOT NULL,
            started_at   INTEGER NOT NULL,
            updated_at   INTEGER NOT NULL,
            error        TEXT
        );

        CREATE TABLE IF NOT EXISTS update_packages (
            sha256       TEXT PRIMARY KEY,
            manifest_url TEXT NOT NULL,
            version      TEXT,
            path         TEXT NOT NULL,
            bytes        INTEGER NOT NULL,
            ready_at     INTEGER NOT NULL,
            validated_at INTEGER NOT NULL,
            invalid      INTEGER NOT NULL DEFAULT 0,
            invalid_reason TEXT
        );

        CREATE TABLE IF NOT EXISTS update_handoffs (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            sha256       TEXT NOT NULL,
            install_mode TEXT NOT NULL,
            started_at   INTEGER NOT NULL,
            helper_ready INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS update_results (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            ok          INTEGER NOT NULL,
            detail      TEXT NOT NULL,
            created_at  INTEGER NOT NULL,
            consumed_at INTEGER
        );

        CREATE TABLE IF NOT EXISTS image_cache (
            key          TEXT PRIMARY KEY,
            source       TEXT NOT NULL,
            url          TEXT,
            relative_path TEXT NOT NULL,
            content_hash TEXT,
            width        INTEGER,
            height       INTEGER,
            bytes        INTEGER,
            validated_at INTEGER,
            accessed_at  INTEGER NOT NULL,
            last_used_at INTEGER
        );

        CREATE INDEX IF NOT EXISTS ix_image_cache_accessed
            ON image_cache (accessed_at);
        CREATE INDEX IF NOT EXISTS ix_image_cache_hash
            ON image_cache (content_hash);

        CREATE TABLE IF NOT EXISTS scan_state (
            path       TEXT PRIMARY KEY,
            kind       TEXT NOT NULL,
            size       INTEGER NOT NULL,
            mtime      INTEGER NOT NULL,
            hash       TEXT,
            scanned_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS migration_log (
            domain     TEXT PRIMARY KEY,
            source     TEXT,
            sha256     TEXT,
            status     TEXT NOT NULL,
            imported   INTEGER NOT NULL DEFAULT 0,
            message    TEXT,
            updated_at INTEGER NOT NULL
        );

        CREATE VIRTUAL TABLE IF NOT EXISTS mods_fts USING fts5(
            display_name,
            dir_path,
            registry_id,
            content='mods',
            content_rowid='rowid',
            tokenize='unicode61 remove_diacritics 2'
        );

        CREATE TRIGGER IF NOT EXISTS mods_fts_ai AFTER INSERT ON mods BEGIN
            INSERT INTO mods_fts(rowid, display_name, dir_path, registry_id)
            VALUES (new.rowid, new.display_name, coalesce(new.dir_path, ''),
                    coalesce(new.registry_id, ''));
        END;

        CREATE TRIGGER IF NOT EXISTS mods_fts_ad AFTER DELETE ON mods BEGIN
            INSERT INTO mods_fts(mods_fts, rowid, display_name, dir_path, registry_id)
            VALUES ('delete', old.rowid, old.display_name, coalesce(old.dir_path, ''),
                    coalesce(old.registry_id, ''));
        END;

        CREATE TRIGGER IF NOT EXISTS mods_fts_au AFTER UPDATE ON mods BEGIN
            INSERT INTO mods_fts(mods_fts, rowid, display_name, dir_path, registry_id)
            VALUES ('delete', old.rowid, old.display_name, coalesce(old.dir_path, ''),
                    coalesce(old.registry_id, ''));
            INSERT INTO mods_fts(rowid, display_name, dir_path, registry_id)
            VALUES (new.rowid, new.display_name, coalesce(new.dir_path, ''),
                    coalesce(new.registry_id, ''));
        END;

        CREATE VIRTUAL TABLE IF NOT EXISTS workshop_fts USING fts5(
            name,
            author,
            detail_text,
            content='workshop_items',
            content_rowid='rowid',
            tokenize='unicode61 remove_diacritics 2'
        );

        CREATE TRIGGER IF NOT EXISTS workshop_fts_ai AFTER INSERT ON workshop_items BEGIN
            INSERT INTO workshop_fts(rowid, name, author, detail_text)
            VALUES (new.rowid, coalesce(new.name, ''), coalesce(new.author, ''),
                    coalesce(new.detail_text, ''));
        END;

        CREATE TRIGGER IF NOT EXISTS workshop_fts_ad AFTER DELETE ON workshop_items BEGIN
            INSERT INTO workshop_fts(workshop_fts, rowid, name, author, detail_text)
            VALUES ('delete', old.rowid, coalesce(old.name, ''), coalesce(old.author, ''),
                    coalesce(old.detail_text, ''));
        END;

        CREATE TRIGGER IF NOT EXISTS workshop_fts_au AFTER UPDATE ON workshop_items BEGIN
            INSERT INTO workshop_fts(workshop_fts, rowid, name, author, detail_text)
            VALUES ('delete', old.rowid, coalesce(old.name, ''), coalesce(old.author, ''),
                    coalesce(old.detail_text, ''));
            INSERT INTO workshop_fts(rowid, name, author, detail_text)
            VALUES (new.rowid, coalesce(new.name, ''), coalesce(new.author, ''),
                    coalesce(new.detail_text, ''));
        END;
        "#,
    )?;
    Ok(())
}

/// v11: keep the portable package separate from a per-user installer.
fn v11(transaction: &Transaction<'_>) -> Result<(), StoreError> {
    for column in ["portable_download_url", "portable_sha256"] {
        let exists = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('update_checks') WHERE name = ?1)",
            params![column],
            |row| row.get::<_, bool>(0),
        )?;
        if !exists {
            transaction.execute_batch(&format!("ALTER TABLE update_checks ADD COLUMN {column} TEXT"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v9_creates_crash_index_schema_on_new_and_upgraded_databases() {
        let mut connection = Connection::open_in_memory().expect("open in-memory database");
        migrate(&mut connection).expect("migrate a fresh database");
        let version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .expect("read user_version");
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(SCHEMA_VERSION, 11);

        let object_count = |connection: &Connection, kind: &str, name: &str| -> i64 {
            connection
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type = ?1 AND name = ?2",
                    [kind, name],
                    |row| row.get(0),
                )
                .expect("inspect sqlite_master")
        };
        for table in ["crash_index_games", "crash_index_files", "search_history"] {
            assert_eq!(object_count(&connection, "table", table), 1, "missing {table}");
        }
        for index in [
            "ix_crash_index_files_path",
            "ix_crash_index_files_fingerprint",
            "ix_search_history_scope_recent",
        ] {
            assert_eq!(object_count(&connection, "index", index), 1, "missing {index}");
        }

        // Simulate an existing v8 database: drop only the v9+v10 objects, rewind
        // the version, then migrate in place.
        connection
            .execute_batch(
                "DROP TABLE search_history;
                 DROP TABLE crash_index_files;
                 DROP TABLE crash_index_games;
                 PRAGMA user_version = 8;",
            )
            .expect("rewind to v8");
        migrate(&mut connection).expect("upgrade v8 in place");
        let version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .expect("read user_version");
        assert_eq!(version, 11);
        for table in ["crash_index_games", "crash_index_files", "search_history"] {
            assert_eq!(object_count(&connection, "table", table), 1, "missing {table}");
        }
    }
}
