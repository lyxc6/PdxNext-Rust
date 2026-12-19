use super::super::*;
use super::state::*;
use crate::workshop::online;
impl AppView {
    pub(super) fn load_workshop_filters(&mut self, app_id: u32, cx: &mut Context<Self>) {
        let epoch = {
            let ui = &mut self.workshop_ui;
            ui.filter_epoch = ui.filter_epoch.wrapping_add(1);
            ui.filter_loading = true;
            ui.filter_error = None;
            ui.filter_epoch
        };
        let Some(game_id) = self.active_game().map(|game| game.id) else {
            return;
        };
        let cache = self.data_root.join("workshop-cache");
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { online::filter_catalog(app_id, &cache, REQUEST_TIMEOUT) })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.workshop_ui.filter_epoch != epoch
                    || !this.is_current_workshop(&game_id, app_id)
                {
                    return;
                }
                this.workshop_ui.filter_loading = false;
                match result {
                    Ok(catalog) => this.workshop_ui.filter_groups = Some(catalog.value),
                    Err(error) => this.workshop_ui.filter_error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
