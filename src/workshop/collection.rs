//! Read-only Steam Workshop collection preview and editable local playset import.
//!
//! Public collection members come from the same Steam Community detail HTML
//! that the Workshop page already uses. No part of this module starts
//! Steamworks or changes a subscription. A playset is written only by the
//! explicit confirmed import call.

use crate::contracts::{AppResult, ErrorKind, GameInstallation, ModEntry, PlaySet, PlaySetMod};
use crate::contracts::AppError;
use crate::mods;
use crate::playsets::PlaySetService;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const COLLECTION_REQUEST_TIMEOUT: u64 = 12;
const MAX_COLLECTION_MEMBERS: usize = 500;
const COLLECTION_DETAIL_WORKERS: usize = 4;
const COLLECTION_DETAIL_BUDGET: Duration = Duration::from_secs(24);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CollectionMemberState {
    Installed,
    Missing,
    OtherGame,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectionDependency {
    pub id: String,
    pub title: String,
    /// Local Mod-group identity when this public dependency resolves to stock.
    pub installed_id: Option<String>,
    /// Always true: each row came from the public member detail dependency list.
    pub verified: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectionMember {
    pub id: String,
    pub title: String,
    pub creator: String,
    pub preview_url: String,
    pub description: String,
    pub state: CollectionMemberState,
    pub local_mod_id: Option<String>,
    pub dependencies: Vec<CollectionDependency>,
    pub app_id_conflict: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectionPreview {
    pub id: String,
    pub app_id: u32,
    pub title: String,
    pub creator: String,
    pub members: Vec<CollectionMember>,
    pub source: String,
    pub warning: Option<String>,
    pub installed_count: usize,
    pub missing_count: usize,
    pub verified_dependencies: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectionImportResult {
    pub playset: PlaySet,
    pub imported_members: usize,
    pub imported_dependencies: usize,
    pub missing: Vec<String>,
    pub unresolved_dependencies: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectionPlaysetPlan {
    pub play_set_name: String,
    pub plan: Vec<PlaySetMod>,
    pub missing: Vec<String>,
    pub verified_dependencies: usize,
    pub unresolved_dependencies: Vec<String>,
}

impl CollectionPreview {
    pub fn installed_count(&self) -> usize {
        self.installed_count
    }

    pub fn missing_count(&self) -> usize {
        self.missing_count
    }
}

/// Extract a collection ID from a pasted URL or raw Steam published file id.
pub fn parse_collection_input(input: &str) -> AppResult<String> {
    let raw = input.trim().trim_matches(['"', '\'', '<', '>']);
    if raw.is_empty() {
        return Err(invalid("请输入 Steam 合集链接或 ID"));
    }
    let candidate = if raw.chars().all(|ch| ch.is_ascii_digit()) {
        raw.to_string()
    } else {
        extract_steam_query_id(raw).ok_or_else(|| invalid("无法识别 Steam 合集链接中的 ID"))?
    };
    candidate
        .parse::<u64>()
        .ok()
        .filter(|id| *id != 0)
        .map(|id| id.to_string())
        .ok_or_else(|| invalid("Steam 合集 ID 无效"))
}

fn extract_steam_query_id(raw: &str) -> Option<String> {
    let without_fragment = raw.split('#').next()?.trim();
    let (base, query) = without_fragment.split_once('?')?;
    let host_and_path = base
        .strip_prefix("https://")
        .or_else(|| base.strip_prefix("http://"))?;
    let (host, path) = host_and_path.split_once('/')?;
    if !(host.eq_ignore_ascii_case("steamcommunity.com")
        || host.to_ascii_lowercase().ends_with(".steamcommunity.com"))
    {
        return None;
    }
    if !(path.starts_with("sharedfiles/filedetails")
        || path.starts_with("workshop/filedetails"))
    {
        return None;
    }
    query
        .split('&')
        .filter_map(|part| part.split_once('='))
        .find_map(|(key, value)| {
            key.eq_ignore_ascii_case("id")
                .then(|| value.trim().trim_end_matches('/').to_string())
                .filter(|value| !value.is_empty() && value.chars().all(|ch| ch.is_ascii_digit()))
        })
}

/// Fetch a public collection and each member's public detail, then reconcile
/// them with freshly scanned local stock. Blocking network and disk I/O, so
/// callers run this directly on a background executor.
pub fn load_preview(
    app_id: u32,
    input: &str,
    game: &GameInstallation,
    cache_root: &Path,
) -> AppResult<CollectionPreview> {
    let id = parse_collection_input(input)?;
    let result = crate::workshop::online::detail(
        app_id,
        &id,
        cache_root,
        COLLECTION_REQUEST_TIMEOUT,
    )?;
    let detail = result.value;
    if detail.collection_items.is_empty() {
        return Err(invalid(
            "这条 Steam 公开内容不是可导入的合集，或当前页面未列出合集成员",
        ));
    }
    let local_mods = mods::scan_mods(game, &[])?;
    let local_by_workshop = local_mods_by_workshop_id(&local_mods);
    let mut member_details = HashMap::new();
    let mut warnings = Vec::new();
    if let Some(warning) = result.warning {
        warnings.push(warning);
    }
    let members = &detail.collection_items[..detail.collection_items.len().min(MAX_COLLECTION_MEMBERS)];
    let deadline = Instant::now() + COLLECTION_DETAIL_BUDGET;
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..COLLECTION_DETAIL_WORKERS.min(members.len()))
            .map(|_| scope.spawn(|| {
                let mut loaded = Vec::new();
                while Instant::now() < deadline {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(member) = members.get(index) else { break };
                    if let Ok(fetched) = crate::workshop::online::detail(
                        app_id, &member.id, cache_root, COLLECTION_REQUEST_TIMEOUT,
                    ) {
                        loaded.push((member.id.clone(), fetched.value));
                    }
                }
                loaded
            }))
            .collect();
        for worker in workers {
            if let Ok(loaded) = worker.join() {
                member_details.extend(loaded);
            }
        }
    });
    let unverified = members.len().saturating_sub(member_details.len());
    if unverified > 0 {
        warnings.push(format!("{unverified} 项未能核实依赖，仍会显示合集成员和本地安装状态。"));
    }
    Ok(reconcile_preview(
        app_id,
        &id,
        detail.item.title.clone(),
        detail.item.creator.clone(),
        &detail.collection_items,
        &local_by_workshop,
        &member_details,
        result.source.clone(),
        (!warnings.is_empty()).then(|| warnings.join("；")),
    ))
}

/// Reconcile collected public rows with the local stock. Detail metadata is
/// kept explicit so a failed detail request still exposes the public member as
/// missing instead of fabricating an installed state.
#[allow(clippy::too_many_arguments)]
pub fn reconcile_preview(
    app_id: u32,
    collection_id: &str,
    title: String,
    creator: String,
    collection_items: &[crate::workshop::online::RelatedItem],
    local_by_workshop: &HashMap<String, Vec<&ModEntry>>,
    details: &HashMap<String, crate::workshop::online::WorkshopDetail>,
    source: String,
    warning: Option<String>,
) -> CollectionPreview {
    let members = collection_items
        .iter()
        .filter(|item| item.id != collection_id)
        .map(|row| {
            let detail = details.get(&row.id);
            let detail_item = detail.map(|value| &value.item);
            let local_mod_id = local_by_workshop
                .get(&row.id)
                .and_then(|entries| entries.first())
                .map(|entry| entry.id.clone());
            let app_id_conflict = detail_item
                .map(|item| item.app_id)
                .filter(|found| *found != app_id);
            let state = if local_mod_id.is_some() {
                CollectionMemberState::Installed
            } else if app_id_conflict.is_some() {
                CollectionMemberState::OtherGame
            } else {
                CollectionMemberState::Missing
            };
            let dependencies = detail
                .map(|value| {
                    let rows: Vec<(String, String)> = if !value.dependencies.is_empty() {
                        value
                            .dependencies
                            .iter()
                            .map(|dependency| (dependency.id.clone(), dependency.title.clone()))
                            .collect()
                    } else {
                        value
                            .item
                            .dependency_ids
                            .iter()
                            .map(|dependency| (dependency.clone(), String::new()))
                            .collect()
                    };
                    rows.into_iter()
                        .filter(|(dependency_id, _)| dependency_id != &row.id)
                        .map(|(dependency_id, dependency_title)| {
                            let local = local_by_workshop.get(&dependency_id);
                            CollectionDependency {
                                installed_id: local
                                    .and_then(|rows| rows.first())
                                    .map(|entry| entry.id.clone()),
                                title: if dependency_title.trim().is_empty() {
                                    local
                                        .and_then(|rows| rows.first())
                                        .map(|entry| entry.name.clone())
                                        .unwrap_or_else(|| format!("Workshop #{dependency_id}"))
                                } else {
                                    dependency_title
                                },
                                id: dependency_id,
                                verified: true,
                            }
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            CollectionMember {
                id: row.id.clone(),
                title: detail_item
                    .map(|item| item.title.trim().to_owned())
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| row.title.clone()),
                creator: detail_item
                    .map(|item| item.creator.clone())
                    .unwrap_or_default(),
                preview_url: detail_item
                    .map(|item| item.preview_url.clone())
                    .filter(|value| !value.is_empty())
                    .or_else(|| row.preview_url.clone())
                    .unwrap_or_default(),
                description: detail_item
                    .map(|item| item.description.clone())
                    .unwrap_or_default(),
                state,
                local_mod_id,
                dependencies,
                app_id_conflict,
            }
        })
        .collect::<Vec<_>>();
    let installed_count = members
        .iter()
        .filter(|member| member.state == CollectionMemberState::Installed)
        .count();
    let missing_count = members
        .iter()
        .filter(|member| member.state != CollectionMemberState::Installed)
        .count();
    let verified_dependencies = members
        .iter()
        .flat_map(|member| &member.dependencies)
        .filter(|dependency| dependency.verified)
        .count();
    CollectionPreview {
        id: collection_id.to_string(),
        app_id,
        title,
        creator,
        members,
        source,
        warning,
        installed_count,
        missing_count,
        verified_dependencies,
    }
}

fn local_mods_by_workshop_id(local_mods: &[ModEntry]) -> HashMap<String, Vec<&ModEntry>> {
    let mut by_workshop: HashMap<String, Vec<&ModEntry>> = HashMap::new();
    for entry in local_mods {
        if let Some(id) = entry
            .workshop_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            by_workshop.entry(id.to_string()).or_default().push(entry);
        } else if let Some(id) = entry
            .id
            .strip_prefix("mod/ugc_")
            .and_then(|id| id.strip_suffix(".mod"))
        {
            by_workshop.entry(id.to_string()).or_default().push(entry);
        }
    }
    by_workshop
}

/// Resolve the editable local playset plan. Collection members remain in
/// server order; installed dependencies not already present are appended once.
pub fn build_import_plan(preview: &CollectionPreview) -> CollectionPlaysetPlan {
    let mut mod_ids = Vec::new();
    let mut seen = HashSet::new();
    let mut missing = Vec::new();
    let mut unresolved_dependencies = Vec::new();
    for member in &preview.members {
        if let Some(local_id) = member.local_mod_id.as_deref() {
            if seen.insert(local_id.to_ascii_lowercase()) {
                mod_ids.push(local_id.to_string());
            }
        } else {
            missing.push(member.id.clone());
        }
    }
    for member in &preview.members {
        for dependency in &member.dependencies {
            if let Some(local_id) = dependency.installed_id.as_deref() {
                if seen.insert(local_id.to_ascii_lowercase()) {
                    mod_ids.push(local_id.to_string());
                }
            } else {
                unresolved_dependencies.push(dependency.id.clone());
            }
        }
    }
    unresolved_dependencies.sort();
    unresolved_dependencies.dedup();
    let plan = mod_ids
        .into_iter()
        .enumerate()
        .map(|(position, mod_id)| PlaySetMod {
            mod_id,
            enabled: true,
            position,
        })
        .collect();
    CollectionPlaysetPlan {
        play_set_name: unique_collection_name(&preview.title, &preview.id),
        plan,
        missing,
        verified_dependencies: preview.verified_dependencies,
        unresolved_dependencies,
    }
}

fn unique_collection_name(title: &str, id: &str) -> String {
    let title = title.trim();
    if title.is_empty() {
        format!("Steam 合集 {id}")
    } else {
        title.chars().take(120).collect()
    }
}

/// Create a new editable local playset in one store transaction. Existing
/// playsets are never modified or activated, no game load file is written and
/// no Steam subscription is touched.
pub fn import_preview(
    service: &PlaySetService,
    game: &GameInstallation,
    preview: &CollectionPreview,
    name: &str,
) -> AppResult<CollectionImportResult> {
    let plan = build_import_plan(preview);
    let desired_name = if name.trim().is_empty() {
        plan.play_set_name
    } else {
        name.trim().chars().take(200).collect()
    };
    let existing = service.list_for_game(&game.id)?;
    let desired_name = available_name(&desired_name, &existing);
    let imported_dependencies = plan.plan.len().saturating_sub(preview.installed_count);
    let playset = service.create_from_plan(&game.id, &desired_name, plan.plan)?;
    Ok(CollectionImportResult {
        playset,
        imported_members: preview.installed_count,
        imported_dependencies,
        missing: plan.missing,
        unresolved_dependencies: plan.unresolved_dependencies,
    })
}

fn available_name(base: &str, existing: &[PlaySet]) -> String {
    if !existing
        .iter()
        .any(|playset| playset.name.eq_ignore_ascii_case(base))
    {
        return base.to_string();
    }
    for index in 2..1000 {
        let candidate = format!("{base} ({index})");
        if !existing
            .iter()
            .any(|playset| playset.name.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
    }
    format!("{base} ({})", crate::games::fs_util::new_uuid())
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::new(ErrorKind::InvalidData, message)
}
