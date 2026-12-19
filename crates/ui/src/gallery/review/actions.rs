use crate::{ButtonKind, ControlId, Host, Palette, button, controls::keyboard_cue};
use gpui::{
    ClickEvent, Context, Div, KeyDownEvent, KeyboardButton, MouseButton, Stateful, prelude::*,
};
use pell_views::gallery_review::{Action, Decision, Target};

#[derive(Clone)]
pub(super) enum Command {
    Request(Target),
    Decide(Target, Decision),
    Replay(Decision),
    Disk,
    Navigate(super::Page),
}

pub(super) struct Control {
    pub(super) id: ControlId,
    label: &'static str,
    name: Option<String>,
    kind: ButtonKind,
    command: Option<Command>,
}

impl Control {
    pub(super) fn decision(decision: Decision) -> Self {
        let target = decision.scope().target;
        Self {
            id: decision_id(decision.action(), target),
            label: decision.label(),
            name: Some(decision.accessible_name()),
            kind: if decision.action() == Action::Approve {
                ButtonKind::Affirmative
            } else {
                ButtonKind::Normal
            },
            command: Some(Command::Decide(target, decision)),
        }
    }

    pub(super) fn request(target: Target) -> Self {
        Self {
            id: request_id(target),
            label: target.request_label(),
            name: None,
            kind: ButtonKind::Normal,
            command: Some(Command::Request(target)),
        }
    }

    pub(super) fn setup(id: &'static str, label: &'static str, command: Option<Command>) -> Self {
        Self {
            id: (id, 0),
            label,
            name: None,
            kind: if command.is_some() {
                ButtonKind::Normal
            } else {
                ButtonKind::Disabled
            },
            command,
        }
    }
}

pub(super) fn request_id(target: Target) -> ControlId {
    ("review-request", target as usize)
}

pub(super) const REFRESH_ID: ControlId = ("review-refresh", 0);

pub(super) fn decision_id(action: Action, target: Target) -> ControlId {
    let key = match action {
        Action::Deny => "review-deny",
        Action::Approve => "review-allow",
        Action::Revoke => "review-revoke",
        Action::Undo => "review-undo",
    };
    (key, target as usize)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Activation {
    Pointer,
    Key(KeyboardButton),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Press {
    id: ControlId,
    epoch: u64,
    activation: Activation,
}

fn activation_key(event: &KeyDownEvent) -> Option<Activation> {
    if event.is_held || event.keystroke.modifiers.modified() {
        return None;
    }
    match event.keystroke.key.as_str() {
        "space" => Some(Activation::Key(KeyboardButton::Space)),
        "enter" => Some(Activation::Key(KeyboardButton::Enter)),
        _ => None,
    }
}

fn accepts(pressed: Option<Press>, id: ControlId, epoch: u64, event: &ClickEvent) -> bool {
    let activation = match event {
        ClickEvent::Mouse(click) if click.up.button == MouseButton::Left => Activation::Pointer,
        ClickEvent::Keyboard(click) => Activation::Key(click.button),
        ClickEvent::Touch(_) => return true,
        _ => return false,
    };
    pressed
        == Some(Press {
            id,
            epoch,
            activation,
        })
}

impl Command {
    fn ready(&self, host: &Host, epoch: u64, cx: &gpui::App) -> bool {
        let Some(scene) = host.review.as_ref().filter(|scene| scene.epoch == epoch) else {
            return false;
        };
        match self {
            Self::Decide(target, decision) => {
                scene.example.is_current(decision)
                    && (decision.action() != Action::Approve
                        || *target != decision.scope().target
                        || scene.field.as_ref().is_some_and(|field| {
                            let Some(value) = field.read(cx).submittable() else {
                                return false;
                            };
                            // A committed field event can still be queued. Consent
                            // must match both the displayed decision and field value.
                            scene.example.preview().is_some_and(|preview| {
                                preview.after.strip_suffix('\n') == Some(value)
                            })
                        }))
            }
            _ => true,
        }
    }
}

impl Host {
    pub(super) fn review_button(
        &mut self,
        control: Control,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Control {
            id,
            label,
            name,
            kind,
            command,
        } = control;
        let face = button(false, cx, p, id, label, kind)
            .max_w_full()
            .whitespace_normal()
            .child(label)
            .when_some(name, |face, name| face.aria_label(name));
        let Some(command) = command else {
            return face;
        };
        let epoch = self.review.as_ref().expect("review scene").epoch;
        let tab_navigation = self.tab_navigation;
        let focus = self.button_focus(id, cx).clone();
        let keyboard = focus.clone();
        let destination = focus.clone();
        let press = command.clone();
        let for_key = command.clone();
        let accessible = command.clone();
        let host = cx.weak_entity();
        let focus_host = host.clone();
        keyboard_cue(face, tab_navigation, p, kind, &focus)
            .track_focus(&focus)
            .capture_any_mouse_down(cx.listener(
                move |host, event: &gpui::MouseDownEvent, window, cx| {
                    if event.button != MouseButton::Left {
                        return;
                    }
                    let ready = press.ready(host, epoch, cx);
                    let scene = host.review.as_mut().expect("review scene");
                    scene.press = ready.then_some(Press {
                        id,
                        epoch,
                        activation: Activation::Pointer,
                    });
                    if !ready {
                        // Preserve active native input when the preview cannot be committed.
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                },
            ))
            .capture_key_down(cx.listener(move |host, event: &KeyDownEvent, window, cx| {
                if event.is_held {
                    return;
                }
                let ready = keyboard.is_focused(window)
                    && window.is_window_active()
                    && for_key.ready(host, epoch, cx);
                let scene = host.review.as_mut().expect("review scene");
                scene.press = activation_key(event)
                    .filter(|_| ready)
                    .map(|activation| Press {
                        id,
                        epoch,
                        activation,
                    });
            }))
            .on_click(cx.listener(move |host, event: &ClickEvent, window, cx| {
                let scene = host.review.as_mut().expect("review scene");
                let pressed = scene.press.take();
                if window.is_window_active()
                    && focus.is_focused(window)
                    && accepts(pressed, id, epoch, event)
                    && command.ready(host, epoch, cx)
                {
                    host.review_command(&command, window, cx);
                }
            }))
            .on_a11y_action(gpui::accesskit::Action::Focus, move |_, window, cx| {
                let _ = focus_host.update(cx, |host, cx| {
                    if host
                        .review
                        .as_ref()
                        .is_some_and(|scene| scene.epoch == epoch)
                    {
                        host.review.as_mut().expect("review scene").clear_press();
                        window.focus(&destination, cx);
                    }
                });
            })
            .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if accessible.ready(host, epoch, cx) {
                        host.review_command(&accessible, window, cx);
                    }
                });
            })
    }
}

#[test]
fn release_requires_the_pressed_action_and_current_projection() {
    let click = ClickEvent::Keyboard(gpui::KeyboardClickEvent {
        button: KeyboardButton::Enter,
        ..Default::default()
    });
    let id = decision_id(Action::Approve, Target::HarborNotes);
    let pressed = Some(Press {
        id,
        epoch: 1,
        activation: Activation::Key(KeyboardButton::Enter),
    });
    assert!(accepts(pressed, id, 1, &click));
    assert!(!accepts(pressed, id, 2, &click));
    assert!(!accepts(
        pressed,
        decision_id(Action::Approve, Target::TideLog),
        1,
        &click
    ));
    assert!(!accepts(None, id, 1, &click));
}
