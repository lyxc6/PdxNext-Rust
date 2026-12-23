use super::super::AppView;
use super::super::prelude::*;

impl AppView {

    pub(crate) fn refresh_playsets(&mut self, cx: &mut Context<Self>) {
        let game = match self.active_game() {
            Some(game) => game,
            None => {
                self.playsets.clear();
                self.selected_playset_id = None;
                self.playset_page.paradox_names.clear();
                return;
            }
        };
        let epoch = self.epoch;
        let game_id = game.id.clone();
        let service = crate::playsets::PlaySetService::new(&self.data_root);
        let data_root = self.data_root.clone();
        cx.spawn(async move |this, cx| {
            let (result, names) = cx
                .background_executor()
                .spawn(async move {
                    // Import the official launcher playsets once, then read the
                    // local store: every selector shares this one data source.
                    let _ = service.import_official_once(&game);
                    let mut names = crate::mods::cached_paradox_names(&game);
                    names.extend(crate::paradox_mods::catalog::cached_names(&data_root, &game.id));
                    (service.list_for_game(&game.id), names)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch || this.active_game().is_none_or(|game| game.id != game_id) {
                    return;
                }
                this.home_playset_pending = false;
                this.home_playset_name = None;
                this.playset_page.paradox_names = names;
                match result {
                    Ok(playsets) => {
                        this.playsets = playsets;
                        this.playsets_error = None;
                        let selected_valid = this
                            .selected_playset_id
                            .as_ref()
                            .is_some_and(|id| this.playsets.iter().any(|playset| &playset.id == id));
                        if !selected_valid {
                            this.selected_playset_id = this
                                .playsets
                                .iter()
                                .find(|playset| playset.active)
                                .or_else(|| this.playsets.first())
                                .map(|playset| playset.id.clone());
                        }
                        cx.notify();
                    }
                    Err(error) => {
                        this.playsets_error = Some(error.to_string());
                        this.toast = Some(ToastState {
                            message: error.to_string(),
                            tone: Tone::Red,
                        });
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }


    pub(crate) fn reload_playsets_sync(&mut self) -> AppResult<()> {
        let game = self
            .active_game()
            .ok_or_else(|| AppError::new(ErrorKind::NotFound, "当前没有活动游戏"))?;
        let service = crate::playsets::PlaySetService::new(&self.data_root);
        let _ = service.import_official_once(&game);
        self.playsets = service.list_for_game(&game.id)?;
        self.playsets_error = None;
        let selected_valid = self
            .selected_playset_id
            .as_ref()
            .is_some_and(|id| self.playsets.iter().any(|playset| &playset.id == id));
        if !selected_valid {
            self.selected_playset_id = self
                .playsets
                .iter()
                .find(|playset| playset.active)
                .or_else(|| self.playsets.first())
                .map(|playset| playset.id.clone());
        }
        Ok(())
    }


    pub(crate) fn sync_active_playset(&mut self, cx: &mut Context<Self>) -> AppResult<()> {
        let Some(game) = self.active_game() else {
            return Ok(());
        };
        let service = crate::playsets::PlaySetService::new(&self.data_root);
        if service.get_active_for_game(&game.id)?.is_some() {
            service.sync_active(&game, &self.mods)?;
            self.start_load_active(cx);
        }
        Ok(())
    }
}
