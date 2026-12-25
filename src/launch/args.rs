//! Structured catalogue of legal, official/engine launch options and layered composition.
//!
//! Only well-known Clausewitz / Paradox engine flags are listed here. Nothing in
//! this module injects cracks, DLL overrides, or licence/auth bypass switches.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use super::CONTINUE_LAST_SAVE_ARG;

/// Mutual-exclusion group keys stored in [`LaunchArgsSelection::choices`].
pub const NETWORK_GROUP: &str = "network";
pub const RENDERER_GROUP: &str = "renderer";
pub const WINDOW_MODE_GROUP: &str = "window_mode";

/// How confidently an option is known for Paradox games.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgSource {
    /// Confirmed locally in `launcher-settings.json` or the game binary.
    Verified,
    /// Common Clausewitz / engine flag; exact support varies by game and version.
    Common,
}

impl ArgSource {
    pub fn label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (Self::Verified, true) => "已核实",
            (Self::Verified, false) => "Verified",
            (Self::Common, true) => "通用",
            (Self::Common, false) => "Common",
        }
    }
}

/// Visual / semantic section of the option catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchArgCategory {
    Debug,
    Network,
    Display,
}

/// One standalone boolean toggle mapped to a fixed flag.
#[derive(Clone, Copy, Debug)]
pub struct ToggleArgSpec {
    pub id: &'static str,
    pub flag: &'static str,
    pub category: LaunchArgCategory,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub desc_zh: &'static str,
    pub desc_en: &'static str,
    pub source: ArgSource,
}

/// One choice inside a mutual-exclusion group (`flag: None` means default).
#[derive(Clone, Copy, Debug)]
pub struct MutexOptionSpec {
    pub value: &'static str,
    pub flag: Option<&'static str>,
    pub label_zh: &'static str,
    pub label_en: &'static str,
}

/// A mutual-exclusion group: at most one option is emitted.
#[derive(Clone, Copy, Debug)]
pub struct MutexGroupSpec {
    pub key: &'static str,
    pub category: LaunchArgCategory,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub desc_zh: &'static str,
    pub desc_en: &'static str,
    pub source: ArgSource,
    pub options: &'static [MutexOptionSpec],
}

/// Game-specific availability and explanation for a network backend choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetworkOptionSupport {
    pub supported: bool,
    pub source: ArgSource,
    pub note_zh: &'static str,
    pub note_en: &'static str,
}

pub const TOGGLE_ARGS: &[ToggleArgSpec] = &[
    ToggleArgSpec {
        id: "debug_mode",
        flag: "-debug_mode",
        category: LaunchArgCategory::Debug,
        label_zh: "调试模式 (-debug_mode)",
        label_en: "Debug mode (-debug_mode)",
        desc_zh: "通用：经典 Clausewitz 调试提示与控制台支持；不同作品的控制台快捷键可能不同。",
        desc_en: "Common: classic Clausewitz debug tooltips and console support; console hotkeys vary by title.",
        source: ArgSource::Common,
    },
    ToggleArgSpec {
        id: "nolauncher",
        flag: "-nolauncher",
        category: LaunchArgCategory::Debug,
        label_zh: "跳过启动器 (-nolauncher)",
        label_en: "Skip launcher (-nolauncher)",
        desc_zh: "通用：跳过 Paradox Launcher 直接启动本体；若目标路径已是游戏 exe，作用有限。",
        desc_en: "Common: bypass Paradox Launcher and start the binary directly; limited effect if exe already points to the binary.",
        source: ArgSource::Common,
    },
    ToggleArgSpec {
        id: "crash_data_log",
        flag: "-crash_data_log",
        category: LaunchArgCategory::Debug,
        label_zh: "崩溃数据日志 (-crash_data_log)",
        label_en: "Crash data log (-crash_data_log)",
        desc_zh: "通用：记录更详细的崩溃诊断数据，便于排查 MOD 冲突与闪退。",
        desc_en: "Common: write extended crash diagnostics for troubleshooting mod conflicts and CTDs.",
        source: ArgSource::Common,
    },
    ToggleArgSpec {
        id: "no_vsync",
        flag: "-no_vsync",
        category: LaunchArgCategory::Display,
        label_zh: "关闭垂直同步 (-no_vsync)",
        label_en: "Disable V-Sync (-no_vsync)",
        desc_zh: "通用：禁用垂直同步；独立参数，可与渲染后端或窗口模式同时生效。",
        desc_en: "Common: disable vertical sync; standalone flag that combines with renderer and window mode.",
        source: ArgSource::Common,
    },
];

pub const MUTEX_GROUPS: &[MutexGroupSpec] = &[
    MutexGroupSpec {
        key: NETWORK_GROUP,
        category: LaunchArgCategory::Network,
        label_zh: "联机后端",
        label_en: "Network backend",
        desc_zh: "互斥组：只保留所选后端。Stellaris 默认即走 Steam，一般选「默认」即可。",
        desc_en: "Exclusive group: keeps only the selected backend. Stellaris uses Steam by default.",
        source: ArgSource::Verified,
        options: &[
            MutexOptionSpec {
                value: "",
                flag: None,
                label_zh: "默认",
                label_en: "Default",
            },
            MutexOptionSpec {
                value: "steam",
                flag: Some("-steam"),
                label_zh: "Steam",
                label_en: "Steam",
            },
            MutexOptionSpec {
                value: "nakama",
                flag: Some("-nakama"),
                label_zh: "Nakama",
                label_en: "Nakama",
            },
        ],
    },
    MutexGroupSpec {
        key: RENDERER_GROUP,
        category: LaunchArgCategory::Display,
        label_zh: "渲染后端",
        label_en: "Render backend",
        desc_zh: "互斥组：强制指定图形 API。并非每款游戏都支持全部后端，选错可能导致无法启动。",
        desc_en: "Exclusive group: force a graphics API. Not every title supports every backend.",
        source: ArgSource::Common,
        options: &[
            MutexOptionSpec {
                value: "",
                flag: None,
                label_zh: "默认",
                label_en: "Default",
            },
            MutexOptionSpec {
                value: "dx11",
                flag: Some("-dx11"),
                label_zh: "DirectX 11",
                label_en: "DirectX 11",
            },
            MutexOptionSpec {
                value: "dx12",
                flag: Some("-dx12"),
                label_zh: "DirectX 12",
                label_en: "DirectX 12",
            },
            MutexOptionSpec {
                value: "vulkan",
                flag: Some("-vulkan"),
                label_zh: "Vulkan",
                label_en: "Vulkan",
            },
            MutexOptionSpec {
                value: "opengl",
                flag: Some("-opengl"),
                label_zh: "OpenGL",
                label_en: "OpenGL",
            },
        ],
    },
    MutexGroupSpec {
        key: WINDOW_MODE_GROUP,
        category: LaunchArgCategory::Display,
        label_zh: "窗口模式",
        label_en: "Window mode",
        desc_zh: "互斥组：启动时的窗口模式，不同维度之间（如联机/渲染/调试）互不覆盖。",
        desc_en: "Exclusive group: initial window mode. Independent from network, renderer and debug flags.",
        source: ArgSource::Common,
        options: &[
            MutexOptionSpec {
                value: "",
                flag: None,
                label_zh: "默认",
                label_en: "Default",
            },
            MutexOptionSpec {
                value: "windowed",
                flag: Some("-windowed"),
                label_zh: "窗口化",
                label_en: "Windowed",
            },
            MutexOptionSpec {
                value: "borderless",
                flag: Some("-borderless"),
                label_zh: "无边框",
                label_en: "Borderless",
            },
            MutexOptionSpec {
                value: "fullscreen",
                flag: Some("-fullscreen"),
                label_zh: "全屏",
                label_en: "Fullscreen",
            },
        ],
    },
];

/// Look up a toggle specification by its stable id.
pub fn toggle_spec(id: &str) -> Option<&'static ToggleArgSpec> {
    TOGGLE_ARGS.iter().find(|spec| spec.id == id)
}

/// Look up a mutex group specification by key.
pub fn mutex_group(key: &str) -> Option<&'static MutexGroupSpec> {
    MUTEX_GROUPS.iter().find(|group| group.key == key)
}

/// Normalized structured launch option selection persisted in settings.
///
/// Values are symbolic catalog ids (never raw flag strings), so editing the
/// settings file cannot turn this structure into arbitrary flag injection.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchArgsSelection {
    /// Enabled standalone toggle ids (for example `"debug_mode"`).
    pub toggles: Vec<String>,
    /// Selected option value per mutex group key; missing or `""` means default.
    pub choices: BTreeMap<String, String>,
}

impl LaunchArgsSelection {
    pub fn is_empty(&self) -> bool {
        self.toggles.is_empty() && self.choices.values().all(|value| value.is_empty())
    }

    pub fn is_toggle_enabled(&self, id: &str) -> bool {
        self.toggles.iter().any(|item| item == id)
    }

    pub fn set_toggle(&mut self, id: &str, enabled: bool) {
        if enabled {
            if toggle_spec(id).is_some() && !self.is_toggle_enabled(id) {
                self.toggles.push(id.to_string());
            }
        } else {
            self.toggles.retain(|item| item != id);
        }
    }

    pub fn choice(&self, group: &str) -> &str {
        self.choices
            .get(group)
            .map(String::as_str)
            .unwrap_or("")
    }

    /// Select one option of a mutex group, replacing any previous selection
    /// for that group only. Other groups and toggles are left untouched.
    pub fn set_choice(&mut self, group: &str, value: &str) {
        if value.is_empty() {
            self.choices.remove(group);
        } else {
            self.choices.insert(group.to_string(), value.to_string());
        }
    }

    /// Drop unknown toggle ids, unknown groups and unknown mutex values.
    pub fn normalized(mut self) -> Self {
        let mut seen = HashSet::new();
        self.toggles
            .retain(|id| toggle_spec(id).is_some() && seen.insert(id.clone()));
        self.choices.retain(|group, value| {
            if value.is_empty() {
                return false;
            }
            mutex_group(group).is_some_and(|spec| {
                spec.options.iter().any(|option| option.value == value.as_str())
            })
        });
        self
    }
}

fn canonical_id(game_id: &str) -> String {
    let lower = game_id.trim().to_ascii_lowercase();
    match lower.as_str() {
        "vic3" => "victoria3".to_string(),
        "cs1" | "cities_v2" => "cities_skylines".to_string(),
        "cs2" => "cities_skylines_2".to_string(),
        other => other.to_string(),
    }
}

/// Availability and explanation of a network backend option for a specific game.
pub fn network_option_support(game_id: &str, value: &str) -> NetworkOptionSupport {
    let id = canonical_id(game_id);
    match value {
        "" => NetworkOptionSupport {
            supported: true,
            source: ArgSource::Common,
            note_zh: "不额外追加联机后端参数，沿用游戏默认行为。",
            note_en: "Adds no network backend flag; uses the game's own default.",
        },
        "steam" => match id.as_str() {
            "eu5" => NetworkOptionSupport {
                supported: true,
                source: ArgSource::Verified,
                note_zh: "已核实：EU5 二进制中存在独立 `-steam` 参数，可显式指定 Steam 后端。",
                note_en: "Verified: `-steam` is a standalone flag in the EU5 binary.",
            },
            "stellaris" => NetworkOptionSupport {
                supported: true,
                source: ArgSource::Common,
                note_zh: "提示：Stellaris 默认已走 Steam，通常选「默认」即可，不必显式追加 `-steam`。",
                note_en: "Note: Stellaris already uses Steam by default; Default is usually sufficient.",
            },
            "hoi4" | "eu4" => NetworkOptionSupport {
                supported: true,
                source: ArgSource::Common,
                note_zh: "该作以 Steam 联机为主；显式 `-steam` 参数名仅在部分作品二进制中核实。",
                note_en: "This title uses Steam; explicit `-steam` flag is only verified in select binaries.",
            },
            _ => NetworkOptionSupport {
                supported: true,
                source: ArgSource::Common,
                note_zh: "通用：显式 `-steam` 仅在 EU5 二进制中明确核实，其他作品建议优先用「默认」。",
                note_en: "Common: explicit `-steam` is verified in EU5; prefer Default elsewhere.",
            },
        },
        "nakama" => match id.as_str() {
            "stellaris" => NetworkOptionSupport {
                supported: true,
                source: ArgSource::Verified,
                note_zh: "已核实：Stellaris `launcher-settings.json` 的 alternativeExecutables 带 `-nakama`。",
                note_en: "Verified: Stellaris `launcher-settings.json` alternativeExecutables passes `-nakama`.",
            },
            "eu5" => NetworkOptionSupport {
                supported: true,
                source: ArgSource::Verified,
                note_zh: "已核实：EU5 二进制中存在独立 `-nakama` 参数，与 `-steam` 互斥。",
                note_en: "Verified: `-nakama` exists as a standalone flag in the EU5 binary; mutually exclusive with `-steam`.",
            },
            "ck3" | "victoria3" => NetworkOptionSupport {
                supported: true,
                source: ArgSource::Common,
                note_zh: "提示：该作内置 Nakama DLL，但未在启动配置中核实 `-nakama` 开关；无公开 `-direct_ip`/`-lan` 参数。",
                note_en: "Note: bundles Nakama DLL, but `-nakama` CLI switch is unverified; no public `-direct_ip`/`-lan` flags.",
            },
            "hoi4" | "eu4" => NetworkOptionSupport {
                supported: false,
                source: ArgSource::Verified,
                note_zh: "不支持：该游戏无 Nakama 后端（仅 Steam），不会自动插入 `-nakama`。",
                note_en: "Unsupported: this game has no Nakama backend (Steam only); `-nakama` is never inserted.",
            },
            _ => NetworkOptionSupport {
                supported: false,
                source: ArgSource::Common,
                note_zh: "未核实：当前游戏不在已确认支持 `-nakama` 的列表中，不会自动插入该参数。",
                note_en: "Unverified: this game is not on the confirmed `-nakama` list, so the flag is not inserted.",
            },
        },
        _ => NetworkOptionSupport {
            supported: false,
            source: ArgSource::Common,
            note_zh: "未知的联机后端选项。",
            note_en: "Unknown network backend option.",
        },
    }
}

/// Result of layered composition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposedLaunchArgs {
    pub args: Vec<String>,
    /// Conflict warnings (manual `extra_args` were preserved over conflicting structured mutex choices).
    pub warnings: Vec<String>,
    /// Informational notes that are not user conflicts (for example unsupported flags skipped).
    pub notes: Vec<String>,
}

fn flag_group_lookup() -> HashMap<&'static str, &'static str> {
    let mut map = HashMap::new();
    for group in MUTEX_GROUPS {
        for option in group.options {
            if let Some(flag) = option.flag {
                map.insert(flag, group.key);
            }
        }
    }
    map
}

fn is_steam_exe_args_token(token: &str) -> Option<&'static str> {
    match token {
        "-steam" => Some("-steam"),
        "-nakama" => Some("-nakama"),
        "-dx11" => Some("-dx11"),
        "-dx12" => Some("-dx12"),
        "-vulkan" => Some("-vulkan"),
        "-opengl" => Some("-opengl"),
        "-windowed" => Some("-windowed"),
        "-borderless" => Some("-borderless"),
        "-fullscreen" => Some("-fullscreen"),
        _ => None,
    }
}

/// Compose launch arguments in three non-destructive layers plus continue-save.
///
/// - Layer 1: `base_args` (`game.exe_args`, e.g. `-gdpr-compliant`). Mutex tokens
///   in base args yield to an explicit structured mutex selection.
/// - Layer 2: structured toggles + mutex selections. Different groups coexist;
///   each group contributes at most one flag, and unsupported flags for the
///   target game (such as `-nakama` on HoI4) are skipped.
/// - Layer 3: raw user `extra_args`. Preserved verbatim (deduplicated); when a
///   manual mutex token conflicts with the structured selection for the same
///   group, the manual token wins and a conflict warning is returned.
/// - Global de-duplication preserves the first occurrence of each token.
pub fn compose_launch_args(
    game_id: &str,
    base_args: &[String],
    selection: &LaunchArgsSelection,
    extra_args: &[String],
    continue_save: bool,
) -> ComposedLaunchArgs {
    let group_of_flag = flag_group_lookup();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut warnings = Vec::new();
    let mut notes = Vec::new();

    let push_unique = |token: &str, out: &mut Vec<String>, seen: &mut HashSet<String>| {
        if token.is_empty() {
            return;
        }
        if seen.insert(token.to_string()) {
            out.push(token.to_string());
        }
    };

    // Layer 1: base executable args.
    for token in base_args {
        if token.trim().is_empty() {
            continue;
        }
        if let Some(group_key) = is_steam_exe_args_token(token).and_then(|flag| group_of_flag.get(flag)) {
            let chosen = selection.choice(group_key);
            if !chosen.is_empty() {
                if let Some(group) = mutex_group(group_key) {
                    let selected_flag = group
                        .options
                        .iter()
                        .find(|option| option.value == chosen)
                        .and_then(|option| option.flag);
                    if selected_flag.is_some_and(|flag| flag != token) {
                        continue;
                    }
                }
            }
        }
        push_unique(token, &mut out, &mut seen);
    }

    // Pre-index manual mutex tokens by group so structured layer-2 can yield to manual layer-3.
    let mut manual_by_group: HashMap<&str, Vec<&str>> = HashMap::new();
    for token in extra_args {
        if let Some(flag) = is_steam_exe_args_token(token) {
            if let Some(group_key) = group_of_flag.get(flag).copied() {
                let list = manual_by_group.entry(group_key).or_default();
                if !list.contains(&token.as_str()) {
                    list.push(token.as_str());
                }
            }
        }
    }

    // Layer 2: structured toggles (in catalogue order).
    for spec in TOGGLE_ARGS {
        if selection.is_toggle_enabled(spec.id) {
            push_unique(spec.flag, &mut out, &mut seen);
        }
    }

    // Layer 2: structured mutex choices (at most one per group).
    for group in MUTEX_GROUPS {
        let chosen = selection.choice(group.key);
        if chosen.is_empty() {
            continue;
        }
        let Some(option) = group.options.iter().find(|option| option.value == chosen) else {
            continue;
        };
        let Some(flag) = option.flag else {
            continue;
        };
        if group.key == NETWORK_GROUP && !network_option_support(game_id, chosen).supported {
            notes.push(format!(
                "当前游戏不支持 {}，已跳过结构化参数 {}",
                group.label_zh, flag
            ));
            continue;
        }
        let manual = manual_by_group.get(group.key).map(Vec::as_slice).unwrap_or(&[]);
        if manual.iter().any(|manual_flag| *manual_flag != flag) {
            let manual_list = manual.join(" ");
            warnings.push(format!(
                "手写参数 {manual_list} 与所选{}互斥项 {flag} 冲突，已保留手写参数。",
                group.label_zh
            ));
            continue;
        }
        push_unique(flag, &mut out, &mut seen);
    }

    // Continue-last-save flag sits between structured and manual layers.
    if continue_save {
        push_unique(CONTINUE_LAST_SAVE_ARG, &mut out, &mut seen);
    }

    // Layer 3: manual extra args (never cleared or rewritten).
    for token in extra_args {
        push_unique(token, &mut out, &mut seen);
    }

    // Warn if the user typed conflicting flags from the same mutex group by hand too.
    for (group_key, manual_flags) in &manual_by_group {
        if manual_flags.len() > 1 {
            if let Some(group) = mutex_group(group_key) {
                warnings.push(format!(
                    "手写参数同时包含同一{}组的多个互斥选项（{}），请确认游戏兼容性。",
                    group.label_zh,
                    manual_flags.join(" ")
                ));
            }
        }
    }

    ComposedLaunchArgs {
        args: out,
        warnings,
        notes,
    }
}

/// Render an executable + argument vector as a readable command line preview.
pub fn format_command_line_preview(executable: &Path, args: &[String]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    let exe_text = executable.to_string_lossy();
    if exe_text.is_empty() {
        parts.push("<game.exe>".to_string());
    } else {
        parts.push(quote_preview_token(&exe_text));
    }
    for arg in args {
        parts.push(quote_preview_token(arg));
    }
    parts.join(" ")
}

fn quote_preview_token(token: &str) -> String {
    if token.contains(char::is_whitespace) || token.contains('"') {
        format!("\"{}\"", token.replace('"', "\\\""))
    } else {
        token.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn debug_nakama_and_gdpr_base_args_coexist() {
        let base = strings(&["-gdpr-compliant"]);
        let mut selection = LaunchArgsSelection::default();
        selection.set_toggle("debug_mode", true);
        selection.set_choice(NETWORK_GROUP, "nakama");

        let composed = compose_launch_args("stellaris", &base, &selection, &[], false);
        for expected in ["-gdpr-compliant", "-debug_mode", "-nakama"] {
            assert!(
                composed.args.iter().any(|arg| arg == expected),
                "missing {expected} in {:?}",
                composed.args
            );
        }
        assert!(composed.warnings.is_empty());
    }

    #[test]
    fn steam_and_nakama_are_mutually_exclusive() {
        let mut selection = LaunchArgsSelection::default();
        selection.set_choice(NETWORK_GROUP, "nakama");
        let nakama = compose_launch_args("eu5", &[], &selection, &[], false);
        assert!(nakama.args.contains(&"-nakama".to_string()));
        assert!(!nakama.args.contains(&"-steam".to_string()));

        selection.set_choice(NETWORK_GROUP, "steam");
        assert_eq!(selection.choice(NETWORK_GROUP), "steam");
        let steam = compose_launch_args("eu5", &[], &selection, &[], false);
        assert!(steam.args.contains(&"-steam".to_string()));
        assert!(!steam.args.contains(&"-nakama".to_string()));

        // Explicit structured choice also supersedes a stale base exe_args mutex token.
        let base = strings(&["-gdpr-compliant", "-nakama"]);
        let switched = compose_launch_args("stellaris", &base, &selection, &[], false);
        assert!(switched.args.contains(&"-gdpr-compliant".to_string()));
        assert!(switched.args.contains(&"-steam".to_string()));
        assert!(!switched.args.contains(&"-nakama".to_string()));
    }

    #[test]
    fn duplicate_flags_are_deduplicated_preserving_first_position() {
        let base = strings(&["-debug_mode", "-gdpr-compliant"]);
        let mut selection = LaunchArgsSelection::default();
        selection.set_toggle("debug_mode", true);
        let extra = strings(&["-debug_mode", "-gdpr-compliant", "-windowed"]);
        let composed = compose_launch_args("ck3", &base, &selection, &extra, true);
        assert_eq!(
            composed.args,
            strings(&["-debug_mode", "-gdpr-compliant", "--continuelastsave", "-windowed"])
        );
    }

    #[test]
    fn manual_mutex_conflict_keeps_manual_and_warns() {
        let mut selection = LaunchArgsSelection::default();
        selection.set_choice(NETWORK_GROUP, "nakama");
        let extra = strings(&["-steam"]);
        let composed = compose_launch_args("eu5", &[], &selection, &extra, false);
        assert!(composed.args.contains(&"-steam".to_string()));
        assert!(!composed.args.contains(&"-nakama".to_string()));
        assert_eq!(composed.warnings.len(), 1);
        assert!(composed.warnings[0].contains("-steam"));
        assert!(composed.warnings[0].contains("-nakama"));

        // Non-conflicting manual args never trigger a conflict warning.
        let clean = compose_launch_args("eu5", &[], &selection, &strings(&["-windowed"]), false);
        assert!(clean.warnings.is_empty());
    }

    #[test]
    fn hoi4_never_auto_inserts_nakama() {
        let mut selection = LaunchArgsSelection::default();
        selection.set_toggle("debug_mode", true);
        selection.set_choice(NETWORK_GROUP, "nakama");
        let composed = compose_launch_args("hoi4", &[], &selection, &[], false);
        assert!(!composed.args.contains(&"-nakama".to_string()));
        assert!(composed.args.contains(&"-debug_mode".to_string()));
        assert!(composed.notes.iter().any(|note| note.contains("-nakama")));
        assert!(!network_option_support("hoi4", "nakama").supported);
        assert!(network_option_support("stellaris", "nakama").supported);
        assert!(network_option_support("eu5", "nakama").supported);
    }

    #[test]
    fn selection_normalization_and_preview_format() {
        let mut selection = LaunchArgsSelection::default();
        selection.set_toggle("debug_mode", true);
        selection.set_toggle("bogus", true);
        selection.toggles.push("debug_mode".into());
        selection.set_choice(NETWORK_GROUP, "nakama");
        selection.set_choice("unknown_group", "x");
        selection.choices.insert(WINDOW_MODE_GROUP.into(), "not-a-mode".into());
        let normalized = selection.normalized();
        assert_eq!(normalized.toggles, strings(&["debug_mode"]));
        assert_eq!(normalized.choice(NETWORK_GROUP), "nakama");
        assert_eq!(normalized.choice(WINDOW_MODE_GROUP), "");

        let line = format_command_line_preview(
            Path::new(r"C:\Program Files\Stellaris\stellaris.exe"),
            &strings(&["-debug_mode", "-name", "two words"]),
        );
        assert_eq!(
            line,
            r#""C:\Program Files\Stellaris\stellaris.exe" -debug_mode -name "two words""#
        );
    }
}
