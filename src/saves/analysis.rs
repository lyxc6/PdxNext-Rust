//! Bounded, read-only analysis snapshots for one save.
//!
//! The snapshot only reports values that can be verified from the save header
//! and meta section. Anything missing, encrypted, unsupported or too large to
//! inspect is returned as [`AnalysisValue::Unknown`] with a reason, never as an
//! empty value.

use super::container::{
    collect_meta_data_assignments, find_text_block_values, read_key_block_strings,
    read_key_scalar_string, read_prefix, read_save_mods, read_save_summary, sav0_body_start,
    strip_bom, SaveContainerKind, SaveModList, MAX_HEADER_BYTES, MAX_TEXT_META_BYTES,
};
use crate::contracts::AppResult;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// How many bytes of one save the analysis may read.
pub const ANALYSIS_READ_BYTES: usize = MAX_HEADER_BYTES + MAX_TEXT_META_BYTES;

/// One analyzed value: a verified string or an explicit unknown with reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnalysisValue {
    Known(String),
    Unknown(String),
}

impl AnalysisValue {
    pub fn known(value: impl Into<String>) -> Self {
        Self::Known(value.into())
    }

    pub fn unknown(reason: impl Into<String>) -> Self {
        Self::Unknown(reason.into())
    }

    pub fn is_known(&self) -> bool {
        matches!(self, Self::Known(_))
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Known(value) => Some(value),
            Self::Unknown(_) => None,
        }
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Known(_) => None,
            Self::Unknown(reason) => Some(reason),
        }
    }
}

/// Point-in-time, read-only view of one save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveAnalysis {
    pub path: PathBuf,
    pub game_id: String,
    pub container: SaveContainerKind,
    pub parse_state: String,
    pub character: AnalysisValue,
    pub realm: AnalysisValue,
    pub date: AnalysisValue,
    pub start_date: AnalysisValue,
    pub rules: AnalysisValue,
    pub history: AnalysisValue,
    pub ironman: AnalysisValue,
    pub checksum: AnalysisValue,
    pub mods: SaveModList,
    pub notes: Vec<String>,
}

/// Analyze one save. CK3 is the first supported game; other games still get
/// the container summary and mod list, with their detail fields unknown.
pub fn analyze_save(
    path: &Path,
    game_id: &str,
    container_hint: Option<SaveContainerKind>,
) -> AppResult<SaveAnalysis> {
    let summary = read_save_summary(path, container_hint)?;
    let mods = read_save_mods(path, container_hint)?;
    let mut analysis = SaveAnalysis {
        path: path.to_path_buf(),
        game_id: game_id.to_string(),
        container: summary.container,
        parse_state: summary.parse_state.clone(),
        character: AnalysisValue::unknown("尚未解析"),
        realm: AnalysisValue::unknown("尚未解析"),
        date: AnalysisValue::unknown("尚未解析"),
        start_date: AnalysisValue::unknown("尚未解析"),
        rules: AnalysisValue::unknown("尚未解析"),
        history: AnalysisValue::unknown("尚未解析"),
        ironman: AnalysisValue::unknown("尚未解析"),
        checksum: AnalysisValue::unknown("尚未解析"),
        mods,
        notes: Vec::new(),
    };
    if let Some(reason) = &summary.degrade_reason {
        analysis.notes.push(reason.clone());
    }
    if !game_id.eq_ignore_ascii_case("ck3") {
        let reason = "当前只支持 CK3 存档的详细分析";
        analysis.character = AnalysisValue::unknown(reason);
        analysis.realm = AnalysisValue::unknown(reason);
        analysis.date = AnalysisValue::unknown(reason);
        analysis.start_date = AnalysisValue::unknown(reason);
        analysis.rules = AnalysisValue::unknown(reason);
        analysis.history = AnalysisValue::unknown(reason);
        analysis.ironman = AnalysisValue::unknown(reason);
        analysis.checksum = AnalysisValue::unknown(reason);
        return Ok(analysis);
    }

    let prefix = match read_prefix(path, ANALYSIS_READ_BYTES) {
        Ok(prefix) => prefix,
        Err(reason) => {
            mark_detail_unknown(&mut analysis, &reason);
            analysis.notes.push(reason);
            return Ok(analysis);
        }
    };
    let body_start = match sav0_body_start(&prefix) {
        Ok(start) => start,
        Err(reason) => {
            let message = format!(
                "无法读取存档头：{reason}（可能已加密或不是 CK3 存档）"
            );
            mark_detail_unknown(&mut analysis, &message);
            analysis.notes.push(message);
            return Ok(analysis);
        }
    };
    let body = &prefix[body_start..];
    let text = String::from_utf8_lossy(strip_bom(body)).into_owned();
    let trimmed = text.trim_start_matches([' ', '\t', '\r', '\n', '\u{feff}']);
    let looks_text = text.contains("meta_data")
        || trimmed.starts_with("version")
        || trimmed.starts_with("meta_date");
    let text_meta = (!body.contains(&0) && looks_text).then_some(text.as_str());
    let assignments: HashMap<String, String> = text_meta
        .map(collect_meta_data_assignments)
        .unwrap_or_default();

    let scalar = |keys: &[&str]| -> Option<String> {
        for key in keys {
            if let Some(value) = assignments.get(*key) {
                let value = value.trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
            if let Some(value) = read_key_scalar_string(body, key) {
                let value = value.trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
        None
    };
    let block = |keys: &[&str]| -> Option<Vec<String>> {
        for key in keys {
            if let Some(values) = text_meta.and_then(|text| find_text_block_values(text, key)) {
                return Some(values);
            }
            let (found, values) = read_key_block_strings(body, key);
            if found {
                return Some(values);
            }
        }
        None
    };

    if summary.parse_state == "ok" {
        let character_name = summary.player.trim();
        let character_id = scalar(&["player_character", "meta_player_character"]);
        analysis.character = match (character_name, character_id) {
            ("", Some(id)) => AnalysisValue::known(format!("#{id}")),
            ("", None) => AnalysisValue::unknown("元数据没有玩家角色"),
            (name, Some(id)) => AnalysisValue::known(format!("{name} · #{id}")),
            (name, None) => AnalysisValue::known(name.to_string()),
        };
    } else {
        let reason = "存档解析降级，无法验证角色、领地或日期";
        analysis.character = AnalysisValue::unknown(reason);
        analysis.realm = AnalysisValue::unknown(reason);
        analysis.date = AnalysisValue::unknown(reason);
    }

    let mut realm_parts: Vec<String> = Vec::new();
    if !summary.country.trim().is_empty() {
        realm_parts.push(summary.country.trim().to_string());
    }
    if let Some(title) = scalar(&["meta_title_name", "title_name"]) {
        if !realm_parts.iter().any(|part| part == &title) {
            realm_parts.push(title);
        }
    }
    if summary.parse_state == "ok" {
        analysis.realm = if realm_parts.is_empty() {
            AnalysisValue::unknown("元数据没有领地或国家")
        } else {
            AnalysisValue::known(realm_parts.join(" · "))
        };

        analysis.date = match non_empty(&summary.in_game_date) {
            Some(date) => AnalysisValue::known(date),
            None => AnalysisValue::unknown("元数据没有游戏日期"),
        };
    }
    analysis.start_date = scalar(&["game_start_date", "start_date", "meta_start_date"])
        .map(AnalysisValue::Known)
        .unwrap_or_else(|| AnalysisValue::unknown("元数据没有开局日期"));
    analysis.rules = match block(&["game_rules", "meta_game_rules", "rules"]) {
        Some(values) if values.is_empty() => {
            AnalysisValue::unknown("规则块存在，但只读快照没有解析出可验证条目")
        }
        Some(values) => AnalysisValue::known(
            values
                .into_iter()
                .take(8)
                .collect::<Vec<_>>()
                .join(" · "),
        ),
        None => AnalysisValue::unknown("元数据没有游戏规则块"),
    };
    analysis.history = AnalysisValue::unknown("历史明细不在有界只读快照内");
    analysis.ironman = if summary.parse_state == "ok" {
        AnalysisValue::known(if summary.ironman { "是" } else { "否" })
    } else {
        AnalysisValue::unknown("解析降级，无法确认铁人状态")
    };
    analysis.checksum = scalar(&["checksum", "meta_checksum", "save_checksum"])
        .map(AnalysisValue::Known)
        .unwrap_or_else(|| AnalysisValue::unknown("元数据没有校验和"));
    Ok(analysis)
}

fn non_empty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn mark_detail_unknown(analysis: &mut SaveAnalysis, reason: &str) {
    analysis.character = AnalysisValue::unknown(reason);
    analysis.realm = AnalysisValue::unknown(reason);
    analysis.date = AnalysisValue::unknown(reason);
    analysis.start_date = AnalysisValue::unknown(reason);
    analysis.rules = AnalysisValue::unknown(reason);
    analysis.history = AnalysisValue::unknown(reason);
    analysis.ironman = AnalysisValue::unknown(reason);
    analysis.checksum = AnalysisValue::unknown(reason);
}
