//! Persistent, user-configurable keyboard shortcuts for real app actions.

use serde::{Deserialize, Serialize};

/// All configurable global shortcuts in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShortcutAction {
    Refresh,
    FocusSearch,
    ToggleSidebar,
    OpenSettings,
    GoHome,
    GoLibrary,
    GoPlaysets,
    GoModLibrary,
    GoWorkshop,
    GoDownloads,
}

impl ShortcutAction {
    pub const ALL: [Self; 10] = [
        Self::Refresh,
        Self::FocusSearch,
        Self::ToggleSidebar,
        Self::OpenSettings,
        Self::GoHome,
        Self::GoLibrary,
        Self::GoPlaysets,
        Self::GoModLibrary,
        Self::GoWorkshop,
        Self::GoDownloads,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Refresh => "refresh",
            Self::FocusSearch => "focus_search",
            Self::ToggleSidebar => "toggle_sidebar",
            Self::OpenSettings => "open_settings",
            Self::GoHome => "go_home",
            Self::GoLibrary => "go_library",
            Self::GoPlaysets => "go_playsets",
            Self::GoModLibrary => "go_mod_library",
            Self::GoWorkshop => "go_workshop",
            Self::GoDownloads => "go_downloads",
        }
    }

    pub const fn default_binding(self) -> &'static str {
        match self {
            Self::Refresh => "f5",
            Self::FocusSearch => "ctrl+f",
            Self::ToggleSidebar => "ctrl+b",
            Self::OpenSettings => "ctrl+,",
            Self::GoHome => "ctrl+1",
            Self::GoLibrary => "ctrl+2",
            Self::GoPlaysets => "ctrl+3",
            Self::GoModLibrary => "ctrl+4",
            Self::GoWorkshop => "ctrl+5",
            Self::GoDownloads => "ctrl+6",
        }
    }

    pub const fn is_navigation(self) -> bool {
        matches!(
            self,
            Self::GoHome
                | Self::GoLibrary
                | Self::GoPlaysets
                | Self::GoModLibrary
                | Self::GoWorkshop
                | Self::GoDownloads
        )
    }
}

/// Persisted shortcut strings. Empty string means the action is disabled.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct KeybindingsSettings {
    pub refresh: String,
    pub focus_search: String,
    pub toggle_sidebar: String,
    pub open_settings: String,
    pub go_home: String,
    pub go_library: String,
    pub go_playsets: String,
    pub go_mod_library: String,
    pub go_workshop: String,
    pub go_downloads: String,
}

impl Default for KeybindingsSettings {
    fn default() -> Self {
        Self {
            refresh: ShortcutAction::Refresh.default_binding().to_string(),
            focus_search: ShortcutAction::FocusSearch.default_binding().to_string(),
            toggle_sidebar: ShortcutAction::ToggleSidebar.default_binding().to_string(),
            open_settings: ShortcutAction::OpenSettings.default_binding().to_string(),
            go_home: ShortcutAction::GoHome.default_binding().to_string(),
            go_library: ShortcutAction::GoLibrary.default_binding().to_string(),
            go_playsets: ShortcutAction::GoPlaysets.default_binding().to_string(),
            go_mod_library: ShortcutAction::GoModLibrary.default_binding().to_string(),
            go_workshop: ShortcutAction::GoWorkshop.default_binding().to_string(),
            go_downloads: ShortcutAction::GoDownloads.default_binding().to_string(),
        }
    }
}

impl KeybindingsSettings {
    pub fn get(&self, action: ShortcutAction) -> &str {
        match action {
            ShortcutAction::Refresh => &self.refresh,
            ShortcutAction::FocusSearch => &self.focus_search,
            ShortcutAction::ToggleSidebar => &self.toggle_sidebar,
            ShortcutAction::OpenSettings => &self.open_settings,
            ShortcutAction::GoHome => &self.go_home,
            ShortcutAction::GoLibrary => &self.go_library,
            ShortcutAction::GoPlaysets => &self.go_playsets,
            ShortcutAction::GoModLibrary => &self.go_mod_library,
            ShortcutAction::GoWorkshop => &self.go_workshop,
            ShortcutAction::GoDownloads => &self.go_downloads,
        }
    }

    pub fn set(&mut self, action: ShortcutAction, value: String) {
        let slot = match action {
            ShortcutAction::Refresh => &mut self.refresh,
            ShortcutAction::FocusSearch => &mut self.focus_search,
            ShortcutAction::ToggleSidebar => &mut self.toggle_sidebar,
            ShortcutAction::OpenSettings => &mut self.open_settings,
            ShortcutAction::GoHome => &mut self.go_home,
            ShortcutAction::GoLibrary => &mut self.go_library,
            ShortcutAction::GoPlaysets => &mut self.go_playsets,
            ShortcutAction::GoModLibrary => &mut self.go_mod_library,
            ShortcutAction::GoWorkshop => &mut self.go_workshop,
            ShortcutAction::GoDownloads => &mut self.go_downloads,
        };
        *slot = value;
    }

    pub fn reset_action(&mut self, action: ShortcutAction) {
        self.set(action, action.default_binding().to_string());
    }

    /// Return the other action that already uses `normalized`, if any.
    pub fn find_conflict(&self, target: ShortcutAction, normalized: &str) -> Option<ShortcutAction> {
        if normalized.is_empty() {
            return None;
        }
        ShortcutAction::ALL.into_iter().find(|&action| {
            action != target
                && normalize_keybinding(self.get(action)).as_deref() == Some(normalized)
        })
    }
}

/// Normalize a raw binding string such as `"Ctrl + Shift + R"` into
/// canonical `"ctrl+shift+r"`. Rejects reserved keys (`escape`) and lone
/// modifier keys.
pub fn normalize_keybinding(raw: &str) -> Option<String> {
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut key: Option<String> = None;
    for part in raw.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        let lower = part.to_ascii_lowercase();
        match lower.as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" | "option" => alt = true,
            "shift" => shift = true,
            "meta" | "super" | "cmd" | "command" | "win" => return None,
            "escape" | "esc" => return None,
            other => {
                if key.is_some() {
                    return None;
                }
                key = Some(other.to_string());
            }
        }
    }
    let key = key?;
    let mut parts = Vec::with_capacity(4);
    if ctrl {
        parts.push("ctrl".to_string());
    }
    if alt {
        parts.push("alt".to_string());
    }
    if shift {
        parts.push("shift".to_string());
    }
    parts.push(key);
    Some(parts.join("+"))
}

/// Build a canonical binding string from a live GPUI `KeyDownEvent`.
/// Returns `None` for bare modifiers, `escape`, or platform/meta combos.
pub fn keybinding_from_keystroke(key: &str, ctrl: bool, alt: bool, shift: bool, platform: bool) -> Option<String> {
    if platform {
        return None;
    }
    let lower = key.trim().to_ascii_lowercase();
    if lower.is_empty()
        || matches!(
            lower.as_str(),
            "escape" | "esc" | "control" | "ctrl" | "alt" | "shift" | "super" | "meta" | "os" | "capslock"
        )
    {
        return None;
    }
    let mut parts = Vec::with_capacity(4);
    if ctrl {
        parts.push("ctrl".to_string());
    }
    if alt {
        parts.push("alt".to_string());
    }
    if shift {
        parts.push("shift".to_string());
    }
    parts.push(lower);
    Some(parts.join("+"))
}

/// Match a stored binding string against a keyboard event.
pub fn keybinding_matches(binding: &str, key: &str, ctrl: bool, alt: bool, shift: bool, platform: bool) -> bool {
    let Some(expected) = normalize_keybinding(binding) else {
        return false;
    };
    let Some(actual) = keybinding_from_keystroke(key, ctrl, alt, shift, platform) else {
        return false;
    };
    expected == actual
}

/// Format a canonical binding for human display (e.g. `"ctrl+shift+r"` -> `"Ctrl + Shift + R"`).
pub fn format_keybinding_label(binding: &str) -> String {
    let Some(normalized) = normalize_keybinding(binding) else {
        return String::new();
    };
    normalized
        .split('+')
        .map(|part| match part {
            "ctrl" => "Ctrl".to_string(),
            "alt" => "Alt".to_string(),
            "shift" => "Shift".to_string(),
            "," => ",".to_string(),
            other if other.starts_with('f') && other[1..].chars().all(|c| c.is_ascii_digit()) && other.len() > 1 => {
                other.to_ascii_uppercase()
            }
            other if other.len() == 1 => other.to_ascii_uppercase(),
            other => {
                let mut chars = other.chars();
                match chars.next() {
                    Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                    None => String::new(),
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_deserialize_when_missing() {
        let parsed: KeybindingsSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed.refresh, "f5");
        assert_eq!(parsed.focus_search, "ctrl+f");
        assert_eq!(parsed.toggle_sidebar, "ctrl+b");
        assert_eq!(parsed.open_settings, "ctrl+,");
        assert_eq!(parsed.go_home, "ctrl+1");
        assert_eq!(parsed.go_downloads, "ctrl+6");
    }

    #[test]
    fn normalize_and_match_ignore_case_and_modifier_order() {
        assert_eq!(
            normalize_keybinding("Shift + Ctrl + R").as_deref(),
            Some("ctrl+shift+r")
        );
        assert!(keybinding_matches("Shift+Control+R", "r", true, false, true, false));
        assert!(!keybinding_matches("ctrl+r", "r", true, false, true, false));
        assert!(!keybinding_matches("", "f5", false, false, false, false));
        assert_eq!(normalize_keybinding("escape"), None);
        assert_eq!(normalize_keybinding("ctrl"), None);
    }

    #[test]
    fn format_and_conflict_detection_work() {
        assert_eq!(format_keybinding_label("f5"), "F5");
        assert_eq!(format_keybinding_label("ctrl+shift+r"), "Ctrl + Shift + R");
        assert_eq!(format_keybinding_label("ctrl+,"), "Ctrl + ,");
        assert_eq!(format_keybinding_label(""), "");
        let settings = KeybindingsSettings::default();
        assert_eq!(
            settings.find_conflict(ShortcutAction::ToggleSidebar, "f5"),
            Some(ShortcutAction::Refresh)
        );
        assert_eq!(
            settings.find_conflict(ShortcutAction::Refresh, "f5"),
            None
        );
    }
}
