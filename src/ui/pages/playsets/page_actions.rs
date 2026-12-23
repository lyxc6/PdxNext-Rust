//! AppView integration helpers for the playset page state and the interaction
//! state machine that owns the two-column / add-picker workflow.

use crate::contracts::PlaySet;
use crate::contracts::Route;
use crate::ui::pages::mod_library;
use crate::ui::pages::shared_page::ellipsize;
use crate::ui::shared::*;
use crate::ui::shell::AppView;
use crate::ui::shell::PlaysetAction;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::interaction::state::{
    BatchSource, InteractionResult, PlaysetChange, PlaysetInteraction,
};
use super::layout::*;

impl AppView {
    pub(super) fn open_paradox_missing_preview(
        &self,
        set_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui_kit::component::WindowExt as _;

        let Some(set) = self.playsets.iter().find(|set| set.id == set_id) else { return };
        let lang = self.lang;
        let name = set.name.clone();
        let rows: Vec<_> = missing_paradox_members(&self.mods, set)
            .into_iter()
            .map(|(item, entry)| {
                let id = pdx_source_id(&item.mod_id).unwrap_or(&item.mod_id);
                let name = cached_paradox_name(entry, &item.mod_id, &self.playset_page.paradox_names)
                    .map(str::to_owned)
                    .unwrap_or_else(|| safe_row_name(entry, &item.mod_id, lang));
                (name, id.to_owned())
            })
            .collect();
        window.open_sheet(cx, move |sheet, _, _| {
            let count = rows.len();
            sheet.size(px(420.)).overlay(true).overlay_closable(true)
                .title(pick(lang, "待补齐的 Paradox Mods", "Missing Paradox Mods"))
                .child(div().size_full().flex().flex_col().gap_3()
                    .child(div().text_lg().child(name.clone()))
                    .child(format!("{} {count}", pick(lang, "已启用但缺少文件", "Enabled and missing files")))
                    .child(muted(pick(lang,
                        "Paradox 账号接入暂不可用。当前可以查看缺失项。",
                        "Paradox account access is currently unavailable. You can review the missing mods.",
                    )))
                    .child(div().id("paradox-missing-rows").flex_1().min_h_0().overflow_y_scroll()
                        .children(rows.iter().map(|(name, id)| {
                            div().id(SharedString::from(format!("missing-paradox-{id}")))
                                .py_1().flex().flex_col()
                                .child(name.clone())
                                .child(div().text_color(rgb(crate::ui::theme::MUTED()))
                                    .child(format!("Paradox Mods · {id}")))
                        }))))
        });
    }

    pub(crate) fn selected_playset(&self) -> Option<&PlaySet> {
        let id = self.selected_playset_id.as_deref()?;
        self.playsets.iter().find(|set| set.id == id)
    }

    /// Keep the interaction state machine aligned with the selected playset,
    /// the loaded library and the current name translations. Cheap to call on
    /// every render: it only rebuilds when the selection or library
    /// actually changed.
    pub(crate) fn sync_playset_interaction(&mut self) {
        let selected = self.selected_playset().cloned();
        let Some(set) = selected else {
            self.playset_interaction.clear();
            return;
        };
        let set_changed = self
            .playset_interaction
            .saved_set()
            .map(|saved| saved != &set)
            .unwrap_or(true);
        if set_changed {
            self.playset_interaction.select_set(&set);
        }
        if self.playset_interaction.library() != self.mods.as_slice() {
            self.playset_interaction
                .load_library(self.mods.clone(), |_| Vec::new());
        }
        self.playset_interaction
            .set_translations(mod_library::translated_mod_names());
    }

    pub(crate) fn sync_playset_page_settings(&mut self) {
        let layout = self.settings.playset_layout.clone();
        let split = if self.playset_page.split_dragging {
            None
        } else {
            Some(self.settings.playset_split_percent as f32 / 100.0)
        };
        if self.playset_page.layout_pref.setting_value() != layout
            || split.is_some_and(|ratio| (ratio - self.playset_page.split_ratio).abs() > 0.001)
        {
            self.playset_page.sync_settings(&layout, split);
        }
    }

    pub(crate) fn select_playset(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_playset_id.as_deref() == Some(id.as_str()) {
            return;
        }
        self.selected_playset_id = Some(id);
        self.playset_action = PlaysetAction::Create;
        self.playset_draft.clear();
        self.playset_candidate_query.clear();
        self.playset_search_query.clear();
        self.playset_candidate_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.playset_search_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.playset_page.reset_for_playset();
        self.playset_interaction.clear();
        self.close_playset_sort_preview();
        self.sync_playset_interaction();
        cx.notify();
    }

    pub(crate) fn set_playset_layout(&mut self, layout: PlaysetLayoutMode, cx: &mut Context<Self>) {
        self.playset_page.layout_pref = layout;
        self.persist_settings(
            move |settings| settings.playset_layout = layout.setting_value().to_string(),
            "播放集布局已保存",
            "Playset layout saved",
            cx,
        );
        self.arm_toast(cx);
    }

    pub(crate) fn persist_playset_split_ratio(&mut self, cx: &mut Context<Self>) {
        let percent = (self.playset_page.split_ratio.clamp(SPLIT_MIN_RATIO, SPLIT_MAX_RATIO) * 100.0)
            .round() as u16;
        match self
            .settings_store
            .update(move |settings| settings.playset_split_percent = percent)
        {
            Ok(settings) => {
                self.settings = settings;
                cx.notify();
            }
            Err(error) => self.notify_toast(error.to_string(), Tone::Red, cx),
        }
    }

    pub(crate) fn begin_playset_order_edit(
        &mut self,
        mod_id: String,
        current_pos: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui_kit::component::input::{InputEvent, InputState};
        let input = match self.playset_page.order_edit_input.clone() {
            Some(existing) => existing,
            None => {
                let entity = cx.new(|cx| InputState::new(window, cx).clean_on_escape());
                cx.subscribe_in(
                    &entity,
                    window,
                    |this: &mut Self, _, event: &InputEvent, _, cx| match event {
                        InputEvent::PressEnter { .. } => {
                            this.commit_playset_order_edit(cx);
                        }
                        InputEvent::Blur => {
                            if this.playset_page.order_edit_mod_id.is_some() {
                                this.playset_page.order_edit_mod_id = None;
                                cx.notify();
                            }
                        }
                        _ => {}
                    },
                )
                .detach();
                self.playset_page.order_edit_input = Some(entity.clone());
                entity
            }
        };
        self.playset_page.order_edit_mod_id = Some(mod_id);
        let initial = (current_pos + 1).to_string();
        input.update(cx, |state, cx| {
            state.set_value(initial, window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn commit_playset_order_edit(&mut self, cx: &mut Context<Self>) {
        let Some(mod_id) = self.playset_page.order_edit_mod_id.take() else {
            return;
        };
        let Some(input) = self.playset_page.order_edit_input.clone() else {
            cx.notify();
            return;
        };
        let raw = input.read(cx).value().to_string();
        let Some(set) = self.selected_playset().cloned() else {
            cx.notify();
            return;
        };
        if let Some(target_pos) = parse_order_input(&raw, set.mods.len()) {
            self.reorder_playset_mod_optimistic(set.id, mod_id, target_pos, cx);
        } else {
            self.notify_toast(
                pick(self.lang, "请输入有效数字序号", "Enter a valid number"),
                Tone::Gold,
                cx,
            );
            cx.notify();
        }
    }

    pub(crate) fn open_playset_detail_sheet(
        &mut self,
        set_id: String,
        mod_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui_kit::component::WindowExt as _;
        self.playset_page.row_detail = Some(mod_id.clone());
        let lang = self.lang;
        let weak = cx.weak_entity();
        let set_id_for_build = set_id.clone();
        let mod_id_for_build = mod_id.clone();
        let weak_for_close = weak.clone();
        let mod_id_for_close = mod_id.clone();
        let game = self.active_game();
        let game_id = game.as_ref().map(|g| g.id.clone()).unwrap_or_default();
        let workshop_app_id = game.as_ref().and_then(|g| g.app_id);
        let workshop_thumbnails: Vec<(String, std::path::PathBuf)> = workshop_app_id
            .map(|app_id| mod_library::load_cached_workshop_thumbnails(&self.data_root, app_id))
            .unwrap_or_default();
        let translations = mod_library::translated_mod_names();

        // Trigger background description translation if the user enabled it.
        if let Some(entry) = self
            .mods
            .iter()
            .find(|e| e.id.eq_ignore_ascii_case(&mod_id))
        {
            let source_key = mod_library::cover::cover_key(entry);
            let meta = mod_library::cover::cover_meta_for(&source_key);
            let local_text = mod_library::cover::description_from_text(&entry.description);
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
            mod_library::cover::ensure_description_translated(
                self.settings.clone(),
                self.data_root.clone(),
                &source_key,
                &source_text,
                cx,
            );
        }

        window.open_sheet(cx, move |sheet, _window, app| {
            let Some(view_entity) = weak.upgrade() else {
                return sheet;
            };
            let (
                title,
                subtitle,
                pos,
                total,
                enabled_in_set,
                description,
                translated_desc,
                author,
                version_text,
                supported,
                game_version,
                version_mismatch,
                size,
                source_label,
                workshop_id_text,
                workshop_target,
                entry_for_open,
                path_opt,
                warning_text,
                tags,
                deps,
                cover,
                missing,
            ) = {
                let view = view_entity.read(app);
                let active_game = view.active_game();
                let set = view.playsets.iter().find(|s| s.id == set_id_for_build);
                let item = set.and_then(|s| {
                    s.mods
                        .iter()
                        .find(|m| m.mod_id.eq_ignore_ascii_case(&mod_id_for_build))
                });
                let total = set.map(|s| s.mods.len()).unwrap_or(0);
                let pos = item.map(|m| m.position).unwrap_or(0);
                let enabled_in_set = item.map(|m| m.enabled).unwrap_or(false);
                let entry = view
                    .mods
                    .iter()
                    .find(|e| e.id.eq_ignore_ascii_case(&mod_id_for_build));
                let raw_name = cached_paradox_name(
                    entry, &mod_id_for_build, &view.playset_page.paradox_names,
                ).map(str::to_owned)
                    .unwrap_or_else(|| safe_row_name(entry, &mod_id_for_build, lang));
                let subtitle = entry
                    .and_then(|e| translations.get(&e.name))
                    .map(|t| t.trim().to_string())
                    .filter(|t| {
                        lang == Lang::Zh
                            && !t.is_empty()
                            && !t.eq_ignore_ascii_case(&raw_name)
                    });
                let meta = entry.map(|e| {
                    let key = mod_library::cover::cover_key(e);
                    let meta = mod_library::cover::cover_meta_for(&key);
                    (key, meta)
                });
                let local_text = entry
                    .map(|e| mod_library::cover::description_from_text(&e.description))
                    .unwrap_or_default();
                let workshop_text = meta.as_ref().and_then(|(_, m)| {
                    m.description
                        .as_deref()
                        .map(str::trim)
                        .filter(|text| !text.is_empty() && *text != local_text.as_str())
                        .map(str::to_string)
                });
                let source_text = match (local_text.is_empty(), workshop_text) {
                    (true, Some(remote)) => remote,
                    (false, Some(remote)) => format!("{local_text}\n\n{remote}"),
                    (false, None) => local_text,
                    (true, None) => String::new(),
                };
                let translated_desc = meta.as_ref().and_then(|(key, _)| {
                    let record = mod_library::cover::description_record_for(
                        &view.settings,
                        key,
                        &source_text,
                    )?;
                    let translated = record
                        .blocks?
                        .blocks
                        .into_iter()
                        .filter_map(|b| b.translated)
                        .collect::<Vec<_>>()
                        .join("\n\n")
                        .trim()
                        .to_string();
                    if translated.is_empty() || translated == source_text.trim() {
                        None
                    } else {
                        Some(translated)
                    }
                });
                let author = meta
                    .as_ref()
                    .and_then(|(_, m)| m.author.clone())
                    .filter(|a| !a.trim().is_empty());
                let supported = row_supported_version(entry, lang);
                let game_version = active_game
                    .as_ref()
                    .map(|g| g.version.trim().to_string())
                    .unwrap_or_default();
                let version_mismatch = entry.is_some_and(|e| {
                    mod_library::helpers::mod_supported_mismatch(&e.supported_version, &game_version)
                });
                let version_text = entry
                    .map(|e| {
                        let v = e.version.trim();
                        if v.is_empty() {
                            "—".to_string()
                        } else if v.starts_with('v') {
                            v.to_string()
                        } else {
                            format!("v{v}")
                        }
                    })
                    .unwrap_or_else(|| "—".to_string());
                let size = row_size(entry);
                let source_label = entry
                    .map(|e| source_label_for(e.source, &e.id, lang))
                    .unwrap_or(pick(lang, "缺失", "Missing"));
                let workshop_id_text = entry
                    .and_then(|e| e.workshop_id.clone())
                    .filter(|id| !id.trim().is_empty());
                let workshop_target = entry.and_then(|e| {
                    mod_library::helpers::mod_library_workshop_target(
                        e.workshop_id.as_deref(),
                        workshop_app_id,
                    )
                });
                let entry_for_open = entry.cloned();
                let path_opt = entry.and_then(|e| e.path.clone());
                let warning_text = entry.and_then(|e| e.warning.clone());
                let tags = entry.map(|e| e.tags.clone()).unwrap_or_default();
                let deps: Vec<(String, bool)> = match (active_game.as_ref(), entry) {
                    (Some(g), Some(e)) => {
                        let installed: std::collections::HashSet<String> = view
                            .mods
                            .iter()
                            .map(|m| m.name.trim().to_ascii_lowercase())
                            .collect();
                        crate::mods::dependencies_for(g, e)
                            .into_iter()
                            .map(|dep| {
                                let missing_dep =
                                    !installed.contains(&dep.trim().to_ascii_lowercase());
                                (dep, missing_dep)
                            })
                            .collect()
                    }
                    _ => Vec::new(),
                };
                let cover = entry.and_then(|e| {
                    meta.as_ref()
                        .and_then(|(_, m)| m.cover_path.clone().filter(|p| p.is_file()))
                        .or_else(|| {
                            mod_library::mod_thumbnail_cache(e, &game_id, &workshop_thumbnails)
                        })
                });
                (
                    raw_name,
                    subtitle,
                    pos,
                    total,
                    enabled_in_set,
                    source_text,
                    translated_desc,
                    author,
                    version_text,
                    supported,
                    game_version,
                    version_mismatch,
                    size,
                    source_label,
                    workshop_id_text,
                    workshop_target,
                    entry_for_open,
                    path_opt,
                    warning_text,
                    tags,
                    deps,
                    cover,
                    entry.is_none_or(crate::mods::content_missing),
                )
            };

            let typography = crate::ui::theme::typography();
            let font = typography.font_family.clone();
            let mono = typography.mono_family.clone();
            let helper = typography.helper();

            let kv_row = |label: &'static str, value: String, value_color: u32, use_mono: bool| {
                div()
                    .id(format!("playset-sheet-kv-{label}"))
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .py_1()
                    .child(super::data::playset_typography_label(
                        label,
                        helper,
                        &font,
                        crate::ui::theme::MUTED(),
                        false,
                    ))
                    .child(
                        div().min_w_0().child(super::data::playset_typography_label(
                            value,
                            helper,
                            if use_mono { &mono } else { &font },
                            value_color,
                            false,
                        )),
                    )
            };

            let mut body = div().w_full().flex().flex_col().gap_4().py_3();

            // Artwork banner (matches Mod Library detail style).
            if let Some(cover_path) = cover {
                body = body.child(
                    div()
                        .w_full()
                        .h(px(148.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .bg(gpui::rgb(crate::ui::theme::BG()))
                        .border_1()
                        .border_color(gpui::rgb(crate::ui::theme::BORDER_SOFT()))
                        .overflow_hidden()
                        .child(img(cover_path).size_full().object_fit(ObjectFit::Contain)),
                );
            }

            // Subtitle + compact status badges.
            let mut badges_row = div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(badge(
                    source_label,
                    if missing {
                        BadgeTone::Gold
                    } else {
                        BadgeTone::Blue
                    },
                ))
                .child(badge(
                    if enabled_in_set {
                        pick(lang, "已启用", "Enabled")
                    } else {
                        pick(lang, "已停用", "Disabled")
                    },
                    if enabled_in_set {
                        BadgeTone::Green
                    } else {
                        BadgeTone::Neutral
                    },
                ));
            if missing {
                badges_row = badges_row.child(badge(pick(lang, "缺失", "Missing"), BadgeTone::Gold));
            }
            if total > 0 {
                badges_row = badges_row.child(badge(
                    format!("#{:02} / {}", pos + 1, total),
                    BadgeTone::Neutral,
                ));
            }
            if version_mismatch {
                badges_row = badges_row.child(badge(
                    pick(lang, "版本不匹配", "Version mismatch"),
                    BadgeTone::Gold,
                ));
            }
            let mut header_meta = div().w_full().flex().flex_col().gap_2();
            if let Some(sub) = subtitle {
                header_meta = header_meta.child(super::data::playset_typography_label(
                    sub,
                    typography.table(),
                    &font,
                    crate::ui::theme::MUTED(),
                    false,
                ));
            }
            header_meta = header_meta.child(badges_row);
            body = body.child(header_meta);

            // Structured metadata card.
            let supported_display = if !game_version.is_empty() && version_mismatch {
                format!("{supported}  ({} {game_version})", pick(lang, "当前", "game"))
            } else {
                supported
            };
            let mut meta_card = div()
                .w_full()
                .flex()
                .flex_col()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(gpui::rgb(crate::ui::theme::SURFACE()))
                .border_1()
                .border_color(gpui::rgb(crate::ui::theme::BORDER_SOFT()))
                .child(kv_row(
                    pick(lang, "版本", "Version"),
                    version_text,
                    crate::ui::theme::TEXT(),
                    true,
                ))
                .child(kv_row(
                    pick(lang, "支持版本", "Game version"),
                    supported_display,
                    if version_mismatch {
                        crate::ui::theme::GOLD()
                    } else {
                        crate::ui::theme::TEXT()
                    },
                    true,
                ))
                .child(kv_row(
                    pick(lang, "占用大小", "Size"),
                    size,
                    crate::ui::theme::TEXT(),
                    true,
                ));
            if let Some(author_name) = author {
                meta_card = meta_card.child(kv_row(
                    pick(lang, "作者", "Author"),
                    author_name,
                    crate::ui::theme::TEXT(),
                    false,
                ));
            }
            if let Some(wid) = workshop_id_text {
                meta_card = meta_card.child(kv_row(
                    pick(lang, "工坊 ID", "Workshop ID"),
                    wid,
                    crate::ui::theme::MUTED(),
                    true,
                ));
            }
            body = body.child(meta_card);

            // Dependencies section (only when declared).
            if !deps.is_empty() {
                let mut deps_section = div().w_full().flex().flex_col().gap_1().child(
                    super::data::playset_typography_label(
                        format!(
                            "{} ({})",
                            pick(lang, "前置依赖", "Dependencies"),
                            deps.len()
                        ),
                        helper,
                        &font,
                        crate::ui::theme::MUTED(),
                        true,
                    ),
                );
                for (dep_index, (dep_name, dep_missing)) in deps.into_iter().enumerate() {
                    deps_section = deps_section.child(
                        div()
                            .id(("playset-sheet-dep", dep_index))
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(gpui::rgb(crate::ui::theme::SURFACE()))
                            .child(super::data::playset_typography_label(
                                dep_name,
                                helper,
                                &font,
                                if dep_missing {
                                    crate::ui::theme::GOLD()
                                } else {
                                    crate::ui::theme::TEXT()
                                },
                                false,
                            ))
                            .when(dep_missing, |row| {
                                row.child(badge(pick(lang, "未安装", "Missing"), BadgeTone::Gold))
                            }),
                    );
                }
                body = body.child(deps_section);
            }

            // Tags section (only when present).
            if !tags.is_empty() {
                let mut tag_row = div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_1();
                for tag in tags.into_iter().take(12) {
                    tag_row = tag_row.child(badge(tag, BadgeTone::Neutral));
                }
                body = body.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(super::data::playset_typography_label(
                            pick(lang, "标签", "Tags"),
                            helper,
                            &font,
                            crate::ui::theme::MUTED(),
                            true,
                        ))
                        .child(tag_row),
                );
            }

            // Description + optional translation.
            let desc_text = if description.trim().is_empty() {
                pick(lang, "没有可用的描述。", "No description available.").to_string()
            } else {
                description
            };
            let mut desc_section = div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .child(super::data::playset_typography_label(
                    pick(lang, "简介", "Description"),
                    helper,
                    &font,
                    crate::ui::theme::MUTED(),
                    true,
                ))
                .child(
                    div()
                        .w_full()
                        .text_size(px(typography.body()))
                        .text_color(gpui::rgb(crate::ui::theme::TEXT()))
                        .child(desc_text),
                );
            if let Some(tr) = translated_desc {
                desc_section = desc_section.child(
                    div()
                        .w_full()
                        .mt_1()
                        .pt_1()
                        .border_t_1()
                        .border_color(gpui::rgb(crate::ui::theme::BORDER_SOFT()))
                        .text_size(px(typography.body()))
                        .text_color(gpui::rgb(crate::ui::theme::MUTED()))
                        .child(tr),
                );
            }
            body = body.child(desc_section);

            if let Some(warning) = warning_text {
                body = body.child(info_banner(warning, Tone::Gold));
            }

            // Local path section.
            if let Some(path) = path_opt.as_ref() {
                body = body.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(super::data::playset_typography_label(
                            pick(lang, "本地路径", "Local path"),
                            helper,
                            &font,
                            crate::ui::theme::MUTED(),
                            true,
                        ))
                        .child(
                            div()
                                .w_full()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(gpui::rgb(crate::ui::theme::SURFACE()))
                                .font_family(mono.clone())
                                .text_size(px(helper))
                                .text_color(gpui::rgb(crate::ui::theme::MUTED()))
                                .child(path.display().to_string()),
                        ),
                );
            }

            // Footer: real detail actions only (open folder / workshop / remove).
            let weak_remove = weak.clone();
            let weak_workshop = weak.clone();
            let set_id_remove = set_id_for_build.clone();
            let mod_id_remove = mod_id_for_build.clone();
            let game_id_workshop = game_id.clone();
            let weak_close_inner = weak_for_close.clone();
            let mod_close_inner = mod_id_for_close.clone();

            let mut left_actions = div().flex().flex_row().items_center().gap_2();
            if let Some(entry_open) = entry_for_open.clone() {
                if entry_open.path.is_some() {
                    let weak_open = weak.clone();
                    left_actions = left_actions.child(
                        super::data::playset_kit_button(
                            "playset-sheet-open-folder",
                            pick(lang, "打开目录", "Open folder"),
                            super::data::PlaysetButtonTone::Secondary,
                        )
                        .on_click(move |_, _, app| {
                            let entry_open = entry_open.clone();
                            let _ = weak_open.update(app, |this, cx| {
                                this.open_mod_directory(&entry_open, cx);
                            });
                        }),
                    );
                }
            }
            if let Some((app_id, workshop_id)) = workshop_target {
                let gid = game_id_workshop.clone();
                left_actions = left_actions.child(
                    super::data::playset_kit_button(
                        "playset-sheet-workshop",
                        pick(lang, "查看工坊", "Workshop"),
                        super::data::PlaysetButtonTone::Secondary,
                    )
                    .on_click(move |_, window, app| {
                        let gid = gid.clone();
                        window.close_sheet(app);
                        let _ = weak_workshop.update(app, |this, cx| {
                            this.open_workshop_item_direct(
                                &gid,
                                app_id,
                                &workshop_id.to_string(),
                                Route::Playsets,
                                window,
                                cx,
                            );
                        });
                    }),
                );
            }

            let footer = div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(left_actions)
                .child(
                    super::data::playset_kit_button(
                        "playset-sheet-remove",
                        pick(lang, "从播放集移除", "Remove"),
                        super::data::PlaysetButtonTone::Ghost,
                    )
                    .text_color(gpui::rgb(crate::ui::theme::RED()))
                    .on_click(move |_, window, app| {
                        let _ = weak_remove.update(app, |this, cx| {
                            let set_id = set_id_remove.clone();
                            let mod_id = mod_id_remove.clone();
                            this.apply_playset_op(
                                cx,
                                move |service, _, _| {
                                    service.remove_mod(&set_id, &mod_id)?;
                                    Ok(String::new())
                                },
                                "已从播放集移除",
                                "Removed from playset",
                            );
                            this.playset_page.row_detail = None;
                        });
                        window.close_sheet(app);
                    }),
                );

            sheet
                .size(px(420.0))
                .overlay(true)
                .overlay_closable(true)
                .title(super::data::playset_typography_label(
                    ellipsize(&title, 48),
                    typography.table(),
                    &font,
                    crate::ui::theme::TEXT(),
                    true,
                ))
                .on_close(move |_, _, app| {
                    let _ = weak_close_inner.update(app, |this, cx| {
                        if this.playset_page.row_detail.as_deref()
                            == Some(mod_close_inner.as_str())
                        {
                            this.playset_page.row_detail = None;
                            cx.notify();
                        }
                    });
                })
                .child(body)
                .footer(footer)
        });
        cx.notify();
    }

    pub(crate) fn finish_playset_split_drag(&mut self, cx: &mut Context<Self>) {
        if self.playset_page.split_dragging {
            self.playset_page.split_dragging = false;
            self.playset_page.split_drag_origin_x = 0.0;
            self.playset_page.split_drag_total_width = 0.0;
            self.persist_playset_split_ratio(cx);
            cx.notify();
        }
    }
    /// Run one interaction mutation, persist its `PlaysetChange` through the
    /// adapter, then refresh the shell's playset list and load snapshot.
    pub(crate) fn commit_playset_interaction<F>(
        &mut self,
        cx: &mut Context<Self>,
        mutate: F,
        success_zh: &'static str,
        success_en: &'static str,
    ) where
        F: FnOnce(&mut PlaysetInteraction) -> InteractionResult<Option<PlaysetChange>>,
    {
        let outcome = match mutate(&mut self.playset_interaction) {
            Ok(outcome) => outcome,
            Err(error) => {
                self.notify_toast(error.to_string(), Tone::Red, cx);
                return;
            }
        };
        let Some(change) = outcome else {
            cx.notify();
            return;
        };
        let service = crate::playsets::PlaySetService::new(&self.data_root);
        match super::interaction::adapter::commit_interaction(
            &service,
            &mut self.playset_interaction,
            &change,
        ) {
            Ok(saved) => {
                let sync = self.active_game()
                    .filter(|game| saved.active && game.id == saved.game_id)
                    .map(|game| service.sync_active(&game, &self.mods))
                    .transpose();
                let reload = self.reload_playsets_sync();
                self.start_load_active(cx);
                self.sync_playset_interaction();
                if let Err(error) = sync.and(reload) {
                    self.notify_toast(format!("{} {error}", pick(self.lang,
                        "播放集已保存，游戏同步或刷新失败。", "Playset saved. Sync or refresh failed.")), Tone::Red, cx);
                    return;
                }
                self.notify_toast(
                    pick(self.lang, success_zh, success_en),
                    Tone::Green,
                    cx,
                );
            }
            Err(error) => self.notify_toast(error.to_string(), Tone::Red, cx),
        }
        cx.notify();
    }

    pub(crate) fn enter_add_mods_subpage(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_playset_id.is_none() {
            self.notify_toast(
                pick(self.lang, "先选择一个播放集", "Choose a playset first"),
                Tone::Gold,
                cx,
            );
            return;
        }
        self.playset_candidate_query.clear();
        self.playset_candidate_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.sync_playset_interaction();
        match self.playset_interaction.open_add_picker() {
            Ok(()) => {
                self.playset_page.enter_add_mods();
                cx.notify();
            }
            Err(error) => self.notify_toast(error.to_string(), Tone::Red, cx),
        }
    }

    pub(crate) fn confirm_add_mods_subpage(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_open = self.playset_interaction.add_picker().is_some();
        self.commit_playset_interaction(
            cx,
            |state| {
                if state.batch_prompt().is_none() {
                    let _ = state.request_batch_add(BatchSource::AddPicker)?;
                }
                state.confirm_batch_add()
            },
            "已添加到播放集",
            "Added to playset",
        );
        if was_open && self.playset_interaction.add_picker().is_none() {
            self.playset_page.back_to_load_order();
            self.playset_candidate_query.clear();
            self.playset_candidate_input
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        cx.notify();
    }

    pub(crate) fn playset_leave_subpage(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.playset_interaction.back_from_picker();
        self.playset_page.back_to_load_order();
        self.playset_candidate_query.clear();
        self.playset_search_query.clear();
        self.playset_candidate_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.playset_search_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }

    pub(crate) fn open_playset_history(&mut self, game_id: String, cx: &mut Context<Self>) {
        self.playset_page.enter_history();
        self.playset_page.history_loading = true;
        self.playset_page.history_error = None;
        let repo = self
            .app_data
            .as_ref()
            .map(|data| data.repos().playsets.clone());
        cx.spawn(async move |this, cx| {
            let result = match repo {
                Some(repo) => cx
                    .background_executor()
                    .spawn(async move { repo.history(&game_id, 60) })
                    .await,
                None => Ok(Vec::new()),
            };
            let _ = this.update(cx, |this, cx| {
                this.playset_page.history_loading = false;
                match result {
                    Ok(history) => {
                        this.playset_page.history = history;
                        this.playset_page.history_error = None;
                    }
                    Err(error) => {
                        this.playset_page.history_error = Some(error.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn ensure_playsets_translated(&self, cx: &mut Context<Self>) {
        if !mod_library::translation_wanted(&self.settings) {
            return;
        }
        let names: Vec<String> = self.mods.iter().map(|entry| entry.name.clone()).collect();
        mod_library::ensure_mod_names_translated(
            self.settings.clone(),
            self.data_root.clone(),
            names,
            cx,
        );
    }
}
