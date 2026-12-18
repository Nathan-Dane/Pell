//! Protect modal actions across redraws and focus changes.
use super::Host;
use gpui::{ClickEvent, Context, Div, FocusHandle, MouseButton, Stateful, Window, prelude::*};
use pell_views::operations::FileScope;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Target {
    scope: FileScope,
    key: &'static str,
}

impl Target {
    fn accepts(self, pending: &mut Option<Self>, event: &ClickEvent, focused: bool) -> bool {
        let pressed = pending.take();
        match event {
            ClickEvent::Mouse(click) => {
                focused && click.up.button == MouseButton::Left && pressed == Some(self)
            }
            ClickEvent::Keyboard(_) => focused,
            ClickEvent::Touch(_) => true,
        }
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
        let focus = focus.clone();
        button
            .track_focus(&focus)
            .capture_any_mouse_down(
                cx.listener(move |host, event: &gpui::MouseDownEvent, _, _| {
                    host.modal_press = (event.button == MouseButton::Left
                        && host.file_scope() == target.scope)
                        .then_some(target);
                }),
            )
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
    let mut held = Some(cancel);
    assert!(!other.accepts(&mut held, &click, true));
    assert!(!next.accepts(&mut Some(cancel), &click, true));
    assert!(!cancel.accepts(&mut Some(cancel), &click, false));
    assert!(!cancel.accepts(&mut None, &click, true));
    held = Some(cancel);
    assert!(cancel.accepts(&mut held, &click, true));
    assert!(!cancel.accepts(&mut held, &click, true));
}
