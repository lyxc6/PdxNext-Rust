//! Playsets page actions: service calls, sort preview and drag/drop handlers.

//! Playset operations, sort preview, drag state and shared list metrics.

use std::ops::Range;
use std::path::PathBuf;

use gpui_kit::component::button::{Toggle as KitToggle, ToggleGroup as KitToggleGroup};
use gpui_kit::component::{Sizable as _, Size as KitSize};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::contracts::*;

use crate::ui::motion;
use crate::ui::shared::*;
use crate::ui::shell::{AppView, PlaysetAction};
use crate::ui::theme;

use super::super::shared_page::*;
use super::data::*;

impl AppView {

    pub(crate) fn apply_playset_op<F>(
        &mut self,
        cx: &mut Context<Self>,
        operation: F,
        success_zh: &'static str,
        success_en: &'static str,
    ) where
        F: FnOnce(
            &crate::playsets::PlaySetService,
            &GameInstallation,
            &[ModEntry],
        ) -> AppResult<String>,
    {
        let Some(game) = self.active_game() else {
            self.notify_toast(
                pick(self.lang, "当前没有活动游戏", "No active game"),
                Tone::Red,
                cx,
            );
            return;
        };
        let service = crate::playsets::PlaySetService::new(&self.data_root);
        let result = operation(&service, &game, &self.mods).and_then(|detail| {
            if service.get_active_for_game(&game.id)?.is_some() {
                service.sync_active(&game, &self.mods)?;
            }
            Ok(detail)
        });
        match result {
            Ok(detail) => {
                let _ = self.reload_playsets_sync();
                self.start_load_active(cx);
                let message = if detail.trim().is_empty() {
                    pick(self.lang, success_zh, success_en).to_string()
                } else {
                    detail
                };
                self.toast = Some(ToastState {
                    message,
                    tone: Tone::Green,
                });
            }
            Err(error) => {
                self.toast = Some(ToastState {
                    message: error.to_string(),
                    tone: Tone::Red,
                });
            }
        }
        cx.notify();
    }

    /// Save the mods the game's load file actually enables, in their load
    /// order, as a new local playset. The game config and the official
    /// launcher database are only read.
    pub(crate) fn save_loaded_config_as_playset(&mut self, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            self.notify_toast(
                pick(self.lang, "当前没有活动游戏", "No active game"),
                Tone::Red,
                cx,
            );
            return;
        };
        let Some(snapshot) = self.snapshot.clone() else {
            self.notify_toast(
                pick(self.lang, "加载配置尚未读取", "The load configuration is not loaded yet"),
                Tone::Gold,
                cx,
            );
            return;
        };
        let ordered: Vec<String> = snapshot
            .rows
            .iter()
            .filter(|row| row.enabled)
            .map(|row| row.id.as_str().to_string())
            .collect();
        if ordered.is_empty() {
            self.notify_toast(
                pick(self.lang, "当前加载配置没有启用的 Mod", "The load order has no enabled mods"),
                Tone::Gold,
                cx,
            );
            return;
        }
        let service = crate::playsets::PlaySetService::new(&self.data_root);
        let existing: Vec<String> = service
            .list_for_game(&game.id)
            .map(|sets| sets.into_iter().map(|set| set.name).collect())
            .unwrap_or_default();
        let base = pick(self.lang, "当前加载配置", "Loaded configuration");
        let mut name = base.to_string();
        let mut suffix = 2;
        while existing.iter().any(|known| known.eq_ignore_ascii_case(&name)) {
            name = format!("{base} ({suffix})");
            suffix += 1;
        }
        let created = service.create(&game.id, &name).and_then(|set| {
            let id = set.id.clone();
            match service.add_mods(&id, &ordered) {
                Ok(saved) => Ok(saved),
                Err(error) => {
                    let _ = service.delete(&id);
                    Err(error)
                }
            }
        });
        match created {
            Ok(saved) => {
                self.selected_playset_id = Some(saved.id.clone());
                self.playset_action = PlaysetAction::Create;
                let _ = self.reload_playsets_sync();
                self.notify_toast(
                    pick(
                        self.lang,
                        "已把当前加载配置另存为播放集",
                        "Saved the current load order as a playset",
                    ),
                    Tone::Green,
                    cx,
                );
            }
            Err(error) => {
                self.notify_toast(error.to_string(), Tone::Red, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn preview_playset_auto_sort(
        &mut self,
        set_id: String,
        mode: crate::mods::AutoSortMode,
        cx: &mut Context<Self>,
    ) {
        let name_draft = match decode_playset_sort_preview(&self.playset_draft) {
            Some(existing) => existing.name_draft,
            None => self.playset_draft.clone(),
        };
        let Some(game) = self.active_game() else {
            self.notify_toast(
                pick(self.lang, "当前没有活动游戏", "No active game"),
                Tone::Red,
                cx,
            );
            return;
        };
        let selected_set = self.playsets.iter().find(|set| set.id == set_id).cloned();
        let Some(set) = selected_set else {
            self.notify_toast(
                pick(self.lang, "找不到要排序的播放集", "Playset not found"),
                Tone::Red,
                cx,
            );
            return;
        };
        let before: Vec<String> = set.mods.iter().map(|item| item.mod_id.clone()).collect();
        let known_ids: Vec<String> = self
            .mods
            .iter()
            .map(|entry| entry.id.clone())
            .collect();
        let enabled_entries: Vec<ModEntry> = set
            .mods
            .iter()
            .filter(|item| item.enabled)
            .filter_map(|item| {
                self.mods
                    .iter()
                    .find(|entry| entry.id.eq_ignore_ascii_case(&item.mod_id))
                    .cloned()
            })
            .collect();
        let report =
            crate::mods::compute_auto_sort_report(Some(&game), &enabled_entries, mode);
        let mut order = report.ordered_ids.clone();
        for item in set.mods.iter().filter(|item| item.enabled) {
            let known = known_ids
                .iter()
                .any(|id| id.eq_ignore_ascii_case(&item.mod_id));
            if !order
                .iter()
                .any(|id| id.eq_ignore_ascii_case(&item.mod_id))
                && !known
            {
                order.push(item.mod_id.clone());
            }
        }
        let mut order = order.into_iter();
        let after: Vec<String> = set
            .mods
            .iter()
            .map(|item| {
                if item.enabled {
                    order
                        .next()
                        .unwrap_or_else(|| item.mod_id.clone())
                } else {
                    item.mod_id.clone()
                }
            })
            .collect();
        let preview = PlaysetSortPreview {
            set_id: set.id,
            mode: auto_sort_mode_key(mode).to_string(),
            before,
            after,
            warnings: report.warnings,
            applied: false,
            name_draft,
        };
        // The preview owns the shared draft while it is open, so any pending
        // rename or import form closes and the typed name is restored when
        // the preview is dismissed.
        self.playset_action = PlaysetAction::Create;
        self.playset_draft = encode_playset_sort_preview(&preview);
        cx.notify();
    }

    pub(crate) fn apply_playset_sort_preview(&mut self, cx: &mut Context<Self>) {
        let Some(mut preview) = decode_playset_sort_preview(&self.playset_draft) else {
            return;
        };
        let set_id = preview.set_id.clone();
        let order = preview.after.clone();
        self.apply_playset_op(
            cx,
            move |service, _, _| {
                service.reorder(&set_id, &order)?;
                Ok(String::new())
            },
            "播放集排序已应用",
            "Playset order applied",
        );
        if matches!(self.toast.as_ref().map(|toast| toast.tone), Some(Tone::Green)) {
            preview.applied = true;
            self.playset_draft = encode_playset_sort_preview(&preview);
            cx.notify();
        }
    }

    pub(crate) fn undo_playset_sort_preview(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = decode_playset_sort_preview(&self.playset_draft) else {
            return;
        };
        let set_id = preview.set_id.clone();
        let before = preview.before.clone();
        self.apply_playset_op(
            cx,
            move |service, _, _| {
                service.reorder(&set_id, &before)?;
                Ok(String::new())
            },
            "播放集排序已撤销",
            "Playset order restored",
        );
        if matches!(self.toast.as_ref().map(|toast| toast.tone), Some(Tone::Green)) {
            self.close_playset_sort_preview();
            cx.notify();
        }
    }

    /// Close the sort preview and restore the shared draft text so the
    /// playset name field keeps whatever the user typed.
    pub(crate) fn close_playset_sort_preview(&mut self) {
        if let Some(preview) = decode_playset_sort_preview(&self.playset_draft) {
            self.playset_draft = preview.name_draft;
        }
    }

    pub(crate) fn playset_sort_preview_panel(
        &self,
        preview: &PlaysetSortPreview,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let table_size = typography.table();
        let helper_size = typography.helper();
        let ui_font = typography.font_family.clone();
        let mono_font = typography.mono_family.clone();
        let motion_resolution = motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        );
        let mode = auto_sort_mode_from_key(&preview.mode);
        let change_count = preview
            .before
            .iter()
            .zip(preview.after.iter())
            .filter(|(before, after)| before != after)
            .count();
        let display_name = |id: &str| {
            self.mods
                .iter()
                .find(|entry| entry.id.eq_ignore_ascii_case(id))
                .map(|entry| ellipsize(&entry.name, 28))
                .unwrap_or_else(|| ellipsize(id, 32))
        };
        let changes: Vec<AnyElement> = preview
            .before
            .iter()
            .zip(preview.after.iter())
            .enumerate()
            .filter(|(_, (before, after))| before != after)
            .take(4)
            .map(|(index, (before, after))| {
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(24.0))
                            .child(
                                playset_typography_label(
                                    format!("{:02}", index + 1),
                                    helper_size,
                                    &mono_font,
                                    theme::MUTED(),
                                    false,
                                ),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                playset_typography_label(
                                    display_name(before),
                                    helper_size,
                                    &ui_font,
                                    theme::MUTED(),
                                    false,
                                ),
                            ),
                    )
                    .child(
                        playset_typography_label(
                            "→",
                            helper_size,
                            &ui_font,
                            theme::MUTED(),
                            false,
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                playset_typography_label(
                                    display_name(after),
                                    helper_size,
                                    &ui_font,
                                    theme::TEXT(),
                                    false,
                                ),
                            ),
                    )
                    .into_any_element()
            })
            .collect();
        let set_id = preview.set_id.clone();
        let mode_options = [
            crate::mods::AutoSortMode::Dependencies,
            crate::mods::AutoSortMode::Alphabetical,
            crate::mods::AutoSortMode::Footprint,
        ];
        let mut mode_row = KitToggleGroup::new("playset-sort-mode")
            .segmented()
            .single()
            .with_size(KitSize::Small);
        for option in mode_options {
            mode_row = mode_row.child(
                KitToggle::new(format!("playset-sort-mode-{}", auto_sort_mode_key(option)))
                    .label(auto_sort_mode_label(option, lang))
                    .checked(mode == option),
            );
        }
        let mode_row = mode_row.on_click(cx.listener(move |this, checked: &Vec<bool>, _, cx| {
            let Some(index) = checked.iter().position(|on| *on) else {
                return;
            };
            let Some(option) = mode_options.get(index).copied() else {
                return;
            };
            this.preview_playset_auto_sort(set_id.clone(), option, cx);
        }));
        let mut actions = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap_1();
        if preview.applied {
            actions = actions
                .child(
                    playset_typography_label(
                        pick(lang, "已应用，可撤销", "Applied · undo available"),
                        helper_size,
                        &ui_font,
                        theme::ACCENT(),
                        true,
                    ),
                )
                .child(playset_text_button(
                    "playset-sort-undo",
                    pick(lang, "撤销", "Undo"),
                    pick(lang, "撤销自动排序", "Undo automatic sort"),
                    PlaysetButtonTone::Secondary,
                    cx.listener(|this, _, _, cx| this.undo_playset_sort_preview(cx)),
                ))
                .child(playset_text_button(
                    "playset-sort-close",
                    pick(lang, "完成", "Done"),
                    pick(lang, "关闭排序预览", "Close sort preview"),
                    PlaysetButtonTone::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.close_playset_sort_preview();
                        cx.notify();
                    }),
                ));
        } else {
            actions = actions
                .child(playset_text_button(
                    "playset-sort-cancel",
                    pick(lang, "取消", "Cancel"),
                    pick(lang, "取消排序预览", "Cancel sort preview"),
                    PlaysetButtonTone::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.close_playset_sort_preview();
                        cx.notify();
                    }),
                ))
                .child(playset_text_button(
                    "playset-sort-apply",
                    pick(lang, "应用排序", "Apply order"),
                    pick(lang, "应用此排序", "Apply this order"),
                    PlaysetButtonTone::Primary,
                    cx.listener(|this, _, _, cx| this.apply_playset_sort_preview(cx)),
                ));
        }
        let panel = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(gpui::rgb(theme::SURFACE()))
            .border_1()
            .border_color(gpui::rgb(theme::BORDER_SOFT()))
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
                        playset_typography_label(
                            pick(lang, "自动排序预览", "Sort preview"),
                            table_size,
                            &ui_font,
                            theme::TEXT(),
                            true,
                        ),
                    )
                    .child(mode_row),
            )
            .child(
                playset_typography_label(
                    format!(
                        "{} {} · {} {}",
                        change_count,
                        pick(lang, "处位置变化", "positions changed"),
                        preview.warnings.len(),
                        pick(lang, "条提示", "warnings")
                    ),
                    helper_size,
                    &ui_font,
                    theme::MUTED(),
                    false,
                ),
            )
            .when(change_count == 0, |this| {
                this.child(
                    playset_typography_label(
                        pick(
                            lang,
                            "当前顺序已符合所选规则。",
                            "The current order already matches this rule.",
                        ),
                        helper_size,
                        &ui_font,
                        theme::MUTED(),
                        false,
                    ),
                )
            })
            .when(!changes.is_empty(), |this| {
                this.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .children(changes),
                )
            })
            .when_some(preview.warnings.first(), |this, warning| {
                this.child(playset_typography_label(
                    ellipsize(warning.as_str(), 120),
                    helper_size,
                    &ui_font,
                    theme::GOLD(),
                    false,
                ))
            })
            .child(actions);
        page_motion(
            panel,
            (
                ElementId::from("playset-sort-preview"),
                format!("{}-{}", preview.mode, preview.applied),
            ),
            motion::MotionSpec::fade_slide(4.0).resolve(motion_resolution),
            |this, resolved, raw| {
                this.opacity(resolved.opacity(raw))
                    .mt(px(resolved.offset_y(raw)))
            },
        )
    }

    pub(crate) fn submit_playset_action(
        &mut self,
        action: PlaysetAction,
        game: GameInstallation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_playset_sort_preview();
        let draft = self.playset_draft.trim().to_string();
        let service = crate::playsets::PlaySetService::new(&self.data_root);
        let result = match &action {
            PlaysetAction::Create => {
                let name = if draft.is_empty() {
                    format!(
                        "{} {}",
                        pick(self.lang, "新播放集", "New playset"),
                        self.playsets.len() + 1
                    )
                } else {
                    draft
                };
                service.create(&game.id, &name).map(|created| {
                    self.selected_playset_id = Some(created.id.clone());
                    (
                        self.lang,
                        format!("播放集「{}」已创建", created.name),
                        format!("Playset \"{}\" created", created.name),
                    )
                })
            }
            PlaysetAction::Rename(id) => {
                if draft.is_empty() {
                    self.notify_toast(
                        pick(self.lang, "请输入新名称", "Enter a new name"),
                        Tone::Gold,
                        cx,
                    );
                    return;
                }
                let id = id.clone();
                service.rename(&id, &draft).map(|renamed| {
                    (
                        self.lang,
                        format!("播放集已重命名为「{}」", renamed.name),
                        format!("Playset renamed to \"{}\"", renamed.name),
                    )
                })
            }
            PlaysetAction::Import => {
                if draft.is_empty() {
                    self.notify_toast(
                        pick(
                            self.lang,
                            "请输入要导入的 JSON 文件路径",
                            "Enter a JSON file path to import",
                        ),
                        Tone::Gold,
                        cx,
                    );
                    return;
                }
                service
                    .import(PathBuf::from(&draft).as_path(), &self.mods, None)
                    .map(|imported| {
                        self.selected_playset_id = Some(imported.play_set_id.clone());
                        (
                            self.lang,
                            format!(
                                "已导入「{}」：新增 {}，缺少 {} 个 Mod",
                                imported.play_set_name,
                                imported.added_mods,
                                imported.missing.len()
                            ),
                            format!(
                                "Imported \"{}\": {} added, {} missing",
                                imported.play_set_name,
                                imported.added_mods,
                                imported.missing.len()
                            ),
                        )
                    })
            }
        };
        match result {
            Ok((lang_now, message_zh, message_en)) => {
                self.playset_draft.clear();
                self.playset_action = PlaysetAction::Create;
                self.playset_input
                    .update(cx, |state, cx| state.set_value("", window, cx));
                let _ = self.reload_playsets_sync();
                self.notify_toast(
                    match lang_now {
                        Lang::Zh => message_zh,
                        Lang::En => message_en,
                    },
                    Tone::Green,
                    cx,
                );
            }
            Err(error) => self.notify_toast(error.to_string(), Tone::Red, cx),
        }
    }


    /// Builds the "可添加的 Mod" candidate list.
    ///
    /// The list is rendered in two mutually exclusive places (the dedicated
    /// left pane in `two_column` layout and the inline card in the default
    /// layout), so it is produced on demand from the same source data instead
    /// of being shared as a single element value.
    pub(crate) fn playset_candidate_rows(
        &self,
        cx: &Context<Self>,
        candidates: Vec<ModEntry>,
        ps_id: String,
    ) -> AnyElement {
        let lang = self.lang;
        if candidates.is_empty() {
            return div()
                .py_5()
                .flex()
                .items_center()
                .justify_center()
                .child(muted(pick(
                    lang,
                    "没有匹配的候选 Mod",
                    "No matching candidate mods",
                )))
                .into_any_element();
        }
        let count = candidates.len();
        let metrics = playset_list_metrics();
        let typography = theme::typography();
        let table_size = typography.table();
        let helper_size = typography.helper();
        let ui_font = typography.font_family.clone();
        let viewport = playset_viewport_height(metrics.row_height, 2.0, 9.0, count as f32);
        uniform_list(
            "playset-available-mods",
            count,
            cx.processor(move |_this, range: Range<usize>, _, cx| {
                range
                    .filter_map(|index| candidates.get(index).map(|entry| (index, entry.clone())))
                    .map(|(index, entry)| {
                        let ps_id_add = ps_id.clone();
                        let mod_id_add = entry.id.clone();
                        let meta_text = ellipsize(
                            &format!(
                                "v{} · {} {}",
                                entry.version,
                                pick(lang, "支持", "for"),
                                entry.supported_version
                            ),
                            if metrics.two_line { 30 } else { 18 },
                        );
                        let display_name = ellipsize(
                            &entry.name,
                            if metrics.two_line { 36 } else { 24 },
                        );
                        let primary_text = if metrics.two_line {
                            display_name.clone()
                        } else {
                            ellipsize(&format!("{display_name} · {meta_text}"), 42)
                        };
                        div()
                            .id(("ps-available-row", index))
                            .w_full()
                            .h(px(metrics.row_height))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .border_b_1()
                            .border_color(gpui::rgb(theme::BORDER_SOFT()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .overflow_hidden()
                                    .gap_1()
                                    .child(div().overflow_hidden().child(
                                        playset_typography_label(
                                            primary_text,
                                            table_size,
                                            &ui_font,
                                            theme::TEXT(),
                                            true,
                                        ),
                                    ))
                                    .when(metrics.two_line, |this| {
                                        this.child(div().overflow_hidden().child(
                                            playset_typography_label(
                                                meta_text,
                                                helper_size,
                                                &ui_font,
                                                theme::MUTED(),
                                                false,
                                            ),
                                        ))
                                    }),
                            )
                            .child(playset_text_button(
                                ("ps-add-mod", index),
                                pick(lang, "添加", "Add"),
                                pick(lang, "添加此 Mod 到播放集", "Add this mod to the playset"),
                                PlaysetButtonTone::Secondary,
                                cx.listener(move |this, _, _, cx| {
                                    let id = ps_id_add.clone();
                                    let mod_id = mod_id_add.clone();
                                    this.apply_playset_op(
                                        cx,
                                        move |service, _, _| {
                                            service.add_mod(&id, &mod_id)?;
                                            Ok(String::new())
                                        },
                                        "已添加到播放集",
                                        "Added to playset",
                                    );
                                }),
                            ))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .w_full()
        .h(px(viewport))
        .into_any_element()
    }

}
