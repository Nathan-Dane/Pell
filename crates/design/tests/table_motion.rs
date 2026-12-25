use pell_design::table::{
    RowMove,
    motion::{Gutter, GutterMotion, Neighbour, RowTop, Time},
};
use std::time::Duration;

fn at(ms: u64) -> Time {
    Time::At(Duration::from_millis(ms))
}

fn close(actual: f32, expected: f32) {
    assert!((actual - expected).abs() < 0.0001, "{actual} vs {expected}");
}

#[test]
fn number_and_grip_have_independent_ease_out_fades() {
    let mut gutter = GutterMotion::default();
    let first = gutter.update(Gutter::RowHover, at(0));
    assert_eq!((first.number, first.grip), (1., 0.));
    assert!(first.needs_frame);
    close(
        gutter.update(Gutter::RowHover, at(55)).number,
        1. - 0.684644,
    );
    close(
        gutter.update(Gutter::RowHover, at(65)).grip,
        0.48 * 0.684644,
    );
    let late = gutter.update(Gutter::RowHover, at(110));
    assert_eq!(late.number, 0.);
    assert!(late.grip < 0.48 && late.needs_frame);
    let done = gutter.update(Gutter::RowHover, at(130));
    assert_eq!(done.grip, 0.48);
    assert!(!done.needs_frame);

    gutter.update(Gutter::Grip, at(140));
    let reverse = gutter.update(Gutter::Number, at(205));
    close(reverse.grip, 0.48 + 0.52 * 0.684644);
    assert_eq!(reverse.number, 0.);
    let done = gutter.update(Gutter::Number, at(335));
    assert_eq!((done.number, done.grip), (1., 0.));
    assert!(!done.needs_frame);
}

#[test]
fn only_crossed_neighbours_step_one_row_even_at_distant_indices() {
    let last = usize::MAX - 1;
    for (from, to, step) in [(0, last, -30.), (last, 0, 30.)] {
        let movement = Some(RowMove { from, to });
        let mut row = Neighbour::default();
        assert!(!row.offset(from, movement, 30., at(0)).needs_frame);
        assert!(row.offset(to, movement, 30., at(0)).needs_frame);
        close(
            row.offset(to, movement, 30., at(100)).pixels,
            step * 0.94608,
        );
        assert!(row.offset(to, movement, 30., at(199)).needs_frame);
        let done = row.offset(to, movement, 30., at(200));
        assert_eq!(done.pixels, step);
        assert!(!done.needs_frame);
        assert_eq!(row.offset(to, None, 30., at(210)).pixels, step);
        assert_eq!(row.offset(to, None, 30., at(410)).pixels, 0.);
    }
}

#[test]
fn reversal_samples_the_current_displacement_between_frames() {
    let mut row = Neighbour::default();
    let crossed = Some(RowMove { from: 4, to: 8 });
    let uncrossed = Some(RowMove { from: 4, to: 5 });
    row.offset(6, crossed, 32., at(10));
    let reverse = row.offset(6, uncrossed, 32., at(110));
    close(reverse.pixels, -32. * 0.94608);
    let back = row.offset(6, crossed, 32., at(210));
    close(back.pixels, reverse.pixels * (1. - 0.94608));
    assert_eq!(row.offset(6, crossed, 32., at(410)).pixels, -32.);
}

#[test]
fn slot_and_landing_glide_from_local_tops_and_stop() {
    for (mut top, duration) in [(RowTop::slot(24.5), 160), (RowTop::landing(24.5), 200)] {
        assert_eq!(top.update(56.5, at(0)).pixels, 24.5);
        let halfway = top.update(56.5, at(duration / 2));
        close(halfway.pixels, 24.5 + 32. * 0.94608);
        let reverse = top.update(12., at(duration / 2));
        assert_eq!(reverse.pixels, halfway.pixels);
        let end = duration / 2 + duration;
        assert!(top.update(12., at(end - 1)).needs_frame);
        let done = top.update(12., at(end));
        assert_eq!(done.pixels, 12.);
        assert!(!done.needs_frame);
        assert!(!top.update(12., at(500)).needs_frame);
    }
}

#[test]
fn instant_settles_active_motion_without_resuming_it() {
    let mut gutter = GutterMotion::default();
    gutter.update(Gutter::Grip, at(0));
    let held = gutter.update(Gutter::Grip, Time::Instant);
    assert_eq!((held.number, held.grip), (0., 1.));
    assert!(!held.needs_frame);
    let mut slot = RowTop::slot(40.);
    slot.update(72., at(0));
    let reset = slot.update(20., Time::Instant);
    assert_eq!(reset.pixels, 20.);
    assert!(!reset.needs_frame);
    assert!(!slot.update(20., at(30)).needs_frame);
}

#[test]
fn matching_times_agree_at_sixty_and_one_hundred_twenty_hz() {
    fn samples(hz: u32) -> Vec<f32> {
        let mut slot = RowTop::slot(32.);
        let mut positions = Vec::new();
        for frame in 0..=hz / 2 {
            let time = Duration::from_secs_f64(f64::from(frame) / f64::from(hz));
            let target = if frame < hz / 10 { 128. } else { 64. };
            let sample = slot.update(target, Time::At(time));
            if frame.is_multiple_of(hz / 60) {
                positions.push(sample.pixels);
            }
        }
        positions
    }
    assert_eq!(samples(60), samples(120));
}
