//! Deterministic load-order sorting.
//!
//! The footprint mode mirrors the baseline rules: classify each mod by how many
//! vanilla gameplay files it overrides, respect declared dependencies, and use
//! Kahn topological ordering with tier / original index priority. Dependencies
//! or alphabetical modes are also available for simpler user choices.

use super::{dependencies_for, descriptor};
use crate::contracts::{GameInstallation, ModEntry};
use crate::games::fs_util;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoSortMode {
    Footprint,
    Dependencies,
    Alphabetical,
}

impl AutoSortMode {
    pub fn parse_label(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "footprint" | "smart" | "auto" => Some(Self::Footprint),
            "dependencies" | "dependency" => Some(Self::Dependencies),
            "alphabetical" | "name" => Some(Self::Alphabetical),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoSortMove {
    pub mod_id: String,
    pub from: usize,
    pub to: usize,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoSortReport {
    pub ordered_ids: Vec<String>,
    pub warnings: Vec<String>,
    pub moves: Vec<AutoSortMove>,
}

#[derive(Clone, Debug, Default)]
struct Footprint {
    all_files: HashSet<String>,
    added_files: HashSet<String>,
    cover_count: usize,
    gfx_ratio: f64,
    loc_ratio: f64,
}

fn normalize_relative(path: &str) -> String {
    let mut normalized = path.replace('\\', "/").to_ascii_lowercase();
    while let Some(stripped) = normalized.strip_prefix("./") {
        normalized = stripped.to_string();
    }
    if let Some(stripped) = normalized.strip_prefix("replace/") {
        normalized = stripped.to_string();
    }
    normalized
}

fn is_garbage(relative: &str) -> bool {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    name == "desktop.ini"
        || name == "thumbs.db"
        || name == ".ds_store"
        || relative.starts_with(".git/")
        || relative.starts_with(".metadata/")
        || name.ends_with(".tmp")
}

fn collect_files(root: &Path, limit: usize) -> HashSet<String> {
    let mut files = HashSet::new();
    if !root.is_dir() {
        return files;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if files.len() > limit {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file() {
                if let Ok(relative) = path.strip_prefix(root) {
                    let key = normalize_relative(&relative.to_string_lossy());
                    if !is_garbage(&key) {
                        files.insert(key);
                    }
                }
            }
        }
    }
    files
}

fn gameplay_path(relative: &str) -> bool {
    [
        "common/",
        "events/",
        "history/",
        "gui/",
        "map_data/",
        "data_binding/",
    ]
    .iter()
    .any(|prefix| relative.starts_with(prefix))
}

fn under_replace_path(relative: &str, replace_paths: &[String]) -> bool {
    replace_paths.iter().any(|prefix| {
        let prefix = normalize_relative(prefix);
        !prefix.is_empty()
            && (relative == prefix.trim_end_matches('/')
                || relative.starts_with(&format!("{}/", prefix.trim_end_matches('/'))))
    })
}

fn descriptor_data_for(
    game: Option<&GameInstallation>,
    entry: &ModEntry,
) -> descriptor::DescriptorData {
    if let Some(game) = game {
        if let Some(path) = super::descriptor_path_for(game, entry) {
            if let Ok(text) = fs_util::read_text(&path) {
                if let Ok(data) = descriptor::parse(&text) {
                    return data;
                }
            }
        }
    }
    if let Some(dir) = entry.path.as_deref() {
        let metadata = dir.join(".metadata").join("metadata.json");
        if metadata.is_file() {
            if let Ok(text) = fs_util::read_text(&metadata) {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                    let mut data = descriptor::DescriptorData::default();
                    if let Some(tags) = value.get("tags").and_then(|tags| tags.as_array()) {
                        data.tags = tags
                            .iter()
                            .filter_map(|tag| tag.as_str().map(str::to_string))
                            .collect();
                    }
                    if let Some(rels) = value.get("relationships").and_then(|rels| rels.as_array())
                    {
                        for rel in rels {
                            if rel.get("rel_type").and_then(|v| v.as_str()) == Some("dependency") {
                                if let Some(id) = rel.get("id").and_then(|v| v.as_str()) {
                                    data.dependencies.push(id.to_string());
                                }
                            }
                        }
                    }
                    return data;
                }
            }
        }
        let descriptor_path = dir.join("descriptor.mod");
        if descriptor_path.is_file() {
            if let Ok(text) = fs_util::read_text(&descriptor_path) {
                if let Ok(data) = descriptor::parse(&text) {
                    return data;
                }
            }
        }
    }
    descriptor::DescriptorData::default()
}

fn compute_footprint(
    vanilla: &HashSet<String>,
    path: Option<&Path>,
    replace_paths: &[String],
) -> Footprint {
    let Some(path) = path else {
        return Footprint::default();
    };
    if path.is_file() {
        // Compressed mods are represented by their archive path; without a zip
        // reader we can still report the archive as one additive footprint.
        let mut all_files = HashSet::new();
        all_files.insert(
            path.file_name()
                .map(|name| name.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_else(|| "archive".to_string()),
        );
        return Footprint {
            added_files: all_files.clone(),
            all_files,
            ..Footprint::default()
        };
    }
    let all_files = collect_files(path, 100_000);
    let total = all_files.len().max(1);
    let mut added_files = HashSet::new();
    let mut cover_count = 0usize;
    let mut gfx_count = 0usize;
    let mut loc_count = 0usize;
    for file in &all_files {
        if file.starts_with("gfx/") {
            gfx_count += 1;
        }
        if file.starts_with("localisation/") || file.starts_with("localization/") {
            loc_count += 1;
        }
        let covers_vanilla = vanilla.contains(file);
        if covers_vanilla && gameplay_path(file) {
            cover_count += 1;
        }
        if under_replace_path(file, replace_paths) {
            cover_count += 1;
        } else if !covers_vanilla {
            added_files.insert(file.clone());
        }
    }
    Footprint {
        all_files,
        added_files,
        cover_count,
        gfx_ratio: gfx_count as f64 / total as f64,
        loc_ratio: loc_count as f64 / total as f64,
    }
}

fn has_patch_marker(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    for marker in ["兼容", "补丁", "汉化", "翻译", "中文化"] {
        if name.contains(marker) {
            return true;
        }
    }
    for marker in [
        "compatch",
        "compatibility",
        "patch",
        "fix",
        "translation",
        "localization",
    ] {
        let bytes = lower.as_bytes();
        let mut from = 0usize;
        while let Some(offset) = lower[from..].find(marker) {
            let start = from + offset;
            let end = start + marker.len();
            let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
            let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
            if left_ok && right_ok {
                return true;
            }
            from = end;
        }
    }
    false
}

fn tier_for(name: &str, footprint: &Footprint) -> u8 {
    let total = footprint.all_files.len();
    let cover = footprint.cover_count;
    let overhaul = cover >= 200 || (total >= 1000 && cover >= 50);
    if overhaul {
        return 0;
    }
    if footprint.loc_ratio >= 0.8 && total > 0 {
        return 7;
    }
    if has_patch_marker(name) {
        return 6;
    }
    if (51..200).contains(&cover) {
        return 1;
    }
    if (11..=50).contains(&cover) {
        return 2;
    }
    if footprint.gfx_ratio >= 0.8 && cover == 0 {
        return 3;
    }
    if cover == 0 || (total > 200 && cover <= 10) {
        return 4;
    }
    if (1..=10).contains(&cover) && total <= 200 {
        return 5;
    }
    4
}

fn tier_label(tier: u8) -> &'static str {
    match tier {
        0 => "大型重构先加载",
        1 => "大量修改",
        2 => "中量修改",
        3 => "仅美化",
        4 => "纯新增",
        5 => "微调",
        6 => "补丁/兼容",
        _ => "本地化",
    }
}

fn build_vanilla(game: Option<&GameInstallation>, warnings: &mut Vec<String>) -> HashSet<String> {
    let Some(game) = game else {
        warnings.push("未提供游戏安装目录，按无原版索引降级排序".to_string());
        return HashSet::new();
    };
    let root = game.install_root.join("game");
    if !root.is_dir() {
        let alt = game.install_root.clone();
        let files = collect_files(&alt, 100_000);
        if files.is_empty() {
            warnings.push("原版内容目录缺失，所有 mod 退化为纯新增".to_string());
        }
        return files;
    }
    let files = collect_files(&root, 100_000);
    if files.is_empty() {
        warnings.push("原版内容目录为空，所有 mod 退化为纯新增".to_string());
    }
    files
}

fn resolve_dependency_target(token: &str, rows: &[ModEntry]) -> Option<usize> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let numeric = lower
        .trim_start_matches("mod/ugc_")
        .trim_end_matches(".mod");
    rows.iter().position(|row| {
        row.workshop_id
            .as_deref()
            .map(|id| id.eq_ignore_ascii_case(numeric))
            .unwrap_or(false)
            || row.id.eq_ignore_ascii_case(trimmed)
            || row.name.eq_ignore_ascii_case(trimmed)
            || row
                .id
                .eq_ignore_ascii_case(&format!("mod/ugc_{trimmed}.mod"))
    })
}

fn topo_sort(
    rows: &[ModEntry],
    tiers: &[u8],
    edges: &[(usize, usize, String)],
    warnings: &mut Vec<String>,
    reason_for: &dyn Fn(usize) -> String,
) -> Vec<usize> {
    let count = rows.len();
    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut indegree = vec![0usize; count];
    let mut seen_edges = HashSet::new();
    for (from, to, _) in edges {
        if from == to || !seen_edges.insert((*from, *to)) {
            continue;
        }
        adjacency[*from].push(*to);
        indegree[*to] += 1;
    }
    let mut heap = BinaryHeap::new();
    for index in 0..count {
        if indegree[index] == 0 {
            heap.push(Reverse((tiers[index], index)));
        }
    }
    let mut ordered = Vec::with_capacity(count);
    let mut remaining: BTreeSet<usize> = (0..count).collect();
    while ordered.len() < count {
        let Some(Reverse((_, index))) = heap.pop() else {
            // Break dependency cycle deterministically using the best tier/index.
            let Some(&index) = remaining.iter().min_by_key(|idx| (tiers[**idx], **idx)) else {
                break;
            };
            warnings.push(format!("依赖成环，已强制打破：{}", rows[index].name));
            heap.push(Reverse((tiers[index], index)));
            continue;
        };
        if !remaining.remove(&index) {
            continue;
        }
        ordered.push(index);
        for &next in &adjacency[index] {
            indegree[next] = indegree[next].saturating_sub(1);
            if indegree[next] == 0 {
                heap.push(Reverse((tiers[next], next)));
            }
        }
    }
    let _ = reason_for;
    ordered
}

fn sort_report(
    game: Option<&GameInstallation>,
    rows: &[ModEntry],
    mode: AutoSortMode,
) -> AutoSortReport {
    let mut report = AutoSortReport::default();
    if rows.is_empty() {
        return report;
    }
    let original_positions: HashMap<&str, usize> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| (row.id.as_str(), index))
        .collect();
    let ordered_indices: Vec<usize> = match mode {
        AutoSortMode::Alphabetical => {
            let mut indices: Vec<usize> = (0..rows.len()).collect();
            indices.sort_by(|left, right| {
                rows[*left]
                    .name
                    .to_ascii_lowercase()
                    .cmp(&rows[*right].name.to_ascii_lowercase())
                    .then_with(|| left.cmp(right))
            });
            indices
        }
        AutoSortMode::Dependencies => {
            let mut edges = Vec::new();
            for (index, row) in rows.iter().enumerate() {
                let deps = game
                    .map(|game| dependencies_for(game, row))
                    .unwrap_or_default();
                for dep in deps {
                    if let Some(target) = resolve_dependency_target(&dep, rows) {
                        if target != index {
                            edges.push((target, index, "声明依赖".to_string()));
                        }
                    }
                }
            }
            let tiers = vec![0u8; rows.len()];
            topo_sort(rows, &tiers, &edges, &mut report.warnings, &|_| {
                String::new()
            })
        }
        AutoSortMode::Footprint => {
            let vanilla = build_vanilla(game, &mut report.warnings);
            let mut footprints = Vec::with_capacity(rows.len());
            let mut tiers = Vec::with_capacity(rows.len());
            for row in rows {
                let data = descriptor_data_for(game, row);
                let footprint = compute_footprint(
                    &vanilla,
                    row.path.as_deref().or(row.archive_path.as_deref()),
                    &data.replace_paths,
                );
                if footprint.all_files.is_empty() {
                    report
                        .warnings
                        .push(format!("{} 未扫描到文件（空足迹）", row.name));
                }
                tiers.push(tier_for(&row.name, &footprint));
                footprints.push(footprint);
            }
            let mut edges: Vec<(usize, usize, String)> = Vec::new();
            for (index, row) in rows.iter().enumerate() {
                let deps = game
                    .map(|game| dependencies_for(game, row))
                    .unwrap_or_default();
                for dep in deps {
                    if let Some(target) = resolve_dependency_target(&dep, rows) {
                        if target != index {
                            edges.push((target, index, "声明依赖".to_string()));
                        }
                    }
                }
            }
            // Derived patch edges and same-tier overlap.
            for left in 0..rows.len() {
                for right in (left + 1)..rows.len() {
                    let shared_added = footprints[left]
                        .added_files
                        .intersection(&footprints[right].added_files)
                        .count();
                    if shared_added > 0 {
                        let left_patch = has_patch_marker(&rows[left].name);
                        let right_patch = has_patch_marker(&rows[right].name);
                        if left_patch != right_patch {
                            let (base, patch) = if left_patch {
                                (right, left)
                            } else {
                                (left, right)
                            };
                            edges.push((base, patch, "共享新增文件的衍生补丁".to_string()));
                        } else if tiers[left] != tiers[right] {
                            if report.warnings.len() < 60 {
                                report.warnings.push(format!(
                                    "{} 与 {} 共享新增文件，按层位决定先后",
                                    rows[left].name, rows[right].name
                                ));
                            }
                        } else if tiers[left] == tiers[right] {
                            let left_subset = footprints[left]
                                .added_files
                                .is_subset(&footprints[right].added_files);
                            let right_subset = footprints[right]
                                .added_files
                                .is_subset(&footprints[left].added_files);
                            if left_subset && !right_subset {
                                edges.push((right, left, "同层包含关系".to_string()));
                            } else if right_subset && !left_subset {
                                edges.push((left, right, "同层包含关系".to_string()));
                            } else if report.warnings.len() < 60 {
                                report.warnings.push(format!(
                                    "{} 与 {} 同层且共享新增文件，保持现有相对顺序",
                                    rows[left].name, rows[right].name
                                ));
                            }
                        }
                    }
                }
            }
            topo_sort(rows, &tiers, &edges, &mut report.warnings, &|index| {
                tier_label(tiers[index]).to_string()
            })
        }
    };
    for (new_position, row_index) in ordered_indices.iter().enumerate() {
        let row = &rows[*row_index];
        report.ordered_ids.push(row.id.clone());
        if let Some(old_position) = original_positions.get(row.id.as_str()) {
            if *old_position != new_position {
                report.moves.push(AutoSortMove {
                    mod_id: row.id.clone(),
                    from: *old_position,
                    to: new_position,
                    reason: match mode {
                        AutoSortMode::Alphabetical => "按名称排序".to_string(),
                        AutoSortMode::Dependencies => "依赖顺序".to_string(),
                        AutoSortMode::Footprint => "文件足迹 / 依赖".to_string(),
                    },
                });
            }
        }
    }
    report.warnings.sort();
    report.warnings.dedup();
    report
}

pub fn compute_auto_sort_report(
    game: Option<&GameInstallation>,
    rows: &[ModEntry],
    mode: AutoSortMode,
) -> AutoSortReport {
    sort_report(game, rows, mode)
}

pub fn compute_auto_sort(rows: &[ModEntry], mode: AutoSortMode) -> Vec<ModEntry> {
    let game = crate::games::discover_games().ok().and_then(|games| {
        rows.first().and_then(|row| {
            games
                .into_iter()
                .find(|game| game.id.eq_ignore_ascii_case(&row.game_id))
        })
    });
    compute_auto_sort_for_game(game.as_ref(), rows, mode)
}

pub fn compute_auto_sort_for_game(
    game: Option<&GameInstallation>,
    rows: &[ModEntry],
    mode: AutoSortMode,
) -> Vec<ModEntry> {
    let report = sort_report(game, rows, mode);
    let by_id: HashMap<&str, &ModEntry> = rows.iter().map(|row| (row.id.as_str(), row)).collect();
    let mut ordered: Vec<ModEntry> = report
        .ordered_ids
        .iter()
        .filter_map(|id| by_id.get(id.as_str()).map(|row| (*row).clone()))
        .collect();
    // Defensive: if an unexpected duplicate caused a missing row, keep input tail.
    let present: HashSet<String> = ordered.iter().map(|row| row.id.clone()).collect();
    for row in rows {
        if !present.contains(&row.id) {
            ordered.push(row.clone());
        }
    }
    ordered
}

#[allow(dead_code)]
fn _unused_path(_path: &PathBuf) -> &Path {
    _path
}
