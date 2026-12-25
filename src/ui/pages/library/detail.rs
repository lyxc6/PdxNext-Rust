//! Selected game detail panel for the library page.

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::label::Label;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::contracts::{GameInstallation, Route};
use crate::ui::motion;
use crate::ui::shared::*;
use crate::ui::shell::{game_monogram, AppView};
use crate::ui::theme;

use super::super::shared_page::*;

/// Fixed width of the detail column on wide windows. The poster grid is laid
/// out from the remaining width, so both panes share this one value.
pub(super) const LIBRARY_DETAIL_WIDTH: f32 = 430.0;

/// Render the selected game card: key art, identity, capability-gated actions
/// and installation facts. A failed art lookup still leaves a theme surface
/// with the game monogram, never a broken image.
pub(super) fn library_detail_panel(
    app: &AppView,
    game: Option<&GameInstallation>,
    active_id: Option<&str>,
    lang: Lang,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let typography = theme::typography();
    let table_size = typography.table();
    let helper_size = typography.helper();
    let title_size = typography.title_size();
    let ui_family = typography.font_family.clone();
    let mono_family = typography.mono_family.clone();
    let motion_resolution = motion::resolution(
        &app.settings.ui_motion,
        app.prefs.reduced_motion || cx.reduce_motion(),
    );
    let narrow = app.narrow;
    let detail_panel: AnyElement = if let Some(game) = game {
        let is_active = active_id == Some(game.id.as_str());
        let game_id_launch = game.id.clone();
        let game_id_set = game.id.clone();
        let game_id_mods = game.id.clone();
        let game_id_playsets = game.id.clone();
        let game_id_dlc = game.id.clone();
        let game_id_diag = game.id.clone();
        let capabilities = game.capabilities;
        let mut action_row = div().flex().flex_row().flex_wrap().items_center().gap_2();
        action_row = action_row.child(action_button(
            "library-launch",
            pick(lang, "启动游戏", "Launch game"),
            ButtonKind::Primary,
            cx.listener(move |this, _, _, cx| {
                let id = game_id_launch.clone();
                if this.active_game_id.as_deref() != Some(id.as_str()) {
                    this.set_active_game(id, cx);
                }
                this.launch_active(cx);
            }),
        ));
        if !is_active {
            action_row = action_row.child(action_button(
                "library-set-active",
                pick(lang, "设为当前游戏", "Set as current game"),
                ButtonKind::Secondary,
                cx.listener(move |this, _, _, cx| {
                    let id = game_id_set.clone();
                    this.set_active_game(id, cx);
                    this.notify_toast(
                        pick(this.lang, "已切换当前游戏", "Active game switched"),
                        Tone::Green,
                        cx,
                    );
                }),
            ));
        }
        if capabilities.mod_library {
            action_row = action_row.child(action_button(
                "library-manage-mods",
                pick(lang, "管理 Mod", "Manage mods"),
                ButtonKind::Secondary,
                cx.listener(move |this, _, window, cx| {
                    let id = game_id_mods.clone();
                    this.set_active_game(id, cx);
                    this.goto(Route::ModLibrary, window, cx);
                }),
            ));
        }
        if capabilities.playsets {
            action_row = action_row.child(action_button(
                "library-playsets",
                pick(lang, "播放集", "Playsets"),
                ButtonKind::Secondary,
                cx.listener(move |this, _, window, cx| {
                    let id = game_id_playsets.clone();
                    this.set_active_game(id, cx);
                    this.goto(Route::Playsets, window, cx);
                }),
            ));
        }
        let mut more_actions = div().flex().flex_row().flex_wrap().items_center().gap_1();
        if capabilities.dlc {
            more_actions = more_actions.child(action_button(
                "library-dlc",
                "DLC",
                ButtonKind::Ghost,
                cx.listener(move |this, _, window, cx| {
                    let id = game_id_dlc.clone();
                    this.set_active_game(id, cx);
                    this.goto(Route::Dlc, window, cx);
                }),
            ));
        }
        more_actions = more_actions.child(action_button(
            "library-diagnostics",
            pick(lang, "诊断", "Diagnostics"),
            ButtonKind::Ghost,
            cx.listener(move |this, _, window, cx| {
                let id = game_id_diag.clone();
                this.set_active_game(id, cx);
                this.goto(Route::Diagnostics, window, cx);
            }),
        ));
        let monogram = game_monogram(&game.id);
        let hero_height = if narrow { px(172.0) } else { px(220.0) };
        let hero_art = (app.library_home_pending.as_deref() != Some(game.id.as_str()))
            .then(|| app.library_art.detail_art(&game.id).cloned())
            .flatten();
        let hero: AnyElement = match hero_art {
            Some((path, true)) => {
                let fallback_monogram = monogram;
                let fallback_family = ui_family.clone();
                div()
                    .w_full()
                    .h(hero_height)
                    .flex_shrink_0()
                    .rounded_lg()
                    .bg(gpui::rgb(theme::SURFACE_HI()))
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .overflow_hidden()
                    .child(
                        img(path)
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .with_fallback(move || {
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Label::new(fallback_monogram)
                                            .text_color(gpui::rgb(theme::MUTED()))
                                            .text_size(px(title_size))
                                            .font_family(fallback_family.clone())
                                            .font_semibold(),
                                    )
                                    .into_any_element()
                            }),
                    )
                    .into_any_element()
            }
            Some((path, false)) => {
                let fallback_monogram = monogram;
                let fallback_family = ui_family.clone();
                div()
                    .w_full()
                    .h(hero_height)
                    .flex_shrink_0()
                    .rounded_lg()
                    .bg(gpui::rgb(theme::SURFACE_HI()))
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        img(path)
                            .w(px(240.0))
                            .h(px(116.0))
                            .object_fit(ObjectFit::Contain)
                            .with_fallback(move || {
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Label::new(fallback_monogram)
                                            .text_color(gpui::rgb(theme::MUTED()))
                                            .text_size(px(title_size))
                                            .font_family(fallback_family.clone())
                                            .font_semibold(),
                                    )
                                    .into_any_element()
                            }),
                    )
                    .into_any_element()
            }
            None => match bundled_game_art(&game.id) {
                Some(image) => div()
                    .w_full()
                    .h(hero_height)
                    .flex_shrink_0()
                    .rounded_lg()
                    .bg(gpui::rgb(theme::SURFACE_HI()))
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .overflow_hidden()
                    .child(img(image).size_full().object_fit(ObjectFit::Cover))
                    .into_any_element(),
                None => div()
                    .w_full()
                    .h(hero_height)
                    .flex_shrink_0()
                    .rounded_lg()
                    .bg(gpui::rgb(theme::SURFACE_HI()))
                    .border_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Label::new(monogram)
                            .text_color(gpui::rgb(theme::MUTED()))
                            .text_size(px(title_size))
                            .font_family(ui_family.clone())
                            .font_semibold(),
                    )
                    .into_any_element(),
            },
        };
        let capability_rows = [
            (capabilities.launch, pick(lang, "启动", "Launch")),
            (capabilities.playsets, pick(lang, "播放集", "Playsets")),
            (
                capabilities.mod_library,
                pick(lang, "Mod 库", "Mod library"),
            ),
            (capabilities.workshop, pick(lang, "创意工坊", "Workshop")),
            (
                capabilities.mod_studio,
                pick(lang, "Mod 创作", "Mod Studio"),
            ),
            (capabilities.dlc, "DLC"),
            (capabilities.saves, pick(lang, "存档", "Saves")),
            (
                capabilities.achievements,
                pick(lang, "成就", "Achievements"),
            ),
            (capabilities.diagnostics, pick(lang, "诊断", "Diagnostics")),
        ];
        let available_capabilities: Vec<&'static str> = capability_rows
            .iter()
            .filter_map(|(available, label)| available.then_some(*label))
            .collect();
        let version_text = if game.raw_version.trim().is_empty() {
            game.version.clone()
        } else {
            game.raw_version.clone()
        };
        let support_text = support_level_label(game.support, lang);
        card()
                .p_5()
                .gap_4()
                .child(hero)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    Label::new(game.display_name.clone())
                                        .text_color(gpui::rgb(theme::TEXT()))
                                        .text_size(px(title_size))
                                        .font_family(ui_family.clone())
                                        .font_semibold(),
                                )
                                .when(is_active, |this| {
                                    this.child(
                                        Label::new(pick(lang, "当前游戏", "Current game"))
                                            .text_color(gpui::rgb(theme::ACCENT()))
                                            .text_size(px(helper_size))
                                            .font_family(ui_family.clone()),
                                    )
                                }),
                        )
                        .child(
                            Label::new(meta_join(&[version_text.as_str(), support_text]))
                                .text_color(gpui::rgb(theme::MUTED()))
                                .text_size(px(table_size))
                                .font_family(mono_family.clone()),
                        )
                        .child(
                            Label::new(pick(
                                lang,
                                "单击预览 · 双击切换并返回首页 · 右键更多操作",
                                "Click to preview · Double-click to switch and go home · Right-click for more",
                            ))
                            .text_color(gpui::rgb(theme::MUTED()))
                            .text_size(px(helper_size))
                            .font_family(ui_family.clone()),
                        ),
                )
                .child(action_row)
                .child(div().w_full().h(px(1.0)).bg(gpui::rgb(theme::BORDER_SOFT())))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            Label::new(pick(lang, "安装位置", "Install location"))
                                .text_color(gpui::rgb(theme::MUTED()))
                                .text_size(px(helper_size))
                                .font_family(ui_family.clone()),
                        )
                        .child(
                            Label::new(game.install_root.display().to_string())
                                .text_color(gpui::rgb(theme::MUTED()))
                                .text_size(px(helper_size))
                                .font_family(mono_family.clone()),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .child(key_value(
                            "Steam App ID",
                            game.app_id
                                .map(|id| id.to_string())
                                .unwrap_or_else(|| "…".into()),
                        ))
                        .child(key_value(
                            pick(lang, "格式版本", "Format version"),
                            format_version_label(game, lang),
                        ))
                        .child(key_value(
                            pick(lang, "发现来源", "Discovery source"),
                            game.discovery_source.clone(),
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            Label::new(pick(lang, "支持的能力", "Supported capabilities"))
                                .text_color(gpui::rgb(theme::MUTED()))
                                .text_size(px(helper_size))
                                .font_family(ui_family.clone()),
                        )
                        .child(
                            Label::new(available_capabilities.join("  ·  "))
                                .text_color(gpui::rgb(theme::MUTED()))
                                .text_size(px(helper_size))
                                .font_family(ui_family.clone()),
                        ),
                )
                .child(more_actions)
                .into_any_element()
    } else {
        div()
            .flex()
            .items_center()
            .justify_center()
            .p_10()
            .child(
                Label::new(pick(lang, "从左侧选择游戏", "Select a game on the left"))
                    .text_color(gpui::rgb(theme::MUTED()))
                    .text_size(px(helper_size))
                    .font_family(ui_family.clone()),
            )
            .into_any_element()
    };
    let detail_panel = page_motion(
        div().w_full().child(detail_panel),
        (
            ElementId::from("library-detail"),
            game.map(|game| game.id.clone()).unwrap_or_default(),
        ),
        motion::MotionSpec::fade_slide(6.0).resolve(motion_resolution),
        |this, resolved, raw| {
            this.opacity(resolved.opacity(raw))
                .mt(px(resolved.offset_y(raw)))
        },
    );
    let container = div()
        .id("library-detail-scroll")
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        // Keep the last actions clear of the scroll viewport edge.
        .pb_8();
    if narrow {
        container
            .w_full()
            .child(detail_panel)
            .into_any_element()
    } else {
        container
            .w(px(LIBRARY_DETAIL_WIDTH))
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .child(detail_panel)
            .overflow_y_scrollbar()
            .into_any_element()
    }
}
