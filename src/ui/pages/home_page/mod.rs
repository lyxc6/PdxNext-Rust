//! Home page: game artwork, centred launch controls and the official news row.

#[path = "../../home_news.rs"]
pub(crate) mod home_news;
mod buttons;
mod helpers;
mod lifecycle;
mod model;
mod news;
mod prelude;
mod switcher;
mod wordmark;

pub(crate) use model::HomeNewsState;
