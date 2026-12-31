use super::*;
use gpui::{ContentMask, PaintedPath};
use pell_design::{
    appearance::Theme,
    caret::{Direction, Position, RowId, Side, Spans},
};

const HEIGHT: f32 = 24.;

/// Selected intervals per row, 24 logical pixels apart.
struct Sample(Vec<Vec<Range<f32>>>);

impl Shaped for Sample {
    fn row(&self, index: usize) -> Row {
        let top = HEIGHT * index as f32;
        Row {
            id: RowId {
                block: 0,
                row: index,
            },
            top,
            bottom: top + HEIGHT,
            baseline: top + 17.,
            ascent: 13.,
            descent: 3.,
            font_size: 14.,
            direction: Direction::Ltr,
        }
    }

    fn stop(&self, _: usize, _: Position) -> Option<Stop> {
        None
    }

    fn nearest(&self, _: usize, _: f32) -> Option<Stop> {
        None
    }

    fn spans(&self, index: usize, _: Range<usize>, _: Range<f32>) -> Spans {
        Spans {
            intervals: self.0[index].clone(),
            ..Spans::default()
        }
    }

    fn joins_outside(&self, _: usize, _: usize, _: Range<usize>, _: f32) -> bool {
        false
    }
}

fn area(left: f32, top: f32, right: f32, bottom: f32) -> Bounds<Pixels> {
    Bounds::from_corners(point(px(left), px(top)), point(px(right), px(bottom)))
}

fn painted(sample: &Sample, visible: Range<usize>, mask: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
    let clip = f32::from(mask.left())..f32::from(mask.right());
    let loops = selection(sample, sample.0.len(), visible.clone(), clip, 0..1);
    let areas = coverage(&loops, visible.map(|i| sample.row(i)), mask);
    let expected = |v: f32, w: f32| (v - w).abs() < 0.001;
    areas
        .into_iter()
        .map(|a| {
            // Undoing a corner can leave a rounding error far below a pixel.
            let tidy = |v: Pixels| {
                let nearest = (f32::from(v) * 4.).round() / 4.;
                assert!(expected(f32::from(v), nearest));
                nearest
            };
            area(
                tidy(a.left()),
                tidy(a.top()),
                tidy(a.right()),
                tidy(a.bottom()),
            )
        })
        .collect()
}

#[test]
fn glass_coverage_follows_the_outline_in_row_order() {
    let sample = Sample(vec![
        std::iter::once(16. ..88.).collect(),
        std::iter::once(0. ..60.).collect(),
        vec![0. ..20., 40. ..60.],
        std::iter::once(0. ..60.).collect(),
        Vec::new(),
        std::iter::once(0. ..10.).collect(),
    ]);
    let everything = area(-100., -100., 200., 200.);
    assert_eq!(
        painted(&sample, 0..6, everything),
        [
            area(16., 1.5, 88., 24.),
            area(0., 24., 60., 48.),
            // The hole between two spans stays empty.
            area(0., 48., 20., 72.),
            area(40., 48., 60., 72.),
            area(0., 72., 60., 94.5),
            area(0., 121.5, 10., 142.5),
        ]
    );
}

#[test]
fn coverage_is_clipped_on_both_axes_without_the_overscan() {
    let sample = Sample(vec![std::iter::once(0. ..500.).collect(); 6]);
    let mask = area(20.25, 30., 40.5, 80.);
    assert_eq!(
        painted(&sample, 1..4, mask),
        // Rows that look alike inside the mask share one rectangle.
        [area(20.25, 30., 40.5, 80.)]
    );
    assert!(painted(&sample, 1..4, area(600., 30., 640., 80.)).is_empty());
}

#[test]
fn glass_cost_follows_visible_shapes_rather_than_rows() {
    let mask = area(0., 0., 400., 200. * HEIGHT);
    let equal = Sample(vec![std::iter::once(-50. ..900.).collect(); 200]);
    assert_eq!(painted(&equal, 0..200, mask).len(), 1);
    let split = Sample(vec![vec![0. ..40., 80. ..120., 160. ..200.]; 200]);
    assert_eq!(
        painted(&split, 0..200, mask),
        [
            area(0., 1.5, 40., 4798.5),
            area(80., 1.5, 120., 4798.5),
            area(160., 1.5, 200., 4798.5),
        ]
    );
}

#[test]
fn equal_spans_share_glass_coverage_only_while_they_touch() {
    let sample = Sample(vec![
        vec![0. ..40., 80. ..120.],
        vec![0. ..40., 60. ..70., 80. ..120.],
        vec![0. ..40., 80. ..100.],
        vec![80. ..100.],
        vec![0. ..40., 80. ..100.],
    ]);
    assert_eq!(
        painted(&sample, 0..5, area(-10., -10., 200., 200.)),
        [
            area(0., 1.5, 40., 70.5),
            area(80., 1.5, 120., 48.),
            area(60., 25.5, 70., 46.5),
            area(80., 48., 100., 118.5),
            // The left span ended above, so its return is a new shape.
            area(0., 97.5, 40., 118.5),
        ]
    );
    // The mask makes the wider and narrower right spans equal.
    assert_eq!(
        painted(&sample, 0..5, area(20., 10., 90., 100.)),
        [
            area(20., 10., 40., 70.5),
            area(80., 10., 90., 100.),
            area(60., 25.5, 70., 46.5),
            area(20., 97.5, 40., 100.),
        ]
    );
}

#[test]
fn native_paths_keep_device_scale_and_window_place() {
    let sample = Sample(vec![
        std::iter::once(0. ..60.).collect(),
        std::iter::once(0. ..60.5).collect(),
    ]);
    let loops = selection(&sample, 2, 0..2, 0. ..100., 0..1);
    let origin = point(px(10.25), px(20.));
    for (scale, path) in [
        (1., trace(PathBuilder::fill(), &loops, origin)),
        (2., trace(PathBuilder::fill(), &loops, origin)),
    ] {
        let mask = ContentMask {
            bounds: area(0., 0., 200., 200.),
        };
        let path = path.build().expect("rounded outline");
        let painted = PaintedPath::new(path, scale, mask, rgb(0).into());
        let (mut paints, mut curves, mut tiles) = (Vec::new(), Vec::new(), Vec::new());
        painted.append_to(&mut paints, &mut curves, &mut tiles);
        assert!(!curves.is_empty() && !tiles.is_empty());
        let bounds = paints[0].bounds;
        for (edge, expected) in [
            (bounds.left(), 10.25),
            (bounds.top(), 21.5),
            (bounds.right(), 70.75),
            (bounds.bottom(), 66.5),
        ] {
            assert!((f64::from(edge) - expected * f64::from(scale)).abs() < 0.01);
        }
    }
    trace(PathBuilder::stroke(px(1.)), &loops, origin)
        .build()
        .expect("high contrast outline");
}

#[test]
fn caret_takes_whole_device_pixels_of_one_width() {
    let row = Sample(Vec::new()).row(0);
    for (scale, width) in [(1., 2.), (1.25, 3.), (1.5, 3.), (2., 4.)] {
        for step in 0..8 {
            let stop = Stop {
                position: Position {
                    byte: 0,
                    side: Side::Next,
                },
                x: 10. + step as f32 * 0.125,
                direction: Direction::Ltr,
            };
            let origin = point(px(3.5), px(7.));
            let bounds = snapped(row.caret(stop), origin, scale);
            for edge in [bounds.left(), bounds.right(), bounds.top(), bounds.bottom()] {
                let device = f32::from(edge) * scale;
                assert!((device - device.round()).abs() < 0.001);
            }
            assert!((f32::from(bounds.size.width) * scale - width).abs() < 0.001);
            let center = 3.5 + stop.x;
            assert!((f32::from(bounds.center().x) - center).abs() <= 1. / scale);
        }
    }
}

#[test]
fn inactive_notes_are_grey_and_high_contrast_adds_ink() {
    for (scheme, away) in [
        (ColorScheme::Light, 0xe2e2e2),
        (ColorScheme::Dark, 0x3a3a3a),
    ] {
        let p = Palette::for_scheme(scheme);
        assert_eq!(highlight(p, true), p.selection);
        assert_eq!(highlight(p, false), away);
        assert_eq!(outline(p), None);
        let strong = Palette::new(Theme {
            scheme,
            borders: BorderPolicy::HighContrast,
            ..Theme::default()
        });
        assert_eq!(outline(strong), Some(strong.ink));
        assert_eq!(highlight(strong, false), away);
        assert_ne!(strong.accent, p.accent);
    }
}

#[test]
fn compact_spans_refit_square_corners_with_independent_radii() {
    let sample = Sample(vec![vec![2. ..4., 8. ..36.]]);
    let loops = selection(&sample, 1, 0..1, 0. ..80., 0..1);
    let fitted = fit_rows(&loops, 0.5..15.);
    assert_eq!(fitted.len(), 2);
    for turns in &fitted {
        let arc = turns[0];
        let [left, top] = corner(&arc);
        assert_eq!(top, 0.5);
        assert_eq!(corner(&turns[2])[1], 15.);
        assert_eq!(arc.center[1] - top, 4.);
        assert_eq!(arc.center[0] - left, if left == 2. { 1. } else { 4. });
    }
    let inside = inset(&fitted);
    assert!(inside.iter().flatten().all(|arc| {
        let [_, y] = corner(arc);
        (1.5..=14.).contains(&y)
    }));
}

#[test]
fn tilted_glass_slices_follow_the_axis_and_stay_disjoint_inside_the_mask() {
    let bounds = area(4., 0., 6., 24.);
    let [a, b] = axis(bounds, 0.18);
    assert!(a.x > b.x);
    let mask = area(2., 2., 8., 21.);
    let mut parts = Vec::new();
    capsule_coverage(a, b, px(1.), mask, 2., |part| parts.push(part));
    assert!(parts.len() > 2 && parts.len() <= 64);
    assert!(parts.iter().all(|part| *part == part.intersect(&mask)));
    assert!(
        parts
            .windows(2)
            .all(|pair| pair[0].bottom() <= pair[1].top())
    );
    assert!(parts[0].center().x > parts.last().expect("end").center().x);
}

#[test]
fn travel_keeps_the_final_device_offset_and_compact_ends_inside() {
    let goal = Caret {
        left: -1.,
        top: -1.,
        width: 2.,
        height: 17.5,
    };
    let stop = area(0., -1., 2., 16.5);
    let pose = Pose {
        caret: Caret { left: 3., ..goal },
        angle: 0.,
        opacity: 1.,
    };
    let bounds = placed(pose, goal, stop, 2., Some(px(0.5)..px(15.)));
    assert_eq!(bounds, area(4., 0.5, 6., 15.));
    let tilted = placed(Pose { angle: 0.1, ..pose }, goal, stop, 2., None);
    assert_eq!(tilted, area(4., -1., 6., 16.5));
}

#[test]
fn withdrawal_covers_deleted_rows_without_consulting_the_new_layout() {
    let sample = Sample(vec![
        vec![],
        vec![8. ..36., 52. ..80.],
        vec![8. ..60., 72. ..80.],
    ]);
    let loops = selection(&sample, 3, 0..3, 0. ..100., 0..1);
    let mask = area(0., 0., 100., 63.);
    let parts = outline_coverage(&loops, mask);
    assert!(parts.iter().any(|area| area.bottom() == px(63.)));
    for (i, part) in parts.iter().enumerate() {
        assert!(
            parts[..i]
                .iter()
                .all(|other| part.intersect(other).is_empty())
        );
    }
    let covered = |x, y| parts.iter().any(|area| area.contains(&point(px(x), px(y))));
    assert!(covered(14., 32.) && covered(48., 55.));
    assert!(!covered(48., 32.) && !covered(68., 55.));
}
