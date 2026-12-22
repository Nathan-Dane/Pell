//! Moving the header's tabs by keyboard and pointer. `WindowSessions` owns the
//! order. This names the tabs involved, then keeps focus and reports the result.
use super::{MAX_TAB, TAB_PADDING, TAB_TITLE_SIZE, tab_title};
use crate::{ButtonKind, Host, Palette, island, surfaces};
use gpui::{
    Context, Div, FocusHandle, KeyDownEvent, Keystroke, MouseButton, MouseUpEvent, Render, Role,
    SharedString, Stateful, Window, div, prelude::*, px,
};
use pell_views::{operations::OpenId, presentation::files::labels as text, window::Shift};

/// The dragged tab by identity. Tabs can open, close or move before the drop.
struct TabDrag {
    id: OpenId,
    title: SharedString,
}

struct Preview {
    title: SharedString,
    p: Palette,
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        island(self.p)
            .max_w(px(MAX_TAB))
            .px(px(2. * TAB_PADDING))
            .text_size(px(TAB_TITLE_SIZE))
            .child(div().min_w_0().truncate().child(self.title.clone()))
    }
}

fn shift(stroke: &Keystroke) -> Option<Shift> {
    let m = stroke.modifiers;
    if !m.alt || m.control || m.platform || m.shift || m.function {
        return None;
    }
    match stroke.key.as_str() {
        "left" => Some(Shift::Earlier),
        "right" => Some(Shift::Later),
        _ => None,
    }
}

/// Let a live tab move with Alt and an arrow key, or by dragging.
pub(super) fn movable(
    tab: Stateful<Div>,
    id: OpenId,
    title: &str,
    p: Palette,
    cx: &Context<Host>,
) -> Stateful<Div> {
    let drag = TabDrag {
        id,
        title: title.to_owned().into(),
    };
    drop_target(tab, id, p, cx)
        .aria_keyshortcuts("Alt+ArrowLeft Alt+ArrowRight")
        .on_key_down(cx.listener(move |host, event: &KeyDownEvent, window, cx| {
            let Some(shift) = shift(&event.keystroke) else {
                return;
            };
            window.prevent_default();
            cx.stop_propagation();
            if !event.is_held {
                host.shift_tab(id, shift, cx);
            }
        }))
        .on_drag(drag, move |drag, _, _, cx| {
            let title = drag.title.clone();
            cx.new(|_| Preview { title, p })
        })
}

/// Accept another tab into this tab's place.
pub(super) fn drop_target(
    el: Stateful<Div>,
    id: OpenId,
    p: Palette,
    cx: &Context<Host>,
) -> Stateful<Div> {
    let fill = surfaces::color(p.theme.control(ButtonKind::Quiet).hover);
    // GPUI drops on the release of any button. Only the left one started this.
    el.capture_any_mouse_up(cx.listener(|_, event: &MouseUpEvent, window, cx| {
        if event.button != MouseButton::Left {
            cx.stop_active_drag(window);
        }
    }))
    .drag_over::<TabDrag>(
        move |style, drag, _, _| {
            if drag.id == id { style } else { style.bg(fill) }
        },
    )
    .on_drop(cx.listener(move |host, drag: &TabDrag, window, cx| {
        host.drop_tab(drag.id, id, window, cx);
    }))
}

/// End a drag that Escape, a lost release or an empty destination abandons.
pub(super) fn drag_surface(root: Stateful<Div>, cx: &Context<Host>) -> Stateful<Div> {
    root.capture_key_down(cx.listener(|host, event: &KeyDownEvent, window, cx| {
        if event.keystroke.key == "escape" && cx.stop_active_drag(window) {
            window.prevent_default();
            cx.stop_propagation();
            host.leave_drag(window, cx);
        }
    }))
    .on_drag_move(
        cx.listener(|_, event: &gpui::DragMoveEvent<TabDrag>, window, cx| {
            // A release outside the window arrives as a move without a button.
            if event.event.pressed_button != Some(MouseButton::Left) {
                cx.stop_active_drag(window);
            }
        }),
    )
    .on_drop(cx.listener(|host, _: &TabDrag, window, cx| host.leave_drag(window, cx)))
}

impl Host {
    fn tabs_movable(&self) -> bool {
        self.panel.is_none() && self.desktop_current(self.tabs.epoch)
    }

    fn shift_tab(&mut self, id: OpenId, shift: Shift, cx: &mut Context<Self>) {
        if self.tabs_movable() && self.sessions.shift_tab(id, shift) {
            self.tab_navigation = true;
            self.tab_moved(id, cx);
        }
    }

    fn drop_tab(
        &mut self,
        id: OpenId,
        target: OpenId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs_movable() && self.sessions.move_tab(id, target) {
            self.tab_moved(id, cx);
        }
        self.leave_drag(window, cx);
    }

    /// The press that began the drag took focus from the document.
    fn leave_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs_movable() {
            self.focus_screen(window, cx);
        }
    }

    fn tab_moved(&mut self, id: OpenId, cx: &mut Context<Self>) {
        // Pending presses name a position, which may now hold another tab.
        self.tabs.epoch += 1;
        self.modal_press = None;
        let tabs = self.shell_tabs();
        self.tabs.moved = tabs
            .iter()
            .position(|tab| tab.id == id)
            .map(|at| text::moved_tab(&tab_title(&tabs[at]), at + 1, tabs.len()).into());
        cx.notify();
    }

    /// Keep one focus target per open tab, wherever the tab moves.
    pub(super) fn sync_tab_focus(&mut self, cx: &Context<Self>) {
        let mut previous = std::mem::take(&mut self.tabs.focus);
        self.tabs.focus = self
            .sessions
            .items()
            .map(|(id, _)| {
                let focus = previous
                    .remove(&id)
                    .unwrap_or_else(|| cx.focus_handle().tab_stop(true));
                (id, focus)
            })
            .collect();
    }

    pub(crate) fn tab_focused(&self, window: &Window) -> bool {
        self.tabs
            .focus
            .values()
            .any(|focus| focus.is_focused(window))
    }

    /// A focused tab can move or shrink out of view. The overflow control
    /// still lists it, so focus continues there.
    pub(crate) fn hidden_tab_focus(&self, window: &Window) -> Option<FocusHandle> {
        self.tabs.header.as_ref()?.overflow?;
        self.tab_focused(window)
            .then(|| self.buttons.get(&("desktop", super::OVERFLOW)).cloned())?
    }

    /// Mounted before the first move so that screen readers hear each change.
    pub(super) fn move_status(&self) -> Stateful<Div> {
        div()
            .id("tab-move-status")
            .role(Role::Status)
            .when_some(self.tabs.moved.clone(), |el, moved| el.aria_label(moved))
            .a11y_synthetic_children(|b| b.parent_node().set_live(gpui::accesskit::Live::Polite))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_alt_with_a_horizontal_arrow_moves_a_tab() {
        let parse = |key| shift(&Keystroke::parse(key).expect("key"));
        assert_eq!(parse("alt-left"), Some(Shift::Earlier));
        assert_eq!(parse("alt-right"), Some(Shift::Later));
        for key in [
            "left",
            "alt-up",
            "alt-shift-left",
            "ctrl-alt-left",
            "cmd-alt-right",
            "fn-alt-right",
        ] {
            assert_eq!(parse(key), None, "{key}");
        }
    }
}
