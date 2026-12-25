use crate::ui::shared::kit_select;
use super::prelude::*;
use super::model::*;
use gpui_kit::component::sidebar::{
    Sidebar, SidebarCollapsible, SidebarGroup, SidebarMenu, SidebarMenuItem,
};
/// The official Kit category navigation for wide windows.
///
/// Entries that live on the Settings route switch the local category; the
/// account, AI/MCP and update entries keep their own routes. Using the official
/// sidebar keeps focus, hover and selected rows consistent with Kit.
pub(super) fn settings_category_nav(
    active: SettingsSection,
    route: Route,
    lang: Lang,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let weak = cx.weak_entity();
    let mut sidebar = Sidebar::new("settings-categories")
        .collapsible(SidebarCollapsible::None)
        .w(px(SETTINGS_NAV_WIDTH))
        .max_w(px(SETTINGS_NAV_WIDTH))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .bg(gpui::transparent_black())
        .border_r_0()
        .pr_2();
    let mut idx = 0;
    while idx < SETTINGS_NAV_ORDER.len() {
        let group = SETTINGS_NAV_ORDER[idx].nav_group();
        let mut menu = SidebarMenu::new().gap_1();
        while idx < SETTINGS_NAV_ORDER.len() && SETTINGS_NAV_ORDER[idx].nav_group() == group {
            let section = SETTINGS_NAV_ORDER[idx];
            let weak = weak.clone();
            let is_active = is_category_active(section, active, route);
            let typography = theme::typography();
            let nav_text_size = typography.table();
            let nav_row_height = typography
                .nav_row_height()
                .max(nav_text_size + 20.0)
                .max(36.0);
            menu = menu.child(
                SidebarMenuItem::new(section.label(lang))
                    .accessibility_label(section.label(lang))
                    .active(is_active)
                    .px(px(12.0))
                    .h(px(nav_row_height))
                    .rounded(px(6.0))
                    .justify_start()
                    .text_size(px(nav_text_size))
                    .text_color(gpui::rgb(if is_active {
                        theme::TEXT()
                    } else {
                        theme::MUTED()
                    }))
                    .bg(if is_active {
                        gpui::rgb(theme::SELECTED())
                    } else {
                        gpui::transparent_black().into()
                    })
                    .when(is_active, |item| {
                        item.border_l_2()
                            .border_color(gpui::rgb(theme::ACCENT()))
                            .font_semibold()
                    })
                    .on_click(move |_, window, app| {
                        let _ = weak.update(app, |this: &mut AppView, cx| {
                            this.open_settings_section(section, window, cx)
                        });
                    }),
            );
            idx += 1;
        }
        sidebar = sidebar.child(SidebarGroup::new(group.label(lang)).child(menu));
    }
    sidebar.into_any_element()
}

/// The narrow-window replacement for the category column, built on GPUI Kit `Select`.
pub(super) fn settings_category_picker(
    registry: &crate::ui::shared::SelectRegistry,
    active: SettingsSection,
    route: Route,
    lang: Lang,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let items: Vec<SelectOption> = SETTINGS_NAV_ORDER
        .iter()
        .enumerate()
        .map(|(index, section)| SelectOption::new(index.to_string(), section.label(lang)))
        .collect();
    let selected = SETTINGS_NAV_ORDER
        .iter()
        .position(|section| is_category_active(*section, active, route))
        .map(|index| index.to_string());
    kit_select(&kit_select_state(
        registry,
        "settings-category-picker",
        items,
        selected,
        window,
        cx,
        move |value, this, window, cx| {
            if let Ok(index) = value.parse::<usize>() {
                if let Some(section) = SETTINGS_NAV_ORDER.get(index).copied() {
                    this.open_settings_section(section, window, cx);
                }
            }
        },
    )).id("settings-category-picker")
    .w_full()
    .accessibility_label(pick(lang, "设置分类", "Settings category"))
    .into_any_element()
}

/// Below this form width the rows stack, as docs/design/UI-SPEC.md section 5 requires.
pub(super) const NARROW_FORM_WIDTH: f32 = 520.0;
/// The preferred control width inside a wide row. It shrinks with the form;
/// it is not a physical-pixel measurement and is never multiplied by scaling.
pub(super) const PREFERRED_CONTROL_WIDTH: f32 = 264.0;
pub(super) const MIN_CONTROL_WIDTH: f32 = 200.0;
pub(super) const LABEL_MIN_WIDTH: f32 = 168.0;
pub(super) const ROW_GAP: f32 = 20.0;
/// Whether the settings form is narrower than 520 DIP.
///
/// `content_width` is the real area the shell gives the page, with the sidebar
/// and page margins already removed. The wide layout also spends the category
/// column and its gap, so the form can only use what is left.
pub(super) fn settings_form_narrow(content_width: f32, _nav_compact: bool) -> bool {
    settings_form_width(content_width) < NARROW_FORM_WIDTH
}

/// The actual width the form column gets inside the maximum-width block.
pub(super) fn settings_form_width(content_width: f32) -> f32 {
    let width = content_width.max(0.0);
    if settings_nav_compact(width) {
        width.min(CONTENT_WIDTH)
    } else {
        (width.min(SETTINGS_MAX_WIDTH) - SETTINGS_NAV_WIDTH - SETTINGS_NAV_GAP)
            .clamp(0.0, CONTENT_WIDTH)
    }
}

/// The shared wide-row geometry. Label and description take the remaining
/// space; selectors and inputs share one bounded control column.
pub(super) fn settings_row_columns(form_width: f32) -> (f32, f32, f32) {
    let width = form_width.max(0.0);
    if width < NARROW_FORM_WIDTH {
        return (width, width, 0.0);
    }
    let control = PREFERRED_CONTROL_WIDTH
        .min((width - LABEL_MIN_WIDTH - ROW_GAP).max(MIN_CONTROL_WIDTH))
        .min(width);
    let label = (width - control - ROW_GAP).max(0.0);
    (label, control, ROW_GAP)
}

/// A centered navigation/form pair uses the real content width, not a fixed
/// window breakpoint. The pair never exceeds its maximum or overflows.
#[cfg(test)]
pub(super) fn settings_shell_width(content_width: f32) -> f32 {
    content_width.max(0.0).min(SETTINGS_MAX_WIDTH)
}

/// Whether the category navigation becomes a dropdown above the form.
pub(super) fn settings_nav_compact(content_width: f32) -> bool {
    content_width.max(0.0) < SETTINGS_NAV_BREAKPOINT
}

/// Whether a category row is the selected entry for the current route.
/// The three routes outside Settings own only their own entry; returning from
/// them must not also highlight a stale local category.
pub(super) fn is_category_active(
    section: SettingsSection,
    active: SettingsSection,
    route: Route,
) -> bool {
    if section.is_local() {
        route == Route::Settings && section == active
    } else {
        let target = match section {
            SettingsSection::Accounts => Route::Accounts,
            SettingsSection::Mcp => Route::Mcp,
            SettingsSection::Updates => Route::Updates,
            _ => return false,
        };
        route == target && section == active
    }
}

/// A stable per-surface switch id; the eight rows are not keyed by their label.
pub(super) fn motion_surface_id(index: usize) -> &'static str {
    match index {
        0 => "setting-motion-page",
        1 => "setting-motion-hover",
        2 => "setting-motion-sidebar",
        3 => "setting-motion-popup",
        4 => "setting-motion-image",
        5 => "setting-motion-skeleton",
        6 => "setting-motion-scroll",
        7 => "setting-motion-sort",
        _ => "setting-motion-invalid",
    }
}

/// The height of a group heading, which follows the density.
#[allow(dead_code)]
pub(super) fn group_title_height() -> f32 {
    match theme::typography().density {
        theme::Density::Compact => 44.0,
        _ => 60.0,
    }
}

/// The text of the body font size field; empty means "follow the density".
pub(super) fn font_size_text(size: u32) -> String {
    if size == 0 {
        String::new()
    } else {
        size.to_string()
    }
}

/// Rows for one font selector: the system default, every installed family,
/// and the current value when it is no longer installed.
pub(super) fn font_choices(names: &[String], current: &str, interface: bool, lang: Lang) -> Vec<FontChoice> {
    let mut choices = Vec::with_capacity(names.len() + 2);
    choices.push(if interface {
        FontChoice {
            family: theme::FONT_UI.to_string(),
            label: pick(lang, "系统默认", "System default").to_string(),
        }
    } else {
        FontChoice {
            family: String::new(),
            label: pick(lang, "跟随系统等宽", "System mono").to_string(),
        }
    });
    let current = current.trim();
    if !current.is_empty()
        && !choices
            .iter()
            .any(|choice| choice.family.as_str() == current)
    {
        choices.push(FontChoice {
            family: current.to_string(),
            label: current.to_string(),
        });
    }
    for name in names {
        if choices
            .iter()
            .any(|choice| choice.family.as_str() == name.as_str())
        {
            continue;
        }
        choices.push(FontChoice {
            family: name.clone(),
            label: name.clone(),
        });
    }
    choices
}

/// Shortens a long path so the head and the tail stay readable.
pub(super) fn middle_ellipsis(value: &str, max_chars: usize) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= max_chars || max_chars < 4 {
        return value.to_string();
    }
    let head = (max_chars - 1) / 2;
    let tail = max_chars - 1 - head;
    let start: String = chars[..head].iter().collect();
    let end: String = chars[chars.len() - tail..].iter().collect();
    format!("{start}…{end}")
}

/// Whether a path points at an existing Windows executable.
pub(super) fn is_executable_file(path: &PathBuf) -> bool {
    path.is_absolute()
        && path.is_file()
        && path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
}

/// A group heading with crisp vertical rhythm for the settings cards below it.
#[track_caller]
pub(super) fn group(label: impl Into<SharedString>) -> Div {
    let label = label.into();
    let title_id = gpui::ElementId::Name(format!("settings-group-{label}").into());
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .w_full()
                .flex()
                .items_end()
                .min_h(px(32.0))
                .pb_1()
                .child(
                    styled_text(label, TextKind::H3, theme::TEXT(), true)
                        .id(title_id),
                ),
        )
}

/// A full-width read-only path row, preventing long paths from overflowing the
/// fixed right control column.
#[track_caller]
pub(super) fn path_info_row(
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
) -> Div {
    let label = label.into();
    let value = value.into();
    let display = if value.is_empty() {
        SharedString::from("—")
    } else {
        value.clone()
    };
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .px_4()
        .py_3()
        .rounded(px(8.0))
        .bg(gpui::rgb(theme::SURFACE()))
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(
            styled_text(label.clone(), TextKind::Body, theme::TEXT(), false)
                .id(format!("settings-path-label-{label}")),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .px_3()
                .py_2()
                .rounded(px(6.0))
                .bg(gpui::rgb(theme::BG()))
                .border_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .overflow_hidden()
                .child(
                    Label::new(display)
                        .id(format!("settings-path-{label}"))
                        .w_full()
                        .min_w_0()
                        .font_family(theme::typography().mono().to_string())
                        .text_size(px(theme::typography().helper()))
                        .text_color(gpui::rgb(theme::MUTED()))
                        .truncate(),
                ),
        )
}

/// A label, an optional description and one control on the shared right edge.
///
/// Wide rows let the label and description use all the space the control does
/// not need, so descriptions no longer wrap inside a 200 DIP column.
#[track_caller]
pub(super) fn row(
    label: impl Into<SharedString>,
    description: impl Into<SharedString>,
    control: AnyElement,
    narrow: bool,
) -> Div {
    row_with_width(
        label,
        description,
        control,
        narrow,
        if narrow {
            NARROW_FORM_WIDTH - 1.0
        } else {
            settings_form_width(CONTENT_WIDTH)
        },
    )
}

/// The one settings row used by every category. Geometry comes from the form
/// column, so a shorter label never moves the control off the shared axis.
#[track_caller]
pub(super) fn row_with_width(
    label: impl Into<SharedString>,
    description: impl Into<SharedString>,
    control: AnyElement,
    narrow: bool,
    form_width: f32,
) -> Div {
    let label = label.into();
    let description = description.into();
    let row_id = gpui::ElementId::Name(format!("settings-row-{label}").into());
    let (_label_width, control_width, gap) = settings_row_columns(form_width);
    let height = if description.is_empty() {
        ROW_HEIGHT
    } else {
        ROW_HEIGHT_WITH_DETAIL
    };
    div()
        .w_full()
        .flex()
        .gap(px(if narrow { 8.0 } else { gap }))
        .min_h(px(height))
        .px_4()
        .py_3()
        .rounded(px(8.0))
        .bg(gpui::rgb(theme::SURFACE()))
        .border_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .when(narrow, |row| row.flex_col().items_start())
        .when(!narrow, |row| row.items_center())
        .child(
            div()
                .id(row_id)
                .flex()
                .flex_col()
                .gap_1()
                .min_w_0()
                .when(!narrow, |label| label.flex_1())
                .when(narrow, |label| label.w_full())
                .when(description.is_empty(), |text| {
                    text.justify_center()
                        .min_h(px(theme::typography().control_height()))
                })
                .child(
                    styled_text(label.clone(), TextKind::Body, theme::TEXT(), false)
                        .id(format!("settings-row-label-{label}"))
                        .w_full(),
                )
                .when(!description.is_empty(), |text| {
                    text.child(
                        styled_text(description, TextKind::Small, theme::MUTED(), false)
                            .id(format!("settings-row-desc-{label}"))
                            .w_full(),
                    )
                }),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .when(narrow, |area| area.w_full())
                .when(!narrow, |area| {
                    area.w(px(control_width))
                        .flex_none()
                        .flex()
                        .items_center()
                })
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .justify_end()
                        .items_center()
                        .child(control),
                ),
        )
}

/// One line of the typography preview, drawn in the chosen family.
#[track_caller]
pub(super) fn preview_line(
    text: impl Into<SharedString>,
    family: &str,
    size: f32,
    color: u32,
    semibold: bool,
) -> Label {
    let caller = *std::panic::Location::caller();
    let label = Label::new(text)
        .id(gpui::ElementId::CodeLocation(caller))
        .w_full()
        .min_w_0()
        .font_family(family.to_string())
        .text_size(px(size))
        .text_color(gpui::rgb(color));
    if semibold {
        label.font_semibold()
    } else {
        label
    }
}

/// Writes an enumeration value into the settings.
pub(super) fn write_choice(settings: &mut AppSettings, choice: Choice, value: &str) {
    match choice {
        Choice::Appearance => {
            settings.ui_appearance = value.to_owned();
            settings.follow_system_theme = value == "system";
            // `custom` is resolved from ThemeRepo, so keep the built-in theme
            // name intact for consumers that do not know about custom themes.
            if matches!(value, "light" | "dark") {
                settings.theme = value.to_owned();
            }
        }
        Choice::AccentMode => settings.accent_mode = value.to_owned(),
        Choice::Language => settings.language = value.to_owned(),
        Choice::PlaysetLayout => settings.playset_layout = value.to_owned(),
        Choice::BackgroundFit => settings.background_mode = value.to_owned(),
        Choice::ProxyMode => settings.proxy_mode = value.to_owned(),
        Choice::TranslationEngine => settings.translation_engine = value.to_owned(),
        Choice::TranslationTarget => settings.translation_target_language = value.to_owned(),
        Choice::TranslationDisplay => settings.translation_display = value.to_owned(),
        Choice::Density => settings.ui_density = value.to_owned(),
        Choice::Motion => settings.ui_motion = value.to_owned(),
        Choice::ModBackupMissing => settings.mod_backup_missing = value.to_owned(),
        Choice::WorkshopHostMode => {
            settings.workshop_host_mode = crate::settings::WorkshopHostMode::parse(value)
                .key()
                .to_string();
        }
        Choice::PerformancePreset => {
            settings
                .performance
                .apply_preset(PerformancePreset::parse(value));
        }
        Choice::PerformanceMemory => {
            if let Ok(megabytes) = value.parse::<u32>() {
                settings.performance.memory_mb = megabytes;
                settings.performance.mark_custom();
            }
        }
        Choice::PerformanceForegroundFps => {
            if let Ok(fps) = value.parse::<u32>() {
                settings.performance.foreground_fps = fps;
                settings.performance.mark_custom();
            }
        }
        Choice::PerformanceBackgroundFps => {
            if let Ok(fps) = value.parse::<u32>() {
                settings.performance.background_fps = fps;
                settings.performance.mark_custom();
            }
        }
        Choice::PerformanceDownloads => {
            if let Ok(count) = value.parse::<u32>() {
                settings.performance.download_concurrency = count;
                settings.performance.mark_custom();
            }
        }
        Choice::PerformanceImageQuality => {
            if matches!(value, "saver" | "balanced" | "high") {
                settings.performance.image_quality = value.to_owned();
                settings.performance.mark_custom();
            }
        }
        Choice::PerformanceMotionSpeed => {
            if let Ok(speed) = value.parse::<u32>() {
                settings.performance.motion_speed = speed;
                settings.performance.mark_custom();
            }
        }
        Choice::FontScale => {
            settings.ui_font_scale = value.parse().unwrap_or(100);
        }
        Choice::CompactLists
        | Choice::AlwaysOnTop
        | Choice::OnlineImages
        | Choice::StartupLogging
        | Choice::PerformanceMinimizePause
        | Choice::PerformanceIdlePause
        | Choice::PerformanceGameEco
        | Choice::PerformanceSurface(_) => {}
    }
}

/// Writes a boolean value into the settings.
pub(super) fn write_toggle(settings: &mut AppSettings, choice: Choice, on: bool) {
    match choice {
        Choice::CompactLists => settings.compact_lists = on,
        Choice::AlwaysOnTop => settings.window_always_on_top = on,
        Choice::OnlineImages => settings.online_images_enabled = on,
        Choice::StartupLogging => settings.startup_logging = on,
        Choice::PerformanceMinimizePause => {
            settings.performance.minimize_pause = on;
            settings.performance.mark_custom();
        }
        Choice::PerformanceIdlePause => {
            settings.performance.idle_pause = on;
            settings.performance.mark_custom();
        }
        Choice::PerformanceGameEco => {
            settings.performance.game_eco = on;
            settings.performance.mark_custom();
        }
        Choice::PerformanceSurface(surface) => {
            set_motion_surface(&mut settings.performance, surface, on);
            settings.performance.mark_custom();
        }
        _ => {}
    }
}

/// One motion surface by display order, matching the persisted switches.
pub(super) fn motion_surface_enabled(
    performance: &crate::settings::PerformanceSettings,
    surface: usize,
) -> Option<bool> {
    use crate::settings::MotionSurface;
    let surface = match surface {
        0 => MotionSurface::Page,
        1 => MotionSurface::Hover,
        2 => MotionSurface::Sidebar,
        3 => MotionSurface::Popup,
        4 => MotionSurface::Image,
        5 => MotionSurface::Skeleton,
        6 => MotionSurface::Scroll,
        7 => MotionSurface::Sort,
        _ => return None,
    };
    Some(performance.motion_enabled(surface))
}

/// Write one motion surface by display order.
pub(super) fn set_motion_surface(
    performance: &mut crate::settings::PerformanceSettings,
    surface: usize,
    on: bool,
) {
    let target = match surface {
        0 => &mut performance.page_motion,
        1 => &mut performance.hover_motion,
        2 => &mut performance.sidebar_motion,
        3 => &mut performance.popup_motion,
        4 => &mut performance.image_motion,
        5 => &mut performance.skeleton_motion,
        6 => &mut performance.scroll_motion,
        7 => &mut performance.sort_motion,
        _ => return,
    };
    *target = on;
}

pub(super) fn proxy_status(settings: &AppSettings, lang: Lang) -> String {
    match settings.proxy_mode.as_str() {
        "system" => match settings.effective_proxy() {
            Some(url) => format!("{} · {}", pick(lang, "跟随系统", "System"), redact_proxy(&url)),
            None => pick(lang, "跟随系统（未检测到 HTTP 代理，按直连）", "System (no HTTP proxy detected)")
                .to_string(),
        },
        "manual" => match settings.effective_proxy() {
            Some(url) => format!("{} · {}", pick(lang, "手动", "Manual"), redact_proxy(&url)),
            None if settings.proxy_url.trim().is_empty() => pick(
                lang,
                "手动（未填写地址，按直连）",
                "Manual (no address, using direct)",
            )
            .to_string(),
            None => pick(
                lang,
                "手动（地址无效，按直连）",
                "Manual (invalid address, using direct)",
            )
            .to_string(),
        },
        _ => pick(lang, "直连", "Direct").to_string(),
    }
}

pub(super) fn format_cache_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}
