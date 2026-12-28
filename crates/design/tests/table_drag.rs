use pell_design::table::{Columns, GUTTER, RowDrag, RowMove, Scroll, Viewport};
use std::time::Duration;

const VIEW: Viewport = Viewport {
    row_numbers: true,
    width: 420.,
    height: 341.,
    records: 100,
    compact: false,
    header: true,
    pins: 1,
};
const TICK: Duration = Duration::from_millis(100);
fn allowed(_: usize) -> bool {
    true
}

#[test]
fn only_an_eligible_primary_body_grip_captures() {
    let columns = Columns::new(&[100.; 6], 1.).expect("columns");
    let grid = columns.layout(VIEW, Scroll::default());
    let mut drag = RowDrag::default();
    assert_eq!(drag.press(&grid, 0., 48., true, allowed), None);
    assert_eq!(drag.press(&grid, GUTTER, 49., true, allowed), None);
    assert_eq!(drag.press(&grid, 0., 49., false, allowed), None);
    assert_eq!(drag.press(&grid, 0., 49., true, |_| false), None);
    assert_eq!(drag.press(&grid, GUTTER - 0.1, 49., true, allowed), Some(1));
    assert_eq!(drag.press(&grid, 0., 97., true, allowed), None);
    assert_eq!(drag.captured(), Some(1));
    assert_eq!(drag.update(&grid, 52., true, TICK, allowed), None);
    assert_eq!(drag.release(&grid, 52., true, allowed), None);
    assert_eq!(drag.captured(), None);
}

#[test]
fn compact_lift_reverses_and_release_uses_the_last_pointer_once() {
    let columns = Columns::new(&[100.; 6], 1.25).expect("columns");
    let view = Viewport {
        compact: true,
        header: false,
        ..VIEW
    };
    let grid = columns.layout(
        view,
        Scroll {
            offset: 4.,
            ..Scroll::default()
        },
    );
    let mut drag = RowDrag::default();
    assert_eq!(drag.press(&grid, 0., 124., true, allowed), Some(2));
    for (y, top, to) in [(128., 101., 2), (160., 133., 3), (94., 67., 1)] {
        let p = drag
            .update(&grid, y, true, Duration::ZERO, allowed)
            .expect("lift");
        assert_eq!(p.top, top);
        assert_eq!(p.movement, RowMove { from: 2, to });
    }
    assert_eq!(
        drag.release(&grid, 47., true, allowed),
        Some(RowMove { from: 2, to: 0 })
    );
    assert_eq!(drag.release(&grid, 47., true, allowed), None);
}

#[test]
fn rejected_drops_consume_the_capture() {
    let columns = Columns::new(&[100.; 6], 1.).expect("columns");
    let grid = columns.layout(VIEW, Scroll::default());
    let lifted = || {
        let mut drag = RowDrag::default();
        drag.press(&grid, 1., 87., true, allowed);
        drag.update(&grid, 127., true, TICK, allowed).expect("lift");
        drag
    };
    let mut drag = lifted();
    drag.cancel();
    assert_eq!(drag.release(&grid, 127., true, allowed), None);
    for (y, inside, current) in [
        (87., true, true),
        (127., false, true),
        (127., true, false),
        (f32::NAN, true, true),
    ] {
        let mut drag = lifted();
        assert_eq!(drag.release(&grid, y, inside, |_| current), None);
        assert_eq!(drag.captured(), None);
    }
    let resized = columns.layout(
        Viewport {
            height: 417.,
            ..VIEW
        },
        grid.scroll(),
    );
    for (layout, down, current) in [
        (&resized, true, true),
        (&grid, false, true),
        (&grid, true, false),
    ] {
        let mut drag = lifted();
        assert_eq!(drag.update(layout, 127., down, TICK, |_| current), None);
        assert_eq!(drag.release(&grid, 127., true, allowed), None);
    }
}

#[test]
fn starting_in_either_zone_requires_exit_or_eight_points_toward_the_edge() {
    let columns = Columns::new(&[100.; 6], 1.).expect("columns");
    let scroll = Scroll {
        record: 20,
        offset: 0.,
        x: 50.,
    };
    let grid = columns.layout(VIEW, scroll);
    for (start, direction) in [(61., -1.), (261., 1.)] {
        let mut drag = RowDrag::default();
        drag.press(&grid, 1., start, true, allowed);
        let mut sample = |d: f32| {
            drag.update(&grid, start + d * direction, true, TICK, allowed)
                .expect("lift")
                .scroll
        };
        assert_eq!(sample(-6.), scroll);
        assert_eq!(sample(7.), scroll);
        let moved = sample(8.);
        assert_ne!(moved, scroll);
        assert_eq!(moved.x, scroll.x);
        drag.cancel();
        drag.press(&grid, 1., start, true, allowed);
        drag.update(&grid, 137., true, TICK, allowed);
        assert_ne!(
            drag.update(&grid, start, true, TICK, allowed)
                .expect("return")
                .scroll,
            scroll
        );
    }
}

#[test]
fn edge_velocity_is_elapsed_time_based_and_clamped_at_both_ends() {
    let columns = Columns::new(&[100.; 6], 1.).expect("columns");
    for (y, distance, end) in [(-10., -840., 1), (251., 240., 99), (317., 840., 99)] {
        for hz in [60, 120] {
            let mut scroll = Scroll {
                record: 40,
                ..Scroll::default()
            };
            let mut drag = RowDrag::default();
            drag.press(&columns.layout(VIEW, scroll), 1., 97., true, allowed);
            let tick = Duration::from_secs_f64(1. / f64::from(hz));
            for _ in 0..hz {
                let grid = columns.layout(VIEW, scroll);
                scroll = drag
                    .update(&grid, y, true, tick, allowed)
                    .expect("tick")
                    .scroll;
            }
            let actual = (scroll.record as f32 - 40.) * 32. + scroll.offset;
            assert!((actual - distance).abs() < 0.01);
            let grid = columns.layout(VIEW, scroll);
            let p = drag
                .update(&grid, y, true, Duration::from_secs(10), allowed)
                .expect("end");
            assert_eq!(p.movement.to, end);
            assert_eq!(p.top, if end == 1 { 46. } else { 209. });
        }
    }
}

#[test]
fn edge_lifts_keep_the_grab_and_return_to_the_same_slot() {
    let columns = Columns::new(&[100.; 6], 1.).expect("columns");
    for (offset, start, from, top, direction) in
        [(0., 261., 26, 241., 1.), (24., 53., 20, 25., -1.)]
    {
        let scroll = Scroll {
            record: 20,
            offset,
            x: 50.,
        };
        let grid = columns.layout(VIEW, scroll);
        for reverse in [false, true] {
            let mut drag = RowDrag::default();
            assert_eq!(drag.press(&grid, 1., start, true, allowed), Some(from));
            if reverse {
                let away = drag.update(&grid, 157., true, TICK, allowed).expect("away");
                assert_ne!(away.movement.to, from);
            }
            // Reversing arms scrolling. Sample the return before the next tick.
            let elapsed = if reverse { Duration::ZERO } else { TICK };
            let y = start + direction * 4.;
            let p = drag.update(&grid, y, true, elapsed, allowed).expect("lift");
            assert_eq!(p.scroll, scroll);
            assert_eq!(p.top, top + direction * 4.);
            assert_eq!(p.movement, RowMove { from, to: from });
            assert_eq!(drag.release(&grid, y, true, allowed), None);
        }
    }
}

#[test]
fn scrolling_from_a_clipped_grab_keeps_the_drop_in_the_painted_rows() {
    let columns = Columns::new(&[100.; 6], 1.).expect("columns");
    for (offset, start, y, elapsed, top, to) in [
        (24., 53., 45., TICK, 46., 19),
        (0., 261., 269., TICK, 209., 26),
        // A short tick keeps the source below the ordinary lift limit.
        (8., 331., 339., Duration::from_secs_f64(1. / 120.), 322., 29),
    ] {
        let grid = columns.layout(
            VIEW,
            Scroll {
                record: 20,
                offset,
                x: 50.,
            },
        );
        for reverse in [false, true] {
            let mut drag = RowDrag::default();
            let from = drag.press(&grid, 1., start, true, allowed).expect("grip");
            let p = drag.update(&grid, y, true, elapsed, allowed).expect("edge");
            let scrolled = columns.layout(VIEW, p.scroll);
            assert_ne!(p.scroll, grid.scroll());
            assert_eq!(p.top, top);
            assert_eq!(p.movement.to, to);
            assert!(scrolled.rows().contains(&to));
            let (y, p) = if reverse {
                let back = if y < start { 317. } else { 10. };
                (
                    back,
                    drag.update(&scrolled, back, true, TICK, allowed)
                        .expect("reverse"),
                )
            } else {
                (y, p)
            };
            let painted = columns.layout(VIEW, p.scroll);
            assert!(painted.rows().contains(&p.movement.to));
            assert_eq!(
                drag.release(&painted, y, true, allowed),
                (from != p.movement.to).then_some(p.movement)
            );
        }
    }
}
