//! Native bindings for the Controls gallery's synthetic decisions.
mod card;
mod panel;
use self::reveal_control as reveal_child;
use crate::{
    ButtonKind, ControlId, Host, Palette, button, controls,
    field::{Event as FieldEvent, TextField},
    island, modal,
};
use gpui::{
    Bounds, Context, Div, Entity, FocusHandle, KeyDownEvent, Pixels, ScrollHandle, Size, Stateful,
    Window, div, prelude::*, px,
};
use pell_views::patterns::{Action, Decision, DraftId, Example, Sample, State, View};
use pell_views::presentation::gallery_documents::Focus;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Control(ControlId),
    Launcher(usize),
    Choice(Action),
    CopyName,
    PanelLauncher,
    PanelMenu,
    PanelBack,
}

pub(crate) struct Gallery {
    examples: [Example; Example::LAUNCHER_COUNT],
    active: Option<usize>,
    panel: Option<panel::Navigation>,
    pub(crate) backdrop: modal::panel::Backdrop,
    workspace_launcher: Option<usize>,
    pub(crate) serial: u64,
    handles: HashMap<Key, FocusHandle>,
    last_focus: Option<(Key, Size<Pixels>, Pixels)>,
    discard_row: usize,
    announce: bool,
    pub(super) launch_scroll: ScrollHandle,
    scroll: ScrollHandle,
    decision_layout: Option<modal::decision::DecisionLayout>,
    comparison_roomy: bool,
    copy_name: Option<Entity<TextField>>,
    copy_name_error: Option<&'static str>,
}

impl Gallery {
    pub(super) fn new(cx: &Context<Host>) -> Self {
        Self {
            examples: Example::launchers(),
            active: None,
            panel: None,
            backdrop: Default::default(),
            workspace_launcher: None,
            serial: 0,
            handles: (0..Example::LAUNCHER_COUNT)
                .map(Key::Launcher)
                .chain([Key::PanelLauncher, Key::PanelMenu, Key::PanelBack])
                .map(|key| (key, cx.focus_handle().tab_stop(true)))
                .collect(),
            last_focus: None,
            discard_row: 0,
            announce: false,
            launch_scroll: ScrollHandle::new(),
            scroll: ScrollHandle::new(),
            decision_layout: None,
            comparison_roomy: false,
            copy_name: None,
            copy_name_error: None,
        }
    }

    pub(super) fn view(&self) -> Option<View> {
        self.examples[self.active?].view()
    }

    fn comparison_view(&self, roomy: bool) -> Option<View> {
        self.examples[self.active?].view_with_comparison_space(roomy)
    }

    pub(crate) fn default_focus(&self) -> Option<&FocusHandle> {
        if let Some(panel) = self.panel {
            return self.handles.get(&panel.focus());
        }
        let Some(view) = self.view() else {
            return self.handles.get(&Key::Launcher(self.workspace_launcher?));
        };
        let key = if view.proposed_copy_name.is_some() {
            Key::CopyName
        } else {
            Key::Choice(view.preferred_focus)
        };
        self.handles.get(&key)
    }

    // Leave wheel scrolling alone until the focused control or scrollport changes.
    pub(super) fn reveal_on_change(
        &mut self,
        window: &Window,
        controls: &HashMap<ControlId, FocusHandle>,
        scroll_top: Pixels,
    ) -> Option<Key> {
        let focused = self
            .handles
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map(|(&key, _)| key)
            .or_else(|| {
                controls
                    .iter()
                    .find(|(_, handle)| handle.is_focused(window))
                    .map(|(&id, _)| Key::Control(id))
            })
            .map(|key| (key, window.viewport_size(), scroll_top));
        let previous = std::mem::replace(&mut self.last_focus, focused);
        focused.filter(|_| previous != focused).map(|(key, ..)| key)
    }
}

impl Host {
    pub(crate) fn gallery_pattern(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let gallery = self.patterns.as_mut().expect("active pattern");
        let view = gallery.view().expect("active decision");
        let reveal = gallery.reveal_on_change(window, &self.buttons, px(0.));
        self.pattern_card(view, p, reveal, window, cx)
    }

    pub(super) fn open_workspace_recovery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gallery = self
            .patterns
            .get_or_insert_with(|| Box::new(Gallery::new(cx)));
        let index = gallery.workspace_launcher.unwrap_or_else(|| {
            gallery
                .examples
                .iter()
                .position(|example| example.launcher_label() == Sample::Recovery.label())
                .expect("recovery launcher")
        });
        self.launch_pattern(index, window, cx);
    }

    pub(crate) fn workspace_palette(&self, native: Palette) -> Palette {
        if self
            .patterns
            .as_ref()
            .is_some_and(|gallery| gallery.workspace_launcher.is_some())
            && let Some(crate::Screen::Example(presenter)) = self.sessions.active()
        {
            return crate::effective_palette(native, &presenter.present());
        }
        native
    }

    pub(super) fn return_to_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gallery = self
            .patterns
            .as_mut()
            .expect("workspace launched from Controls");
        let index = gallery.workspace_launcher.expect("Controls launcher");
        gallery.serial += 1;
        gallery.last_focus = None;
        self.workspace_visible = false;
        self.modal_press = None;
        window.focus(&gallery.handles[&Key::Launcher(index)], cx);
        cx.notify();
    }

    pub(crate) fn pattern_field_focused(&self, window: &Window) -> bool {
        self.patterns
            .as_ref()
            .and_then(|gallery| gallery.handles.get(&Key::CopyName))
            .is_some_and(|focus| focus.is_focused(window))
    }

    pub(crate) fn leave_pattern_field(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pattern_field_focused(window)
            && let Some(field) = self
                .patterns
                .as_ref()
                .and_then(|gallery| gallery.copy_name.as_ref())
        {
            field.update(cx, |field, cx| field.end_input(window, cx));
        }
    }

    pub(crate) fn showing_pattern(&self) -> bool {
        self.patterns
            .as_ref()
            .is_some_and(|g| g.active.is_some() || g.panel.is_some())
    }

    fn launch_pattern(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let gallery = self.patterns.as_mut().expect("gallery launcher");
        gallery.examples[index].reopen();
        gallery.active = Some(index);
        gallery.decision_layout = Some(modal::decision::DecisionLayout::new(window));
        self.show_pattern(None, window, cx);
    }

    fn restore_into_workspace(
        &mut self,
        index: usize,
        decision: &Decision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let gallery = self.patterns.as_mut().expect("gallery decision");
        let mut initial = None;
        let scene = match self.workspace.as_deref_mut() {
            Some(scene) => scene,
            None => initial.insert(super::workspace::Workspace::for_recovery(cx)),
        };
        let Some(Focus::Row(id)) =
            scene.restore_draft(index, &mut gallery.examples[index], decision)
        else {
            return;
        };
        if let Some(scene) = initial {
            self.workspace = Some(Box::new(scene));
        }
        if !self.workspace_visible {
            gallery.workspace_launcher = Some(index);
        }
        self.workspace_visible = true;
        gallery.active = None;
        gallery.serial += 1;
        gallery.last_focus = None;
        self.modal_press = None;
        self.workspace
            .as_mut()
            .expect("restored workspace")
            .finish_recovery(Some(id), window, cx);
        cx.notify();
    }

    fn choose(&mut self, decision: &Decision, window: &mut Window, cx: &mut Context<Self>) {
        let gallery = self.patterns.as_mut().expect("gallery decision");
        let Some(index) = gallery.active else { return };
        let Some(view) = gallery.comparison_view(roomy_comparison(window.viewport_size())) else {
            return;
        };
        if !gallery.examples[index].is_current(decision)
            || !view
                .choices
                .iter()
                .any(|choice| choice.decision.id() == decision.id())
        {
            return;
        }
        let row = if let Action::RequestDiscard(id) = decision.id() {
            view.drafts.iter().position(|d| d.id == id)
        } else {
            None
        };
        if matches!(decision.id(), Action::RestoreCopy(_)) {
            self.restore_into_workspace(index, decision, window, cx);
            return;
        } else if decision.id() == Action::SaveCopy {
            let Some(name) = gallery
                .copy_name
                .as_ref()
                .and_then(|field| field.read(cx).submittable())
            else {
                return;
            };
            let error = if name.trim().is_empty() {
                pell_views::presentation::COPY_NAME_EMPTY
            } else {
                pell_views::presentation::COPY_NAME_ERROR
            };
            if !gallery.examples[index].submit_copy(decision, name) {
                gallery.copy_name_error = Some(error);
                cx.notify();
                return;
            }
        } else {
            let example = &mut gallery.examples[index];
            let accepted = if let Some(scene) = &mut self.workspace {
                scene.activate_recovery_choice(index, example, decision)
            } else {
                example.activate(decision)
            };
            if !accepted {
                return;
            }
        }
        if let Some(row) = row {
            gallery.discard_row = row;
        }
        self.show_pattern(Some((decision.id(), view.state)), window, cx);
    }

    fn show_pattern(
        &mut self,
        previous: Option<(Action, State)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let gallery = self.patterns.as_mut().expect("gallery transition");
        // Retire native hit targets and AccessKit paths even for identical retry failures.
        gallery.serial += 1;
        if let Some(field) = gallery.copy_name.take() {
            field.update(cx, |field, cx| field.retire(window, cx));
            gallery.handles.remove(&Key::CopyName);
        }
        gallery.copy_name_error = None;
        self.modal_press = None;
        gallery.last_focus = None;
        let retry_slot = matches!(
            previous,
            Some((
                Action::SaveAs | Action::RetryRead | Action::RetryCheckpoint,
                _
            ))
        );
        if !retry_slot && !matches!(previous, Some((Action::AdvanceEdit, _))) {
            gallery.scroll = ScrollHandle::new();
        }
        gallery.comparison_roomy = roomy_comparison(window.viewport_size());
        let key = if let Some(view) = gallery.comparison_view(gallery.comparison_roomy) {
            gallery.announce = announce_transition(previous.map(|(action, _)| action), view.state);
            // Register both comparison layouts so a resize can preserve or transfer focus
            // before the next tree is built.
            let other_layout = matches!(view.state, State::Comparison { .. })
                .then(|| gallery.comparison_view(!gallery.comparison_roomy))
                .flatten();
            for choice in view
                .choices
                .iter()
                .chain(other_layout.iter().flat_map(|v| &v.choices))
            {
                gallery
                    .handles
                    .entry(Key::Choice(choice.decision.id()))
                    .or_insert_with(|| cx.focus_handle().tab_stop(true));
            }
            if let Some(proposed) = &view.proposed_copy_name {
                use pell_views::presentation::{COPY_NAME_BYTES, field::Field};
                let model = Field::new(proposed, COPY_NAME_BYTES).expect("bounded sample name");
                let field = cx.new(|cx| TextField::new(model, window, cx));
                let save = view
                    .choices
                    .iter()
                    .find(|choice| choice.decision.id() == Action::SaveCopy)
                    .expect("copy choice")
                    .decision
                    .clone();
                let back = view.choices[0].decision.clone();
                let serial = gallery.serial;
                cx.subscribe_in(&field, window, move |host, emitter, event, window, cx| {
                    let Some(gallery) = host
                        .patterns
                        .as_mut()
                        .filter(|gallery| gallery.serial == serial)
                    else {
                        return;
                    };
                    match event {
                        FieldEvent::Change(value) => {
                            if gallery.copy_name_error.is_some()
                                && emitter.read(cx).submittable() == Some(value.as_str())
                            {
                                gallery.copy_name_error = None;
                                cx.notify();
                            }
                        }
                        FieldEvent::Submit(value)
                            if emitter.read(cx).submittable() == Some(value.as_str()) =>
                        {
                            host.choose(&save, window, cx);
                        }
                        FieldEvent::Escape => {
                            host.tab_navigation = true;
                            host.choose(&back, window, cx);
                        }
                        FieldEvent::Submit(_) => {}
                    }
                })
                .detach();
                gallery
                    .handles
                    .insert(Key::CopyName, field.read(cx).focus().clone());
                gallery.copy_name = Some(field);
                Key::CopyName
            } else {
                Key::Choice(next_focus(&view, previous, gallery.discard_row))
            }
        } else if self.workspace_visible {
            gallery.active = None;
            self.workspace
                .as_mut()
                .expect("recovery invoker")
                .finish_recovery(None, window, cx);
            cx.notify();
            return;
        } else {
            gallery.announce = false;
            Key::Launcher(gallery.active.take().expect("dismissed example"))
        };
        window.focus(&gallery.handles[&key], cx);
        cx.notify();
    }

    fn pattern_action(
        &self,
        face: Stateful<Div>,
        target: modal::Target,
        focus: &FocusHandle,
        cx: &Context<Self>,
        activate: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let keyboard = focus.clone();
        let face = face.when(
            matches!(target, modal::Target::Gallery(_, Key::Choice(Action::SaveCopy))),
            |face| {
                face.capture_any_mouse_down(cx.listener(move |host, event: &gpui::MouseDownEvent, window, cx| {
                    if event.button != gpui::MouseButton::Left { return; }
                    let ready = host.patterns.as_ref().is_some_and(|gallery| {
                        matches!(target, modal::Target::Gallery(serial, _) if serial == gallery.serial)
                            && gallery.copy_name.as_ref().and_then(|field| field.read(cx).submittable()).is_some()
                    });
                    if !ready {
                        // Reject before GPUI's bubble-phase focus transfer can retire IME or paste.
                        host.modal_press = None;
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }))
            },
        );
        let face =
            face.capture_key_down(cx.listener(move |host, event: &KeyDownEvent, window, cx| {
                if !host.tab_navigation
                    && !event.is_held
                    && keyboard.is_focused(window)
                    && matches!(event.keystroke.key.as_str(), "enter" | "space")
                {
                    host.tab_navigation = true;
                    cx.notify();
                }
            }));
        self.guarded_action(face, target, focus, cx, activate)
    }

    pub(super) fn pattern_launchers(
        &self,
        p: Palette,
        reveal: Option<Key>,
        cx: &Context<Self>,
    ) -> Div {
        let gallery = self.patterns.as_ref().expect("Controls gallery");
        let mut row = island(p).flex_none();
        for (index, example) in gallery.examples.iter().enumerate() {
            let key = Key::Launcher(index);
            let focus = &gallery.handles[&key];
            let kind = ButtonKind::Normal;
            let label = example.launcher_label();
            let face = controls::keyboard_cue(
                button(false, cx, p, ("sample", index), label, kind),
                self.tab_navigation,
                p,
                kind,
                focus,
            )
            .flex_none()
            .child(label);
            row = row.child(self.pattern_action(
                face,
                modal::Target::Gallery(gallery.serial, key),
                focus,
                cx,
                move |host, window, cx| host.launch_pattern(index, window, cx),
            ));
            if reveal == Some(key) {
                row = reveal_control(row, index, &gallery.launch_scroll);
            }
        }
        div()
            .flex()
            .flex_none()
            .child(row.max_w_full().id(("launchers", gallery.serial)))
    }
}

fn roomy_comparison(size: Size<Pixels>) -> bool {
    size.width >= px(541.) && size.height >= px(541.)
}

#[test]
fn comparison_requires_room_in_both_dimensions_for_direct_alternatives() {
    assert!(roomy_comparison(gpui::size(px(541.), px(541.))));
    assert!(!roomy_comparison(gpui::size(px(540.), px(700.))));
    assert!(!roomy_comparison(gpui::size(px(700.), px(540.))));
}

fn announce_transition(action: Option<Action>, state: State) -> bool {
    if state == State::SavingCopy {
        return action == Some(Action::AdvanceEdit);
    }
    matches!(
        action,
        None | Some(
            Action::SaveAs
                | Action::RetryRead
                | Action::RetryCheckpoint
                | Action::SaveCopy
                | Action::ConfirmCopyReplacement
                | Action::SimulateCheckpoint
                | Action::FinishSave
        )
    )
}

fn next_focus(view: &View, previous: Option<(Action, State)>, row: usize) -> Action {
    match previous {
        Some((Action::Back, State::CopyName { .. })) if view.state == State::SaveFailed => {
            Action::AlternateLocation
        }
        Some((
            Action::Back,
            State::CopyName { .. }
            | State::SaveFailed
            | State::SavedCopy
            | State::ModifiedAfterSave,
        )) => loss_return_focus(view, Action::SaveAs),
        Some((Action::Back, State::Comparison { .. } | State::StaleComparison))
        | Some((Action::SimulateCheckpoint, State::Conflict)) => {
            loss_return_focus(view, Action::Compare)
        }
        Some((Action::Cancel, State::LeavePending(leave) | State::ReviewNewerEdits(leave))) => {
            Action::RequestLeave(leave)
        }
        Some((action @ (Action::AdvanceEdit | Action::ToggleStagedSaves), _)) => action,
        Some((Action::Back, State::ConfirmUseDisk { .. })) => {
            loss_return_focus(view, Action::UseDisk)
        }
        Some((Action::Back, State::ConfirmReplaceDisk { .. })) => {
            loss_return_focus(view, Action::ReplaceDisk)
        }
        Some((Action::Cancel, State::ConfirmDiscard(id))) => Action::RequestDiscard(id),
        Some((Action::ConfirmDiscard(_), _)) => view
            .drafts
            .get(row)
            .or_else(|| view.drafts.last())
            .map(|draft| Action::RestoreCopy(draft.id))
            .unwrap_or(view.preferred_focus),
        Some((Action::RetryRead, _)) => Action::RestoreCopy(DraftId::Lighthouse),
        Some((Action::RetryCheckpoint, _)) => view
            .drafts
            .last()
            .map(|draft| Action::RestoreCopy(draft.id))
            .unwrap_or(view.preferred_focus),
        _ => view.preferred_focus,
    }
}

#[test]
fn staged_leave_completion_announces_and_cancel_restores_the_invoking_control() {
    let mut example = Example::launchers()
        .into_iter()
        .find(|e| e.view().is_some_and(|v| v.state == State::LeaveStart))
        .expect("Interrupted leave");
    let request = example
        .view()
        .expect("leave launcher")
        .choices
        .into_iter()
        .find(|c| c.label == "Close note")
        .expect("close choice")
        .decision
        .id();
    let Action::RequestLeave(leave) = request else {
        panic!("close must request leave");
    };
    for action in [
        Action::ToggleStagedSaves,
        request,
        Action::SaveAs,
        Action::SaveCopy,
        Action::FinishSave,
        Action::AlternateLocation,
        Action::SaveCopy,
        Action::AdvanceEdit,
        Action::FinishSave,
        Action::Cancel,
    ] {
        let before = example.view().expect("visible pattern");
        let decision = &before
            .choices
            .iter()
            .find(|c| c.decision.id() == action)
            .expect("available choice")
            .decision;
        if action == Action::SaveCopy {
            assert!(example.submit_copy(decision, "North pier.md"));
        } else {
            assert!(example.activate(decision));
        }
        let after = example.view().expect("next state");
        let announce = announce_transition(Some(action), after.state);
        let has_feedback = after.save_result.is_some() || after.error.is_some();
        assert_eq!(has_feedback && announce, action == Action::FinishSave);
        if after.state == State::SavingCopy {
            assert_eq!(announce, action == Action::AdvanceEdit);
            assert!(after.pending_action.is_some());
        }
        let focus = next_focus(&after, Some((action, before.state)), 0);
        assert!(after.choices.iter().any(|c| c.decision.id() == focus));
        if action == Action::AdvanceEdit {
            assert_eq!(focus, Action::AdvanceEdit);
        }
        if after.state == State::ReviewNewerEdits(leave) {
            assert_eq!(focus, Action::Cancel);
        }
        if action == Action::Cancel {
            assert_eq!(focus, request);
        }
    }
}

fn loss_return_focus(view: &View, invoking: Action) -> Action {
    [invoking, Action::KeepOne]
        .into_iter()
        .find(|&action| {
            view.choices
                .iter()
                .any(|choice| choice.decision.id() == action)
        })
        .unwrap_or(view.preferred_focus)
}

#[test]
fn conflict_simulations_and_stale_exits_transfer_focus_to_available_safe_controls() {
    use Action::*;
    for roomy in [false, true] {
        let mut example = Example::new(Sample::Conflict);
        for (action, expected) in [
            (SimulateCheckpoint, Compare),
            (Compare, Back),
            (SimulateDiskChange, Back),
            (Back, Compare),
        ] {
            let before = example
                .view_with_comparison_space(roomy)
                .expect("before action");
            let choice = before
                .choices
                .iter()
                .find(|c| c.decision.id() == action)
                .expect("invoking control");
            assert!(example.activate(&choice.decision));
            let after = example
                .view_with_comparison_space(roomy)
                .expect("after action");
            let focus = next_focus(&after, Some((action, before.state)), 0);
            assert_eq!(focus, expected);
            assert!(after.choices.iter().any(|c| c.decision.id() == focus));
        }
        let conflict = example.view().expect("returned to conflict");
        let compare = conflict
            .choices
            .iter()
            .find(|c| c.decision.id() == Compare)
            .expect("Compare");
        assert!(example.activate(&compare.decision));
        assert_eq!(
            example.view().expect("reopened comparison").versions[0].detail,
            "Modified 09:44"
        );
    }

    let mut example = Example::new(Sample::Conflict);
    for action in [Compare, SimulateDiskChange, RefreshComparison] {
        let before = example.view().expect("before action");
        let choice = before
            .choices
            .iter()
            .find(|c| c.decision.id() == action)
            .expect("invoking control");
        assert!(example.activate(&choice.decision));
    }
    let after = example.view().expect("refreshed comparison");
    assert_eq!(
        next_focus(&after, Some((RefreshComparison, State::StaleComparison)), 0),
        Back
    );
    assert_eq!(after.choices[0].decision.id(), Back);
}

#[test]
fn copy_naming_back_returns_focus_to_the_invoking_control() {
    let naming = State::CopyName {
        from_comparison: false,
    };
    for (state, expected) in [
        (State::Missing, Action::SaveAs),
        (State::SaveFailed, Action::AlternateLocation),
    ] {
        let view = Example::launchers()
            .into_iter()
            .find_map(|example| example.view().filter(|view| view.state == state))
            .expect("copy origin");
        assert_eq!(next_focus(&view, Some((Action::Back, naming)), 0), expected);
    }
}

pub(super) fn reveal_control(row: Div, index: usize, scroll: &ScrollHandle) -> Div {
    reveal_item(row, index, scroll, px(4.))
}

fn reveal_item(row: Div, index: usize, scroll: &ScrollHandle, margin: Pixels) -> Div {
    let scroll = scroll.clone();
    row.on_children_prepainted(move |children, window, _| {
        let delta = reveal_with_margin(children[index], scroll.bounds(), margin);
        if delta != px(0.) {
            let mut offset = scroll.offset();
            offset.y += delta;
            scroll.set_offset(offset);
            window.request_animation_frame();
        }
    })
}

#[cfg(test)]
fn reveal_delta(action: Bounds<Pixels>, client: Bounds<Pixels>) -> Pixels {
    reveal_with_margin(action, client, px(4.))
}

fn reveal_with_margin(action: Bounds<Pixels>, client: Bounds<Pixels>, margin: Pixels) -> Pixels {
    // An opening window can briefly be smaller than one control. Scrolling
    // then would carry an arbitrary offset into the first usable frame.
    if client.size.height < action.size.height + margin * 2. {
        return px(0.);
    }
    let top = client.top() + margin;
    let bottom = client.bottom() - margin - action.size.height;
    action.top().clamp(top, bottom.max(top)) - action.top()
}

#[test]
fn gallery_focus_after_discard_follows_the_nearest_surviving_choice() {
    use pell_views::patterns::DraftId::{Harbor, Island, Untitled};
    let mut example = Example::new(Sample::Recovery);
    for (row, id, expected) in [
        (1, Island, Action::RestoreCopy(Untitled)),
        (1, Untitled, Action::RestoreCopy(Harbor)),
        (0, Harbor, Action::Done),
    ] {
        let confirm = Action::ConfirmDiscard(id);
        for action in [Action::RequestDiscard(id), confirm] {
            let choice = example
                .view()
                .expect("open example")
                .choices
                .into_iter()
                .find(|c| c.decision.id() == action)
                .expect("available action");
            assert!(example.activate(&choice.decision));
        }
        let view = example.view().expect("remaining drafts or empty");
        assert_eq!(
            next_focus(&view, Some((confirm, State::ConfirmDiscard(id))), row),
            expected
        );
    }
}

#[test]
fn gallery_recovery_cancel_and_retry_reveal_the_relevant_draft_actions() {
    let mut example = Example::new(Sample::Unreadable);
    let id = DraftId::Island;
    for (action, expected) in [
        (Action::RequestDiscard(id), Action::Cancel),
        (Action::Cancel, Action::RequestDiscard(id)),
        (Action::RetryRead, Action::RestoreCopy(DraftId::Lighthouse)),
    ] {
        let previous = example.view().expect("open example");
        let choice = previous
            .choices
            .iter()
            .find(|choice| choice.decision.id() == action)
            .expect("available action");
        assert!(example.activate(&choice.decision));
        let view = example.view().expect("next state");
        let focus = next_focus(&view, Some((action, previous.state)), 1);
        assert_eq!(focus, expected);
        assert!(
            view.choices
                .iter()
                .any(|choice| choice.decision.id() == focus)
        );
    }
}

#[test]
fn loss_prompt_back_restores_the_invoking_choice_or_visible_disclosure() {
    use Action::*;
    for invoking in [UseDisk, ReplaceDisk] {
        for (roomy_at_request, roomy_on_return) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let mut example = Example::new(Sample::Conflict);
            let activate = |example: &mut Example, action| {
                let view = example
                    .view_with_comparison_space(roomy_at_request)
                    .expect("open example");
                let choice = view
                    .choices
                    .iter()
                    .find(|c| c.decision.id() == action)
                    .expect("available choice");
                assert!(example.activate(&choice.decision));
            };
            activate(&mut example, Compare);
            if !roomy_at_request {
                activate(&mut example, KeepOne);
            }
            activate(&mut example, invoking);
            let prompt = example.view().expect("loss prompt");
            assert_eq!(prompt.preferred_focus, Back);
            activate(&mut example, Back);

            let returned = example
                .view_with_comparison_space(roomy_on_return)
                .expect("returned");
            let expected = if roomy_at_request && !roomy_on_return {
                KeepOne
            } else {
                invoking
            };
            assert_eq!(
                next_focus(&returned, Some((Back, prompt.state)), 0),
                expected
            );
        }
    }
}

#[test]
fn gallery_reveals_both_ends_of_a_short_card_after_resize() {
    let bounds =
        |y, height| Bounds::new(gpui::point(px(0.), px(y)), gpui::size(px(100.), px(height)));
    let action = bounds(200., pell_design::CONTROL_HEIGHT);
    assert_eq!(reveal_delta(bounds(1837., 32.), bounds(37., 31.)), px(0.));
    assert_eq!(reveal_delta(bounds(0., 32.), bounds(52., 390.)), px(56.));
    assert_eq!(reveal_delta(action, bounds(52., 200.)), px(0.));
    assert_eq!(reveal_delta(action, bounds(52., 150.)), px(-34.));
    assert_eq!(reveal_delta(bounds(15., 32.), bounds(52., 150.)), px(41.));
}

#[test]
fn gallery_controls_reveal_uses_the_inset_scrollport_edges() {
    let bounds =
        |y, height| Bounds::new(gpui::point(px(0.), px(y)), gpui::size(px(100.), px(height)));
    let client = bounds(51., 339.);
    assert_eq!(reveal_delta(bounds(55., 32.), client), px(0.));
    assert_eq!(reveal_delta(bounds(44., 32.), client), px(11.));
    assert_eq!(reveal_delta(bounds(365., 32.), client), px(-11.));
}

#[test]
fn recovery_reveal_includes_the_whole_draft_and_its_six_pixel_margin() {
    let bounds =
        |y, height| Bounds::new(gpui::point(px(0.), px(y)), gpui::size(px(100.), px(height)));
    let client = bounds(100., 200.);
    assert_eq!(
        reveal_with_margin(bounds(204., 112.), client, px(6.)),
        px(-22.)
    );
    assert_eq!(
        reveal_with_margin(bounds(82., 112.), client, px(6.)),
        px(24.)
    );
    assert_eq!(
        reveal_with_margin(bounds(106., 112.), client, px(6.)),
        px(0.)
    );
}

#[test]
fn checkpoint_retry_reveals_the_final_draft_and_keeps_done_when_empty() {
    let example = Example::new(Sample::Recovery);
    let view = example.view().expect("drafts");
    let empty = Example::new(Sample::Empty).view().expect("empty recovery");
    let retry = Some((Action::RetryCheckpoint, State::Recovery));
    assert_eq!(
        next_focus(&view, retry, 0),
        Action::RestoreCopy(DraftId::Untitled)
    );
    assert_eq!(next_focus(&empty, retry, 0), Action::Done);
}
