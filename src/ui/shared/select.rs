//! Shared GPUI Kit `Select` registry for single-choice dropdowns.
//!
//! `gpui_kit::component::select::Select` requires a persistent
//! `Entity<SelectState<D>>` and a subscription to `SelectEvent::Confirm`.
//! This registry caches those entities per control ID on `AppView` so pages
//! can render official `Select` controls without duplicating entity boilerplate
//! across every view struct.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::label::Label;
use gpui_kit::component::searchable_list::{SearchableListDelegate, SearchableListItem, SearchableVec};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::IndexPath;
use gpui_kit::*;

use crate::ui::shell::AppView;

/// Keep the Kit's default option size and align the trigger with standard app controls.
pub fn kit_select<D>(state: &Entity<SelectState<D>>) -> Select<D>
where
    D: SearchableListDelegate,
    <D::Item as SearchableListItem>::Value: PartialEq + Clone,
{
    Select::new(state).h(px(crate::ui::theme::typography().control_height()))
}

/// One option in a shared single-choice [`Select`](gpui_kit::component::select::Select).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectOption {
    pub value: String,
    pub label: SharedString,
    trigger_label: Option<SharedString>,
}

impl SelectOption {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            trigger_label: None,
        }
    }

    pub fn trigger_label(mut self, label: impl Into<SharedString>) -> Self {
        self.trigger_label = Some(label.into());
        self
    }
}

impl SearchableListItem for SelectOption {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        Label::new(self.label.clone())
    }

    fn display_title(&self) -> Option<AnyElement> {
        self.trigger_label.clone().map(IntoElement::into_any_element)
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        self.label.to_lowercase().contains(&query) || self.value.to_lowercase().contains(&query)
    }
}

pub type SelectCallback =
    dyn Fn(String, &mut AppView, &mut Window, &mut Context<AppView>) + 'static;

struct SelectEntry {
    state: Entity<SelectState<SearchableVec<SelectOption>>>,
    options: Vec<SelectOption>,
    selected: Option<String>,
    on_select: Rc<RefCell<Rc<SelectCallback>>>,
    _subscription: Subscription,
}

/// Per-window cache of official `SelectState` entities keyed by control ID.
#[derive(Clone, Default)]
pub struct SelectRegistry(Rc<RefCell<HashMap<String, SelectEntry>>>);

impl SelectRegistry {
    pub fn new() -> Self {
        Self::default()
    }
}

/// Create or sync an official GPUI Kit `SelectState` entity bound to `id`.
///
/// Use this when rendering a [`Select`](gpui_kit::component::select::Select) inside a reusable closure such as
/// `Popover::content`, where the entity handle can be cloned and passed to
/// `kit_select(&state)` without creating entities inside the closure.
pub fn kit_select_state(
    registry: &SelectRegistry,
    id: impl Into<String>,
    options: Vec<SelectOption>,
    selected: Option<String>,
    window: &mut Window,
    cx: &mut Context<AppView>,
    on_select: impl Fn(String, &mut AppView, &mut Window, &mut Context<AppView>) + 'static,
) -> Entity<SelectState<SearchableVec<SelectOption>>> {
    let key = id.into();
    let callback: Rc<SelectCallback> = Rc::new(on_select);
    let registry = registry.clone();

    let existing = {
        let mut map = registry.0.borrow_mut();
        if let Some(entry) = map.get_mut(&key) {
            *entry.on_select.borrow_mut() = Rc::clone(&callback);
            let items_changed = entry.options != options;
            let selected_changed = entry.selected != selected;
            if items_changed {
                entry.options = options.clone();
            }
            if selected_changed {
                entry.selected = selected.clone();
            }
            Some((entry.state.clone(), items_changed, selected_changed))
        } else {
            None
        }
    };

    if let Some((state, items_changed, selected_changed)) = existing {
        if items_changed {
            state.update(cx, |s, cx| {
                s.set_items(SearchableVec::new(options), window, cx);
                match &selected {
                    Some(value) => s.set_selected_value(value, window, cx),
                    None => s.set_selected_index(None, window, cx),
                }
            });
        } else if selected_changed {
            state.update(cx, |s, cx| match &selected {
                Some(value) => s.set_selected_value(value, window, cx),
                None => s.set_selected_index(None, window, cx),
            });
        }
        state
    } else {
        let initial_index = selected
            .as_deref()
            .and_then(|value| options.iter().position(|option| option.value == value))
            .map(|row| IndexPath::default().row(row));
        let state = cx.new(|cx| {
            SelectState::new(SearchableVec::new(options.clone()), initial_index, window, cx)
        });
        let on_select_slot = Rc::new(RefCell::new(callback));
        let on_select_for_sub = on_select_slot.clone();
        let registry_for_sub = registry.clone();
        let key_for_sub = key.clone();
        let subscription = cx.subscribe_in(
            &state,
            window,
            move |this: &mut AppView,
                  _,
                  event: &SelectEvent<SearchableVec<SelectOption>>,
                  window,
                  cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    let value = value.clone();
                    if let Some(entry) = registry_for_sub.0.borrow_mut().get_mut(&key_for_sub) {
                        entry.selected = Some(value.clone());
                    }
                    let cb = on_select_for_sub.borrow().clone();
                    cb(value, this, window, cx);
                }
            },
        );
        registry.0.borrow_mut().insert(
            key,
            SelectEntry {
                state: state.clone(),
                options,
                selected,
                on_select: on_select_slot,
                _subscription: subscription,
            },
        );
        state
    }
}
