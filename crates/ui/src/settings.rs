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
        ProfileIssue, Row, RowId, Settings, Target, Travel, labels,
    },
    presentation::field::Field,
};
use std::{cell::RefCell, rc::Rc, time::Instant};

mod interaction;
mod layout;
mod motion;
mod paint;
use layout::Layout;
use modal::panel::{self as shell, Backdrop};

/// Advance revision whenever the expected storage snapshot changes, even for
/// identical values. Pass protected known values with ReadOnly access.
#[derive(Clone, Copy)]
pub(crate) struct Snapshot {
    pub revision: u64,
    pub values: Settings,
    pub access: Access,
    pub issue: Option<ProfileIssue>,
    pub pending: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Appearance {
    pub palette: Palette,
    pub caption: f32,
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
        let access = if self.pending || self.issue.is_some() {
            Access::ReadOnly
        } else {
            self.access
        };
        Catalog::with_contrast(self.values, access, style.increased_contrast)
            .with_reload(self.issue.is_some() && !self.pending)
    }
}

type Anchor = (Target, gpui::Bounds<Pixels>);

pub(crate) struct SettingsPanel {
    pub(crate) layer: surfaces::Layer,
    panel: Panel,
    state: Snapshot,
    style: Appearance,
    search: Entity<TextField>,
    handles: RefCell<Vec<(Target, FocusHandle)>>,
    finder: bool,
    cue: bool,
    armed: bool,
    focus_due: bool,
    scroll: ScrollHandle,
    menu_scroll: ScrollHandle,
    layout: Option<Layout>,
    hint: Option<RowId>,
    anchors: Rc<RefCell<Vec<Anchor>>>,
    presence: Option<motion::Transition<1>>,
    closing: bool,
    dismissed: bool,
    page: Option<motion::Motion>,
    backdrop: Backdrop,
    pointer: interaction::Pointer,
    watched: usize,
    retired_list: Option<paint::RetiredList>,
    rail_scroll: ScrollHandle,
    list: Option<motion::Transition<1>>,
    list_frame: Option<paint::ListFrame>,
    rows: motion::rows::Rows,
    files: motion::Files,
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
        let search_focus = search.read(cx).focus().clone();
        cx.on_focus(&search_focus, window, Self::native_focus)
            .detach();
        cx.observe_window_activation(window, |ui, _, cx| {
            ui.cancel_press();
            ui.disarm(cx);
        })
        .detach();
        cx.on_focus_lost(window, |ui, _, _| ui.cancel_press())
            .detach();
        let mut panel = Panel::new(state.catalog(style));
        let narrow = shell::layout(window, style.caption).narrow();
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
            finder: false,
            cue: false,
            armed: false,
            focus_due: true,
            scroll: ScrollHandle::new(),
            menu_scroll: ScrollHandle::new(),
            layout: None,
            hint: None,
            anchors: Default::default(),
            presence: None,
            closing: false,
            dismissed: false,
            page: None,
            layer: Default::default(),
            backdrop: Default::default(),
            pointer: Default::default(),
            watched: 0,
            retired_list: None,
            rail_scroll: ScrollHandle::new(),
            list: None,
            list_frame: None,
            rows: Default::default(),
            files: Default::default(),
        }
    }

    /// Use for job results and system appearance changes, never every frame.
    pub(crate) fn replace(&mut self, state: Snapshot, style: Appearance, cx: &mut Context<Self>) {
        if state.issue.is_some() {
            self.rows.cancel_resets();
        }
        self.state = state;
        self.style = style;
        self.invalidate();
        if state.pending {
            self.panel.replace_pending(state.catalog(style));
        } else {
            self.panel.replace(state.catalog(style));
        }
        cx.notify();
    }

    /// Exit is underway, including the last frame before the host unmounts.
    pub(crate) fn closing(&self) -> bool {
        self.closing
    }

    /// A confirmation lasts only while its button and window stay in use.
    /// Retire the offer that was displayed with it.
    fn disarm(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.armed) {
            self.panel.resized();
            self.pointer.clear();
            cx.notify()
        }
    }

    fn cancel_press(&mut self) {
        self.pointer.clear();
        self.backdrop.cancel();
    }

    fn invalidate(&mut self) {
        self.armed = false;
        self.cancel_press();
        self.hint = None;
        self.focus_due = true;
    }

    fn handle(&self, target: Target, cx: &Context<Self>) -> FocusHandle {
        let narrow = self.layout.is_some_and(Layout::narrow);
        if target == Target::Search && (!narrow || self.finder) {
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
        if self.state.pending || self.closing {
            return;
        }
        self.replace(
            Snapshot {
                pending: true,
                issue: None,
                ..self.state
            },
            self.style,
            cx,
        );
        cx.emit(event);
    }

    fn send(&mut self, o: &Offer, input: Input, w: &mut Window, cx: &mut Context<Self>) {
        if self.closing || (self.search.read(cx).composing() && matches!(input, Input::Activate)) {
            return;
        }
        let before = self.panel.present();
        let popup = before.popup;
        let leaving = popup.and_then(|_| paint::RetiredList::capture(self, &before));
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
        self.backdrop.cancel();
        self.armed = false;
        self.hint = None;
        self.focus_due = true;
        let revision = self.state.revision;
        match effect {
            Effect::Propose(values) => {
                let values = *values;
                self.begin_job(Event::Propose { revision, values }, cx);
                if leaving.is_some() {
                    self.retired_list = leaving;
                }
                if let Target::Reset(id) = o.target() {
                    let ms = if self.style.reduced_motion { 60. } else { 240. };
                    self.rows.reset(id, ms);
                }
                return;
            }
            Effect::ResetAll if armed => {
                if let Some(values) = self.panel.reset_proposal() {
                    self.begin_job(Event::Propose { revision, values }, cx)
                }
                return;
            }
            Effect::Reload => {
                self.begin_job(Event::Reload { revision }, cx);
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
        }
        if view.popup.is_none() && leaving.is_some() {
            self.retired_list = leaving;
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
        if self.closing {
            return;
        }
        self.closing = true;
        self.search.update(cx, |field, cx| field.retire(w, cx));
        self.invalidate();
        self.retired_list = None;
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
        let typing = self.search.read(cx).focus().is_focused(w);
        let tab = controls::is_traversal(k);
        let reverse = m.shift;
        if self.closing {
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
        if m.alt || m.control || m.platform {
            return;
        }
        // Every control activates on the bare key only. Shift reverses travel.
        let modified = reverse && matches!(k.key.as_str(), "enter" | "space");
        let action = if modified && !typing {
            Some(interaction::KeyAction::Consume)
        } else {
            interaction::key_action(&view, k.key.as_str(), typing, reverse, e.is_held)
        };
        let Some(action) = action else {
            return;
        };
        w.prevent_default();
        cx.stop_propagation();
        if let interaction::KeyAction::Send(offer, input) = action {
            self.send(&offer, input, w, cx)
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
            caption: 0.,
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
            issue: None,
            pending: false,
        };
        for blocked in [
            Snapshot {
                pending: true,
                ..state
            },
            Snapshot {
                issue: Some(ProfileIssue::Stale),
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
            assert_eq!(
                panel.present().offer(Target::Reload).is_some(),
                blocked.issue.is_some()
            );
            assert_eq!(panel.present().count, 2);
            panel.replace(state.catalog(style));
            assert_eq!(panel.dispatch(&confirmation, Input::Activate), None);
        }
    }

    #[test]
    fn reload_follows_the_same_offer_rules_as_other_controls() {
        let style = Appearance {
            palette: Palette::new(Default::default()),
            caption: 0.,
            increased_contrast: false,
            reduced_motion: false,
            reduced_transparency: false,
            touch: false,
        };
        let failed = Snapshot {
            revision: 3,
            values: Settings::default(),
            access: Access::ReadOnly,
            issue: Some(ProfileIssue::Protected),
            pending: false,
        };
        let mut panel = Panel::new(failed.catalog(style));
        let stale = panel.present().offer(Target::Reload).expect("reload");
        // Resizing or deactivation retires the displayed frame.
        panel.resized();
        assert_eq!(panel.dispatch(&stale, Input::Activate), None);
        let covered = panel.present().offer(Target::Reload).expect("reload");
        panel.set_layout(true, false);
        let selector = panel.present().offer(Target::Selector).expect("selector");
        panel.dispatch(&selector, Input::Activate);
        assert!(panel.present().offer(Target::Reload).is_none());
        assert_eq!(panel.dispatch(&covered, Input::Activate), None);
        let page = panel.present().focus;
        let entry = panel.present().offer(page).expect("open list");
        panel.dispatch(&entry, Input::Escape);

        let fresh = panel.present().offer(Target::Reload).expect("reload");
        assert_eq!(
            panel.dispatch(&fresh, Input::Activate),
            Some(Effect::Reload)
        );
        // Double delivery and a click during the job cannot start another.
        assert_eq!(panel.dispatch(&fresh, Input::Activate), None);
        let pending = Snapshot {
            pending: true,
            issue: None,
            ..failed
        };
        panel.replace_pending(pending.catalog(style));
        assert!(panel.present().offer(Target::Reload).is_none());
    }
}
