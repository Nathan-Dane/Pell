use super::*;
use std::cell::RefCell;

fn row(top: f32, bottom: f32) -> Row {
    Row {
        id: RowId { block: 7, row: 0 },
        top,
        bottom,
        baseline: top + 16.,
        ascent: 11.,
        descent: 3.,
        font_size: 14.,
        direction: Direction::Ltr,
    }
}

struct Sample {
    probes: RefCell<Vec<(usize, Range<f32>)>>,
    direction: Direction,
    origin_y: f64,
    selected: Vec<Range<f32>>,
}

impl Shaped for Sample {
    fn row(&self, index: usize) -> Row {
        let y = (index as f64 * 24. - self.origin_y) as f32;
        Row {
            id: RowId {
                block: 7,
                row: index,
            },
            direction: self.direction,
            ..row(y, y + 24.)
        }
    }

    fn stop(&self, index: usize, position: Position) -> Option<Stop> {
        if position.byte != 4 {
            return None;
        }
        let (x, direction) = match position.side {
            Side::Previous => (10., Direction::Ltr),
            Side::Next => (50., Direction::Rtl),
        };
        Some(Stop {
            position,
            x: if index == 1 { 10. } else { x },
            direction,
        })
    }

    fn nearest(&self, index: usize, x: f32) -> Option<Stop> {
        let side = if index == 1 || x <= 30. {
            Side::Previous
        } else {
            Side::Next
        };
        self.stop(index, Position { byte: 4, side })
    }

    fn spans(&self, index: usize, _: Range<usize>, clip: Range<f32>) -> Spans {
        self.probes.borrow_mut().push((index, clip));
        if let Some(span) = self.selected.get(index) {
            return Spans {
                intervals: std::iter::once(span.clone()).collect(),
                ..Spans::default()
            };
        }
        let (start, end) = match self.direction {
            Direction::Ltr => (10., 50.),
            Direction::Rtl => (50., 10.),
        };
        Spans {
            intervals: vec![30. ..50., 10. ..35.],
            line_start: Some(start),
            line_break: Some(end),
        }
    }
    fn joins_outside(&self, index: usize, adjacent: usize, _: Range<usize>, x: f32) -> bool {
        let Some(span) = self.selected.get(index) else {
            return false;
        };
        let other = &self.selected[adjacent];
        span.start < x && x < span.end && span.start < other.end && other.start < span.end
    }
}

fn sample(direction: Direction) -> Sample {
    Sample {
        probes: RefCell::default(),
        origin_y: 0.,
        selected: Vec::new(),
        direction,
    }
}

#[test]
fn bidi_side_and_remembered_x_survive_a_short_row() {
    let shape = sample(Direction::Ltr);
    let a = shape.nearest(0, 9.).expect("left");
    let b = shape.nearest(0, 49.).expect("right");
    assert_eq!(a.position.byte, b.position.byte);
    assert_ne!(a.position.side, b.position.side);
    assert_eq!(shape.stop(0, b.position), Some(b));
    assert_eq!(b.direction, Direction::Rtl);
    let (short, x) = vertical(&shape, b, 1, None).expect("short row");
    assert_eq!(short.x, 10.);
    assert_eq!(vertical(&shape, short, 2, Some(x)), Some((b, 50.)));
}

#[test]
fn centered_14_on_24_and_stable_identity() {
    let shape = sample(Direction::Ltr);
    let stop = shape.nearest(0, 10.).expect("stop");
    let line = shape.row(0);
    assert_eq!(
        line.caret(stop),
        Caret {
            left: 9.,
            top: 3.25,
            width: 2.,
            height: 17.5
        }
    );
    assert_eq!(row(100., 124.).id, line.id);
    assert_ne!(shape.row(1).id, line.id);
}

fn bounds(path: &[Arc]) -> [f32; 4] {
    path.iter().flat_map(|a| [a.start, a.end]).fold(
        [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
        |[l, t, r, b], [x, y]| [l.min(x), t.min(y), r.max(x), b.max(y)],
    )
}

#[test]
fn outside_insets_and_directional_edges() {
    for (direction, expected) in [
        (Direction::Ltr, [7., 1.5, 58., 22.5]),
        (Direction::Rtl, [2., 1.5, 53., 22.5]),
    ] {
        let paths = selection(&sample(direction), 1, 0..1, 0. ..80., 0..8);
        assert_eq!(paths.len(), 1);
        assert_eq!(bounds(&paths[0]), expected);
        assert_eq!(paths[0].len(), 4);
    }
}

#[test]
fn bounded_probes_and_horizontal_clip() {
    let shape = sample(Direction::Ltr);
    let paths = selection(&shape, 1_000_000, 500..503, 20. ..40., 0..usize::MAX);
    assert_eq!(
        *shape.probes.borrow(),
        (499..504)
            .map(|i| (i, 20. - 9.6..40. + 9.6))
            .collect::<Vec<_>>()
    );
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].len(), 4);
    assert_eq!(bounds(&paths[0]), [20. - 9.6, 11977.5, 40. + 9.6, 12094.5]);
    assert!(selection(&shape, 1_000_000, 500..503, 20. ..40., 4..4).is_empty());
    assert_eq!(shape.probes.borrow().len(), 5);
}

fn trace(lines: &[(Row, Vec<Range<f32>>)]) -> Vec<Vec<Arc>> {
    contour::trace(lines, |_, _, _| false)
}

fn line(top: f32, bottom: f32, spans: &[(f32, f32)]) -> (Row, Vec<Range<f32>>) {
    (row(top, bottom), spans.iter().map(|&(l, r)| l..r).collect())
}

#[test]
fn disconnected_spans_and_point_contacts_stay_separate() {
    let paths = trace(&[
        line(0., 24., &[(0., 20.), (30., 60.)]),
        line(24., 48., &[(10., 30.), (40., 60.)]),
    ]);
    assert_eq!(paths.len(), 2);
    assert_eq!(bounds(&paths[0]), [0., 1.5, 30., 46.5]);
    assert_eq!(bounds(&paths[1]), [30., 1.5, 60., 46.5]);
}

#[test]
fn hole_winds_against_perimeter() {
    let paths = trace(&[
        line(0., 24., &[(0., 60.)]),
        line(24., 48., &[(0., 20.), (40., 60.)]),
        line(48., 72., &[(0., 60.)]),
    ]);
    assert_eq!(paths.len(), 2);
    assert_eq!(bounds(&paths[0]), [0., 1.5, 60., 70.5]);
    assert!(paths[0].iter().all(|a| a.clockwise));
    assert_eq!(bounds(&paths[1]), [20., 24., 40., 48.]);
    assert!(paths[1].iter().all(|a| !a.clockwise));
}

#[test]
fn half_pixel_step_trims_each_axis_for_variable_heights() {
    for height in [24., 32.] {
        let paths = trace(&[
            line(0., 24., &[(0., 60.)]),
            line(24., 24. + height, &[(0., 60.5)]),
        ]);
        assert_eq!(paths.len(), 1);
        let path = &paths[0];
        assert_eq!(path.len(), 6);
        for (x, rise, clockwise) in [(60., 4.8, false), (60.5, height * 0.2, true)] {
            let arc = path
                .iter()
                .find(|a| a.center[0] == 60.25 && a.clockwise == clockwise)
                .expect("step");
            assert_eq!((arc.start[0] - arc.end[0]).abs(), 0.25);
            assert!(arc.start[0] == x || arc.end[0] == x);
            assert!(((arc.start[1] - arc.end[1]).abs() - rise).abs() < 0.00001);
        }
    }
}

#[test]
fn nearby_origin_preserves_subpixels_on_both_axes() {
    let index = 500_000;
    let mut shape = sample(Direction::Ltr);
    shape.origin_y = 12_000_000.;
    let line = shape.row(index);
    assert_eq!(line.top, 0.);
    let origin_x = 12_000_000_f64;
    let mut stop = shape.nearest(index, 10.).expect("stop");
    stop.x = (12_000_010.25_f64 - origin_x) as f32;
    let caret = line.caret(stop);
    assert_eq!((caret.left, caret.top), (9.25, 3.25));
    let loops = trace(&[(line, std::iter::once(stop.x..30.).collect())]);
    assert_eq!(bounds(&loops[0]), [10.25, 1.5, 30., 22.5]);
}

#[test]
fn viewport_matches_cropped_full_contour() {
    // Compare every arc intersecting the mask and the clipped horizontal
    // edges between them, including genuine corners just outside the mask.
    let crop = |path: &[Arc]| {
        let mut arcs = Vec::new();
        let mut edges = Vec::new();
        for (i, &arc) in path.iter().enumerate() {
            let [x, y] = arc.start;
            let [u, v] = path[(i + path.len() - 1) % path.len()].end;
            if x.min(arc.end[0]) < 40. && x.max(arc.end[0]) > 20. {
                arcs.push(arc);
            }
            if y == v && x.min(u) < 40. && x.max(u) > 20. {
                edges.push([x.clamp(20., 40.), u.clamp(20., 40.), y]);
            }
        }
        (arcs, edges)
    };
    for span in [0. ..100., 18. ..100., 0. ..42., 39.75..100.] {
        let mut shape = sample(Direction::Ltr);
        shape.selected.push(span);
        let full = selection(&shape, 1, 0..1, 0. ..100., 0..8);
        let clipped = selection(&shape, 1, 0..1, 20. ..40., 0..8);
        assert_eq!(crop(&clipped[0]), crop(&full[0]));
    }
}

#[test]
fn offscreen_join_preserves_visible_inset() {
    let mut shape = sample(Direction::Ltr);
    shape.selected = vec![0. ..100., 90. ..110.];
    let full = selection(&shape, 2, 0..2, 0. ..110., 0..8);
    let clipped = selection(&shape, 2, 0..2, 20. ..40., 0..8);
    assert!(
        full[0]
            .iter()
            .any(|arc| arc.start[1] == 24. && arc.start[0] < 20.)
    );
    assert_eq!(bounds(&clipped[0])[3], 24.);
}
