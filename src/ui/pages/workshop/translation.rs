use super::super::*;
use crate::workshop;
use std::sync::Arc;
use std::sync::atomic::Ordering;

impl AppView {
    pub(super) fn translate_workshop_detail(&mut self, cx: &mut Context<Self>) {
        let epoch = self.workshop_ui.detail_epoch.load(Ordering::Relaxed);
        let Some(detail) = self.workshop_ui.detail.as_mut() else {
            return;
        };
        if detail.translation_busy {
            return;
        }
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
                    format!("change:{}:{index}", detail.changelog_page),
                    &change.text,
                );
            }
        }
        if segments.is_empty() {
            return;
        }
        detail.translation_busy = true;
        detail.segment_errors.clear();
        let cache = self.data_root.join("workshop-cache");
        let current_epoch = Arc::clone(&self.workshop_ui.detail_epoch);
        cx.spawn(async move |view, cx| {
            let executor = cx.background_executor().clone();
            for (key, text) in segments.clone() {
                let cache = cache.clone();
                let guard = Arc::clone(&current_epoch);
                let source = text.clone();
                let result = executor
                    .spawn(async move {
                        workshop::translate_workshop_text_while(&cache, &text, || {
                            guard.load(Ordering::Relaxed) == epoch
                        })
                    })
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.workshop_ui.detail_epoch.load(Ordering::Relaxed) != epoch {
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
                if view.update(cx, |this, _| this.workshop_ui.detail_epoch.load(Ordering::Relaxed) != epoch).unwrap_or(true) {
                    break;
                }
            }
            let _ = view.update(cx, |this, cx| {
                if this.workshop_ui.detail_epoch.load(Ordering::Relaxed) == epoch {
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
        let epoch = self.workshop_ui.detail_epoch.load(Ordering::Relaxed);
        let cache = self.data_root.join("workshop-cache");
        let current_epoch = Arc::clone(&self.workshop_ui.detail_epoch);
        cx.spawn(async move |view, cx| {
            let source = text.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    workshop::translate_workshop_text_while(&cache, &text, || {
                        current_epoch.load(Ordering::Relaxed) == epoch
                    })
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.workshop_ui.detail_epoch.load(Ordering::Relaxed) != epoch {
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
        })
        .detach();
        cx.notify();
    }
}

fn push_translation_segment(segments: &mut Vec<(String, String)>, key: String, text: &str) {
    let text = text.trim();
    if !text.is_empty() {
        segments.push((key, text.to_owned()));
    }
}
