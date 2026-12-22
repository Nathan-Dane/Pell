//! Resizing the docked Files sidebar by pointer, keyboard and assistive
//! technology. Design's placement limits every request. The saved width changes
//! only when the visible edge moves or someone resets it.
use super::{Mode, SPLITTER, Sidebar, control_id};
use crate::{Host, Palette, controls, surfaces};
use gpui::{
    Context, Div, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Role, Size, Stateful, Window,
    accesskit::{Action, Orientation},
    canvas, div, fill,
    prelude::*,
    px,
};
use pell_design::{
    appearance::SurfaceRole,
    placement::{
        EDGE,
        panels::{Bounds, MIN_WIDTH, PREFERRED_WIDTH},
        sidebar::{Limits, limits},
    },
};
use pell_views::presentation::files::labels as text;

/// The pointer target. Only a sliver is inside the panel, which leaves a gap
/// before the list's scroll bar.
const HIT_WIDTH: f32 = 8.;
const HIT_INSIDE: f32 = 1.;
const STEP: f32 = 16.;

fn hit_area(edge: f32) -> Bounds {
    let start = edge - HIT_INSIDE;
    Bounds {
        start,
        end: start + HIT_WIDTH,
    }
}

/// A pointer held on the splitter, with the window it was measured in.
pub(super) struct Drag {
    x: Pixels,
    /// The saved width to keep until the edge moves, and again if it returns.
    saved: f32,
    limits: Limits,
    viewport: Size<Pixels>,
    scale: f32,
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
            "left" => Self::By(-STEP),
            "right" => Self::By(STEP),
            "home" => Self::To(MIN_WIDTH),
            "end" => Self::To(f32::MAX),
            "enter" => Self::Reset,
            _ => return None,
        })
    }
}

impl Sidebar {
    /// The visible dock's width and room to resize.
    pub(super) fn limits(&self, client: f32) -> Option<Limits> {
        limits(client, self.width).filter(|_| self.mode() == Mode::Dock)
    }

    pub(super) fn resizing(&self) -> bool {
        self.drag.is_some()
    }

    fn start_drag(&mut self, x: Pixels, viewport: Size<Pixels>, scale: f32) -> bool {
        self.drag = self.limits(viewport.width.into()).map(|limits| Drag {
            x,
            saved: self.width,
            limits,
            viewport,
            scale,
        });
        self.resizing()
    }

    /// Follow the pointer. Return whether the saved width changed.
    fn drag_to(&mut self, x: Pixels) -> bool {
        let Some(drag) = &self.drag else {
            return false;
        };
        let requested = drag.limits.width + f32::from(x - drag.x);
        let width = drag.limits.request(requested).unwrap_or(drag.saved);
        std::mem::replace(&mut self.width, width) != width
    }

    /// Stop following the pointer and keep the last width.
    pub(super) fn end_drag(&mut self) -> bool {
        self.drag.take().is_some()
    }

    /// End a drag measured in a window that has since changed.
    pub(super) fn check_drag(&mut self, viewport: Size<Pixels>, scale: f32) -> bool {
        let stale = self
            .drag
            .as_ref()
            .is_some_and(|drag| drag.viewport != viewport || drag.scale != scale);
        stale && self.end_drag()
    }

    fn resize(&mut self, change: Change, client: f32) -> bool {
        self.end_drag();
        let Some(limits) = self.limits(client) else {
            return false;
        };
        let width = match change {
            Change::By(delta) => limits.request(limits.width + delta),
            Change::To(width) => limits.request(width),
            Change::Reset => Some(PREFERRED_WIDTH),
        };
        width.is_some_and(|width| std::mem::replace(&mut self.width, width) != width)
    }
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

    fn resize_sidebar(&mut self, change: Change, window: &Window, cx: &mut Context<Self>) {
        self.tab_navigation = true;
        self.sidebar
            .resize(change, window.viewport_size().width.into());
        cx.notify();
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

    /// An unpainted strip over the dock's edge. A pointer press leaves focus
    /// where it was. The platform may finish a composition before the press
    /// arrives. The drag leaves that text, or a mark that survives, alone.
    pub(super) fn sidebar_splitter(
        &mut self,
        limits: Limits,
        edge: f32,
        top: Pixels,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let epoch = self.sidebar.epoch();
        let focus = self.button_focus(control_id(SPLITTER), cx).clone();
        let destination = focus.clone();
        let host = cx.weak_entity();
        let hit = hit_area(edge);
        let strip = div()
            .id("files-splitter")
            .absolute()
            .left(px(hit.start))
            .top(top)
            .bottom(px(EDGE))
            .w(px(hit.width()))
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
            .aria_numeric_value_step(f64::from(STEP));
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
                        if host.sidebar.start_drag(event.position.x, viewport, scale) {
                            cx.notify();
                        }
                    }
                }),
            )
            .capture_key_down(cx.listener(Self::sidebar_key))
            .capture_key_up(cx.listener(Self::sidebar_key_up))
            .on_a11y_action(Action::Focus, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if host.sidebar_current(epoch) {
                        host.tab_navigation = true;
                        window.focus(&destination, cx);
                        cx.notify();
                    }
                });
            });
        let strip = [(Action::Decrement, -STEP), (Action::Increment, STEP)]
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
        // One line along the straight part of the panel's edge. An outline of the
        // whole target would crowd the scroll bar.
        let stroke = p.theme.focus_ring().stroke;
        let corner = surfaces::recipe(p, SurfaceRole::Space).geometry.radius;
        strip.when(self.tab_navigation, |el| {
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
                .left_0()
                .w(px(stroke.width))
                .top(px(corner))
                .bottom(px(corner)),
            )
        })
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
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                    if phase.capture() && event.button != MouseButton::Left {
                        let _ = pressed.update(cx, |host, cx| host.end_sidebar_drag(cx));
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase.capture() {
                        let _ = host.update(cx, |host, cx| host.end_sidebar_drag(cx));
                    }
                });
            },
        )
        .absolute()
        .size_0();
        root.capture_key_down(cx.listener(|host, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" && host.end_sidebar_drag(cx) {
                window.prevent_default();
                cx.stop_propagation();
            }
        }))
        .child(pointer)
        // Keep the resize cursor when the pointer runs ahead of the edge.
        .when(self.sidebar.resizing(), |root| {
            root.child(
                div()
                    .id("files-resize-cursor")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .cursor_col_resize(),
            )
        })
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
        if stale || self.sidebar.drag_to(event.position.x) {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;
    use pell_design::placement::{panels::MAX_WIDTH, sidebar::place};
    use pell_views::presentation::{Presenter, SourceChange, SourceCommand, SourceInput};

    fn window(width: f32) -> Size<Pixels> {
        size(px(width), px(720.))
    }

    fn dock(client: f32, saved: f32) -> Sidebar {
        let mut sidebar = Sidebar {
            width: saved,
            ..Sidebar::default()
        };
        sidebar.settle(place(client, saved).docked, false);
        sidebar.show(true);
        sidebar
    }

    fn drag(client: f32, saved: f32) -> Sidebar {
        let mut sidebar = dock(client, saved);
        assert!(sidebar.start_drag(px(300.), window(client), 1.));
        sidebar
    }

    #[test]
    fn the_splitter_and_its_focus_line_stay_clear_of_the_scroll_bar() {
        use crate::viewport;
        use gpui::{Bounds, point};
        use pell_design::appearance::Theme;
        let theme = Theme::default();
        let inset = theme.surface(SurfaceRole::Space).geometry.inset;
        for client in [735., 1080.] {
            for saved in [MIN_WIDTH, PREFERRED_WIDTH, MAX_WIDTH] {
                let panel = place(client, saved).panel;
                let list = Bounds::from_corners(
                    point(px(panel.start + inset), px(100.)),
                    point(px(panel.end - inset), px(400.)),
                );
                let bar = viewport::list_track(list);
                let hit = hit_area(panel.end);
                // Rows keep the full width, then the bar, a gap and the target.
                assert_eq!(bar.left(), list.right());
                assert_eq!(px(hit.start) - bar.right(), px(1.));
                assert_eq!(hit.width(), 8.);
                assert_eq!((hit.start, hit.end), (panel.end - 1., panel.end + 7.));
            }
        }
        // The focus line begins with the target and centers on the edge.
        assert_eq!(theme.focus_ring().stroke.width, 2. * HIT_INSIDE);
    }

    #[test]
    fn a_press_that_moves_nothing_keeps_a_wider_saved_width() {
        // At 735 the dock shows 295 of the saved 420.
        let mut sidebar = drag(735., MAX_WIDTH);
        assert!(!sidebar.drag_to(px(300.)));
        assert!(!sidebar.drag_to(px(360.)));
        assert_eq!(sidebar.width, MAX_WIDTH);
        assert!(sidebar.drag_to(px(280.)));
        assert_eq!(sidebar.width, 275.);
        assert!(sidebar.drag_to(px(0.)));
        assert_eq!(sidebar.width, MIN_WIDTH);
        // Returning to the start leaves the choice as it was.
        assert!(sidebar.drag_to(px(300.)));
        assert_eq!(sidebar.width, MAX_WIDTH);
        assert!(sidebar.end_drag());
        assert_eq!(sidebar.width, MAX_WIDTH);
    }

    #[test]
    fn an_ended_drag_keeps_its_last_width_and_ignores_later_moves() {
        let mut sidebar = drag(1080., PREFERRED_WIDTH);
        assert!(sidebar.drag_to(px(340.)));
        assert!(sidebar.end_drag());
        assert!(!sidebar.drag_to(px(400.)));
        assert!(
            !sidebar.end_drag(),
            "a later Escape belongs to the document"
        );
        assert_eq!(sidebar.width, 292.);
    }

    #[test]
    fn a_changed_window_scale_or_form_ends_the_drag() {
        let resized = Size {
            height: px(500.),
            ..window(1080.)
        };
        for (viewport, scale) in [(window(1079.), 1.), (resized, 1.), (window(1080.), 1.5)] {
            let mut sidebar = drag(1080., PREFERRED_WIDTH);
            assert!(!sidebar.check_drag(window(1080.), 1.));
            assert!(sidebar.check_drag(viewport, scale));
            assert!(!sidebar.drag_to(px(400.)));
            assert_eq!(sidebar.width, PREFERRED_WIDTH);
        }
        let forms: [fn(&mut Sidebar); 3] = [
            |sidebar| sidebar.close(),
            |sidebar| assert!(sidebar.settle(false, false)),
            |sidebar| assert!(sidebar.settle(false, true)),
        ];
        for change in forms {
            let mut sidebar = drag(1080., PREFERRED_WIDTH);
            change(&mut sidebar);
            assert!(!sidebar.resizing());
            // Neither a hidden sidebar nor a sheet can be resized.
            assert!(!sidebar.start_drag(px(300.), window(1080.), 1.));
            assert!(!sidebar.resize(Change::By(STEP), 1080.));
        }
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
        let mut sidebar = dock(1080., PREFERRED_WIDTH);
        check();
        sidebar.close();
        check();
        sidebar.show(true);
        assert!(sidebar.start_drag(px(300.), window(1080.), 1.));
        check();
        for x in [340., 280.] {
            assert!(sidebar.drag_to(px(x)));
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
        let mut sidebar = dock(735., PREFERRED_WIDTH);
        let mut press = |key| {
            let change = Change::from_key(key).expect("resize key");
            (sidebar.resize(change, 735.), sidebar.width)
        };
        assert_eq!(press("right"), (true, 268.));
        assert_eq!(press("left"), (true, 252.));
        assert_eq!(press("home"), (true, MIN_WIDTH));
        assert_eq!(press("left"), (false, MIN_WIDTH));
        assert_eq!(press("end"), (true, 295.));
        assert_eq!(press("right"), (false, 295.));
        assert_eq!(press("enter"), (true, PREFERRED_WIDTH));
        for key in ["up", "down", "tab", "escape", "space"] {
            assert!(Change::from_key(key).is_none(), "{key}");
        }

        // A key that cannot move a narrowed dock keeps the wider choice.
        let mut sidebar = dock(735., MAX_WIDTH);
        for key in ["right", "end"] {
            let change = Change::from_key(key).expect("resize key");
            assert!(!sidebar.resize(change, 735.));
            assert_eq!(sidebar.width, MAX_WIDTH);
        }
    }

    #[test]
    fn a_resized_dock_survives_folding_and_the_sheet() {
        let mut sidebar = dock(1080., PREFERRED_WIDTH);
        assert!(sidebar.resize(Change::To(MAX_WIDTH), 1080.));
        for client in [860., 859., 735., 734., 430., 734., 735., 859.] {
            sidebar.settle(place(client, sidebar.width).docked, true);
            assert_eq!(sidebar.width, MAX_WIDTH, "{client}");
        }
        sidebar.settle(true, false);
        assert_eq!(sidebar.limits(735.).map(|limits| limits.width), Some(295.));
        assert_eq!(
            sidebar.limits(1080.).map(|limits| limits.width),
            Some(MAX_WIDTH)
        );
    }
}
