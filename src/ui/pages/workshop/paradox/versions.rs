use super::*;

const VERSIONS_PER_PAGE: usize = 15;

#[derive(Default)]
pub(super) struct Versions {
    pub(super) selected: Option<catalog::Version>,
    pub(super) open: bool,
    rows: Option<catalog::Snapshot<Vec<catalog::Version>>>,
    loading: bool,
    error: bool,
    show_changelog: bool,
    expanded: Option<String>,
    page: usize,
    downloading: bool,
    download_result: Option<Result<PathBuf, String>>,
}

impl Versions {
    pub(super) fn visible_changes<'a>(&'a self, item: &'a catalog::Item) -> impl Iterator<Item = &'a catalog::Change> {
        item.changelog.iter()
            .filter(|change| self.selected.as_ref().is_none_or(|version| version.id == change.platform_version))
            .take(if self.show_changelog { usize::MAX } else { 3 })
    }

    pub(super) fn expanded_change<'a>(&self, item: &'a catalog::Item) -> Option<&'a catalog::Change> {
        let expanded = self.expanded.as_ref()?;
        item.changelog.iter().find(|change| change.platform_version == *expanded)
    }
}

impl AppView {
    pub(super) fn paradox_versions_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.workshop_ui.paradox.versions;
        let label = if state.open {
            pick(self.lang, "返回详情", "Back to details")
        } else {
            pick(self.lang, "所有版本", "All versions")
        };
        kit_button("paradox-versions", ButtonKind::Secondary)
            .tab_stop(true)
            .label(label)
            .on_click(cx.listener(|this, _, _, cx| {
                let ui = &mut this.workshop_ui.paradox;
                ui.detail_scroll.set_offset(point(px(0.0), px(0.0)));
                let state = &mut ui.versions;
                state.open = !state.open;
                if state.open && state.rows.is_none() {
                    this.load_paradox_versions(cx);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    fn save_paradox_version(&mut self, version: catalog::Version, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        let ui = &mut self.workshop_ui.paradox;
        let Some(item) = &ui.detail else { return };
        if ui.versions.downloading {
            return;
        }
        ui.versions.downloading = true;
        ui.versions.download_result = None;
        let epoch = ui.detail_epoch;
        let id = item.id.clone();
        let root = self.data_root.clone();
        let filename = format!("ParadoxMod-{id}-{}.zip", version.id);
        let chooser = cx.prompt_for_new_path(&root, Some(&filename));
        cx.spawn(async move |view, cx| {
            let result = match chooser.await {
                Ok(Ok(Some(path))) => Some(
                    cx.background_executor()
                        .spawn(async move {
                            catalog::download_source_archive(&root, &game.id, &id, &version, &path)
                                .map(|()| path)
                                .map_err(|error| error.to_string())
                        })
                        .await,
                ),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(error)) => Some(Err(error.to_string())),
            };
            let _ = view.update(cx, |this, cx| {
                let ui = &mut this.workshop_ui.paradox;
                if ui.detail_epoch != epoch {
                    return;
                }
                ui.versions.downloading = false;
                ui.versions.download_result = result;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn load_paradox_versions(&mut self, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        let ui = &mut self.workshop_ui.paradox;
        let Some(item) = &ui.detail else { return };
        if ui.versions.loading {
            return;
        }
        ui.versions.loading = true;
        ui.versions.error = false;
        let epoch = ui.detail_epoch;
        let id = item.id.clone();
        let root = self.data_root.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { catalog::versions(&root, &game.id, &id) })
                .await;
            let _ = view.update(cx, |this, cx| {
                let ui = &mut this.workshop_ui.paradox;
                if ui.detail_epoch != epoch {
                    return;
                }
                ui.versions.loading = false;
                match result {
                    Ok(rows) => ui.versions.rows = Some(rows),
                    Err(_) => ui.versions.error = true,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_paradox_versions(
        &self,
        item: &catalog::Item,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let Versions {
            open,
            loading,
            error,
            rows,
            selected,
            expanded,
            page,
            downloading,
            download_result,
            ..
        } = &self.workshop_ui.paradox.versions;
        if !open {
            return None;
        }
        let lang = self.lang;
        let translating = self.workshop_ui.paradox.translation.busy();
        let detail_loading = self.workshop_ui.paradox.detail_loading;
        let menu_view = cx.entity().downgrade();
        let mut section = card().child(paradox_section(pick(lang, "所有版本", "All versions")));
        if *downloading {
            section = section.child(muted(pick(
                lang,
                "正在下载所选版本…",
                "Downloading the selected version…",
            )));
        }
        match download_result {
            Some(Ok(path)) => {
                let path = path.clone();
                section = section.child(
                    kit_button("paradox-version-reveal", ButtonKind::Secondary)
                        .tab_stop(true)
                        .label(pick(
                            lang,
                            "下载完成，显示文件",
                            "Download complete. Show file",
                        ))
                        .on_click(move |_, _, cx| cx.reveal_path(&path)),
                );
            }
            Some(Err(error)) => section = section.child(muted(error.clone())),
            None => {}
        }
        if *loading {
            section = section.child(muted(pick(lang, "正在读取版本…", "Loading versions…")));
        }
        if *error {
            section = section
                .child(muted(pick(lang, "版本读取失败", "Versions unavailable")))
                .child(
                    kit_button("paradox-versions-retry", ButtonKind::Secondary)
                        .tab_stop(true)
                        .label(pick(lang, "重试", "Retry"))
                        .on_click(cx.listener(|this, _, _, cx| this.load_paradox_versions(cx))),
                );
        }
        let Some(rows) = rows else {
            return Some(section);
        };
        if rows.offline {
            section = section.child(muted(cache_caption(rows.fetched_ms, lang)));
        }
        if rows.value.is_empty() {
            section = section.child(muted(pick(lang, "暂无版本记录", "No version history")));
        }
        let pages = rows.value.len().div_ceil(VERSIONS_PER_PAGE).max(1);
        let page = (*page).min(pages - 1);
        if pages > 1 {
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(self.paradox_version_page_button(page.checked_sub(1), false, cx))
                    .child(muted(format!("{} / {pages}", page + 1)))
                    .child(self.paradox_version_page_button(
                        (page + 1 < pages).then_some(page + 1),
                        true,
                        cx,
                    )),
            );
        }
        let can_download_zip = self
            .active_game()
            .is_some_and(|game| game.id == "cities_skylines_2");
        for version in rows
            .value
            .iter()
            .skip(page * VERSIONS_PER_PAGE)
            .take(VERSIONS_PER_PAGE)
        {
            let title = if version.version.is_empty() {
                &version.id
            } else {
                &version.version
            };
            let chosen = selected
                .as_ref()
                .map_or(&item.platform_version, |row| &row.id)
                == &version.id;
            let change = item
                .changelog
                .iter()
                .find(|change| change.platform_version == version.id);
            let is_expanded = expanded.as_ref() == Some(&version.id);
            let change_id = version.id.clone();
            let archive = version.clone();
            let next = (rows.value.first().map(|row| &row.id) != Some(&version.id))
                .then(|| version.clone());
            let url = paradox_mod_url(item, Some(&version.id));
            let row_url = url.clone();
            let row_view = menu_view.clone();
            section = section.child(
                div()
                    .id(SharedString::from(format!(
                        "paradox-version-row-{}",
                        version.id
                    )))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .py_2()
                    .border_t_1()
                    .border_color(rgb(theme::BORDER_SOFT()))
                    .context_menu(move |menu, window, cx| {
                        let translate = translation::paradox_translate_item(
                            row_view.clone(),
                            lang,
                            translating,
                            detail_loading,
                        );
                        let menu = with_selection(menu, window, cx, lang);
                        let menu = web_items(
                            menu,
                            &row_url,
                            pick(lang, "在官网查看该版本", "Open this version on Paradox Mods"),
                            pick(lang, "复制版本链接", "Copy version link"),
                        );
                        append_translate(menu, translate)
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .child(styled_text(
                                title.clone(),
                                TextKind::Body,
                                theme::TEXT(),
                                true,
                            ))
                            .child(muted(
                                version
                                    .created
                                    .get(..16)
                                    .unwrap_or(&version.created)
                                    .replace('T', " "),
                            ))
                            .when(version.size > 0, |row| {
                                row.child(muted(format_size(version.size)))
                            })
                            .when(chosen, |row| {
                                row.child(muted(pick(lang, "正在查看", "Viewing")))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                kit_button(
                                    SharedString::from(format!(
                                        "paradox-view-version-{}",
                                        version.id
                                    )),
                                    ButtonKind::Secondary,
                                )
                                .tab_stop(true)
                                .disabled(chosen)
                                .label(pick(lang, "查看版本", "View version"))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if let Some(base) = this.workshop_ui.paradox.detail.clone()
                                        {
                                            this.open_paradox_detail_version(
                                                base,
                                                next.clone(),
                                                cx,
                                            );
                                        }
                                    },
                                )),
                            )
                            .when(change.is_some(), |row| {
                                row.child(
                                    kit_button(
                                        SharedString::from(format!(
                                            "paradox-version-notes-{}",
                                            version.id
                                        )),
                                        ButtonKind::Ghost,
                                    )
                                    .tab_stop(true)
                                    .label(if is_expanded {
                                        pick(lang, "收起更新日志", "Hide release notes")
                                    } else {
                                        pick(lang, "查看更新日志", "View release notes")
                                    })
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            let state = &mut this.workshop_ui.paradox.versions;
                                            state.expanded =
                                                (!is_expanded).then(|| change_id.clone());
                                            cx.notify();
                                        },
                                    )),
                                )
                            })
                            .when(can_download_zip && version.size > 0, |row| {
                                row.child(
                                    kit_button(
                                        SharedString::from(format!(
                                            "paradox-version-download-{}",
                                            version.id
                                        )),
                                        ButtonKind::Secondary,
                                    )
                                    .tab_stop(true)
                                    .disabled(*downloading)
                                    .label(pick(lang, "下载 ZIP", "Download ZIP"))
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.save_paradox_version(archive.clone(), cx)
                                        },
                                    )),
                                )
                            })
                            .child(
                                kit_button(
                                    SharedString::from(format!(
                                        "paradox-version-web-{}",
                                        version.id
                                    )),
                                    ButtonKind::Ghost,
                                )
                                .tab_stop(true)
                                .label(pick(lang, "在官网查看", "Open on Paradox Mods"))
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                            ),
                    )
                    .children(
                        change
                            .filter(|_| is_expanded)
                            .map(|change| div().flex().flex_col().gap_2()
                                .child(self.paradox_change_text("paradox-version-change", item, change, cx))
                                .children(self.paradox_markdown_translation(&change.description))),
                    ),
            );
        }
        Some(section)
    }

    fn paradox_version_page_button(
        &self,
        page: Option<usize>,
        next: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, label) = if next {
            ("paradox-version-next", pick(self.lang, "下一页", "Next"))
        } else {
            (
                "paradox-version-previous",
                pick(self.lang, "上一页", "Previous"),
            )
        };
        kit_button(id, ButtonKind::Ghost)
            .tab_stop(true)
            .disabled(page.is_none())
            .label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(page) = page else {
                    return;
                };
                let ui = &mut this.workshop_ui.paradox;
                ui.versions.page = page;
                ui.versions.expanded = None;
                ui.detail_scroll.set_offset(point(px(0.0), px(0.0)));
                cx.notify();
            }))
            .into_any_element()
    }

    pub(super) fn render_paradox_changelog(
        &self,
        item: &catalog::Item,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let ui = &self.workshop_ui.paradox;
        if ui.detail_loading || ui.detail_error {
            return None;
        }
        let lang = self.lang;
        let show = ui.versions.show_changelog;
        let selected = ui.versions.selected.as_ref();
        let mut changes = ui.versions.visible_changes(item).peekable();
        let mut section = card().child(paradox_section(pick(lang, "更新日志", "Changelog")));
        if changes.peek().is_none() {
            section = section.child(muted(pick(lang, "暂无更新日志", "No release notes")));
        }
        section = section.children(changes.map(|change| {
            div()
                .id(SharedString::from(format!(
                    "paradox-change-row-{}",
                    change.platform_version
                )))
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(styled_text(
                    change.version.clone(),
                    TextKind::Body,
                    theme::TEXT(),
                    true,
                ))
                .child(muted(change.released.clone()))
                .child(self.paradox_change_text("paradox-detail-change", item, change, cx))
                .children(self.paradox_markdown_translation(&change.description))
        }));
        if selected.is_none() && item.changelog.len() > 3 {
            section = section.child(
                kit_button("paradox-changelog-toggle", ButtonKind::Ghost)
                    .tab_stop(true)
                    .label(if show {
                        pick(lang, "收起", "Show less")
                    } else {
                        pick(lang, "显示全部", "Show all")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.workshop_ui.paradox.versions.show_changelog ^= true;
                        cx.notify();
                    })),
            );
        }
        Some(section)
    }

    pub(super) fn render_paradox_links(
        &self,
        item: &catalog::Item,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if item.external_links.is_empty() {
            return None;
        }
        let lang = self.lang;
        let ui = &self.workshop_ui.paradox;
        let translating = ui.translation.busy();
        let loading = ui.detail_loading;
        Some(
            card()
                .child(paradox_section(pick(lang, "项目链接", "Project links")))
                .child(div().flex().flex_wrap().gap_2().children(
                    item.external_links.iter().enumerate().map(|(index, link)| {
                        let url = link.url.clone();
                        let menu_url = url.clone();
                        let view = cx.entity().downgrade();
                        let label = if link.name.is_empty() {
                            link.kind.clone()
                        } else {
                            link.name.clone()
                        };
                        let button = kit_button(("paradox-project-link", index), ButtonKind::Ghost)
                            .tab_stop(true)
                            .label(if label.is_empty() {
                                pick(lang, "打开链接", "Open link").to_owned()
                            } else {
                                label
                            })
                            .on_click(move |_, _, cx| cx.open_url(&url));
                        div().id(("paradox-project-link-menu", index)).child(button)
                            .context_menu(move |menu, _, _| {
                                let menu = web_items(menu, &menu_url, pick(lang, "打开链接", "Open link"), pick(lang, "复制链接", "Copy link"));
                                append_translate(menu, translation::paradox_translate_item(view.clone(), lang, translating, loading))
                            })
                    }),
                )),
        )
    }

    fn paradox_change_text(
        &self,
        scope: &str,
        item: &catalog::Item,
        change: &catalog::Change,
        cx: &Context<Self>,
    ) -> MarkdownMenu {
        let id = SharedString::from(format!("{scope}-{}", change.platform_version));
        let text = TextView::markdown(id.clone(), change.description.clone())
            .markdown_raw_html(true)
            .selectable(true)
            .image_source(|_| gpui::ImageSource::Custom(std::sync::Arc::new(|_, _| None)));
        self.paradox_markdown_menu(
            SharedString::from(format!("{id}-menu")).into(),
            text,
            paradox_mod_url(item, Some(&change.platform_version)),
            !change.platform_version.is_empty(),
            cx,
        )
    }
}

pub(super) fn format_size(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.2} MiB", bytes as f64 / 1_048_576.0)
    } else {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    }
}
