use super::*;
use super::navigation::open_achievement_detail;
use super::navigation::close_achievement_detail;
use super::state::AchievementsPage;
use super::translation::maybe_auto_translate;


/// Shared keyboard handling for the list and the wall.
pub(super) fn handle_achievement_key(
    app: &mut AppView,
    event: &KeyDownEvent,
    row_ids: &[String],
    cx: &mut Context<AppView>,
) {
    match event.keystroke.key.as_str() {
        "down" => {
            move_achievement_row(app, row_ids, 1, cx);
            cx.stop_propagation();
        }
        "up" => {
            move_achievement_row(app, row_ids, -1, cx);
            cx.stop_propagation();
        }
        "enter" => {
            if app.achievement_selected.is_none() {
                app.achievement_selected = row_ids.first().cloned();
            }
            if let Some(id) = app.achievement_selected.clone() {
                open_achievement_detail(&id, cx);
                let revealed = cx.global::<AchievementsPage>().revealed.clone();
                let found = app.achievements_state.as_ref().and_then(|state| {
                    state.entries.iter().find(|entry| entry.api_name == id).map(|entry| {
                        (entry.description.clone(), achievement_masked(entry, &revealed))
                    })
                });
                if let Some((description, masked)) = found {
                    maybe_auto_translate(app, &id, &description, masked, cx);
                }
                cx.notify();
            }
            cx.stop_propagation();
        }
        "escape" => {
            if cx.global::<AchievementsPage>().pending_reveal.is_some() {
                cx.update_global::<AchievementsPage, _>(|state, _| state.pending_reveal = None);
            } else {
                close_achievement_detail(cx);
            }
            cx.notify();
            cx.stop_propagation();
        }
        _ => {}
    }
}

fn move_achievement_row(
    app: &mut AppView,
    row_ids: &[String],
    delta: isize,
    cx: &mut Context<AppView>,
) {
    if row_ids.is_empty() {
        return;
    }
    let current = app
        .achievement_selected
        .as_ref()
        .and_then(|id| row_ids.iter().position(|value| value == id));
    let next = match current {
        Some(current) if delta > 0 => (current + 1).min(row_ids.len() - 1),
        Some(current) if current == 0 => row_ids.len() - 1,
        Some(current) => current - 1,
        None if delta > 0 => 0,
        None => row_ids.len() - 1,
    };
    app.achievement_selected = Some(row_ids[next].clone());
    app.achievement_scroll
        .scroll_to_item(next, ScrollStrategy::Nearest);
    cx.notify();
}
