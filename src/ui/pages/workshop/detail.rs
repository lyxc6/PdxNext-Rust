use super::super::*;
use super::state::*;
use super::service::{direct_workshop_item, should_load_comments};
use crate::workshop;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::time::Duration;
use crate::workshop::online;
use crate::workshop::subscription;
impl AppView {
    pub(super) fn show_workshop_item(
        &mut self,
        item: WorkshopItem,
        collection: bool,
        push_history: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((game, app_id)) = self.workshop_game() else {
            return;
        };
        if app_id != item.app_id {
            return;
        }
        let ui = &mut self.workshop_ui;
        if push_history {
            if let Some(previous) = ui.detail.take() {
                ui.detail_history.push((previous.item, previous.collection));
            }
        }
        let epoch = ui
            .detail_epoch
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        ui.detail_closing = false;
        ui.media_open = false;
        ui.media_index = 0;
        ui.media_source = MediaSource::Gallery;
        ui.detail_scroll = ScrollHandle::new();
        let id = item.id.clone();
        ui.detail = Some(ItemDetail {
            item,
            collection,
            tab: DetailTab::default(),
            online: None,
            detail_loading: true,
            detail_error: None,
            account: None,
            account_error: None,
            segment_translations: HashMap::new(),
            segment_errors: HashMap::new(),
            translating_segments: Default::default(),
            translation_busy: false,
            comments: None,
            comments_start: 0,
            comments_loading: false,
            comments_error: None,
            changelog: None,
            changelog_page: 1,
            changelog_result_page: 1,
            changelog_loading: false,
            changelog_error: None,
            gallery: HashMap::new(),
            gallery_failures: HashMap::new(),
        });
        let cache = self.data_root.join("workshop-cache");
        cx.spawn(async move |view, cx| {
            let (result, cached_account) = cx
                .background_executor()
                .spawn(async move {
                    let cached_account = id
                        .parse::<u64>()
                        .ok()
                        .and_then(|item_id| subscription::cached_state(&cache, app_id, item_id));
                    (
                        online::detail(app_id, &id, &cache, REQUEST_TIMEOUT),
                        cached_account,
                    )
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                if !this.is_current_workshop(&game.id, app_id)
                    || this.workshop_ui.detail_epoch.load(Ordering::Relaxed) != epoch
                {
                    return;
                }
                // A tab clicked while the page was still loading could not
                // fetch its data yet (comments need the creator id from the
                // page). Pick that load up as soon as the page arrives.
                let (urls, start_comments) = {
                    let Some(detail) = this.workshop_ui.detail.as_mut() else {
                        return;
                    };
                    detail.detail_loading = false;
                    if detail.account.is_none() {
                        detail.account = cached_account;
                    }
                    match result {
                        Ok(online) => {
                            // Prefetch the summary preview, every real Steam
                            // gallery image, and every inline description image
                            // in order so neither the showcase nor embedded
                            // description images stay stuck on skeletons.
                            let mut targets = workshop_detail_image_targets(
                                &online.value.item.preview_url,
                                &online.value.images,
                                &online.value.blocks,
                            );
                            for avatar in [
                                online.value.creator_avatar_url.as_deref(),
                                online.value.creator_avatar_frame_url.as_deref(),
                            ]
                            .into_iter()
                            .flatten()
                            {
                                if !avatar.is_empty()
                                    && !targets.iter().any(|(url, _)| url == avatar)
                                {
                                    targets.push((avatar.to_owned(), false));
                                }
                            }
                            detail.online = Some(online);
                            let start_comments = should_load_comments(
                                detail.tab,
                                detail.comments.is_some(),
                                detail.comments_loading,
                            );
                            (Some(targets), start_comments)
                        }
                        Err(error) => {
                            detail.detail_error = Some(error.to_string());
                            (None, false)
                        }
                    }
                };
                if let Some(targets) = urls {
                    this.load_workshop_gallery_targets(targets, epoch, cx);
                }
                if start_comments {
                    this.load_workshop_comments(0, cx);
                }
                cx.notify();
            });
        })
        .detach();
        // Opening a detail is read-only. Do not start the Steam host here:
        // initializing Steamworks with the game's app id makes Steam report
        // the game as running. Account state is filled by an explicit
        // subscribe/unsubscribe action, which is a real write.
        cx.notify();
    }

    pub(super) fn back_from_workshop_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((item, collection)) = self.workshop_ui.detail_history.pop() {
            self.show_workshop_item(item, collection, false, cx);
            return;
        }
        if self.workshop_ui.detail_closing {
            return;
        }
        if let Some(route) = self.workshop_ui.detail_return.take() {
            self.workshop_ui.close_detail();
            self.goto(route, window, cx);
            // The browse request, page, list scroll and selected row are kept
            // untouched by a direct open. `goto` focuses the page search box,
            // so put keyboard focus back on the Mod list the detail came from.
            if route == crate::contracts::Route::ModLibrary {
                self.list_focus.focus(window, cx);
            }
            cx.notify();
            return;
        }
        if self.workshop_ui.detail.is_some() && !self.prefs.reduced_motion {
            self.workshop_ui.detail_closing = true;
            cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    this.workshop_ui.close_detail();
                    cx.notify();
                });
            })
            .detach();
            cx.notify();
            return;
        }
        self.workshop_ui.close_detail();
        cx.notify();
    }

    /// Open one Workshop item directly from the Mod library or another page.
    ///
    /// Only the game/app id and the Workshop id are needed; the browse request
    /// is not involved and its filters, page and scroll stay as they were.
    /// Opening is read-only and never starts the target game's Steamworks
    /// host. The detail epoch drops late responses when the target switches
    /// quickly, and an offline or removed item still returns through the
    /// normal back button.
    pub(crate) fn open_workshop_item_direct(
        &mut self,
        game_id: &str,
        app_id: u32,
        workshop_id: &str,
        return_to: crate::contracts::Route,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(item_id) = workshop_id.trim().parse::<u64>() else {
            return;
        };
        if item_id == 0 {
            return;
        }
        if self.active_game_id.as_deref() != Some(game_id) {
            self.set_active_game(game_id.to_string(), cx);
        }
        let Some((_, active_app)) = self.workshop_game() else {
            return;
        };
        if active_app != app_id {
            return;
        }
        self.select_steam_workshop_for_direct_open();
        // Load the browse page first: the route change below calls the same
        // ensure step, and a pending request would otherwise clear the detail.
        self.ensure_workshop(cx);
        self.workshop_ui.detail_return =
            (return_to != crate::contracts::Route::Workshop).then_some(return_to);
        self.show_workshop_item(direct_workshop_item(app_id, item_id), false, true, cx);
        self.goto(crate::contracts::Route::Workshop, window, cx);
    }

    pub(super) fn load_workshop_gallery(&mut self, urls: Vec<String>, epoch: u64, cx: &mut Context<Self>) {
        let targets = urls.into_iter().map(|url| (url, false)).collect();
        self.load_workshop_gallery_targets(targets, epoch, cx);
    }

    pub(super) fn load_workshop_gallery_targets(
        &mut self,
        targets: Vec<(String, bool)>,
        epoch: u64,
        cx: &mut Context<Self>,
    ) {
        if let Some(detail) = self.workshop_ui.detail.as_mut() {
            let urls: Vec<String> = targets.iter().map(|(url, _)| url.clone()).collect();
            finalize_gallery_retry(detail, &urls);
        }
        let cache = self.data_root.join("workshop-cache");
        cx.spawn(async move |view, cx| {
            let executor = cx.background_executor().clone();
            for chunk in targets.chunks(4) {
                let mut tasks = Vec::with_capacity(chunk.len());
                for (url, is_description) in chunk {
                    let cache = cache.clone();
                    let url_clone = url.clone();
                    let is_description = *is_description;
                    let task = executor.spawn(async move {
                        let result = if is_description {
                            workshop::load_workshop_description_image(&cache, &url_clone)
                        } else {
                            workshop::load_workshop_image(&cache, &url_clone)
                        };
                        (url_clone, result)
                    });
                    tasks.push(task);
                }
                let mut outcomes = Vec::with_capacity(tasks.len());
                for task in tasks {
                    outcomes.push(task.await);
                }
                let current = view.update(cx, |this, cx| {
                    if this.workshop_ui.detail_epoch.load(Ordering::Relaxed) != epoch {
                        return false;
                    }
                    if let Some(detail) = this.workshop_ui.detail.as_mut() {
                        for (url, result) in outcomes {
                            match result {
                                Ok(path) => {
                                    detail.gallery_failures.remove(&url);
                                    detail.gallery.insert(url, path);
                                }
                                Err(error) => {
                                    detail.gallery_failures.insert(url, error.to_string());
                                }
                            }
                        }
                        cx.notify();
                    }
                    true
                });
                if !matches!(current, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn select_workshop_tab(&mut self, tab: DetailTab, cx: &mut Context<Self>) {
        let Some(detail) = self.workshop_ui.detail.as_mut() else {
            return;
        };
        if detail.tab != tab {
            let from = detail.tab.index();
            let to = tab.index();
            self.workshop_ui
                .detail_tab_swap
                .select(to, (to as f32 - from as f32).signum());
            self.workshop_ui.detail_scroll = ScrollHandle::new();
            detail.tab = tab;
        }
        if should_load_comments(detail.tab, detail.comments.is_some(), detail.comments_loading)
            && detail.comments_error.is_none()
        {
            self.load_workshop_comments(0, cx);
        } else if tab == DetailTab::Updates
            && detail.changelog.is_none()
            && detail.changelog_error.is_none()
        {
            self.load_workshop_changelog(1, cx);
        }
        cx.notify();
    }

    pub(super) fn load_workshop_comments(&mut self, start: u32, cx: &mut Context<Self>) {
        let epoch = self.workshop_ui.detail_epoch.load(Ordering::Relaxed);
        let Some(detail) = self.workshop_ui.detail.as_mut() else {
            return;
        };
        let Some(creator) = detail
            .online
            .as_ref()
            .and_then(|online| online.value.creator_id.clone())
        else {
            return;
        };
        if detail.comments_loading {
            return;
        }
        detail.comments_start = start;
        detail.comments_loading = true;
        detail.comments_error = None;
        let id = detail.item.id.clone();
        let cache = self.data_root.join("workshop-cache");
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    online::comments(
                        &id,
                        &creator,
                        start,
                        COMMENTS_PAGE_SIZE,
                        &cache,
                        REQUEST_TIMEOUT,
                    )
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.workshop_ui.detail_epoch.load(Ordering::Relaxed) != epoch {
                    return;
                }
                let comment_avatars = if let Some(detail) = this.workshop_ui.detail.as_mut() {
                    detail.comments_loading = false;
                    match result {
                        Ok(comments) => {
                            let avatars: Vec<(String, bool)> = comments
                                .value
                                .items
                                .iter()
                                .flat_map(|comment| {
                                    [
                                        comment.author_avatar_url.as_deref(),
                                        comment.author_avatar_frame_url.as_deref(),
                                    ]
                                })
                                .flatten()
                                .filter(|url| {
                                    !url.is_empty()
                                        && !detail.gallery.contains_key(*url)
                                        && !detail.gallery_failures.contains_key(*url)
                                })
                                .map(|url| (url.to_owned(), false))
                                .collect();
                            detail.comments = Some(comments);
                            if detail.tab == DetailTab::Comments {
                                this.workshop_ui.detail_scroll = ScrollHandle::new();
                            }
                            avatars
                        }
                        Err(error) => {
                            detail.comments_error = Some(error.to_string());
                            Vec::new()
                        }
                    }
                } else {
                    Vec::new()
                };
                if !comment_avatars.is_empty() {
                    let mut seen = HashSet::new();
                    let unique: Vec<_> = comment_avatars
                        .into_iter()
                        .filter(|(url, _)| seen.insert(url.clone()))
                        .collect();
                    this.load_workshop_gallery_targets(unique, epoch, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn load_workshop_changelog(&mut self, page: u32, cx: &mut Context<Self>) {
        let epoch = self.workshop_ui.detail_epoch.load(Ordering::Relaxed);
        let Some(detail) = self.workshop_ui.detail.as_mut() else {
            return;
        };
        if detail.changelog_loading {
            return;
        }
        let page = page.max(1);
        detail.changelog_page = page;
        detail.changelog_loading = true;
        detail.changelog_error = None;
        let id = detail.item.id.clone();
        let cache = self.data_root.join("workshop-cache");
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { online::changelog_page(&id, page, &cache, REQUEST_TIMEOUT) })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.workshop_ui.detail_epoch.load(Ordering::Relaxed) != epoch {
                    return;
                }
                if let Some(detail) = this.workshop_ui.detail.as_mut() {
                    detail.changelog_loading = false;
                    match result {
                        Ok(changelog) => {
                            detail.changelog = Some(changelog);
                            detail.changelog_result_page = page;
                        }
                        Err(error) => detail.changelog_error = Some(error.to_string()),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn open_workshop_url(&mut self, url: &str, cx: &mut Context<Self>) {
        if let Err(error) = open_external_target(url) {
            self.notify_toast(error.to_string(), Tone::Red, cx);
        }
    }
}

/// Image fetch targets for the detail view: `(url, is_description_image)`.
/// Gallery and preview images stay on Steam CDNs; inline description images
/// may use public HTTPS hosts.
pub(super) fn workshop_detail_image_targets(
    preview_url: &str,
    images: &[String],
    blocks: &[crate::workshop::online::DescriptionBlock],
) -> Vec<(String, bool)> {
    let mut targets = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |url: &str, is_description: bool| {
        if !url.is_empty() && seen.insert(url.to_owned()) {
            targets.push((url.to_owned(), is_description));
        }
    };
    push(preview_url, false);
    for url in images {
        push(url, false);
    }
    for block in blocks {
        if block.kind == crate::workshop::online::DescriptionKind::Image {
            let url = block.url.as_deref().unwrap_or(block.text.as_str());
            push(url, true);
        }
    }
    targets
}

/// URLs to prefetch for the detail view: the summary preview, every gallery
/// image, and every inline description image in order. Empty entries and
/// duplicates are skipped so each image downloads once.
#[cfg(test)]
pub(super) fn workshop_detail_image_urls(
    preview_url: &str,
    images: &[String],
    blocks: &[crate::workshop::online::DescriptionBlock],
) -> Vec<String> {
    workshop_detail_image_targets(preview_url, images, blocks)
        .into_iter()
        .map(|(url, _)| url)
        .collect()
}

#[cfg(test)]
fn workshop_gallery_urls(preview_url: &str, images: &[String]) -> Vec<String> {
    workshop_detail_image_urls(preview_url, images, &[])
}

fn open_external_target(target: &str) -> std::io::Result<()> {
    if target.starts_with("https://")
        || target.starts_with("http://")
        || target.starts_with("steam://")
    {
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", target])
            .spawn()
            .map(|_| ())
    } else {
        std::process::Command::new("explorer.exe")
            .arg(target)
            .spawn()
            .map(|_| ())
    }
}

fn finalize_gallery_retry(detail: &mut ItemDetail, urls: &[String]) {
    for url in urls {
        detail.gallery_failures.remove(url);
    }
}
#[cfg(test)]
mod gallery_prefetch_tests {
    // Narrow import: a parent glob would bring in GPUI's `test` macro.
    use super::workshop_gallery_urls;

    #[test]
    fn gallery_prefetch_covers_every_steam_image_without_losing_the_preview() {
        let images: Vec<String> = (0..21)
            .map(|index| format!("https://images.steamusercontent.com/ugc/{index}/shot"))
            .collect();
        let urls = workshop_gallery_urls("https://images.steamusercontent.com/ugc/cover", &images);
        assert_eq!(urls.len(), 22);
        assert_eq!(urls[0], "https://images.steamusercontent.com/ugc/cover");
        for (index, image) in images.iter().enumerate() {
            assert_eq!(&urls[index + 1], image, "image {index}");
        }
        // The last gallery image is prefetched, so the overlay cannot leave it
        // on a skeleton forever.
        assert_eq!(urls.last(), images.last());
    }

    #[test]
    fn gallery_prefetch_skips_empty_entries_and_uses_the_same_order() {
        let images = vec![
            String::new(),
            "https://images.steamusercontent.com/ugc/1/a".into(),
            "https://images.steamusercontent.com/ugc/1/b".into(),
        ];
        let urls = workshop_gallery_urls("", &images);
        assert_eq!(
            urls,
            [
                "https://images.steamusercontent.com/ugc/1/a",
                "https://images.steamusercontent.com/ugc/1/b"
            ]
        );
    }

    #[test]
    fn detail_prefetch_includes_inline_description_images_and_deduplicates() {
        use super::workshop_detail_image_urls;
        use crate::workshop::online::{DescriptionBlock, DescriptionKind};

        let images = vec!["https://images.steamusercontent.com/ugc/1/shot".to_string()];
        let blocks = vec![
            DescriptionBlock {
                kind: DescriptionKind::Paragraph,
                text: "Intro text".into(),
                url: None,
            },
            DescriptionBlock {
                kind: DescriptionKind::Link,
                text: "https://steamcommunity.com/sharedfiles/filedetails/?id=2962681550".into(),
                url: Some("https://steamcommunity.com/sharedfiles/filedetails/?id=2962681550".into()),
            },
            DescriptionBlock {
                kind: DescriptionKind::Image,
                text: "https://images.steamusercontent.com/ugc/1/inline".into(),
                url: Some("https://images.steamusercontent.com/ugc/1/inline".into()),
            },
            DescriptionBlock {
                kind: DescriptionKind::Image,
                text: "https://images.steamusercontent.com/ugc/1/shot".into(),
                url: Some("https://images.steamusercontent.com/ugc/1/shot".into()),
            },
        ];
        let urls = workshop_detail_image_urls(
            "https://images.steamusercontent.com/ugc/1/cover",
            &images,
            &blocks,
        );
        assert_eq!(
            urls,
            [
                "https://images.steamusercontent.com/ugc/1/cover",
                "https://images.steamusercontent.com/ugc/1/shot",
                "https://images.steamusercontent.com/ugc/1/inline",
            ]
        );
    }
}
