use super::super::AppView;
use super::super::state::*;
use super::super::shared::*;

impl AppView {

    pub(crate) fn filtered_mods(&self) -> Vec<ModEntry> {
        let query = self.mod_query.trim().to_lowercase();
        let mut rows: Vec<ModEntry> = self
            .mods
            .iter()
            .filter(|entry| match self.mod_filter {
                ModFilter::All => true,
                ModFilter::Enabled => entry.enabled,
                ModFilter::Disabled => !entry.enabled,
            })
            .filter(|entry| {
                query.is_empty()
                    || entry.name.to_lowercase().contains(&query)
                    || entry.id.to_lowercase().contains(&query)
                    || entry.source.label_zh().contains(&query)
                    || match entry.source {
                        ModSource::Local => "local",
                        ModSource::Workshop => "workshop",
                        ModSource::Registered => "registered",
                        ModSource::BuiltIn => "built in",
                    }
                    .contains(&query)
                    || entry.version.to_lowercase().contains(&query)
                    || entry.supported_version.to_lowercase().contains(&query)
                    || entry
                        .workshop_id
                        .as_deref()
                        .is_some_and(|id| id.to_lowercase().contains(&query))
                    || entry
                        .tags
                        .iter()
                        .any(|tag| tag.to_lowercase().contains(&query))
            })
            .cloned()
            .collect();
        match self.mod_sort {
            ModSort::NameAsc => rows.sort_by(|left, right| {
                left.name
                    .to_lowercase()
                    .cmp(&right.name.to_lowercase())
                    .then_with(|| left.id.cmp(&right.id))
            }),
            ModSort::EnabledFirst => rows.sort_by(|left, right| {
                right
                    .enabled
                    .cmp(&left.enabled)
                    .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
                    .then_with(|| left.id.cmp(&right.id))
            }),
            ModSort::SizeDesc => rows.sort_by(|left, right| {
                right
                    .size_bytes
                    .cmp(&left.size_bytes)
                    .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
                    .then_with(|| left.id.cmp(&right.id))
            }),
        }
        rows
    }


    pub(crate) fn focus_list_from_search(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.mod_library_rows();
        if rows.is_empty() {
            return;
        }
        let current = self
            .selected_mod_id
            .as_ref()
            .and_then(|id| rows.iter().position(|row| &row.id == id));
        let next = match current {
            Some(index) if delta > 0 => (index + 1).min(rows.len() - 1),
            Some(index) if delta < 0 => index.saturating_sub(1),
            Some(index) => index,
            None if delta < 0 => rows.len() - 1,
            None => 0,
        };
        self.selected_mod_id = Some(rows[next].id.clone());
        self.scroll_handle
            .scroll_to_item(next, ScrollStrategy::Nearest);
        self.list_focus.focus(window, cx);
        cx.notify();
    }


    pub(crate) fn move_mod_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let rows = self.mod_library_rows();
        if rows.is_empty() {
            return;
        }
        let current = self
            .selected_mod_id
            .as_ref()
            .and_then(|id| rows.iter().position(|row| &row.id == id))
            .unwrap_or(0);
        let next = if delta > 0 {
            (current + 1).min(rows.len() - 1)
        } else if current == 0 {
            rows.len() - 1
        } else {
            current - 1
        };
        self.selected_mod_id = Some(rows[next].id.clone());
        self.scroll_handle
            .scroll_to_item(next, ScrollStrategy::Nearest);
        cx.notify();
    }


    pub(crate) fn toggle_selected_mod(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_mod_id.clone() else {
            return;
        };
        let Some(enabled) = self
            .mods
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| !entry.enabled)
        else {
            return;
        };
        self.toggle_mod(id, enabled, cx);
    }


    pub(crate) fn selected_mod(&self) -> Option<&ModEntry> {
        self.selected_mod_id
            .as_ref()
            .and_then(|id| self.mods.iter().find(|entry| &entry.id == id))
    }
}
