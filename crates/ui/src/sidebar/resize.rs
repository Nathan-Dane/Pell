//! Resizing the Files sidebar by pointer, keyboard and assistive technology, as
//! a dock or a sheet. Each step is measured from the visible edge and saved,
//! even where the window cannot show it. Nothing else changes the saved width.
use super::{Mode, SPLITTER, Sidebar, control_id};
use crate::{Host, Palette, controls, surfaces};
use gpui::{
    Context, Div, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Role, Size, Stateful, Window,
    accesskit::{Action, Orientation},
    canvas, div, fill,
    prelude::*,
    px,
};
use pell_design::placement::{
    browser::{self, DEFAULT_WIDTH, Limits, Placement, RESIZE_STEP},
    panels::MIN_WIDTH,
};
use pell_views::presentation::files::labels as text;

const GROUP: &str = "files-splitter";
/// The line under a pointer. Keyboard focus paints it at full strength.
const HOVER_OPACITY: f32 = 0.65;

/// A click can wander this far. Anything further is a drag.
const CLICK_SLOP: f32 = 2.;

/// A pointer held on the edge, with the window it was measured in.
pub(super) struct Drag {
    /// Where the press began, and the width visible then.
    from: Point<Pixels>,
    width: f32,
    /// The last position seen. Some platforms repeat it without any movement.
    at: Point<Pixels>,
    /// It went too far to end as a click, even if it came back.
    dragged: bool,
    /// The press follows a completed click on this edge.
    second: bool,
    click: Click,
}

impl Drag {
    fn follow(&mut self, at: Point<Pixels>) {
        let far = |moved: Pixels| f32::from(moved).abs() > CLICK_SLOP;
        self.dragged |= far(at.x - self.from.x) || far(at.y - self.from.y);
        self.at = at;
    }
}

/// A press on the edge. The system counts clicks by time and distance, so its
/// count alone can include one on the control beside the edge.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Click {
    count: usize,
    viewport: Size<Pixels>,
    scale: f32,
}

impl Click {
    fn follows(self, first: Self) -> bool {
        self.count == first.count + 1 && self.same_window(first.viewport, first.scale)
    }

    fn same_window(self, viewport: Size<Pixels>, scale: f32) -> bool {
        self.viewport == viewport && self.scale == scale
    }
}

#[derive(Clone, Copy)]
enum Change {
    By(f32),
    To(f32),
    Reset,
}

impl Change {
    fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "left" => Self::By(-RESIZE_STEP),
            "right" => Self::By(RESIZE_STEP),
            "home" => Self::To(MIN_WIDTH),
            "end" => Self::To(f32::MAX),
            "enter" => Self::Reset,
            _ => return None,
        })
    }
}

impl Sidebar {
    /// The visible width and the widest this window can show. The full sidebar
    /// has no edge to move, so it never changes the saved width.
    pub(super) fn limits(&self, client: f32) -> Option<Limits> {
        matches!(self.mode(), Mode::Dock | Mode::Sheet).then(|| browser::limits(client, self.width))
    }

    pub(super) fn resizing(&self) -> bool {
        self.drag.is_some()
    }

    /// Begin a drag. It can still end as a click, or as the second of two.
    fn press_edge(
        &mut self,
        at: Point<Pixels>,
        count: usize,
        viewport: Size<Pixels>,
        scale: f32,
    ) -> bool {
        let click = Click {
            count,
            viewport,
            scale,
        };
        let first = self.clicked.take();
        self.drag = self.limits(viewport.width.into()).map(|limits| Drag {
            from: at,
            width: limits.width,
            at,
            dragged: false,
            second: first.is_some_and(|first| click.follows(first)),
            click,
        });
        self.resizing()
    }

    /// Finish a drag. The second of two uninterrupted clicks on the edge
    /// restores the default width. Return whether a drag was in progress.
    fn release_edge(
        &mut self,
        at: Point<Pixels>,
        on_edge: bool,
        viewport: Size<Pixels>,
        scale: f32,
    ) -> bool {
        self.clicked = None;
        let Some(mut drag) = self.drag.take() else {
            return false;
        };
        drag.follow(at);
        if !drag.dragged && on_edge && drag.click.same_window(viewport, scale) {
            if drag.second {
                self.save_width(DEFAULT_WIDTH);
            } else {
                self.clicked = Some(drag.click);
            }
        }
        true
    }

    /// Follow the pointer. Return whether the saved width changed. Any real
    /// movement saves, so moving along the edge keeps the width on screen.
    fn drag_to(&mut self, at: Point<Pixels>) -> bool {
        let Some(drag) = &mut self.drag else {
            return false;
        };
        if drag.at == at {
            return false;
        }
        drag.follow(at);
        let requested = drag.width + f32::from(at.x - drag.from.x);
        self.save_width(requested)
    }

    fn save_width(&mut self, requested: f32) -> bool {
        let Some(width) = browser::resize(self.width, requested) else {
            return false;
        };
        self.width = width;
        true
    }

    /// Stop following the pointer and keep the last width. This also forgets a
    /// first click, so the next press starts over.
    pub(super) fn end_drag(&mut self) -> bool {
        self.clicked = None;
        self.drag.take().is_some()
    }

    /// End a drag, or forget a click, measured in a window that has since changed.
    pub(super) fn check_drag(&mut self, viewport: Size<Pixels>, scale: f32) -> bool {
        let press = self.drag.as_ref().map(|drag| drag.click).or(self.clicked);
        let stale = press.is_some_and(|press| !press.same_window(viewport, scale));
        stale && self.end_drag()
    }

    fn resize(&mut self, change: Change, client: f32) -> bool {
        self.end_drag();
        let Some(limits) = self.limits(client) else {
            return false;
        };
        self.save_width(match change {
            Change::By(delta) => limits.width + delta,
            Change::To(width) => width,
            Change::Reset => DEFAULT_WIDTH,
        })
    }
}

/// Back to front. The shield stays until the next frame, so a press that comes
/// sooner after a release must still find the edge in front of it.
fn edge_layers<T>(shield: Option<T>, edge: Option<T>) -> impl Iterator<Item = T> {
    shield.into_iter().chain(edge)
}

impl Host {
    pub(super) fn splitter_focused(&self, window: &Window) -> bool {
        self.buttons
            .get(&control_id(SPLITTER))
            .is_some_and(|focus| focus.is_focused(window))
    }

    pub(crate) fn end_sidebar_drag(&mut self, cx: &mut Context<Self>) -> bool {
        let ended = self.sidebar.end_drag();
        if ended {
            cx.notify();
        }
        ended
    }

    fn on_sidebar_edge(&self, at: Point<Pixels>, window: &Window) -> bool {
        let Some(edge) = self.sidebar_place(window).splitter else {
            return false;
        };
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        (edge.left..edge.right()).contains(&x) && (edge.top..edge.bottom()).contains(&y)
    }

    fn release_sidebar_edge(
        &mut self,
        event: &MouseUpEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let left = event.button == MouseButton::Left;
        if !left || !window.is_window_active() || !self.sidebar_ready() {
            self.end_sidebar_drag(cx);
            return;
        }
        let on_edge = self.on_sidebar_edge(event.position, window);
        let (viewport, scale) = (window.viewport_size(), window.scale_factor());
        if self
            .sidebar
            .release_edge(event.position, on_edge, viewport, scale)
        {
            cx.notify();
        }
    }

    /// Escape ends a drag before it can clear the filter or close a sheet.
    pub(super) fn escape_sidebar_drag(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ended = event.keystroke.key == "escape" && self.end_sidebar_drag(cx);
        if ended {
            window.prevent_default();
            cx.stop_propagation();
        }
        ended
    }

    fn resize_sidebar(&mut self, change: Change, window: &Window, cx: &mut Context<Self>) {
        self.end_sidebar_drag(cx);
        let cued = std::mem::replace(&mut self.tab_navigation, true);
        let client = window.viewport_size().width.into();
        if self.sidebar.resize(change, client) || !cued {
            cx.notify();
        }
    }

    /// Handle a resize key on the focused splitter. Other keys move through the
    /// sidebar as they do from its buttons.
    pub(super) fn splitter_key(
        &mut self,
        event: &KeyDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.keystroke.modifiers.modified() || !self.splitter_focused(window) {
            return false;
        }
        let Some(change) = Change::from_key(&event.keystroke.key) else {
            return false;
        };
        // A held Enter may have begun on another control.
        if !(event.is_held && matches!(change, Change::Reset)) {
            self.resize_sidebar(change, window, cx);
        }
        true
    }

    /// The strip centered on the panel's edge. A pointer press leaves focus
    /// where it was. The platform may finish a composition before the press
    /// arrives. The drag leaves that text, or a mark that survives, alone.
    /// The caller adds the sidebar's keys unless an ancestor has them.
    pub(super) fn sidebar_splitter(
        &mut self,
        place: &Placement,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let limits = self.sidebar.limits(window.viewport_size().width.into())?;
        let epoch = self.sidebar.epoch();
        let focus = self.button_focus(control_id(SPLITTER), cx).clone();
        let destination = focus.clone();
        let host = cx.weak_entity();
        let area = place.splitter?;
        let strip = div()
            .id("files-splitter")
            .group(GROUP)
            .absolute()
            .left(px(area.left))
            .top(px(area.top))
            .w(px(area.width))
            .h(px(area.height))
            .occlude()
            .cursor_col_resize()
            .track_focus(&focus)
            .role(Role::Splitter)
            .aria_orientation(Orientation::Vertical)
            .aria_label(text::FILES_WIDTH)
            .aria_keyshortcuts("ArrowLeft ArrowRight Home End Enter")
            .aria_numeric_value(f64::from(limits.width))
            .aria_min_numeric_value(f64::from(MIN_WIDTH))
            .aria_max_numeric_value(f64::from(limits.max))
            .aria_numeric_value_step(f64::from(RESIZE_STEP));
        let strip = controls::pointer_focus(strip, cx)
            .capture_any_mouse_down(
                cx.listener(move |host, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    if event.button == MouseButton::Left
                        && window.is_window_active()
                        && host.sidebar_current(epoch)
                    {
                        host.modal_press = None;
                        let viewport = window.viewport_size();
                        let scale = window.scale_factor();
                        let (at, count) = (event.position, event.click_count);
                        if host.sidebar.press_edge(at, count, viewport, scale) {
                            cx.notify();
                        }
                    }
                }),
            )
            .on_a11y_action(Action::Focus, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if host.sidebar_current(epoch) {
                        host.tab_navigation = true;
                        window.focus(&destination, cx);
                        cx.notify();
                    }
                });
            });
        let strip = [
            (Action::Decrement, -RESIZE_STEP),
            (Action::Increment, RESIZE_STEP),
        ]
        .into_iter()
        .fold(strip, |strip, (action, delta)| {
            let host = cx.weak_entity();
            strip.on_a11y_action(action, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if host.sidebar_current(epoch) {
                        host.resize_sidebar(Change::By(delta), window, cx);
                    }
                });
            })
        });
        // One line down the middle of the strip, on the panel's edge.
        let stroke = p.theme.focus_ring().stroke;
        let inset = (area.width - stroke.width) / 2.;
        let hover = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(inset))
            .w(px(stroke.width))
            .bg(surfaces::color(stroke.color))
            // The pointer can run ahead of the edge during a drag.
            .opacity(if self.sidebar.resizing() {
                HOVER_OPACITY
            } else {
                0.
            })
            .group_hover(GROUP, |line| line.opacity(HOVER_OPACITY));
        let strip = strip.child(hover).when(self.tab_navigation, |el| {
            el.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        if focus.is_focused(window) {
                            window.paint_quad(fill(bounds, surfaces::color(stroke.color)));
                        }
                    },
                )
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(inset))
                .w(px(stroke.width)),
            )
        });
        Some(strip)
    }

    /// Follow a drag anywhere in the window until a release, Escape or another
    /// button ends it.
    pub(super) fn track_sidebar_drag(
        &self,
        root: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        // Listen on the window because controls hide the pointer from the root,
        // and in every frame so a quick release still ends the drag.
        let host = cx.weak_entity();
        let pointer = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let moved = host.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase.capture() {
                        let _ = moved.update(cx, |host, cx| {
                            host.drag_sidebar(event, window, cx);
                        });
                    }
                });
                let pressed = host.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase.capture() {
                        let _ = pressed.update(cx, |host, cx| {
                            if event.button != MouseButton::Left {
                                host.end_sidebar_drag(cx);
                            } else if !host.on_sidebar_edge(event.position, window) {
                                // Leave a drag alone, in case the edge's own
                                // listener has already seen this press.
                                host.sidebar.clicked = None;
                            }
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase.capture() {
                        let _ = host.update(cx, |host, cx| {
                            host.release_sidebar_edge(event, window, cx);
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0();
        root.capture_key_down(cx.listener(|host, event: &KeyDownEvent, window, cx| {
            host.escape_sidebar_drag(event, window, cx);
        }))
        .child(pointer)
    }

    /// The edge as the front of the sidebar. During a drag a shield behind it
    /// keeps the resize cursor and stops other controls from reacting when the
    /// pointer runs ahead. Only an open menu, which ends any drag, takes input
    /// in front of these.
    pub(super) fn sidebar_edge(
        &self,
        splitter: Option<Stateful<Div>>,
    ) -> impl Iterator<Item = Stateful<Div>> + use<> {
        let shield = self.sidebar.resizing().then(|| {
            div()
                .id("files-resize-shield")
                .absolute()
                .inset_0()
                .occlude()
                .cursor_col_resize()
        });
        edge_layers(shield, splitter)
    }

    fn drag_sidebar(&mut self, event: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        if !self.sidebar.resizing() {
            return;
        }
        // A release outside the window arrives as a move without the button.
        let held = event.pressed_button == Some(MouseButton::Left);
        if !held || !window.is_window_active() || !self.sidebar_ready() {
            self.end_sidebar_drag(cx);
            return;
        }
        let stale = self
            .sidebar
            .check_drag(window.viewport_size(), window.scale_factor());
        if stale || self.sidebar.drag_to(event.position) {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};
    use pell_design::placement::{browser::PANEL_PADDING, panels::MAX_WIDTH};
    use pell_views::presentation::{Presenter, SourceChange, SourceCommand, SourceInput};

    fn window(width: f32) -> Size<Pixels> {
        size(px(width), px(720.))
    }

    /// Files open in the form this window has room for.
    fn open(client: f32, saved: f32) -> Sidebar {
        let mut sidebar = Sidebar {
            width: saved,
            ..Sidebar::default()
        };
        let docked = sidebar.place(window(client), px(0.)).docked;
        sidebar.settle(docked, false);
        sidebar.show();
        sidebar
    }

    fn at(x: f32) -> Point<Pixels> {
        point(px(x), px(200.))
    }

    fn drag(client: f32, saved: f32) -> Sidebar {
        let mut sidebar = open(client, saved);
        assert!(sidebar.press_edge(at(300.), 1, window(client), 1.));
        sidebar
    }

    fn visible(sidebar: &Sidebar, client: f32) -> Option<f32> {
        sidebar.limits(client).map(|limits| limits.width)
    }

    #[test]
    fn the_edge_stays_clear_of_the_scroll_bar_in_both_forms() {
        use crate::viewport;
        use gpui::Bounds;
        for client in [430., 735., 1080.] {
            for saved in [MIN_WIDTH, DEFAULT_WIDTH, MAX_WIDTH] {
                let sidebar = open(client, saved);
                let place = sidebar.place(window(client), px(0.));
                let (panel, edge) = (place.panel, place.splitter.expect("edge"));
                let list = Bounds::from_corners(
                    point(px(panel.left + PANEL_PADDING), px(100.)),
                    point(px(panel.right() - PANEL_PADDING), px(400.)),
                );
                let bar = viewport::list_track(list);
                assert!(bar.right() < px(edge.left));
                // The fitted width includes the saved offset. The target follows the panel.
                let fitted = visible(&sidebar, client).expect("fitted width");
                assert_eq!(panel.width, fitted - browser::SAVED_WIDTH_OFFSET);
                assert_eq!(panel.left, pell_design::placement::header(client).edge);
                assert_eq!(edge.left + edge.width / 2., panel.right());
            }
        }
    }

    #[test]
    fn a_press_without_movement_keeps_a_wider_saved_width() {
        // The dock shows 330 of the saved 420, and the sheet 365.
        for (client, shown) in [(735., 330.), (430., 365.)] {
            let mut sidebar = drag(client, MAX_WIDTH);
            assert_eq!(visible(&sidebar, client), Some(shown));
            // Some platforms report the press position again as a move.
            assert!(!sidebar.drag_to(at(300.)));
            assert!(sidebar.end_drag());
            assert_eq!(sidebar.width, MAX_WIDTH);
        }
    }

    #[test]
    fn a_drag_starts_at_the_visible_edge_and_saves_what_it_asks_for() {
        for (client, shown) in [(735., 330.), (430., 365.)] {
            let mut sidebar = drag(client, MAX_WIDTH);
            // Moving along the edge asks for the width on screen.
            assert!(sidebar.drag_to(point(px(300.), px(240.))));
            assert_eq!(sidebar.width, shown);
            // The edge cannot follow, but a wider window will show this.
            assert!(sidebar.drag_to(at(312.)));
            assert_eq!(sidebar.width, shown + 12.);
            assert_eq!(visible(&sidebar, client), Some(shown));
            assert_eq!(visible(&sidebar, 1080.), Some(shown + 12.));
            assert!(sidebar.drag_to(at(280.)));
            assert_eq!(visible(&sidebar, client), Some(shown - 20.));
            assert!(sidebar.drag_to(at(0.)));
            assert!(!sidebar.drag_to(at(-40.)), "already at the minimum");
            assert_eq!(sidebar.width, MIN_WIDTH);
        }
    }

    #[test]
    fn the_full_sidebar_has_no_edge_and_keeps_the_saved_width() {
        for client in [430., 735., 1080.] {
            for saved in [MIN_WIDTH, 300., MAX_WIDTH] {
                // Going full ends a drag that is still held.
                let mut sidebar = drag(client, saved);
                sidebar.toggle_full();
                assert_eq!(sidebar.mode(), Mode::Full);
                assert!(!sidebar.resizing());
                assert_eq!(sidebar.place(window(client), px(0.)).splitter, None);
                assert!(sidebar.limits(client).is_none());
                assert!(!sidebar.drag_to(at(250.)));
                assert!(!sidebar.press_edge(at(300.), 1, window(client), 1.));
                for change in [Change::By(RESIZE_STEP), Change::To(0.), Change::Reset] {
                    assert!(!sidebar.resize(change, client));
                }
                sidebar.toggle_full();
                assert_eq!(sidebar.width, saved);
                let usual = open(client, saved);
                assert_eq!(visible(&sidebar, client), visible(&usual, client));
            }
        }
    }

    /// Press and release the edge in one place, as the system counts it.
    fn click(sidebar: &mut Sidebar, client: f32, count: usize) {
        let edge = at(300.);
        assert!(sidebar.press_edge(edge, count, window(client), 1.));
        assert!(sidebar.release_edge(edge, true, window(client), 1.));
    }

    #[test]
    fn a_double_click_restores_the_default_on_its_second_release() {
        for client in [430., 735., 1080.] {
            let mut sidebar = open(client, MAX_WIDTH);
            click(&mut sidebar, client, 1);
            assert_eq!(sidebar.width, MAX_WIDTH);
            assert!(sidebar.press_edge(at(300.), 2, window(client), 1.));
            assert_eq!(sidebar.width, MAX_WIDTH, "the press alone does nothing");
            assert!(sidebar.release_edge(at(300.), true, window(client), 1.));
            assert_eq!(sidebar.width, DEFAULT_WIDTH);
            assert!(!sidebar.resizing());
            // The third click starts over.
            sidebar.width = MAX_WIDTH;
            click(&mut sidebar, client, 3);
            assert_eq!(sidebar.width, MAX_WIDTH);
        }
        let mut hidden = Sidebar::default();
        assert!(!hidden.press_edge(at(300.), 1, window(1080.), 1.));
        assert!(!hidden.release_edge(at(300.), true, window(1080.), 1.));
    }

    /// What a press reaches in the frame painted during a drag. Both layers
    /// block input, so the front one under the pointer takes it.
    fn reached(sidebar: &Sidebar, client: f32, at: Point<Pixels>) -> Option<&'static str> {
        use gpui::Bounds;
        let place = sidebar.place(window(client), px(0.));
        let edge = place.splitter.expect("edge");
        let edge = Bounds::new(
            point(px(edge.left), px(edge.top)),
            size(px(edge.width), px(edge.height)),
        );
        let shield = Bounds::new(point(px(0.), px(0.)), window(client));
        edge_layers(Some(("shield", shield)), Some(("edge", edge)))
            .filter(|(_, bounds)| bounds.contains(&at))
            .last()
            .map(|(name, _)| name)
    }

    #[test]
    fn a_second_press_before_the_next_frame_still_reaches_the_edge() {
        // The sheet and the dock.
        for (client, shown) in [(430., 365.), (735., 330.), (1080., MAX_WIDTH)] {
            for drags in [false, true] {
                let mut sidebar = open(client, MAX_WIDTH);
                let view = window(client);
                assert_eq!(visible(&sidebar, client), Some(shown));
                let edge = sidebar.place(view, px(0.)).panel.right();
                assert!(sidebar.press_edge(at(edge), 1, view, 1.));
                // This frame has the shield. No other is painted below.
                assert_eq!(reached(&sidebar, client, at(edge)), Some("edge"));
                assert_eq!(reached(&sidebar, client, at(edge - 60.)), Some("shield"));
                assert!(sidebar.release_edge(at(edge), true, view, 1.));
                assert!(sidebar.press_edge(at(edge), 2, view, 1.));
                let end = if drags { edge - 30. } else { edge };
                assert_eq!(sidebar.drag_to(at(end)), drags);
                assert!(sidebar.release_edge(at(end), true, view, 1.));
                let width = if drags { shown - 30. } else { DEFAULT_WIDTH };
                assert_eq!(sidebar.width, width);
            }
        }
    }

    #[test]
    fn a_click_beside_the_edge_is_not_the_first_of_two() {
        for (client, shown) in [(735., 330.), (430., 365.)] {
            // The system already counted a click on the padding.
            let mut sidebar = open(client, MAX_WIDTH);
            assert!(sidebar.press_edge(at(shown - 3.), 2, window(client), 1.));
            assert_eq!(sidebar.width, MAX_WIDTH);
            assert!(sidebar.drag_to(at(shown - 33.)));
            assert_eq!(sidebar.width, shown - 30.);
            assert!(sidebar.release_edge(at(shown - 33.), true, window(client), 1.));
            assert_eq!(sidebar.width, shown - 30.);

            // Without a drag it is a first click, and the next one completes it.
            let mut sidebar = open(client, MAX_WIDTH);
            click(&mut sidebar, client, 2);
            assert_eq!(sidebar.width, MAX_WIDTH);
            click(&mut sidebar, client, 3);
            assert_eq!(sidebar.width, DEFAULT_WIDTH);
        }
    }

    #[test]
    fn a_small_wobble_is_still_a_click_but_a_drag_is_not() {
        for client in [430., 1080.] {
            let double = |x: f32| {
                let mut sidebar = open(client, 300.);
                click(&mut sidebar, client, 1);
                assert!(sidebar.press_edge(at(300.), 2, window(client), 1.));
                assert!(sidebar.drag_to(at(x)));
                // Coming back does not turn a drag into a click.
                assert!(sidebar.drag_to(at(301.)));
                assert!(sidebar.release_edge(at(301.), true, window(client), 1.));
                sidebar.width
            };
            assert_eq!(double(302.), DEFAULT_WIDTH);
            assert_eq!(double(303.), 301.);

            // A drag is not a first click either.
            let mut sidebar = drag(client, 300.);
            assert!(sidebar.drag_to(at(310.)));
            assert!(sidebar.release_edge(at(310.), true, window(client), 1.));
            click(&mut sidebar, client, 2);
            assert_eq!(sidebar.width, 310.);
        }
    }

    #[test]
    fn an_interrupted_click_never_completes_a_double_click() {
        // Escape, another button or target, a lost button and lost activation
        // all end the press or forget the click.
        let interruptions: [fn(&mut Sidebar, f32); 5] = [
            |sidebar, _| {
                sidebar.end_drag();
            },
            |sidebar, client| {
                assert!(sidebar.check_drag(window(client + 1.), 1.) || !sidebar.resizing());
            },
            |sidebar, client| {
                assert!(sidebar.check_drag(window(client), 1.5) || !sidebar.resizing());
            },
            |sidebar, client| {
                sidebar.resize(Change::To(MAX_WIDTH), client);
            },
            |sidebar, _| {
                sidebar.close();
                sidebar.show();
            },
        ];
        for client in [430., 1080.] {
            for interrupt in interruptions {
                // Between the clicks.
                let mut sidebar = open(client, MAX_WIDTH);
                click(&mut sidebar, client, 1);
                interrupt(&mut sidebar, client);
                click(&mut sidebar, client, 2);
                assert_eq!(sidebar.width, MAX_WIDTH);

                // During the second one.
                let mut sidebar = open(client, MAX_WIDTH);
                click(&mut sidebar, client, 1);
                assert!(sidebar.press_edge(at(300.), 2, window(client), 1.));
                interrupt(&mut sidebar, client);
                assert!(!sidebar.release_edge(at(300.), true, window(client), 1.));
                assert_eq!(sidebar.width, MAX_WIDTH);
            }
        }
    }

    #[test]
    fn a_second_click_needs_the_same_edge_window_and_sequence() {
        let client = 1080.;
        for (count, on_edge, viewport, scale) in [
            (1, true, window(client), 1.),
            (3, true, window(client), 1.),
            (2, false, window(client), 1.),
            (2, true, window(1079.), 1.),
            (2, true, window(client), 1.5),
        ] {
            let mut sidebar = open(client, MAX_WIDTH);
            click(&mut sidebar, client, 1);
            assert!(sidebar.press_edge(at(300.), count, viewport, scale));
            assert!(sidebar.release_edge(at(300.), on_edge, viewport, scale));
            assert_eq!(sidebar.width, MAX_WIDTH);
        }
        // Nor does a first click released somewhere else count.
        let mut sidebar = drag(client, MAX_WIDTH);
        assert!(sidebar.release_edge(at(300.), false, window(client), 1.));
        click(&mut sidebar, client, 2);
        assert_eq!(sidebar.width, MAX_WIDTH);
    }

    #[test]
    fn an_ended_drag_keeps_its_last_width_and_ignores_later_moves() {
        let mut sidebar = drag(1080., DEFAULT_WIDTH);
        assert!(sidebar.drag_to(at(340.)));
        assert!(sidebar.end_drag());
        assert!(!sidebar.drag_to(at(400.)));
        assert!(
            !sidebar.end_drag(),
            "a later Escape belongs to the document"
        );
        assert_eq!(sidebar.width, DEFAULT_WIDTH + 40.);
    }

    #[test]
    fn a_changed_window_scale_or_form_ends_the_drag() {
        let resized = Size {
            height: px(500.),
            ..window(1080.)
        };
        for (viewport, scale) in [(window(1079.), 1.), (resized, 1.), (window(1080.), 1.5)] {
            let mut sidebar = drag(1080., DEFAULT_WIDTH);
            assert!(!sidebar.check_drag(window(1080.), 1.));
            assert!(sidebar.check_drag(viewport, scale));
            assert!(!sidebar.drag_to(at(400.)));
            assert_eq!(sidebar.width, DEFAULT_WIDTH);
        }
        let forms: [fn(&mut Sidebar); 3] = [
            |sidebar| sidebar.close(),
            |sidebar| assert!(sidebar.settle(false, false)),
            |sidebar| assert!(sidebar.settle(false, true)),
        ];
        for change in forms {
            let mut sidebar = drag(1080., DEFAULT_WIDTH);
            change(&mut sidebar);
            assert!(!sidebar.resizing());
            assert!(!sidebar.drag_to(at(400.)));
            assert_eq!(sidebar.width, DEFAULT_WIDTH);
            // Only a hidden sidebar has no edge to press or move.
            let hidden = sidebar.mode() == Mode::Hidden;
            assert_eq!(sidebar.press_edge(at(300.), 1, window(700.), 1.), !hidden);
            assert_eq!(sidebar.resize(Change::By(RESIZE_STEP), 700.), !hidden);
        }
        // Closing the sheet ends its drag too.
        let mut sheet = drag(430., DEFAULT_WIDTH);
        assert!(sheet.dismiss_sheet());
        assert!(!sheet.resizing());
    }

    fn input(presenter: &Presenter) -> SourceInput {
        presenter.source_input().expect("input")
    }

    /// Close, open, drag and reset the dock. The source stays the same throughout.
    fn toggle_and_resize(presenter: &Presenter) {
        let before = presenter.source_capture().expect("capture");
        let text = input(presenter).text.clone();
        let check = || {
            let after = presenter.source_capture().expect("capture");
            // This compares the revision, mark and selection.
            assert_eq!(after.change_from(&before), SourceChange::Unchanged);
            assert_eq!(input(presenter).text, text);
        };
        let mut sidebar = open(1080., DEFAULT_WIDTH);
        check();
        sidebar.close();
        check();
        sidebar.show();
        assert!(sidebar.press_edge(at(300.), 1, window(1080.), 1.));
        check();
        for x in [340., 280.] {
            assert!(sidebar.drag_to(at(x)));
            check();
        }
        assert!(sidebar.end_drag());
        assert!(sidebar.resize(Change::Reset, 1080.));
        check();
    }

    #[test]
    fn a_composition_the_press_finished_is_one_edit_through_toggles_and_resizes() {
        let mut presenter = Presenter::untitled();
        presenter
            .mark_source(&input(&presenter), None, "日本", None)
            .expect("mark");
        let marked = input(&presenter);
        // The platform unmarks before the control sees the press.
        presenter.unmark_source(&marked).expect("native commit");
        toggle_and_resize(&presenter);
        // A late or repeated callback adds nothing.
        assert!(presenter.unmark_source(&marked).is_err());
        presenter
            .unmark_source(&input(&presenter))
            .expect("no mark left");
        assert_eq!(input(&presenter).text, "日本");
        presenter
            .source_command(&input(&presenter), SourceCommand::Undo)
            .expect("one undo");
        assert_eq!(input(&presenter).text, "");
        assert!(presenter.present().undo.activation.is_none());
    }

    #[test]
    fn a_composition_that_survives_the_press_commits_once_after_the_resize() {
        let mut presenter = Presenter::untitled();
        presenter
            .mark_source(&input(&presenter), None, "に", None)
            .expect("mark");
        let marked = input(&presenter);
        toggle_and_resize(&presenter);
        assert!(input(&presenter).is_marked());
        assert!(presenter.present().undo.activation.is_none());
        // The handle from before the press still finishes it.
        presenter
            .insert_source(&marked, None, "日")
            .expect("commit");
        assert!(presenter.unmark_source(&marked).is_err());
        assert_eq!(input(&presenter).text, "日");
        presenter
            .source_command(&input(&presenter), SourceCommand::Undo)
            .expect("one undo");
        assert_eq!(input(&presenter).text, "");
        assert!(presenter.present().undo.activation.is_none());
    }

    #[test]
    fn keys_step_reach_the_limits_and_reset() {
        for client in [735., 430.] {
            let mut sidebar = open(client, DEFAULT_WIDTH);
            let mut press = |key| {
                let change = Change::from_key(key).expect("resize key");
                (sidebar.resize(change, client), sidebar.width)
            };
            assert_eq!(press("right"), (true, DEFAULT_WIDTH + RESIZE_STEP));
            assert_eq!(press("left"), (true, DEFAULT_WIDTH));
            assert_eq!(press("home"), (true, MIN_WIDTH));
            assert_eq!(press("left"), (false, MIN_WIDTH));
            assert_eq!(press("end"), (true, MAX_WIDTH));
            assert_eq!(press("end"), (false, MAX_WIDTH));
            assert_eq!(press("enter"), (true, DEFAULT_WIDTH));
            assert_eq!(press("enter"), (false, DEFAULT_WIDTH));
        }
        for key in ["up", "down", "tab", "escape", "space"] {
            assert!(Change::from_key(key).is_none(), "{key}");
        }
    }

    #[test]
    fn a_key_steps_from_the_visible_edge_and_saves_the_request() {
        for (client, shown) in [(735., 330.), (430., 365.)] {
            let mut sidebar = open(client, MAX_WIDTH);
            let right = Change::from_key("right").expect("resize key");
            assert!(sidebar.resize(right, client));
            assert_eq!(sidebar.width, shown + 12.);
            assert_eq!(visible(&sidebar, client), Some(shown));
            assert_eq!(visible(&sidebar, 1080.), Some(shown + 12.));
            assert!(!sidebar.resize(right, client), "the same request again");
        }
    }

    #[test]
    fn a_saved_width_survives_folding_and_the_sheet() {
        let mut sidebar = open(1080., DEFAULT_WIDTH);
        assert!(sidebar.resize(Change::To(MAX_WIDTH), 1080.));
        for (client, shown) in [
            (825., 420.),
            (824., 419.),
            (735., 330.),
            (734., 420.),
            (430., 365.),
            (735., 330.),
            (1080., 420.),
        ] {
            let docked = sidebar.place(window(client), px(0.)).docked;
            sidebar.settle(docked, true);
            assert_eq!(visible(&sidebar, client), Some(shown), "{client}");
            assert_eq!(sidebar.width, MAX_WIDTH);
        }
    }
}
