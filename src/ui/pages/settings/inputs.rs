//! Form control state and theme-editor input subscriptions.

use super::prelude::*;
use super::model::*;
use super::theme_model::*;
use super::helpers::*;

pub(crate) struct SettingsInputs {
    pub(super) args: Entity<InputState>,
    pub(super) translation_base: Entity<InputState>,
    pub(super) translation_key: Entity<InputState>,
    pub(super) translation_model: Entity<InputState>,
    pub(super) retention: Entity<InputState>,
    pub(super) executable: Entity<InputState>,
    pub(super) font_size: Entity<InputState>,
    pub(super) font_interface: Entity<SelectState<SearchableVec<FontChoice>>>,
    pub(super) font_mono: Entity<SelectState<SearchableVec<FontChoice>>>,
    pub(super) proxy: Option<Entity<InputState>>,
    pub(super) game_id: Option<String>,
    pub(super) font_size_synced: String,
    pub(super) font_names: Vec<String>,
    pub(super) font_names_loaded: bool,
    pub(super) font_seeded: bool,
    pub(super) font_interface_synced: String,
    pub(super) font_mono_synced: String,
    pub(super) section: usize,
    pub(super) section_ready: bool,
    pub(super) section_generation: u64,
    pub(super) section_from: f32,
    pub(super) section_offset: f32,
    pub(super) section_painted: Rc<Cell<f32>>,
    pub(super) theme_name: Entity<InputState>,
    pub(super) theme_pickers: BTreeMap<ThemeToken, Entity<ColorPickerState>>,
    pub(super) themes: Vec<CustomTheme>,
    pub(super) selected_theme: Option<String>,
    pub(super) theme_draft: Option<CustomTheme>,
    pub(super) theme_saved: Option<CustomTheme>,
    pub(super) theme_loaded: bool,
    pub(super) theme_busy: bool,
    pub(super) theme_error: Option<String>,
    pub(super) theme_inputs_dirty: bool,
    pub(super) theme_suppress_input_events: bool,
    pub(super) theme_preview_active: bool,
    pub(super) accent_picker: Entity<ColorPickerState>,
    pub(super) accent_color_synced: String,
}

impl SettingsInputs {
    pub(crate) fn new(
        settings: &AppSettings,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Self {
        let accent_picker = cx.new(|cx| ColorPickerState::new(window, cx));
        accent_picker.update(cx, |picker, cx| {
            picker.set_value(theme_hsla(&settings.accent_color), window, cx);
        });
        let accent_color_synced = settings.accent_color.clone();
        let mut inputs = Self {
            args: new_input(
                cx,
                window,
                settings.launch_extra_args.clone(),
                r#"--flag "value with spaces""#,
                false,
            ),
            translation_base: new_input(
                cx,
                window,
                settings.translation_api_base.clone(),
                "https://api.example.com/v1",
                false,
            ),
            translation_key: new_input(
                cx,
                window,
                settings.translation_api_key.clone(),
                "sk-••••••••",
                true,
            ),
            translation_model: new_input(
                cx,
                window,
                settings.translation_model.clone(),
                "本地或第三方模型名",
                false,
            ),
            retention: new_input(
                cx,
                window,
                settings.thumbnail_cache_days.to_string(),
                "30",
                false,
            ),
            executable: new_input(cx, window, String::new(), r"C:\Games\game.exe", false),
            font_size: new_input(
                cx,
                window,
                font_size_text(settings.ui_font_size),
                "跟随密度",
                false,
            ),
            font_interface: cx.new(|cx| {
                SelectState::new(SearchableVec::new(Vec::<FontChoice>::new()), None, window, cx)
                    .searchable(true)
            }),
            font_mono: cx.new(|cx| {
                SelectState::new(SearchableVec::new(Vec::<FontChoice>::new()), None, window, cx)
                    .searchable(true)
            }),
            proxy: None,
            game_id: None,
            font_size_synced: font_size_text(settings.ui_font_size),
            font_names: Vec::new(),
            font_names_loaded: false,
            font_seeded: false,
            // A sentinel so the first render always applies the stored value,
            // including the empty "follow system" monospace default.
            font_interface_synced: "\0".to_string(),
            font_mono_synced: "\0".to_string(),
            section: 0,
            section_ready: false,
            section_generation: 0,
            section_from: 1.0,
            section_offset: 0.0,
            section_painted: Rc::new(Cell::new(1.0)),
            theme_name: new_input(cx, window, String::new(), "主题名称", false),
            theme_pickers: ThemeToken::ALL
                .into_iter()
                .map(|token| {
                    (
                        token,
                        cx.new(|cx| ColorPickerState::new(window, cx)),
                    )
                })
                .collect(),
            themes: Vec::new(),
            selected_theme: None,
            theme_draft: None,
            theme_saved: None,
            theme_loaded: false,
            theme_busy: false,
            theme_error: None,
            theme_inputs_dirty: false,
            theme_suppress_input_events: false,
            theme_preview_active: false,
            accent_picker,
            accent_color_synced,
        };
        for field in [
            TextField::TranslationBase,
            TextField::TranslationKey,
            TextField::TranslationModel,
            TextField::Retention,
            TextField::Args,
            TextField::Executable,
            TextField::FontSize,
        ] {
            inputs.subscribe(field, window, cx);
        }
        inputs.subscribe_theme_inputs(window, cx);
        inputs.subscribe_accent_color(window, cx);
        cx.subscribe_in(
            &inputs.font_interface,
            window,
            |this: &mut AppView,
             _,
             event: &SelectEvent<SearchableVec<FontChoice>>,
             _,
             cx| {
                if let SelectEvent::Confirm(Some(family)) = event {
                    let family = family.to_string();
                    this.persist_typography(
                        move |settings| settings.ui_font_family = family,
                        cx,
                    );
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &inputs.font_mono,
            window,
            |this: &mut AppView,
             _,
             event: &SelectEvent<SearchableVec<FontChoice>>,
             _,
             cx| {
                if let SelectEvent::Confirm(Some(family)) = event {
                    let family = family.to_string();
                    this.persist_typography(
                        move |settings| settings.ui_mono_font_family = family,
                        cx,
                    );
                }
            },
        )
        .detach();
        inputs
    }

    /// Listen to a text field so every keystroke is written to the settings.
    pub(super) fn subscribe(&mut self, field: TextField, window: &mut Window, cx: &mut Context<AppView>) {
        let Some(input) = self.text_input(field) else {
            return;
        };
        cx.subscribe_in(
            &input,
            window,
            move |this: &mut AppView, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => this.apply_text_field(field, cx),
                InputEvent::Blur => this.report_text_field(field, cx),
                _ => {}
            },
        )
        .detach();
    }

    /// Listen to the theme name and colour fields.
    ///
    /// Editing only touches the in-memory draft and the runtime preview. The
    /// `ThemeRepo` write happens in [`AppView::save_theme_draft`] on the
    /// background executor.
    pub(super) fn subscribe_theme_inputs(&mut self, window: &mut Window, cx: &mut Context<AppView>) {
        let name = self.theme_name.clone();
        cx.subscribe_in(
            &name,
            window,
            |this: &mut AppView, input, event: &InputEvent, _, cx| {
                if this.settings_fields.theme_suppress_input_events {
                    return;
                }
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value().to_string();
                    if let Some(draft) = this.settings_fields.theme_draft.as_mut() {
                        draft.name = value;
                    }
                }
            },
        )
        .detach();
        for token in ThemeToken::ALL {
            let picker = self.theme_pickers[&token].clone();
            cx.subscribe_in(
                &picker,
                window,
                move |this: &mut AppView, _, event: &ColorPickerEvent, _, cx| {
                    let ColorPickerEvent::Change(Some(color)) = event else {
                        return;
                    };
                    let changed =
                        if let Some(draft) = this.settings_fields.theme_draft.as_mut() {
                            token.set(draft, hsla_hex(*color));
                            true
                        } else {
                            false
                        };
                    if changed {
                        this.settings_fields.preview_theme();
                        cx.notify();
                    }
                },
            )
            .detach();
        }
    }

    /// Listen to the accent colour picker and persist a chosen colour.
    pub(super) fn subscribe_accent_color(
        &mut self,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) {
        let picker = self.accent_picker.clone();
        cx.subscribe_in(
            &picker,
            window,
            |this: &mut AppView, _, event: &ColorPickerEvent, _, cx| {
                let ColorPickerEvent::Change(Some(color)) = event else {
                    return;
                };
                let hex = hsla_hex(*color);
                if this.settings.accent_color == hex {
                    return;
                }
                this.settings_fields.accent_color_synced = hex.clone();
                this.persist_with_notice(
                    move |settings| {
                        settings.accent_color = hex;
                        settings.accent_mode = "custom".to_string();
                    },
                    "强调色已保存",
                    "Accent color saved",
                    cx,
                );
            },
        )
        .detach();
    }

    /// Write the current draft into the editor inputs on the next frame.
    pub(super) fn set_theme_draft(&mut self, theme: Option<CustomTheme>) {
        self.theme_saved = theme.clone();
        self.theme_draft = theme;
        self.theme_inputs_dirty = true;
    }

    /// Push the draft into the `InputState`s, suppressing the change handlers
    /// so a programmatic reset does not restart the preview.
    pub(super) fn flush_theme_inputs(&mut self, window: &mut Window, cx: &mut Context<AppView>) {
        if !self.theme_inputs_dirty {
            return;
        }
        self.theme_inputs_dirty = false;
        self.theme_suppress_input_events = true;
        let name = self
            .theme_draft
            .as_ref()
            .map(|theme| theme.name.clone())
            .unwrap_or_default();
        self.theme_name
            .update(cx, |input, cx| input.set_value(name, window, cx));
        for token in ThemeToken::ALL {
            let value = self
                .theme_draft
                .as_ref()
                .map(|theme| token.color(theme).to_string())
                .unwrap_or_default();
            if let Some(picker) = self.theme_pickers.get(&token) {
                let color = theme_hsla(&value);
                picker.update(cx, |picker, cx| picker.set_value(color, window, cx));
            }
        }
        self.theme_suppress_input_events = false;
    }

    /// Show the draft palette without saving it.
    pub(super) fn preview_theme(&mut self) {
        if let Some(theme) = &self.theme_draft {
            palette::preview(theme_to_palette(theme));
            self.theme_preview_active = true;
        }
    }

    /// Re-seed one colour input from the committed draft value after a
    /// cancelled preview. `set_value` is silent, so this cannot restart the
    /// preview loop.
    pub(super) fn sync_theme_picker(
        &mut self,
        token: ThemeToken,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) {
        let value = self
            .theme_draft
            .as_ref()
            .map(|theme| token.color(theme).to_string())
            .unwrap_or_default();
        if let Some(picker) = self.theme_pickers.get(&token) {
            let color = theme_hsla(&value);
            picker.update(cx, |picker, cx| picker.set_value(color, window, cx));
        }
    }

    /// The input that holds a text field.
    pub(super) fn text_input(&self, field: TextField) -> Option<Entity<InputState>> {
        Some(match field {
            TextField::Proxy => self.proxy.clone()?,
            TextField::TranslationBase => self.translation_base.clone(),
            TextField::TranslationKey => self.translation_key.clone(),
            TextField::TranslationModel => self.translation_model.clone(),
            TextField::Retention => self.retention.clone(),
            TextField::Args => self.args.clone(),
            TextField::Executable => self.executable.clone(),
            TextField::FontSize => self.font_size.clone(),
        })
    }

    /// Enumerate the machine fonts once, on demand.
    ///
    /// GPUI resolves font families lazily, so the list is only needed once the
    /// user opens the picker. The result is cached for the rest of the
    /// session.
    pub(crate) fn ensure_font_names(&mut self, window: &mut Window) {
        if self.font_names_loaded {
            return;
        }
        self.font_names = window.text_system().all_font_names();
        self.font_names_loaded = true;
    }

    /// Keeps the inputs in step with the settings and the current game.
    pub(crate) fn sync(
        &mut self,
        game_id: Option<&str>,
        section: usize,
        settings: &AppSettings,
        proxy: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) {
        if !self.section_ready {
            self.section = section;
            self.section_ready = true;
        } else if section != self.section {
            let direction = if section > self.section { 1.0 } else { -1.0 };
            (self.section_from, self.section_offset) = section_motion_seed(
                self.section_painted.get(),
                self.section_from,
                self.section_offset,
                direction,
            );
            self.section = section;
            self.section_generation = self.section_generation.wrapping_add(1);
        }
        self.flush_theme_inputs(window, cx);
        if self.accent_color_synced != settings.accent_color {
            self.accent_color_synced = settings.accent_color.clone();
            let color = theme_hsla(&settings.accent_color);
            self.accent_picker
                .update(cx, |picker, cx| picker.set_value(color, window, cx));
        }
        let lang = if settings.is_english() { Lang::En } else { Lang::Zh };
        if settings.ui_appearance != "custom" {
            let wanted = PaletteAppearance::parse(&settings.ui_appearance);
            if palette::appearance() != wanted {
                palette::set_appearance(wanted);
            }
        }
        // A category switch keeps the draft and its live preview (UI-SPEC 5.1);
        // the preview only ends when the appearance itself stops being custom.
        if self.theme_preview_active && settings.ui_appearance != "custom" {
            palette::cancel_preview();
            self.theme_preview_active = false;
            self.theme_draft = self.theme_saved.clone();
            self.theme_inputs_dirty = true;
            self.flush_theme_inputs(window, cx);
        }
        // Enumerate the machine fonts when the settings page first opens, so
        // the live preview and the selectors share one cached list.
        self.ensure_font_names(window);
        if self.proxy.is_none() {
            self.proxy = Some(proxy.clone());
            self.subscribe(TextField::Proxy, window, cx);
        }
        let wanted_size = font_size_text(settings.ui_font_size);
        if self.font_size_synced != wanted_size {
            self.font_size_synced = wanted_size.clone();
            self.font_size
                .update(cx, |input, cx| input.set_value(wanted_size, window, cx));
        }
        if !self.font_seeded {
            let interface = SearchableVec::new(font_choices(
                &self.font_names,
                &settings.ui_font_family,
                true,
                lang,
            ));
            self.font_interface
                .update(cx, |state, cx| state.set_items(interface, window, cx));
            let mono = SearchableVec::new(font_choices(
                &self.font_names,
                &settings.ui_mono_font_family,
                false,
                lang,
            ));
            self.font_mono
                .update(cx, |state, cx| state.set_items(mono, window, cx));
            self.font_seeded = true;
        }
        if self.font_interface_synced != settings.ui_font_family {
            self.font_interface_synced = settings.ui_font_family.clone();
            let current = settings.ui_font_family.clone();
            self.font_interface.update(cx, |state, cx| {
                state.set_selected_value(&current, window, cx)
            });
        }
        if self.font_mono_synced != settings.ui_mono_font_family {
            self.font_mono_synced = settings.ui_mono_font_family.clone();
            let current = settings.ui_mono_font_family.clone();
            self.font_mono.update(cx, |state, cx| {
                state.set_selected_value(&current, window, cx)
            });
        }
        if self.game_id.as_deref() == game_id {
            return;
        }
        self.game_id = game_id.map(str::to_owned);
        let path = game_id
            .and_then(|id| settings.game_executables.get(id))
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.executable
            .update(cx, |input, cx| input.set_value(path, window, cx));
    }
}

pub(super) fn new_input(
    cx: &mut Context<AppView>,
    window: &mut Window,
    value: String,
    placeholder: &'static str,
    masked: bool,
) -> Entity<InputState> {
    cx.new(|cx| {
        let state = InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(value);
        if masked {
            state.masked(true)
        } else {
            state
        }
    })
}

/// Seeds a category switch from what is currently painted.
///
/// A settled transition starts a fresh fade in the direction of the new tab.
/// An interrupted one keeps its opacity and horizontal position so a quick
/// reversal continues instead of jumping.
pub(super) fn section_motion_seed(
    painted: f32,
    previous_from: f32,
    previous_offset: f32,
    direction: f32,
) -> (f32, f32) {
    let painted = painted.clamp(0.0, 1.0);
    if painted >= 0.999 {
        return (0.0, SECTION_TRAVEL * direction);
    }
    let progress = if previous_from < 0.999 {
        ((painted - previous_from) / (1.0 - previous_from)).clamp(0.0, 1.0)
    } else {
        1.0
    };
    (painted, previous_offset * (1.0 - progress))
}
