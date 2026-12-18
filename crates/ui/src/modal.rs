//! Shared modal surfaces and action guards across redraws and focus changes.
use super::{Host, Palette};
use gpui::{
    ClickEvent, Context, Div, FocusHandle, KeyDownEvent, KeyboardButton, MouseButton, Stateful,
    Window, div, prelude::*, px, rgb,
};
use pell_views::operations::FileScope;

/// Callers bound the scroll height and place dialog semantics on the appropriate node.
pub(super) fn elevated_card(id: impl Into<gpui::ElementId>, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .bg(rgb(p.card))
        .rounded(px(pell_design::ISLAND_RADIUS))
        .shadow_md()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    scope: FileScope,
    key: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Press {
    target: Target,
    button: Option<KeyboardButton>,
}

impl Target {
    fn pointer(self) -> Press {
        Press {
            target: self,
            button: None,
        }
    }

    fn key_down(self, pending: &mut Option<Press>, event: &KeyDownEvent, active: bool) {
        if !active || event.keystroke.modifiers.modified() {
            *pending = None;
            return;
        }
        if event.is_held {
            return;
        }
        let button = match event.keystroke.key.as_str() {
            "space" => KeyboardButton::Space,
            "enter" => KeyboardButton::Enter,
            _ => {
                *pending = None;
                return;
            }
        };
        *pending = Some(Press {
            target: self,
            button: Some(button),
        });
    }

    fn accepts(self, pending: &mut Option<Press>, event: &ClickEvent, focused: bool) -> bool {
        let pressed = pending.take();
        let button = match event {
            ClickEvent::Mouse(click) if click.up.button == MouseButton::Left => None,
            ClickEvent::Mouse(_) => return false,
            ClickEvent::Keyboard(click) => Some(click.button),
            ClickEvent::Touch(_) => return true,
        };
        focused
            && pressed
                == Some(Press {
                    target: self,
                    button,
                })
    }
}

impl Host {
    pub(super) fn modal_action(
        &self,
        button: Stateful<Div>,
        key: &'static str,
        focus: &FocusHandle,
        cx: &Context<Self>,
        activate: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let target = Target {
            scope: self.file_scope(),
            key,
        };
        let host = cx.weak_entity();
        let destination = focus.clone();
        let keyboard = focus.clone();
        let focus = focus.clone();
        button
            .track_focus(&focus)
            .capture_any_mouse_down(
                cx.listener(move |host, event: &gpui::MouseDownEvent, _, _| {
                    host.modal_press = (event.button == MouseButton::Left
                        && host.file_scope() == target.scope)
                        .then_some(target.pointer());
                }),
            )
            .capture_key_down(cx.listener(move |host, event: &KeyDownEvent, window, _| {
                let active = window.is_window_active()
                    && keyboard.is_focused(window)
                    && host.file_scope() == target.scope;
                target.key_down(&mut host.modal_press, event, active);
            }))
            .on_a11y_action(gpui::accesskit::Action::Focus, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if host.file_scope() == target.scope && !destination.is_focused(window) {
                        host.modal_press = None;
                        window.focus(&destination, cx);
                    }
                });
            })
            .on_click(cx.listener(move |host, event: &ClickEvent, window, cx| {
                if host.file_scope() == target.scope
                    && (!event.is_keyboard() || window.is_window_active())
                    && target.accepts(&mut host.modal_press, event, focus.is_focused(window))
                {
                    activate(host, window, cx);
                }
            }))
    }
}

#[test]
fn modal_release_requires_the_original_focused_action() {
    let cancel = Target {
        scope: FileScope::Panel(1, None),
        key: "cancel",
    };
    let other = Target {
        key: "new",
        ..cancel
    };
    let next = Target {
        scope: FileScope::Panel(2, None),
        ..cancel
    };
    let click = ClickEvent::Mouse(Default::default());
    let mut held = Some(cancel.pointer());
    assert!(!other.accepts(&mut held, &click, true));
    assert!(!next.accepts(&mut Some(cancel.pointer()), &click, true));
    assert!(!cancel.accepts(&mut Some(cancel.pointer()), &click, false));
    assert!(!cancel.accepts(&mut None, &click, true));
    held = Some(cancel.pointer());
    assert!(cancel.accepts(&mut held, &click, true));
    assert!(!cancel.accepts(&mut held, &click, true));
}

#[test]
fn modal_release_cannot_rearm_after_deactivation() {
    let target = Target {
        scope: FileScope::Panel(1, None),
        key: "new",
    };
    let click = |button| {
        ClickEvent::Keyboard(gpui::KeyboardClickEvent {
            button,
            ..Default::default()
        })
    };
    let mut event = KeyDownEvent {
        keystroke: gpui::Keystroke::parse("space").expect("space"),
        is_held: false,
        prefer_character_input: false,
    };
    let mut pending = None;
    let space = click(KeyboardButton::Space);
    target.key_down(&mut pending, &event, false);
    assert!(!target.accepts(&mut pending, &space, true));
    target.key_down(&mut pending, &event, true);
    assert!(pending.is_some());
    // Deactivation retires the press even when logical focus survives.
    pending = None;
    event.is_held = true;
    target.key_down(&mut pending, &event, true);
    assert!(!target.accepts(&mut pending, &space, true));
    event.is_held = false;
    target.key_down(&mut pending, &event, true);
    assert!(!target.accepts(&mut pending, &click(KeyboardButton::Enter), true));
    target.key_down(&mut pending, &event, true);
    event.is_held = true;
    target.key_down(&mut pending, &event, true);
    assert!(target.accepts(&mut pending, &space, true));
    assert!(!target.accepts(&mut pending, &space, true));
}
