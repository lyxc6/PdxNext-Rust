//! DLC cover cards.

use crate::ui::pages::*;
use crate::contracts::{DlcEntry};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::*;
use std::collections::HashMap;

use crate::ui::motion;
use crate::ui::theme;
use crate::ui::shell::AppView;

use super::state::*;

pub(super) fn render_cover(
    entry: &DlcEntry,
    page: &DlcPage,
    lang: Lang,
    cover_runs: &HashMap<String, motion::MotionRun>,
    resolution: motion::MotionResolution,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let active = page.selected.as_deref() == Some(entry.id.as_str());
    let fallback_name = entry.name.clone();
    let image: AnyElement = match &entry.thumbnail_path {
        Some(path) => {
            let image = img(path.clone())
                .w_full()
                .h_full()
                .object_fit(ObjectFit::Cover)
                .with_fallback(move || cover_placeholder(&fallback_name).into_any_element());
            match cover_runs.get(&entry.id).cloned() {
                Some(run) => run.animate(
                    motion::MotionSpec::preset(motion::MotionPreset::Quick),
                    resolution,
                    image,
                    |this, value| this.opacity(value),
                ),
                None => image.into_any_element(),
            }
        }
        None => cover_placeholder(&entry.name).into_any_element(),
    };
    let frame = div()
        .w_full()
        .aspect_ratio(COVER_RATIO)
        .rounded_md()
        .overflow_hidden()
        .bg(gpui::rgb(theme::SURFACE_HI()));
    let artwork = if active {
        frame
            .border_2()
            .border_color(gpui::rgb(theme::ACCENT()))
            .child(image)
    } else {
        frame.child(image)
    };
    let status_text = cover_status(entry, lang);
    let name = entry.name.clone();
    div()
        .id(format!("dlc-card-{}", entry.id))
        .role(gpui_kit::accesskit::Role::Button)
        .aria_label(name.clone())
        .aria_selected(active)
        .aria_expanded(active)
        .accessibility_id(format!("button.dlc.{}", entry.id))
        .cursor_pointer()
        .on_click(cx.listener({
            let id = entry.id.clone();
            let focus = page.focus.clone();
            move |this, _, window, cx| {
                // Keep arrow-key navigation working after a pointer click.
                focus.focus(window, cx);
                let next = if this.dlc_page.selected.as_deref() == Some(&id) {
                    None
                } else {
                    Some(id.clone())
                };
                this.select_dlc(next, cx);
            }
        }))
        .flex_1()
        .min_w_0()
        .rounded_lg()
        .flex()
        .flex_col()
        .gap_2()
        .when(active, |this| this.bg(gpui::rgb(theme::SURFACE_HI())))
        .hover(|style| style.bg(gpui::rgb(theme::SURFACE_HI())))
        .child(artwork)
        .child(div().min_w_0().px_1().child(styled_text(
            name,
            TextKind::Body,
            theme::TEXT(),
            false,
        )))
        .when_some(page.localized_name(entry).map(str::to_string), |this, localized| {
            this.child(div().min_w_0().px_1().child(styled_text(
                localized,
                TextKind::Tiny,
                theme::MUTED(),
                false,
            )))
        })
        .child(div().min_w_0().px_1().pb_1().child(styled_text(
            status_text,
            TextKind::Tiny,
            theme::MUTED(),
            false,
        )))
        .into_any_element()
}

pub(super) fn cover_placeholder(name: &str) -> impl IntoElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(styled_text(
            name.chars()
                .next()
                .unwrap_or('D')
                .to_uppercase()
                .to_string(),
            TextKind::Display,
            theme::MUTED(),
            false,
        ))
}

pub(super) fn cover_status(entry: &DlcEntry, lang: Lang) -> &'static str {
    match (entry.owned, entry.manageable, entry.enabled) {
        (Some(true), true, true) => pick(lang, "已拥有 · 已启用", "Owned · Enabled"),
        (Some(true), true, false) => pick(lang, "已拥有 · 已停用", "Owned · Disabled"),
        (Some(true), false, _) => pick(lang, "已拥有 · Steam 管理", "Owned · Via Steam"),
        (Some(false), _, _) => Filter::NotOwned.label(lang),
        (None, true, true) => pick(lang, "授权未知 · 配置已启用", "Unknown · Enabled in config"),
        (None, true, false) => pick(lang, "授权未知 · 配置已停用", "Unknown · Disabled in config"),
        (None, false, _) => pick(lang, "授权未知 · Steam 管理", "Unknown · Via Steam"),
    }
}

pub(super) fn ownership_label(entry: &DlcEntry, lang: Lang) -> &'static str {
    match entry.owned {
        Some(true) => Filter::Owned.label(lang),
        Some(false) => Filter::NotOwned.label(lang),
        None => Filter::Unknown.label(lang),
    }
}
