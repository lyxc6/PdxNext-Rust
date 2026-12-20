//! Playset shared state: sort preview encoding, metrics and row helpers.

//! Playset operations, sort preview, drag state and shared list metrics.


use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::{Icon, IconName};
use gpui_kit::component::label::Label;
use gpui_kit::*;
use gpui_kit::component::Sizable as _;


use crate::ui::shared::*;
use crate::ui::theme;


const PLAYSET_SORT_PREVIEW_PREFIX: &str = "__pdxnext_sort_preview__:";
const PLAYSET_ORDER_EDIT_PREFIX: &str = "__pdxnext_order_edit__:";

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct PlaysetSortPreview {
    pub(crate) set_id: String,
    pub(crate) mode: String,
    pub(crate) before: Vec<String>,
    pub(crate) after: Vec<String>,
    pub(crate) warnings: Vec<String>,
    pub(crate) applied: bool,
    pub(crate) name_draft: String,
}

pub(crate) fn encode_playset_sort_preview(preview: &PlaysetSortPreview) -> String {
    let body = serde_json::to_string(preview).unwrap_or_default();
    format!("{PLAYSET_SORT_PREVIEW_PREFIX}{body}")
}

pub(crate) fn decode_playset_sort_preview(value: &str) -> Option<PlaysetSortPreview> {
    let body = value.strip_prefix(PLAYSET_SORT_PREVIEW_PREFIX)?;
    serde_json::from_str(body).ok()
}

pub(crate) fn encode_playset_order_edit(set_id: &str, mod_id: &str) -> String {
    format!("{PLAYSET_ORDER_EDIT_PREFIX}{set_id}\u{1f}{mod_id}")
}

pub(crate) fn decode_playset_order_edit(value: &str) -> Option<(String, String)> {
    let body = value.strip_prefix(PLAYSET_ORDER_EDIT_PREFIX)?;
    let (set_id, mod_id) = body.split_once('\u{1f}')?;
    Some((set_id.to_string(), mod_id.to_string()))
}

pub(crate) fn auto_sort_mode_key(mode: crate::mods::AutoSortMode) -> &'static str {
    match mode {
        crate::mods::AutoSortMode::Footprint => "footprint",
        crate::mods::AutoSortMode::Dependencies => "dependencies",
        crate::mods::AutoSortMode::Alphabetical => "alphabetical",
    }
}

pub(crate) fn auto_sort_mode_from_key(value: &str) -> crate::mods::AutoSortMode {
    match value {
        "footprint" => crate::mods::AutoSortMode::Footprint,
        "alphabetical" => crate::mods::AutoSortMode::Alphabetical,
        _ => crate::mods::AutoSortMode::Dependencies,
    }
}

pub(crate) fn auto_sort_mode_label(mode: crate::mods::AutoSortMode, lang: Lang) -> &'static str {
    match (mode, lang) {
        (crate::mods::AutoSortMode::Footprint, Lang::Zh) => "足迹",
        (crate::mods::AutoSortMode::Footprint, Lang::En) => "Footprint",
        (crate::mods::AutoSortMode::Dependencies, Lang::Zh) => "依赖",
        (crate::mods::AutoSortMode::Dependencies, Lang::En) => "Dependencies",
        (crate::mods::AutoSortMode::Alphabetical, Lang::Zh) => "名称",
        (crate::mods::AutoSortMode::Alphabetical, Lang::En) => "Name",
    }
}

/// Payload for reordering the playset load order by dragging a row.
#[derive(Clone)]
pub(crate) struct PlaySetModDrag {
    pub(crate) set_id: String,
    pub(crate) mod_id: String,
    pub(crate) label: String,
}

/// The floating preview that follows the pointer while a load-order row is
/// dragged. It is only mounted for the duration of the drag.
pub(crate) struct PlaysetDragGhost {
    pub(crate) label: String,
    pub(crate) position: Point<Pixels>,
}

impl Render for PlaysetDragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .pl(self.position.x - px(96.0))
            .pt(self.position.y - px(16.0))
            .child(
                div()
                    .w(px(192.0))
                    .h(px(32.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(gpui::rgb(theme::SURFACE_HI()))
                    .border_1()
                    .border_color(gpui::rgb(theme::ACCENT()))
                    .text_color(gpui::rgb(theme::TEXT()))
                    .child(Label::new(self.label.clone())),
            )
    }
}


#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaysetListMetrics {
    pub(crate) row_height: f32,
    pub(crate) header_height: f32,
    /// Whether a row has room for the secondary metadata line.
    pub(crate) two_line: bool,
    pub(crate) position_width: f32,
    pub(crate) status_width: f32,
    pub(crate) action_width: f32,
    /// Minimum click target height inside a row.
    pub(crate) hit_height: f32,
}

pub(crate) fn playset_list_metrics() -> PlaysetListMetrics {
    let typography = theme::typography();
    let row_height = typography.line_height();
    PlaysetListMetrics {
        row_height,
        header_height: (row_height - 6.0).clamp(24.0, 34.0),
        two_line: row_height >= 34.0,
        position_width: 24.0,
        status_width: 40.0,
        action_width: 160.0,
        hit_height: (row_height * 0.5).max(24.0),
    }
}

/// Viewport height for a playset list, kept an exact multiple of the row
/// height so a virtual list never leaves a half row at the edge.
pub(crate) fn playset_viewport_height(
    row_height: f32,
    min_rows: f32,
    max_rows: f32,
    item_count: f32,
) -> f32 {
    let rows = item_count.clamp(min_rows, max_rows);
    (rows * row_height).max(row_height)
}

/// A label that follows the shared typography instead of the rem presets.
#[track_caller]
pub(crate) fn playset_typography_label(
    value: impl Into<SharedString>,
    size: f32,
    family: &str,
    color: u32,
    semibold: bool,
) -> Label {
    let label = Label::new(value)
        .text_color(gpui::rgb(color))
        .text_size(px(size))
        .font_family(family.to_string());
    if semibold {
        label.font_semibold()
    } else {
        label
    }
}

/// Column header of the load order table, aligned with the row columns.
pub(crate) fn playset_load_order_header(
    lang: Lang,
    metrics: &PlaysetListMetrics,
    enabled: usize,
    total: usize,
) -> Div {
    let typography = theme::typography();
    let size = typography.helper();
    let family = typography.font_family.clone();
    div()
        .w_full()
        .h(px(metrics.header_height))
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .px_3()
        .border_b_1()
        .border_color(gpui::rgb(theme::BORDER_SOFT()))
        .child(
            div()
                .w(px(metrics.position_width))
                .flex_shrink_0()
                .child(playset_typography_label(
                    "#",
                    size,
                    &family,
                    theme::MUTED(),
                    false,
                )),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(playset_typography_label(
                    format!(
                        "{} · {} / {}",
                        pick(lang, "加载顺序", "Load order"),
                        enabled,
                        total
                    ),
                    size,
                    &family,
                    theme::MUTED(),
                    false,
                )),
        )
        .child(
            div()
                .w(px(metrics.status_width))
                .flex_shrink_0()
                .child(playset_typography_label(
                    pick(lang, "状态", "Status"),
                    size,
                    &family,
                    theme::MUTED(),
                    false,
                )),
        )
        .child(
            div()
                .w(px(metrics.action_width))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .child(playset_typography_label(
                    pick(lang, "操作", "Action"),
                    size,
                    &family,
                    theme::MUTED(),
                    false,
                )),
        )
}



/// Shared visual specification for every button on the playset page.
/// All tones use the same compact height, padding and six-DIP rounding so the
/// top toolbar, row actions and subpage footer cannot drift apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaysetButtonTone {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlaysetButtonSpec {
    pub(crate) height: u32,
    pub(crate) radius: u32,
    pub(crate) compact: bool,
}

impl PlaysetButtonSpec {
    pub(crate) fn for_typography(typography: &theme::Typography) -> Self {
        Self::for_scale(typography.scale())
    }

    pub(crate) fn for_scale(scale: f32) -> Self {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale.clamp(0.75, 2.0)
        } else {
            1.0
        };
        Self {
            height: (32.0 * scale).round() as u32,
            radius: 6,
            compact: true,
        }
    }

    pub(crate) fn control_height(self) -> f32 {
        self.height as f32
    }
}

pub(crate) fn playset_button_spec() -> PlaysetButtonSpec {
    PlaysetButtonSpec::for_typography(&theme::typography())
}

/// The single style entry point for every visible playset action button.
/// Keeping tone selection here means the toolbar, row actions, forms and
/// subpage footers cannot diverge in height, rounding, border or states.
fn playset_button_base(
    id: impl Into<ElementId>,
    tone: PlaysetButtonTone,
) -> KitButton {
    let spec = playset_button_spec();
    match tone {
        PlaysetButtonTone::Primary => KitButton::new(id).primary(),
        PlaysetButtonTone::Secondary => KitButton::new(id).secondary(),
        PlaysetButtonTone::Ghost => KitButton::new(id).ghost(),
        PlaysetButtonTone::Danger => KitButton::new(id).danger(),
    }
    .small()
    .compact()
    .outline()
    .h(px(spec.control_height()))
    .px_2()
    .rounded(px(spec.radius as f32))
    .gap_1()
    .whitespace_nowrap()
}

pub(crate) fn playset_kit_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    tone: PlaysetButtonTone,
) -> KitButton {
    playset_button_base(id, tone).label(label)
}

pub(crate) fn playset_text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    aria: impl Into<SharedString>,
    tone: PlaysetButtonTone,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    playset_kit_button(id, label, tone)
        .accessibility_label(aria)
        .on_click(on_click)
        .into_any_element()
}

/// Plus glyph from the bundled Kit icon set, sized like the other row icons.
pub(crate) fn playset_add_icon() -> Icon {
    Icon::default().path("icons/plus.svg")
}

pub(crate) fn playset_icon_button(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    tone: PlaysetButtonTone,
) -> KitButton {
    let label: SharedString = label.into();
    playset_button_base(id, tone)
        .icon(icon)
        .accessibility_label(label.clone())
        .tooltip(label)
}

#[cfg(test)]
mod playset_button_style_tests {
    /// The three toolbar action ids, the row action ids and the subpage footer
    /// ids must all be created through the same helper so their Kit styling
    /// cannot diverge again.
    #[test]
    fn toolbar_row_and_subpage_actions_share_the_kit_button_factory() {
        let chrome = include_str!("chrome.rs");
        let render = include_str!("render.rs");
        for needle in [
            "playset_kit_button(\"playsets-selector\"",
            "playsets-add-mods",
            "playsets-more",
            "playset-add-confirm",
        ] {
            assert!(
                chrome.contains(needle) || render.contains(needle),
                "missing unified action {needle}"
            );
        }
        assert!(!chrome.contains("action_button("));
        assert!(!chrome.contains("dense_button("));
        assert!(!render.contains("action_button("));
        assert!(!render.contains("dense_button("));
        assert!(chrome.contains("playset_kit_button("));
        assert!(render.contains("playset_kit_button("));
    }

    #[test]
    fn split_divider_uses_an_empty_drag_preview_and_pointer_delta() {
        let render = include_str!("render.rs");
        assert!(render.contains("cx.new(|_| Empty)"));
        assert!(!render.contains("label: \"↔\".to_string()"));
        assert!(!render.contains('↔'));
        assert!(render.contains("split_ratio_after_drag("));
        assert!(render.contains("split_drag_origin_x"));
        assert!(render.contains(".set_split_ratio(ratio)"));
        assert!(render.contains("this.finish_playset_split_drag(cx)"));
    }

    #[test]
    fn top_bar_actions_reuse_add_mods_kit_secondary_configuration() {
        let chrome = include_str!("chrome.rs");
        let compact: String = chrome.split_whitespace().collect();
        let add_start = compact
            .find("playset_kit_button(\"playsets-add-mods\",")
            .expect("add mods button");
        let add_tail = &compact[add_start..];
        let add_end = add_tail.find(".icon(").expect("add mods icon");
        let add_call = &add_tail[..add_end];
        assert!(add_call.contains("PlaysetButtonTone::Secondary"));
        assert!(!add_call.contains("PlaysetButtonTone::Ghost"));

        let layout_start = compact
            .find("playset_kit_button(layout_id,layout_text,")
            .expect("layout button");
        let layout_tail = &compact[layout_start..];
        let layout_end = layout_tail.find(".icon(").expect("layout icon");
        let layout_call = &layout_tail[..layout_end];
        assert!(layout_call.contains("PlaysetButtonTone::Secondary"));
        assert!(!layout_call.contains("PlaysetButtonTone::Ghost"));

        let more_start = compact
            .find("playset_kit_button(\"playsets-more\",")
            .expect("more button");
        let more_tail = &compact[more_start..];
        let more_end = more_tail.find(".icon(").expect("more icon");
        let more_call = &more_tail[..more_end];
        assert!(more_call.contains("PlaysetButtonTone::Secondary"));
        assert!(!more_call.contains("PlaysetButtonTone::Ghost"));

        let branch_start = add_tail.find("ifadd_two_column{").expect("two-column branch");
        let branch_tail = &add_tail[branch_start..];
        let branch_end = branch_tail.find("}else{").expect("single-column branch");
        let two_column_branch = &branch_tail[..branch_end];
        assert!(two_column_branch.contains(
            "this.playset_page.left_scroll.scroll_to_item(0,ScrollStrategy::Top)"
        ));
        assert!(two_column_branch
            .contains("this.playset_candidate_input.update(cx,|state,cx|state.focus(window,cx))"));
        assert!(branch_tail.contains("}else{this.enter_add_mods_subpage(window,cx);}"));
    }

    #[test]
    fn right_pane_empty_state_points_to_the_left_pane() {
        let layout = include_str!("layout.rs");
        assert!(layout.contains("add from the left pane"));
    }
}
#[cfg(test)]
mod playset_preview_tests {
    use super::{
        auto_sort_mode_from_key, auto_sort_mode_key, auto_sort_mode_label,
        decode_playset_order_edit, decode_playset_sort_preview, encode_playset_order_edit,
        encode_playset_sort_preview, PlaysetSortPreview, PLAYSET_ORDER_EDIT_PREFIX,
        PLAYSET_SORT_PREVIEW_PREFIX,
    };
    use crate::mods::AutoSortMode;
    use crate::ui::shared::Lang;

    fn sample_preview() -> PlaysetSortPreview {
        PlaysetSortPreview {
            set_id: "set-1".to_string(),
            mode: "dependencies".to_string(),
            before: vec!["mod/a.mod".to_string(), "mod/b.mod".to_string()],
            after: vec!["mod/b.mod".to_string(), "mod/a.mod".to_string()],
            warnings: vec!["cycle".to_string()],
            applied: false,
            name_draft: "My set".to_string(),
        }
    }

    #[::core::prelude::v1::test]
    fn playset_buttons_share_one_style_baseline() {
        let baseline = super::PlaysetButtonSpec::for_scale(1.0);
        assert_eq!(baseline.height, 32);
        assert_eq!(baseline.radius, 6);
        assert!(baseline.compact);
        for scale in [0.75, 1.0, 1.25, 1.5, 2.0] {
            assert_eq!(
                super::PlaysetButtonSpec::for_scale(scale).height,
                (32.0 * scale).round() as u32,
            );
            assert_eq!(super::PlaysetButtonSpec::for_scale(scale).radius, 6);
        }
        assert_eq!(super::PlaysetButtonSpec::for_scale(f32::NAN).height, 32);
        assert_eq!(super::PlaysetButtonSpec::for_scale(f32::INFINITY).height, 32);
        assert_eq!(super::PlaysetButtonSpec::for_scale(0.0).height, 32);
    }

    #[test]
    fn sort_preview_round_trips_through_the_shared_draft() {
        let encoded = encode_playset_sort_preview(&sample_preview());
        assert!(encoded.starts_with(PLAYSET_SORT_PREVIEW_PREFIX));
        let decoded = decode_playset_sort_preview(&encoded).unwrap();
        assert_eq!(decoded.set_id, "set-1");
        assert_eq!(decoded.after, vec!["mod/b.mod", "mod/a.mod"]);
        assert_eq!(decoded.name_draft, "My set");
        assert!(!decoded.applied);
        assert!(decode_playset_sort_preview("plain playset name").is_none());
    }

    #[test]
    fn applied_preview_keeps_its_flag_and_can_be_undone_by_before_order() {
        let mut preview = sample_preview();
        preview.applied = true;
        let decoded = decode_playset_sort_preview(&encode_playset_sort_preview(&preview)).unwrap();
        assert!(decoded.applied);
        assert_eq!(decoded.before, vec!["mod/a.mod", "mod/b.mod"]);
    }

    #[test]
    fn order_edit_round_trips_and_rejects_plain_names() {
        let encoded = encode_playset_order_edit("set-9", "mod/x.mod");
        assert!(encoded.starts_with(PLAYSET_ORDER_EDIT_PREFIX));
        assert_eq!(
            decode_playset_order_edit(&encoded),
            Some(("set-9".to_string(), "mod/x.mod".to_string()))
        );
        assert!(decode_playset_order_edit("set-9").is_none());
        assert!(decode_playset_order_edit("plain name").is_none());
    }

    #[test]
    fn auto_sort_mode_keys_round_trip_for_every_mode() {
        for mode in [
            AutoSortMode::Dependencies,
            AutoSortMode::Alphabetical,
            AutoSortMode::Footprint,
        ] {
            assert_eq!(auto_sort_mode_from_key(auto_sort_mode_key(mode)), mode);
            assert!(!auto_sort_mode_label(mode, Lang::Zh).is_empty());
            assert!(!auto_sort_mode_label(mode, Lang::En).is_empty());
        }
        assert_eq!(
            auto_sort_mode_from_key("unknown"),
            AutoSortMode::Dependencies
        );
    }
}
