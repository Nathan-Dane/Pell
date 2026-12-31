use super::*;
use pell_design::caret::motion::{Cause, Motion, Selected, Target};
use std::time::Duration;

fn empty() -> Target {
    Target {
        head: None,
        selection: Selected::default(),
        active: true,
    }
}

fn replacement() -> Cause {
    Cause::Edit(Edit {
        removed: 0,
        inserted: 3,
        line_break: true,
        reflow: Some(Reflow {
            before: [24., 0.],
            after: [8., 20.],
            rows: 2,
            right_to_left: false,
        }),
    })
}

#[test]
fn underline_and_glyphs_follow_the_same_bounded_cluster_shift() {
    let mut motion = Motion::default();
    motion.update(empty(), Cause::Navigate, Duration::ZERO);
    motion.update(empty(), replacement(), Duration::ZERO);
    let shifts = Shifts {
        placement: &Placement {
            first: 3,
            bytes: 42..45,
            ..Default::default()
        },
        settling: motion.sample(Duration::ZERO).settle.expect("reflow"),
    };
    assert_eq!(shifts.at(3, 41), None);
    assert_eq!(shifts.at(3, 42).expect("first").x, -5.);
    assert_eq!(shifts.at(4, 44).expect("inserted").opacity, 0.);
    assert_eq!(shifts.at(4, 45).expect("tail").x, 14.);
    assert!(shifts.at(5, 48).expect("below").y < 0.);
    assert!(shifts.affects(8));
    assert!(!shifts.affects(9));
    assert_eq!(shifts.at(9, 60), None);
}

#[test]
fn composition_or_the_next_small_edit_ends_settle_immediately() {
    for interrupt in [
        Cause::Compose,
        Cause::Edit(Edit {
            removed: 0,
            inserted: 1,
            line_break: false,
            reflow: None,
        }),
    ] {
        let mut motion = Motion::default();
        motion.update(empty(), Cause::Navigate, Duration::ZERO);
        motion.update(empty(), replacement(), Duration::ZERO);
        let now = Duration::from_millis(20);
        assert!(motion.sample(now).settle.is_some());
        motion.update(empty(), interrupt, now);
        let frame = motion.sample(now);
        assert!(frame.settle.is_none() && frame.ghost.is_none());
    }
}
