use super::super::*;
use super::state::ItemDetail;
use crate::workshop;
use std::sync::Arc;
use std::sync::atomic::Ordering;

impl AppView {
    pub(super) fn workshop_catalog_translations(
        &self,
        names: impl Iterator<Item = String>,
        cx: &mut Context<Self>,
    ) -> (bool, std::collections::HashMap<String, String>) {
        use crate::ui::pages::mod_library::{
            ensure_mod_names_translated, translated_mod_names, translation_wanted,
        };

        if !translation_wanted(&self.settings) {
            return (false, Default::default());
        }
        let translations = translated_mod_names();
        let names: Vec<_> = names.filter(|name| !name.is_empty()).collect();
        if !names.is_empty() {
            ensure_mod_names_translated(self.settings.clone(), self.data_root.clone(), names, cx);
        }
        (true, translations)
    }

    pub(crate) fn clear_workshop_translations(&mut self) {
        let ui = &mut self.workshop_ui;
        ui.translation_epoch.fetch_add(1, Ordering::Relaxed);
        if let Some(detail) = ui.detail.as_mut() {
            detail.segment_translations.clear();
            detail.segment_errors.clear();
            detail.translating_segments.clear();
            detail.translation_busy = false;
        }
        ui.paradox.clear_translation();
    }

    fn workshop_translation_guard(&self) -> impl Fn() -> bool + Clone + Send + 'static {
        let detail_epoch = Arc::clone(&self.workshop_ui.detail_epoch);
        let translation_epoch = Arc::clone(&self.workshop_ui.translation_epoch);
        let detail = detail_epoch.load(Ordering::Relaxed);
        let translation = translation_epoch.load(Ordering::Relaxed);
        move || {
            detail_epoch.load(Ordering::Relaxed) == detail
                && translation_epoch.load(Ordering::Relaxed) == translation
        }
    }

    pub(super) fn translate_workshop_detail(&mut self, cx: &mut Context<Self>) {
        let Some(detail) = self.workshop_ui.detail.as_mut() else {
            return;
        };
        if detail.translation_busy || detail.detail_loading || !detail.translating_segments.is_empty() {
            return;
        }
        let segments = translation_segments(detail);
        if segments.is_empty() {
            return;
        }
        detail.translation_busy = true;
        detail.segment_errors.clear();
        let cache = self.data_root.join("workshop-cache");
        let settings = Arc::new(self.settings.clone());
        let is_current = self.workshop_translation_guard();
        cx.spawn(async move |view, cx| {
            let executor = cx.background_executor().clone();
            for (key, text) in segments {
                let cache = cache.clone();
                let settings = Arc::clone(&settings);
                let guard = is_current.clone();
                let source = text.clone();
                let result = executor
                    .spawn(async move {
                        workshop::translate_workshop_text_while(&cache, &text, &settings, guard)
                    })
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if !is_current() {
                        return;
                    }
                    if let Some(detail) = this.workshop_ui.detail.as_mut() {
                        match result {
                            Ok(translated) if translated.trim() != source.trim() => {
                                detail.segment_errors.remove(&key);
                                detail.segment_translations.insert(key, translated);
                            }
                            Ok(_) => {
                                detail.segment_errors.remove(&key);
                                detail.segment_translations.remove(&key);
                            }
                            Err(error) => {
                                detail.segment_errors.insert(key, error.to_string());
                            }
                        }
                        cx.notify();
                    }
                });
                if !is_current() {
                    break;
                }
            }
            let _ = view.update(cx, |this, cx| {
                if is_current() {
                    if let Some(detail) = this.workshop_ui.detail.as_mut() {
                        detail.translation_busy = false;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn translate_workshop_segment(
        &mut self,
        key: String,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let Some(detail) = self.workshop_ui.detail.as_mut() else {
            return;
        };
        if detail.translation_busy || text.trim().is_empty() || !detail.translating_segments.insert(key.clone()) {
            return;
        }
        let cache = self.data_root.join("workshop-cache");
        let settings = Arc::new(self.settings.clone());
        let is_current = self.workshop_translation_guard();
        cx.spawn(async move |view, cx| {
            let source = text.clone();
            let guard = is_current.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    workshop::translate_workshop_text_while(&cache, &text, &settings, guard)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                if !is_current() {
                    return;
                }
                if let Some(detail) = this.workshop_ui.detail.as_mut() {
                    detail.translating_segments.remove(&key);
                    match result {
                        Ok(translated) if translated.trim() != source.trim() => {
                            detail.segment_errors.remove(&key);
                            detail.segment_translations.insert(key, translated);
                        }
                        Ok(_) => {
                            detail.segment_errors.remove(&key);
                            detail.segment_translations.remove(&key);
                        }
                        Err(error) => {
                            detail.segment_errors.insert(key, error.to_string());
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

/// Every translatable unit of the open detail, in reading order.
///
/// The keys are exactly the ones the renderers read (`title`, `block:N`,
/// `comment:<start>:<index>`, `change:<page>:<index>`), so each original gets
/// its own translated line underneath it. Inline images and link URLs are not
/// prose and are not sent; a link-bearing paragraph is sent once with its
/// visible text and the link stays in place above the translation.
fn translation_segments(detail: &ItemDetail) -> Vec<(String, String)> {
    let mut segments = Vec::new();
    let item = detail
        .online
        .as_ref()
        .map_or(&detail.item, |result| &result.value.item);
    push_translation_segment(&mut segments, "title".into(), &item.title);
    let blocks = detail
        .online
        .as_ref()
        .filter(|result| !result.value.blocks.is_empty())
        .map(|result| result.value.blocks.clone())
        .unwrap_or_default();
    if blocks.is_empty() {
        let fallback = if detail.item.description.trim().is_empty() {
            item.description.as_str()
        } else {
            detail.item.description.as_str()
        };
        push_translation_segment(&mut segments, "description".into(), fallback);
    }
    for (index, block) in blocks.iter().enumerate() {
        if block.url.as_deref() != Some(block.text.as_str()) {
            push_translation_segment(&mut segments, format!("block:{index}"), &block.text);
        }
    }
    if let Some(comments) = detail.comments.as_ref() {
        for (index, comment) in comments.value.items.iter().enumerate() {
            push_translation_segment(
                &mut segments,
                format!("comment:{}:{index}", comments.value.start),
                &comment.text,
            );
        }
    }
    if let Some(changes) = detail.changelog.as_ref() {
        for (index, change) in changes.value.iter().enumerate() {
            push_translation_segment(
                &mut segments,
                format!("change:{}:{index}", detail.changelog_result_page),
                &change.text,
            );
        }
    }
    segments
}

fn push_translation_segment(segments: &mut Vec<(String, String)>, key: String, text: &str) {
    let text = text.trim();
    if !text.is_empty() {
        segments.push((key, text.to_owned()));
    }
}
#[cfg(test)]
mod translation_scope_tests {
    // Import only the items under test: a glob of the parent also brings in
    // GPUI's `test` attribute macro and makes `#[test]` recurse.
    use super::{push_translation_segment, translation_segments};

    #[test]
    fn translation_segments_are_per_item_and_skip_empty_text() {
        let mut segments = Vec::new();
        push_translation_segment(&mut segments, "title".into(), "Princes of Darkness");
        push_translation_segment(&mut segments, "block:0".into(), "  ");
        push_translation_segment(&mut segments, "block:1".into(), "Paragraph");
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].0, "title");
        assert_eq!(segments[1].0, "block:1");
    }

    #[test]
    fn the_whole_detail_is_split_per_paragraph_comment_and_update() {
        use crate::contracts::WorkshopItem;
        use crate::workshop::online::{
            DescriptionBlock, DescriptionKind, OnlineResult, WorkshopChange, WorkshopComment,
            WorkshopComments, WorkshopDetail,
        };
        let item = WorkshopItem {
            app_id: 1158310,
            id: "3344414337".into(),
            title: "Princes of Darkness+".into(),
            creator: "Paradox".into(),
            description: "Fallback".into(),
            preview_url: String::new(),
            preview_path: None,
            views: 0,
            subscriptions: 0,
            favorited: 0,
            vote_score: 0,
            created: 0,
            updated: 0,
            tags: Vec::new(),
            source: "network".into(),
            installed: false,
            local_path: None,
            update_available: false,
            dependency_ids: Vec::new(),
        };
        let detail = crate::ui::pages::workshop::state::ItemDetail {
            item: item.clone(),
            collection: false,
            tab: crate::ui::pages::workshop::state::DetailTab::Description,
            online: Some(OnlineResult {
                value: WorkshopDetail {
                    blocks: vec![
                        DescriptionBlock {
                            kind: DescriptionKind::Heading,
                            text: "Features".into(),
                            url: None,
                        },
                        DescriptionBlock {
                            kind: DescriptionKind::Paragraph,
                            text: "Added in 1.0".into(),
                            url: None,
                        },
                        DescriptionBlock {
                            kind: DescriptionKind::Paragraph,
                            text: "https://images.steamusercontent.com/ugc/1/a".into(),
                            url: Some("https://images.steamusercontent.com/ugc/1/a".into()),
                        },
                        DescriptionBlock {
                            kind: DescriptionKind::ListItem,
                            text: "First".into(),
                            url: None,
                        },
                    ],
                    item,
                    creator_id: None,
                    creator_url: None,
                    creator_avatar_url: None,
                    creator_avatar_frame_url: None,
                    creator_status: crate::workshop::online::PersonaStatus::Unknown,
                    creator_status_text: None,
                    images: Vec::new(),
                    links: Vec::new(),
                    dependencies: Vec::new(),
                    collection_items: Vec::new(),
                    collections_url: None,
                    dependents_url: None,
                    url: String::new(),
                },
                source: "network".into(),
                warning: None,
            }),
            detail_loading: false,
            detail_error: None,
            account: None,
            account_error: None,
            segment_translations: Default::default(),
            segment_errors: Default::default(),
            translating_segments: Default::default(),
            translation_busy: false,
            comments: Some(OnlineResult {
                value: WorkshopComments {
                    items: vec![
                        WorkshopComment {
                            author: "A".into(),
                            author_url: None,
                            author_avatar_url: None,
                            author_avatar_frame_url: None,
                            author_status: crate::workshop::online::PersonaStatus::Unknown,
                            date: "1".into(),
                            text: "First comment".into(),
                        },
                        WorkshopComment {
                            author: "B".into(),
                            author_url: None,
                            author_avatar_url: None,
                            author_avatar_frame_url: None,
                            author_status: crate::workshop::online::PersonaStatus::Unknown,
                            date: "2".into(),
                            text: "Second comment".into(),
                        },
                    ],
                    start: 0,
                    total: 2,
                },
                source: "network".into(),
                warning: None,
            }),
            comments_start: 0,
            comments_loading: false,
            comments_error: None,
            changelog: Some(OnlineResult {
                value: vec![
                    WorkshopChange {
                        date: "1".into(),
                        text: "Update one".into(),
                    },
                    WorkshopChange {
                        date: "2".into(),
                        text: "Update two".into(),
                    },
                ],
                source: "network".into(),
                warning: None,
            }),
            changelog_page: 3,
            changelog_result_page: 2,
            changelog_loading: false,
            changelog_error: None,
            gallery: Default::default(),
            gallery_failures: Default::default(),
        };
        let segments = translation_segments(&detail);
        let keys: Vec<&str> = segments.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "title",
                "block:0",
                "block:1",
                "block:3",
                "comment:0:0",
                "comment:0:1",
                "change:2:0",
                "change:2:1",
            ]
        );
        // The inline image URL is at block 2 and is not sent as prose.
        assert!(!segments.iter().any(|(key, _)| key == "block:2"));
        assert_eq!(segments[0].1, "Princes of Darkness+");
        assert_eq!(segments[3].1, "First");
        assert_eq!(segments[7].1, "Update two");
    }
}
