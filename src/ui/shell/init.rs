use super::AppView;
use super::state::*;
use super::prelude::*;

impl AppView {

    pub(super) fn new(
        options: Option<LaunchOptions>,
        unloaded_preview: Option<super::unloaded_preview::UnloadedPreviewConfig>,
        preview: &std::sync::mpsc::Receiver<Option<super::home_preview::Preview>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let effective = if options.is_some() {
            data::effective_options(&options)
        } else {
            None
        };
        let data_root = data::app_data_root(&options);
        let app_data = crate::app_data::AppData::open(&data_root).ok();
        // A crash or a killed game can leave an applied load file behind.
        // Finish those sessions now (restore only when the process exited and
        // the file still matches what we wrote), before any new apply.
        if let Some(app_data) = app_data.as_ref() {
            if let Err(error) = crate::launch::session::recover_all(
                &app_data.repos().documents,
                crate::launch::session::process_alive,
            ) {
                eprintln!("launch session recovery failed: {error}");
            }
        }
        // Restore the saved appearance (system / light / dark / custom)
        // before any page renders, and push it into the Kit controls too.
        if let Some(app_data) = app_data.as_ref() {
            let saved = app_data
                .repos()
                .settings
                .appearance_mode()
                .unwrap_or_else(|_| "system".to_string());
            let system_light = matches!(window.appearance(), gpui::WindowAppearance::Light);
            crate::ui::palette::set_system_light(system_light);
            let appearance = crate::ui::palette::Appearance::parse(&saved);
            crate::ui::palette::set_appearance(appearance);
            if appearance == crate::ui::palette::Appearance::Custom {
                if let Ok(Some(custom)) = app_data.repos().themes.selected() {
                    // Recompute every derived token from the stored colours so
                    // a restart matches the live preview exactly. A missing or
                    // malformed selection leaves the built-in palette in place;
                    // the derived tokens never fall back to a partial palette.
                    crate::ui::palette::set_custom(Some(
                        crate::ui::pages::settings::palette_from_theme(&custom.colors),
                    ));
                }
            }
        }
        crate::ui::palette::apply_kit_theme(cx);
        let settings_store = SettingsStore::new(data_root.clone());
        let mut settings = settings_store.load();
        let route_path = data_root.join("last-route");
        if unloaded_preview.is_none() {
            if let Ok(route) = std::fs::read_to_string(&route_path) {
                if super::routes::route_key(super::routes::parse_restorable_route(&route)) == Some(route.as_str()) {
                    settings.last_route = route;
                }
            }
        }
        let route_persistence = std::sync::Arc::new(RoutePersistence::default());
        if unloaded_preview.is_none() {
            let persistence = route_persistence.clone();
            App::on_app_quit(cx, move |cx| {
                let persistence = persistence.clone();
                let route_path = route_path.clone();
                cx.background_executor().spawn(async move { persistence.flush(&route_path) })
            }).detach();
        }
        if !settings.follow_system_theme
            && crate::ui::palette::appearance() == crate::ui::palette::Appearance::System
            && !settings.ui_appearance.is_empty()
            && settings.ui_appearance != "system"
        {
            crate::ui::palette::set_appearance(crate::ui::palette::Appearance::parse(
                &settings.ui_appearance,
            ));
        }
        crate::ui::palette::set_accent_override(crate::ui::palette::resolve_accent_override(
            &settings,
            settings.selected_game_id.as_deref(),
            crate::ui::palette::appearance(),
        ));
        crate::ui::palette::apply_kit_theme(cx);
        let initial_route = unloaded_preview
            .map(|config| config.initial_route)
            .unwrap_or_else(|| super::routes::parse_restorable_route(&settings.last_route));
        let lang = if settings.is_english() {
            Lang::En
        } else {
            Lang::Zh
        };
        let search_placeholder =
            pick(lang, "搜索 Mod 名称、ID 或来源…", "Search mod name, ID or source…");
        let proxy_draft = settings.proxy_url.clone();
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(search_placeholder)
                .clean_on_escape()
        });
        let search_for_sub = search.clone();
        cx.subscribe_in(
            &search,
            window,
            move |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.mod_query = search_for_sub.read(cx).value().to_string();
                    let rows = this.mod_library_rows();
                    let still_visible = this
                        .selected_mod_id
                        .as_ref()
                        .is_some_and(|id| rows.iter().any(|row| &row.id == id));
                    if !still_visible {
                        this.selected_mod_id = rows.first().map(|row| row.id.clone());
                    }
                    this.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.focus_list_from_search(1, window, cx);
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        )
        .detach();
        let proxy_seed = proxy_draft.clone();
        let settings_fields = crate::ui::pages::settings::SettingsInputs::new(&settings, window, cx);
        let settings_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("http://127.0.0.1:7890")
                .default_value(proxy_seed)
                .clean_on_escape()
        });
        let settings_input_for_sub = settings_input.clone();
        cx.subscribe_in(
            &settings_input,
            window,
            move |this: &mut Self, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.proxy_draft = settings_input_for_sub.read(cx).value().to_string();
                    cx.notify();
                }
            },
        )
        .detach();
        let playset_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("播放集名称或导入 JSON 路径")
                .clean_on_escape()
        });
        let playset_input_for_sub = playset_input.clone();
        cx.subscribe_in(
            &playset_input,
            window,
            move |this: &mut Self, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.playset_draft = playset_input_for_sub.read(cx).value().to_string();
                    cx.notify();
                }
            },
        )
        .detach();
        let playset_candidate_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("搜索可添加的 Mod…")
                .clean_on_escape()
        });
        let playset_candidate_input_for_sub = playset_candidate_input.clone();
        cx.subscribe_in(
            &playset_candidate_input,
            window,
            move |this: &mut Self, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.playset_candidate_query =
                        playset_candidate_input_for_sub.read(cx).value().to_string();
                    cx.notify();
                }
            },
        )
        .detach();
        let workshop_ui = crate::ui::pages::workshop::WorkshopUi::new(lang, window, cx);
        let library_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("搜索游戏名称…")
                .clean_on_escape()
        });
        let library_input_for_sub = library_input.clone();
        cx.subscribe_in(
            &library_input,
            window,
            move |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.library_draft = library_input_for_sub.read(cx).value().to_string();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.focus_library_from_search(1, window, cx);
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        )
        .detach();
        let achievement_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("搜索名称、描述或 API 名…")
        });
        let achievement_input_for_sub = achievement_input.clone();
        cx.subscribe_in(
            &achievement_input,
            window,
            move |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.achievement_query = achievement_input_for_sub.read(cx).value().to_string();
                    this.achievement_selected = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.focus_achievement_list(window, cx);
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        )
        .detach();

        let root_focus = cx.focus_handle();
        let load_state = LoadState::Loading;
        let typography = crate::ui::theme::Typography::resolve_with_mono(
            &settings.ui_density,
            settings.ui_font_size,
            settings.ui_font_scale,
            &settings.ui_font_family,
            &settings.ui_mono_font_family,
        );
        crate::ui::theme::set_typography(typography.clone());
        let sidebar_pref = settings.sidebar_collapsed;
        let initial_sidebar_width = if sidebar_pref.unwrap_or(false) {
            56.0
        } else {
            192.0
        };
        let studio_ui = crate::ui::pages::workshop_studio::StudioUi::new(window, cx);
        let saves_page = crate::ui::pages::saves::SavesPage::new(window, cx, lang);
        let multiplayer = crate::ui::pages::multiplayer::MultiplayerPage::new(window, cx, lang);
        let playset_search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("搜索播放集内的 Mod…")
                .clean_on_escape()
        });
        let playset_search_input_for_sub = playset_search_input.clone();
        cx.subscribe_in(
            &playset_search_input,
            window,
            move |this: &mut Self, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.playset_search_query = playset_search_input_for_sub
                        .read(cx)
                        .value()
                        .to_string();
                    cx.notify();
                }
            },
        )
        .detach();
        let playset_page = crate::ui::pages::playsets::PlaysetPageState::new(
            &settings.playset_layout,
            Some(settings.playset_split_percent as f32 / 100.0),
        );
        let workshop_downloads = super::workshop_downloads::WorkshopDownloadsState::new(&data_root);
        let mut view = Self {
            route: initial_route,
            lang,
            narrow: false,
            page_transition_route: initial_route,
            page_transition_epoch: 0,
            content_width: 0.0,
            content_height: 0.0,
            typography,
            options,
            effective,
            unloaded_preview,
            load_state,
            snapshot: None,
            mods: Vec::new(),
            mod_inventory_revision: 0,
            mod_library_cache: Default::default(),
            action_error: None,
            saving: false,
            search,
            mod_query: String::new(),
            mod_filter: ModFilter::All,
            mod_sort: ModSort::NameAsc,
            selected_mod_id: None,
            checked_mods: HashSet::new(),
            list_focus: cx.focus_handle(),
            root_focus,
            scroll_handle: UniformListScrollHandle::new(),
            epoch: 0,
            launch_busy: false,
            confirm: None,
            pending_confirm_action: None,
            toast: None,
            toast_generation: 0,
            toast_paused: false,
            toast_armed: None,
            prefs: UiPrefs::default(),
            games: Vec::new(),
            active_game_id: None,
            loaded_once: false,
            product_read_only: false,
            product_revision: None,
            product_warnings: Vec::new(),
            settings_store,
            last_restorable_route: initial_route,
            route_persistence,
            settings,
            window_topmost_applied: None,
            window_topmost_attempts: 0,
            data_root,
            app_data,
            update_channel: data::update_channel(),
            update_checking: false,
            settings_input,
            settings_fields,
            proxy_draft,
            mcp_page: Default::default(),
            diagnostics: None,
            diagnostics_loading: false,
            diagnostics_view: Default::default(),
            diagnostics_report_path: None,
            saves_page,
        home_news: Default::default(),
            achievements_state: None,
            achievements_request: 0,
            achievements_game_id: None,
            achievements_loading: false,
            achievements_error: None,
            achievement_query: String::new(),
            achievement_filter: crate::achievements::AchievementFilter::All,
            achievement_selected: None,
            achievement_input,
            achievement_list_focus: cx.focus_handle(),
            achievement_scroll: UniformListScrollHandle::new(),
            achievement_icons: HashMap::new(),
            achievement_icons_in_flight: HashMap::new(),
            achievement_refresh_epoch: 0,
            crash_page: Default::default(),
            playsets: Vec::new(),
            playsets_error: None,
            selected_playset_id: None,
            playset_page,
            playset_interaction: crate::ui::pages::playsets::PlaysetInteraction::new(),
            playset_action: PlaysetAction::Create,
            playset_input,
            playset_draft: String::new(),
            playset_candidate_query: String::new(),
            playset_candidate_input,
            playset_search_query: String::new(),
            playset_search_input,
            dlc_page: crate::ui::pages::dlc::DlcPage::new(window, cx, lang),
            workshop_ui,
            library_input,
            library_draft: String::new(),
            library_filter: LibraryFilter::All,
            library_selected_id: None,
            library_home_pending: None,
            library_home_prepare: None,
            library_list_focus: cx.focus_handle(),
            library_scroll: UniformListScrollHandle::new(),
            library_art: crate::ui::pages::library::GameArtCache::default(),

            sidebar_collapsed: sidebar_pref.unwrap_or(false),
            sidebar_anim_epoch: 0,
            sidebar_anim_from: initial_sidebar_width,
            sidebar_anim_target: initial_sidebar_width,
            sidebar_anim_width: Rc::new(Cell::new(initial_sidebar_width)),
            sidebar_indicator_route: None,
            sidebar_indicator_from: 0.0,
            sidebar_indicator_target: 0.0,
            sidebar_indicator_epoch: 0,
            sidebar_indicator_y: Rc::new(Cell::new(0.0)),
            sidebar_hover: None,
            sidebar_hover_epoch: 0,
            kit_palette_generation: crate::ui::palette::generation(),
            appearance_subscription: None,


            home_backdrop_key: String::new(),
            home_fade_start: None,
            home_owner: None,
            home_saved: String::new(),
            home_write: None,
            home_restoring: false,
            home_playset_pending: false,
            home_playset_name: None,
            home_preview_game: None,
            home_preview_logo: None,
            home_backdrop_prev: None,
            home_backdrop_current: None,
            settings_category: crate::ui::pages::settings::SettingsSection::General,
            recording_shortcut: None,
            shortcut_error: None,
            modlib_refresh_feedback_count: None,
            diagnostics_tab: DiagnosticsTab::Performance,
            studio_ui,
            selects: crate::ui::shared::SelectRegistry::new(),
            search_suggests: crate::ui::shared::SearchSuggestRegistry::new(),
            downloads: super::downloads::DownloadsPage::new(lang, window, cx),
            workshop_downloads,
            multiplayer,
            image_cache: crate::ui::shared::BoundedImageCache::new(cx),
        };
        if view.settings.startup_logging {
            let _ = crate::diagnostics::write_startup_marker(&view.data_root);
        }
        view.update_channel.manifest_url = view.settings.update_manifest_url.clone();
        if let Some(config) = view.unloaded_preview {
            view.apply_unloaded_preview_state(config.state);
        } else if view.effective.is_some() {
            view.active_game_id = Some("hoi4".to_string());
            view.start_load(cx);
        } else {
            if initial_route == Route::Home {
                if let Ok(Some(frame)) = preview.recv_timeout(Duration::from_millis(8)) {
                    view.restore_home_preview(frame);
                }
            }
            view.start_discovery(cx);
        }
        if view.unloaded_preview.is_none() {
            view.ensure_workshop_download_poller(cx);
        }
        view.root_focus.focus(window, cx);
        // Follow Windows light/dark changes while the app runs. Only the
        // `system` appearance reacts; an explicit light/dark/custom choice
        // keeps its palette.
        let appearance_subscription = cx.observe_window_appearance(window, |this, window, cx| {
            let system_light = matches!(window.appearance(), gpui::WindowAppearance::Light);
            crate::ui::palette::set_system_light(system_light);
            if crate::ui::palette::appearance() == crate::ui::palette::Appearance::System {
                crate::ui::palette::apply_kit_theme(cx);
                this.kit_palette_generation = crate::ui::palette::generation();
                cx.notify();
            }
        });
        view.appearance_subscription = Some(appearance_subscription);
        cx.observe(&view.image_cache, |_, _, cx| cx.notify())
            .detach();
        // Env-gated batch page smoke: PDXNEXT_PAGE_SMOKE=all (or a comma list
        // of route keys) walks every page in-process, printing each goto to
        // stderr before navigating, so a hanging/panicking page is the last
        // line logged. PDXNEXT_PAGE_SMOKE_MS overrides the per-page dwell.
        // Exits the process when the walk finishes; inert when unset.
        if let Ok(spec) = std::env::var("PDXNEXT_PAGE_SMOKE") {
            let routes = super::routes::smoke_routes(&spec);
            if !routes.is_empty() {
                let dwell_ms: u64 = std::env::var("PDXNEXT_PAGE_SMOKE_MS")
                    .ok()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(900);
                cx.spawn_in(window, async move |view, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(250))
                        .await;
                    for route in routes {
                        let key = match route {
                            Route::Crash => "crash",
                            Route::Accounts => "accounts",
                            Route::Mcp => "mcp",
                            Route::Updates => "updates",
                            _ => super::routes::route_key(route).unwrap_or("home"),
                        };
                        eprintln!("PAGE_SMOKE_GOTO {key}");
                        let _ = view.update_in(cx, |this, window, cx| {
                            this.goto(route, window, cx);
                        });
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(dwell_ms))
                            .await;
                    }
                    eprintln!("PAGE_SMOKE_DONE");
                    std::process::exit(0);
                })
                .detach();
            }
        }
        view
    }
}
