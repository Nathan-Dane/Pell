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
}

impl Shaped for Sample {
    fn row(&self, index: usize) -> Row {
        let y = index as f32 * 24.;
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
}

fn sample(direction: Direction) -> Sample {
    Sample {
        probes: RefCell::default(),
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
        (499..504).map(|i| (i, 20. ..40.)).collect::<Vec<_>>()
    );
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].len(), 4);
    assert_eq!(bounds(&paths[0]), [20., 11977.5, 40., 12094.5]);
    assert!(selection(&shape, 1_000_000, 500..503, 20. ..40., 4..4).is_empty());
    assert_eq!(shape.probes.borrow().len(), 5);
}

fn line(top: f32, bottom: f32, spans: &[(f32, f32)]) -> (Row, Vec<Range<f32>>) {
    (row(top, bottom), spans.iter().map(|&(l, r)| l..r).collect())
}

#[test]
fn disconnected_spans_and_point_contacts_stay_separate() {
    let paths = contour::trace(&[
        line(0., 24., &[(0., 20.), (30., 60.)]),
        line(24., 48., &[(10., 30.), (40., 60.)]),
    ]);
    assert_eq!(paths.len(), 2);
    assert_eq!(bounds(&paths[0]), [0., 1.5, 30., 46.5]);
    assert_eq!(bounds(&paths[1]), [30., 1.5, 60., 46.5]);
}

#[test]
fn hole_winds_against_perimeter() {
    let paths = contour::trace(&[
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
        let paths = contour::trace(&[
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
