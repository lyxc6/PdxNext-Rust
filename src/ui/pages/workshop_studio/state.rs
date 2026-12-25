//! Mod Studio and local draft editing.

use std::path::PathBuf;

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;

use crate::contracts::*;
use crate::ui::motion::{MotionSlot};
use crate::ui::shell::AppView;
use super::actions_edit::normalize_visibility_choice;
use super::actions_edit::studio_input;
use crate::ui::theme;

/// The draft list follows the shared density: one list line height per row.
pub(super) fn studio_row_height() -> f32 {
    theme::typography().line_height()
}

/// Compact control height from the shared typography.
pub(super) fn studio_control_height() -> f32 {
    theme::typography().control_height()
}

/// Detail panel tab for the selected draft.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StudioDetailTab {
    #[default]
    Basic,
    Media,
    Publish,
}

impl StudioDetailTab {
    pub(crate) const ALL: [Self; 3] = [Self::Basic, Self::Media, Self::Publish];

    pub(crate) fn index(self) -> usize {
        match self {
            Self::Basic => 0,
            Self::Media => 1,
            Self::Publish => 2,
        }
    }

    pub(crate) fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or(Self::Basic)
    }
}

/// Filter for the left draft list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StudioDraftFilter {
    #[default]
    All,
    Unpublished,
    Bound,
}

impl StudioDraftFilter {
    pub(crate) const ALL: [Self; 3] = [Self::All, Self::Unpublished, Self::Bound];

    pub(crate) fn index(self) -> usize {
        match self {
            Self::All => 0,
            Self::Unpublished => 1,
            Self::Bound => 2,
        }
    }

    pub(crate) fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or(Self::All)
    }
}

/// Ephemeral page state that does not need to live in the global shell.
pub(crate) struct StudioUi {
    pub(crate) studio_drafts: Vec<ModDraft>,
    pub(crate) studio_game_id: Option<String>,
    pub(crate) studio_selected: Option<String>,
    pub(crate) studio_dirty: bool,
    pub(crate) detail_tab: StudioDetailTab,
    pub(crate) draft_filter: StudioDraftFilter,
    pub(crate) create_dialog_open: bool,
    pub(crate) create_advanced_open: bool,
    pub(crate) desc_preview_open: bool,
    pub(crate) populating: bool,
    pub(crate) studio_error: Option<String>,
    pub(crate) studio_preview: Option<PublishPreview>,
    pub(crate) studio_package_path: Option<PathBuf>,
    /// The upload touches the signed-in Steam account, so the page asks for a
    /// confirmation before the request leaves the machine.
    pub(crate) studio_publish_pending: bool,
    pub(crate) studio_publishing: bool,
    pub(crate) studio_publish_task: Option<Task<()>>,
    pub(crate) studio_published_id: Option<String>,
    pub(crate) paradox_settings: crate::mod_studio::paradox_publish::ParadoxPublishSettings,
    pub(crate) paradox_preview:
        Option<crate::mod_studio::paradox_publish::ParadoxPublishPreflight>,
    pub(crate) paradox_publish_pending: bool,
    pub(crate) paradox_publishing: bool,
    pub(crate) paradox_publish_task: Option<Task<()>>,
    pub(crate) paradox_progress: Option<crate::mod_studio::paradox_publish::ParadoxPublishProgress>,
    pub(crate) paradox_outcome:
        Option<crate::mod_studio::paradox_publish::ParadoxPublishOutcome>,
    pub(crate) studio_attachments: Option<Vec<PathBuf>>,
    pub(crate) studio_ownership: Option<crate::mod_studio::WorkshopOwnership>,
    pub(crate) studio_ownership_checking: bool,
    pub(crate) studio_ownership_task: Option<Task<()>>,
    pub(crate) studio_recoveries: Vec<crate::mod_studio::ProjectRecovery>,
    pub(crate) studio_missing_snapshots: Vec<crate::mod_studio::MissingSnapshot>,
    pub(crate) studio_own_items: Vec<crate::mod_studio::DownloadCandidate>,
    pub(crate) studio_recovery_error: Option<String>,
    pub(crate) studio_recovery_busy: bool,
    pub(crate) studio_recovery_task: Option<Task<()>>,
    pub(crate) studio_restore_pending: Option<String>,
    pub(crate) studio_restore_can_retry: bool,
    pub(crate) studio_restore_last_project: Option<String>,
    pub(crate) studio_restore_task_state: Option<String>,
    pub(crate) studio_restore_select_target: Option<PathBuf>,
    pub(crate) studio_recovery_loaded: bool,
    pub(crate) studio_visibility: String,
    pub(crate) new_folder_input: Entity<InputState>,
    pub(crate) new_name_input: Entity<InputState>,
    pub(crate) draft_search_input: Entity<InputState>,
    pub(crate) custom_tag_input: Entity<InputState>,
    /// The user edited the folder field, so the name no longer drives it.
    pub(crate) new_folder_edited: bool,
    /// Guards the programmatic folder update from looking like a user edit.
    pub(crate) syncing_folder: bool,
    pub(crate) name_input: Entity<InputState>,
    pub(crate) version_input: Entity<InputState>,
    pub(crate) supported_input: Entity<InputState>,
    pub(crate) tags_input: Entity<InputState>,
    pub(crate) description_input: Entity<TextareaState>,
    pub(crate) youtube_input: Entity<InputState>,
    pub(crate) changelog_input: Entity<TextareaState>,
    pub(crate) dependency_input: Entity<InputState>,
    pub(crate) dlc_dependency_input: Entity<InputState>,
    pub(crate) screenshot_input: Entity<InputState>,
    pub(crate) paradox_mod_id_input: Entity<InputState>,
    pub(crate) workshop_id_input: Entity<InputState>,
    #[allow(dead_code)]
    pub(crate) draft_scroll: UniformListScrollHandle,
    pub(super) feedback_motion: MotionSlot,
    pub(super) feedback_motion_key: u64,
    pub(super) feedback_visible: bool,
}

impl StudioUi {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<AppView>) -> Self {
        let studio_ui = Self {
            studio_drafts: Vec::new(),
            studio_game_id: None,
            studio_selected: None,
            studio_dirty: false,
            detail_tab: StudioDetailTab::Basic,
            draft_filter: StudioDraftFilter::All,
            create_dialog_open: false,
            create_advanced_open: false,
            desc_preview_open: false,
            populating: false,
            studio_error: None,
            studio_preview: None,
            studio_package_path: None,
            studio_publish_pending: false,
            studio_publishing: false,
            studio_publish_task: None,
            studio_published_id: None,
            paradox_settings: Default::default(),
            paradox_preview: None,
            paradox_publish_pending: false,
            paradox_publishing: false,
            paradox_publish_task: None,
            paradox_progress: None,
            paradox_outcome: None,
            studio_attachments: None,
            studio_ownership: None,
            studio_ownership_checking: false,
            studio_ownership_task: None,
            studio_recoveries: Vec::new(),
            studio_missing_snapshots: Vec::new(),
            studio_own_items: Vec::new(),
            studio_recovery_error: None,
            studio_recovery_busy: false,
            studio_recovery_task: None,
            studio_restore_pending: None,
            studio_restore_can_retry: false,
            studio_restore_last_project: None,
            studio_restore_task_state: None,
            studio_restore_select_target: None,
            studio_recovery_loaded: false,
            studio_visibility: "public".to_string(),
            new_folder_input: studio_input(window, cx, "my_mod", ""),
            new_name_input: studio_input(window, cx, "", ""),
            draft_search_input: studio_input(window, cx, "搜索草稿", ""),
            custom_tag_input: studio_input(window, cx, "", ""),
            new_folder_edited: false,
            syncing_folder: false,
            name_input: studio_input(window, cx, "", ""),
            version_input: studio_input(window, cx, "1.0.0", "0.1.0"),
            supported_input: studio_input(window, cx, "1.21.*", ""),
            tags_input: studio_input(window, cx, "", ""),
            description_input: cx.new(|cx| TextareaState::new(window, cx)),
            youtube_input: studio_input(window, cx, "https://www.youtube.com/…", ""),
            changelog_input: cx.new(|cx| TextareaState::new(window, cx)),
            dependency_input: studio_input(window, cx, "Mod ID", ""),
            dlc_dependency_input: studio_input(window, cx, "DLC 名称", ""),
            screenshot_input: studio_input(window, cx, "截图文件名，用逗号分隔", ""),
            paradox_mod_id_input: studio_input(window, cx, "已有 Mod ID", ""),
            workshop_id_input: studio_input(window, cx, "", ""),
            draft_scroll: UniformListScrollHandle::new(),
            feedback_motion: MotionSlot::new("studio-feedback"),
            feedback_motion_key: 0,
            feedback_visible: false,
        };
        for input in [
            studio_ui.name_input.clone(),
            studio_ui.version_input.clone(),
            studio_ui.supported_input.clone(),
            studio_ui.tags_input.clone(),
            studio_ui.youtube_input.clone(),
            studio_ui.dependency_input.clone(),
            studio_ui.dlc_dependency_input.clone(),
            studio_ui.screenshot_input.clone(),
            studio_ui.paradox_mod_id_input.clone(),
            studio_ui.workshop_id_input.clone(),
        ] {
            cx.subscribe_in(&input, window, |this, _, event, _, cx| {
                this.studio_input_changed(event, cx)
            })
            .detach();
        }
        cx.subscribe_in(
            &studio_ui.description_input,
            window,
            |this, _, event, _, cx| {
                this.studio_input_changed(event, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &studio_ui.changelog_input,
            window,
            |this, _, event, _, cx| {
                this.studio_input_changed(event, cx);
            },
        )
        .detach();
        cx.subscribe_in(&studio_ui.new_folder_input, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) && !this.studio_ui.syncing_folder {
                this.studio_ui.new_folder_edited = true;
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(
            &studio_ui.new_name_input,
            window,
            |this, _, event, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.sync_new_folder_from_name(window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &studio_ui.draft_search_input,
            window,
            |_this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &studio_ui.custom_tag_input,
            window,
            |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.add_custom_studio_tag(window, cx);
                }
            },
        )
        .detach();
        studio_ui
    }

    pub(super) fn populate_from_draft(
        &mut self,
        draft: &ModDraft,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) {
        self.populating = true;
        self.set_input(&self.name_input, &draft.name, window, cx);
        self.set_input(&self.version_input, &draft.version, window, cx);
        self.set_input(&self.supported_input, &draft.supported_version, window, cx);
        let tags = draft.tags.join(", ");
        self.set_input(&self.tags_input, &tags, window, cx);
        self.set_input(&self.custom_tag_input, "", window, cx);
        self.description_input.update(cx, |state, cx| {
            state.set_value(draft.description.clone(), window, cx);
        });
        self.set_input(&self.youtube_input, &draft.youtube_url, window, cx);
        let workshop_id = draft.workshop_id.clone().unwrap_or_default();
        self.set_input(&self.workshop_id_input, &workshop_id, window, cx);
        let paradox = crate::mod_studio::paradox_publish::ParadoxPublishSettings::load(&draft.path)
            .unwrap_or_default();
        let changelog = paradox.changelog.clone();
        self.changelog_input.update(cx, |state, cx| {
            state.set_value(changelog, window, cx);
        });
        self.paradox_settings = paradox;
        self.set_input(&self.screenshot_input, "", window, cx);
        let mod_id = self.paradox_settings.mod_id.clone().unwrap_or_default();
        self.set_input(&self.paradox_mod_id_input, &mod_id, window, cx);
        self.paradox_preview = None;
        self.paradox_publish_pending = false;
        self.paradox_publishing = false;
        self.paradox_publish_task = None;
        self.paradox_progress = None;
        self.paradox_outcome = None;
        self.studio_visibility = normalize_visibility_choice(&draft.visibility).to_string();
        self.studio_dirty = false;
        self.populating = false;
    }

    fn set_input(
        &self,
        input: &Entity<InputState>,
        value: &str,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) {
        let value = value.to_string();
        input.update(cx, move |state, cx| state.set_value(value, window, cx));
    }
}

