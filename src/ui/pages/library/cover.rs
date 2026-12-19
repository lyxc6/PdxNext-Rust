//! Game library card covers: Steam portrait capsules with graceful fallbacks.
//!
//! The grid tile is a 2:3 poster, so only genuine portrait art may fill it:
//! Steam's `library_600x900` / `library_capsule` images (local cache first, then
//! the official CDN) or a designed placeholder. Wide `header`/`hero` art is
//! never cropped into the card.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::*;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::label::Label;

use crate::contracts::GameInstallation;
use crate::ui::shell::{game_monogram, AppView};
use crate::ui::theme;

use super::super::shared_page::game_cover_fallback;

/// Steam's portrait library capsule is a strict 2:3 poster.
pub(super) const LIBRARY_POSTER_RATIO: f32 = 2.0 / 3.0;

/// Portrait files written by Steam into `appcache/librarycache`. Each entry is
/// a portrait capsule (300x450 locally, 600x900 official). Landscape headers
/// (`library_header`/`header`) and wide heroes are deliberately absent.
const LOCAL_PORTRAIT_NAMES: &[&str] = &[
    "library_600x900.jpg",
    "library_600x900.png",
    "library_600x900_2x.jpg",
    "library_600x900_schinese.jpg",
    "library_600x900_english.jpg",
    "library_capsule.jpg",
    "library_capsule.png",
    "library_capsule_2x.jpg",
    "library_capsule_schinese.jpg",
    "library_capsule_english.jpg",
];

/// Official Steam CDN hosts (subdomains of `steamstatic.com`).
const PORTRAIT_HOSTS: &[&str] = &["steamstatic.com"];
const LIBRARY_COVER_CACHE_DIR: &str = "library-covers";
/// A failed download may be retried after this long, or immediately when the
/// online-images switch is turned back on.
const PORTRAIT_RETRY_AFTER: Duration = Duration::from_secs(600);

#[derive(Clone)]
enum PortraitState {
    Ready(PathBuf),
    Pending,
    Missing(Instant, bool),
}

thread_local! {
    static PORTRAITS: RefCell<HashMap<String, PortraitState>> = RefCell::new(HashMap::new());
}

/// Official portrait capsule URLs, highest resolution first. `library_600x900`
/// exists for every Steam app; the `_2x` variant is 600x900 when published.
fn portrait_urls(app_id: u32) -> [String; 2] {
    [
        format!(
            "https://cdn.cloudflare.steamstatic.com/steam/apps/{app_id}/library_600x900_2x.jpg"
        ),
        format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{app_id}/library_600x900.jpg"),
    ]
}

fn portrait_key(game: &GameInstallation) -> String {
    let app_id = crate::steam::app_id_for_game(game)
        .map(|id| id.to_string())
        .unwrap_or_default();
    format!("{}|{app_id}", game.id)
}

fn store_state(key: &str, state: PortraitState) {
    PORTRAITS.with(|cache| {
        cache.borrow_mut().insert(key.to_string(), state);
    });
}

fn should_retry_missing(allow_online: bool, failed_at: Instant, attempted_online: bool) -> bool {
    allow_online && (!attempted_online || failed_at.elapsed() >= PORTRAIT_RETRY_AFTER)
}

/// Cover element for one library tile. Reads a memoized portrait, resolves the
/// local Steam cache synchronously, and only falls back to a bounded background
/// CDN download when the switch allows it. Callers pass the shell context so
/// the fetch can repaint the grid when it finishes.
pub(super) fn library_card_cover(
    game: &GameInstallation,
    data_root: &Path,
    allow_online: bool,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let monogram = game_monogram(&game.id);
    let key = portrait_key(game);
    let cached = PORTRAITS.with(|cache| cache.borrow().get(&key).cloned());
    let state = match cached {
        Some(PortraitState::Ready(path)) if path.is_file() => PortraitState::Ready(path),
        Some(PortraitState::Pending) => PortraitState::Pending,
        Some(PortraitState::Missing(failed_at, attempted_online))
            if !should_retry_missing(allow_online, failed_at, attempted_online) =>
        {
            PortraitState::Missing(failed_at, attempted_online)
        }
        _ => resolve_portrait(game, data_root, allow_online, &key, cx),
    };
    match state {
        PortraitState::Ready(path) => portrait_image(path, monogram),
        PortraitState::Pending | PortraitState::Missing(..) => portrait_placeholder(monogram),
    }
}

fn resolve_portrait(
    game: &GameInstallation,
    data_root: &Path,
    allow_online: bool,
    key: &str,
    cx: &mut Context<AppView>,
) -> PortraitState {
    if let Some(path) = local_portrait(game) {
        let state = PortraitState::Ready(path);
        store_state(key, state.clone());
        return state;
    }
    match crate::steam::app_id_for_game(game) {
        Some(app_id) if allow_online => {
            store_state(key, PortraitState::Pending);
            spawn_portrait_fetch(app_id, data_root.to_path_buf(), key.to_string(), cx);
            PortraitState::Pending
        }
        _ => {
            let state = PortraitState::Missing(Instant::now(), false);
            store_state(key, state.clone());
            state
        }
    }
}

fn spawn_portrait_fetch(
    app_id: u32,
    data_root: PathBuf,
    key: String,
    cx: &mut Context<AppView>,
) {
    let executor = cx.background_executor().clone();
    cx.spawn(async move |this, cx| {
        let fetched = executor
            .spawn(async move {
                for url in portrait_urls(app_id) {
                    if let Ok(path) = crate::workshop::load_remote_image(
                        &data_root,
                        LIBRARY_COVER_CACHE_DIR,
                        &url,
                        PORTRAIT_HOSTS,
                    ) {
                        if portrait_file_ok(&path) {
                            return Some(path);
                        }
                    }
                }
                None
            })
            .await;
        let _ = this.update(cx, |_this, cx| {
            match fetched {
                Some(path) => store_state(&key, PortraitState::Ready(path)),
                None => store_state(&key, PortraitState::Missing(Instant::now(), true)),
            }
            cx.notify();
        });
    })
    .detach();
}

/// Find a portrait capsule in the local Steam library cache, including the
/// hashed subdirectories newer Steam clients use.
fn local_portrait(game: &GameInstallation) -> Option<PathBuf> {
    let app_id = crate::steam::app_id_for_game(game)?;
    let root = crate::steam::find_steam_root()?;
    let app_dir = root
        .join("appcache")
        .join("librarycache")
        .join(app_id.to_string());
    if !app_dir.is_dir() {
        return None;
    }
    if let Some(path) = portrait_in_dir(&app_dir) {
        return Some(path);
    }
    let mut subdirs: Vec<PathBuf> = std::fs::read_dir(&app_dir)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir())
        .collect();
    subdirs.sort();
    subdirs.into_iter().find_map(|dir| portrait_in_dir(&dir))
}

fn portrait_in_dir(dir: &Path) -> Option<PathBuf> {
    LOCAL_PORTRAIT_NAMES
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file() && portrait_file_ok(path))
}

/// A candidate only counts when its pixels are actually portrait, so a
/// mislabeled landscape capsule can never be cropped into a poster.
fn portrait_file_ok(path: &Path) -> bool {
    image::image_dimensions(path)
        .map(|(width, height)| {
            height > width && ((width as f32 / height as f32) - LIBRARY_POSTER_RATIO).abs() <= 0.05
        })
        .unwrap_or(false)
}

fn portrait_image(path: PathBuf, monogram: &'static str) -> AnyElement {
    div()
        .size_full()
        .bg(gpui::rgb(theme::SURFACE_HI()))
        .child(
            img(path)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .with_fallback(move || game_cover_fallback(monogram)),
        )
        .into_any_element()
}

fn portrait_placeholder(monogram: &'static str) -> AnyElement {
    let typography = theme::typography();
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .bg(gpui::linear_gradient(
            0.0,
            gpui::linear_color_stop(gpui::rgb(theme::SURFACE_HI()), 0.0),
            gpui::linear_color_stop(gpui::rgb(theme::SURFACE()), 1.0),
        ))
        .child(
            Label::new(monogram)
                .text_color(gpui::rgb(theme::MUTED()))
                .text_size(px(typography.section_size()))
                .font_family(typography.font_family.clone())
                .font_semibold(),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn local_names_never_use_landscape_capsules() {
        for name in LOCAL_PORTRAIT_NAMES {
            assert!(!name.contains("header"), "{name} is a landscape header");
            assert!(!name.contains("hero"), "{name} is a wide hero image");
            assert!(!name.contains("logo"), "{name} is a logo, not a capsule");
        }
    }

    #[::core::prelude::v1::test]
    fn official_urls_target_the_portrait_capsule() {
        let urls = portrait_urls(1158310);
        assert!(urls[0].contains("/steam/apps/1158310/library_600x900_2x.jpg"));
        assert!(urls[1].contains("/steam/apps/1158310/library_600x900.jpg"));
        assert!(urls
            .iter()
            .all(|url| url.starts_with("https://cdn.cloudflare.steamstatic.com/")));
    }

    #[::core::prelude::v1::test]
    fn a_landscape_image_is_never_accepted_as_a_portrait() {
        let landscape =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/assets/themes/eu5/background.jpg");
        if landscape.is_file() {
            assert!(!portrait_file_ok(&landscape));
        }
    }

    #[::core::prelude::v1::test]
    fn retry_follows_the_online_switch_without_hammering_the_cdn() {
        let now = Instant::now();
        // Offline: never fetch. Just enabled after an offline miss: fetch now.
        assert!(!should_retry_missing(false, now, false));
        assert!(should_retry_missing(true, now, false));
        // A failed online attempt waits for the cooldown before retrying.
        assert!(!should_retry_missing(true, now, true));
    }
}