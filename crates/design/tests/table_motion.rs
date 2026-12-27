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
fn grip_fades_in_and_disappears_immediately_on_exit() {
    let mut gutter = GutterMotion::default();
    let first = gutter.update(Gutter::RowHover, at(0));
    assert_eq!(first.grip, 0.);
    assert!(first.needs_frame);
    close(
        gutter.update(Gutter::RowHover, at(65)).grip,
        0.48 * 0.684644,
    );
    let done = gutter.update(Gutter::RowHover, at(130));
    assert_eq!(done.grip, 0.48);
    assert!(!done.needs_frame);
    gutter.update(Gutter::Grip, at(140));
    close(
        gutter.update(Gutter::Grip, at(205)).grip,
        0.48 + 0.52 * 0.684644,
    );
    let exit = gutter.update(Gutter::Number, at(206));
    assert_eq!(exit.grip, 0.);
    assert!(!exit.needs_frame);
}

#[test]
fn only_crossed_neighbours_step_one_row_even_at_distant_indices() {
    let last = usize::MAX - 1;
    for (from, to, step) in [(0, last, -30.), (last, 0, 30.)] {
        let movement = Some(RowMove { from, to });
        let mut row = Neighbour::default();
        assert!(!row.offset(from, movement, 30., at(0)).needs_frame);
        assert!(row.offset(to, movement, 30., at(0)).needs_frame);
        close(row.offset(to, movement, 30., at(64)).pixels, step * 0.875);
        assert!(row.offset(to, movement, 30., at(127)).needs_frame);
        let done = row.offset(to, movement, 30., at(128));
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
    let reverse = row.offset(6, uncrossed, 32., at(74));
    close(reverse.pixels, -32. * 0.875);
    let back = row.offset(6, crossed, 32., at(138));
    close(back.pixels, reverse.pixels * (1. - 0.875));
    assert_eq!(row.offset(6, crossed, 32., at(410)).pixels, -32.);
}

#[test]
fn slot_and_landing_glide_from_local_tops_and_stop() {
    for (mut top, duration) in [(RowTop::slot(24.5), 100), (RowTop::landing(24.5), 128)] {
        assert_eq!(top.update(56.5, at(0)).pixels, 24.5);
        let halfway = top.update(56.5, at(duration / 2));
        close(halfway.pixels, 24.5 + 32. * 0.875);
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
    assert_eq!(held.grip, 1.);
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

#[test]
fn short_lift_reverses_from_the_last_painted_level() {
    use pell_design::table::motion::Elevation;
    let mut elevation = Elevation::default();
    assert_eq!(elevation.lift(at(0)), 0.);
    let partial = elevation.lift(at(30));
    assert!(partial > 0. && partial < 1.);
    elevation.release();
    assert_eq!(elevation.settle(at(90)), partial);
    let mid = elevation.settle(at(190));
    assert!(mid > 0. && mid < partial);
    assert_eq!(elevation.settle(at(290)), 0.);
    assert_eq!(elevation.lift(Time::Instant), 1.);
    elevation.release();
    assert_eq!(elevation.settle(Time::Instant), 0.);
}

#[test]
fn free_end_trails_reverses_rebounds_and_rests() {
    use pell_design::table::motion::Sway;
    let mut row = Sway::default();
    assert!(!row.update(10., at(0)).needs_frame);
    close(row.update(40., at(16)).pixels, -16.);
    let mut direct = Sway::default();
    direct.update(10., at(0));
    direct.update(40., at(16));
    for ms in [24, 32, 48, 64, 80] {
        row.update(40., at(ms));
    }
    let rebound = row.update(40., at(184)).pixels;
    close(rebound, direct.update(40., at(184)).pixels);
    assert!(rebound > 0. && rebound < 1.5);
    assert!(!row.update(40., at(600)).needs_frame);
    close(row.update(400., at(616)).pixels, -16.);
    close(row.update(10., at(632)).pixels, 16.);
    assert!(!row.update(10., Time::Instant).needs_frame);
    close(row.update(100., at(650)).pixels, 0.);
}

#[test]
fn one_row_in_a_third_of_a_second_visibly_tilts_at_normal_refresh_rates() {
    use pell_design::table::motion::Sway;
    for hz in [60, 120] {
        let mut row = Sway::default();
        for frame in 0..=hz / 3 {
            let time = Duration::from_secs_f64(f64::from(frame) / f64::from(hz));
            let lag = row.update(96. * time.as_secs_f32(), Time::At(time)).pixels;
            if frame >= hz / 10 {
                assert!((-6. ..-3.).contains(&lag), "{hz} Hz, frame {frame}: {lag}");
            }
        }
    }
}
