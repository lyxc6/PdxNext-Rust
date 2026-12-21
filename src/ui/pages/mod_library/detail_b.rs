//! Detail column for the selected Mod in the Plan B Mod library.
//!
//! Shows only the selected Mod's own artwork, localized name, author/source,
//! and actual description with its translation underneath each paragraph.
//! Membership and technical details stay in the inventory and More menu.
//! Compatibility and missing prerequisites alone surface as short hints.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Icon, IconName, Sizable as _};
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Cities1Package {
    code_plugin: bool,
    assets: bool,
    required: bool,
}

impl Cities1Package {
    fn from_entry(entry: &ModEntry, lang: Lang) -> Option<(Self, &'static str)> {
        if !entry.tags.iter().any(|tag| tag.eq_ignore_ascii_case("cities1")) {
            return None;
        }
        // The scanner writes `plugin` only for packages with an actual code
        // plugin. `asset` means at least one .crp asset; neither means the
        // package has nothing the game can apply.
        let package = Self {
            code_plugin: entry.tags.iter().any(|tag| tag.eq_ignore_ascii_case("plugin")),
            assets: entry.tags.iter().any(|tag| tag.eq_ignore_ascii_case("asset")),
            required: entry.tags.iter().any(|tag| tag.eq_ignore_ascii_case("required")),
        };
        let kind = match (package.code_plugin, package.assets) {
            (true, true) => pick(lang, "代码与资产", "Code and assets"),
            (true, false) if package.required => {
                pick(lang, "必需前置插件", "Required dependency plugin")
            }
            (true, false) => pick(lang, "代码插件", "Code plugin"),
            (false, true) => pick(lang, "资产", "Assets"),
            (false, false) => pick(lang, "未识别内容", "Unrecognized content"),
        };
        Some((package, kind))
    }

    fn detail_note(self, lang: Lang) -> &'static str {
        match (self.code_plugin, self.assets, self.required) {
            (false, true, _) => pick(
                lang,
                "播放集无法启停或排除 .crp 资产。排除资产需要 Skyve 伴随 Mod，本应用不写入 AssetConfig.xml。",
                "This package contains assets only and is identified and listed here. PdxNext playsets do not enable, disable or exclude .crp assets. Asset toggles need the Skyve companion mod to write AssetConfig.xml; this page does not change that configuration.",
            ),
            (true, true, true) => pick(
                lang,
                "这是包含资产的必需前置插件。应用含它的播放集时会保持该插件启用；其中的 .crp 资产不会被启用、停用或排除。一代播放集不控制加载顺序。",
                "This required plugin also contains assets. Applying a playset keeps the plugin enabled; its .crp assets are not enabled, disabled or excluded. Cities: Skylines playsets do not control load order.",
            ),
            (true, true, false) => pick(
                lang,
                "此包同时包含代码插件与 .crp 资产。加入播放集只记录成员关系；在播放集页应用该集时，只写入该包的代码插件启用键，其中的资产不会被启用、停用或排除。一代播放集不控制加载顺序。",
                "This package contains both a code plugin and .crp assets. Adding it to a playset records membership only. Applying that set on the playsets page writes only the package's code-plugin enable key; its assets are not enabled, disabled or excluded. Cities: Skylines playsets do not control load order.",
            ),
            (true, false, true) => pick(
                lang,
                "必需前置插件。应用含它的播放集时会保持该插件启用，不能停用。一代播放集不控制加载顺序。",
                "Required dependency plugin. Applying a playset keeps it enabled and cannot disable it. Cities: Skylines playsets do not control load order.",
            ),
            (true, false, false) => pick(
                lang,
                "加入播放集后，在播放集页应用即可更新插件启用状态。加载顺序由 Skyve 伴随 Mod 管理，本应用不写入 ModConfig.xml。",
                "Code plugin. Adding it to a playset records membership only; applying that set on the playsets page is when the Cities: Skylines adapter writes its enabled state. Cities: Skylines playsets do not control load order; ordering needs Skyve's ModConfig.xml and companion mod, which are not written here.",
            ),
            (false, false, _) => pick(
                lang,
                "包内未发现 .dll 插件或 .crp 资产，无法作为插件加入播放集。",
                "No .dll plugin or .crp asset was found in this package; there is no plugin to add to a playset.",
            ),
        }
    }

    fn can_add(self) -> bool {
        self.code_plugin
    }
}

/// The scanner repeats package-kind advice in `warning`. The detail already
/// presents that advice with the right asset/plugin distinction, so keep only
/// the remaining facts such as state errors, conflicts or duplicate installs.
fn cities1_warning_remainder(warning: &str) -> String {
    let mut remaining = Vec::new();
    for part in warning.split('；').map(str::trim).filter(|part| !part.is_empty()) {
        let covered = part.starts_with("一代资产仅识别与分类")
            || part.starts_with("散装 .crp 资产仅识别与分类")
            || part.starts_with("包内资产仅识别")
            || part.starts_with("启停或排除需要 Skyve 伴随 Mod 的 AssetConfig")
            || part.starts_with("一代 AssetConfig.xml 依赖 Skyve 伴随 Mod")
            || part.starts_with("可切换的是该包的代码插件启用键")
            || part == "这里不修改该配置" || part == "应用时保持启用"
            || part.starts_with("必需前置插件不可禁用")
            || part.starts_with("目录内未发现 .dll");
        if !covered {
            remaining.push(part);
        }
    }
    remaining.join("；")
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
        _panel_width: f32,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let ui_font = typography.font_family.clone();
        let helper = typography.helper();
        let section = typography.section_size();
        let body_size = typography.table();
        let mut column = div()
            .w_full()
            .min_h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3();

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
        let meta = cover_meta_for(&super::cover_b::cover_key(&entry));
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
        let workshop_target = mod_library_workshop_target(
            entry.workshop_id.as_deref(),
            workshop_app_id,
        );
        let source_key = super::cover_b::cover_key(&entry);
        let cities1 = Cities1Package::from_entry(&entry, lang);
        let subtitle = selected_translation.filter(|text| text != &selected_name);
        let primary = selected_name;

        // A real local short_description wins over online copy. A scanner's
        // structural one-line summary (asset/plugin inventory) is shown as a
        // fact row below instead of masquerading as prose or being translated.
        let raw_local_text = description_from_text(&entry.description);
        let local_text = if cities1.is_some()
            && raw_local_text.starts_with("Cities: Skylines 一代 · ")
        {
            String::new()
        } else {
            raw_local_text
        };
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
        let description_pending =
            description_lookup_pending(&self.settings, &source_key, &source_text);

        let local_source = mod_thumbnail_source(&entry, &game.id, thumbnails);
        let cover_path = meta
            .cover_path
            .clone()
            .filter(|path| path.is_file())
            .or(local_source);
        let mut detail = card().min_h_full().p_4().gap_3();
        if let Some(path) = cover_path {
            let banner = div()
                .w_full()
                .h(px(148.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .bg(gpui::rgb(theme::BG()))
                .border_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .overflow_hidden()
                .child(img(path).size_full().object_fit(ObjectFit::Contain));
            detail = detail.child(banner);
        }
        let heading = div()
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
            });
        detail = detail.child(heading);

        let author = meta
            .author
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        let attribution = match (author, entry.source) {
            (Some(author), ModSource::Local) => author.to_string(),
            (Some(author), _) => format!("{author} · {source_label}"),
            (None, _) => source_label.to_string(),
        };

        if !missing_deps.is_empty() {
            detail = detail.child(detail_warning_note(
                format!(
                    "{}：{}",
                    pick(lang, "缺少前置", "Missing prerequisite"),
                    missing_deps.join("、")
                ),
                helper,
                &ui_font,
            ));
        } else if mismatch {
            detail = detail.child(detail_warning_note(
                format!(
                    "{} {} · {} {}",
                    pick(lang, "声明支持", "Targets"),
                    supported,
                    pick(lang, "当前游戏", "current"),
                    game.version
                ),
                helper,
                &ui_font,
            ));
        }
        if let Some((package, _)) = cities1 {
            detail = detail.child(detail_note(
                package.detail_note(lang),
                helper,
                &ui_font,
                theme::MUTED(),
            ));
        }
        let scanner_warning = entry
            .warning
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        if let Some(warning) = scanner_warning {
            let remainder = if cities1.is_some() {
                cities1_warning_remainder(warning)
            } else {
                warning.to_string()
            };
            if !remainder.is_empty() && remainder != entry.description.trim() {
                detail = detail.child(detail_warning_note(remainder, helper, &ui_font));
            }
        }

        detail = detail.child(self.modlib_detail_actions(cx, game, entry.clone(), workshop_target));

        // Structured metadata rows keep the inspector informative even when
        // the Workshop page has no prose description.
        let target_playset = page_state_snapshot().target_playset_id.and_then(|id| {
            self.modlib_playsets_for(game)
                .into_iter()
                .find(|set| set.id == id)
        });
        let joined = target_playset
            .as_ref()
            .is_some_and(|set| member_of(set, &entry));
        let joined_disabled = target_playset
            .as_ref()
            .and_then(|set| member_enabled(set, &entry))
            .is_some_and(|enabled| !enabled);
        let can_add = cities1.as_ref().map_or(true, |(package, _)| package.can_add());
        let mut meta_rows: Vec<(String, String, u32)> = Vec::new();
        meta_rows.push((
            pick(lang, "来源", "Source").to_string(),
            attribution,
            theme::TEXT(),
        ));
        if let Some((package, kind)) = cities1 {
            let value = if !package.can_add() {
                format!("{kind} · {}", pick(lang, "不加入播放集", "not a playset member"))
            } else {
                kind.to_string()
            };
            meta_rows.push((pick(lang, "类型", "Type").to_string(), value, theme::TEXT()));
        }
        if known_version(&supported) {
            meta_rows.push((
                pick(lang, "支持游戏版本", "Game version").to_string(),
                supported.clone(),
                if mismatch { theme::GOLD() } else { theme::TEXT() },
            ));
        }
        if known_version(&entry.version) {
            meta_rows.push((
                pick(lang, "Mod 版本", "Mod version").to_string(),
                entry.version.trim().to_string(),
                theme::TEXT(),
            ));
        }
        if entry.size_bytes > 0 {
            meta_rows.push((
                pick(lang, "大小", "Size").to_string(),
                format_size(entry.size_bytes),
                theme::TEXT(),
            ));
        }
        if let Some(target_set) = target_playset.as_ref() {
            let status = if !can_add {
                pick(lang, "仅查看", "View only").to_string()
            } else if joined_disabled {
                format!("{}（{}）", target_set.name.trim(), pick(lang, "已停用", "disabled"))
            } else if joined {
                format!("{}（{}）", target_set.name.trim(), pick(lang, "已加入", "joined"))
            } else {
                format!("{}（{}）", target_set.name.trim(), pick(lang, "未加入", "not joined"))
            };
            meta_rows.push((
                pick(lang, "目标播放集", "Target playset").to_string(),
                status,
                theme::TEXT(),
            ));
        }
        if let Some(ws_id) = entry
            .workshop_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty() && *id != "0")
        {
            meta_rows.push((
                pick(lang, "工坊 ID", "Workshop ID").to_string(),
                ws_id.to_string(),
                theme::MUTED(),
            ));
        }
        let mut meta_section = div()
            .w_full()
            .min_w_0()
            .pt_3()
            .border_t_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .flex()
            .flex_col()
            .gap_2();
        for (index, (key, value, value_color)) in meta_rows.into_iter().enumerate() {
            meta_section = meta_section.child(
                div()
                    .id(("modlib-meta-row", index))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        mod_typography_label(key, helper, &ui_font, theme::MUTED(), false)
                            .flex_shrink_0(),
                    )
                    .child(
                        mod_typography_label(value, helper, &ui_font, value_color, false)
                            .min_w_0()
                            .truncate(),
                    ),
            );
        }
        detail = detail.child(meta_section);

        let mut prose_section = div()
            .w_full()
            .min_w_0()
            .pt_3()
            .border_t_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
            .flex()
            .flex_col()
            .gap_2()
            .child(mod_typography_label(
                pick(lang, "简介", "Description"),
                helper,
                &ui_font,
                theme::MUTED(),
                true,
            ));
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
                                mod_typography_label(
                                    block.source,
                                    body_size,
                                    &ui_font,
                                    theme::MUTED(),
                                    false,
                                )
                                .w_full()
                                .min_w_0()
                                .whitespace_normal(),
                            )
                            .when_some(
                                block.translated.filter(|text| !text.trim().is_empty()),
                                |this, translated| {
                                    this.child(
                                        mod_typography_label(
                                            translated,
                                            body_size,
                                            &ui_font,
                                            theme::TEXT(),
                                            false,
                                        )
                                        .w_full()
                                        .min_w_0()
                                        .whitespace_normal(),
                                    )
                                },
                            ),
                    );
                }
            } else {
                for (index, paragraph) in source_text
                    .split('\n')
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .enumerate()
                {
                    prose = prose.child(
                        mod_typography_label(
                            paragraph,
                            body_size,
                            &ui_font,
                            theme::MUTED(),
                            false,
                        )
                        .id(("modlib-description-paragraph", index))
                        .w_full()
                        .min_w_0()
                        .whitespace_normal(),
                    );
                }
            }
            prose_section = prose_section.child(prose);
        } else if description_pending || cover_lookup_pending(&source_key) {
            prose_section = prose_section.child(
                mod_typography_label(
                    pick(lang, "正在读取工坊简介…", "Loading the Workshop description…"),
                    helper,
                    &ui_font,
                    theme::MUTED(),
                    false,
                )
                .w_full()
                .min_w_0()
                .whitespace_normal(),
            );
        } else if workshop_target.is_some() {
            prose_section = prose_section.child(
                mod_typography_label(
                    pick(lang, "暂无可用简介。", "No description is available."),
                    helper,
                    &ui_font,
                    theme::MUTED(),
                    false,
                )
                .w_full()
                .min_w_0()
                .whitespace_normal(),
            );
        } else {
            prose_section = prose_section.child(
                mod_typography_label(
                    pick(
                        lang,
                        "此条目没有本地简介，也没有可打开的工坊详情。",
                        "This item has no local description and no Workshop page to open.",
                    ),
                    helper,
                    &ui_font,
                    theme::MUTED(),
                    false,
                )
                .w_full()
                .min_w_0()
                .whitespace_normal(),
            );
        }

        detail = detail.child(prose_section);
        column = column.child(detail);
        column.into_any_element()
    }
    fn modlib_detail_actions(
        &self,
        cx: &mut Context<Self>,
        game: &GameInstallation,
        entry: ModEntry,
        workshop_target: Option<(u32, u64)>,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let ui_font = typography.font_family.clone();
        let helper = typography.helper();
        let cities1 = Cities1Package::from_entry(&entry, lang);
        let target_playset = page_state_snapshot().target_playset_id.and_then(|id| {
            self.modlib_playsets_for(game)
                .into_iter()
                .find(|set| set.id == id)
        });
        let joined = target_playset
            .as_ref()
            .is_some_and(|set| member_of(set, &entry));
        let joined_disabled = target_playset
            .as_ref()
            .and_then(|set| member_enabled(set, &entry))
            .is_some_and(|enabled| !enabled);
        let read_only = self.config_read_only();
        let can_add = cities1.as_ref().map_or(true, |(package, _)| package.can_add());

        // Actions reflect only capabilities this item and game actually have.
        // The primary add action keeps the normal PlaySetService path. A code
        // plugin can be added; a pure asset package has no such action. The
        // overflow menu is omitted when it would contain no usable action.
        let mut action_stack = div().w_full().min_w_0().flex().flex_col().gap_2();
        if can_add && !joined && target_playset.is_none() {
            let message = if self.modlib_playsets_for(game).is_empty() {
                pick(lang, "请先在播放集页创建本地播放集。", "Create a local playset on the Playsets page first.")
            } else {
                pick(lang, "请先在页头选择目标播放集。", "Choose a target playset above.")
            };
            action_stack = action_stack.child(detail_note(message, helper, &ui_font, theme::MUTED()));
        }
        let add_is_primary = can_add && !joined && target_playset.is_some();
        let mut has_primary_row = false;
        if add_is_primary {
            let add_id = entry.id.clone();
            let mut add = detail_button("modlib-detail-add")
                .w_full()
                .primary()
                .label(pick(lang, "加入目标播放集", "Add to target playset"));
            if read_only || self.saving {
                add = add.disabled(true).tooltip(pick(
                    lang,
                    "当前为只读模式或正在处理，不能修改播放集",
                    "Read-only or busy: playset membership cannot be changed",
                ));
            } else {
                add = add.on_click(cx.listener(move |this, _, _, cx| {
                    this.modlib_add_mod_to_set(add_id.clone(), None, cx);
                }));
            }
            action_stack = action_stack.child(add.into_any_element());
            has_primary_row = true;
        } else if joined && can_add {
            let label = if joined_disabled {
                pick(
                    lang,
                    "已加入（已停用成员）· 去管理",
                    "Joined (disabled) · manage",
                )
            } else {
                pick(
                    lang,
                    "已加入目标播放集 · 去管理",
                    "Joined target · manage",
                )
            };
            action_stack = action_stack.child(
                detail_button("modlib-detail-joined")
                    .w_full()
                    .secondary()
                    .label(label)
                    .tooltip(pick(
                        lang,
                        "在播放集页管理启用与加载顺序",
                        "Manage enabled state and load order on the playsets page",
                    ))
                    .on_click(cx.listener(|this, _, window, cx| this.goto(Route::Playsets, window, cx)))
                    .into_any_element(),
            );
            has_primary_row = true;
        }
        let mut secondary_row = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap_2();
        if let Some((app_id, workshop_id)) = workshop_target {
            let game_id = game.id.clone();
            let workshop_button = if has_primary_row {
                detail_button("modlib-view-workshop-detail")
                    .flex_1()
                    .min_w_0()
                    .secondary()
                    .label(pick(lang, "查看工坊详情", "View Workshop details"))
            } else {
                detail_button("modlib-view-workshop-detail")
                    .flex_1()
                    .min_w_0()
                    .primary()
                    .label(pick(lang, "查看工坊详情", "View Workshop details"))
            };
            secondary_row = secondary_row.child(
                workshop_button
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
        let secondary_row = self.modlib_more_actions(secondary_row, entry, game, cx);
        action_stack = action_stack.child(secondary_row);
        action_stack.into_any_element()
    }

    fn modlib_more_actions(&self, mut actions: Div, entry: ModEntry, game: &GameInstallation, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let has_directory = mod_working_directory(&entry).is_some();
        let cities1 = Cities1Package::from_entry(&entry, lang);
        let menu_game = game.clone();
        let item_link = entry.workshop_id.as_deref()
            .and_then(|id| id.trim().parse::<u64>().ok()).is_some_and(|id| id != 0);
        let hub_link = entry.workshop_id.is_none() && game.capabilities.workshop && game.app_id.is_some();
        let menu_entry = entry;
        // Cities: Skylines packages come from the adapter inventory, not a
        // descriptor this page can rewrite; path repair is not advertised for
        // them. A Workshop link here is always this item's own numeric page.
        let can_repair = cities1.is_none() && !has_directory;
        let has_menu_actions = has_directory || can_repair || item_link || hub_link;
        if has_menu_actions {
            let view = cx.entity().clone();
            actions = actions.child(
                detail_button("modlib-detail-more-trigger")
                    .flex_shrink_0()
                    .secondary()
                    .label(pick(lang, "操作", "Actions"))
                    .tooltip(pick(
                        lang,
                        "查看可用操作",
                        "Show available actions",
                    ))
                    .dropdown_caret(true)
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                        let mut menu = menu;
                        if has_directory {
                            let view = view.clone();
                            let row = menu_entry.clone();
                            menu = menu.item(
                                PopupMenuItem::new(pick(lang, "打开目录", "Open folder")).on_click(
                                    move |_, _, cx| {
                                        let _ = view.update(cx, |this, cx| this.open_mod_directory(&row, cx));
                                    },
                                ),
                            );
                        }
                        if item_link || hub_link {
                            let view = view.clone();
                            let entry = menu_entry.clone();
                            let game = menu_game.clone();
                            let label = if item_link {
                                pick(lang, "在浏览器中打开工坊页面", "Open Workshop page in browser")
                            } else {
                                pick(lang, "打开游戏工坊", "Open game Workshop")
                            };
                            menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| this.open_mod_workshop(&entry, &game, cx));
                            }));
                        }
                        if can_repair {
                            let view = view.clone();
                            menu = menu.item(
                                PopupMenuItem::new(pick(lang, "检查并修复路径", "Check & repair path")).on_click(
                                    move |_, _, cx| {
                                        let _ =
                                            view.update(cx, |this, cx| this.repair_selected_mod_path(cx));
                                    },
                                ),
                            );
                        }
                        menu
                    })
                    .into_any_element(),
            );
        }
        actions.into_any_element()
    }

}

fn detail_button(id: &'static str) -> KitButton {
    let typography = theme::typography();
    KitButton::new(id).small().text_size(px(typography.table())).font_family(typography.font_family.clone())
}

/// A warning callout with the classic yellow exclamation-triangle badge.
#[track_caller]
fn detail_warning_note(text: impl Into<SharedString>, size: f32, family: &str) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_row()
        .items_start()
        .gap_2()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(gpui::rgb(theme::GOLD_SOFT()))
        .border_1()
        .border_color(gpui::rgb(theme::GOLD()))
        .child(
            div().flex_shrink_0().pt(px(1.0)).child(
                Icon::new(IconName::TriangleAlert)
                    .size(px(14.0))
                    .text_color(gpui::rgb(theme::GOLD())),
            ),
        )
        .child(
            mod_typography_label(text, size, family, theme::GOLD(), false)
                .flex_1()
                .min_w_0()
                .whitespace_normal(),
        )
        .into_any_element()
}

/// A plain, wrapped explanatory note. Unlike the shared `info_banner` it has
/// no filled warning-button appearance, no icon slot and no fixed row height,
/// so long sentences stay legible at the detail column's minimum width.
#[track_caller]
fn detail_note(text: impl Into<SharedString>, size: f32, family: &str, color: u32) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            mod_typography_label(text, size, family, color, false)
                .w_full()
                .min_w_0()
                .whitespace_normal(),
        )
        .into_any_element()
}

#[cfg(test)]
mod mod_library_detail_tests {
    use super::*;

    fn entry(tags: &[&str]) -> ModEntry {
        ModEntry {
            id: "cities1:test".into(),
            game_id: "cities_skylines".into(),
            name: "Example".into(),
            version: String::new(),
            supported_version: String::new(),
            path: None,
            archive_path: None,
            thumbnail_path: None,
            size_bytes: 0,
            workshop_id: None,
            source: ModSource::Local,
            description: String::new(),
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            enabled: false,
            in_playset: false,
            unregistered: false,
            warning: None,
        }
    }

    #[::core::prelude::v1::test]
    fn cities1_tags_distinguish_assets_plugins_and_mixed_packages() {
        let asset = Cities1Package::from_entry(&entry(&["cities1", "asset", "asset_only"]), Lang::En).unwrap().0;
        assert!(asset.assets);
        assert!(!asset.can_add());
        assert!(asset.detail_note(Lang::En).contains("AssetConfig.xml"));
        assert!(asset.detail_note(Lang::En).contains("does not change"));

        let plugin = Cities1Package::from_entry(&entry(&["cities1", "plugin", "code_mod"]), Lang::En).unwrap().0;
        assert!(plugin.can_add());
        assert!(!plugin.assets);
        assert!(plugin.detail_note(Lang::En).contains("enabled state"));
        assert!(plugin.detail_note(Lang::En).contains("not written"));

        let mixed = Cities1Package::from_entry(&entry(&["cities1", "plugin", "asset", "mixed"]), Lang::Zh).unwrap().0;
        assert!(mixed.can_add());
        assert!(mixed.assets);
        assert!(mixed.detail_note(Lang::Zh).contains("只写入该包的代码插件启用键"));
        assert!(mixed.detail_note(Lang::Zh).contains("不会被启用"));

        let required = Cities1Package::from_entry(&entry(&["cities1", "plugin", "asset", "required", "required_dependency"]), Lang::Zh).unwrap().0;
        assert!(required.can_add());
        assert!(required.required);
        assert!(required.detail_note(Lang::Zh).contains("保持该插件启用"));
        assert!(required.detail_note(Lang::Zh).contains("不会被启用"));

        let empty = Cities1Package::from_entry(&entry(&["cities1", "empty"]), Lang::En).unwrap().0;
        assert!(!empty.can_add());
        assert!(empty.detail_note(Lang::En).contains(".dll"));
    }

    #[::core::prelude::v1::test]
    fn generic_mods_are_not_treated_as_cities1_packages() {
        assert!(Cities1Package::from_entry(&entry(&["utility"]), Lang::En).is_none());
        assert!(Cities1Package::from_entry(&entry(&[]), Lang::En).is_none());
    }

    #[::core::prelude::v1::test]
    fn cities1_package_advice_does_not_hide_state_or_conflict_warnings() {
        let warning = "一代资产仅识别与分类；启停或排除需要 Skyve 伴随 Mod 的 AssetConfig.xml，本适配器不写入；userGameState.cgs 无法读取；写操作已禁用";
        assert_eq!(cities1_warning_remainder(warning), "userGameState.cgs 无法读取；写操作已禁用");
        let warning = "包内资产仅识别；可切换的是该包的代码插件启用键；启用键重复: example";
        assert_eq!(cities1_warning_remainder(warning), "启用键重复: example");
    }
}
