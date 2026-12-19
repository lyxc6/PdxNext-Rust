use super::prelude::*;
use super::model::*;
use super::helpers::*;

impl AppView {
    /// The motion resolution for the crash page: the persisted interface
    /// motion setting together with the platform reduced-motion flag.
    pub(super) fn motion_resolution(&self, cx: &Context<Self>) -> motion::MotionResolution {
        motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        )
    }

    /// Open or close one detail section.
    ///
    /// The fade itself runs in [`Self::crash_fold`]. Closing keeps the content
    /// mounted for the resolved duration and then removes it; every toggle
    /// bumps the epoch so a pending close timer becomes stale and a new
    /// animation interrupts the old one from the value on screen.
    pub(super) fn toggle_crash_section(&mut self, section: CrashSection, cx: &mut Context<Self>) {
        let index = section.index();
        let resolution = self.motion_resolution(cx);
        let fold = &mut self.crash_page.folds[index];
        fold.epoch = fold.epoch.wrapping_add(1);
        if fold.open {
            fold.open = false;
            let total = fold_spec().resolve(resolution).total();
            fold.closing = !total.is_zero();
            let epoch = fold.epoch;
            cx.notify();
            if total.is_zero() {
                return;
            }
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(total).await;
                let _ = this.update(cx, |this, cx| {
                    let fold = &mut this.crash_page.folds[index];
                    if fold.epoch == epoch && fold.closing {
                        fold.closing = false;
                        cx.notify();
                    }
                });
            })
            .detach();
        } else {
            fold.open = true;
            fold.closing = false;
            cx.notify();
        }
    }

    /// One collapsible section: an official button header plus an animated
    /// body that only exists while it is open or fading out.
    pub(super) fn crash_fold(
        &self,
        section: CrashSection,
        count: usize,
        trailing: Option<AnyElement>,
        cx: &mut Context<Self>,
        body: impl FnOnce(&Self, &mut Context<Self>) -> AnyElement,
    ) -> AnyElement {
        let index = section.index();
        let fold = &self.crash_page.folds[index];
        let open = fold.open;
        let closing = fold.closing;
        let epoch = fold.epoch;
        let title = section.title(self.lang);
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                Button::new(("crash-section", index))
                    .ghost()
                    .compact()
                    .tab_stop(true)
                    .text_size(px(theme::typography().section_size()))
                    .icon(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .label(format!("{title} · {count}"))
                    .aria_expanded(open)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.toggle_crash_section(section, cx)),
                    ),
            )
            .when_some(trailing, |row, trailing| row.child(trailing));
        let mut container = div().flex().flex_col().w_full().child(header);
        if open || closing {
            let content = div().w_full().child(body(self, cx));
            // The first advance only seeds the slot with the open state, so it
            // renders at the end value without a fade on page entry.
            let resolution = self.motion_resolution(cx);
            let name = section.motion_name();
            let run = {
                let mut guard = fold.slot.borrow_mut();
                let slot = guard.get_or_insert_with(|| MotionSlot::new(name));
                let target = if closing { 0.0 } else { 1.0 };
                let first = slot.epoch() == 0;
                let run = slot.advance(MotionSlot::key(name, epoch), target);
                (run, first)
            };
            let (run, first) = run;
            let resolution = if first {
                motion::MotionResolution::Snap
            } else {
                resolution
            };
            // Reduced motion keeps the fade only: no slide and no height
            // reveal (UI-SPEC §1.5).
            let full = resolution == motion::MotionResolution::Animate;
            let offset = if full { 6.0 } else { 0.0 };
            container = container.child(run.animate(
                fold_spec(),
                resolution,
                content.into_any_element(),
                move |element, value| {
                    let reveal = if full { value } else { 1.0 };
                    div()
                        .w_full()
                        .relative()
                        .top(px(offset * (1.0 - value)))
                        .opacity(value)
                        .child(motion::MotionReveal::new(
                            ("crash-reveal", index),
                            reveal,
                            element,
                        ))
                        .into_any_element()
                },
            ));
        }
        container.into_any_element()
    }

    pub(in crate::ui::pages) fn render_crash_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang;
        let game = self.active_game();
        let head = page_heading(
            "",
            pick(lang, "诊断", "Diagnostics"),
            pick(
                lang,
                "崩溃包与当前日志，按证据定位疑似 Mod。",
                "Crash bundles and live logs, with mods located from the evidence.",
            ),
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .when(game.is_some(), |head| {
                    head.child(action_button(
                        "crash-refresh",
                        pick(lang, "刷新记录", "Refresh records"),
                        ButtonKind::Secondary,
                        cx.listener(|this, _, _, cx| this.refresh_crash(cx)),
                    ))
                }),
        );
        let body = if game.is_none() {
            self.no_game_empty(cx)
        } else if self.crash_page.scanning {
            loading_state(pick(lang, "正在查找崩溃记录…", "Finding crash records…"))
                .into_any_element()
        } else if let Some(error) = &self.crash_page.error {
            error_state(
                pick(lang, "无法读取崩溃记录", "Could not read crash records"),
                error.clone(),
                Some(action_button(
                    "crash-retry",
                    pick(lang, "重试", "Retry"),
                    ButtonKind::Primary,
                    cx.listener(|this, _, _, cx| this.refresh_crash(cx)),
                )),
            )
            .into_any_element()
        } else if self.crash_page.records.is_empty() {
            empty_state(
                "◌",
                pick(lang, "没有崩溃记录", "No crash records"),
                pick(
                    lang,
                    "游戏还没有写出崩溃包或日志。游戏崩溃后再次打开此页面即可看到记录。",
                    "The game has not written a crash bundle or logs yet. Reopen this page after the game crashes.",
                ),
                None,
            )
            .into_any_element()
        } else {
            self.crash_body(cx)
        };
        self.page_shell(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_3()
                .child(head)
                .child(self.crash_tabs(cx))
                .child(body)
                .into_any_element(),
        )
    }

    /// Compact record list on the left, the selected record on the right.
    pub(super) fn crash_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let list_width = LIST_WIDTH * theme::typography().scale();
        let list = div()
            .flex()
            .flex_col()
            .gap_2()
            .min_w_0()
            .when(!self.narrow, |list| list.w(px(list_width)).flex_shrink_0())
            .child(subheading(pick(self.lang, "记录", "Records")))
            .child(self.crash_record_list(cx));
        div()
            .w_full()
            .flex()
            .gap_3()
            .when(self.narrow, |body| body.flex_col())
            .when(!self.narrow, |body| body.flex_row())
            .child(list)
            .child(self.crash_record_detail(cx))
            .into_any_element()
    }

    /// Column widths for the log table, or `None` when the window is too
    /// narrow to keep a readable log column.
    ///
    /// The width the table can use is the window minus the sidebar, the page
    /// margin, and (in the two-column layout) the record column and its gap.
    /// Column widths grow with the interface scale, so a larger font never
    /// squeezes the log line away.
    pub(super) fn crash_table_columns(&self) -> Option<CrashColumns> {
        let scale = theme::typography().scale();
        let viewport = if self.crash_page.viewport_width > 0.0 {
            self.crash_page.viewport_width
        } else if self.narrow {
            // The shell has not reported the width yet and this is a narrow
            // window, so the five-column table cannot fit; stack instead of
            // guessing a width that would clip the right-hand columns.
            return None;
        } else {
            // The shell has not reported the window size yet; assume the
            // reference window so the first frame still lays out sensibly.
            1280.0
        };
        // The shell collapses the sidebar to 56 DIP and expands it to 200 DIP;
        // the crash page is a management page, so it is expanded unless the
        // user collapsed it.
        let sidebar = if self.sidebar_collapsed { 56.0 } else { 200.0 };
        let page = viewport - sidebar - PAGE_MARGIN * 2.0;
        let detail = if self.narrow {
            page
        } else {
            page - LIST_WIDTH * scale - COLUMN_GAP
        };
        if detail <= 0.0 {
            return None;
        }
        // Every cell is at least `MIN_CELL_WIDTH` wide, so at a small scale the
        // clamped widths, not the scaled ones, decide the log column.
        let kind = (100.0 * scale).max(MIN_CELL_WIDTH);
        let location = (200.0 * scale).max(MIN_CELL_WIDTH);
        let mods = (130.0 * scale).max(MIN_CELL_WIDTH);
        let actions = (100.0 * scale).max(MIN_CELL_WIDTH);
        let content = detail - (kind + location + mods + actions + ROW_PADDING);
        if content < MIN_LOG_COLUMN * scale {
            return None;
        }
        Some(CrashColumns {
            kind,
            location,
            content,
            mods,
            actions,
        })
    }
}
