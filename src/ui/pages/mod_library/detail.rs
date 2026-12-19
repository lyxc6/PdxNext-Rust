//! Mod library detail panel: selected Mod facts and actions.

//! Mod library page rendering.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::component::label::Label;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::contracts::*;

use crate::ui::shared::*;
use crate::ui::shell::{AppView};
use crate::ui::theme;

use super::super::shared_page::*;
use super::helpers::*;
impl AppView {
    pub(crate) fn mod_library_detail_panel(
        &self,
        cx: &mut Context<Self>,
        entry: Option<ModEntry>,
        game: &GameInstallation,
        translations: &HashMap<String, String>,
        cached_workshop_thumbnails: &[(String, PathBuf)],
        workshop_app_id: Option<u32>,
        read_only: bool,
        saving: bool,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let title_size = typography.title_size();
        let section_size = typography.section_size();
        let helper_size = typography.helper();
        let ui_font = typography.font_family.clone();
        if let Some(entry) = entry {
            let selected_enabled = entry.enabled;
            let selected_id = entry.id.clone();
            let selected_name = entry.name.clone();
            let selected_translation = translations.get(&entry.name).cloned();
            let selected_source = mod_source_label(entry.source, lang);
            let selected_version = if entry.version.trim().is_empty()
                || entry.version.trim() == "…"
            {
                "…".to_string()
            } else {
                format!("v{}", entry.version)
            };
            let selected_supported = if entry.supported_version.trim().is_empty()
                || entry.supported_version.trim() == "…"
            {
                pick(lang, "版本未知", "version unknown").to_string()
            } else {
                entry.supported_version.clone()
            };
            let selected_warning = entry.warning.clone();
            let selected_size = format_size(entry.size_bytes);
            let selected_workshop_id = entry.workshop_id.clone();
            let selected_description = entry.description.trim().to_string();
            let selected_thumbnail = mod_thumbnail(
                mod_thumbnail_source(&entry, &game.id, &cached_workshop_thumbnails),
                288.0,
                162.0,
                true,
                mod_source_glyph(entry.source),
                true,
            );
            let has_directory = mod_working_directory(&entry).is_some();
            let has_workshop = selected_workshop_id.is_some() || game.app_id.is_some();
            let workshop_label = if selected_workshop_id.is_some() {
                pick(lang, "打开工坊页面", "Open Workshop item")
            } else {
                pick(lang, "打开工坊入口", "Open Workshop hub")
            };
            let target_set = self
                .playsets
                .iter()
                .filter(|set| set.game_id.eq_ignore_ascii_case(&game.id))
                .find(|set| set.active)
                .or_else(|| {
                    self.playsets
                        .iter()
                        .find(|set| set.game_id.eq_ignore_ascii_case(&game.id))
                });
            let add_to_playset_label = match target_set {
                Some(set) => format!("加入「{}」", ellipsize(&set.name, 12)),
                None => pick(lang, "创建集合并加入", "Add to new playset").to_string(),
            };
            let toggle_label = if selected_enabled {
                pick(lang, "停用此 Mod", "Disable this mod")
            } else {
                pick(lang, "启用此 Mod", "Enable this mod")
            };
            let toggle_button = if read_only || saving {
                disabled_button(
                    toggle_label,
                    if selected_enabled {
                        ButtonKind::Secondary
                    } else {
                        ButtonKind::Primary
                    },
                )
            } else {
                let target = !selected_enabled;
                let id = selected_id.clone();
                action_button(
                    "detail-toggle-mod",
                    toggle_label,
                    if selected_enabled {
                        ButtonKind::Secondary
                    } else {
                        ButtonKind::Primary
                    },
                    cx.listener(move |this, _, _, cx| this.toggle_mod(id.clone(), target, cx)),
                )
            };
            let mod_id_add = selected_id.clone();
            let add_button = action_button(
                "modlib-add-to-playset",
                add_to_playset_label,
                ButtonKind::Secondary,
                cx.listener(move |this, _, _, cx| {
                    this.add_mod_to_target_playset(mod_id_add.clone(), cx);
                }),
            );
            let directory_entry = entry.clone();
            let directory_button = action_button(
                "modlib-open-directory",
                pick(lang, "打开目录", "Open folder"),
                ButtonKind::Ghost,
                cx.listener(move |this, _, _, cx| {
                    this.open_mod_directory(&directory_entry, cx);
                }),
            );
            let workshop_entry = entry.clone();
            let workshop_game = game.clone();
            let workshop_button = action_button(
                "modlib-open-workshop",
                workshop_label,
                ButtonKind::Ghost,
                cx.listener(move |this, _, _, cx| {
                    this.open_mod_workshop(&workshop_entry, &workshop_game, cx);
                }),
            );
            let mut utility_actions = div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1();
            if has_directory {
                utility_actions = utility_actions.child(directory_button);
            }
            if has_workshop {
                utility_actions = utility_actions.child(workshop_button);
            }
            let mut has_utility_actions = has_directory || has_workshop;
            if let (Some(workshop_id), Some(app_id)) =
                (selected_workshop_id.clone(), workshop_app_id)
            {
                let game_id = game.id.clone();
                utility_actions = utility_actions.child(action_button(
                    "modlib-view-workshop-detail",
                    pick(lang, "查看工坊详情", "View Workshop details"),
                    ButtonKind::Secondary,
                    cx.listener(move |this, _, window, cx| {
                        this.open_workshop_item_direct(
                            &game_id,
                            app_id,
                            &workshop_id,
                            Route::ModLibrary,
                            window,
                            cx,
                        );
                    }),
                ));
                has_utility_actions = true;
            }
            if !has_directory {
                utility_actions = utility_actions.child(action_button(
                    "modlib-repair-path",
                    pick(lang, "检查并修复路径", "Check & repair path"),
                    ButtonKind::Secondary,
                    cx.listener(|this, _, _, cx| this.repair_selected_mod_path(cx)),
                ));
                has_utility_actions = true;
            }
            let load_format = load_format_label(&game);
            let selected_meta = format!(
                "{}  ·  {}  ·  {} {}",
                selected_source,
                selected_version,
                pick(lang, "支持", "for"),
                selected_supported
            );
            let selected_mismatch =
                mod_supported_mismatch(&entry.supported_version, &game.version);
            card()
                .p_5()
                .gap_3()
                .child(selected_thumbnail)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            mod_typography_label(
                                selected_name,
                                title_size,
                                &ui_font,
                                theme::TEXT(),
                                true,
                            ),
                        )
                        .when_some(selected_translation.clone(), |this, text| {
                            this.child(mod_typography_label(
                                text,
                                helper_size,
                                &ui_font,
                                theme::MUTED(),
                                false,
                            ))
                        })
                        .child(
                            Label::new(if selected_enabled {
                                pick(lang, "已启用", "Enabled")
                            } else {
                                pick(lang, "已停用", "Disabled")
                            })
                            .text_color(gpui::rgb(if selected_enabled {
                                theme::ACCENT_HOVER()
                            } else {
                                theme::MUTED()
                            }))
                            .text_size(px(helper_size))
                            .font_family(ui_font.clone()),
                        ),
                )
                .child(styled_text(selected_meta, TextKind::Small, theme::MUTED(), false))
                .when(selected_mismatch, |this| {
                    this.child(info_banner(
                        format!(
                            "{} {} · {} {}",
                            pick(lang, "Mod 声明支持", "Mod targets"),
                            selected_supported,
                            pick(lang, "当前游戏", "current game"),
                            game.version
                        ),
                        Tone::Gold,
                    ))
                })
                .when(!selected_description.is_empty(), |this| {
                    this.child(bilingual_description(&selected_description, None))
                })
                .when(selected_warning.is_some(), |this| {
                    this.child(info_banner(
                        selected_warning.unwrap_or_default(),
                        Tone::Gold,
                    ))
                })
                .child(
                    div()
                        .w_full()
                        .h(px(1.0))
                        .bg(gpui::rgb(theme::BORDER_SOFT())),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(toggle_button)
                        .when(game.capabilities.playsets, |this| {
                            this.child(add_button)
                        }),
                )
                .when(has_utility_actions, |this| this.child(utility_actions))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(key_value(
                            pick(lang, "版本", "Version"),
                            selected_version,
                        ))
                        .child(key_value(
                            pick(lang, "支持版本", "Supported game"),
                            selected_supported,
                        ))
                        .child(key_value(pick(lang, "大小", "Size"), selected_size))
                        .child(key_value(pick(lang, "加载格式", "Load format"), load_format))
                        .child(key_value("Mod ID", selected_id))
                        .when_some(selected_workshop_id, |this, workshop_id| {
                            this.child(key_value("Workshop ID", workshop_id))
                        }),
                )
                .into_any_element()
        } else {
            card()
                .p_5()
                .gap_2()
                .child(
                    mod_typography_label(
                        pick(lang, "选择一个 Mod", "Select a mod"),
                        section_size,
                        &ui_font,
                        theme::TEXT(),
                        true,
                    ),
                )
                .child(muted(pick(
                    lang,
                    "从左侧列表选择条目以查看来源、版本与启用状态。",
                    "Choose an item from the list to inspect its source, version and enabled state.",
                )))
                .into_any_element()
        }
    }
}
