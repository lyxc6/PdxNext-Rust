use super::prelude::*;
use super::model::*;
use gpui_kit::component::sidebar::{Sidebar, SidebarCollapsible, SidebarMenu, SidebarMenuItem};
use gpui_kit::component::Icon;
/// The official Kit category navigation for wide windows.
///
/// Entries that live on the Settings route switch the local category; the
/// account, AI/MCP and update entries keep their own routes. Using the official
/// sidebar keeps focus, hover and selected rows consistent with Kit.
pub(super) fn settings_category_nav(
    active: SettingsSection,
    lang: Lang,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let weak = cx.weak_entity();
    let mut menu = SidebarMenu::new();
    for section in SETTINGS_NAV_ORDER {
        let weak = weak.clone();
        menu = menu.child(
            SidebarMenuItem::new(section.label(lang))
                .icon(Icon::new(section.icon()).size_4())
                .active(section == active)
                .on_click(move |_, window, app| {
                    let _ = weak.update(app, |this: &mut AppView, cx| {
                        this.open_settings_section(section, window, cx)
                    });
                }),
        );
    }
    Sidebar::new("settings-categories")
        .collapsible(SidebarCollapsible::None)
        .w(px(SETTINGS_NAV_WIDTH))
        .child(menu)
        .into_any_element()
}

/// The narrow-window replacement for the category column.
pub(super) fn settings_category_picker(
    active: SettingsSection,
    lang: Lang,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let weak = cx.weak_entity();
    Button::new("settings-category-picker")
        .label(active.label(lang))
        .dropdown_caret(true)
        .outline()
        .w_full()
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            SETTINGS_NAV_ORDER.iter().fold(menu, |menu, section| {
                let section = *section;
                let weak = weak.clone();
                menu.item(
                    PopupMenuItem::new(section.label(lang))
                        .checked(section == active)
                        .on_click(move |_, window, app| {
                            let _ = weak.update(app, |this: &mut AppView, cx| {
                                this.open_settings_section(section, window, cx)
                            });
                        }),
                )
            })
        })
        .into_any_element()
}

/// Below this form width the rows stack, as docs/design/UI-SPEC.md section 5 requires.
pub(super) const NARROW_FORM_WIDTH: f32 = 520.0;
/// Whether the settings form is narrower than 520 DIP.
///
/// `content_width` is the real area the shell gives the page, with the sidebar
/// and page margins already removed. The wide layout also spends the category
/// column and its gap, so the form can only use what is left.
pub(super) fn settings_form_narrow(content_width: f32, nav_compact: bool) -> bool {
    let form = if nav_compact {
        content_width.min(CONTENT_WIDTH)
    } else {
        (content_width - SETTINGS_NAV_WIDTH - SETTINGS_NAV_GAP).min(CONTENT_WIDTH)
    };
    form < NARROW_FORM_WIDTH
}

/// Whether the category navigation becomes a dropdown above the form.
pub(super) fn settings_nav_compact(content_width: f32) -> bool {
    content_width < SETTINGS_NAV_BREAKPOINT
}

/// The height of a group heading, which follows the density.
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
pub(super) fn font_choices(names: &[String], current: &str, interface: bool) -> Vec<FontChoice> {
    let mut choices = Vec::with_capacity(names.len() + 2);
    choices.push(if interface {
        FontChoice {
            family: theme::FONT_UI.to_string(),
            label: "系统默认 / System default".to_string(),
        }
    } else {
        FontChoice {
            family: String::new(),
            label: "跟随系统等宽 / System mono".to_string(),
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

/// A group heading with the hairline that separates it from the next group.
pub(super) fn group(label: impl Into<SharedString>) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .min_h(px(group_title_height()))
        .justify_end()
        .pb_2()
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(styled_text(label, TextKind::H3, theme::TEXT(), true))
}

/// A label, an optional description and one control on the shared right edge.
///
/// Wide rows let the label and description use all the space the control does
/// not need, so descriptions no longer wrap inside a 200 DIP column.
pub(super) fn row(
    label: impl Into<SharedString>,
    description: impl Into<SharedString>,
    control: AnyElement,
    narrow: bool,
) -> Div {
    let description = description.into();
    let height = if description.is_empty() {
        ROW_HEIGHT
    } else {
        ROW_HEIGHT_WITH_DETAIL
    };
    div()
        .w_full()
        .flex()
        .gap_3()
        .min_h(px(height))
        .py_2()
        .when(narrow, |row| row.flex_col().items_start())
        .when(!narrow, |row| row.items_start().gap_4())
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .min_w_0()
                .when(narrow, |label| label.w_full())
                .when(!narrow, |label| label.flex_1())
                .child(styled_text(label, TextKind::Body, theme::TEXT(), false))
                .when(!description.is_empty(), |text| {
                    text.child(styled_text(description, TextKind::Small, theme::MUTED(), false))
                }),
        )
        .child(
            div()
                .min_w_0()
                .when(narrow, |area| area.w_full())
                .when(!narrow, |area| {
                    area.w(px(CONTROL_COLUMN))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_end()
                })
                .child(control),
        )
}

/// One line of the typography preview, drawn in the chosen family.
pub(super) fn preview_line(
    text: impl Into<SharedString>,
    family: &str,
    size: f32,
    color: u32,
    semibold: bool,
) -> Label {
    let label = Label::new(text)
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
        Choice::FontScale => {
            settings.ui_font_scale = value.parse().unwrap_or(100);
        }
        Choice::CompactLists
        | Choice::AlwaysOnTop
        | Choice::OnlineImages
        | Choice::StartupLogging => {}
    }
}

/// Writes a boolean value into the settings.
pub(super) fn write_toggle(settings: &mut AppSettings, choice: Choice, on: bool) {
    match choice {
        Choice::CompactLists => settings.compact_lists = on,
        Choice::AlwaysOnTop => settings.window_always_on_top = on,
        Choice::OnlineImages => settings.online_images_enabled = on,
        Choice::StartupLogging => settings.startup_logging = on,
        _ => {}
    }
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
