use crate::{ControlId, Host, Screen};
use gpui::{
    ClickEvent, Context, Div, FocusHandle, KeyDownEvent, KeyboardButton, MouseButton, Stateful,
    Window, prelude::*,
};
use pell_views::presentation::{Content, Intent, Line, Presentation, Presenter};

// GPUI delivers mouse and keyboard clicks to the latest listener after redraw.
// Keep the original intent until release, independently of the rendered button.
pub(crate) struct Press {
    id: ControlId,
    intent: Intent,
    key: Option<KeyboardButton>,
}

impl Press {
    // Return true to suppress GPUI's default key-down handling. It would
    // refresh the focus generation on repeat, masking a focus round trip.
    fn key_down(
        pending: &mut Option<Self>,
        event: &KeyDownEvent,
        id: ControlId,
        intent: Intent,
        available: bool,
    ) -> bool {
        if event.keystroke.modifiers.modified() {
            return false;
        }
        let key = match event.keystroke.key.as_str() {
            "space" => KeyboardButton::Space,
            "enter" => KeyboardButton::Enter,
            _ => return false,
        };
        if crate::repeated_activation(event) {
            return true;
        }
        *pending = available.then_some(Self {
            id,
            intent,
            key: Some(key),
        });
        !available
    }

    fn click(
        pending: &mut Option<Self>,
        presenter: &Presenter,
        id: ControlId,
        intent: Intent,
        event: &ClickEvent,
        focused: bool,
    ) -> Option<Intent> {
        let press = pending.take();
        let key = match event {
            ClickEvent::Mouse(click) if click.up.button == MouseButton::Left => None,
            ClickEvent::Mouse(_) => return None,
            ClickEvent::Keyboard(click) => Some(click.button),
            ClickEvent::Touch(_) => {
                return presenter.accepts_document_intent(intent).then_some(intent);
            }
        };
        press
            .filter(|press| press.key == key)?
            .release(presenter, id, focused)
    }

    fn release(self, presenter: &Presenter, id: ControlId, focused: bool) -> Option<Intent> {
        (focused && self.id == id && presenter.accepts_document_intent(self.intent))
            .then_some(self.intent)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum AccessibleFocus {
    Application,
    Source,
    Button(Intent),
}

impl AccessibleFocus {
    fn begin(
        self,
        presenter: &Presenter,
        already_focused: bool,
        press: &mut Option<Press>,
    ) -> bool {
        let available = match self {
            Self::Application => presenter.is_editable(),
            Self::Source => presenter.source_input().is_some(),
            Self::Button(intent) => presenter.accepts_document_intent(intent),
        };
        if already_focused || !available {
            return false;
        }
        // GPUI can coalesce a departure and return before blur observers run.
        *press = None;
        true
    }

    fn blocked(self, host: &Host) -> bool {
        match self {
            Self::Button(intent) => host.control_blocked(intent),
            _ => host.modal_open(),
        }
    }

    pub(crate) fn track(
        self,
        element: Stateful<Div>,
        focus: &FocusHandle,
        cx: &Context<Host>,
    ) -> Stateful<Div> {
        let host = cx.weak_entity();
        let focus = focus.clone();
        element.track_focus(&focus).on_a11y_action(
            gpui::accesskit::Action::Focus,
            move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if host.dialog.is_none()
                        && !self.blocked(host)
                        && let Some(Screen::Example(presenter)) = host.sessions.active()
                        && self.begin(presenter, focus.is_focused(window), &mut host.press)
                    {
                        // Even a return to Source can precede the previous blur.
                        host.end_input(window, cx);
                        // A matching action listener replaces GPUI's default Focus.
                        host.focus_control(&focus, window, cx);
                    }
                });
            },
        )
    }
}

// Keep a surviving invoker. Otherwise choose a visible enabled neighbor.
// None denotes the Source editor.
fn focus_target(view: &Presentation, invoker: Option<ControlId>) -> Option<ControlId> {
    let redo = match &view.content {
        Content::Note { lines, redo, .. } => {
            if lines.iter().any(|line| {
                matches!(line, Line::Task(item) if Some(item.id) == invoker && item.activation.is_some())
            }) {
                return invoker;
            }
            redo
        }
        Content::Source { redo, .. } => redo,
        Content::Gallery { .. } => return None,
    };
    for (item, counterpart) in [(&view.undo, redo), (redo, &view.undo)] {
        if Some(item.id) == invoker {
            if item.activation.is_some() {
                return invoker;
            }
            if counterpart.activation.is_some() {
                return Some(counterpart.id);
            }
        }
    }
    if matches!(view.content, Content::Note { .. }) {
        return view
            .view_destination()
            .filter(|item| item.activation.is_some())
            .map(|item| item.id);
    }
    None
}

pub(crate) fn document_button(
    element: Stateful<Div>,
    id: ControlId,
    intent: Intent,
    cx: &Context<Host>,
) -> Stateful<Div> {
    element
        .capture_any_mouse_down(cx.listener(
            move |host, event: &gpui::MouseDownEvent, window, cx| {
                host.begin_press(id, intent, event.button, window, cx);
            },
        ))
        .capture_key_down(cx.listener(move |host, event: &KeyDownEvent, window, _| {
            let available = window.is_window_active()
                && host.dialog.is_none()
                && !host.control_blocked(intent)
                && host
                    .buttons
                    .get(&id)
                    .is_some_and(|focus| focus.is_focused(window))
                && matches!(host.sessions.active(), Some(Screen::Example(p)) if p.accepts_document_intent(intent));
            if Press::key_down(&mut host.press, event, id, intent, available) {
                window.prevent_default();
            }
        }))
        .on_click(cx.listener(move |host, event: &ClickEvent, window, cx| {
            let Some(Screen::Example(presenter)) = host.sessions.active() else {
                return;
            };
            let focused = (!event.is_keyboard() || window.is_window_active())
                && host
                    .buttons
                    .get(&id)
                    .is_some_and(|focus| focus.is_focused(window));
            if let Some(original) =
                Press::click(&mut host.press, presenter, id, intent, event, focused)
            {
                host.activate(id, original, window, cx);
            }
        }))
}

impl Host {
    pub(crate) fn focus_document(
        &mut self,
        view: &Presentation,
        invoker: Option<ControlId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = focus_target(view, invoker) {
            window.focus(self.button_focus(id, cx), cx);
        } else {
            self.focus_editor(window, cx);
        }
    }

    fn begin_press(
        &mut self,
        id: ControlId,
        intent: Intent,
        button: MouseButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.press = None;
        if self.dialog.is_none()
            && !self.control_blocked(intent)
            && let Some(Screen::Example(presenter)) = self.sessions.active()
            && presenter.accepts_document_intent(intent)
        {
            // Overlay presses are inside the full-client editor. Retire its
            // handler before GPUI transfers focus in the bubble phase.
            self.end_input(window, cx);
            if button == MouseButton::Left {
                self.press = Some(Press {
                    id,
                    intent,
                    key: None,
                });
            }
        } else {
            window.prevent_default();
            cx.stop_propagation();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn activation(key: &'static str) -> (KeyDownEvent, ClickEvent) {
        let down = KeyDownEvent {
            keystroke: gpui::Keystroke::parse(key).expect("key"),
            is_held: false,
            prefer_character_input: false,
        };
        let click = ClickEvent::Keyboard(gpui::KeyboardClickEvent {
            button: match key {
                "space" => KeyboardButton::Space,
                "enter" => KeyboardButton::Enter,
                _ => unreachable!(),
            },
            ..Default::default()
        });
        (down, click)
    }

    #[test]
    fn repeat_cannot_arm_discard_after_leaving_cancel() {
        for key in ["space", "enter"] {
            let (mut event, _) = activation(key);
            assert!(!crate::repeated_activation(&event));
            // Focus has moved from Cancel to Discard before the repeat.
            event.is_held = true;
            assert!(crate::repeated_activation(&event));
            event.is_held = false;
            assert!(!crate::repeated_activation(&event));
        }
    }

    #[test]
    fn held_keys_cannot_retarget_a_redrawn_undo() {
        for key in ["space", "enter"] {
            let mut p = Presenter::source_fixture();
            let input = p.source_input().expect("source");
            p.replace_source(&input, "a").expect("edit");
            let undo = p.present().undo;
            let (mut down, click) = activation(key);
            let mut press = None;
            let original = undo.activation.expect("undo");
            assert!(!Press::key_down(&mut press, &down, undo.id, original, true));

            let input = p.source_input().expect("source");
            p.replace_source(&input, "🌱").expect("second edit");
            let current = p.present().undo.activation.expect("new undo");
            down.is_held = true;
            assert!(Press::key_down(&mut press, &down, undo.id, current, true));
            assert!(Press::click(&mut press, &p, undo.id, current, &click, true).is_none());

            down.is_held = false;
            assert!(!Press::key_down(&mut press, &down, undo.id, current, true));
            let fresh =
                Press::click(&mut press, &p, undo.id, current, &click, true).expect("fresh undo");
            assert!(Press::click(&mut press, &p, undo.id, current, &click, true).is_none());
            p.activate(fresh);
            assert_eq!(p.source_input().expect("source").text, input.text);
        }
    }

    #[test]
    fn keyboard_release_requires_uninterrupted_focus_and_matching_input() {
        let p = Presenter::untitled();
        let new = p.present().new_note.expect("new");
        let intent = new.activation.expect("enabled");
        let id = ("file-state", 0);
        let (mut down, space) = activation("space");
        let (_, enter) = activation("enter");
        let mut press = None;
        let button = AccessibleFocus::Button(intent);
        Press::key_down(&mut press, &down, id, intent, true);
        assert!(!button.begin(&p, true, &mut press));
        assert!(Press::click(&mut press, &p, id, intent, &space, true).is_some());

        Press::key_down(&mut press, &down, id, intent, true);
        assert!(AccessibleFocus::Source.begin(&p, false, &mut press));
        assert!(button.begin(&p, false, &mut press));
        down.is_held = true;
        assert!(Press::key_down(&mut press, &down, id, intent, true));
        assert!(Press::click(&mut press, &p, id, intent, &space, true).is_none());

        down.is_held = false;
        for (target, event) in [
            (new.id, &space),
            (id, &enter),
            (id, &ClickEvent::Mouse(Default::default())),
        ] {
            Press::key_down(&mut press, &down, id, intent, true);
            assert!(Press::click(&mut press, &p, target, intent, event, true).is_none());
        }
        assert!(Press::key_down(&mut press, &down, id, intent, false));
        assert!(Press::click(&mut press, &p, id, intent, &space, true).is_none());
        // AccessKit Click dispatches a left mouse down/up through GPUI.
        press = Some(Press {
            id,
            intent,
            key: None,
        });
        let mouse = ClickEvent::Mouse(Default::default());
        assert!(Press::click(&mut press, &p, id, intent, &mouse, true).is_some());
        let tap = ClickEvent::Touch(Default::default());
        assert!(Press::click(&mut press, &p, id, intent, &tap, false).is_some());
    }

    #[test]
    fn file_release_must_belong_to_the_original_focused_control() {
        let p = Presenter::untitled();
        let intent = p
            .present()
            .new_note
            .expect("new")
            .activation
            .expect("available");
        let id = ("file-state", 0);
        let down = || Press {
            id,
            intent,
            key: None,
        };
        assert!(down().release(&p, ("new-note", 0), true).is_none());
        assert!(down().release(&p, id, false).is_none());
        assert!(down().release(&p, id, true).is_some());
        assert!(down().release(&Presenter::untitled(), id, true).is_none());
    }

    #[test]
    fn accessible_root_round_trip_retires_composition_before_repaint() {
        let mut presenter = Presenter::source_fixture();
        let input = presenter.source_input().expect("source");
        presenter
            .mark_source(&input, None, "文", None)
            .expect("preedit");
        let marked = presenter.source_input().expect("marked input");
        let mut press = None;
        assert!(!AccessibleFocus::Source.begin(&presenter, true, &mut press));
        assert!(presenter.source_input().expect("source").marked.is_some());

        // The root takes focus and Source returns without an intervening blur.
        assert!(AccessibleFocus::Application.begin(&presenter, false, &mut press));
        presenter
            .cancel_source(&marked)
            .expect("retire original input");
        assert!(AccessibleFocus::Source.begin(&presenter, false, &mut press));
        let fresh = presenter.source_input().expect("refocused source");
        assert!(fresh.marked.is_none());
        assert_eq!(
            presenter.replace_source(&marked, "late"),
            Err(pell_views::presentation::Rejection::Stale)
        );
        presenter.replace_source(&fresh, "!").expect("fresh input");
    }

    #[test]
    fn accessible_focus_away_and_back_interrupts_only_the_held_press() {
        let mut presenter = Presenter::source_fixture();
        let input = presenter.source_input().expect("source");
        presenter.replace_source(&input, "!").expect("edit");
        let undo = presenter.present().undo;
        let intent = undo.activation.expect("undo");
        let button = AccessibleFocus::Button(intent);
        let down = || {
            Some(Press {
                id: undo.id,
                key: None,
                intent,
            })
        };
        let mut press = down();
        assert!(!button.begin(&presenter, true, &mut press));
        assert!(press.is_some());
        // No key, document change, or paint between the two Focus requests.
        assert!(AccessibleFocus::Source.begin(&presenter, false, &mut press));
        assert!(press.is_none());
        assert!(button.begin(&presenter, false, &mut press));
        let release = |press: Press| press.release(&presenter, undo.id, true);
        assert!(press.take().and_then(release).is_none());
        let fresh = down().and_then(release).expect("fresh click");
        presenter.activate(fresh);
        assert!(presenter.present().undo.activation.is_none());
        assert!(!button.begin(&presenter, false, &mut press));
    }

    #[test]
    fn stale_overlay_presses_do_not_retarget_the_latest_undo() {
        let mut presenter = Presenter::source_fixture();
        let note = presenter.present().view_destination().expect("note");
        let view_press = Press {
            id: note.id,
            key: None,
            intent: note.activation.expect("note"),
        };
        let input = presenter.source_input().expect("source");
        presenter.replace_source(&input, "!").expect("edit");
        let undo = presenter.present().undo;
        let press = Press {
            id: undo.id,
            key: None,
            intent: undo.activation.expect("undo"),
        };
        let input = presenter.source_input().expect("source");
        presenter.replace_source(&input, "?").expect("second edit");
        let current = presenter.present().undo;
        assert!(current.activation.is_some());
        assert!(press.release(&presenter, current.id, true).is_none());
        assert!(view_press.release(&presenter, note.id, true).is_none());
        let intent = current.activation.expect("current undo");
        let held = || Press {
            id: current.id,
            key: None,
            intent,
        };
        assert!(held().release(&presenter, current.id, false).is_none());
        let input = presenter.source_input().expect("source");
        let (down, click) = activation("enter");
        let mut keyboard = None;
        Press::key_down(&mut keyboard, &down, current.id, intent, true);
        presenter
            .mark_source(&input, None, "文", None)
            .expect("preedit");
        assert!(
            Press::click(&mut keyboard, &presenter, current.id, intent, &click, true).is_none()
        );
        let mut press = Some(held());
        let focus = AccessibleFocus::Button(intent);
        assert!(!focus.begin(&presenter, false, &mut press));
        assert!(
            press
                .expect("held")
                .release(&presenter, current.id, true)
                .is_none()
        );
        assert!(presenter.source_input().expect("source").marked.is_some());
    }

    #[test]
    fn focus_follows_the_view_and_exhausted_history() {
        let mut p = Presenter::source_fixture();
        let note = p.present().view_destination().expect("note");
        p.activate(note.activation.expect("note"));
        let view = p.present();
        let source = view.view_destination().expect("source");
        assert_eq!(focus_target(&view, Some(note.id)), Some(source.id));
        let Content::Note { lines, .. } = view.content else {
            unreachable!()
        };
        let task = lines
            .into_iter()
            .find_map(|line| match line {
                Line::Task(item) => Some(item),
                _ => None,
            })
            .expect("task");
        p.activate(task.activation.expect("toggle"));
        assert_eq!(focus_target(&p.present(), Some(task.id)), Some(task.id));
        let undo = p.present().undo;
        p.activate(undo.activation.expect("undo"));
        let view = p.present();
        let Content::Note { redo, .. } = &view.content else {
            unreachable!()
        };
        assert_eq!(focus_target(&view, Some(undo.id)), Some(redo.id));
        p.activate(redo.activation.expect("redo"));
        assert_eq!(focus_target(&p.present(), Some(redo.id)), Some(undo.id));
        p.activate(
            p.present()
                .view_destination()
                .expect("source")
                .activation
                .expect("switch"),
        );
        assert_eq!(focus_target(&p.present(), Some(source.id)), None);
    }
}
