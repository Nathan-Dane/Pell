//! One entity per modal session. Mount above inert content, below native caption
//! handling. The host owns focus restoration and checked, asynchronous writes.
use crate::{
    Palette, controls,
    field::{self, TextField, search},
    icon::{self, Icon},
    modal, surfaces,
};
use gpui::{
    Context, Div, Entity, EventEmitter, FocusHandle, KeyDownEvent, MouseButton, Pixels, Render,
    Role, ScrollHandle, Stateful, Window, div, prelude::*, px, rgb,
};
use pell_views::{
    preferences::{
        Access, Catalog, Control, Destination, Effect, Event as Input, Offer, Panel, Presentation,
        Row, RowId, Settings, Target, Travel, labels,
    },
    presentation::field::Field,
};
use std::{cell::RefCell, rc::Rc, time::Instant};

mod interaction;
mod layout;
mod paint;
use layout::Layout;

/// Advance revision whenever the expected storage snapshot changes, even for
/// identical values. Pass protected known values with ReadOnly access.
#[derive(Clone, Copy)]
pub(crate) struct Snapshot {
    pub revision: u64,
    pub values: Settings,
    pub access: Access,
    pub failure: Option<&'static str>,
    pub pending: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Appearance {
    pub palette: Palette,
    pub increased_contrast: bool,
    pub reduced_motion: bool,
    pub reduced_transparency: bool,
    pub touch: bool,
}

/// Check both the emitting entity and revision before starting a job. Feed
/// completion (including failure) back through replace. Never retry implicitly.
pub(crate) enum Event {
    Dismiss,
    Reload { revision: u64 },
    Propose { revision: u64, values: Settings },
}

impl Snapshot {
    fn catalog(self, style: Appearance) -> Catalog {
        let access = if self.pending || self.failure.is_some() {
            Access::ReadOnly
        } else {
            self.access
        };
        Catalog::with_contrast(self.values, access, style.increased_contrast)
    }
}

type Anchor = (Target, gpui::Bounds<Pixels>);

pub(crate) struct SettingsPanel {
    panel: Panel,
    state: Snapshot,
    style: Appearance,
    search: Entity<TextField>,
    handles: RefCell<Vec<(Target, FocusHandle)>>,
    reload: FocusHandle,
    on_reload: bool,
    finder: bool,
    cue: bool,
    armed: bool,
    focus_due: bool,
    scroll: ScrollHandle,
    menu_scroll: ScrollHandle,
    layout: Option<Layout>,
    hint: Option<&'static str>,
    anchors: Rc<RefCell<Vec<Anchor>>>,
    opened: Instant,
    closing: Option<Instant>,
    dismissed: bool,
    page: Option<(Instant, f32)>,
    pointer: interaction::Pointer,
    watched: usize,
    retired_list: Option<paint::RetiredList>,
    rail_scroll: ScrollHandle,
    list: Option<Instant>,
    previous: Option<(Instant, Settings)>,
    resetting: Option<(Instant, RowId)>,
}

impl EventEmitter<Event> for SettingsPanel {}

impl SettingsPanel {
    pub(crate) fn new(
        state: Snapshot,
        style: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| search::input(Field::new("", 4096).expect("empty query"), window, cx));
        cx.subscribe_in(&search, window, Self::field_event).detach();
        let reload = cx.focus_handle();
        let search_focus = search.read(cx).focus().clone();
        cx.on_focus(&search_focus, window, Self::native_focus)
            .detach();
        cx.on_focus(&reload, window, Self::native_focus).detach();
        let mut panel = Panel::new(state.catalog(style));
        let size = window.viewport_size();
        let narrow = Layout::fit(size.width.into(), size.height.into()).narrow();
        if narrow {
            panel.set_layout(true, false);
            let offer = panel
                .present()
                .offer(Target::Selector)
                .expect("narrow page selector");
            panel.dispatch(&offer, Input::Focus);
        }
        Self {
            state,
            style,
            panel,
            search,
            handles: Default::default(),
            reload,
            on_reload: false,
            finder: false,
            cue: false,
            armed: false,
            focus_due: true,
            scroll: ScrollHandle::new(),
            menu_scroll: ScrollHandle::new(),
            layout: None,
            hint: None,
            anchors: Default::default(),
            opened: Instant::now(),
            closing: None,
            dismissed: false,
            page: None,
            pointer: Default::default(),
            watched: 0,
            retired_list: None,
            rail_scroll: ScrollHandle::new(),
            list: None,
            previous: None,
            resetting: None,
        }
    }

    /// Use for job results and system appearance changes, never every frame.
    pub(crate) fn replace(&mut self, state: Snapshot, style: Appearance, cx: &mut Context<Self>) {
        if self.state.values != state.values {
            self.previous = Some((Instant::now(), self.state.values));
        }
        if state.failure.is_some() {
            self.resetting = None;
        }
        self.state = state;
        self.style = style;
        self.invalidate();
        self.on_reload = false;
        if state.pending {
            self.panel.replace_pending(state.catalog(style));
        } else {
            self.panel.replace(state.catalog(style));
        }
        cx.notify();
    }

    fn invalidate(&mut self) {
        self.armed = false;
        self.pointer.clear();
        self.retired_list = None;
        self.hint = None;
        self.focus_due = true;
    }

    fn handle(&self, target: Target, cx: &Context<Self>) -> FocusHandle {
        if target == Target::Search && (!self.panel.present().narrow || self.finder) {
            return self.search.read(cx).focus().clone();
        }
        let mut handles = self.handles.borrow_mut();
        if let Some((_, h)) = handles.iter().find(|(t, _)| *t == target) {
            return h.clone();
        }
        let h = cx.focus_handle();
        handles.push((target, h.clone()));
        h
    }

    fn field_event(
        &mut self,
        source: &Entity<TextField>,
        event: &field::Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = match event {
            field::Event::Change(value)
                if source.read(cx).value() == value && self.panel.present().query != value =>
            {
                Input::Search(value.clone())
            }
            field::Event::Submit(_) => Input::Travel(Travel::Down),
            field::Event::Escape => Input::Escape,
            _ => return,
        };
        if let Some(o) = self.panel.present().offer(Target::Search) {
            self.send(&o, input, window, cx)
        }
    }

    fn begin_job(&mut self, event: Event, cx: &mut Context<Self>) {
        if self.state.pending || self.closing.is_some() {
            return;
        }
        self.replace(
            Snapshot {
                pending: true,
                failure: None,
                ..self.state
            },
            self.style,
            cx,
        );
        cx.emit(event);
    }

    fn send(&mut self, o: &Offer, input: Input, w: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_some()
            || (self.search.read(cx).composing() && matches!(input, Input::Activate))
        {
            return;
        }
        let before = self.panel.present();
        let old = before.selected;
        let popup = before.popup;
        let leaving = popup.and_then(|owner| paint::RetiredList::capture(self, &before, owner));
        let narrow = before.narrow;
        let empty = before.query.is_empty();
        let escape = matches!(input, Input::Escape);
        let search =
            matches!(input, Input::Focus | Input::Activate) && o.target() == Target::Search;
        let input = if search { Input::Focus } else { input };
        let armed = self.armed && self.handle_reset_focused(w);
        let Some(effect) = self.panel.dispatch(o, input) else {
            return;
        };
        self.pointer.clear();
        self.armed = false;
        self.hint = None;
        self.focus_due = true;
        self.on_reload = false;
        let revision = self.state.revision;
        match effect {
            Effect::Propose(values) => {
                let values = *values;
                self.begin_job(Event::Propose { revision, values }, cx);
                self.retired_list = leaving;
                if let Target::Reset(id) = o.target() {
                    self.resetting = Some((Instant::now(), id));
                }
                return;
            }
            Effect::ResetAll if armed => {
                if let Some(values) = self.panel.reset_proposal() {
                    self.begin_job(Event::Propose { revision, values }, cx)
                }
                return;
            }
            Effect::ResetAll => self.armed = true,
            Effect::Close if escape && narrow && self.finder && empty => self.finder = false,
            Effect::Close => self.dismiss(w, cx),
            Effect::ScrollToTop => self.scroll.set_offset(Default::default()),
            Effect::Refresh => {}
        }
        let view = self.panel.present();
        if view.popup.is_some() && popup.is_none() {
            self.retired_list = None;
            self.list = Some(Instant::now());
        }
        if view.popup.is_none() {
            self.list = None;
            self.retired_list = leaving;
        }
        if old != view.selected {
            let index = |dest| {
                view.navigation
                    .iter()
                    .position(|n| n.destination == dest)
                    .unwrap_or_default() as f32
            };
            self.page = Some((Instant::now(), index(view.selected) - index(old)));
        }
        if search || !view.query.is_empty() {
            self.finder = true
        }
        if matches!(view.focus, Target::Page(_) | Target::Selector) && view.query.is_empty() {
            self.finder = false
        }
        if view.query.is_empty() && !self.search.read(cx).value().is_empty() {
            self.search.update(cx, |field, cx| field.clear(w, cx));
        }
        cx.notify();
    }

    pub(crate) fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_some() {
            return;
        }
        self.closing = Some(Instant::now());
        self.search.update(cx, |field, cx| field.retire(w, cx));
        self.invalidate();
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.search.read(cx).composing() {
            return;
        }
        let k = &e.keystroke;
        let m = k.modifiers;
        let agrees = self.focus_matches(w, cx);
        if !agrees {
            if !self.focus_due {
                self.native_focus(w, cx)
            }
            if matches!(k.key.as_str(), "enter" | "space") || !self.focus_matches(w, cx) {
                w.prevent_default();
                cx.stop_propagation();
                return;
            }
        }
        let view = self.panel.present();
        let target = view.focus;
        let typing = self.search.read(cx).focus().is_focused(w);
        let tab = controls::is_traversal(k);
        let reverse = m.shift;
        if self.closing.is_some() {
            cx.stop_propagation();
            return;
        }
        if k.key == "escape" && (self.hint.is_some() || self.armed) {
            if !e.is_held {
                self.hint = None;
                self.armed = false;
                self.panel.resized();
                cx.notify();
            }
            w.prevent_default();
            cx.stop_propagation();
            return;
        }
        if (m.platform || m.control) && k.key == "f" && view.popup.is_none() {
            if let Some(o) = view.offer(Target::Search) {
                self.send(&o, Input::Focus, w, cx);
            }
            w.prevent_default();
            cx.stop_propagation();
            return;
        }
        if tab {
            self.cue = true;
        }
        if self.on_reload {
            if tab || k.key == "escape" {
                self.on_reload = false;
                let t = if reverse || !tab {
                    Target::Close
                } else {
                    Target::Search
                };
                if let Some(o) = view.offer(t) {
                    self.send(&o, Input::Focus, w, cx);
                }
            } else if matches!(k.key.as_str(), "enter" | "space") && !e.is_held {
                self.begin_job(
                    Event::Reload {
                        revision: self.state.revision,
                    },
                    cx,
                )
            }
            w.prevent_default();
            cx.stop_propagation();
            return;
        }
        if tab
            && self.state.failure.is_some()
            && view.popup.is_none()
            && ((target == Target::Close && !reverse) || (target == Target::Search && reverse))
        {
            self.armed = false;
            self.on_reload = true;
            self.reload.focus(w, cx);
            cx.notify();
            w.prevent_default();
            cx.stop_propagation();
            return;
        }
        if m.alt || m.control || m.platform {
            return;
        }
        if let Some((offer, input)) = interaction::navigation(&view, k.key.as_str()) {
            w.prevent_default();
            cx.stop_propagation();
            self.send(&offer, input, w, cx);
            return;
        }
        let mut dest = target;
        let trigger = paint::trigger(&view, target);
        let input = match k.key.as_str() {
            "tab" if tab => Input::Travel(if reverse {
                Travel::Previous
            } else {
                Travel::Next
            }),
            "escape" => Input::Escape,
            "up" | "down" if trigger => Input::Activate,
            "down" => Input::Travel(Travel::Down),
            "up" if !typing => Input::Travel(Travel::Up),
            "left" if !typing => Input::Travel(Travel::Left),
            "right" if !typing => Input::Travel(Travel::Right),
            "enter" | "space" if !typing => Input::Activate,
            _ if view.popup.is_some() => {
                let Some(t) = paint::jump(&view, &k.key) else {
                    return;
                };
                dest = t;
                Input::Focus
            }
            _ => return,
        };
        w.prevent_default();
        cx.stop_propagation();
        if e.is_held && matches!(input, Input::Activate | Input::Escape) {
            return;
        }
        if let Some(o) = view.offer(dest) {
            self.send(&o, input, w, cx)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_failure_and_protected_profiles_withdraw_even_an_armed_reset() {
        let style = Appearance {
            palette: Palette::new(Default::default()),
            increased_contrast: false,
            reduced_motion: true,
            reduced_transparency: true,
            touch: false,
        };
        let state = Snapshot {
            revision: 1,
            values: Settings {
                folders_first: true,
                status_counts: pell_views::preferences::StatusCounts::Hidden,
                ..Settings::default()
            },
            access: Access::Editable,
            failure: None,
            pending: false,
        };
        for blocked in [
            Snapshot {
                pending: true,
                ..state
            },
            Snapshot {
                failure: Some(labels::STALE),
                ..state
            },
            Snapshot {
                access: Access::ReadOnly,
                ..state
            },
        ] {
            let mut panel = Panel::new(state.catalog(style));
            let page = panel
                .present()
                .offer(Target::Page(Destination::Changed))
                .expect("Changed");
            panel.dispatch(&page, Input::Activate);
            let reset = panel
                .present()
                .offer(Target::ResetAll)
                .expect("two changes");
            assert_eq!(
                panel.dispatch(&reset, Input::Activate),
                Some(Effect::ResetAll)
            );
            let confirmation = panel.present().offer(Target::ResetAll).expect("confirm");
            panel.replace(blocked.catalog(style));
            assert!(panel.reset_proposal().is_none());
            assert_eq!(panel.present().count, 2);
            panel.replace(state.catalog(style));
            assert_eq!(panel.dispatch(&confirmation, Input::Activate), None);
        }
    }
}
