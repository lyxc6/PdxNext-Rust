use super::super::AppView;
use super::super::state::*;
use super::super::shared::*;

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        // A theme preview, cancel or appearance switch only mutates the
        // runtime palette. Push the new generation into Kit after this frame
        // so official controls repaint in the same visible update.
        let palette_generation = crate::ui::palette::generation();
        if self.kit_palette_generation != palette_generation {
            self.kit_palette_generation = palette_generation;
            cx.defer(|cx| crate::ui::palette::apply_kit_theme(cx));
        }
        let topmost = self.settings.window_always_on_top;
        if self.window_topmost_applied != Some(topmost) && self.window_topmost_attempts < 3 {
            self.window_topmost_attempts += 1;
            if crate::settings::apply_always_on_top(topmost) {
                self.window_topmost_applied = Some(topmost);
            }
        }
        self.narrow = viewport.width < px(1040.0);
        // Project the real content area (not the window) into pages: the
        // sidebar is painted for every route, and management pages also lose
        // their 24 DIP horizontal / 16 DIP vertical margins and title row.
        let painted_sidebar = self.sidebar_anim_width.get();
        let available_width = (viewport.width.as_f32() - painted_sidebar).max(0.0);
        let available_height = (viewport.height.as_f32() - 36.0).max(0.0);
        let (margin_x, margin_y) = if self.route == Route::Home {
            (0.0, 0.0)
        } else {
            (48.0, 32.0)
        };
        self.content_width = (available_width - margin_x).max(0.0);
        self.content_height = (available_height - margin_y).max(0.0);
        // Home geometry is projected in the actual area right of the sidebar.
        // The shell row below paints the sidebar and content as siblings, so
        // artwork and page content are clipped to this same region.
        self.home_news.viewport_width = available_width;
        self.home_news.viewport_height = viewport.height.as_f32();
        let home = self.route == Route::Home;
        // Context default: Home 56 DIP, management 192 DIP. A manual choice
        // persisted in settings overrides it on every route and at startup.
        let collapsed = self.settings.sidebar_collapsed.unwrap_or(home);
        self.sidebar_collapsed = collapsed;
        let sidebar_width = if collapsed { 56.0 } else { 192.0 };
        // A changed target restarts the 160 ms width animation from whatever
        // width is currently painted, so rapid toggles interrupt smoothly.
        if (self.sidebar_anim_target - sidebar_width).abs() > 0.5 {
            self.sidebar_anim_from = self.sidebar_anim_width.get();
            self.sidebar_anim_target = sidebar_width;
            self.sidebar_anim_epoch = self.sidebar_anim_epoch.wrapping_add(1);
        }
        let sidebar = self.render_sidebar_v2(
            collapsed,
            self.sidebar_anim_from,
            self.sidebar_anim_epoch,
            self.sidebar_anim_width.clone(),
            crate::ui::motion::resolution(
                &self.settings.ui_motion,
                self.prefs.reduced_motion || cx.reduce_motion(),
            ) != crate::ui::motion::MotionResolution::Animate,
            cx,
        );
        let title_row = self.render_title_row(window, cx);
        let page = self.render_page(viewport, window, cx);
        let page = self.animate_page_change(page, cx);
        let horizontal_pad = if home {
            px(0.0)
        } else {
            // Management pages share one page margin; the Home stage uses the
            // full content container so its artwork has no inset frame.
            px(24.0)
        };
        let vertical_pad = if home {
            px(0.0)
        } else {
            px(16.0)
        };
        let content = div()
            .id("pdx-page-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .h_full()
            .when(!(self.route == Route::Library && !self.narrow), |this| {
                this.overflow_y_scroll()
            })
            .when(home, |this| this.bg(gpui::rgba(0x00000000)))
            .child(
                div()
                    .w_full()
                    // Full-height pages need a definite parent height; the
                    // outer scroll container only gives one when the wrapper
                    // opts in. These pages own their inner list scrolling, so
                    // they fill the viewport instead of collapsing to zero.
                    .when(
                        matches!(
                            self.route,
                            Route::Playsets | Route::ModLibrary | Route::Workshop
                        ) || (self.route == Route::Library && !self.narrow),
                        |this| this.h_full().min_h_0().flex().flex_col(),
                    )
                    .px(horizontal_pad)
                    .py(vertical_pad)
                    // Home fills the real content height so its hero centers
                    // in the available viewport instead of collapsing to an
                    // auto height near the top of the window.
                    .child(page),
            );
        let confirm = self.confirm.clone();
        // Any toast set outside `notify_toast` still gets a countdown. The
        // message comparison is only a fallback; repeated pushes go through
        // `notify_toast`, which always restarts the timer.
        let unarmed = self
            .toast
            .as_ref()
            .map(|toast| toast.message.clone())
            .filter(|message| self.toast_armed.as_deref() != Some(message.as_str()));
        if unarmed.is_some() {
            self.arm_toast(cx);
        }
        let toast_state = self.toast.clone();
        let home_backdrop = if home {
            Some(self.render_home_backdrop(available_width, available_height, cx))
        } else {
            None
        };
        let content_area = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_hidden()
            .when_some(home_backdrop, |this, backdrop| this.child(backdrop))
            .child(content);
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(gpui::rgb(crate::ui::palette::effective().bg))
            .text_color(gpui::rgb(theme::TEXT()))
            .font_family(self.typography.font_family.clone())
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    if this.home_more_open {
                        this.home_more_open = false;
                        cx.notify();
                    } else if this.confirm.is_some() || this.toast.is_some() {
                        // A modal confirmation or toast is above the Home
                        // popovers, so it consumes Esc first.
                        this.confirm = None;
                        this.pending_confirm_action = None;
                        this.toast = None;
                        cx.notify();
                    } else if this.home_news.playset_menu_open
                        || this.home_news.playset_menu_visible
                    {
                        // Focus may sit outside the trigger/menu, so the root
                        // handler owns Esc too; `close_playset_menu` is the one
                        // close path (it ignores repeated calls).
                        this.close_playset_menu(cx);
                    } else if !this.sidebar_collapsed {
                        // UI-SPEC 2.2: Esc collapses the sidebar once no
                        // overlay owns the key.
                        this.set_sidebar_collapsed(true, cx);
                    }
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .child(title_row)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .child(sidebar)
                            .child(content_area),
                    ),
            )
            .when_some(toast_state, |this, state| {
                this.child(toast(
                    &state,
                    cx.listener(|this, _, _, cx| {
                        this.toast = None;
                        cx.notify();
                    }),
                ))
            })
            .when_some(confirm, |this, state| {
                this.child(confirm_modal(
                    &state,
                    cx.listener(|this, _, _, cx| {
                        this.confirm = None;
                        this.pending_confirm_action = None;
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        let pending = this.pending_confirm_action.take();
                        if let Some(state) = this.confirm.take() {
                            match pending {
                                Some(PendingConfirmAction::DeletePlayset(id)) => {
                                    let service = crate::playsets::PlaySetService::new(&this.data_root);
                                    match service.delete(&id) {
                                        Ok(_) => {
                                            this.selected_playset_id = None;
                                            let _ = this.reload_playsets_sync();
                                            let _ = this.sync_active_playset(cx);
                                            this.toast = Some(ToastState {
                                                message: pick(
                                                    this.lang,
                                                    "播放集已删除并同步当前配置",
                                                    "Playset deleted and configuration synced",
                                                )
                                                .to_string(),
                                                tone: Tone::Green,
                                            });
                                        }
                                        Err(error) => {
                                            this.toast = Some(ToastState {
                                                message: error.to_string(),
                                                tone: Tone::Red,
                                            });
                                        }
                                    }
                                }
                                Some(PendingConfirmAction::Save(operation)) => {
                                    this.perform_save_operation(operation, cx);
                                }
                                None => {
                                    this.toast = Some(ToastState {
                                        message: state.success_toast,
                                        tone: Tone::Gold,
                                    });
                                }
                            }
                        }
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        this.confirm = None;
                        this.pending_confirm_action = None;
                        cx.notify();
                    }),
                ))
            })
    }
}

