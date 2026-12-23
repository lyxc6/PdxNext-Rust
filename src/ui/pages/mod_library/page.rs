//! Plan B Mod library page: read-only library inventory plus local playset
//! membership editing. The game's load configuration is never written here.

use std::path::PathBuf;

use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::contracts::*;
use crate::ui::shared::*;
use crate::ui::shell::{AppView, LoadState, ModSort};
use crate::ui::theme;

use super::super::shared_page::*;
use super::cover::ensure_mod_cover;
use super::helpers::*;
use super::layout::*;
use super::plan::*;

pub(crate) const RECENT_UPDATE_WINDOW_SECS: u64 = 7 * 24 * 60 * 60;

impl AppView {
    fn modlib_filter_label(&self, filter: ModLibraryFilter) -> String {
        match (filter, self.lang) {
            (ModLibraryFilter::All, Lang::Zh) => "全部类型".to_string(),
            (ModLibraryFilter::All, Lang::En) => "All types".to_string(),
            (ModLibraryFilter::Workshop, Lang::Zh) => "只看工坊".to_string(),
            (ModLibraryFilter::Workshop, Lang::En) => "Workshop only".to_string(),
            (ModLibraryFilter::Local, Lang::Zh) => "只看本地".to_string(),
            (ModLibraryFilter::Local, Lang::En) => "Local only".to_string(),
            (ModLibraryFilter::Unassigned, Lang::Zh) => "未加入任何播放集".to_string(),
            (ModLibraryFilter::Unassigned, Lang::En) => "Not in any playset".to_string(),
            (ModLibraryFilter::InTarget, Lang::Zh) => "目标集内".to_string(),
            (ModLibraryFilter::InTarget, Lang::En) => "In target set".to_string(),
            (ModLibraryFilter::OutsideTarget, Lang::Zh) => "目标集外".to_string(),
            (ModLibraryFilter::OutsideTarget, Lang::En) => "Outside target set".to_string(),
            (ModLibraryFilter::VersionMismatch, Lang::Zh) => "声明版本不匹配".to_string(),
            (ModLibraryFilter::VersionMismatch, Lang::En) => "Version mismatch".to_string(),
            (ModLibraryFilter::MissingDependency, Lang::Zh) => "缺少前置".to_string(),
            (ModLibraryFilter::MissingDependency, Lang::En) => "Missing dependency".to_string(),
            (ModLibraryFilter::DuplicateInstall, Lang::Zh) => "重复安装".to_string(),
            (ModLibraryFilter::DuplicateInstall, Lang::En) => "Duplicate install".to_string(),
            (ModLibraryFilter::RecentlyUpdated, Lang::Zh) => "最近 7 天更新".to_string(),
            (ModLibraryFilter::RecentlyUpdated, Lang::En) => "Updated in 7 days".to_string(),
        }
    }

    fn modlib_filter_options(&self) -> Vec<(ModLibraryFilter, String)> {
        use ModLibraryFilter::*;
        [
            All,
            Workshop,
            Local,
            Unassigned,
            InTarget,
            OutsideTarget,
            VersionMismatch,
            MissingDependency,
            DuplicateInstall,
            RecentlyUpdated,
        ]
        .into_iter()
        .map(|f| (f, self.modlib_filter_label(f)))
        .collect()
    }

    pub(crate) fn page_mod_library(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let ui_font = typography.font_family.clone();
        let table_size = typography.table();
        let Some(game) = self.active_game() else {
            return self.page_shell(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap_5()
                    .child(self.no_game_empty(cx))
                    .into_any_element(),
            );
        };
        if !game.capabilities.mod_library {
            let message = match lang {
                Lang::Zh => format!("PdxNext 暂不支持管理 {} 的 Mod", game.display_name),
                Lang::En => format!("PdxNext can't manage mods for {} yet", game.display_name),
            };
            return self.page_shell(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(
                        Label::new(message)
                            .text_color(gpui::rgb(theme::TEXT()))
                            .text_size(px(typography.section_size()))
                            .font_family(ui_font.clone()),
                    )
                    .child(action_button(
                        "modlib-switch-game",
                        pick(lang, "切换游戏", "Switch game"),
                        ButtonKind::Primary,
                        cx.listener(|this, _, window, cx| this.goto(Route::Library, window, cx)),
                    ))
                    .into_any_element(),
            );
        }

        // Context switch: reset page-local UI state when the game changes;
        // otherwise keep filter/target across Workshop round trips.
        let context = format!("{}|{}", game.id, game.version);
        with_page_state(|state| {
            if state.context_key != context {
                state.context_key = context.clone();
                state.target_playset_id = None;
                state.filter = ModLibraryFilter::All;
                state.detail_closed = false;
            }
        });
        self.modlib_sync_playsets(&game, cx);

        let loading = matches!(self.load_state, LoadState::Loading);
        let load_error = match &self.load_state {
            LoadState::Error(message) => Some(message.clone()),
            _ => None,
        };

        if !self.has_data() {
            let body = if let Some(error) = load_error {
                error_state(
                    pick(lang, "无法加载 Mod 配置", "Could not load mod configuration"),
                    error,
                    Some(action_button(
                        "modlib-retry",
                        pick(lang, "重试", "Retry"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.reload(cx)),
                    )),
                )
                .into_any_element()
            } else if loading {
                loading_state(pick(
                    lang,
                    "正在后台扫描 Mod 描述符…",
                    "Scanning mod descriptors in the background…",
                ))
                .into_any_element()
            } else {
                empty_state(
                    "⌕",
                    pick(lang, "尚未读取 Mod 列表", "Mod list not loaded yet"),
                    pick(
                        lang,
                        "当前游戏支持 Mod 管理，重新扫描以读取本地与工坊内容。",
                        "This game supports mod management; rescan to read local and Workshop content.",
                    ),
                    Some(action_button(
                        "modlib-empty-rescan",
                        pick(lang, "重新扫描", "Rescan"),
                        ButtonKind::Primary,
                        cx.listener(|this, _, _, cx| this.reload(cx)),
                    )),
                )
                .into_any_element()
            };
            // Center the message in the remaining height instead of letting
            // it hug the top of an otherwise empty page.
            let centered = div()
                .w_full()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .justify_center()
                .child(body);
            return self.page_shell(centered.into_any_element());
        }

        let state = page_state_snapshot();
        let sets = self.modlib_playsets_for(&game);
        // Default target is the currently active local set. A missing target
        // shows a prompt and never falls back to a set the user did not pick.
        let target_id = state.target_playset_id.clone().or_else(|| {
            sets.iter()
                .find(|set| set.active)
                .map(|set| set.id.clone())
        });
        let target = target_id
            .as_ref()
            .and_then(|id| sets.iter().find(|set| &set.id == id))
            .cloned();
        if state.target_playset_id.is_none() {
            if let Some(id) = target_id.clone() {
                with_page_state(|s| s.target_playset_id = Some(id));
            }
        }
        let filter = state.filter;

        let translation_enabled = super::translation_wanted(&self.settings);
        let translations = translation_enabled.then(super::translated_mod_names).unwrap_or_default();
        if translation_enabled {
            let names: Vec<String> = self.mods.iter().map(|entry| entry.name.clone()).collect();
            super::ensure_mod_names_translated(
                self.settings.clone(),
                self.data_root.clone(),
                names,
                cx,
            );
        }

        let typed = self.search.read(cx).value().to_string();
        if typed != self.mod_query {
            self.mod_query = typed;
        }
        let base_rows = self.mod_library_rows();
        self.modlib_warm_derived(&game, cx);
        let flags = self.modlib_derived_flags(&game);
        let rows = filter_rows(&base_rows, filter, target.as_ref(), &flags, &game.version);
        let row_count = rows.len();

        // The selection must always be one of the visible rows: a row hidden
        // by the page filter or by an arriving translation can never stay
        // selected (the detail would act on something the list does not show).
        {
            let still_visible = self
                .selected_mod_id
                .as_ref()
                .is_some_and(|id| rows.iter().any(|entry| &entry.id == id));
            if !still_visible {
                self.selected_mod_id = rows.first().map(|row| row.id.clone());
            }
        }
        let selected_id = self.selected_mod_id.clone();
        let selected_entry = selected_id
            .as_ref()
            .and_then(|id| rows.iter().find(|entry| &entry.id == id).cloned());
        let query_empty = self.mod_query.trim().is_empty();
        let read_only = self.config_read_only();
        let saving = self.saving;
        let action_error = self.action_error.clone();
        let workshops = self.modlib_workshop_id_set();
        let workshop_app_id =
            game.app_id.or_else(|| crate::games::known_steam_app_id(&game.id));
        let thumbnails: Vec<(String, PathBuf)> = workshop_app_id
            .map(|app_id| {
                ensure_workshop_thumbnails_warm(self.data_root.clone(), app_id, cx);
                cached_workshop_thumbnails_mem(app_id)
            })
            .unwrap_or_default();
        let total = self.mods.len();
        // Ask for the selected Mod's cover and bilingual summary; the request
        // is keyed by its stable id and only results for that same id land.
        if let Some(entry) = selected_entry.as_ref() {
            ensure_mod_cover(
                self.settings.clone(),
                self.data_root.clone(),
                entry,
                workshop_app_id,
                cx,
            );
        }
        let detail_closed = state.detail_closed;


        let toolbar =
            self.modlib_toolbar(window, cx, sets, target.as_ref(), filter, workshops.len());
        let metrics = mod_list_metrics_for(self.settings.compact_lists, translation_enabled);

        // Layout: the body width decides where the detail goes. About a third
        // of it (clamped to 320-380 DIP) sits beside the inventory when there
        // is room; below that it becomes a drawer the user can close and
        // reopen, floating over the inventory instead of squeezing it.
        let body_width = if self.content_width > 0.0 {
            self.content_width
        } else if self.narrow {
            0.0
        } else {
            1280.0
        };
        let dock = modlib_detail_dock(body_width, self.narrow);
        let has_selected = row_count > 0 && selected_entry.is_some();
        let detail_visible = has_selected && !detail_closed;
        let detail_width = dock.width();
        let drawer_open = dock.is_overlay() && detail_visible;

        let list_panel = self.modlib_b_list_panel(
            cx,
            &game,
            rows,
            total,
            query_empty,
            filter,
            metrics,
            &translations,
            &selected_id,
            workshop_app_id,
            &thumbnails,
            &target,
            &flags,
            body_width - if detail_visible && !drawer_open { detail_width + MOD_DETAIL_GAP } else { 0.0 },
        );

        let active_downloads: Vec<_> = self
            .tracked_downloads_for_game(&game.id)
            .into_iter()
            .filter(|dl| {
                let id_str = dl.item_id.to_string();
                !self
                    .mods
                    .iter()
                    .any(|m| m.workshop_id.as_deref() == Some(id_str.as_str()))
            })
            .cloned()
            .collect();
        let downloads_banner = (!active_downloads.is_empty()).then(|| {
            let game_id = game.id.clone();
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .border_b_1()
                .border_color(gpui::rgb(theme::BORDER_SOFT()))
                .child(styled_text(
                    pick(lang, "正在从 Steam 下载", "Downloading from Steam"),
                    TextKind::Small,
                    theme::MUTED(),
                    true,
                ))
                .children(active_downloads.into_iter().map(|dl| {
                    let g_id = game_id.clone();
                    let app_id = dl.app_id;
                    let wid = dl.item_id.to_string();
                    let pct = dl.percent().unwrap_or(0.0);
                    let summary = dl.progress_summary(lang);
                    div()
                        .id(format!("modlib-dl-{}-{}", dl.app_id, dl.item_id))
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .px_2()
                        .py_1p5()
                        .rounded_md()
                        .bg(gpui::rgb(theme::SURFACE()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_workshop_item_direct(
                                &g_id,
                                app_id,
                                &wid,
                                Route::ModLibrary,
                                window,
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(typography.body()))
                                        .text_color(gpui::rgb(theme::TEXT()))
                                        .child(dl.title.clone()),
                                )
                                .child(styled_text(
                                    summary,
                                    TextKind::Tiny,
                                    theme::MUTED(),
                                    false,
                                )),
                        )
                        .child(
                            gpui_kit::component::progress::Progress::new(format!(
                                "modlib-dl-progress-{}",
                                dl.item_id
                            ))
                            .w_full()
                            .h(px(4.0))
                            .value(pct),
                        )
                        .when_some(dl.last_error.as_ref(), |row, err| {
                            row.child(styled_text(err.clone(), TextKind::Tiny, theme::RED(), false))
                        })
                }))
        });

        let list_card = card()
            .when(
                matches!(dock, ModDetailDock::Inline(_)),
                |this| this.flex_1().min_w_0(),
            )
            .when(!matches!(dock, ModDetailDock::Inline(_)), |this| {
                this.w_full().min_w_0()
            })
            .h_full()
            .min_h_0()
            .p_0()
            .gap_0()
            .overflow_hidden()
            .track_focus(&self.list_focus)
            .focus_visible(|style| {
                style
                    .border_color(gpui::rgb(theme::ACCENT()))
                    .bg(gpui::rgb(theme::SURFACE()))
            })
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if key == "down" {
                    this.modlib_b_move_selection(1, cx);
                    cx.stop_propagation();
                    cx.notify();
                } else if key == "up" {
                    this.modlib_b_move_selection(-1, cx);
                    cx.stop_propagation();
                    cx.notify();
                } else if key == "enter" {
                    with_page_state(|state| state.detail_closed = false);
                    cx.stop_propagation();
                    cx.notify();
                } else if key == "escape" {
                    this.search.update(cx, |state, cx| state.focus(window, cx));
                    cx.stop_propagation();
                }
            }))
            .when_some(downloads_banner, |this, banner| this.child(banner))
            .child(list_panel);

        // The detail panel is built exactly once per render: either docked at
        // the right edge or inside the floating drawer, never both.
        // The body fills whatever height the page chrome leaves. A flex row
        // stretches the inventory card and the inline detail column to the
        // same definite height, so each scrolls on its own.
        let mut body = div()
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .gap(px(MOD_DETAIL_GAP));
        match dock {
            ModDetailDock::Inline(width) => {
                body = body.flex_row().child(list_card);
                if detail_visible {
                    let panel = self.modlib_b_detail_panel(
                        cx,
                        selected_entry.clone(),
                        &game,
                        &translations,
                        &thumbnails,
                        workshop_app_id,
                        width,
                    );
                    body = body.child(
                        div()
                            .w(px(width))
                            .flex_shrink_0()
                            .min_w_0()
                            .h_full()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scrollbar()
                                    .child(panel),
                            ),
                    );
                }
            }
            _ => {
                body = body.flex_col().child(list_card);
                if drawer_open {
                    let panel = self.modlib_b_detail_panel(
                        cx,
                        selected_entry.clone(),
                        &game,
                        &translations,
                        &thumbnails,
                        workshop_app_id,
                        detail_width,
                    );
                    let close_view = cx.entity().clone();
                    let header = div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(mod_typography_label(
                            pick(lang, "详情", "Details"),
                            table_size,
                            &ui_font,
                            theme::TEXT(),
                            true,
                        ))
                        .child(
                            toolbar_button("modlib-drawer-close")
                                .ghost()
                                .label(pick(lang, "收起", "Close"))
                                .on_click(move |_, _, cx| {
                                    let _ = close_view.update(cx, |_this, cx| {
                                        with_page_state(|state| state.detail_closed = true);
                                        cx.notify();
                                    });
                                }),
                        );
                    let drawer = div()
                        .id("modlib-detail-drawer")
                        .occlude()
                        .absolute()
                        .top(px(8.0))
                        .right(px(8.0))
                        .bottom(px(8.0))
                        .w(px((detail_width - 16.0).max(200.0)))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_3()
                        .rounded_lg()
                        .bg(gpui::rgb(theme::SURFACE()))
                        .border_1()
                        .border_color(gpui::rgb(theme::BORDER()))
                        .shadow_lg()
                        .child(header)
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scrollbar()
                                .child(panel),
                        );
                    body = body.child(drawer);
                }
            }
        }
        // Root of the page: a definite full-height flex column, matching the
        // shell's full-height wrapper, so the body below can take the exact
        // remaining height without any viewport arithmetic.
        let mut stack = div()
            .w_full()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(toolbar);
        if loading {
            stack = stack.child(info_banner(
                pick(lang, "正在重新加载 Mod 列表…", "Reloading the mod list…"),
                Tone::Blue,
            ));
        }
        if saving {
            stack = stack.child(info_banner(
                pick(lang, "正在保存播放集更改…", "Saving playset changes…"),
                Tone::Blue,
            ));
        }
        if read_only {
            stack = stack.child(info_banner(
                pick(
                    lang,
                    "只读模式：仍可预览详情，逐行加入不可用。",
                    "Read-only: details remain available; per-row add is unavailable.",
                ),
                Tone::Gold,
            ));
        }
        if let Some(error) = action_error {
            stack = stack.child(error_state(
                pick(lang, "操作未完成", "Action did not complete"),
                error,
                Some(action_button(
                    "modlib-error-reload",
                    pick(lang, "重新加载", "Reload"),
                    ButtonKind::Secondary,
                    cx.listener(|this, _, _, cx| this.reload(cx)),
                )),
            ));
        }
        stack.child(body).into_any_element()
    }

    fn modlib_toolbar(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        sets: Vec<PlaySet>,
        target: Option<&PlaySet>,
        filter: ModLibraryFilter,
        workshop_count: usize,
    ) -> AnyElement {
        let lang = self.lang;
        let typography = theme::typography();
        let target_id = target.map(|set| set.id.clone());
        let toolbar_layout = mod_toolbar_layout(self.content_width / typography.scale().max(1.0));
        let compact_toolbar = toolbar_layout == ModToolbarLayout::Compact;
        let control_height = typography.control_height();
        let target_label = (!sets.is_empty()).then(|| match &target {
            Some(set) => format!("{} · {}", pick(lang, "目标", "Target"),
                ellipsize(set.name.trim(), if compact_toolbar { 6 } else { 10 })),
            None => pick(lang, "选择播放集", "Choose playset").to_string(),
        });
        let mod_suggest_items: Vec<SuggestItem> = self
            .mods
            .iter()
            .flat_map(|m| {
                let mut rows = vec![SuggestItem::new(
                    m.name.clone(),
                    pick(lang, "模组", "Mod"),
                )];
                for tag in &m.tags {
                    let tag = tag.trim();
                    if !tag.is_empty() {
                        rows.push(SuggestItem::new(tag, pick(lang, "标签", "Tag")));
                    }
                }
                rows
            })
            .collect();
        let mod_repo = self
            .app_data
            .as_ref()
            .map(|d| d.repos().search_history.clone());
        let mod_suggest = search_suggest_state(
            &self.search_suggests,
            "mod_library",
            &self.search,
            mod_repo,
            mod_suggest_items,
            lang,
            window,
            cx,
            None,
        );
        let mut toolbar = div()
            .w_full()
            .h(px(control_height))
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.0))
                    .overflow_hidden()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        let key = event.keystroke.key.as_str();
                        if (key == "down" || key == "up")
                            && this.search_suggests.has_suggestions("mod_library", cx)
                        {
                            return;
                        }
                        if key == "down" || key == "up" || key == "tab" {
                            this.modlib_b_focus_from_search(
                                match key {
                                    "down" => 1,
                                    "up" => -1,
                                    _ => 0,
                                },
                                window,
                                cx,
                            );
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        Input::new(&self.search)
                            .list(&mod_suggest)
                            .w_full()
                            .min_w(px(200.0))
                            .h(px(control_height)),
                    ),
            );
        let sets_for_target = sets;
        if target_label.is_some() {
            let target_items: Vec<crate::ui::shared::SelectOption> = sets_for_target
                .iter()
                .map(|set| {
                    let active = set
                        .active
                        .then(|| pick(lang, " · 激活中", " · active"))
                        .unwrap_or("");
                    crate::ui::shared::SelectOption::new(
                        set.id.clone(),
                        format!("{}{}", set.name, active),
                    )
                })
                .collect();
            toolbar = toolbar.child(
                crate::ui::shared::kit_select(
                    &self.selects,
                    "modlib-target-set",
                    target_items,
                    target_id.clone(),
                    window,
                    cx,
                    move |set_id, this, _, cx| {
                        this.modlib_set_target(Some(set_id), cx);
                    },
                )
                .title_prefix(format!("{} · ", pick(lang, "目标", "Target")))
                .placeholder(pick(lang, "选择播放集", "Choose playset"))
                .flex_shrink_0()
                .min_w(px(150.0))
                .max_w(px(220.0))
                .menu_width(px(280.0))
                .accessibility_label(pick(lang, "加入目标播放集", "Add target playset")),
            );
        } else {
            toolbar = toolbar.child(dense_button(
                "modlib-create-playset",
                pick(lang, "去创建播放集", "Create playset"),
                pick(lang, "还没有目标，去播放集页面新建", "No target yet; create one on playsets"),
                ButtonKind::Secondary,
                cx.listener(|this, _, window, cx| this.goto(Route::Playsets, window, cx)),
            ));
        }
        toolbar = self.modlib_view_controls(
            toolbar,
            compact_toolbar,
            filter,
            workshop_count,
            window,
            cx,
        );
        let more_view = cx.entity().clone();
        // One overflow menu owns the secondary actions in both layouts. The
        // compact row keeps search and the add target visible, never wraps.
        toolbar = toolbar.child(
            toolbar_button("modlib-more")
                .label(pick(lang, "更多", "More"))
                .tooltip(pick(lang, "管理与刷新", "Manage and refresh"))
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    let mut menu = menu;
                    menu = menu.item(
                        PopupMenuItem::new(pick(lang, "管理播放集", "Manage playsets"))
                            .on_click({
                                let view = more_view.clone();
                                move |_, window, cx| {
                                    let _ = view.update(cx, |this, cx| this.goto(Route::Playsets, window, cx));
                                }
                            }),
                    );
                    menu = menu.item(PopupMenuItem::new(pick(lang, "下载管理", "Downloads")).on_click({
                        let view = more_view.clone();
                        move |_, window, cx| { let _ = view.update(cx, |this, cx| this.goto(Route::Downloads, window, cx)); }
                    }));
                    if compact_toolbar {
                        menu = menu.item(
                            PopupMenuItem::new(pick(lang, "刷新", "Refresh")).on_click({
                                let view = more_view.clone();
                                move |_, _, cx| {
                                    let _ = view.update(cx, |this, cx| this.reload(cx));
                                }
                            }),
                        );
                    }
                    menu
                }),
        );
        toolbar.into_any_element()
    }

    fn modlib_view_controls(
        &self,
        mut toolbar: Div,
        compact_toolbar: bool,
        filter: ModLibraryFilter,
        workshop_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.lang;
        let total = self.mods.len();
        let source_groups = [
            (ModLibraryFilter::All, format!("{} {}", pick(lang, "全部", "All"), total)),
            (ModLibraryFilter::Workshop, format!("{} {}", pick(lang, "工坊", "Workshop"), workshop_count)),
            (ModLibraryFilter::Local, format!("{} {}", pick(lang, "本地", "Local"), total.saturating_sub(workshop_count))),
        ];
        let source_filters = source_groups.each_ref().map(|(value, _)| *value);
        let source_group = segmented_choice(
            "modlib-type",
            source_groups
                .into_iter()
                .map(|(value, label)| (label, filter == value))
                .collect(),
            false,
            cx,
            move |this, index, cx| {
                let filter = source_filters[index];
                with_page_state(|state| state.filter = filter);
                this.selected_mod_id = None;
                this.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            },
        );
        let filter_options = self.modlib_filter_options();
        let compact_filter_options = filter_options.clone();
        let filter_values: Vec<ModLibraryFilter> =
            filter_options.iter().map(|(option, _)| *option).collect();
        let filter_items: Vec<crate::ui::shared::SelectOption> = filter_options
            .iter()
            .enumerate()
            .map(|(index, (_, label))| {
                crate::ui::shared::SelectOption::new(index.to_string(), label.clone())
            })
            .collect();
        let filter_selected = filter_options
            .iter()
            .position(|(option, _)| *option == filter)
            .map(|index| index.to_string());
        let filter_button = crate::ui::shared::kit_select(
            &self.selects,
            "modlib-more-filters",
            filter_items,
            filter_selected,
            window,
            cx,
            move |value, this, _, cx| {
                if let Ok(index) = value.parse::<usize>() {
                    if let Some(option) = filter_values.get(index).copied() {
                        with_page_state(|state| state.filter = option);
                        this.selected_mod_id = None;
                        this.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
                        cx.notify();
                    }
                }
            },
        )
        .title_prefix(format!("{} · ", pick(lang, "筛选", "Filter")))
        .placeholder(pick(lang, "全部类型", "All types"))
        .min_w(px(140.0))
        .menu_width(px(220.0))
        .accessibility_label(pick(lang, "筛选来源、归属和兼容性", "Filter by source, membership and compatibility"));
        let sort_value = self.mod_sort;
        if compact_toolbar {
            let compact_filter_values: Vec<ModLibraryFilter> = compact_filter_options
                .iter()
                .map(|(option, _)| *option)
                .collect();
            let compact_filter_state = crate::ui::shared::kit_select_state(
                &self.selects,
                "modlib-compact-filter",
                compact_filter_options
                    .iter()
                    .enumerate()
                    .map(|(index, (_, label))| {
                        crate::ui::shared::SelectOption::new(index.to_string(), label.clone())
                    })
                    .collect(),
                compact_filter_options
                    .iter()
                    .position(|(option, _)| *option == filter)
                    .map(|index| index.to_string()),
                window,
                cx,
                move |value, this, _, cx| {
                    if let Ok(index) = value.parse::<usize>() {
                        if let Some(option) = compact_filter_values.get(index).copied() {
                            with_page_state(|state| state.filter = option);
                            this.selected_mod_id = None;
                            this.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
                            cx.notify();
                        }
                    }
                },
            );
            let compact_sort_options = [ModSort::NameAsc, ModSort::EnabledFirst, ModSort::SizeDesc];
            let compact_sort_state = crate::ui::shared::kit_select_state(
                &self.selects,
                "modlib-compact-sort",
                compact_sort_options
                    .into_iter()
                    .enumerate()
                    .map(|(index, option)| {
                        crate::ui::shared::SelectOption::new(index.to_string(), option.label(lang))
                    })
                    .collect(),
                compact_sort_options
                    .iter()
                    .position(|option| *option == sort_value)
                    .map(|index| index.to_string()),
                window,
                cx,
                move |value, this, _, cx| {
                    if let Ok(index) = value.parse::<usize>() {
                        if let Some(option) = compact_sort_options.get(index).copied() {
                            if this.mod_sort != option {
                                this.mod_sort = option;
                                this.selected_mod_id = None;
                                this.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
                                cx.notify();
                            }
                        }
                    }
                },
            );
            toolbar = toolbar.child(
                gpui_kit::component::popover::Popover::new("modlib-compact-view")
                    .anchor(Anchor::TopRight)
                    .trigger(
                        toolbar_button("modlib-compact-view-trigger")
                            .label(pick(lang, "筛选与排序", "Filter & sort"))
                            .tooltip(pick(
                                lang,
                                "在同一面板选择筛选和排序",
                                "Choose filter and sort in one panel",
                            )),
                    )
                    .content(move |_, _, _| {
                        use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
                        use gpui_kit::component::select::Select;
                        use gpui_kit::component::Sizable as _;
                        GroupBox::new()
                            .outline()
                            .title(pick(lang, "筛选与排序", "Filter & sort"))
                            .child(
                                div()
                                    .w(px(220.0))
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(styled_text(
                                        pick(lang, "筛选", "Filter"),
                                        TextKind::Tiny,
                                        theme::MUTED(),
                                        false,
                                    ))
                                    .child(
                                        Select::new(&compact_filter_state)
                                            .id("modlib-compact-filter-select")
                                            .small()
                                            .w_full()
                                            .placeholder(pick(lang, "全部类型", "All types"))
                                            .accessibility_label(pick(lang, "筛选", "Filter")),
                                    )
                                    .child(styled_text(
                                        pick(lang, "排序", "Sort"),
                                        TextKind::Tiny,
                                        theme::MUTED(),
                                        false,
                                    ))
                                    .child(
                                        Select::new(&compact_sort_state)
                                            .id("modlib-compact-sort-select")
                                            .small()
                                            .w_full()
                                            .placeholder(pick(lang, "名称升序", "Name A–Z"))
                                            .accessibility_label(pick(lang, "排序", "Sort")),
                                    ),
                            )
                    }),
            );
        } else {
            toolbar = toolbar.child(div().flex_shrink_0().pl_2().border_l_1().border_color(gpui::rgb(theme::BORDER())).child(source_group))
                .child(filter_button)
                .child({
                    let sort_options = [ModSort::NameAsc, ModSort::EnabledFirst, ModSort::SizeDesc];
                    let sort_items: Vec<crate::ui::shared::SelectOption> = sort_options
                        .into_iter()
                        .enumerate()
                        .map(|(index, option)| {
                            crate::ui::shared::SelectOption::new(
                                index.to_string(),
                                option.label(lang),
                            )
                        })
                        .collect();
                    let sort_selected = sort_options
                        .iter()
                        .position(|option| *option == sort_value)
                        .map(|index| index.to_string());
                    div().flex_shrink_0().flex().flex_row().items_center().gap_2().child(
                        crate::ui::shared::kit_select(
                            &self.selects,
                            "modlib-sort",
                            sort_items,
                            sort_selected,
                            window,
                            cx,
                            move |value, this, _, cx| {
                                if let Ok(index) = value.parse::<usize>() {
                                    if let Some(option) = sort_options.get(index).copied() {
                                        if this.mod_sort != option {
                                            this.mod_sort = option;
                                            this.selected_mod_id = None;
                                            this.scroll_handle
                                                .scroll_to_item(0, ScrollStrategy::Top);
                                            cx.notify();
                                        }
                                    }
                                }
                            },
                        )
                        .title_prefix(format!("{} · ", pick(lang, "排序", "Sort")))
                        .placeholder(pick(lang, "名称升序", "Name A–Z"))
                        .min_w(px(140.0))
                        .menu_width(px(200.0))
                        .accessibility_label(pick(lang, "更改列表排序", "Choose list sort")),
                    )
                })
                .child(
                    toolbar_button("modlib-reload")
                        .label(pick(lang, "刷新", "Refresh"))
                        .tooltip(pick(lang, "重新扫描 Mod", "Rescan mods"))
                        .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                );
        }
        let detail_closed = page_state_snapshot().detail_closed;
        let toggle_icon = if detail_closed {
            IconName::PanelRightOpen
        } else {
            IconName::PanelRightClose
        };
        let toggle_tip = if detail_closed {
            pick(lang, "显示详情面板", "Show detail panel")
        } else {
            pick(lang, "收起详情面板", "Hide detail panel")
        };
        let toggle_id = if detail_closed {
            if self.narrow {
                "modlib-detail-reopen"
            } else {
                "modlib-detail-reopen-inline"
            }
        } else {
            "modlib-collapse-detail"
        };
        let toggle = toolbar_button(toggle_id)
            .w(px(theme::typography().control_height()))
            .flex_shrink_0()
            .icon(toggle_icon)
            .tooltip(toggle_tip)
            .on_click(cx.listener(|_this, _, _, cx| {
                with_page_state(|state| state.detail_closed = !state.detail_closed);
                cx.notify();
            }));
        let toggle = if !detail_closed {
            toggle.secondary()
        } else {
            toggle.ghost()
        };
        toolbar = toolbar.child(toggle);
        toolbar
    }
}

fn toolbar_button(id: &'static str) -> KitButton {
    kit_button(id, ButtonKind::Ghost)
}
