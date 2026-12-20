//! Detail column for the selected Mod in the Plan B Mod library.
//!
//! Shows only the selected Mod's own artwork, localized name, author/source,
//! and actual description with its translation underneath each paragraph.
//! Membership and technical details stay in the inventory and More menu.
//! Compatibility and missing prerequisites alone surface as short hints.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui_kit::component::button::{
    Button as KitButton, ButtonVariants as _, DropdownButton as KitDropdownButton,
};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::contracts::*;
use crate::ui::shared::*;
use crate::ui::shell::AppView;
use crate::ui::theme;

use super::super::shared_page::*;
use super::cover_b::{
    cover_lookup_pending, cover_meta_for, description_from_text, description_lookup_pending,
    description_record_for, ensure_description_translated,
};
use super::helpers::*;
use super::plan_b::*;

/// Width of the cover area inside the detail column.
pub(crate) const MOD_DETAIL_COVER_RATIO: f32 = 0.62;
pub(crate) const MOD_DETAIL_COVER_MIN: f32 = 150.0;
pub(crate) const MOD_DETAIL_COVER_MAX: f32 = 230.0;
/// The cover uses a 16:9 frame like the Workshop preview it comes from.
pub(crate) fn mod_detail_cover_width(panel_width: f32) -> f32 {
    (panel_width * MOD_DETAIL_COVER_RATIO).clamp(MOD_DETAIL_COVER_MIN, MOD_DETAIL_COVER_MAX)
}

impl AppView {
    pub(crate) fn modlib_b_detail_panel(
        &self,
        cx: &mut Context<Self>,
        entry: Option<ModEntry>,
        game: &GameInstallation,
        translations: &HashMap<String, String>,
        thumbnails: &[(String, PathBuf)],
        workshop_app_id: Option<u32>,
        panel_width: f32,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let ui_font = typography.font_family.clone();
        let helper = typography.helper();
        let section = typography.section_size();
        let mut column = div().w_full().flex().flex_col().gap_3();

        let Some(entry) = entry else {
            return column
                .child(
                    card()
                        .p_4()
                        .gap_2()
                        .child(mod_typography_label(
                            pick(lang, "选择一个 Mod 查看详情", "Select a mod for details"),
                            section,
                            &ui_font,
                            theme::TEXT(),
                            true,
                        ))
                        .child(mod_typography_label(
                            pick(
                                lang,
                                "从左侧库存选择条目，查看封面、作者、来源与真实简介。",
                                "Choose an inventory item to inspect its artwork, author, source and actual description.",
                            ),
                            helper,
                            &ui_font,
                            theme::MUTED(),
                            false,
                        )),
                )
                .into_any_element();
        };

        let selected_name = entry.name.trim().to_string();
        let selected_translation = translations
            .get(&entry.name)
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty());
        let meta = cover_meta_for(&mod_stable_key(&entry));
        let source_label = mod_source_label(entry.source, lang);
        let mismatch = mod_supported_mismatch(&entry.supported_version, &game.version);
        let supported = entry.supported_version.trim().to_string();
        let dependencies = crate::mods::dependencies_for(game, &entry);
        let installed_ids: HashSet<String> = self.mods.iter().map(mod_stable_key).collect();
        let missing_deps: Vec<String> = dependencies
            .iter()
            .filter(|dep| !installed_ids.contains(&dep.trim().to_ascii_lowercase()))
            .cloned()
            .collect();
        let has_directory = mod_working_directory(&entry).is_some();
        let workshop_target = mod_library_workshop_target(
            entry.workshop_id.as_deref(),
            workshop_app_id,
        );
        let has_workshop = entry.workshop_id.is_some() || game.app_id.is_some();
        let source_key = mod_stable_key(&entry);

        // The Chinese UI leads with the same live localized title the list
        // already uses. A same-language echo is one title, not two lines.
        let localized_primary = lang == Lang::Zh
            && selected_translation.as_deref().is_some_and(|text| text != selected_name);
        let primary = if localized_primary {
            selected_translation.clone().unwrap_or_else(|| selected_name.clone())
        } else {
            selected_name.clone()
        };
        let subtitle = localized_primary.then_some(selected_name.clone());

        // A real local short_description wins over online copy. When the
        // Workshop page adds actual prose, it joins the local text instead of
        // disappearing behind it.
        let local_text = description_from_text(&entry.description);
        let workshop_text = meta
            .description
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty() && *text != local_text.as_str())
            .map(str::to_string);
        let source_text = match (local_text.is_empty(), workshop_text) {
            (true, Some(remote)) => remote,
            (false, Some(remote)) => format!("{local_text}\n\n{remote}"),
            (false, None) => local_text,
            (true, None) => String::new(),
        };
        ensure_description_translated(
            self.settings.clone(),
            self.data_root.clone(),
            &source_key,
            &source_text,
            cx,
        );
        let description_record = description_record_for(&self.settings, &source_key, &source_text);
        let description_pending = description_lookup_pending(&self.settings, &source_key, &source_text);

        let local_source = mod_thumbnail_source(&entry, &game.id, thumbnails);
        let cover_path = meta
            .cover_path
            .clone()
            .filter(|path| path.is_file())
            .or(local_source);
        let mut detail = card().p_4().gap_3();
        let cover_width = mod_detail_cover_width(panel_width);
        detail = detail
            .child(
                div().w_full().flex().justify_center().child(mod_thumbnail(
                    cover_path,
                    cover_width,
                    (cover_width * 9.0 / 16.0).round(),
                    true,
                    mod_source_glyph(entry.source),
                    true,
                )),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        mod_typography_label(primary, section, &ui_font, theme::TEXT(), true)
                            .w_full()
                            .min_w_0()
                            .whitespace_normal(),
                    )
                    .when_some(subtitle, |this, original| {
                        this.child(
                            mod_typography_label(original, helper, &ui_font, theme::MUTED(), false)
                                .w_full()
                                .min_w_0()
                                .whitespace_normal(),
                        )
                    }),
            );

        let author = meta.author.as_deref().map(str::trim).filter(|text| !text.is_empty());
        let attribution = match (author, entry.source) {
            (Some(author), ModSource::Local) => Some(author.to_string()),
            (Some(author), _) => Some(format!("{author} · {source_label}")),
            (None, _) => Some(source_label.to_string()),
        };
        detail = detail.child(
            mod_typography_label(attribution.unwrap_or_default(), helper, &ui_font, theme::MUTED(), false)
                .w_full()
                .min_w_0()
                .whitespace_normal(),
        );

        if !missing_deps.is_empty() {
            detail = detail.child(info_banner(
                format!("{}：{}", pick(lang, "缺少前置", "Missing prerequisite"), missing_deps.join("、")),
                Tone::Gold,
            ));
        } else if mismatch {
            let target = if supported.is_empty() || supported == "…" {
                pick(lang, "版本未知", "unknown version").to_string()
            } else {
                supported.clone()
            };
            detail = detail.child(info_banner(
                format!("{} {} · {} {}", pick(lang, "声明支持", "Targets"), target, pick(lang, "当前游戏", "current"), game.version),
                Tone::Gold,
            ));
        }
        if let Some(warning) = entry.warning.as_deref().map(str::trim).filter(|text| !text.is_empty()) {
            detail = detail.child(info_banner(warning.to_string(), Tone::Gold));
        }

        // Prose is the central body: extract every real paragraph from the
        // descriptor and Workshop page; never invent a purpose or show a
        // truncated "summary". Each translated paragraph follows its source.
        if !source_text.is_empty() {
            let mut prose = div().w_full().min_w_0().flex().flex_col().gap_3();
            if let Some(blocks) = description_record.and_then(|record| record.blocks) {
                for (index, block) in blocks.blocks.into_iter().enumerate() {
                    prose = prose.child(
                        div()
                            .id(("modlib-description-block", index))
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                mod_typography_label(block.source, helper, &ui_font, theme::MUTED(), false)
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal(),
                            )
                            .when_some(block.translated.filter(|text| !text.trim().is_empty()), |this, translated| {
                                this.child(
                                    mod_typography_label(translated, helper, &ui_font, theme::TEXT(), false)
                                        .w_full()
                                        .min_w_0()
                                        .whitespace_normal(),
                                )
                            }),
                    );
                }
            } else {
                for (index, paragraph) in source_text.split("\n\n").map(str::trim).filter(|text| !text.is_empty()).enumerate() {
                    prose = prose.child(
                        mod_typography_label(paragraph, helper, &ui_font, theme::MUTED(), false)
                            .id(("modlib-description-paragraph", index))
                            .w_full()
                            .min_w_0()
                            .whitespace_normal(),
                    );
                }
            }
            detail = detail.child(prose);
        } else if description_pending || cover_lookup_pending(&source_key) {
            detail = detail.child(
                mod_typography_label(
                    pick(lang, "正在读取工坊简介…", "Loading the Workshop description…"),
                    helper,
                    &ui_font,
                    theme::MUTED(),
                    false,
                )
                .w_full()
                .whitespace_normal(),
            );
        } else if workshop_target.is_some() {
            detail = detail.child(
                mod_typography_label(
                    pick(lang, "暂无可用简介。", "No description is available."),
                    helper,
                    &ui_font,
                    theme::MUTED(),
                    false,
                )
                .w_full()
                .whitespace_normal(),
            );
        } else {
            detail = detail.child(
                mod_typography_label(
                    pick(lang, "此条目没有本地简介，也没有可打开的工坊详情。", "This item has no local description and no Workshop page to open."),
                    helper,
                    &ui_font,
                    theme::MUTED(),
                    false,
                )
                .w_full()
                .whitespace_normal(),
            );
        }

        // Exactly one primary action when available. Local and external opens
        // move into the adjacent overflow menu; the panel never repeats add
        // membership, version facts, owners, technical fields or an inline
        // compatibility wall of buttons.
        let mut actions = div().w_full().flex().flex_row().items_center().gap_2();
        if let Some((app_id, workshop_id)) = workshop_target {
            let game_id = game.id.clone();
            actions = actions.child(
                KitButton::new("modlib-view-workshop-detail")
                    .small()
                    .primary()
                    .label(pick(lang, "查看工坊详情", "View Workshop details"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_workshop_item_direct(
                            &game_id,
                            app_id,
                            &workshop_id.to_string(),
                            Route::ModLibrary,
                            window,
                            cx,
                        );
                    }))
                    .into_any_element(),
            );
        }
        let menu_entry = entry.clone();
        let menu_game = game.clone();
        let menu_version = entry.version.trim().to_string();
        let menu_supported = supported.clone();
        let menu_size = if entry.size_bytes > 0 {
            Some(format_size(entry.size_bytes))
        } else {
            None
        };
        let has_menu_actions = has_directory
            || has_workshop
            || !has_directory
            || !menu_version.is_empty()
            || !menu_supported.is_empty()
            || menu_size.is_some();
        if has_menu_actions {
            let view = cx.entity().clone();
            actions = actions.child(
                KitDropdownButton::new("modlib-detail-more")
                    .small()
                    .ghost()
                    .button(
                        KitButton::new("modlib-detail-more-trigger")
                            .small()
                            .ghost()
                            .label(pick(lang, "更多", "More"))
                            .tooltip(pick(lang, "打开目录、外部链接或修复路径", "Open folder, external link or repair path")),
                    )
                    .menu_accessibility_label(pick(lang, "更多操作", "More actions"))
                    .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                        let mut menu = menu;
                        if has_directory {
                            let view = view.clone();
                            let row = menu_entry.clone();
                            menu = menu.item(
                                PopupMenuItem::new(pick(lang, "打开目录", "Open folder")).on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |this, cx| this.open_mod_directory(&row, cx));
                                }),
                            );
                        }
                        if has_workshop {
                            let view = view.clone();
                            let row = menu_entry.clone();
                            let game = menu_game.clone();
                            menu = menu.item(
                                PopupMenuItem::new(
                                    if menu_entry.workshop_id.is_some() {
                                        pick(lang, "打开工坊页面", "Open Workshop page")
                                    } else {
                                        pick(lang, "打开工坊入口", "Open Workshop hub")
                                    },
                                )
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |this, cx| this.open_mod_workshop(&row, &game, cx));
                                }),
                            );
                        }
                        if !menu_version.is_empty() || !menu_supported.is_empty() || menu_size.is_some() {
                            let mut details = Vec::new();
                            if !menu_version.is_empty() {
                                details.push(format!("{} {}", pick(lang, "版本", "Version"), menu_version));
                            }
                            if !menu_supported.is_empty() && menu_supported != "…" {
                                details.push(format!("{} {}", pick(lang, "支持", "Supports"), menu_supported));
                            }
                            if let Some(size) = menu_size.as_deref() {
                                details.push(size.to_string());
                            }
                            menu = menu.item(
                                PopupMenuItem::new(details.join(" · ")).disabled(true),
                            );
                        }
                        if !has_directory {
                            let view = view.clone();
                            menu = menu.item(
                                PopupMenuItem::new(pick(lang, "检查并修复路径", "Check & repair path")).on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |this, cx| this.repair_selected_mod_path(cx));
                                }),
                            );
                        }
                        menu
                    })
                    .into_any_element(),
            );
        }
        detail = detail.child(actions);
        column = column.child(detail);
        column.into_any_element()
    }
}
