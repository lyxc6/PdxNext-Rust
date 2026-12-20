use super::prelude::*;
use super::helpers::*;

impl AppView {
    /// Cache inventory with an aligned size column.
    pub(super) fn render_storage(
        &self,
        diag: &crate::diagnostics::SystemDiagnostics,
        lang: Lang,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = &self.diagnostics_view;
        let row_height = theme::typography().line_height();
        // The shared table_header only takes fixed widths, and this table lets
        // the path column flex, so the header mirrors the row columns here.
        let mut rows = div()
            .w_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .py_1()
                    .border_b_1()
                    .border_color(gpui::rgb(theme::BORDER()))
                    .child(
                        styled_text(pick(lang, "缓存", "Cache"), TextKind::Tiny, theme::MUTED(), true)
                            .w(px(if narrow { 80.0 } else { 104.0 }))
                            .flex_shrink_0(),
                    )
                    .child(
                        styled_text(pick(lang, "路径", "Path"), TextKind::Tiny, theme::MUTED(), true)
                            .flex_1()
                            .min_w_0(),
                    )
                    .when(!narrow, |this| {
                        this.child(
                            styled_text(
                                pick(lang, "文件", "Files"),
                                TextKind::Tiny,
                                theme::MUTED(),
                                true,
                            )
                            .w(px(76.0)),
                        )
                    })
                    .child(
                        styled_text(pick(lang, "大小", "Size"), TextKind::Tiny, theme::MUTED(), true)
                            .w(px(if narrow { 56.0 } else { 68.0 })),
                    ),
            );
        for (index, cache) in diag.caches.iter().enumerate() {
            let clearable = CLEARABLE_CACHES.contains(&cache.name.as_str());
            let pending = ui.pending_clear.as_deref() == Some(cache.name.as_str());
            let busy = ui.cache_busy.as_deref() == Some(cache.name.as_str());
            let mut actions = div().flex().flex_row().items_center().gap_2();
            if !pending && clearable && cache.exists {
                actions = actions.child(action_button(
                    ("diagnostics-cache-clear", index),
                    if busy {
                        pick(lang, "清理中…", "Clearing…")
                    } else {
                        pick(lang, "清理", "Clear")
                    },
                    ButtonKind::Ghost,
                    cx.listener({
                        let name = cache.name.clone();
                        move |this, _, _, cx| {
                            if this.diagnostics_view.cache_busy.is_some() {
                                return;
                            }
                            this.diagnostics_view.pending_clear = Some(name.clone());
                            cx.notify();
                        }
                    }),
                ));
            }
            let (size_value, size_unit) = format_size_parts(cache.size_bytes);
            let path: AnyElement = if cache.exists {
                let shown = cache.path.display().to_string();
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(
                        page_mono(shown.clone(), TextKind::Tiny, theme::MUTED(), false)
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .whitespace_nowrap(),
                    )
                    .child(
                        Clipboard::new(("diagnostics-copy-cache-path", index))
                            .value(shown)
                            .tooltip(pick(lang, "复制缓存路径", "Copy cache path"))
                            .accessibility_label(pick(lang, "复制缓存路径", "Copy cache path"))
                            .xsmall(),
                    )
                    .into_any_element()
            } else {
                styled_text(
                    pick(lang, "目录不存在", "Directory absent"),
                    TextKind::Tiny,
                    theme::MUTED(),
                    false,
                )
                .into_any_element()
            };
            rows = rows.child(
                div()
                    .id(("diagnostic-cache", index))
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .py_1()
                    .min_h(px(row_height))
                    .border_b_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .when(pending, |this| this.bg(gpui::rgb(theme::SURFACE_HI())))
                    .child(
                        styled_text(
                            cache_display_name(&cache.name, lang),
                            TextKind::Small,
                            theme::TEXT(),
                            false,
                        )
                        .w(px(if narrow { 80.0 } else { 104.0 }))
                        .flex_shrink_0(),
                    )
                    .child(path)
                    .when(!narrow, |this| {
                        this.child(
                            page_mono(
                                format!(
                                    "{} {}",
                                    cache.file_count,
                                    pick(lang, "文件", "files")
                                ),
                                TextKind::Tiny,
                                theme::MUTED(),
                                false,
                            )
                            .w(px(76.0))
                            .text_right(),
                        )
                    })
                    .child(
                        page_mono(size_value, TextKind::Small, theme::TEXT(), false)
                            .w(px(if narrow { 56.0 } else { 68.0 }))
                            .text_right(),
                    )
                    .child(
                        page_mono(size_unit, TextKind::Tiny, theme::MUTED(), false).w(px(32.0)),
                    )
                    .child(actions),
            );
            if pending {
                rows = rows.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap_2()
                        .pb_1()
                        .child(styled_text(
                            format!(
                                "{} {}。",
                                pick(lang, "将永久删除", "Permanently delete"),
                                cache_display_name(&cache.name, lang)
                            ),
                            TextKind::Tiny,
                            theme::GOLD(),
                            false,
                        )
                        .flex_1()
                        .min_w_0())
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .flex_shrink_0()
                                .child(action_button(
                                    ("diagnostics-cache-confirm", index),
                                    pick(lang, "确认清理", "Confirm clear"),
                                    ButtonKind::Danger,
                                    cx.listener({
                                        let name = cache.name.clone();
                                        move |this, _, _, cx| {
                                            this.confirm_clear_cache(name.clone(), cx)
                                        }
                                    }),
                                ))
                                .child(action_button(
                                    ("diagnostics-cache-cancel", index),
                                    pick(lang, "取消", "Cancel"),
                                    ButtonKind::Ghost,
                                    cx.listener(|this, _, _, cx| {
                                        this.diagnostics_view.pending_clear = None;
                                        cx.notify();
                                    }),
                                )),
                        ),
                );
            }
        }
        // The image cache keeps its metadata in the unified index while the
        // files stay on disk; show the indexed totals next to the directories.
        if let Some(image) = ui.image_cache {
            let (size_value, size_unit) = format_size_parts(image.bytes);
            rows = rows.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .py_1()
                    .min_h(px(row_height))
                    .border_b_1()
                    .border_color(gpui::rgb(theme::BORDER_SOFT()))
                    .child(
                        styled_text(
                            pick(lang, "图片缓存", "Image cache"),
                            TextKind::Small,
                            theme::TEXT(),
                            false,
                        )
                        .w(px(if narrow { 80.0 } else { 104.0 }))
                        .flex_shrink_0(),
                    )
                    .child(
                        page_mono(
                            pick(lang, "SQLite 索引 + 磁盘文件", "SQLite index + files"),
                            TextKind::Tiny,
                            theme::MUTED(),
                            false,
                        )
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis()
                        .whitespace_nowrap(),
                    )
                    .when(!narrow, |this| {
                        this.child(
                            page_mono(
                                format!("{} {}", image.entries, pick(lang, "条目", "entries")),
                                TextKind::Tiny,
                                theme::MUTED(),
                                false,
                            )
                            .w(px(76.0))
                            .text_right(),
                        )
                    })
                    .child(
                        page_mono(size_value, TextKind::Small, theme::TEXT(), false)
                            .w(px(if narrow { 56.0 } else { 68.0 }))
                            .text_right(),
                    )
                    .child(page_mono(size_unit, TextKind::Tiny, theme::MUTED(), false).w(px(32.0))),
            );
        }
        if diag.caches.is_empty() {
            rows = rows.child(
                div()
                    .py_2()
                    .child(muted(pick(
                        lang,
                        "没有可显示的缓存目录",
                        "No cache directories to display",
                    ))),
            );
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(section_head(
                pick(lang, "存储与缓存", "Storage & caches"),
                Some(
                    page_mono(
                        diag.data_root.display().to_string(),
                        TextKind::Tiny,
                        theme::MUTED(),
                        false,
                    )
                    .into_any_element(),
                ),
            ))
            .child(rows)
            .into_any_element()
    }
}
