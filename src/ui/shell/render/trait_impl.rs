use super::super::AppView;
use super::super::state::*;
use super::super::prelude::*;
use gpui_kit::component::scroll::ScrollableElement as _;

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.image_cache
            .update(cx, |cache, cx| cache.begin_frame(window, cx));
        let viewport = window.viewport_size();
        // Resolve the accent override before capturing the generation so a
        // game switch or accent setting paints this frame and pushes Kit next.
        self.sync_global_accent();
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
        let home = self.route == Route::Home;
        let (horizontal_pad, vertical_pad) = if home { (0.0, 0.0) } else { (24.0, 16.0) };
        let available_width = (viewport.width.as_f32() - painted_sidebar).max(0.0);
        let preview_bar = self.render_unloaded_preview_bar(cx);
        let preview_bar_height = if preview_bar.is_some() {
            super::super::unloaded_preview::PREVIEW_BAR_HEIGHT
        } else {
            0.0
        };
        let available_height = (viewport.height.as_f32() - 36.0 - preview_bar_height).max(0.0);
        self.content_width = (available_width - 2.0 * horizontal_pad).max(0.0);
        self.content_height = (available_height - 2.0 * vertical_pad).max(0.0);
        // Home geometry is projected in the actual area right of the sidebar.
        // The shell row below paints the sidebar and content as siblings, so
        // artwork and page content are clipped to this same region.
        self.home_news.viewport_width = available_width;
        self.home_news.viewport_height = viewport.height.as_f32();
        // Sidebar state is user/session state, initialized once at startup
        // (default expanded). Route changes must not rewrite it.
        let collapsed = self.sidebar_collapsed;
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
        let home_backdrop = if home {
            Some(self.render_home_backdrop(available_width, available_height, window, cx))
        } else {
            if self.route == Route::Library {
                self.prepare_library_home(available_width.max(available_height), window, cx);
            }
            None
        };
        let page = self.render_page(viewport, window, cx);
        let page = self.animate_page_change(page, cx);
        let scroll_page = !(self.route == Route::Library && !self.narrow)
            && self.route != Route::Downloads
            && self.route != Route::Saves
            && self.route != Route::ModStudio
            && self.route != Route::Achievements;
        let content = div()
            .id("pdx-page-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .h_full()
            .when(home, |this| this.bg(gpui::transparent_black()))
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
                            Route::Playsets
                                | Route::ModLibrary
                                | Route::Workshop
                                | Route::Downloads
                                | Route::ModStudio
                                | Route::Saves
                                | Route::Achievements
                                | Route::Settings
                                | Route::Accounts
                                | Route::Mcp
                                | Route::Updates
                        ) || (self.route == Route::Library && !self.narrow),
                        |this| this.h_full().min_h_0().flex().flex_col(),
                    )
                    .px(px(horizontal_pad))
                    .py(px(vertical_pad))
                    // Home fills the real content height so its hero centers
                    // in the available viewport instead of collapsing to an
                    // auto height near the top of the window.
                    .child(page),
            );
        let content = if scroll_page {
            content.overflow_y_scrollbar().into_any_element()
        } else {
            content.flex().flex_col().into_any_element()
        };
        let confirm = self.confirm.clone();
        // Flush any pending toast (including direct `self.toast = Some(...)`
        // assignments outside `notify_toast`) into the official gpui-kit
        // NotificationList component.
        self.flush_toast_notification(window, cx);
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
        let root = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(gpui::rgb(crate::ui::palette::effective().bg))
            .text_color(gpui::rgb(theme::TEXT()))
            .font_family(self.typography.font_family.clone())
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.handle_shortcut_recording(event, cx) {
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "escape" {
                    if this.confirm.is_some() || this.toast.is_some() {
                        this.confirm = None;
                        this.pending_confirm_action = None;
                        this.clear_notifications(window, cx);
                        cx.notify();
                    } else if !this.sidebar_collapsed {
                        // UI-SPEC 2.2: Esc collapses the sidebar once no
                        // overlay owns the key.
                        this.set_sidebar_collapsed(true, cx);
                    }
                    return;
                }
                if this.confirm.is_none() && this.dispatch_global_shortcut(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .child(title_row)
                    .when_some(preview_bar, |this, bar| this.child(bar))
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
                                        Ok(deleted) => {
                                            this.selected_playset_id = None;
                                            let result = this.reload_playsets_sync().and_then(|_| {
                                                if deleted.active { this.sync_active_playset(cx) } else { Ok(()) }
                                            });
                                            this.toast = Some(match result {
                                                Ok(()) => ToastState {
                                                    message: pick(this.lang, "播放集已删除", "Playset deleted").to_string(),
                                                    tone: Tone::Green,
                                                },
                                                Err(error) => ToastState {
                                                    message: format!("{} {error}", pick(this.lang,
                                                        "播放集已删除，刷新或同步失败。", "Playset deleted. Refresh or sync failed.")),
                                                    tone: Tone::Red,
                                                },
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
                                Some(PendingConfirmAction::Launch(review, resume)) => {
                                    this.launch_checked(resume, Some(*review), cx);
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
            });
        gpui_kit::gpui::image_cache(self.image_cache.clone())
            .size_full()
            .child(root)
    }
}

