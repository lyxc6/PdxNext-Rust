//! Shared helpers for all split product pages.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::{Toggle as KitToggle, ToggleGroup as KitToggleGroup};
use gpui_kit::component::label::Label;
use gpui_kit::*;

use crate::contracts::*;
use crate::model::{ModRow};

use crate::ui::motion;
use crate::ui::shared::*;
use crate::ui::shell::AppView;
use crate::ui::theme;


impl AppView {
    pub(crate) fn page_shell(&self, content: AnyElement) -> AnyElement {
        div()
            .w_full()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_5()
            .pb_6()
            .child(content)
            .into_any_element()
    }
    pub(crate) fn no_game_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        empty_state(
            "⌕",
            pick(self.lang, "尚未发现已安装游戏", "No installed games detected"),
            pick(
                self.lang,
                "PdxNext 会扫描 Steam 库与官方独立安装目录。请检查游戏安装位置，或前往游戏库查看接入状态。",
                "PdxNext scans Steam libraries and standalone game installs. Check the installation path or review adapter status in Game Library.",
            ),
            Some(action_button(
                "empty-go-library",
                pick(self.lang, "打开游戏库", "Open Game Library"),
                ButtonKind::Primary,
                cx.listener(|this, _, window, cx| this.goto(Route::Library, window, cx)),
            )),
        )
        .into_any_element()
    }
}

pub(crate) fn dense_button<F>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    aria_label: impl Into<SharedString>,
    kind: ButtonKind,
    on_click: F,
) -> AnyElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    kit_button(id, kind)
        .label(label)
        .accessibility_label(aria_label)
        .tab_stop(true)
        .on_click(on_click)
        .into_any_element()
}


pub(crate) fn ellipsize(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_string();
    }
    let mut shortened: String = value.chars().take(max_chars.saturating_sub(1)).collect();
    shortened.push('…');
    shortened
}

/// What activating a game-library card should do.
///
/// The library is the only regular game-switching entry, so the gesture
/// vocabulary is explicit: a single click previews without touching the active
/// game, a double click switches and returns home, and the keyboard equivalents

pub(crate) fn support_level_label(support: SupportLevel, lang: Lang) -> &'static str {
    match (support, lang) {
        (SupportLevel::Full, Lang::Zh) => "完整支持",
        (SupportLevel::LaunchOnly, Lang::Zh) => "仅启动",
        (SupportLevel::Unsupported, Lang::Zh) => "未适配",
        (SupportLevel::Full, Lang::En) => "Full support",
        (SupportLevel::LaunchOnly, Lang::En) => "Launch only",
        (SupportLevel::Unsupported, Lang::En) => "Unsupported",
    }
}


pub(crate) fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// Joins metadata fragments with the shared separator, skipping blanks so a
/// missing version never leaves a dangling dot.

pub(crate) fn meta_join(parts: &[&str]) -> String {
    parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("  ·  ")
}

/// Human label for the load-file format version. `0` is the legacy
/// `dlc_load.json` shape and an empty value means the adapter did not report
/// one, so neither is shown as a bare number.

pub(crate) fn format_version_label(game: &GameInstallation, lang: Lang) -> String {
    match game.format_version.trim() {
        "" => "…".to_string(),
        "0" => pick(lang, "旧版（dlc_load.json）", "Legacy (dlc_load.json)").to_string(),
        version => version.to_string(),
    }
}


pub(crate) fn existing_art(game: &GameInstallation, relative: &[&str]) -> Option<PathBuf> {
    relative
        .iter()
        .map(|path| game.install_root.join(path))
        .find(|candidate| candidate.is_file())
}


pub(crate) fn game_icon_art(game: &GameInstallation) -> Option<(PathBuf, bool)> {
    let candidates: &[(&str, bool)] = match game.id.as_str() {
        "stellaris" => &[
            ("assets/game-logo.png", false),
            ("assets/game-icon.png", false),
        ],
        "hoi4" => &[
            ("assets/game-icon.png", false),
            ("assets/game-logo.png", false),
        ],
        "cities_skylines" => &[("LauncherAssets/game-logo.png", false)],
        "cities_skylines_2" => &[("Launcher/launcher-assets/CSII-Icon-1024x1024.png", false)],
        "ck3" => &[
            ("launcher/assets/app-icon.png", false),
            ("launcher/assets/app-background.png", true),
            ("launcher/assets/logo.svg", false),
        ],
        "victoria3" => &[
            ("launcher/assets/app-icon.png", false),
            ("launcher/assets/launcher-logo.png", false),
        ],
        _ => &[
            ("assets/game-icon.png", false),
            ("assets/game-logo.png", false),
            ("launcher/assets/app-icon.png", false),
        ],
    };
    candidates.iter().find_map(|(relative, cover)| {
        let path = game.install_root.join(relative);
        path.is_file().then_some((path, *cover))
    })
}

/// Returns `(path, use_cover_fit)`. Detail art prefers backgrounds/key art over
/// small icon marks; icon fallback uses contain fit.

pub(crate) fn game_detail_art(game: &GameInstallation) -> Option<(PathBuf, bool)> {
    let covers: &[&str] = match game.id.as_str() {
        "stellaris" => &["assets/app-background.png", "assets/game-logo.png"],
        "hoi4" => &["assets/app-background.png", "assets/game-logo.png"],
        "cities_skylines" => &[
            "LauncherAssets/app-background.png",
            "LauncherAssets/game-logo.png",
        ],
        "cities_skylines_2" => &[
            "Launcher/launcher-assets/CITIES_SKYLINESII_2023KEYART_MASTER_1.1_CLEAN.png",
            "Launcher/launcher-assets/Cities_Skylines_II-Logo-Horizontal-Reflective-White.png",
            "Launcher/launcher-assets/CSII-Icon-1024x1024.png",
        ],
        "ck3" => &["launcher/assets/app-background.png"],
        "victoria3" => &[
            "launcher/assets/launcher-background.jpg",
            "launcher/assets/launcher-logo.png",
        ],
        "eu5" => &[
            "assets/app-background.png",
            "assets/game-logo.png",
            "launcher/assets/app-background.png",
        ],
        _ => &["assets/app-background.png", "assets/game-logo.png"],
    };
    if let Some(path) = existing_art(game, covers) {
        return Some((path, true));
    }
    game_icon_art(game).map(|(path, _)| (path, false))
}


pub(crate) fn game_cover_fallback(monogram: &'static str) -> AnyElement {
    let typography = theme::typography();
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::rgb(theme::SURFACE_HI()))
        .child(
            Label::new(monogram)
                .text_color(gpui::rgb(theme::MUTED()))
                .text_size(px(typography.section_size()))
                .font_family(typography.font_family.clone())
                .font_semibold(),
        )
        .into_any_element()
}

/// Key art bundled with the product for games whose install ships no
/// launcher image (EU5 only has in-game DDS art).

pub(crate) fn bundled_game_art(game_id: &str) -> Option<Arc<gpui::Image>> {
    match game_id {
        "eu5" => {
            static EU5_IMAGE: std::sync::OnceLock<Arc<gpui::Image>> = std::sync::OnceLock::new();
            Some(
                EU5_IMAGE
                    .get_or_init(|| {
                        const EU5_BACKGROUND: &[u8] =
                            include_bytes!("../../assets/themes/eu5/background.jpg");
                        Arc::new(gpui::Image::from_bytes(
                            gpui::ImageFormat::Jpeg,
                            EU5_BACKGROUND.to_vec(),
                        ))
                    })
                    .clone(),
            )
        }
        _ => None,
    }
}

/// Keep native single selection and focus while sharing the frame across pages.
pub(crate) fn segmented_group(id: impl Into<ElementId>) -> KitToggleGroup {
    KitToggleGroup::new(id)
        .segmented()
        .single()
        .flex_shrink_0()
        .p(px(2.0))
        .rounded_md()
        .overflow_hidden()
        .border_1()
        .border_color(gpui::rgb(theme::BORDER()))
        .bg(gpui::rgb(theme::SURFACE()))
}

/// The 1 DIP border and 2 DIP inset on both sides leave 6 DIP for the frame.
pub(crate) fn segment_item(id: impl Into<ElementId>, checked: bool) -> KitToggle {
    let height = (theme::typography().control_height() - 6.0).max(20.0);
    let toggle = KitToggle::new(id)
        .checked(checked)
        .h(px(height))
        .px_3()
        .flex_shrink_0();
    // Keep the selected fill distinct from the kit's soft hover color.
    if checked {
        toggle.bg(gpui::rgb(theme::ACCENT()))
    } else {
        toggle
    }
}

pub(crate) fn segmented_choice(
    id: &'static str,
    options: Vec<(String, bool)>,
    fill: bool,
    cx: &mut Context<AppView>,
    on_pick: impl Fn(&mut AppView, usize, &mut Context<AppView>) + 'static,
) -> AnyElement {
    let weak = cx.weak_entity();
    let mut group = segmented_group(id);
    if fill {
        group = group.w_full().flex_shrink_1().min_w_0().justify_between();
    }
    for (index, (label, checked)) in options.into_iter().enumerate() {
        let mut toggle = segment_item(format!("{id}-{index}"), checked).label(label);
        if fill {
            toggle = toggle.flex_1().min_w_0();
        }
        group = group.child(toggle);
    }
    group
        .on_click(move |states: &Vec<bool>, _, app| {
            let Some(index) = states.iter().position(|on| *on) else {
                return;
            };
            let _ = weak.update(app, |this, cx| on_pick(this, index, cx));
        })
        .into_any_element()
}

#[allow(dead_code)]
pub(crate) fn _unused(row: &ModRow) {
    let _ = row;
}

/// Row metrics for the playset lists.
///
/// The values come from the shared typography so the virtual lists scroll
/// with the same rhythm the rows are drawn with.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LibraryActivation {
    /// Select the card and show its details; the active game is unchanged.
    Preview,
    /// Switch the active game and return to the home page.
    Open,
    /// Launch the game, making it active first.
    Launch,
    /// Switch the active game without leaving the library.
    SetCurrent,
}

pub(crate) fn library_activation(
    click_count: usize,
    control: bool,
    shift: bool,
) -> LibraryActivation {
    if control && shift {
        LibraryActivation::SetCurrent
    } else if control {
        LibraryActivation::Launch
    } else if click_count >= 2 {
        LibraryActivation::Open
    } else {
        LibraryActivation::Preview
    }
}



/// Wraps content in the shared motion spec for pages that do not own a
/// [`motion::MotionSlot`] yet.
///
/// The slot needs a long-lived field in the page state. Until these pages get
/// one, a changed `id` starts the next run while `resolved` still decides the
/// duration, easing, fade-only or snap result of the user's motion preference.
/// The animation stops as soon as the element leaves the tree, so changing
/// pages stops its frames.
pub(crate) fn page_motion<T>(
    content: T,
    id: impl Into<ElementId>,
    resolved: motion::ResolvedMotion,
    animator: impl Fn(T, &motion::ResolvedMotion, f32) -> T + 'static,
) -> AnyElement
where
    T: IntoElement + 'static,
{
    if resolved.is_static() {
        return animator(content, &resolved, 1.0).into_any_element();
    }
    content
        .with_animation(
            id,
            gpui::Animation::new(resolved.total()),
            move |this, raw| animator(this, &resolved, raw),
        )
        .into_any_element()
}

pub(crate) fn open_external_target(target: &str) -> std::io::Result<()> {
    if target.starts_with("https://") || target.starts_with("http://") {
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", target])
            .spawn()
            .map(|_| ())
    } else {
        std::process::Command::new("explorer.exe")
            .arg(target)
            .spawn()
            .map(|_| ())
    }
}

