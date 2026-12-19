//! Home page view state, geometry and action metadata.

use super::prelude::*;

/// UI state for the Home page's news row. Owned by `AppView` so every window
/// keeps its own carousel positions and refresh generation.
#[derive(Default)]
pub(crate) struct HomeNewsState {
    /// Width of the real Home content container: window width minus the
    /// sidebar's painted width. The shell paints the opaque title row and
    /// sidebar outside this container, so Home content centers directly here.
    pub(crate) viewport_width: f32,
    /// Window viewport height, used for vertical centering and anchored menus.
    pub(crate) viewport_height: f32,
    /// Last completed feed load. Empty until the first result arrives.
    pub(crate) feed: home_news::HomeNewsFeed,
    /// Game whose feed was loaded. Used to discard results after a game switch.
    pub(crate) game_id: Option<String>,
    /// Generation of the newest request; older results are dropped.
    pub(crate) generation: u64,
    /// Current visible card for each of the three news slots.
    pub(crate) indices: [usize; 3],
    /// Whether a pointer currently hovers each slot. Used to show arrows.
    pub(crate) hovered: [bool; 3],
    /// Whether the 2 second carousel timer is already running.
    pub(crate) ticking: bool,
    /// Whether the Home playset switcher menu is open.
    pub(crate) playset_menu_open: bool,
    /// Whether the menu is still mounted while its exit animation runs.
    pub(crate) playset_menu_visible: bool,
    /// Shared motion slot for the menu's enter/exit (interruptible).
    pub(crate) playset_menu_motion: Option<motion::MotionSlot>,
    /// Bumped on every open/close so a pending unmount timer is discarded.
    pub(crate) playset_menu_generation: u64,
    /// Window-space bounds of the playset trigger, captured during prepaint
    /// so the menu hangs from the real control instead of the pointer.
    pub(crate) playset_trigger_bounds: Rc<Cell<Bounds<Pixels>>>,

}


/// One local playset summarised for the Home switcher.
#[derive(Clone, Debug)]
pub(super) struct HomeLocalPlayset {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) active: bool,
}

/// Geometry for the wordmark frame.
///
/// The frame is the visible part of the logo. The image is larger than the
/// frame and shifted so transparent margins fall outside the clipped box,
/// which keeps the visible pixels centred on the launch axis.
pub(super) struct HomeLogoGeometry {
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) image_width: f32,
    pub(super) image_height: f32,
    pub(super) image_left: f32,
    pub(super) image_top: f32,
}

pub(super) const NEWS_SLOTS: [home_news::NewsSlot; 3] = [
    home_news::NewsSlot::Main,
    home_news::NewsSlot::Secondary1,
    home_news::NewsSlot::Secondary2,
];

pub(super) fn news_slot_index(slot: home_news::NewsSlot) -> usize {
    match slot {
        home_news::NewsSlot::Main => 0,
        home_news::NewsSlot::Secondary1 => 1,
        home_news::NewsSlot::Secondary2 => 2,
    }
}

pub(super) fn is_http_url(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))
    {
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        !rest[..end].is_empty()
    } else {
        false
    }
}

pub(super) fn news_card_width(slot: home_news::NewsSlot, narrow: bool) -> f32 {
    if narrow {
        240.0
    } else {
        match slot {
            home_news::NewsSlot::Main => 451.0,
            home_news::NewsSlot::Secondary1 | home_news::NewsSlot::Secondary2 => 246.0,
        }
    }
}

pub(super) const NEWS_CARD_HEIGHT: f32 = 230.0;



/// Both Home launch actions share one width so the pair reads as a group.
pub(super) const HOME_ACTION_WIDTH: f32 = 200.0;

/// Native launcher button artwork stays available for inspection, but the
/// product default is the Kit play button (UI-SPEC 3.3 / 3.5). Set the
/// environment variable to exercise the nine-slice path.
pub(super) fn use_native_button_art() -> bool {
    std::env::var_os("PDXNEXT_HOME_NATIVE_BUTTON").is_some()
}

/// One row of the Home page overflow menu.
#[derive(Clone, Copy)]
pub(super) enum HomeMenuEntry {
    Route(Route, &'static str),
    Folder(&'static str),
    Updates(&'static str),
}

impl HomeMenuEntry {
    pub(super) fn label(self) -> &'static str {
        match self {
            HomeMenuEntry::Route(_, label)
            | HomeMenuEntry::Folder(label)
            | HomeMenuEntry::Updates(label) => label,
        }
    }
}

/// Open an absolute http(s) URL with the registered Windows handler.
pub(super) fn open_news_link(url: &str) -> std::io::Result<()> {
    if !is_http_url(url) {
        return Ok(());
    }
    std::process::Command::new("rundll32.exe")
        .arg("url.dll,FileProtocolHandler")
        .arg(url)
        .spawn()
        .map(|_| ())
}

/// Reveal the game's install folder in Explorer.
pub(super) fn open_install_folder(root: &Path) -> std::io::Result<()> {
    std::process::Command::new("explorer.exe")
        .arg(root)
        .spawn()
        .map(|_| ())
}
