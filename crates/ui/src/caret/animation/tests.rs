use super::*;
use gpui::{point, size};
use pell_design::caret::{Direction, Position, Row, RowId, Side, Stop};

fn view() -> View {
    let bounds = Bounds::new(Default::default(), size(px(120.), px(60.)));
    View {
        viewport: bounds.size,
        bounds,
        clip: bounds,
        scroll: Point::default(),
        height: px(20.),
        font: px(14.),
        scale: 2.,
    }
}

fn target_at(row: usize, x: f32) -> Target {
    Target {
        head: Some(Head {
            row: Row {
                id: RowId { block: 1, row },
                top: 0.,
                bottom: 20.,
                ascent: 13.,
                descent: 3.,
                baseline: 15.,
                font_size: 14.,
                direction: Direction::Ltr,
            },
            stop: Stop {
                x,
                direction: Direction::Ltr,
                position: Position {
                    byte: row,
                    side: Side::Next,
                },
            },
            advance: 7.,
        }),
        selection: Selected::default(),
        active: true,
    }
}

#[test]
fn deadlines_are_bounded_and_late_samples_use_one_frame() {
    let now = Duration::from_secs(2);
    assert_eq!(
        delay(Wake::At(Duration::MAX), now),
        Some(Duration::from_secs(60))
    );
    assert_eq!(
        delay(Wake::At(now + Duration::from_millis(8)), now),
        Some(Duration::from_millis(8))
    );
    assert_eq!(delay(Wake::At(now), now), None);
    assert_eq!(delay(Wake::At(Duration::ZERO), now), None);
    assert_eq!(delay(Wake::Frame, now), None);
}

#[test]
fn replacement_and_retirement_revoke_queued_generations() {
    let window = Slot::default();
    let first = Rc::new(RefCell::new(State::default()));
    let other = Rc::new(RefCell::new(State::default()));
    let arm = |mount: &Rc<RefCell<State>>| {
        window.claim(mount);
        let ticket = Rc::new(Cell::new(true));
        let queued = Rc::downgrade(&ticket);
        mount.borrow_mut().pending = Some(Pending {
            wake: Wake::Frame,
            ticket,
            _timer: None,
        });
        queued
    };
    let a = arm(&first);
    window.claim(&first);
    assert!(a.upgrade().is_some());
    let b = arm(&other);
    assert!(a.upgrade().is_none());
    let field = Animation {
        mount: RefCell::new(Rc::downgrade(&other)),
    };
    field.cancel();
    assert!(b.upgrade().is_none());
    let c = arm(&first);
    drop(first);
    assert!(c.upgrade().is_none());
}

#[test]
fn same_target_samples_scroll_preserves_pace_and_resize_resets_it() {
    let mut state = State::default();
    let mut view = view();
    let prefs = Preferences::default();
    let mut step = |view, change, row, x, ms| {
        let now = Duration::from_millis(ms);
        let cause = state.prepare(view, prefs, change);
        if let Some(cause) = cause {
            state.motion.update(target_at(row, x), cause, now);
        }
        let drawn = state.motion.sample(now);
        (cause, drawn.caret.expect("visible").caret.left)
    };
    assert_eq!(step(view, Change::Same, 0, 4., 0).1, 3.);
    assert!(step(view, Change::Navigate, 1, 60., 10).1 < 59.);
    assert_eq!(step(view, Change::Same, 1, 60., 20).0, None);
    view.scroll = point(px(0.), px(20.));
    assert_eq!(step(view, Change::Navigate, 2, 20., 30).1, 19.);
    assert_eq!(step(view, Change::Navigate, 3, 80., 40).1, 79.);
    view.bounds.size.width += px(1.);
    assert_eq!(step(view, Change::Navigate, 4, 10., 50).1, 9.);
    assert!(step(view, Change::Navigate, 5, 90., 60).1 < 89.);
    assert_eq!(step(view, Change::Snap, 6, 12., 70).1, 11.);
}

#[test]
fn rest_revokes_wakes_and_restarts_from_the_last_solid_position() {
    use pell_design::caret::motion::{Edit, Reflow};
    let mut state = State::default();
    let mut view = view();
    let prefs = Preferences::default();
    let ms = Duration::from_millis;
    state.draw(view, prefs, Change::Same, ms(0), || target_at(0, 10.));
    let edit = Change::Edit(
        Edit {
            removed: 0,
            inserted: 3,
            line_break: false,
            reflow: Some(Reflow {
                before: [10., 0.],
                after: [60., 0.],
                rows: 1,
                right_to_left: false,
            }),
        },
        Placement::default(),
    );
    let moving = state.draw(view, prefs, edit, ms(10), || target_at(1, 60.));
    assert!(moving.settle.is_some());
    for (tick, wake) in [
        (20, Wake::Frame),
        (30, Wake::At(ms(800))),
        (2000, Wake::Frame),
    ] {
        let ticket = Rc::new(Cell::new(true));
        let stale = Rc::downgrade(&ticket);
        state.pending = Some(Pending {
            wake,
            ticket,
            _timer: None,
        });
        view.scroll.x += px(1.);
        let still = state.draw(view, prefs, Change::Rest, ms(tick), || target_at(1, 50.));
        assert!(stale.upgrade().is_none());
        assert!(state.placement.is_none() && still.ghost.is_none() && still.settle.is_none());
        let pose = still.caret.expect("resting caret");
        assert_eq!(
            (pose.caret.left, pose.angle, pose.opacity, still.wake),
            (49., 0., 1., Wake::Idle)
        );
    }
    let live = state.draw(view, prefs, Change::Navigate, ms(5000), || {
        target_at(2, 90.)
    });
    let pose = live.caret.expect("resumed caret");
    assert!(pose.caret.left >= 49. && pose.caret.left < 89.);
    assert_eq!(pose.opacity, 1.);
    assert_eq!(
        state
            .motion
            .sample(ms(5499))
            .caret
            .expect("solid restart interval")
            .opacity,
        1.
    );
    let quiet = Preferences {
        blink: false,
        reduced_motion: true,
        ..prefs
    };
    state.draw(view, quiet, Change::Rest, ms(6000), || target_at(2, 90.));
    let live = state.draw(view, quiet, Change::Navigate, ms(6010), || {
        target_at(3, 10.)
    });
    assert_eq!(
        (
            live.caret.expect("reduced-motion caret").caret.left,
            live.wake
        ),
        (9., Wake::Idle)
    );
}

#[test]
fn preference_changes_cancel_travel_and_idle_needs_no_frame() {
    let mut state = State::default();
    for (i, prefs) in [
        Preferences::default(),
        Preferences {
            blink: false,
            ..Default::default()
        },
        Preferences {
            reduced_motion: true,
            ..Default::default()
        },
    ]
    .into_iter()
    .enumerate()
    {
        let now = Duration::from_secs(i as u64);
        let cause = state
            .prepare(view(), prefs, Change::Same)
            .expect("preference");
        state
            .motion
            .update(target_at(i, i as f32 * 25.), cause, now);
        let drawn = state.motion.sample(now);
        assert_eq!(drawn.caret.expect("caret").caret.left, i as f32 * 25. - 1.);
        assert_eq!(drawn.wake == Wake::Idle, !prefs.blink);
    }
    let idle = state.motion.sample(Duration::from_secs(70));
    assert_eq!(idle.wake, Wake::Idle);
    assert_eq!(idle.caret.expect("solid").opacity, 1.);
}
