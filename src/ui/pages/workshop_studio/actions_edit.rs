use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::WindowExt as _;
use gpui_kit::*;
use crate::contracts::*;
use crate::mod_studio;
use crate::ui::shell::AppView;
use super::super::*;
pub(super) fn studio_input(
    window: &mut Window,
    cx: &mut Context<AppView>,
    placeholder: &'static str,
    default_value: &'static str,
) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(default_value)
            .clean_on_escape()
    })
}

pub(super) fn normalize_visibility_choice(value: &str) -> &'static str {
    match value.trim().to_ascii_lowercase().as_str() {
        "" | "public" | "0" => "public",
        "friends" | "friend" | "1" => "friends",
        "private" | "2" => "private",
        "unlisted" | "3" => "unlisted",
        _ => "public",
    }
}

pub(super) fn visibility_label(value: &str, lang: Lang) -> &'static str {
    match (normalize_visibility_choice(value), lang) {
        ("public", Lang::Zh) => "公开",
        ("public", Lang::En) => "Public",
        ("friends", Lang::Zh) => "好友",
        ("friends", Lang::En) => "Friends",
        ("private", Lang::Zh) => "私密",
        ("private", Lang::En) => "Private",
        ("unlisted", Lang::Zh) => "不公开列出",
        ("unlisted", Lang::En) => "Unlisted",
        _ => "Public",
    }
}

pub(super) fn split_tags(value: &str) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for part in value.split([',', '，', ';', '；', '\n', '\r']) {
        let tag = part.trim();
        if tag.is_empty() {
            continue;
        }
        if !tags
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(tag))
        {
            tags.push(tag.to_string());
        }
    }
    tags
}

impl AppView {
    pub(super) fn studio_input_changed(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change) && !self.studio_ui.populating {
            self.studio_ui.studio_dirty = true;
            self.invalidate_studio_preview(cx);
        }
    }

    /// Keep the ASCII folder in step with the Unicode display name until the
    /// user edits the folder directly.
    pub(super) fn sync_new_folder_from_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.studio_ui.new_folder_edited {
            return;
        }
        let name = self
            .studio_ui
            .new_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let slug = mod_studio::folder_slug(&name);
        self.studio_ui.syncing_folder = true;
        self.studio_ui
            .new_folder_input
            .update(cx, |state, cx| state.set_value(slug, window, cx));
        self.studio_ui.syncing_folder = false;
    }

    pub(super) fn invalidate_studio_preview(&mut self, cx: &mut Context<Self>) {
        self.studio_ui.studio_preview = None;
        self.studio_ui.studio_package_path = None;
        // An upload confirmation staged for older field values must not
        // survive an edit.
        self.studio_ui.studio_publish_pending = false;
        self.studio_ui.paradox_publish_pending = false;
        self.studio_ui.paradox_preview = None;
        cx.notify();
    }

    pub(super) fn reload_studio_drafts_for(&mut self, game: &GameInstallation) {
        let game_changed = self.studio_ui.studio_game_id.as_deref() != Some(game.id.as_str());
        if game_changed {
            self.studio_ui.studio_selected = None;
            self.studio_ui.studio_preview = None;
            self.studio_ui.studio_package_path = None;
            self.studio_ui.studio_visibility = "public".to_string();
        }
        self.studio_ui.studio_game_id = Some(game.id.clone());
        match mod_studio::list_drafts(game) {
            Ok(drafts) => {
                if self
                    .studio_ui
                    .studio_selected
                    .as_ref()
                    .is_some_and(|folder| !drafts.iter().any(|draft| &draft.folder_name == folder))
                {
                    self.studio_ui.studio_selected = None;
                    self.studio_ui.studio_preview = None;
                    self.studio_ui.studio_package_path = None;
                    self.studio_ui.studio_published_id = None;
                }
                self.studio_ui.studio_drafts = drafts;
                self.studio_ui.studio_error = None;
            }
            Err(error) => {
                self.studio_ui.studio_drafts.clear();
                self.studio_ui.studio_selected = None;
                self.studio_ui.studio_preview = None;
                self.studio_ui.studio_error = Some(error.to_string());
            }
        }
    }

    pub(super) fn select_studio_draft_by_folder(
        &mut self,
        folder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self
            .studio_ui
            .studio_drafts
            .iter()
            .find(|draft| draft.folder_name == folder)
            .cloned()
        else {
            return;
        };
        self.studio_ui.studio_selected = Some(draft.folder_name.clone());
        self.studio_ui.populate_from_draft(&draft, window, cx);
        self.studio_ui.studio_preview = None;
        self.studio_ui.studio_package_path = None;
        self.studio_ui.studio_published_id = draft.workshop_id.clone();
        self.studio_ui.studio_publish_pending = false;
        self.studio_ui.paradox_publish_pending = false;
        self.studio_ui.paradox_preview = None;
        self.studio_ui.paradox_publishing = false;
        self.studio_ui.paradox_publish_task = None;
        self.studio_ui.paradox_progress = None;
        self.studio_ui.paradox_outcome = None;
        self.studio_ui.studio_error = None;
        self.studio_ui.studio_attachments = Some(draft.attachments.clone());
        self.studio_ui.studio_ownership = None;
        self.studio_ui.studio_ownership_checking = false;
        self.studio_ui.studio_ownership_task = None;
        cx.notify();
    }

    pub(super) fn studio_candidate(&self, cx: &mut Context<Self>) -> Result<ModDraft, String> {
        let selected = self.studio_ui.studio_selected.as_deref().ok_or_else(|| {
            pick(self.lang, "请先选择草稿。", "Select a draft first.").to_string()
        })?;
        let mut draft = self
            .studio_ui
            .studio_drafts
            .iter()
            .find(|draft| draft.folder_name == selected)
            .cloned()
            .ok_or_else(|| {
                pick(
                    self.lang,
                    "草稿不在当前列表中。",
                    "The draft is no longer in the list.",
                )
                .to_string()
            })?;
        draft.name = self
            .studio_ui
            .name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if draft.name.is_empty() {
            return Err(pick(self.lang, "Mod 名称不能为空。", "Mod name is required.").to_string());
        }
        draft.version = self
            .studio_ui
            .version_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        draft.supported_version = self
            .studio_ui
            .supported_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let tags = self.studio_ui.tags_input.read(cx).value();
        draft.tags = split_tags(tags.as_ref());
        draft.description = self
            .studio_ui
            .description_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        draft.youtube_url = self
            .studio_ui
            .youtube_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        draft.visibility =
            normalize_visibility_choice(&self.studio_ui.studio_visibility).to_string();
        if let Some(attachments) = self.studio_ui.studio_attachments.clone() {
            draft.attachments = attachments;
        }
        Ok(draft)
    }

    pub(super) fn studio_fail(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        let message = message.into();
        self.studio_ui.studio_error = Some(message.clone());
        self.notify_toast(message, Tone::Red, cx);
    }

    pub(super) fn studio_ok(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.studio_ui.studio_error = None;
        self.notify_toast(message, Tone::Green, cx);
    }

    pub(super) fn create_studio_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        let mut folder_name = self
            .studio_ui
            .new_folder_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let name = self
            .studio_ui
            .new_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if name.is_empty() {
            self.studio_fail(
                pick(
                    self.lang,
                    "请填写 Mod 名称。",
                    "Enter a mod name.",
                ),
                cx,
            );
            return;
        }
        if folder_name.is_empty() {
            folder_name = mod_studio::folder_slug(&name);
            let slug = folder_name.clone();
            self.studio_ui.syncing_folder = true;
            self.studio_ui
                .new_folder_input
                .update(cx, |state, cx| state.set_value(slug, window, cx));
            self.studio_ui.syncing_folder = false;
        }
        let request = mod_studio::CreateModDraftRequest::new(folder_name, name);
        match mod_studio::create_draft(&game, &request) {
            Ok(created) => {
                self.studio_ui.new_folder_edited = false;
                self.studio_ui.create_dialog_open = false;
                self.studio_ui.create_advanced_open = false;
                window.close_dialog(cx);
                self.studio_ui
                    .new_folder_input
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.studio_ui
                    .new_name_input
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.reload_studio_drafts_for(&game);
                self.select_studio_draft_by_folder(&created.folder_name, window, cx);
                self.studio_ok(
                    format!(
                        "{} {}",
                        pick(self.lang, "草稿已创建：", "Draft created:"),
                        created.folder_name
                    ),
                    cx,
                );
            }
            Err(error) => self.studio_fail(error.to_string(), cx),
        }
    }

    pub(super) fn filtered_studio_drafts(&self, cx: &App) -> Vec<ModDraft> {
        let query = self
            .studio_ui
            .draft_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let filter = self.studio_ui.draft_filter;
        self.studio_ui
            .studio_drafts
            .iter()
            .filter(|draft| {
                let bound = draft
                    .workshop_id
                    .as_deref()
                    .is_some_and(|id| !id.trim().is_empty());
                let matches_filter = match filter {
                    super::state::StudioDraftFilter::All => true,
                    super::state::StudioDraftFilter::Unpublished => !bound,
                    super::state::StudioDraftFilter::Bound => bound,
                };
                if !matches_filter {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                draft.name.to_ascii_lowercase().contains(&query)
                    || draft.folder_name.to_ascii_lowercase().contains(&query)
                    || draft
                        .workshop_id
                        .as_deref()
                        .is_some_and(|id| id.to_ascii_lowercase().contains(&query))
            })
            .cloned()
            .collect()
    }

    pub(super) fn toggle_studio_tag(&mut self, tag: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut tags = split_tags(self.studio_ui.tags_input.read(cx).value().as_ref());
        mod_studio::toggle_tag(&mut tags, tag);
        let value = tags.join(", ");
        self.studio_ui.populating = true;
        self.studio_ui
            .tags_input
            .update(cx, |state, cx| state.set_value(value, window, cx));
        self.studio_ui.populating = false;
        self.studio_ui.studio_dirty = true;
        self.invalidate_studio_preview(cx);
    }

    pub(super) fn add_custom_studio_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self
            .studio_ui
            .custom_tag_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if raw.is_empty() {
            return;
        }
        let game_id = self.studio_ui.studio_game_id.as_deref().unwrap_or("");
        let app_id = self.active_game().and_then(|game| game.app_id);
        let mut tags = split_tags(self.studio_ui.tags_input.read(cx).value().as_ref());
        for part in split_tags(&raw) {
            let canonical = mod_studio::resolve_tag_value(game_id, app_id, &part);
            if !canonical.is_empty()
                && !tags
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(&canonical))
            {
                tags.push(canonical);
            }
        }
        let value = tags.join(", ");
        self.studio_ui.populating = true;
        self.studio_ui
            .tags_input
            .update(cx, |state, cx| state.set_value(value, window, cx));
        self.studio_ui
            .custom_tag_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.studio_ui.populating = false;
        self.studio_ui.studio_dirty = true;
        self.invalidate_studio_preview(cx);
    }

    pub(super) fn open_studio_draft_path(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let target = path.to_string_lossy().to_string();
        if let Err(error) = super::actions_publish::open_external_target(&target) {
            self.studio_fail(error.to_string(), cx);
        }
    }

    pub(super) fn open_studio_workshop_in_launcher(
        &mut self,
        game_id: &str,
        workshop_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = workshop_id.trim();
        if id.is_empty() {
            return;
        }
        let Some(app_id) = crate::steam::known_app_id(game_id) else {
            self.studio_fail(
                pick(
                    self.lang,
                    "无法确定该游戏的 Steam App ID，请在浏览器或 Steam 中查看。",
                    "Could not resolve the Steam App ID for this game. Open it in a browser or Steam instead.",
                )
                .to_string(),
                cx,
            );
            return;
        };
        self.open_workshop_item_direct(
            game_id,
            app_id,
            id,
            crate::contracts::Route::ModStudio,
            window,
            cx,
        );
    }

    pub(super) fn open_studio_workshop_url(&mut self, workshop_id: &str, cx: &mut Context<Self>) {
        let id = workshop_id.trim();
        if id.is_empty() {
            return;
        }
        let url = format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}");
        if let Err(error) = super::actions_publish::open_external_target(&url) {
            self.studio_fail(error.to_string(), cx);
        }
    }

    pub(super) fn open_studio_workshop_in_steam(
        &mut self,
        workshop_id: &str,
        cx: &mut Context<Self>,
    ) {
        let id = workshop_id.trim();
        if id.is_empty() {
            return;
        }
        let url = format!("steam://url/CommunityFilePage/{id}");
        if let Err(error) = super::actions_publish::open_external_target(&url) {
            self.studio_fail(error.to_string(), cx);
        }
    }

    pub(super) fn pick_studio_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(pick(self.lang, "选择 Mod 媒体文件", "Choose mod media files").into()),
        };
        let receiver = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |view, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let _ = cx.update(|_window, app| {
                let _ = view.update(app, |this, cx| {
                    let mut attachments = this
                        .studio_ui
                        .studio_attachments
                        .clone()
                        .or_else(|| {
                            this.studio_ui
                                .studio_selected
                                .as_ref()
                                .and_then(|folder| {
                                    this.studio_ui
                                        .studio_drafts
                                        .iter()
                                        .find(|draft| &draft.folder_name == folder)
                                        .map(|draft| draft.attachments.clone())
                                })
                        })
                        .unwrap_or_default();
                    for path in paths {
                        if !attachments.contains(&path) {
                            attachments.push(path);
                        }
                    }
                    this.studio_ui.studio_attachments = Some(attachments);
                    this.studio_ui.studio_dirty = true;
                    this.invalidate_studio_preview(cx);
                });
            });
        })
        .detach();
    }

    pub(super) fn remove_studio_media(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(attachments) = self.studio_ui.studio_attachments.as_mut() {
            if index < attachments.len() {
                attachments.remove(index);
                self.studio_ui.studio_dirty = true;
                self.invalidate_studio_preview(cx);
            }
        }
    }

    pub(super) fn pick_studio_cover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        let Some(folder) = self.studio_ui.studio_selected.clone() else {
            self.studio_fail(pick(self.lang, "请先选择草稿。", "Select a draft first."), cx);
            return;
        };
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(pick(self.lang, "选择主封面图片", "Choose the main cover image").into()),
        };
        let receiver = cx.prompt_for_paths(options);
        let lang = self.lang;
        cx.spawn_in(window, async move |view, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(source) = paths.into_iter().next() else {
                return;
            };
            let worker_game = game.clone();
            let worker_folder = folder.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let draft = mod_studio::load_draft(&worker_game, &worker_folder)?;
                    mod_studio::replace_draft_cover(&worker_game, &draft, &source)
                })
                .await;
            let _ = cx.update(|_window, app| {
                let _ = view.update(app, |this, cx| match result {
                    Ok(updated) => {
                        if let Some(game) = this.active_game() {
                            this.reload_studio_drafts_for(&game);
                        }
                        this.studio_ui.studio_published_id = updated.workshop_id.clone();
                        this.studio_ui.studio_preview = None;
                        this.studio_ui.studio_error = None;
                        this.notify_toast(
                            pick(lang, "主封面已替换并回读。", "Main cover replaced and reloaded."),
                            Tone::Green,
                            cx,
                        );
                        cx.notify();
                    }
                    Err(error) => this.studio_fail(error.to_string(), cx),
                });
            });
        })
        .detach();
    }

    pub(super) fn save_studio_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(game) = self.active_game() else {
            return;
        };
        let candidate = match self.studio_candidate(cx) {
            Ok(value) => value,
            Err(message) => {
                self.studio_fail(message, cx);
                return;
            }
        };
        let paradox_settings = {
            let mut settings = self.studio_ui.paradox_settings.clone();
            let mod_id = self
                .studio_ui
                .paradox_mod_id_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            settings.mod_id = (!mod_id.is_empty()).then_some(mod_id);
            settings.changelog = self
                .studio_ui
                .changelog_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            settings
        };
        match mod_studio::save_draft(&game, &candidate) {
            Ok(saved) => {
                if let Err(error) = paradox_settings.save(&saved.path) {
                    self.studio_fail(error.to_string(), cx);
                    return;
                }
                self.reload_studio_drafts_for(&game);
                self.select_studio_draft_by_folder(&saved.folder_name, window, cx);
                self.studio_ok(
                    pick(self.lang, "草稿已保存并回读。", "Draft saved and reloaded."),
                    cx,
                );
            }
            Err(error) => self.studio_fail(error.to_string(), cx),
        }
    }
}
