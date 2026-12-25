//! Steam collection import actions and background preview loading.

use super::super::*;
use crate::workshop::collection::{
    import_preview, load_preview, CollectionImportResult, CollectionPreview,
};
use gpui_kit::component::input::InputState;
use gpui_kit::component::WindowExt as _;

pub(super) struct CollectionImportUi {
    pub(super) input: Entity<InputState>,
    pub(super) name: Entity<InputState>,
    pub(super) loading: bool,
    pub(super) importing: bool,
    pub(super) preview: Option<CollectionPreview>,
    pub(super) error: Option<String>,
    pub(super) result: Option<CollectionImportResult>,
    pub(super) epoch: u64,
    pub(super) target_game_id: Option<String>,
}

impl CollectionImportUi {
    pub(super) fn new(input: Entity<InputState>, name: Entity<InputState>) -> Self {
        Self {
            input,
            name,
            loading: false,
            importing: false,
            preview: None,
            error: None,
            result: None,
            epoch: 0,
            target_game_id: None,
        }
    }

}

impl AppView {
    pub(super) fn workshop_collection_reset(&mut self) {
        let ui = &mut self.workshop_ui.collection;
        ui.epoch = ui.epoch.wrapping_add(1);
        ui.loading = false;
        ui.importing = false;
        ui.preview = None;
        ui.error = None;
        ui.result = None;
        ui.target_game_id = None;
    }

    pub(super) fn collection_target_game(&self) -> Option<(GameInstallation, u32)> {
        let (game, app_id) = self.workshop_game()?;
        let target = self.workshop_ui.collection.target_game_id.as_deref();
        if target.is_some_and(|target| target != game.id) {
            return None;
        }
        Some((game, app_id))
    }

    pub(super) fn workshop_collection_load(&mut self, cx: &mut Context<Self>) {
        let Some((game, app_id)) = self.collection_target_game() else {
            return;
        };
        if self.workshop_ui.collection.loading || self.workshop_ui.collection.importing {
            return;
        }
        let input = self
            .workshop_ui
            .collection
            .input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if let Err(error) = crate::workshop::collection::parse_collection_input(&input) {
            self.workshop_ui.collection.error = Some(error.to_string());
            cx.notify();
            return;
        }
        let epoch = {
            let ui = &mut self.workshop_ui.collection;
            ui.epoch = ui.epoch.wrapping_add(1);
            ui.loading = true;
            ui.error = None;
            ui.preview = None;
            ui.result = None;
            ui.epoch
        };
        let cache = self.data_root.join("workshop-cache");
        let game_id = game.id.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { load_preview(app_id, &input, &game, &cache) })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.workshop_ui.collection.epoch != epoch
                    || this
                        .collection_target_game()
                        .is_none_or(|(current, current_app)| {
                            current.id != game_id || current_app != app_id
                        })
                {
                    return;
                }
                let ui = &mut this.workshop_ui.collection;
                ui.loading = false;
                match result {
                    Ok(preview) => {
                        ui.error = None;
                        ui.preview = Some(preview);
                    }
                    Err(error) => ui.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn workshop_collection_import(&mut self, cx: &mut Context<Self>) {
        let Some((game, app_id)) = self.collection_target_game() else {
            return;
        };
        let Some(preview) = self.workshop_ui.collection.preview.clone() else {
            return;
        };
        if self.workshop_ui.collection.importing || preview.app_id != app_id {
            return;
        }
        let name = self
            .workshop_ui
            .collection
            .name
            .read(cx)
            .value()
            .trim()
            .to_string();
        let epoch = {
            let ui = &mut self.workshop_ui.collection;
            ui.epoch = ui.epoch.wrapping_add(1);
            ui.importing = true;
            ui.error = None;
            ui.epoch
        };
        let data_root = self.data_root.clone();
        let game_id = game.id.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let service = crate::playsets::PlaySetService::new(&data_root);
                    import_preview(&service, &game, &preview, &name)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.workshop_ui.collection.epoch != epoch
                    || this
                        .collection_target_game()
                        .is_none_or(|(current, current_app)| {
                            current.id != game_id || current_app != app_id
                        })
                {
                    return;
                }
                let ui = &mut this.workshop_ui.collection;
                ui.importing = false;
                match result {
                    Ok(imported) => {
                        let message = if imported.missing.is_empty() {
                            format!(
                                "{}「{}」，{} {}",
                                pick(this.lang, "已导入播放集", "Imported playset"),
                                imported.playset.name,
                                imported.playset.mods.len(),
                                pick(this.lang, "项本地 Mod", "local mods")
                            )
                        } else {
                            format!(
                                "{}「{}」，{} {}，{} {}",
                                pick(this.lang, "已导入播放集", "Imported playset"),
                                imported.playset.name,
                                imported.playset.mods.len(),
                                pick(this.lang, "项本地 Mod", "local mods"),
                                imported.missing.len(),
                                pick(this.lang, "项目前未安装", "are not installed")
                            )
                        };
                        ui.result = Some(imported);
                        this.playsets.clear();
                        this.refresh_playsets(cx);
                        this.notify_toast(message, Tone::Green, cx);
                    }
                    Err(error) => ui.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn workshop_collection_open_playsets(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.close_dialog(cx);
        self.goto(Route::Playsets, window, cx);
    }
}

