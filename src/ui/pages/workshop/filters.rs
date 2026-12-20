use super::super::*;
use super::state::*;
use crate::workshop::catalog;

impl AppView {
    /// The filter catalog is built from live-verified Steam data at compile
    /// time. It works offline, never starts a request, and never waits for the
    /// network to decide which rows a game can filter by.
    pub(super) fn load_workshop_filters(&mut self, app_id: u32, cx: &mut Context<Self>) {
        let lang = self.lang;
        let ui = &mut self.workshop_ui;
        ui.filter_epoch = ui.filter_epoch.wrapping_add(1);
        ui.filter_loading = false;
        ui.filter_error = None;
        catalog::retain_valid_selection_for(app_id, &mut ui.selected_tags, &mut ui.days);
        ui.required_app_ids.retain(|id| {
            catalog::filter_groups(app_id, false)
                .iter()
                .flat_map(|group| &group.options)
                .any(|option| option.app_id == Some(*id))
        });
        ui.filter_groups = Some(catalog::filter_groups(app_id, lang == Lang::Zh));
        ui.filter_draft = catalog::FilterDraft::from_committed(
            &ui.selected_tags,
            &ui.required_app_ids,
            ui.days,
        );
        cx.notify();
    }

    /// Commit the pending draft exactly once, reset to page one, close the
    /// panel, and force the real request even when the selection was unchanged.
    pub(super) fn apply_workshop_filters(
        &mut self,
        panel_open: bool,
        cx: &mut Context<Self>,
    ) {
        let draft = self.workshop_ui.filter_draft.clone();
        let ui = &mut self.workshop_ui;
        ui.selected_tags = draft.tags;
        ui.required_app_ids = draft.required_app_ids;
        ui.days = draft.days;
        ui.filters_open = panel_open;
        cx.notify();
        self.load_workshop_page(1, false, true, cx);
    }
}
