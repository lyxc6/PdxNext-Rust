use super::browse::{
    compact_page_numbers, gallery_layout, gallery_text_height, paging_state, skeleton_row_count,
    view_mode_label,
};
use super::super::state::ViewMode;
use gpui_kit::px;
use super::shared::{changelog_page_targets, compact_count, subscription_state_summary, workshop_state_label};
use crate::contracts::WorkshopItem;
use crate::ui::theme;
use crate::ui::shared::Lang;
use crate::workshop::subscription::SubscriptionState;

fn item() -> WorkshopItem {
    WorkshopItem {
        app_id: 255710,
        id: "42".to_string(),
        title: "Item".to_string(),
        creator: String::new(),
        description: String::new(),
        preview_url: String::new(),
        preview_path: None,
        views: 0,
        subscriptions: 0,
        favorited: 0,
        vote_score: 0,
        created: 0,
        updated: 0,
        tags: Vec::new(),
        source: String::new(),
        installed: true,
        local_path: None,
        update_available: true,
        dependency_ids: Vec::new(),
    }
}

fn state(
    subscribed: bool,
    installed: bool,
    needs_update: bool,
    downloading: bool,
    download_pending: bool,
    disabled_locally: bool,
) -> SubscriptionState {
    SubscriptionState {
        subscribed,
        installed,
        needs_update,
        downloading,
        download_pending,
        disabled_locally,
    }
}

#[test]
fn steam_state_is_shown_with_download_before_subscription() {
    let item = item();
    assert_eq!(
        workshop_state_label(None, &item, Lang::Zh),
        Some("有更新")
    );
    assert_eq!(
        workshop_state_label(Some(state(true, true, true, true, true, false)), &item, Lang::Zh),
        Some("下载中")
    );
    assert_eq!(
        workshop_state_label(Some(state(true, true, false, false, true, false)), &item, Lang::Zh),
        Some("下载中")
    );
    assert_eq!(
        workshop_state_label(Some(state(true, true, true, false, false, false)), &item, Lang::Zh),
        Some("有更新")
    );
    assert_eq!(
        workshop_state_label(Some(state(true, true, false, false, false, false)), &item, Lang::Zh),
        Some("已订阅")
    );
    assert_eq!(
        workshop_state_label(Some(state(false, true, false, false, false, false)), &item, Lang::Zh),
        Some("已安装")
    );
    assert_eq!(
        workshop_state_label(Some(state(false, false, false, false, false, false)), &item, Lang::Zh),
        None
    );
    assert_eq!(
        workshop_state_label(Some(state(true, true, false, false, false, true)), &item, Lang::Zh),
        Some("Steam 中已停用")
    );
}

#[test]
fn the_detail_summary_lists_every_steam_flag() {
    assert_eq!(
        subscription_state_summary(state(true, true, true, true, true, true), Lang::Zh),
        "已订阅 · 已安装 · 下载中 · 等待下载 · 需要更新 · Steam 中已停用"
    );
    assert_eq!(
        subscription_state_summary(state(false, false, false, false, false, false), Lang::Zh),
        "未订阅"
    );
    assert_eq!(
        subscription_state_summary(state(false, true, false, false, false, true), Lang::En),
        "Installed · Disabled in Steam"
    );
}

#[test]
fn compact_counts_stay_short() {
    assert_eq!(compact_count(0), "0");
    assert_eq!(compact_count(999), "999");
    assert_eq!(compact_count(1_500), "1.5k");
    assert_eq!(compact_count(2_400_000), "2.4M");
}

#[test]
fn the_text_block_under_a_cover_follows_the_density() {
    let compact = theme::Typography::resolve("compact", 0, 100, theme::FONT_UI);
    let standard = theme::Typography::resolve("standard", 0, 100, theme::FONT_UI);
    let loose = theme::Typography::resolve("loose", 0, 100, theme::FONT_UI);

    assert!(gallery_text_height(&compact) < gallery_text_height(&standard));
    assert!(gallery_text_height(&standard) < gallery_text_height(&loose));
    assert_eq!(standard.line_height, 36.0);
    assert_eq!(compact.line_height, 30.0);
    assert_eq!(loose.line_height, 44.0);
}

#[test]
fn changelog_paging_offers_a_next_page_only_after_a_full_page() {
    assert_eq!(changelog_page_targets(1, 10, false), (None, Some(2)));
    assert_eq!(changelog_page_targets(1, 4, false), (None, None));
    assert_eq!(changelog_page_targets(3, 10, false), (Some(2), Some(4)));
    assert_eq!(changelog_page_targets(2, 3, false), (Some(1), None));
    assert_eq!(changelog_page_targets(2, 10, true), (None, None));
}

#[test]
fn the_footer_keeps_page_context_but_drops_numbers_when_narrow() {
    assert!(compact_page_numbers(5, 20, true).is_empty());
    assert!(compact_page_numbers(1, 1, false).is_empty());
    let wide = compact_page_numbers(5, 20, false);
    assert_eq!(wide, [1, 4, 5, 6, 20]);
    let edge = compact_page_numbers(20, 20, false);
    assert_eq!(edge, [1, 19, 20]);
}

#[test]
fn a_pending_page_keeps_the_previous_caption_instead_of_2_over_1() {
    // The result on screen is page 1 of 1 while page 2 is still loading.
    let loading = paging_state(Some((1, 1)), true);
    assert_eq!(loading.page, 1);
    assert_eq!(loading.total, Some(1));
    assert_eq!((loading.prev, loading.next), (None, None));
    // A response that reports page 3 of 1 is clamped, never "3 / 1".
    let clamped = paging_state(Some((3, 1)), false);
    assert_eq!(clamped.page, 1);
    assert_eq!(clamped.total, Some(1));
    // Without any result the total stays unknown instead of being invented.
    let unknown = paging_state(None, true);
    assert_eq!(unknown.total, None);
    assert_eq!((unknown.prev, unknown.next), (None, None));
    // A known multi-page result enables both boundaries in the middle.
    let middle = paging_state(Some((2, 3)), false);
    assert_eq!(
        (middle.page, middle.total, middle.prev, middle.next),
        (2, Some(3), Some(1), Some(3))
    );
}

#[test]
fn page_shortcuts_never_leave_the_known_range() {
    assert_eq!(compact_page_numbers(0, 5, false), [1, 2, 5]);
    assert_eq!(compact_page_numbers(3, 1, false), Vec::<u32>::new());
    assert_eq!(compact_page_numbers(9, 5, false), [1, 4, 5]);
    assert_eq!(compact_page_numbers(5, 5, false), [1, 4, 5]);
}
#[test]
fn the_gallery_uses_the_available_width_without_exceeding_five_columns() {
    for width in [560.0, 720.0, 1100.0, 1920.0] {
        let (columns, cell) = gallery_layout(px(width), 192.0);
        assert!((1..=5).contains(&columns), "{width}: {columns}");
        assert!(cell >= 160.0, "{width}: {cell}");
    }
    let (narrow, _) = gallery_layout(px(560.0), 192.0);
    let (wide, _) = gallery_layout(px(1920.0), 192.0);
    assert!(narrow <= wide);
    assert_eq!(wide, 5);
    // Collapsing the sidebar gains columns instead of losing them.
    let (collapsed, _) = gallery_layout(px(560.0), 56.0);
    assert!(collapsed >= narrow);
}
#[test]
fn the_view_entry_names_the_active_layout() {
    assert_eq!(view_mode_label(ViewMode::Grid, Lang::Zh), "网格");
    assert_eq!(view_mode_label(ViewMode::Compact, Lang::En), "Compact");
    assert_eq!(view_mode_label(ViewMode::List, Lang::Zh), "详细列表");
}

#[test]
fn skeleton_rows_cover_the_available_gallery_height() {
    let row_height = 240.0;
    for viewport_height in [420.0, 620.0, 840.0, 1200.0] {
        let rows = skeleton_row_count(viewport_height, row_height);
        let available = (viewport_height - 180.0).max(176.0);
        assert!((1..=8).contains(&rows), "height {viewport_height}: {rows}");
        assert!(
            rows as f32 * row_height >= available - 0.01,
            "height {viewport_height}: {rows} rows do not cover {available}"
        );
    }
    assert_eq!(skeleton_row_count(840.0, 0.0), 8);
}

#[test]
fn cities_skylines_filter_labels_stay_chinese_and_keep_steam_values() {
    let chinese = crate::workshop::catalog::filter_groups(255710, true);
    let labels: Vec<String> = chinese
        .iter()
        .flat_map(|group| group.options.iter().map(|option| option.label.clone()))
        .collect();
    for expected in ["地图", "模组", "存档", "区域风格"] {
        assert!(labels.iter().any(|label| label == expected), "missing {expected}");
    }
    assert!(!labels.iter().any(|label| label == "SaveGame" || label == "District Style"));
    let english = crate::workshop::catalog::filter_groups(255710, false);
    let save_game = english
        .iter()
        .flat_map(|group| &group.options)
        .find(|option| option.value == "SaveGame")
        .expect("Steam SaveGame tag");
    assert_eq!(save_game.label, "SaveGame");
}

#[test]
fn showcase_media_prefers_steam_gallery_and_falls_back_to_preview() {
    use super::super::state::{DetailTab, ItemDetail};
    use super::detail::{clamped_media_index, showcase_media_urls};
    use crate::workshop::online::{OnlineResult, WorkshopDetail};
    use std::collections::HashMap;

    let mut base = item();
    base.preview_url = "https://images.steamusercontent.com/ugc/1/base_cover".into();
    let mut detail = ItemDetail {
        item: base.clone(),
        collection: false,
        tab: DetailTab::Description,
        online: None,
        detail_loading: false,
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
    };

    // While detail is still loading, reuse the browse preview URL inside the
    // showcase viewer so the loading indicator overlays the real cover.
    detail.detail_loading = true;
    assert_eq!(
        showcase_media_urls(&detail, &base, None),
        ["https://images.steamusercontent.com/ugc/1/base_cover"]
    );
    detail.detail_loading = false;

    // Before online detail arrives (once loading finishes), fall back to the
    // browse preview URL.
    assert_eq!(
        showcase_media_urls(&detail, &base, None),
        ["https://images.steamusercontent.com/ugc/1/base_cover"]
    );

    // When online detail returns gallery screenshots, those fill the showcase.
    let mut online_item = base.clone();
    online_item.preview_url = "https://images.steamusercontent.com/ugc/1/online_cover".into();
    let online = WorkshopDetail {
        blocks: Vec::new(),
        item: online_item.clone(),
        creator_id: None,
        creator_url: None,
        creator_avatar_url: None,
        creator_avatar_frame_url: None,
        creator_status: crate::workshop::online::PersonaStatus::Unknown,
        creator_status_text: None,
        images: vec![
            "https://images.steamusercontent.com/ugc/1/shot1".into(),
            "https://images.steamusercontent.com/ugc/1/shot2".into(),
        ],
        links: Vec::new(),
        dependencies: Vec::new(),
        collection_items: Vec::new(),
        collections_url: None,
        dependents_url: None,
        url: String::new(),
    };
    detail.online = Some(OnlineResult {
        value: online.clone(),
        source: "steam".into(),
        warning: None,
    });
    assert_eq!(
        showcase_media_urls(&detail, &online_item, Some(&online)),
        [
            "https://images.steamusercontent.com/ugc/1/shot1",
            "https://images.steamusercontent.com/ugc/1/shot2"
        ]
    );

    // When online detail has no gallery strip, fall back to the preview URL.
    let mut no_strip = online;
    no_strip.images.clear();
    assert_eq!(
        showcase_media_urls(&detail, &online_item, Some(&no_strip)),
        ["https://images.steamusercontent.com/ugc/1/online_cover"]
    );

    // Media index clamping never overflows or panics on empty lists.
    assert_eq!(clamped_media_index(5, 0), 0);
    assert_eq!(clamped_media_index(0, 3), 0);
    assert_eq!(clamped_media_index(5, 3), 2);
}
