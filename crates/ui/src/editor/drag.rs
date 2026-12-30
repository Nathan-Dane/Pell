//! Only the editor hitbox can start a drag. Once started, track the
//! captured pointer across floating controls until release or focus loss.
use super::{Host, Layout, Presenter, Screen, Selection, SourceCapture, at};
use gpui::{
    Bounds, Context, Entity, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, Window,
    point, px,
};

pub(super) struct Drag {
    input: SourceCapture,
    pointer: Option<Point<Pixels>>,
    scheduled: Option<std::rc::Rc<()>>,
}

impl Drag {
    pub fn new(input: SourceCapture) -> Option<Self> {
        (!input.is_marked()).then_some(Self {
            input,
            pointer: None,
            scheduled: None,
        })
    }

    // Even the final mouse-up at the same byte can replace the live target.
    // Keep its paint attribution when the drag itself is released.
    pub(super) fn accepted(&mut self, after: SourceCapture, event: &mut super::PaintEvent) {
        event.pointer(Some(after.clone()));
        self.input = after;
    }

    fn placement_input(&self, presenter: &Presenter) -> Option<SourceCapture> {
        // Byte zero is always a boundary. Check the retained target before layout,
        // then read the current viewport, which can change without retiring it.
        presenter.source_utf16_offset(&self.input, 0).ok()?;
        presenter.source_capture()
    }
}

pub(super) fn listen(host: &Entity<Host>, window: &mut Window) {
    let moves = host.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase.capture() && moves.read(cx).editor.drag.is_some() {
            moves.update(cx, |host, cx| {
                if event.dragging() {
                    host.drag_to(event.position, false, window, cx);
                } else {
                    host.editor.drag = None;
                }
            });
        }
    });
    let release = host.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase.capture()
            && event.button == MouseButton::Left
            && release.read(cx).editor.drag.is_some()
        {
            release.update(cx, |host, cx| {
                if host
                    .editor
                    .drag
                    .as_ref()
                    .is_some_and(|d| d.pointer.is_some())
                {
                    host.drag_to(event.position, false, window, cx);
                } else {
                    host.editor.track_caret = true;
                    cx.notify();
                }
                host.editor.drag = None;
            });
        }
    });
}

fn step(bounds: Bounds<Pixels>, pos: Point<Pixels>) -> Point<Pixels> {
    let axis = |v: Pixels, lo: Pixels, hi: Pixels| {
        let inset = px(16.).min((hi - lo) * 0.5);
        let distance = v - v.clamp(lo + inset, hi - inset);
        (distance * 0.5).clamp(px(-24.), px(24.))
    };
    point(
        axis(pos.x, bounds.left(), bounds.right()),
        axis(pos.y, bounds.top(), bounds.bottom()),
    )
}

impl Host {
    pub(super) fn drag_to(
        &mut self,
        pos: Point<Pixels>,
        tick: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut drag) = self.editor.drag.take() else {
            return;
        };
        let Some(presenter) = self.input_presenter(window) else {
            return;
        };
        let Some(input) = drag.placement_input(presenter) else {
            return;
        };
        let Some(mut layout) = Layout::for_interaction(presenter, &input, &self.editor, window)
        else {
            return;
        };
        let delta = step(layout.content_bounds(), pos);
        let next = super::layout::clamp_offset(layout.offset + delta, layout.maximum);
        if tick {
            layout.offset = next;
        }
        let selection = Selection {
            anchor: drag.input.selection().anchor,
            head: at(layout.drag_hit(pos)),
        };
        // Apply against the last accepted target, never a freshly retargeted selection.
        let Some(Screen::Example(presenter)) = self.sessions.active_mut() else {
            return;
        };
        if presenter.select_source(&drag.input, selection).is_err() {
            return;
        }
        let Some(after) = presenter.source_capture() else {
            return;
        };
        if selection != drag.input.selection() {
            self.editor.clipboard = None;
            window.notify_text_selection_changed(&self.editor.focus);
        }
        self.editor.track_caret = false;
        let (metrics, _) = layout.reading_position(input.binding());
        if self.editor.adopt_offset(&layout, metrics) {
            window.invalidate_character_coordinates();
        }
        let previous = self.editor.event.pointer;
        drag.accepted(after, &mut self.editor.event);
        self.editor.remember_pointer(previous, false);
        drag.pointer = Some(pos);
        if drag.scheduled.is_none()
            && super::layout::clamp_offset(layout.offset + delta, layout.maximum) != layout.offset
        {
            let ticket = std::rc::Rc::new(());
            drag.scheduled = Some(ticket.clone());
            let host = cx.weak_entity();
            window.on_next_frame(move |window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if let Some(drag) = &mut host.editor.drag
                        && drag
                            .scheduled
                            .as_ref()
                            .is_some_and(|id| std::rc::Rc::ptr_eq(id, &ticket))
                        && let Some(pos) = drag.pointer
                    {
                        drag.scheduled = None;
                        host.drag_to(pos, true, window, cx);
                    }
                });
            });
        }
        self.editor.drag = Some(drag);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_rejects_reattachment_even_with_identical_selection() {
        let mut p = Presenter::source_fixture();
        let drag = Drag::new(p.source_capture().expect("source")).expect("drag");
        for _ in 0..2 {
            let view = p.present().view_destination().expect("view");
            p.activate(view.activation.expect("switch"));
        }
        let returned = p.source_capture().expect("returned");
        assert_eq!(returned.selection(), drag.input.selection());
        assert!(!returned.binding().same_binding(drag.input.binding()));
        assert!(drag.placement_input(&p).is_none());
    }

    #[test]
    fn drag_reads_live_viewport_until_the_target_retires() {
        let mut p = Presenter::untitled();
        let empty = p.source_capture().expect("empty");
        p.insert_source(&empty, None, "a\nb").expect("seed");
        let drag = Drag::new(p.source_capture().expect("source")).expect("drag");
        p.remember_source_row(&drag.input, at(2)).expect("scroll");
        let zoom = drag.input.viewport().zoom.larger();
        p.zoom_source(&drag.input, zoom).expect("zoom");
        let live = drag.placement_input(&p).expect("live");
        assert_eq!(live.viewport().reading, at(2));
        assert_eq!(live.viewport().zoom, zoom);

        p.select_source(&drag.input, drag.input.selection())
            .expect("same selection");
        assert!(drag.placement_input(&p).is_none());
        let current = p.source_capture().expect("renewed");
        let drag = Drag::new(current.clone()).expect("drag");
        p.mark_source(&current, None, "界", None).expect("mark");
        assert!(drag.placement_input(&p).is_none());
        assert!(Drag::new(p.source_capture().expect("marked")).is_none());
    }

    #[test]
    fn drag_scroll_starts_at_edges_and_stays_bounded_outside() {
        let bounds = Bounds::new(point(px(10.), px(20.)), gpui::size(px(430.), px(390.)));
        assert_eq!(step(bounds, point(px(50.), px(90.))), Point::default());
        assert_eq!(
            step(bounds, point(px(10.), px(410.))),
            point(px(-8.), px(8.))
        );
        assert_eq!(
            step(bounds, point(px(999.), px(-500.))),
            point(px(24.), px(-24.))
        );
    }
}
