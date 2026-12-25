use super::super::super::*;
use super::browse::workshop_control_height;
use super::shared::workshop_notice;
use crate::ui::pages::shared_page::ellipsize;
use crate::ui::theme;
use crate::workshop::collection::{
    build_import_plan, CollectionDependency, CollectionMember, CollectionMemberState,
    CollectionPreview,
};
use gpui_kit::base::Disableable as _;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::dialog::Dialog;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Icon, IconName, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;

impl AppView {
    pub(in crate::ui) fn open_workshop_collection_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((game, _)) = self.workshop_game() else {
            self.notify_toast(
                pick(
                    self.lang,
                    "当前游戏不支持 Steam 创意工坊",
                    "This game does not support the Steam Workshop",
                ),
                Tone::Gold,
                cx,
            );
            return;
        };
        self.workshop_collection_reset();
        self.workshop_ui
            .collection
            .input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.workshop_ui
            .collection
            .name
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.workshop_ui.collection.target_game_id = Some(game.id);
        let lang = self.lang;
        let view = cx.entity().downgrade();
        let width = px(720.0).min(window.viewport_size().width * 0.9);
        window.open_dialog(cx, move |dialog: Dialog, _, cx| {
            let body = view.update(cx, |this, cx| this.workshop_collection_panel(cx));
            dialog
                .w(width)
                .title(pick(lang, "从 Steam 合集导入播放集", "Import a Steam collection as a playset"))
                .overlay(true)
                .overlay_closable(true)
                .child(body.unwrap_or_else(|_| div().into_any_element()))
        });
    }

    fn workshop_collection_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let ui = &self.workshop_ui.collection;
        let mut panel = div().w_full().flex().flex_col().gap_3();
        if ui.result.is_some() {
            return self.render_workshop_collection_result(panel, cx);
        }
        let input = self.workshop_ui.collection.input.clone();
        panel = panel.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    div().flex_1().min_w(px(240.0)).child(
                        Input::new(&input)
                            .aria_label(pick(lang, "Steam 合集链接或 ID", "Steam collection URL or ID"))
                            .prefix(Icon::new(IconName::Search).size(px(theme::typography().icon())))
                            .w_full()
                            .min_h(px(workshop_control_height())),
                    ),
                )
                .child(
                    crate::ui::shared::kit_button(
                        "workshop-collection-load",
                        crate::ui::shared::ButtonKind::Primary,
                    )
                    .tab_stop(true)
                    .disabled(ui.loading || ui.importing)
                    .when(ui.loading, |button| {
                        button.loading(!self.prefs.reduced_motion)
                    })
                    .label(if ui.loading {
                        pick(lang, "正在读取合集…", "Loading collection…")
                    } else if ui.preview.is_some() {
                        pick(lang, "重新读取预览", "Reload preview")
                    } else {
                        pick(lang, "读取预览", "Load preview")
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.workshop_collection_load(cx))),
                ),
        );
        if let Some(error) = ui.error.as_deref() {
            panel = panel.child(workshop_notice(error, theme::RED()));
        }
        if let Some(preview) = ui.preview.as_ref() {
            panel = self.render_workshop_collection_preview(panel, preview, cx);
        }
        panel.into_any_element()
    }

    fn render_workshop_collection_preview(
        &self,
        mut panel: Div,
        preview: &CollectionPreview,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.lang;
        let plan = build_import_plan(preview);
        let summary = if preview.source == "cache" {
            format!(
                "{} · {} {} · {} {}",
                pick(lang, "公开缓存", "Public cache"),
                preview.installed_count(),
                pick(lang, "已安装", "installed"),
                preview.missing_count(),
                pick(lang, "未安装或不可用", "missing or unavailable"),
            )
        } else {
            format!(
                "{} {} · {} {} · {} {}",
                preview.members.len(),
                pick(lang, "项合集成员", "collection members"),
                preview.installed_count(),
                pick(lang, "已安装", "installed"),
                preview.missing_count(),
                pick(lang, "未安装或不可用", "missing or unavailable"),
            )
        };
        panel = panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(styled_text(
                        if preview.title.trim().is_empty() {
                            format!("Steam 合集 {}", preview.id)
                        } else {
                            preview.title.clone()
                        },
                        TextKind::Body,
                        theme::TEXT(),
                        true,
                    ))
                    .child(styled_text(
                        format!(
                            "{}{}",
                            if preview.creator.trim().is_empty() {
                                String::new()
                            } else {
                                format!("{} · ", preview.creator.trim())
                            },
                            summary
                        ),
                        TextKind::Small,
                        theme::MUTED(),
                        false,
                    )),
            )
            .when_some(preview.warning.as_deref(), |panel, warning| {
                panel.child(workshop_notice(warning, theme::GOLD()))
            });
        if let Some(error) = self.workshop_ui.collection.error.as_deref() {
            panel = panel.child(workshop_notice(error, theme::RED()));
        }
        panel = panel.child(
            div()
                .id("workshop-collection-members")
                .max_h(px(300.0))
                .overflow_y_scrollbar()
                .flex()
                .flex_col()
                .gap_2()
                .children(preview.members.iter().map(|member| {
                    self.render_collection_member(member, lang)
                })),
        );
        let has_missing = preview.missing_count() > 0;
        panel
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(div().flex_1().min_w(px(220.0)).child(
                        Input::new(&self.workshop_ui.collection.name)
                            .aria_label(pick(lang, "本地播放集名称", "Local playset name"))
                            .w_full()
                            .min_h(px(workshop_control_height())),
                    ))
                    .child(
                        crate::ui::shared::kit_button(
                            "workshop-collection-import",
                            crate::ui::shared::ButtonKind::Primary,
                        )
                        .tab_stop(true)
                        .disabled(
                            self.workshop_ui.collection.importing
                                || plan.plan.is_empty()
                        )
                        .when(self.workshop_ui.collection.importing, |button| {
                            button.loading(!self.prefs.reduced_motion)
                        })
                        .label(if self.workshop_ui.collection.importing {
                            pick(lang, "正在导入…", "Importing…")
                        } else if plan.plan.is_empty() {
                            pick(lang, "没有可导入的本地 Mod", "No installed mods to import")
                        } else {
                            pick(lang, "确认导入本地播放集", "Import local playset")
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.workshop_collection_import(cx)
                        })),
                    ),
            )
            .child(styled_text(
                format!(
                    "{} {} · {} {} · {} {}{}",
                    plan.plan.len(),
                    pick(lang, "项将写入新播放集", "will be added to a new playset"),
                    preview.verified_dependencies,
                    pick(lang, "条公开依赖可核实", "public dependencies verified"),
                    plan.missing.len(),
                    pick(lang, "项目前未安装", "are currently not installed"),
                    if has_missing {
                        pick(
                            lang,
                            "缺失项不会写入播放集，但仍会标出。",
                            "Missing items are listed, not added.",
                        )
                    } else {
                        ""
                    },
                ),
                TextKind::Tiny,
                theme::MUTED(),
                false,
            ))
    }

    fn render_collection_member(
        &self,
        member: &CollectionMember,
        lang: Lang,
    ) -> AnyElement {
        let (state_label, state_color) = match member.state {
            CollectionMemberState::Installed => (pick(lang, "已安装", "Installed"), theme::GREEN()),
            CollectionMemberState::Missing => (pick(lang, "未安装", "Not installed"), theme::GOLD()),
            CollectionMemberState::OtherGame => (pick(lang, "其他游戏", "Other game"), theme::RED()),
        };
        let title = if member.title.trim().is_empty() {
            format!("Workshop #{}", member.id)
        } else {
            member.title.clone()
        };
        let row = div()
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .py_1()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_size(px(theme::typography().body()))
                            .font_semibold()
                            .child(title),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_size(px(theme::typography().helper()))
                            .text_color(rgb(theme::MUTED()))
                            .child(format!("Steam #{}", member.id)),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(theme::typography().helper()))
                    .text_color(rgb(state_color))
                    .child(state_label),
            );
        if !member.dependencies.is_empty() {
            let dependencies = div()
                .flex()
                .items_center()
                .gap_1()
                .flex_wrap()
                .text_size(px(theme::typography().helper()))
                .text_color(rgb(theme::MUTED()))
                .child(pick(lang, "依赖", "Depends on"))
                .children(member.dependencies.iter().map(|dependency| {
                    self.collection_dependency_chip(dependency, lang)
                }));
            let reserved = member.app_id_conflict.map(|other| {
                workshop_notice(
                    &format!(
                        "{} {other}",
                        pick(lang, "条目属于其他游戏 App ID:", "Item belongs to another game App ID:")
                    ),
                    theme::RED(),
                )
            });
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .child(row)
                .child(dependencies)
                .when_some(reserved, |row, notice| row.child(notice))
                .into_any_element();
        }
        let reserved = member.app_id_conflict.map(|other| {
            workshop_notice(
                &format!(
                    "{} {other}",
                    pick(lang, "条目属于其他游戏 App ID:", "Item belongs to another game App ID:")
                ),
                theme::RED(),
            )
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(row)
            .when_some(reserved, |row, notice| row.child(notice))
            .into_any_element()
    }

    fn collection_dependency_chip(
        &self,
        dependency: &CollectionDependency,
        lang: Lang,
    ) -> AnyElement {
        let resolved = dependency.installed_id.is_some();
        div()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_0p5()
            .rounded_sm()
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT()))
            .text_size(px(theme::typography().helper()))
            .text_color(rgb(if resolved { theme::GREEN() } else { theme::MUTED() }))
            .child(ellipsize(&dependency.title, 34))
            .when(!resolved, |node| {
                node.child(pick(lang, "（本地未解析）", "(not locally resolved)"))
            })
            .into_any_element()
    }

    fn render_workshop_collection_result(
        &self,
        mut panel: Div,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        if let Some(result) = self.workshop_ui.collection.result.as_ref() {
            panel = panel.child(workshop_notice(
                &format!(
                    "{}「{}」：{} {}",
                    pick(lang, "已创建本地播放集", "Created local playset"),
                    result.playset.name,
                    result.playset.mods.len(),
                    pick(
                        lang,
                        "项已启用，可到播放集页继续编辑。",
                        "enabled items, editable on the Playsets page.",
                    )
                ),
                theme::GREEN(),
            ));
            if !result.missing.is_empty() {
                panel = panel.child(styled_text(
                    format!(
                        "{} {}: {}",
                        result.missing.len(),
                        pick(lang, "项未安装且未加入", "not installed and not added"),
                        ellipsize(&result.missing.join(", "), 100)
                    ),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                ));
            }
            if !result.unresolved_dependencies.is_empty() {
                panel = panel.child(styled_text(
                    format!(
                        "{} {}: {}",
                        result.unresolved_dependencies.len(),
                        pick(lang, "条依赖本地未解析", "dependencies not locally resolved"),
                        ellipsize(&result.unresolved_dependencies.join(", "), 100)
                    ),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                ));
            }
            panel = panel.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        crate::ui::shared::kit_button(
                            "workshop-collection-open-playsets",
                            crate::ui::shared::ButtonKind::Primary,
                        )
                        .tab_stop(true)
                        .label(pick(lang, "打开播放集页", "Open Playsets"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.workshop_collection_open_playsets(window, cx)
                        })),
                    )
                    .child(
                        crate::ui::shared::kit_button(
                            "workshop-collection-import-another",
                            crate::ui::shared::ButtonKind::Secondary,
                        )
                        .tab_stop(true)
                        .label(pick(lang, "再导入一个", "Import another"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let ui = &mut this.workshop_ui.collection;
                            ui.result = None;
                            ui.preview = None;
                            ui.error = None;
                            cx.notify();
                        })),
                    ),
            );
        }
        panel.into_any_element()
    }
}
