use super::prelude::*;
use super::theme_model::*;


impl AppView {
    /// Load the persisted themes the first time the custom editor is shown.
    pub(crate) fn ensure_theme_editor_loaded(&mut self, cx: &mut Context<Self>) {
        if self.settings.ui_appearance != "custom"
            || self.settings_fields.theme_loaded
            || self.settings_fields.theme_busy
        {
            return;
        }
        self.run_theme_task(cx, |repo| {
            let mut snapshot = theme_snapshot(&repo, None)?;
            if snapshot.selected.is_none() {
                if let Some(first) = snapshot.themes.first().map(|theme| theme.id.clone()) {
                    repo.select(Some(first.as_str()))
                        .map_err(|error| error.to_string())?;
                    snapshot.selected = Some(first);
                }
            }
            Ok(snapshot)
        });
    }

    pub(super) fn retry_theme_load(&mut self, cx: &mut Context<Self>) {
        self.settings_fields.theme_loaded = false;
        self.settings_fields.theme_error = None;
        self.ensure_theme_editor_loaded(cx);
    }

    /// Run one `ThemeRepo` operation off the UI thread, then publish the
    /// resulting list and selection.
    pub(super) fn run_theme_task<F>(&mut self, cx: &mut Context<Self>, task: F)
    where
        F: FnOnce(ThemeRepo) -> Result<ThemeSnapshot, String> + Send + 'static,
    {
        if self.settings_fields.theme_busy {
            return;
        }
        self.settings_fields.theme_busy = true;
        let cached_repo = self
            .app_data
            .as_ref()
            .map(|data| data.repos().themes.clone());
        let data_root = self.data_root.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let repo = match cached_repo {
                        Some(repo) => repo,
                        None => crate::store::Store::open(&data_root)
                            .map_err(|error| error.to_string())?
                            .repos()
                            .themes,
                    };
                    task(repo)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let (notice, applied) = {
                    let fields = &mut this.settings_fields;
                    fields.theme_busy = false;
                    match result {
                        Ok(snapshot) => {
                            fields.themes = snapshot.themes;
                            fields.selected_theme = snapshot.selected;
                            fields.theme_loaded = true;
                            fields.theme_error = None;
                            let draft = fields
                                .selected_theme
                                .as_deref()
                                .and_then(|id| {
                                    fields.themes.iter().find(|theme| theme.id == id)
                                })
                                .cloned();
                            fields.set_theme_draft(draft.clone());
                            (snapshot.notice, draft)
                        }
                        Err(error) => {
                            fields.theme_loaded = true;
                            fields.theme_error = Some(error.clone());
                            (Some((error, false)), None)
                        }
                    }
                };
                if let Some(theme) = applied {
                    palette::cancel_preview();
                    palette::set_custom(Some(theme_to_palette(&theme)));
                    palette::set_appearance(PaletteAppearance::Custom);
                }
                if let Some((message, success)) = notice {
                    if success {
                        this.notify_toast(message, Tone::Green, cx);
                    } else {
                        this.notify_toast(message, Tone::Red, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn save_theme_draft(&mut self, cx: &mut Context<Self>) {
        let Some(mut draft) = self.settings_fields.theme_draft.clone() else {
            return;
        };
        draft.name = draft.name.trim().to_string();
        if draft.name.is_empty() {
            self.notify_toast(
                pick(self.lang, "主题名称不能为空", "The theme needs a name"),
                Tone::Red,
                cx,
            );
            return;
        }
        for token in ThemeToken::ALL {
            if let Some(color) = parse_theme_color(token.color(&draft)) {
                token.set(&mut draft, format!("#{color:06x}"));
            }
        }
        draft.mode = {
            let background =
                parse_theme_color(ThemeToken::Background.color(&draft)).unwrap_or(0);
            if palette::luminance(opaque(background)) < 0.35 {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            }
        };
        let lang = self.lang;
        self.run_theme_task(cx, move |repo| {
            let saved = repo.upsert(&draft).map_err(|error| error.to_string())?;
            if !repo
                .select(Some(saved.id.as_str()))
                .map_err(|error| error.to_string())?
            {
                return Err(pick(lang, "主题选择失败", "Could not select the theme").to_string());
            }
            theme_snapshot(
                &repo,
                Some((
                    pick(lang, "主题已保存", "Theme saved").to_string(),
                    true,
                )),
            )
        });
    }

    pub(super) fn create_theme(&mut self, duplicate: bool, cx: &mut Context<Self>) {
        let lang = self.lang;
        let source = duplicate
            .then(|| self.settings_fields.theme_draft.clone())
            .flatten();
        let effective = palette::effective();
        let colors = source
            .as_ref()
            .map(|theme| theme.colors.clone())
            .unwrap_or_else(|| palette_theme_colors(&effective));
        let mode = source
            .as_ref()
            .map(|theme| theme.mode)
            .unwrap_or_else(|| theme_mode(&effective));
        let base_name = match (&source, duplicate) {
            (Some(theme), true) => format!(
                "{} {}",
                theme.name,
                pick(lang, "副本", "copy")
            ),
            _ => pick(lang, "自定义主题", "Custom theme").to_string(),
        };
        let name = unique_theme_name(&self.settings_fields.themes, &base_name);
        let theme = CustomTheme::new(&name, mode, colors);
        self.run_theme_task(cx, move |repo| {
            let saved = repo.upsert(&theme).map_err(|error| error.to_string())?;
            repo.select(Some(saved.id.as_str()))
                .map_err(|error| error.to_string())?;
            theme_snapshot(
                &repo,
                Some((
                    format!("{} {}", pick(lang, "已新建", "Created"), saved.name),
                    true,
                )),
            )
        });
    }

    pub(super) fn delete_theme(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.settings_fields.selected_theme.clone() else {
            return;
        };
        let lang = self.lang;
        self.run_theme_task(cx, move |repo| {
            repo.delete(&id).map_err(|error| error.to_string())?;
            let themes = repo.list().map_err(|error| error.to_string())?;
            match themes.first() {
                Some(theme) => {
                    repo.select(Some(theme.id.as_str()))
                        .map_err(|error| error.to_string())?;
                }
                None => repo.clear_selection().map_err(|error| error.to_string())?,
            }
            theme_snapshot(
                &repo,
                Some((
                    pick(lang, "主题已删除", "Theme deleted").to_string(),
                    true,
                )),
            )
        });
    }

    pub(super) fn select_theme(&mut self, id: String, cx: &mut Context<Self>) {
        let lang = self.lang;
        self.run_theme_task(cx, move |repo| {
            if !repo
                .select(Some(id.as_str()))
                .map_err(|error| error.to_string())?
            {
                return Err(pick(lang, "主题不可用", "Theme unavailable").to_string());
            }
            theme_snapshot(&repo, None)
        });
    }

    pub(super) fn undo_theme_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_fields.theme_draft = self.settings_fields.theme_saved.clone();
        self.settings_fields.theme_inputs_dirty = true;
        self.settings_fields.flush_theme_inputs(window, cx);
        palette::cancel_preview();
        self.settings_fields.theme_preview_active = false;
        cx.notify();
    }

    /// Short horizontal fade between the in-page settings categories.
    ///
    /// The tab bar keeps its own focus and keyboard handling; only the content
    /// below it moves. Reversing mid-flight seeds the next run from the painted
    /// opacity and offset, and the shared resolution drops the movement for
    /// reduced motion or snaps when motion is off.
    pub(super) fn settings_section_motion(
        &self,
        content: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.settings_fields.section_generation == 0 {
            return content;
        }
        let resolution = motion::resolution(
            &self.settings.ui_motion,
            self.prefs.reduced_motion || cx.reduce_motion(),
        );
        let resolved = MotionSpec::preset(MotionPreset::Quick)
            .easing(Easing::EaseInOut)
            .resolve(resolution);
        let from = self.settings_fields.section_from.clamp(0.0, 1.0);
        let start_offset = if resolution == MotionResolution::Animate {
            self.settings_fields.section_offset
        } else {
            0.0
        };
        let painted = self.settings_fields.section_painted.clone();
        page_motion(
            div().w_full().child(content),
            ("settings-section", self.settings_fields.section_generation),
            resolved,
            move |content, resolved, raw| {
                let progress = resolved.progress(raw);
                let opacity = from + (1.0 - from) * progress;
                painted.set(opacity);
                content
                    .relative()
                    .left(px(start_offset * (1.0 - progress)))
                    .opacity(opacity)
            },
        )
    }
}
