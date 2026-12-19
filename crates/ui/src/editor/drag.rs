//! Only the editor hitbox can start a drag. Once started, track the
//! captured pointer across floating controls until release or focus loss.
use super::{Host, Layout, Screen, Selection, SourceInput, at};
use gpui::{
    Bounds, Context, Entity, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, Window,
    point, px,
};

pub(super) struct Drag {
    input: SourceInput,
    pointer: Option<Point<Pixels>>,
    scheduled: Option<std::rc::Rc<()>>,
}

impl Drag {
    pub fn new(input: SourceInput) -> Self {
        Self {
            input,
            pointer: None,
            scheduled: None,
        }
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
        let Some(bounds) = self.editor.bounds else {
            return;
        };
        if !self.editor.active(window) || self.panel.is_some() || self.dialog.is_some() {
            return;
        }
        let Screen::Example(presenter) = &mut self.screen else {
            return;
        };
        let mut layout = Layout::new(&drag.input, bounds, &self.editor, window);
        let delta = step(layout.content_bounds(), pos);
        let next = super::layout::clamp_offset(layout.offset + delta, layout.maximum);
        if tick {
            layout.offset = next;
        }
        let selection = Selection {
            anchor: drag.input.selection.anchor,
            head: at(layout.drag_hit(pos)),
        };
        // Apply against the last accepted target, never a freshly retargeted selection.
        if presenter.select_source(&drag.input, selection).is_err() {
            return;
        }
        let Some(after) = presenter.source_input() else {
            return;
        };
        if selection != drag.input.selection {
            self.editor.clipboard = None;
            window.notify_text_selection_changed(&self.editor.focus);
        }
        self.editor.track_caret = false;
        let (metrics, _) = layout.reading_position(drag.input.binding);
        if self.editor.adopt_offset(&layout, metrics) {
            window.invalidate_character_coordinates();
        }
        drag.input = after;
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
