use super::*;
use super::language::detect_language;
use super::cache::read_cache;
use super::cache::cache_lookup;
use super::cache::entry_from_definition;
use super::cache::entry_from_cache;
use super::conditions::enrich_definitions;
use super::conditions::achievement_detail;
use super::icons::normalize_icon_name;
use super::icons::icon_stems;
use super::icons::build_icon_index;
use super::icons::resolve_icon_with_index;
use super::language::discover_definitions;
use super::localization::load_localization_with_fallback;
use super::localization_refs::humanize_identifier;
use super::time::format_unix_seconds;


/// Fast cache-only preview used to paint the achievements list immediately
/// before scanning the game install and Steam client cache.
///
/// Never touches game scripts, localization files, icon indexes, or Steam.
pub fn load_achievements_cached_preview(
    game: &GameInstallation,
    data_root: &Path,
) -> Option<AchievementLoad> {
    if !game.capabilities.achievements {
        return None;
    }
    let (found_cache_path, cached) = read_cache(game, data_root);
    if cached.is_empty() {
        return None;
    }
    let requested_language = detect_language(game);
    let mut entries = Vec::with_capacity(cached.len());
    let mut unknown = HashSet::new();
    for item in &cached {
        if !item.state_known {
            unknown.insert(item.api_name.clone());
        }
        entries.push(entry_from_cache(item));
    }
    Some(AchievementLoad {
        game_id: game.id.clone(),
        entries,
        availability: AchievementAvailability::Cached,
        language: requested_language.clone(),
        requested_language,
        cache_path: found_cache_path,
        warning: Some("正在同步最新成就定义与 Steam 状态…".to_string()),
        warning_en: Some("Syncing latest achievement definitions and Steam state…".to_string()),
        source: AchievementSource::LauncherCache,
        issue: None,
        unknown,
        complete: false,
        source_detail: None,
        details: HashMap::new(),
    })
}

/// Load local definitions, localization and cached unlock state in one call.
pub fn load_achievements_state(
    game: &GameInstallation,
    data_root: &Path,
) -> AppResult<AchievementLoad> {
    let requested_language = detect_language(game);
    if !game.capabilities.achievements {
        return Ok(AchievementLoad {
            game_id: game.id.clone(),
            entries: Vec::new(),
            availability: AchievementAvailability::NotSupported,
            language: requested_language.clone(),
            requested_language,
            cache_path: None,
            warning: Some("当前游戏未启用成就能力。".to_string()),
            warning_en: Some("Achievements are not enabled for this game.".to_string()),
            source: AchievementSource::None,
            issue: None,
            unknown: HashSet::new(),
            complete: true,
            source_detail: None,
            details: HashMap::new(),
        });
    }

    let (localization, used_language, fell_back) =
        load_localization_with_fallback(game, &requested_language);
    let raw_definitions = discover_definitions(game);
    let definitions = enrich_definitions(game, raw_definitions, &localization);
    let details: HashMap<String, AchievementDetail> = definitions
        .iter()
        .map(|definition| {
            (
                definition.api_name.clone(),
                achievement_detail(definition, &localization),
            )
        })
        .collect();
    let (found_cache_path, cached) = read_cache(game, data_root);
    let (icon_directories, icon_index) = build_icon_index(&game.install_root);

    // Reading achievements never initializes Steamworks for the target game.
    // Doing so would make the launcher look like the game and only works with
    // the game's own DLL. The Steam client's local cache is the read-only
    // source; the explicit host entry stays available for diagnostics.
    let steam_cache_result = steam_cache::read(game, &used_language);
    let steam_cache = steam_cache_result.as_ref().ok().cloned();

    let mut entries = Vec::new();
    let mut unknown: HashSet<String> = HashSet::new();
    for definition in &definitions {
        let cached_entry = cache_lookup(&cached, definition);
        if cached_entry.is_some_and(|entry| !entry.state_known) {
            unknown.insert(definition.api_name.clone());
        }
        entries.push(entry_from_definition(
            definition,
            &localization,
            cached_entry,
            &icon_directories,
            &icon_index,
        ));
    }

    // Preserve cache-only entries (for example when a newer Steam schema is
    // present, or when definitions are temporarily unavailable).
    let mut seen_ids: HashSet<String> = entries
        .iter()
        .map(|entry| normalize_icon_name(&entry.api_name))
        .collect();
    for cached_entry in &cached {
        let normalized = normalize_icon_name(&cached_entry.api_name);
        if seen_ids.insert(normalized) {
            if !cached_entry.state_known {
                unknown.insert(cached_entry.api_name.clone());
            }
            entries.push(entry_from_cache(cached_entry));
        }
    }

    // Steam data is authoritative when it is available: it carries the
    // unlock state, unlock time and global percentage for the account.
    let mut source = AchievementSource::None;
    let mut issue = None;
    let mut source_detail = None;
    if let Some(snapshot) = steam_cache.as_ref().filter(|snapshot| !snapshot.entries.is_empty()) {
        // The client cache is only a source when it really carries this
        // game's achievement schema. A game Steam has no data for (for
        // example one without Steam achievements) still falls back to the
        // definitions the game itself ships.
        source = AchievementSource::SteamClientCache;
        source_detail = Some(snapshot.schema_source.display().to_string());
        for entry in &snapshot.entries {
            let normalized = normalize_icon_name(&entry.id);
            let target = entries.iter_mut().find(|candidate| {
                normalize_icon_name(&candidate.api_name) == normalized
            });
            match target {
                Some(target) => {
                    if !entry.name.trim().is_empty() && !localized_name_available(target) {
                        target.name = entry.name.clone();
                    }
                    if target.description.trim().is_empty() && !entry.description.trim().is_empty() {
                        target.description = entry.description.clone();
                    }
                    match entry.unlocked {
                        Some(unlocked) => {
                            target.unlocked = unlocked;
                            target.unlock_time =
                                entry.unlocked_at_unix_secs.map(format_unix_seconds);
                        }
                        None => {
                            unknown.insert(target.api_name.clone());
                        }
                    }
                    target.global_percent = entry.global_percent.or(target.global_percent);
                    target.hidden = target.hidden || entry.hidden;
                    if target.icon_path.is_none() {
                        target.icon_path = entry.icon.clone();
                    }
                    if target.icon_url.is_none() {
                        target.icon_url = entry.icon_url.clone();
                    }
                }
                None => {
                    let unlocked_known = entry.unlocked.is_some();
                    let entry = AchievementEntry {
                        api_name: entry.id.clone(),
                        name: if entry.name.trim().is_empty() {
                            humanize_identifier(&entry.id)
                        } else {
                            entry.name.clone()
                        },
                        description: entry.description.clone(),
                        unlocked: entry.unlocked.unwrap_or(false),
                        unlock_time: entry.unlocked_at_unix_secs.map(format_unix_seconds),
                        global_percent: entry.global_percent,
                        icon_path: entry.icon.clone(),
                        icon_url: entry.icon_url.clone(),
                        hidden: entry.hidden,
                    };
                    if !unlocked_known {
                        unknown.insert(entry.api_name.clone());
                    }
                    entries.push(entry);
                }
            }
        }
        if !snapshot.account_available {
            issue = account_issue(Some(snapshot)).or(Some(AchievementIssue::SteamNotRunning));
        }
    } else if !cached.is_empty() {
        source = AchievementSource::LauncherCache;
        source_detail = found_cache_path.as_ref().map(|path| path.display().to_string());
        // Entries without a cache entry have no known unlock state.
        for entry in &entries {
            let api_name = entry.api_name.to_ascii_lowercase();
            if !cached.iter().any(|value| {
                value.api_name.to_ascii_lowercase() == api_name
                    || normalize_icon_name(&value.api_name) == normalize_icon_name(&entry.api_name)
            }) {
                unknown.insert(entry.api_name.clone());
            }
        }
    } else if !definitions.is_empty() {
        source = AchievementSource::LocalGame;
        // The client cache may still know why there is no account data, even
        // when it has no achievement rows for this game.
        issue = account_issue(steam_cache.as_ref()).or_else(|| match &steam_cache_result {
            // Steam is really absent only when no installation was found.
            Err(steam_cache::SteamCacheError::NoSteam) => {
                Some(AchievementIssue::SteamNotRunning)
            }
            // A schema or decode problem is not "Steam is not running".
            Err(_) => Some(AchievementIssue::AccountDataUnavailable),
            // Steam answered and the game simply has no account rows.
            Ok(_) => None,
        });
        // Only the game's own definition files were found, so the unlock
        // state is unknown rather than locked.
        for entry in &entries {
            unknown.insert(entry.api_name.clone());
        }
    } else {
        // Nothing local and no account rows: report the missing install
        // resources unless the Steam account state explains it better.
        issue = account_issue(steam_cache.as_ref()).or_else(|| match &steam_cache_result {
            Err(steam_cache::SteamCacheError::NoSteam) => {
                Some(AchievementIssue::SteamNotRunning)
            }
            Err(_) => Some(AchievementIssue::AccountDataUnavailable),
            Ok(_) => Some(AchievementIssue::InstallResourcesUnavailable),
        });
    }

    // The icon was chosen before the Steam state was merged. Re-resolve it
    // from the final unlock state so an unlocked row never keeps the grey
    // artwork (and the reverse).
    let mut stems_by_id: HashMap<String, Vec<String>> = definitions
        .iter()
        .map(|definition| {
            (
                normalize_icon_name(&definition.api_name),
                icon_stems(&definition.api_name, &definition.block_name),
            )
        })
        .collect();
    for entry in &mut entries {
        let stems = stems_by_id
            .entry(normalize_icon_name(&entry.api_name))
            .or_insert_with(|| icon_stems(&entry.api_name, &entry.api_name));
        if let Some(path) =
            resolve_icon_with_index(&icon_directories, &icon_index, stems, entry.unlocked)
        {
            entry.icon_path = Some(path);
        }
    }

    let cache_used = !cached.is_empty();
    let availability = if entries.is_empty() {
        AchievementAvailability::Empty
    } else if source == AchievementSource::Steamworks {
        AchievementAvailability::Available
    } else if source == AchievementSource::SteamClientCache
        && snapshot_has_account_state(steam_cache.as_ref())
    {
        AchievementAvailability::Cached
    } else if cache_used {
        AchievementAvailability::Cached
    } else if !definitions.is_empty() {
        AchievementAvailability::LocalDefinitionsOnly
    } else {
        AchievementAvailability::SteamUnavailable
    };
    let (mut warning, mut warning_en) = match availability {
        AchievementAvailability::Cached => {
            if source == AchievementSource::SteamClientCache
                && snapshot_has_account_state(steam_cache.as_ref())
            {
                (
                    Some(
                        "Steam 客户端缓存：解锁状态、时间与全球比例来自本机 Steam 数据。"
                            .to_string(),
                    ),
                    Some(
                        "Steam client cache: unlock state, times and global rates come from local Steam data."
                            .to_string(),
                    ),
                )
            } else {
                (
                    Some("Steam 未连接：解锁状态、时间与全球比例来自本地缓存。".to_string()),
                    Some(
                        "Steam is offline: unlock state, times and global rates come from the local cache."
                            .to_string(),
                    ),
                )
            }
        }
        AchievementAvailability::LocalDefinitionsOnly => (
            Some("Steam 无成就数据：仅显示本地成就定义，解锁状态未知。".to_string()),
            Some(
                "Steam has no achievement data: only local definitions are shown; unlock state is unknown."
                    .to_string(),
            ),
        ),
        AchievementAvailability::SteamUnavailable => (
            Some("Steam 不可用，且未找到本地成就定义或缓存。".to_string()),
            Some(
                "Steam is unavailable and no local achievement definitions or cache were found."
                    .to_string(),
            ),
        ),
        AchievementAvailability::Empty => (
            Some("本地未发现任何成就定义。".to_string()),
            Some("No achievement definitions were found locally.".to_string()),
        ),
        AchievementAvailability::NotSupported => (
            Some("当前游戏未启用成就能力。".to_string()),
            Some("Achievements are not enabled for this game.".to_string()),
        ),
        AchievementAvailability::Available => (None, None),
    };
    if fell_back {
        let fallback_note = format!(
            "语言 {} 缺少成就本地化，已回退到 {}。",
            requested_language, used_language
        );
        let fallback_note_en = format!(
            "No achievement localization for {requested_language}; falling back to {used_language}."
        );
        warning = Some(match warning {
            Some(existing) => format!("{existing} {fallback_note}"),
            None => fallback_note,
        });
        warning_en = Some(match warning_en {
            Some(existing) => format!("{existing} {fallback_note_en}"),
            None => fallback_note_en,
        });
    }
    // Keep the last Steam answer on disk so the next offline visit still has
    // the unlock state, the times and the global rates. Entries whose state
    // could not be read stay out of the cache, so they are reported as
    // unknown again instead of turning into locked rows.
    persist_steam_snapshot(game, data_root, source, &entries, &unknown);
    Ok(AchievementLoad {
        game_id: game.id.clone(),
        entries,
        availability,
        language: used_language,
        requested_language,
        cache_path: Some(found_cache_path.unwrap_or_else(|| cache_path(game, data_root))),
        warning,
        warning_en,
        source,
        issue,
        unknown,
        complete: true,
        source_detail,
        details,
    })
}

/// Save a successful Steam read for offline use.
///
/// Only live Steam sources are saved: local definitions carry no unlock
/// state, and rewriting the cache from them would turn every unknown row
/// into a locked one.
pub(super) fn persist_steam_snapshot(
    game: &GameInstallation,
    data_root: &Path,
    source: AchievementSource,
    entries: &[AchievementEntry],
    unknown: &HashSet<String>,
) {
    if !matches!(
        source,
        AchievementSource::Steamworks | AchievementSource::SteamClientCache
    ) {
        return;
    }
    let known: Vec<AchievementEntry> = entries
        .iter()
        .filter(|entry| !unknown.contains(&entry.api_name))
        .cloned()
        .collect();
    if known.is_empty() {
        return;
    }
    // The cache is a convenience: a failed write must not fail the page.
    if let Ok(store) = crate::app_data::shared_store(data_root) {
        let _ = write_achievement_cache_to_store(&store, &game.id, &known);
    }
}

fn snapshot_has_account_state(snapshot: Option<&steam_cache::SteamCacheSnapshot>) -> bool {
    snapshot.is_some_and(|snapshot| snapshot.account_available)
}

/// The user facing reason for a client account state.
///
/// A signed in account with a readable client is not a problem by itself:
/// the game may simply publish no achievements.
fn account_issue(
    snapshot: Option<&steam_cache::SteamCacheSnapshot>,
) -> Option<AchievementIssue> {
    match snapshot?.account_state {
        steam_cache::SteamAccountState::Available => None,
        steam_cache::SteamAccountState::Offline => Some(AchievementIssue::SteamNotRunning),
        steam_cache::SteamAccountState::NoAccount => Some(AchievementIssue::NoAccount),
        // A signed in account without data for this game is not the same as
        // Steam being down.
        steam_cache::SteamAccountState::MissingData => {
            Some(AchievementIssue::AccountDataUnavailable)
        }
    }
}

fn localized_name_available(entry: &AchievementEntry) -> bool {
    !entry.name.trim().is_empty() && entry.name != humanize_identifier(&entry.api_name)
}

/// The public url of an achievement icon.
// The loader no longer initializes Steamworks, so the icon-hash helper is
// kept for the explicit host diagnostics and its unit test.
#[allow(dead_code)]
pub(super) fn achievement_icon_url(
    app_id: u32,
    unlocked: Option<bool>,
    icon_hash: Option<&str>,
    icon_gray_hash: Option<&str>,
) -> Option<String> {
    let hash = match unlocked {
        Some(true) => icon_hash.or(icon_gray_hash),
        Some(false) => icon_gray_hash.or(icon_hash),
        None => icon_hash.or(icon_gray_hash),
    }?;
    let hash = hash.trim();
    if hash.is_empty() {
        return None;
    }
    Some(format!(
        "https://shared.steamstatic.com/community_assets/images/apps/{app_id}/{hash}"
    ))
}
