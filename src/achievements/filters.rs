use super::*;
use super::state::load_achievements_state;


/// Return achievement definitions with cached unlock state where available.
pub fn load_achievements(
    game: &GameInstallation,
    data_root: &Path,
) -> AppResult<Vec<AchievementEntry>> {
    Ok(load_achievements_state(game, data_root)?.entries)
}

pub fn filter_achievements(
    entries: &[AchievementEntry],
    filter: AchievementFilter,
) -> Vec<AchievementEntry> {
    filter_achievements_with_unknown(entries, filter, &HashSet::new())
}

/// Filter achievements while keeping unknown unlock states apart.
///
/// An achievement whose unlock state could not be read is neither unlocked
/// nor locked, so it never shows up in the locked view.
pub fn filter_achievements_with_unknown(
    entries: &[AchievementEntry],
    filter: AchievementFilter,
    unknown: &HashSet<String>,
) -> Vec<AchievementEntry> {
    matching_indices(entries, filter, "", unknown)
        .into_iter()
        .filter_map(|index| entries.get(index).cloned())
        .collect()
}

/// The indices of the entries that match the filter and the search text.
///
/// The page and the keyboard navigation share this order, so the visible
/// list and the selection always agree.
pub fn matching_indices(
    entries: &[AchievementEntry],
    filter: AchievementFilter,
    query: &str,
    unknown: &HashSet<String>,
) -> Vec<usize> {
    matching_indices_with_options(
        entries,
        filter,
        RarityFilter::All,
        query,
        unknown,
        &HashSet::new(),
        AchievementSort::Default,
    )
}

/// Whether a hidden, locked achievement is still masked.
///
/// Hidden achievements keep their name, description and icon covered until
/// the user reveals them. An entry whose unlock state is unknown counts as
/// not confirmed unlocked, so it stays covered too.
pub fn achievement_masked(entry: &AchievementEntry, revealed: &HashSet<String>) -> bool {
    entry.hidden && !entry.unlocked && !revealed.contains(&entry.api_name)
}

/// The name used for ordering and searching.
///
/// A masked achievement sorts under its placeholder so the order never
/// leaks the hidden text.
pub fn sort_name<'a>(entry: &'a AchievementEntry, masked: bool) -> &'a str {
    if masked {
        return "hidden achievement";
    }
    if entry.name.trim().is_empty() {
        &entry.api_name
    } else {
        &entry.name
    }
}

/// The matching row order shared by the page render and keyboard navigation.
///
/// Filtering, rarity, anti-spoiler search and sorting all happen here so
/// every consumer sees the same rows in the same order.
#[allow(clippy::too_many_arguments)]
pub fn matching_indices_with_options(
    entries: &[AchievementEntry],
    filter: AchievementFilter,
    rarity_filter: RarityFilter,
    query: &str,
    unknown: &HashSet<String>,
    revealed: &HashSet<String>,
    sort: AchievementSort,
) -> Vec<usize> {
    let needle = query.trim().to_ascii_lowercase();
    let mut indices: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            let is_unknown = !entry.unlocked && unknown.contains(&entry.api_name);
            match filter {
                AchievementFilter::All => true,
                AchievementFilter::Unlocked => entry.unlocked,
                AchievementFilter::Locked => !entry.unlocked && !is_unknown,
                AchievementFilter::Unknown => is_unknown,
                AchievementFilter::Hidden => entry.hidden,
                AchievementFilter::Visible => !entry.hidden,
            }
        })
        .filter(|(_, entry)| {
            if matches!(rarity_filter, RarityFilter::All) {
                return true;
            }
            // A masked hidden achievement must not answer rarity filters:
            // matching a band would confirm something about its real rate.
            if achievement_masked(entry, revealed) {
                return false;
            }
            rarity_filter.matches(Rarity::from_global_percent(entry.global_percent))
        })
        .filter(|(_, entry)| {
            if needle.is_empty() {
                return true;
            }
            let masked = achievement_masked(entry, revealed);
            // A masked row hides its id as well as its name and description:
            // searching must not reveal which hidden achievement it is.
            !masked
                && (entry.api_name.to_ascii_lowercase().contains(&needle)
                    || entry.name.to_ascii_lowercase().contains(&needle)
                    || entry.description.to_ascii_lowercase().contains(&needle))
        })
        .map(|(index, _)| index)
        .collect();
    sort_achievement_indices(entries, &mut indices, sort, unknown, revealed);
    indices
}

/// Order row indices in place. The sort is stable, so equal keys keep the
/// data source order.
pub fn sort_achievement_indices(
    entries: &[AchievementEntry],
    indices: &mut [usize],
    sort: AchievementSort,
    unknown: &HashSet<String>,
    revealed: &HashSet<String>,
) {
    match sort {
        AchievementSort::Default => {}
        AchievementSort::Name => indices.sort_by(|left, right| {
            let left_entry = &entries[*left];
            let right_entry = &entries[*right];
            let left_name = sort_name(left_entry, achievement_masked(left_entry, revealed));
            let right_name = sort_name(right_entry, achievement_masked(right_entry, revealed));
            left_name
                .to_ascii_lowercase()
                .cmp(&right_name.to_ascii_lowercase())
        }),
        AchievementSort::RarityRarest => {
            indices.sort_by(|left, right| {
                compare_rarity(
                    sortable_percent(&entries[*left], revealed),
                    sortable_percent(&entries[*right], revealed),
                    true,
                )
            });
        }
        AchievementSort::RarityCommonest => {
            indices.sort_by(|left, right| {
                compare_rarity(
                    sortable_percent(&entries[*left], revealed),
                    sortable_percent(&entries[*right], revealed),
                    false,
                )
            });
        }
        AchievementSort::UnlockNewest => {
            indices.sort_by(|left, right| {
                compare_unlock_time(
                    sortable_unlock_time(&entries[*left], revealed),
                    sortable_unlock_time(&entries[*right], revealed),
                    true,
                )
            });
        }
        AchievementSort::UnlockOldest => {
            indices.sort_by(|left, right| {
                compare_unlock_time(
                    sortable_unlock_time(&entries[*left], revealed),
                    sortable_unlock_time(&entries[*right], revealed),
                    false,
                )
            });
        }
        AchievementSort::LockedFirst => {
            // Locked rows first, then rows whose state is unknown, then the
            // unlocked ones.
            indices.sort_by_key(|index| {
                let entry = &entries[*index];
                if entry.unlocked {
                    2
                } else if unknown.contains(&entry.api_name) {
                    1
                } else {
                    0
                }
            });
        }
    }
}

/// A masked hidden achievement has no sortable rate: using the real value
/// would leak it through row order. `None` places it with unknown rates.
fn sortable_percent(entry: &AchievementEntry, revealed: &HashSet<String>) -> Option<f64> {
    if achievement_masked(entry, revealed) {
        None
    } else {
        entry.global_percent
    }
}

/// Same protection for dates: a masked hidden row sorts with undated rows.
fn sortable_unlock_time<'a>(
    entry: &'a AchievementEntry,
    revealed: &HashSet<String>,
) -> Option<&'a str> {
    if achievement_masked(entry, revealed) {
        None
    } else {
        entry.unlock_time.as_deref()
    }
}

fn compare_rarity(left: Option<f64>, right: Option<f64>, rarest_first: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (left, right) {
        (Some(left), Some(right)) => {
            let ordering = left.partial_cmp(&right).unwrap_or(Ordering::Equal);
            if rarest_first {
                ordering
            } else {
                ordering.reverse()
            }
        }
        // A missing rate has no position in a rarity order.
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_unlock_time(left: Option<&str>, right: Option<&str>, newest_first: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let left = left.filter(|value| !value.trim().is_empty());
    let right = right.filter(|value| !value.trim().is_empty());
    match (left, right) {
        (Some(left), Some(right)) => {
            let ordering = left.cmp(right);
            if newest_first {
                ordering.reverse()
            } else {
                ordering
            }
        }
        // Locked rows have no time and always come after dated rows.
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

pub fn search_achievements(entries: &[AchievementEntry], query: &str) -> Vec<AchievementEntry> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return entries.to_vec();
    }
    entries
        .iter()
        .filter(|entry| {
            entry.api_name.to_ascii_lowercase().contains(&needle)
                || entry.name.to_ascii_lowercase().contains(&needle)
                || entry.description.to_ascii_lowercase().contains(&needle)
        })
        .cloned()
        .collect()
}

pub fn summarize_achievements(entries: &[AchievementEntry]) -> AchievementSummary {
    summarize_achievements_with_unknown(entries, &HashSet::new())
}

/// Summarize achievements, counting unreadable states separately.
pub fn summarize_achievements_with_unknown(
    entries: &[AchievementEntry],
    unknown: &HashSet<String>,
) -> AchievementSummary {
    let total = entries.len();
    let unlocked = entries.iter().filter(|entry| entry.unlocked).count();
    let hidden = entries.iter().filter(|entry| entry.hidden).count();
    // An unlocked achievement is never counted as unknown, so the three
    // counts always add up to the total.
    let unknown = entries
        .iter()
        .filter(|entry| !entry.unlocked && unknown.contains(&entry.api_name))
        .count();
    AchievementSummary {
        total,
        unlocked,
        locked: total.saturating_sub(unlocked).saturating_sub(unknown),
        unknown,
        hidden,
        // Unknown rows are left out of the denominator: an unreadable state
        // must not lower the confirmed completion.
        completion_percent: {
            let confirmed = total.saturating_sub(unknown);
            if confirmed == 0 {
                0.0
            } else {
                unlocked as f64 * 100.0 / confirmed as f64
            }
        },
    }
}
