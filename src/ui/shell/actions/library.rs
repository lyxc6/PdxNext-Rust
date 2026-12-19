use super::super::AppView;
use super::super::state::*;
use super::super::shared::*;

impl AppView {

    pub(crate) fn filtered_games(&self) -> Vec<GameInstallation> {
        let games: Vec<GameInstallation> = if self.effective.is_some() {
            self.active_game().into_iter().collect()
        } else {
            self.games.clone()
        };
        let query = self.library_draft.trim().to_lowercase();
        games
            .into_iter()
            .filter(|game| match self.library_filter {
                LibraryFilter::All => true,
                LibraryFilter::Full => game.support == SupportLevel::Full,
                LibraryFilter::LaunchOnly => game.support == SupportLevel::LaunchOnly,
            })
            .filter(|game| {
                query.is_empty()
                    || game.display_name.to_lowercase().contains(&query)
                    || game.id.to_lowercase().contains(&query)
                    || game.version.to_lowercase().contains(&query)
            })
            .collect()
    }


    pub(crate) fn focus_library_from_search(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let games = self.filtered_games();
        if games.is_empty() {
            return;
        }
        let current = self
            .library_selected_id
            .as_ref()
            .and_then(|id| games.iter().position(|game| &game.id == id));
        let next = match current {
            Some(index) if delta > 0 => (index + 1).min(games.len() - 1),
            Some(index) if delta < 0 => index.saturating_sub(1),
            Some(index) => index,
            None if delta < 0 => games.len() - 1,
            None => 0,
        };
        self.library_selected_id = Some(games[next].id.clone());
        self.library_scroll
            .scroll_to_item(next, ScrollStrategy::Nearest);
        self.library_list_focus.focus(window, cx);
        cx.notify();
    }


    pub(crate) fn move_library_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let games = self.filtered_games();
        if games.is_empty() {
            return;
        }
        let current = self
            .library_selected_id
            .as_ref()
            .and_then(|id| games.iter().position(|game| &game.id == id))
            .unwrap_or(0);
        let next = if delta > 0 {
            (current + 1).min(games.len() - 1)
        } else if current == 0 {
            games.len() - 1
        } else {
            current - 1
        };
        self.library_selected_id = Some(games[next].id.clone());
        self.library_scroll
            .scroll_to_item(next, ScrollStrategy::Nearest);
        cx.notify();
    }


    pub(crate) fn set_library_selection(&mut self, id: String, cx: &mut Context<Self>) {
        self.library_selected_id = Some(id);
        cx.notify();
    }
}
