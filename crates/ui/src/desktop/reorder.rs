//! Moving the header's tabs by keyboard and pointer. `WindowSessions` owns the
//! order. This names the tabs involved, then keeps focus and reports the result.
use super::{MAX_TAB, TAB_PADDING, TAB_TITLE_SIZE, Tabs};
use crate::{ButtonKind, Host, Palette, island, surfaces};
use gpui::{
    App, Context, Div, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Render, Role, SharedString, Stateful, WeakEntity, Window, canvas, div,
    prelude::*, px,
};
use pell_views::{operations::OpenId, presentation::files::labels as text, window::Shift};

/// One pointer gesture, from the press on a tab to its drop. GPUI keeps its
/// own pending press after a cancellation, so only this may start a drag.
#[derive(Default)]
pub(super) struct Gesture(Option<Held>);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Held {
    epoch: u64,
    id: OpenId,
    dragging: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    Keep,
    /// Abandon the gesture and return focus to the document.
    Cancel,
    /// Let a drop take the gesture first, then cancel what remains.
    Settle,
}

impl Gesture {
    fn press(&mut self, epoch: u64, id: OpenId) {
        self.0 = Some(Held {
            epoch,
            id,
            dragging: false,
        });
    }

    /// Only the original, uninterrupted press may become a drag.
    fn start(&mut self, epoch: u64, id: OpenId) -> bool {
        match &mut self.0 {
            Some(held) if held.epoch == epoch && held.id == id && !held.dragging => {
                held.dragging = true;
                true
            }
            _ => false,
        }
    }

    fn dragging(&self, epoch: u64, id: OpenId) -> bool {
        self.0
            == Some(Held {
                epoch,
                id,
                dragging: true,
            })
    }

    fn release(&mut self, button: MouseButton) -> Next {
        match self.0 {
            None => Next::Keep,
            Some(_) if button != MouseButton::Left => Next::Cancel,
            Some(held) if held.dragging => Next::Settle,
            // An ordinary click. Its button decides what happens.
            Some(_) => {
                self.0 = None;
                Next::Keep
            }
        }
    }

    /// A release outside the window arrives as a move without the left button.
    fn motion(&self, pressed: Option<MouseButton>) -> Next {
        if self.0.is_some() && pressed != Some(MouseButton::Left) {
            Next::Cancel
        } else {
            Next::Keep
        }
    }

    pub(super) fn cancel(&mut self) -> bool {
        self.0.take().is_some()
    }
}

/// The dragged tab by identity.
struct TabDrag {
    id: OpenId,
    title: SharedString,
}

impl TabDrag {
    fn current(&self, host: &WeakEntity<Host>, cx: &App) -> bool {
        host.upgrade().is_some_and(|host| {
            let tabs = &host.read(cx).tabs;
            tabs.gesture.dragging(tabs.epoch, self.id)
        })
    }
}

struct Preview {
    drag: TabDrag,
    host: WeakEntity<Host>,
    p: Palette,
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // GPUI can still carry a gesture that has already been cancelled.
        div().when(self.drag.current(&self.host, cx), |el| {
            el.child(
                island(self.p)
                    .max_w(px(MAX_TAB))
                    .px(px(2. * TAB_PADDING))
                    .text_size(px(TAB_TITLE_SIZE))
                    .child(div().min_w_0().truncate().child(self.drag.title.clone())),
            )
        })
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
    epoch: u64,
    p: Palette,
    cx: &Context<Host>,
) -> Stateful<Div> {
    let host = cx.weak_entity();
    let drag = TabDrag {
        id,
        title: title.to_owned().into(),
    };
    drop_target(tab, id, p, cx)
        .aria_keyshortcuts("Alt+ArrowLeft Alt+ArrowRight")
        .capture_any_mouse_down(cx.listener(move |host, event: &MouseDownEvent, _, _| {
            if event.button == MouseButton::Left && host.tabs_movable() {
                host.tabs.gesture.press(epoch, id);
            }
        }))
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
        .on_drag(drag, move |drag, _, window, cx| {
            let _ = host.update(cx, |host, cx| host.start_drag(epoch, drag.id, window, cx));
            let drag = TabDrag {
                id: drag.id,
                title: drag.title.clone(),
            };
            let host = host.clone();
            cx.new(|_| Preview { drag, host, p })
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
    let host = cx.weak_entity();
    el.drag_over::<TabDrag>(move |style, drag, _, cx| {
        if drag.id != id && drag.current(&host, cx) {
            style.bg(fill)
        } else {
            style
        }
    })
    .on_drop(cx.listener(move |host, drag: &TabDrag, window, cx| {
        host.drop_tab(drag.id, id, window, cx);
    }))
}

/// End a gesture that Escape, another button, a lost release or an empty
/// destination abandons.
pub(super) fn drag_surface(root: Stateful<Div>, cx: &Context<Host>) -> Stateful<Div> {
    // Listen on the window because controls hide releases from the root.
    let host = cx.weak_entity();
    let pointer = canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            let released = host.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase.capture() {
                    let _ = released.update(cx, |host, cx| {
                        let next = host.tabs.gesture.release(event.button);
                        host.advance_drag(next, window, cx);
                    });
                }
            });
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase.capture() {
                    let _ = host.update(cx, |host, cx| {
                        let next = host.tabs.gesture.motion(event.pressed_button);
                        host.advance_drag(next, window, cx);
                    });
                }
            });
        },
    )
    .absolute()
    .size_0();
    root.capture_key_down(cx.listener(|host, event: &KeyDownEvent, window, cx| {
        if event.keystroke.key == "escape" && host.cancel_drag(window, cx) {
            window.prevent_default();
            cx.stop_propagation();
        }
    }))
    .child(pointer)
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

    /// The guarded press is cleared by a key, blur or another button.
    fn start_drag(&mut self, epoch: u64, id: OpenId, window: &mut Window, cx: &mut Context<Self>) {
        let pressed = self.modal_press.take().is_some();
        let current = self.tabs.epoch == epoch && self.tabs_movable() && window.is_window_active();
        if !(pressed && current && self.tabs.gesture.start(epoch, id)) {
            self.cancel_drag(window, cx);
            Self::stop_native_drag(window, cx);
        }
    }

    /// GPUI installs a drag after its start callback returns, even a refused
    /// one. Left alone it would swallow the next click.
    pub(super) fn stop_native_drag(window: &Window, cx: &mut Context<Self>) {
        cx.defer_in(window, |_, window, cx| {
            cx.stop_active_drag(window);
        });
    }

    fn drop_tab(
        &mut self,
        id: OpenId,
        target: OpenId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.gesture.dragging(self.tabs.epoch, id)
            && self.tabs_movable()
            && window.is_window_active()
            && self.sessions.move_tab(id, target)
        {
            self.tab_moved(id, cx);
        }
        self.cancel_drag(window, cx);
    }

    fn advance_drag(&mut self, next: Next, window: &mut Window, cx: &mut Context<Self>) {
        match next {
            Next::Keep => {}
            Next::Cancel => {
                self.cancel_drag(window, cx);
            }
            Next::Settle => cx.defer_in(window, |host, window, cx| {
                host.cancel_drag(window, cx);
            }),
        }
    }

    /// End the gesture, including a press that has not become a drag.
    pub(super) fn end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let ended = self.tabs.gesture.cancel();
        if ended {
            self.modal_press = None;
            cx.stop_active_drag(window);
            cx.notify();
        }
        ended
    }

    /// End the gesture and return the focus its press took from the document.
    pub(crate) fn cancel_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let ended = self.end_drag(window, cx);
        if ended && self.tabs_movable() {
            self.focus_screen(window, cx);
        }
        ended
    }

    fn tab_moved(&mut self, id: OpenId, cx: &mut Context<Self>) {
        self.restart_drafts(cx);
        // Pending presses name a position, which may now hold another tab.
        self.tabs.epoch += 1;
        self.modal_press = None;
        let tabs = self.shell_tabs();
        let moved = tabs
            .iter()
            .position(|face| face.tab.id == id)
            .map(|at| text::moved_tab(&tabs[at].title, at + 1, tabs.len()).into());
        self.tabs.record_move(moved);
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

    #[cfg(windows)]
    pub(crate) fn tab_focused(&self, window: &Window) -> bool {
        self.tabs
            .focus
            .values()
            .any(|focus| focus.is_focused(window))
    }
}

impl Tabs {
    pub(crate) fn record_move(&mut self, moved: Option<SharedString>) {
        #[cfg(target_os = "macos")]
        {
            self.pending_move = moved.as_ref().map(|_| (self.epoch, Default::default()));
        }
        self.moved = moved;
    }

    #[cfg(target_os = "macos")]
    pub(super) fn settle_move(&mut self, live: bool, window: &Window, cx: &Context<Host>) {
        if !live {
            self.record_move(None);
        } else if let Some((_, speech)) = &self.pending_move {
            speech.defer(window, cx);
        }
    }

    /// Keep the status mounted whenever the header is accessible.
    pub(super) fn move_status(&mut self, passive: bool) -> Option<Stateful<Div>> {
        if passive {
            // VoiceOver announces an old live value again when the status remounts.
            if cfg!(target_os = "macos") {
                self.record_move(None);
            }
            return None;
        }
        #[cfg(target_os = "macos")]
        if let Some((epoch, speech)) = &self.pending_move {
            if *epoch != self.epoch {
                self.record_move(None);
            } else if speech.take() {
                self.pending_move = None;
            } else {
                return Some(tab_move_status(None));
            }
        }
        Some(tab_move_status(self.moved.clone()))
    }
}

fn tab_move_status(moved: Option<SharedString>) -> Stateful<Div> {
    div()
        .id("tab-move-status")
        .role(Role::Status)
        .when_some(moved, |el, moved| {
            if cfg!(target_os = "macos") {
                el.aria_value(moved)
            } else {
                el.aria_label(moved)
            }
        })
        .a11y_synthetic_children(|b| polite_move(b.parent_node()))
}

fn polite_move(node: &mut gpui::accesskit::Node) {
    node.set_live(gpui::accesskit::Live::Polite);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_move_status_changes_only_with_the_result() {
        use gpui::{
            Element,
            accesskit::{Live, Node},
        };
        let render = |position: Option<usize>| {
            let moved = position.map(|at| text::moved_tab("Note", at, 3));
            let face = tab_move_status(moved.clone().map(Into::into));
            assert_eq!(face.a11y_role(), Some(Role::Status));
            let mut node = Node::new(Role::Status);
            face.write_a11y_info(&mut node);
            polite_move(&mut node);
            assert_eq!(node.live(), Some(Live::Polite));
            let mac = cfg!(target_os = "macos");
            assert_eq!(node.value(), moved.as_deref().filter(|_| mac));
            assert_eq!(node.label(), moved.as_deref().filter(|_| !mac));
            (Element::id(&face).expect("tab move status"), node)
        };
        let empty = render(None);
        let moved = render(Some(2));
        assert_eq!(empty.0, moved.0);
        assert_eq!(moved, render(Some(2)));
        assert_ne!(moved.1, render(Some(3)).1);
    }

    #[test]
    fn cancelling_a_close_decision_does_not_replay_the_move_on_macos() {
        use gpui::{Element, accesskit::Node};
        let result = text::moved_tab("Note", 2, 3);
        let mut tabs = Tabs {
            moved: Some(result.clone().into()),
            ..Default::default()
        };
        let live = |tabs: &mut Tabs| {
            let face = tabs.move_status(false).expect("live header");
            let mut node = Node::new(Role::Status);
            face.write_a11y_info(&mut node);
            node
        };
        let moved = live(&mut tabs);
        assert_eq!(live(&mut tabs), moved);
        assert!(tabs.move_status(true).is_none());
        let restored = live(&mut tabs);
        if cfg!(target_os = "macos") {
            assert_eq!(moved.value(), Some(result.as_str()));
            assert_eq!(restored.value(), None);
            assert_eq!(restored.label(), None);
        } else {
            assert_eq!(restored, moved);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn delayed_moves_drop_superseded_stale_and_passive_results() {
        use gpui::{Element, accesskit::Node};
        let mut tabs = Tabs::default();
        let queue = |tabs: &mut Tabs, result: &'static str| {
            tabs.epoch += 1;
            tabs.record_move(Some(result.into()));
            let (_, speech) = tabs.pending_move.as_ref().expect("pending move");
            speech.begin().expect("first render")
        };
        let value = |tabs: &mut Tabs| {
            let face = tabs.move_status(false).expect("live header");
            let mut node = Node::new(Role::Status);
            face.write_a11y_info(&mut node);
            node.value().map(str::to_owned)
        };
        let first = queue(&mut tabs, "first");
        assert_eq!(value(&mut tabs), None);
        let second = queue(&mut tabs, "second");
        assert!(!first());
        assert!(second());
        assert_eq!(value(&mut tabs).as_deref(), Some("second"));
        let stale = queue(&mut tabs, "stale");
        tabs.epoch += 1;
        assert_eq!(value(&mut tabs), None);
        assert!(!stale());
        let passive = queue(&mut tabs, "passive");
        assert!(tabs.move_status(true).is_none());
        assert!(!passive());
        assert_eq!(value(&mut tabs), None);
    }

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

    const EPOCH: u64 = 7;
    const LEFT: MouseButton = MouseButton::Left;

    fn pressed() -> (Gesture, OpenId) {
        let id = OpenId::new();
        let mut gesture = Gesture::default();
        gesture.press(EPOCH, id);
        (gesture, id)
    }

    #[test]
    fn a_press_cancelled_before_the_drag_cannot_start_or_drop() {
        // Escape and blur both cancel here while GPUI keeps its pending press.
        let (mut gesture, id) = pressed();
        assert!(gesture.cancel(), "focus returns to the document");
        assert!(!gesture.start(EPOCH, id));
        assert!(!gesture.dragging(EPOCH, id));
        assert_eq!(gesture.release(LEFT), Next::Keep);
        assert!(!gesture.cancel(), "a later Escape belongs to the document");

        // A fresh press works again.
        gesture.press(EPOCH, id);
        assert!(gesture.start(EPOCH, id));
        assert!(gesture.dragging(EPOCH, id));
    }

    #[test]
    fn a_cancelled_drag_cannot_drop_or_resume() {
        let (mut gesture, id) = pressed();
        assert!(gesture.start(EPOCH, id));
        assert!(gesture.cancel());
        assert!(!gesture.dragging(EPOCH, id));
        assert!(!gesture.start(EPOCH, id));
    }

    #[test]
    fn a_drag_keeps_its_original_tab_and_epoch() {
        let (mut gesture, id) = pressed();
        assert!(!gesture.start(EPOCH + 1, id));
        assert!(!gesture.start(EPOCH, OpenId::new()));
        assert!(gesture.start(EPOCH, id));
        assert!(!gesture.dragging(EPOCH + 1, id));
        assert!(!gesture.dragging(EPOCH, OpenId::new()));
        assert!(gesture.dragging(EPOCH, id));
    }

    #[test]
    fn a_wrong_or_lost_button_cancels_and_returns_focus() {
        for drag in [false, true] {
            let (mut gesture, id) = pressed();
            if drag {
                assert!(gesture.start(EPOCH, id));
            }
            assert_eq!(gesture.motion(Some(LEFT)), Next::Keep);
            assert_eq!(gesture.motion(None), Next::Cancel);
            assert_eq!(gesture.motion(Some(MouseButton::Right)), Next::Cancel);
            assert_eq!(gesture.release(MouseButton::Right), Next::Cancel);
            // `Host::cancel_drag` returns focus only if a gesture was held.
            assert!(gesture.cancel());
            assert_eq!(gesture.motion(None), Next::Keep);
            assert_eq!(gesture.release(MouseButton::Right), Next::Keep);
        }
    }

    #[test]
    fn a_click_ends_quietly_and_a_drop_settles_after_its_target() {
        let (mut gesture, id) = pressed();
        assert_eq!(gesture.release(LEFT), Next::Keep);
        assert!(!gesture.cancel());

        gesture.press(EPOCH, id);
        assert!(gesture.start(EPOCH, id));
        assert_eq!(gesture.release(LEFT), Next::Settle);
        assert!(gesture.dragging(EPOCH, id), "the drop still needs it");
        assert!(gesture.cancel());
    }
}
