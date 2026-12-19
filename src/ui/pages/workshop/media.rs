use super::super::*;
use crate::workshop;
use std::collections::HashSet;
use std::sync::Arc;
impl AppView {
    pub(super) fn load_workshop_covers(
        &mut self,
        rows: Arc<Vec<WorkshopItem>>,
        epoch: u64,
        cx: &mut Context<Self>,
    ) {
        let cache = self.data_root.join("workshop-cache");
        let mut seen = HashSet::new();
        let urls: Vec<_> = rows
            .iter()
            .filter(|item| item.preview_path.is_none() && !item.preview_url.is_empty())
            .map(|item| item.preview_url.clone())
            .filter(|url| seen.insert(url.clone()))
            .collect();

        // Limit network concurrency and drop unfinished batches on a new browse request.
        for lane in 0..4 {
            let urls: Vec<_> = urls.iter().skip(lane).step_by(4).cloned().collect();
            if urls.is_empty() {
                continue;
            }
            let cache = cache.clone();
            self.workshop_ui
                .cover_tasks
                .push(cx.spawn(async move |view, cx| {
                    let executor = cx.background_executor().clone();
                    for url in urls {
                        let (result, backdrop) = {
                            let url = url.clone();
                            let cache = cache.clone();
                            executor
                                .spawn(async move {
                                    let image = workshop::load_workshop_image(&cache, &url);
                                    let backdrop = image
                                        .as_ref()
                                        .ok()
                                        .and_then(|_| workshop::load_workshop_backdrop(&cache, &url).ok());
                                    (image, backdrop)
                                })
                                .await
                        };
                        let Ok(current) = view.update(cx, |this, cx| {
                            let ui = &mut this.workshop_ui;
                            if ui.browse_epoch != epoch {
                                return false;
                            }
                            match result {
                                Ok(path) => {
                                    ui.covers.insert(url.clone(), path);
                                    match backdrop {
                                        Some(path) => {
                                            ui.backdrop_failures.remove(&url);
                                            ui.backdrops.insert(url, path);
                                        }
                                        None => {
                                            ui.backdrop_failures.insert(url);
                                        }
                                    }
                                }
                                Err(_) => {
                                    // A failed cover settles to the plain surface
                                    // instead of pulsing forever.
                                    ui.cover_failures.insert(url);
                                }
                            }
                            cx.notify();
                            true
                        }) else {
                            break;
                        };
                        if !current {
                            break;
                        }
                    }
                }));
        }
    }
}
