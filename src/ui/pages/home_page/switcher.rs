use super::prelude::*;
use super::model::*;

impl AppView {
    /// Compact playset switcher under the launch actions. It lists only the
    /// PdxNext local playsets: the official launcher database is only ever an
    /// import source, never shown here. Activating a set reuses the Playsets
    /// page write path so the load file and the active row stay in sync.
    pub(super) fn home_playset_switcher(
        &mut self,
        lang: Lang,
        game: &crate::contracts::GameInstallation,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let font = self.typography.font_family.clone();
        let helper = (self.typography.helper() + 1.0).min(self.typography.button());
        let ink = home_ink_for(crate::ui::home::home_theme(game).light_backdrop);
        let sets: Vec<HomeLocalPlayset> = self
            .playsets
            .iter()
            .filter(|set| set.game_id == game.id)
            .map(|set| HomeLocalPlayset {
                id: set.id.clone(),
                name: set.name.clone(),
                active: set.active,
            })
            .collect();
        let active_label = match sets.iter().find(|set| set.active) {
            Some(set) => set.name.clone(),
            None => pick(lang, "无播放集", "No playset").to_string(),
        };
        let open = self.home_news.playset_menu_open;
        let trigger_bounds = self.home_news.playset_trigger_bounds.get();
        // Measure the trigger, not the pointer: the menu hangs from its real
        // edges, flips inside the Home content container (below the 36 DIP
        // title row and above the window bottom), and keeps an 8 DIP margin.
        // The trigger bounds already include the shell's scroll translation;
        // this is recomputed every frame, so zoom, resize and scrolling
        // relocate it. When both sides are too short the larger side wins and
        // the menu scrolls inside the capped height.
        let edge_margin = HOME_MENU_EDGE_MARGIN;
        let trigger_gap = HOME_MENU_TRIGGER_GAP;
        let placement = home_menu_placement(
            self.home_news.viewport_height,
            trigger_bounds.top().as_f32(),
            trigger_bounds.bottom().as_f32(),
            edge_margin,
            trigger_gap,
        );
        let open_up = placement.open_up;
        let menu_max_height = placement.max_height;
        let (menu_corner, menu_anchor, menu_offset_y) = if open_up {
            (
                gpui::Anchor::TopLeft,
                gpui::Anchor::BottomLeft,
                -trigger_gap,
            )
        } else {
            (
                gpui::Anchor::BottomLeft,
                gpui::Anchor::TopLeft,
                trigger_gap,
            )
        };
        let measured_bounds = self.home_news.playset_trigger_bounds.clone();
        let menu_active =
            self.home_news.playset_menu_open || self.home_news.playset_menu_visible;
        // The shell clips the Home content container. Keep the whole menu at
        // least 8 DIP inside the content container (right of the painted
        // sidebar), so a narrow window or wide sidebar cannot clip its right
        // edge. Trigger bounds and popup placement share window coordinates;
        // the container's left edge is window_width - viewport_width.
        let menu_left_offset = home_menu_left_offset(
            trigger_bounds.left().as_f32(),
            self.home_news.viewport_width,
            self.home_news.viewport_width + self.sidebar_anim_width.get(),
            240.0,
            edge_margin,
        );

        let mut menu = div()
            .id("home-playset-menu")
            .min_w(px(240.0))
            .max_h(px(menu_max_height))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py_1()
            .rounded_md()
            .bg(gpui::rgb(theme::SURFACE()))
            .border_1()
            .border_color(gpui::rgb(theme::BORDER()))
            .occlude()
            .on_mouse_down_out(cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                let trigger = this.home_news.playset_trigger_bounds.get();
                if trigger.contains(&event.position) {
                    return;
                }
                if this.home_news.playset_menu_open || this.home_news.playset_menu_visible {
                    this.close_playset_menu(cx);
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close_playset_menu(cx);
                    cx.stop_propagation();
                }
            }));

        // Deliberate "no playset": clearing the active local set is a real
        // choice and must survive refresh and restart.
        let no_active = !sets.iter().any(|set| set.active);
        menu = menu.child(
            div()
                .id("home-playset-none")
                .role(gpui_kit::accesskit::Role::Button)
                .aria_label(pick(lang, "无播放集", "No playset"))
                .h(px(34.0))
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .rounded_sm()
                .cursor_pointer()
                .tab_index(0)
                .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
                .focus_visible(|style| style.bg(gpui::rgb(theme::SURFACE_ACTIVE())))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_playset_menu(cx);
                    this.apply_playset_op(
                        cx,
                        |service, game, _mods| {
                            service.clear_active(&game.id)?;
                            Ok::<_, AppError>(String::new())
                        },
                        "已停用播放集",
                        "Playset cleared",
                    );
                }))
                .child(
                    Label::new(pick(lang, "无播放集", "No playset"))
                        .font_family(font.clone())
                        .text_color(gpui::rgb(theme::MUTED()))
                        .text_size(px(helper))
                        .flex_1(),
                )
                .when(no_active, |this| {
                    this.child(
                        Label::new("✓")
                            .text_color(gpui::rgb(theme::ACCENT()))
                            .text_size(px(helper)),
                    )
                }),
        );

        if sets.is_empty() {
            menu = menu.child(
                div().px_3().py_2().child(
                    Label::new(pick(lang, "暂无本地播放集", "No local playsets yet"))
                        .font_family(font.clone())
                        .text_color(gpui::rgb(theme::MUTED()))
                        .text_size(px(helper)),
                ),
            );
        }
        for (index, set) in sets.iter().cloned().enumerate() {
            let HomeLocalPlayset { id, name, active } = set;
            menu = menu.child(
                div()
                    .id(("home-playset-item", index))
                    .role(gpui_kit::accesskit::Role::Button)
                    .aria_label(name.clone())
                    .h(px(34.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_sm()
                    .cursor_pointer()
                    .tab_index(0)
                    .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
                    .focus_visible(|style| style.bg(gpui::rgb(theme::SURFACE_ACTIVE())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_playset_menu(cx);
                        if active {
                            return;
                        }
                        let id = id.clone();
                        this.apply_playset_op(
                            cx,
                            move |service, game, mods| {
                                let set = service.activate(&id, game, mods)?;
                                Ok::<_, AppError>(format!(
                                    "「{}」已激活，{} 个启用 Mod 已写入加载配置",
                                    set.name,
                                    set.mods.iter().filter(|item| item.enabled).count()
                                ))
                            },
                            "播放集已激活",
                            "Playset activated",
                        );
                    }))
                    .child(
                        Label::new(name)
                            .font_family(font.clone())
                            .text_color(gpui::rgb(if active {
                                theme::TEXT()
                            } else {
                                theme::MUTED()
                            }))
                            .text_size(px(helper))
                            .flex_1(),
                    )
                    .when(active, |this| {
                        this.child(
                            Label::new("✓")
                                .text_color(gpui::rgb(theme::ACCENT()))
                                .text_size(px(helper)),
                        )
                    }),
            );
        }
        menu = menu.child(
            div()
                .id("home-playset-manage")
                .role(gpui_kit::accesskit::Role::Button)
                .aria_label(pick(lang, "管理播放集", "Manage playsets"))
                .h(px(34.0))
                .px_3()
                .flex()
                .items_center()
                .rounded_sm()
                .cursor_pointer()
                .tab_index(0)
                .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_playset_menu(cx);
                    this.goto(Route::Playsets, window, cx);
                }))
                .child(
                    Label::new(pick(lang, "管理播放集…", "Manage playsets…"))
                        .font_family(font.clone())
                        .text_color(gpui::rgb(theme::MUTED()))
                        .text_size(px(helper)),
                ),
        );

        // The menu stays mounted through its exit animation; the slot starts
        // from the painted value, so a reopen mid-close reverses smoothly.
        let menu_element = if self.home_news.playset_menu_visible {
            let slot = self
                .home_news
                .playset_menu_motion
                .get_or_insert_with(|| motion::MotionSlot::new("home-playset-menu"));
            let run = slot.advance(
                motion::MotionSlot::key("home-playset-menu", open),
                if open { 1.0 } else { 0.0 },
            );
            let resolution = motion::resolution(
                &self.settings.ui_motion,
                self.prefs.reduced_motion || cx.reduce_motion(),
            );
            Some(
                gpui::deferred(
                    gpui::anchored()
                        .anchor(menu_anchor)
                        .attach(trigger_bounds, menu_corner)
                        .offset(gpui::point(px(-menu_left_offset), px(menu_offset_y)))
                        .snap_to_window_with_margin(px(edge_margin))
                        .child(run.animate(
                            motion::MotionSpec::fade_slide(4.0),
                            resolution,
                            menu,
                            move |menu, value| {
                                let shift = if open_up {
                                    (1.0 - value) * 4.0
                                } else {
                                    (value - 1.0) * 4.0
                                };
                                menu.opacity(value).relative().top(px(shift))
                            },
                        )),
                )
                .with_priority(gpui_kit::base::POPUP_PRIORITY),
            )
        } else {
            None
        };

        div()
            .mt(px(12.0))
            .relative()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap_2()
            .child(
                Label::new(pick(lang, "播放集", "Playset"))
                    .font_family(font.clone())
                    .text_color(gpui::rgb(home_painted(ink.primary)))
                    .text_size(px(helper))
                    .font_semibold(),
            )
            .child(
                div()
                    .id("home-playset")
                    .role(gpui_kit::accesskit::Role::Button)
                    .aria_label(pick(lang, "切换播放集", "Switch playset"))
                    .aria_expanded(self.home_news.playset_menu_open)
                    .relative()
                    .h(px(32.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .tab_index(0)
                    .bg(gpui::rgba(0x0E1014A6))
                    .border_1()
                    .border_color(gpui::rgba(0xFFFFFF24))
                    .focus_visible(|style| style.bg(gpui::rgba(0xFFFFFF14)))
                    .hover(|style| style.bg(gpui::rgba(0xFFFFFF0F)))
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        // GPUI synthesizes a keyboard click on key-up for
                        // Enter/Space; the key-down handler already toggled.
                        if matches!(event, ClickEvent::Keyboard(_)) {
                            return;
                        }
                        if this.home_news.playset_menu_open {
                            this.close_playset_menu(cx);
                        } else {
                            this.open_playset_menu(cx);
                        }
                    }))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        match home_playset_menu_key_action(
                            event.keystroke.key.as_str(),
                            this.home_news.playset_menu_open,
                        ) {
                            HomePlaysetMenuKeyAction::Close => {
                                this.close_playset_menu(cx);
                                cx.stop_propagation();
                            }
                            HomePlaysetMenuKeyAction::Open => this.open_playset_menu(cx),
                            HomePlaysetMenuKeyAction::Ignore => {}
                        }
                    }))
                    .child(
                        gpui::canvas(
                            move |bounds, window, _cx| {
                                if measured_bounds.get() != bounds {
                                    measured_bounds.set(bounds);
                                    if menu_active {
                                        window.request_animation_frame();
                                    }
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
                    .child(
                        Label::new(active_label.clone())
                            .font_family(font.clone())
                            .text_color(gpui::rgb(0xF4F5F7FF))
                            .text_size(px(helper))
                            .font_semibold(),
                    )
                    .child(
                        Label::new("▾")
                            .text_color(gpui::rgb(0xD9DCE4FF))
                            .text_size(px(helper)),
                    ),
            )
            .when_some(menu_element, |this, menu| this.child(menu))
            .into_any_element()
    }
}
