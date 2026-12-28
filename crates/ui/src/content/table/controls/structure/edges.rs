use super::*;
use crate::icon::{self, Icon, IconSize};

// A gap is named by the display row after it. Only the end of the
// projection can append, even when the viewport clips the following row.
fn row_edge(l: &Layout<'_>, i: usize, records: usize) -> Option<f32> {
    if i == records {
        if records == 0 {
            return Some(l.body_top());
        }
        let end = l.row(i - 1)?.end;
        return (end == l.body_top() || l.hover(end - 0.01) == Some(i - 1)).then_some(end);
    }
    let y = l.row(i)?.start;
    (y >= l.body_top() - 0.01).then_some(y)
}

fn boundaries<'a>(l: &'a Layout<'_>) -> impl Iterator<Item = (usize, f32)> + 'a {
    let [fixed, scroll] = l.columns();
    fixed
        .chain(scroll)
        .filter_map(move |i| column_edge(l, i + 1).map(|x| (i + 1, x)))
}

pub(super) fn hit(l: &Layout<'_>, x: f32, y: f32, editable: bool, records: usize) -> Option<Edge> {
    let h = l.heading();
    let z = l.zoom();
    let gutter = l.gutter();
    if editable && (gutter.start..l.grip_start()).contains(&x) {
        let rows = l.rows();
        return rows
            .chain(std::iter::once(records))
            .find(|&i| row_edge(l, i, records).is_some_and(|edge| (edge - y).abs() <= 8. * z))
            .map(Edge::Row);
    }
    if h.contains(&y) {
        return boundaries(l)
            .find(|(_, end)| (x - end).abs() <= 5. * z)
            .map(|(i, _)| Edge::Width(i - 1));
    }
    if editable && (h.start - 17. * z..h.start).contains(&y) {
        return std::iter::once((0, gutter.end))
            .chain(boundaries(l))
            .filter(|(_, end)| (x - end).abs() <= 12. * z)
            .min_by(|(_, a), (_, b)| (x - a).abs().total_cmp(&(x - b).abs()))
            .map(|(i, _)| Edge::Column(i));
    }
    None
}

pub(super) fn badge(label: String, x: f32, y: f32, p: Palette) -> Div {
    div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .rounded(px(7.))
        .bg(rgb(p.ink))
        .text_color(rgb(p.paper))
        .px(px(9.))
        .py(px(4.))
        .text_size(px(12.))
        .child(label)
}

pub(super) fn mark(x: f32, y: f32, w: f32, h: f32, color: u32) -> Div {
    div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(w.max(0.)))
        .h(px(h.max(0.)))
        .bg(rgb(color))
}

/// The guide starts at the centre of its button, even when zoom or
/// clipping changes the distance from the button to the table.
#[derive(Clone, Copy)]
pub(super) enum Guide {
    Row(f32),
    Column(f32),
}

impl Guide {
    fn bounds(self, (x, y): Point) -> (f32, f32, f32, f32) {
        match self {
            Self::Row(right) => (x, y - 1., right - x, 2.),
            Self::Column(bottom) => (x - 1., y, 2., bottom - y),
        }
    }

    pub(super) fn line(self, start: Point, p: Palette) -> Div {
        let (x, y, w, h) = self.bounds(start);
        mark(x, y, w, h, p.accent).rounded_full()
    }

    fn attach(self, layer: Div, center: Point, p: Palette) -> Div {
        layer.child(self.line(center, p)).child(plus(center, p))
    }
}

fn plus((x, y): Point, p: Palette) -> Div {
    mark(x - 9., y - 9., 18., 18., p.accent)
        .rounded(px(9.))
        .flex()
        .items_center()
        .justify_center()
        .child(icon::icon(Icon::Plus, IconSize::Medium, p.on_accent))
}

pub(super) fn column_edge(l: &Layout<'_>, i: usize) -> Option<f32> {
    if i == 0 {
        return Some(l.gutter().end);
    }
    let x = l.column(i - 1)?.end;
    if i > l.columns()[0].end && x <= l.boundary() + 4. {
        return None;
    }
    // A clipped edge is not a resize or insertion handle.
    l.hit(x - 0.01, l.heading().start).map(|_| x)
}

// A pin divider or active resize guide already marks its boundary.
fn heading_ticks<'a>(
    l: &'a Layout<'_>,
    column: usize,
    active: Option<Edge>,
) -> impl Iterator<Item = f32> + 'a {
    let pins = l.columns()[0].end;
    [column, column + 1].into_iter().filter_map(move |i| {
        if i > 0 && (i == pins || active == Some(Edge::Width(i - 1))) {
            return None;
        }
        column_edge(l, i)
    })
}

impl Structure {
    pub(super) fn guides(
        &self,
        l: &Layout<'_>,
        g: &Grid<'_, '_>,
        (w, h): Point,
        p: Palette,
    ) -> Div {
        let mut layer = div().absolute().inset_0();
        let head = l.heading();
        let gutter = l.gutter();
        let rail = (gutter.start + l.grip_start()) / 2.;
        let last = l
            .columns()
            .into_iter()
            .rev()
            .find_map(|r| r.last())
            .and_then(|i| l.column(i))
            .map_or(w, |r| r.end.min(w));
        let bottom = l
            .rows()
            .last()
            .and_then(|r| l.row(r))
            .map_or(head.end, |r| r.end.min(h));
        let dot = |x: f32, y: f32| {
            mark(x - 2., y - 2., 4., 4., p.quiet)
                .rounded(px(2.))
                .opacity(0.55)
        };
        let edge = self.drag.as_ref().map(|d| Edge::Width(d.col)).or(self.over);
        match self.ticks {
            Some(Ticks::Heading(i)) => {
                let top = (head.start + head.end) * 0.5 - 7.;
                for x in heading_ticks(l, i, edge) {
                    layer = layer.child(mark(x - 0.5, top, 1., 14., p.quiet).opacity(0.42));
                }
            }
            Some(Ticks::Rail(i)) => {
                for x in [i, i + 1].into_iter().filter_map(|i| column_edge(l, i)) {
                    layer = layer.child(dot(x, head.start - 9.));
                }
            }
            Some(Ticks::Row(i)) => {
                for edge in [i, i + 1] {
                    if let Some(y) = row_edge(l, edge, g.display_rows()) {
                        layer = layer.child(dot(rail, y));
                    }
                }
            }
            None => {}
        }
        match edge {
            Some(Edge::Row(i)) if let Some(y) = row_edge(l, i, g.display_rows()) => {
                layer = Guide::Row(last).attach(layer, (rail, y), p);
                if g.order().is_some() {
                    let label = if i == g.display_rows() {
                        text::END.to_owned()
                    } else {
                        let Some(file) = g.file_record(i) else {
                            return layer;
                        };
                        text::insertion(file, &g.cell_text(file, 0).unwrap_or_default())
                    };
                    layer = layer.child(badge(label, gutter.start + 28., (y - 30.).max(0.), p));
                }
            }
            Some(Edge::Column(i)) if let Some(x) = column_edge(l, i) => {
                let center = (x, (head.start - 8. * l.zoom()).max(9.));
                layer = Guide::Column(bottom).attach(layer, center, p);
            }
            Some(Edge::Width(i)) if let Some(r) = l.column(i) => {
                let x = r.end;
                layer = layer
                    .child(
                        mark(x - 1., head.start, 2., bottom - head.start, p.accent)
                            .opacity(if self.drag.is_some() { 1. } else { 0.65 }),
                    )
                    .child(div().absolute().inset_0().cursor_col_resize());
                if let Some(d) = &self.drag {
                    layer = layer.child(badge(
                        format!("{} px", d.preview.round()),
                        (x + 8.).min(w - 78.).max(0.),
                        head.start,
                        p,
                    ));
                }
            }
            _ => {}
        }
        layer
    }
}

impl Host {
    pub(in super::super) fn perimeter_press(
        &mut self,
        frame: Frame,
        point: Point,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if window.last_input_was_touch() {
            return false;
        }
        let editable = matches!(self.sessions.active(), Some(Screen::Example(_)));
        let Some(scene) = &self.table else {
            return false;
        };
        if scene.moves.pending || scene.structure.busy() {
            return true;
        }
        if scene.open.is_some() || scene.moves.held.is_some() || scene.motion.preview.is_some() {
            return false;
        }
        let Some(g) = grid(&mut self.sessions) else {
            return false;
        };
        let Some(l) = scene.renderer.hit_layout(&g, frame.key) else {
            return false;
        };
        let Some(edge) = hit(
            &l,
            point.0,
            point.1,
            editable && !g.edits_locked(),
            g.display_rows(),
        ) else {
            return false;
        };
        let zoom = l.zoom();
        if self.commit_table_input(window, cx) {
            return true;
        }
        let Some(scene) = &mut self.table else {
            return true;
        };
        let Some(mut g) = grid(&mut self.sessions) else {
            return true;
        };
        scene.motion.reset();
        window.focus(&self.grid_focus, cx);
        match edge {
            Edge::Width(col) => {
                let Some((width, fit, limit)) = scene.renderer.column_size(col) else {
                    return true;
                };
                if event.click_count == 2 && scene.structure.last_down == Some((col, frame.key)) {
                    scene.renderer.resize(&mut g, col, Some(fit), false);
                    scene.structure.last_down = None;
                } else {
                    scene.structure.last_down = Some((col, frame.key));
                    scene.structure.drag = Some(Drag {
                        frame,
                        col,
                        origin: point.0,
                        zoom,
                        original: g.column_widths().get(col).copied().flatten(),
                        width,
                        fit,
                        limit,
                        preview: width,
                        moved: false,
                        size: window.viewport_size(),
                    });
                }
            }
            _ => scene.structure.press = Some((frame, edge, g.position, window.viewport_size())),
        }
        cx.notify();
        true
    }

    pub(in super::super) fn perimeter_release(
        &mut self,
        point: Point,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((frame, edge, pos, size)) =
            self.table.as_mut().and_then(|s| s.structure.press.take())
        else {
            return false;
        };
        if !active
            || !window.is_window_active()
            || !self.grid_focus.is_focused(window)
            || size != window.viewport_size()
            || self.table_blocked()
            || !frame.current(&self.sessions)
        {
            return true;
        }
        let Some(scene) = &mut self.table else {
            return true;
        };
        scene.structure.clear();
        cx.notify();
        let Some(g) = grid(&mut self.sessions) else {
            return true;
        };
        let Some(l) = scene.renderer.hit_layout(&g, frame.key) else {
            return true;
        };
        if pos != g.position
            || hit(&l, point.0, point.1, !g.edits_locked(), g.display_rows()) != Some(edge)
        {
            return true;
        }
        let edit = match edge {
            Edge::Column(i) => TableEdit::InsertColumn(i),
            Edge::Row(i) if i == g.display_rows() => {
                self.add_table(frame, 0, window, cx);
                return true;
            }
            Edge::Row(i) => {
                let Some(anchor) = g.file_record(i) else {
                    return true;
                };
                TableEdit::InsertRow {
                    anchor,
                    after: false,
                }
            }
            _ => return true,
        };
        self.start_cell_work(frame.key, edit, edit::Landing::Added, window, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_design::table::{Columns, Scroll, Viewport};
    #[test]
    fn insertion_guides_start_on_button_centres_and_reach_the_far_edge() {
        for (x, y) in [(10., 9.), (94.5, 23.75), (130., 48.)] {
            let (left, top, width, height) = Guide::Row(450.).bounds((x, y));
            assert_eq!((left, top + height / 2., left + width), (x, y, 450.));
            let (left, top, width, height) = Guide::Column(290.).bounds((x, y));
            assert_eq!((left + width / 2., top, top + height), (x, y, 290.));
        }
    }

    #[test]
    fn header_marks_each_visible_edge_once() {
        let columns = Columns::new(&[100.; 3], 1.).expect("columns");
        for header in [true, false] {
            let view = Viewport {
                row_numbers: true,
                width: 480.,
                height: 280.,
                records: 5,
                header,
                pins: 0,
                compact: false,
            };
            let layout = columns.layout(view, Scroll::default());
            assert!(heading_ticks(&layout, 0, None).eq([60., 160.]));
            assert!(heading_ticks(&layout, 1, None).eq([160., 260.]));
            assert!(heading_ticks(&layout, 1, Some(Edge::Width(1))).eq([160.]));
            let pinned = columns.layout(Viewport { pins: 1, ..view }, Scroll::default());
            assert!(heading_ticks(&pinned, 0, None).eq([60.]));
            assert!(heading_ticks(&pinned, 1, None).eq([260.]));
        }
    }

    #[test]
    fn only_a_visible_end_can_append() {
        let columns = Columns::new(&[100., 92.], 1.).expect("columns");
        let view = Viewport {
            row_numbers: true,
            width: 220.,
            height: 109.,
            records: 3,
            header: true,
            pins: 0,
            compact: false,
        };
        let l = columns.layout(view, Scroll::default());
        let y = l.heading().start;
        let x = l.gutter().start + 10.;
        assert_eq!(hit(&l, x, l.body_top(), true, 3), Some(Edge::Row(1)));
        assert_eq!(hit(&l, x, 108., true, 3), None);
        assert_eq!(hit(&l, 219., y - 4., true, 3), None);
        let header_only = columns.layout(Viewport { records: 1, ..view }, Scroll::default());
        assert_eq!(
            hit(&header_only, x, header_only.body_top(), true, 1),
            Some(Edge::Row(1))
        );
    }
    #[test]
    fn separate_edges_leave_body_cells_and_row_numbers_alone() {
        let columns = Columns::new(&[100., 92.], 1.).expect("two valid columns");
        let l = columns.layout(
            Viewport {
                row_numbers: true,
                width: 630.,
                height: 450.,
                records: 4,
                header: false,
                pins: 0,
                compact: false,
            },
            Scroll::default(),
        );
        let x = l.column(0).expect("first column").end;
        let y = l.heading().start;
        let row = l.row(1).expect("second row").start;
        let outer = l.column(1).expect("last column").end;
        let bottom = l.row(3).expect("last row").end;
        let rail = l.gutter().start + 10.;
        assert_eq!(hit(&l, outer, y - 5., true, 4), Some(Edge::Column(2)));
        assert_eq!(hit(&l, rail, bottom + 3., true, 4), Some(Edge::Row(4)));
        assert_eq!(hit(&l, rail, bottom, true, 5), None);
        assert_eq!(hit(&l, rail, bottom, false, 4), None);
        assert_eq!(hit(&l, rail, bottom + 9., true, 4), None);
        assert_eq!(hit(&l, x, y + 5., false, 4), Some(Edge::Width(0)));
        assert_eq!(hit(&l, x, y - 5., true, 4), Some(Edge::Column(1)));
        assert_eq!(hit(&l, x, y - 5., false, 4), None);
        assert_eq!(hit(&l, x, row + 1., true, 4), None);
        assert_eq!(
            hit(&l, l.gutter().start + 10., row, true, 4),
            Some(Edge::Row(1))
        );
        assert_eq!(hit(&l, l.gutter().end - 12., row, true, 4), None);
    }
}
