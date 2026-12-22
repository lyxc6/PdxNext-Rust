use super::super::*;
use super::state::*;
use super::service::requires_steam_host;
use std::sync::atomic::Ordering;
impl AppView {
    pub(super) fn workshop_subscription(&mut self, subscribe: Option<bool>, cx: &mut Context<Self>) {
        if !requires_steam_host(subscribe) {
            self.refresh_workshop_status_from_cache(cx);
            return;
        }
        let Some(change) = subscribe else {
            return;
        };
        let Some((game, app_id)) = self.workshop_game() else {
            return;
        };
        let (id, tracked_item) = {
            let ui = &mut self.workshop_ui;
            let Some(detail) = ui.detail.as_mut() else {
                return;
            };
            let Ok(id) = detail.item.id.parse::<u64>() else {
                return;
            };
            let operation = AccountOperation::from_intent(subscribe);
            if ui.account_ops.contains_key(&(app_id, id)) {
                return;
            }
            ui.account_ops.insert((app_id, id), operation);
            detail.account_error = None;
            let item = detail
                .online
                .as_ref()
                .map(|o| o.value.item.clone())
                .unwrap_or_else(|| detail.item.clone());
            (id, item)
        };
        let epoch = self.workshop_ui.detail_epoch.load(Ordering::Relaxed);
        let game_id = game.id.clone();
        self.execute_workshop_subscription_change(
            app_id,
            id,
            change,
            move |this, result, cx| {
                this.workshop_ui.account_ops.remove(&(app_id, id));
                if !this.is_current_workshop(&game_id, app_id) {
                    return;
                }
                match &result {
                    Ok(state) => {
                        this.workshop_ui.account_states.insert((app_id, id), *state);
                    }
                    Err(_) => {
                        this.workshop_ui.account_states.remove(&(app_id, id));
                    }
                }
                let current_epoch = this.workshop_ui.detail_epoch.load(Ordering::Relaxed);
                let detail_id = id.to_string();
                if let Some(detail) = this
                    .workshop_ui
                    .detail
                    .as_mut()
                    .filter(|detail| current_epoch == epoch || detail.item.id == detail_id)
                {
                    match &result {
                        Ok(state) => detail.account = Some(*state),
                        Err(error) => {
                            detail.account = None;
                            detail.account_error = Some(error.to_string());
                        }
                    }
                }
                if subscribe.is_some() {
                    if let Ok(state) = &result {
                        if change {
                            this.track_workshop_download(
                                game_id.clone(),
                                &tracked_item,
                                *state,
                                None,
                                cx,
                            );
                        } else {
                            this.untrack_workshop_download(app_id, id);
                        }
                        this.start_load_active(cx);
                        let page = this
                            .workshop_ui
                            .request
                            .as_ref()
                            .map_or(1, |request| request.page);
                        this.load_workshop_page(page, false, true, cx);
                    }
                }
                cx.notify();
            },
            cx,
        );
        cx.notify();
    }

    /// Reuse the last confirmed Steam readback without starting Steamworks.
    ///
    /// Browsing, opening details and retrying stay on the public web cache.
    /// Only an explicit subscribe or unsubscribe starts the host.
    pub(super) fn refresh_workshop_status_from_cache(&mut self, cx: &mut Context<Self>) {
        let Some((_, app_id)) = self.workshop_game() else {
            return;
        };
        let Some(id) = self
            .workshop_ui
            .detail
            .as_ref()
            .and_then(|detail| detail.item.id.parse::<u64>().ok())
        else {
            return;
        };
        let state = self
            .workshop_ui
            .account_states
            .get(&(app_id, id))
            .copied();
        if let Some(detail) = self.workshop_ui.detail.as_mut() {
            detail.account = state;
            detail.account_error = None;
        }
        cx.notify();
    }
}
