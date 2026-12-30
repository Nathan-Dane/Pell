use super::super::{Direction, Position, RowId, Shaped, Side, Spans, selection};
use super::*;
use std::{cell::Cell, ops::Range};

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn close(actual: f32, expected: f32) {
    assert!((actual - expected).abs() < 0.01, "{actual} vs {expected}");
}

/// Native source metrics, 14 on 24. Identity is independent of position.
fn row(id: usize, top: f32, direction: Direction) -> Row {
    Row {
        id: RowId { block: 7, row: id },
        top,
        bottom: top + 24.,
        baseline: top + 16.,
        ascent: 11.,
        descent: 3.,
        font_size: 14.,
        direction,
    }
}

fn head(line: usize, x: f32) -> Head {
    Head {
        row: row(line, line as f32 * 24., Direction::Ltr),
        stop: Stop {
            position: Position {
                byte: line * 1000 + x as usize,
                side: Side::Next,
            },
            x,
            direction: Direction::Ltr,
        },
        advance: 8.4,
    }
}

fn resting(head: Head) -> Caret {
    head.row.caret(head.stop)
}

struct Page {
    direction: Direction,
    rows: Vec<Vec<(f32, f32)>>,
    outside: bool,
    probes: Cell<usize>,
}

impl Shaped for Page {
    fn row(&self, index: usize) -> Row {
        row(index, index as f32 * 24., self.direction)
    }

    fn stop(&self, _: usize, _: Position) -> Option<Stop> {
        None
    }

    fn nearest(&self, _: usize, _: f32) -> Option<Stop> {
        None
    }

    fn spans(&self, index: usize, _: Range<usize>, clip: Range<f32>) -> Spans {
        self.probes.set(self.probes.get() + 1);
        let intervals = self.rows[index]
            .iter()
            .map(|&(start, end)| start.max(clip.start)..end.min(clip.end))
            .collect();
        Spans {
            intervals,
            ..Spans::default()
        }
    }

    fn joins_outside(&self, _: usize, _: usize, _: Range<usize>, _: f32) -> bool {
        self.outside
    }
}

fn page(rows: &[&[(f32, f32)]]) -> Page {
    Page {
        direction: Direction::Ltr,
        rows: rows.iter().map(|row| row.to_vec()).collect(),
        outside: false,
        probes: Cell::new(0),
    }
}

const CLIP: Range<f32> = 0. ..400.;

impl Page {
    fn selected(&self) -> Selected {
        Selected::collect(self, self.rows.len(), 0..self.rows.len(), CLIP, 0..9)
    }

    fn loops(&self) -> Vec<Vec<Arc>> {
        selection(self, self.rows.len(), 0..self.rows.len(), CLIP, 0..9)
    }
}

fn target(head: Head, selection: Selected) -> Target {
    Target {
        head: Some(head),
        selection,
        active: true,
    }
}

fn caret_only(head: Head) -> Target {
    target(head, Selected::default())
}

fn placed(head: Head, now: Duration) -> Motion {
    let mut motion = Motion::default();
    motion.update(caret_only(head), Cause::Navigate, now);
    motion.sample(now);
    motion
}

fn selecting(head: Head, page: &Page, now: Duration) -> Motion {
    let mut motion = Motion::default();
    motion.update(target(head, page.selected()), Cause::Navigate, now);
    motion.sample(now);
    motion
}

fn pose(drawn: &Drawn) -> Pose {
    drawn.caret.expect("caret")
}

fn center(pose: Pose) -> f32 {
    pose.caret.left + pose.caret.width * 0.5
}

/// Left, top, right and bottom.
fn bounds(loops: &[Vec<Arc>]) -> [f32; 4] {
    loops.iter().flatten().flat_map(|a| [a.start, a.end]).fold(
        [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
        |[l, t, r, b], [x, y]| [l.min(x), t.min(y), r.max(x), b.max(y)],
    )
}

/// Left and right of the lowest row.
fn lowest(loops: &[Vec<Arc>]) -> [f32; 2] {
    let bottom = bounds(loops)[3];
    loops
        .iter()
        .flatten()
        .filter(|arc| arc.start[1] == bottom || arc.end[1] == bottom)
        .flat_map(|arc| [arc.start[0], arc.end[0]])
        .fold([f32::MAX, f32::MIN], |[l, r], x| [l.min(x), r.max(x)])
}

fn edit(removed: usize, inserted: usize) -> Edit {
    Edit {
        removed,
        inserted,
        line_break: false,
        reflow: None,
    }
}

/// When this part of the first cycle starts, after a change.
fn first(percent: u32) -> Duration {
    SOLID + CYCLE * percent / 100
}

/// Sample until rest, to check that motion always ends.
fn rest(motion: &mut Motion, mut now: Duration) -> Drawn {
    for _ in 0..200 {
        now += ms(8);
        let drawn = motion.sample(now);
        if drawn.wake != Wake::Frame {
            return drawn;
        }
    }
    panic!("still moving");
}

#[test]
fn irregular_frames_follow_one_curve() {
    for (cause, tau) in [
        (Cause::Edit(edit(0, 1)), TYPING),
        (Cause::Compose, TYPING),
        (Cause::Navigate, HORIZONTAL),
        (Cause::Edit(edit(0, 3)), HORIZONTAL),
    ] {
        for steps in [&[24_u64][..], &[1, 16, 7], &[8, 0, 8, 8]] {
            let mut motion = placed(head(0, 10.), ms(1000));
            motion.update(caret_only(head(0, 110.)), cause, ms(2000));
            let mut now = ms(2005);
            let first = pose(&motion.sample(now));
            close(center(first), 110. - 100. * (-FIRST_STEP / tau).exp());
            assert_eq!(first.angle, 0.);
            for &step in steps {
                now += ms(step);
                motion.sample(now);
            }
            let last = pose(&motion.sample(now));
            close(
                center(last),
                110. - 100. * (-(FIRST_STEP + 24.) / tau).exp(),
            );
            let drawn = rest(&mut motion, now);
            assert_eq!(pose(&drawn).caret, resting(head(0, 110.)));
        }
    }
}

#[test]
fn row_changes_lead_and_trail_then_reverse_from_the_drawn_pose() {
    let mut motion = placed(head(1, 50.), ms(1000));
    motion.update(caret_only(head(2, 50.)), Cause::Navigate, ms(2000));
    let first = pose(&motion.sample(ms(2000)));
    let start = resting(head(1, 50.));
    let bottom = start.top + 24. * (1. - (-FIRST_STEP / TRAILING).exp());
    let lead = start.top + start.height + 24. * (1. - (-FIRST_STEP / LEADING).exp());
    let extra = lead - bottom - start.height;
    close(
        first.caret.height,
        start.height + STRETCH * (extra / STRETCH).tanh(),
    );
    close(
        first.caret.top + first.caret.height * 0.5,
        (bottom + lead) * 0.5,
    );
    assert_eq!(first.angle, 0.);

    // A reversal alone changes the target, never the drawn position.
    motion.update(caret_only(head(1, 50.)), Cause::Pointer, ms(2000));
    let reversed = pose(&motion.sample(ms(2000)));
    close(
        reversed.caret.top + reversed.caret.height * 0.5,
        first.caret.top + first.caret.height * 0.5,
    );
    let drawn = rest(&mut motion, ms(2000));
    assert_eq!(pose(&drawn).caret, start);
}

#[test]
fn row_changes_below_150_ms_place_the_caret_and_selection() {
    let short = page(&[&[(10., 50.)], &[], &[]]);
    let long = page(&[&[(10., 90.)], &[(0., 70.)], &[]]);
    let longer = page(&[&[(10., 90.)], &[(0., 90.)], &[(0., 60.)]]);
    for (gap, instant) in [(149, true), (150, false), (151, false)] {
        let mut motion = placed(head(0, 10.), ms(1000));
        motion.update(caret_only(head(1, 10.)), Cause::Navigate, ms(2000));
        assert_eq!(motion.sample(ms(2000)).wake, Wake::Frame);
        motion.update(caret_only(head(2, 90.)), Cause::Navigate, ms(2000 + gap));
        let drawn = motion.sample(ms(2000 + gap));
        assert_eq!(pose(&drawn).caret == resting(head(2, 90.)), instant);
        assert_eq!(drawn.wake != Wake::Frame, instant);

        let mut motion = selecting(head(0, 50.), &short, ms(1000));
        motion.update(
            target(head(1, 70.), long.selected()),
            Cause::Navigate,
            ms(2000),
        );
        assert_ne!(motion.sample(ms(2000)).selection, long.loops());
        motion.update(
            target(head(2, 60.), longer.selected()),
            Cause::Navigate,
            ms(2000 + gap),
        );
        let drawn = motion.sample(ms(2000 + gap));
        assert_eq!(drawn.selection == longer.loops(), instant);
    }
}

#[test]
fn held_arrows_stay_placed_until_the_pace_drops() {
    let mut motion = placed(head(0, 50.), ms(1000));
    motion.update(caret_only(head(1, 50.)), Cause::Navigate, ms(2000));
    let mut now = ms(2000);
    for line in [2, 3, 4, 3, 2] {
        now += ms(33);
        motion.update(caret_only(head(line, 50.)), Cause::Navigate, now);
        let drawn = motion.sample(now);
        assert_eq!(pose(&drawn).caret, resting(head(line, 50.)));
        assert_eq!(drawn.wake, Wake::At(now + first(FADE_OUT)));
    }
    now += ms(150);
    motion.update(caret_only(head(1, 50.)), Cause::Navigate, now);
    assert_eq!(motion.sample(now).wake, Wake::Frame);

    // Repeating within one row still moves, and a drag may cross rows quickly.
    motion.update(caret_only(head(1, 60.)), Cause::Navigate, now + ms(33));
    assert_eq!(motion.sample(now + ms(33)).wake, Wake::Frame);
    motion.update(caret_only(head(2, 60.)), Cause::Pointer, now + ms(100));
    assert_eq!(motion.sample(now + ms(100)).wake, Wake::Frame);
}

#[test]
fn long_jumps_are_capped_in_reach_stretch_and_tilt() {
    let from = head(0, 0.);
    let to = head(400, 3000.);
    let mut motion = placed(from, ms(1000));
    motion.update(caret_only(to), Cause::Navigate, ms(2000));
    let goal = resting(to);
    let height = goal.height;
    assert_eq!(height, 17.5);
    let mut widest = 0_f32;
    let mut now = ms(2000);
    loop {
        let drawn = motion.sample(now);
        let pose = pose(&drawn);
        let dx = center(pose) - 3000.;
        let dy = pose.caret.top + pose.caret.height * 0.5 - goal.top - height * 0.5;
        assert!(dx.hypot(dy) <= REACH);
        assert!(pose.caret.height <= height + STRETCH);
        // The bottom leads to the right, which turns counterclockwise.
        assert!(pose.angle <= 0.);
        widest = widest.max(-pose.angle.to_degrees());
        if drawn.wake != Wake::Frame {
            assert_eq!(pose.caret, goal);
            break;
        }
        now += ms(4);
    }
    assert!(widest > 10. && widest < 12.2, "{widest}");
}

#[test]
fn short_trips_across_tilt_less() {
    for (characters, expected) in [
        (0., 1.),
        (2.5, 1.),
        (3.25, 0.775),
        (4., CALM),
        (8., CALM),
        (9.25, 0.775),
        (10.5, 1.),
        (80., 1.),
    ] {
        close(calm(characters), expected);
    }
}

fn blinking(preferences: Preferences) -> impl Fn(Duration) -> (f32, Wake) {
    move |at| {
        // Wakes count from the change too.
        let from = ms(1000);
        let (opacity, wake) = blink(from, from + at, preferences);
        let wake = match wake {
            Wake::At(at) => Wake::At(at - from),
            wake => wake,
        };
        (opacity, wake)
    }
}

#[test]
fn blink_uses_timers_between_fades() {
    let sample = blinking(Preferences::default());
    for at in [Duration::ZERO, ms(499), ms(1029)] {
        assert_eq!(sample(at), (1., Wake::At(ms(1030))));
    }
    let (opacity, wake) = sample(ms(1090));
    assert!(opacity > 0. && opacity < 1.);
    assert_eq!(wake, Wake::Frame);
    assert_eq!(sample(first(HIDDEN)), (0., Wake::At(first(FADE_IN))));
    let (opacity, wake) = sample(ms(1500));
    assert!(opacity > 0. && opacity < 1.);
    assert_eq!(wake, Wake::Frame);
    assert_eq!(sample(ms(1560)), (1., Wake::At(ms(2090))));
}

#[test]
fn a_repeated_target_keeps_the_blink_but_edits_and_resets_restart_it() {
    let mut motion = placed(head(0, 10.), ms(1000));
    let same = || caret_only(head(0, 10.));
    let hidden = ms(1000) + first(HIDDEN);
    motion.update(same(), Cause::Navigate, hidden);
    assert_eq!(pose(&motion.sample(hidden)).opacity, 0.);
    motion.update(same(), Cause::Edit(edit(1, 0)), hidden);
    let solid = Wake::At(hidden + first(FADE_OUT));
    let drawn = motion.sample(hidden);
    assert_eq!((pose(&drawn).opacity, drawn.wake), (1., solid));

    let later = hidden + first(HIDDEN);
    assert_eq!(pose(&motion.sample(later)).opacity, 0.);
    motion.preferences.reduced_motion = true;
    motion.cancel();
    motion.update(same(), Cause::Navigate, later);
    let drawn = motion.sample(later);
    let solid = Wake::At(later + first(PLAIN_OFF));
    assert_eq!((pose(&drawn).opacity, drawn.wake), (1., solid));
}

#[test]
fn blinking_ends_exactly_at_the_limit_even_in_mid_cycle() {
    let usual = Preferences::default();
    let end = Duration::from_secs(60);
    let before = end - Duration::from_nanos(1);
    // The 57th cycle would have faded later. Its timer moves to the end.
    assert_eq!(blinking(usual)(before), (1., Wake::At(end)));
    assert_eq!(blinking(usual)(end), (1., Wake::Idle));

    let limited = |limit: Duration, reduced_motion: bool| {
        blinking(Preferences {
            reduced_motion,
            blink_limit: Some(limit),
            ..usual
        })
    };
    for reduced in [false, true] {
        // While hidden, then during what would be a fade.
        let sample = limited(ms(1300), reduced);
        assert_eq!(sample(ms(1250)), (0., Wake::At(ms(1300))));
        assert_eq!(sample(ms(1300)), (1., Wake::Idle));
        assert_eq!(limited(ms(1090), reduced)(ms(1090)), (1., Wake::Idle));
        // Before the first fade.
        let sample = limited(ms(300), reduced);
        assert_eq!(sample(ms(299)), (1., Wake::At(ms(300))));
        assert_eq!(sample(ms(300)), (1., Wake::Idle));
        let never = limited(Duration::ZERO, reduced);
        assert_eq!(never(Duration::ZERO), (1., Wake::Idle));
        let longer = limited(Duration::MAX, reduced);
        assert_eq!(longer(before), (1., Wake::At(end)));
        assert_eq!(longer(end), (1., Wake::Idle));
    }
    assert_eq!(limited(ms(1090), false)(ms(1089)).1, Wake::Frame);
}

#[test]
fn a_system_cycle_scales_the_blink_and_ignores_invalid_periods() {
    let with = |cycle: Option<Duration>, reduced_motion: bool| {
        blinking(Preferences {
            reduced_motion,
            blink_cycle: cycle,
            ..Preferences::default()
        })
    };
    let slow = with(Some(ms(2000)), false);
    assert_eq!(slow(ms(1499)), (1., Wake::At(ms(1500))));
    assert_eq!(slow(ms(1740)), (0., Wake::At(ms(2260))));
    assert_eq!(slow(ms(2500)), (1., Wake::At(ms(3500))));
    let plain = with(Some(ms(2000)), true);
    assert_eq!(plain(ms(1659)), (1., Wake::At(ms(1660))));
    assert_eq!(plain(ms(1660)), (0., Wake::At(ms(2500))));

    for invalid in [Duration::ZERO, Duration::from_nanos(1), ms(99)] {
        for at in [0, 1200, 1500, 59_999] {
            let expected = with(None, false)(ms(at));
            assert_eq!(with(Some(invalid), false)(ms(at)), expected);
        }
    }
    assert_eq!(with(Some(ms(100)), false)(ms(0)), (1., Wake::At(ms(550))));
    // Too long to ever fade, without overflowing.
    let end = Wake::At(Duration::from_secs(60));
    for reduced in [false, true] {
        assert_eq!(with(Some(Duration::MAX), reduced)(ms(59_999)), (1., end));
    }
}

#[test]
fn reduced_motion_and_blinking_are_independent() {
    let mid_fade = ms(1090);
    for (reduced_motion, allowed) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut motion = placed(head(0, 10.), ms(1000));
        let now = ms(1000) + mid_fade;
        let faded = motion.sample(now);
        assert!(pose(&faded).opacity < 1.);
        assert_eq!(faded.wake, Wake::Frame);
        motion.preferences = Preferences {
            reduced_motion,
            blink: allowed,
            // Overrides never turn on a blink that is off.
            blink_cycle: Some(CYCLE),
            blink_limit: Some(ms(30_000)),
            ..Preferences::default()
        };
        let drawn = motion.sample(now);
        let expected = match (reduced_motion, allowed) {
            (_, false) => (1., Wake::Idle),
            (true, true) => (1., Wake::At(ms(1000) + first(PLAIN_OFF))),
            (false, true) => (pose(&faded).opacity, Wake::Frame),
        };
        assert_eq!((pose(&drawn).opacity, drawn.wake), expected);

        // Movement depends on reduced motion alone.
        motion.update(caret_only(head(0, 90.)), Cause::Navigate, ms(4000));
        let drawn = motion.sample(ms(4000));
        assert_eq!(pose(&drawn).caret == resting(head(0, 90.)), reduced_motion);
        assert_eq!(drawn.wake == Wake::Frame, !reduced_motion);
    }
}

#[test]
fn preferences_apply_while_moving() {
    let mut motion = placed(head(0, 10.), ms(1000));
    motion.update(caret_only(head(1, 90.)), Cause::Navigate, ms(2000));
    assert_eq!(motion.sample(ms(2000)).wake, Wake::Frame);
    motion.preferences.reduced_motion = true;
    let drawn = motion.sample(ms(2004));
    assert_eq!(pose(&drawn).caret, resting(head(1, 90.)));
    let off = ms(2000) + first(PLAIN_OFF);
    assert_eq!(drawn.wake, Wake::At(off));
    let drawn = motion.sample(off);
    assert_eq!(pose(&drawn).opacity, 0.);
    assert_eq!(drawn.wake, Wake::At(ms(2000) + first(100)));

    motion.preferences.blink = false;
    let drawn = motion.sample(off);
    assert_eq!((pose(&drawn).opacity, drawn.wake), (1., Wake::Idle));

    let page = page(&[&[(10., 90.)]]);
    motion.update(
        target(head(0, 90.), page.selected()),
        Cause::Navigate,
        ms(4000),
    );
    assert_eq!(motion.sample(ms(4000)).selection, page.loops());
    motion.update(caret_only(head(0, 10.)), Cause::Edit(phrase()), ms(5000));
    let drawn = motion.sample(ms(5000));
    assert!(drawn.ghost.is_none() && drawn.settle.is_none());
}

#[test]
fn selection_grows_from_the_caret_and_shrinks_towards_it() {
    let one = page(&[&[(20., 60.)], &[], &[]]);
    let two = page(&[&[(20., 90.)], &[(10., 70.)], &[]]);
    let mut motion = placed(head(0, 20.), ms(1000));
    motion.update(
        target(head(0, 60.), one.selected()),
        Cause::Navigate,
        ms(2000),
    );
    let drawn = motion.sample(ms(2000));
    assert!(drawn.caret.is_none());
    let grown = |width: f32, time: f32| width * (1. - (-time / EDGE).exp());
    let [left, _, right, _] = bounds(&drawn.selection);
    close(left, 20.);
    close(right, 20. + grown(40., FIRST_STEP));
    let drawn = rest(&mut motion, ms(2000));
    assert_eq!(drawn.selection, one.loops());
    assert_eq!(drawn.wake, Wake::Idle);

    motion.update(
        target(head(1, 70.), two.selected()),
        Cause::Navigate,
        ms(3000),
    );
    let [left, right] = lowest(&motion.sample(ms(3000)).selection);
    close(left, 10.);
    close(right, 10. + grown(60., FIRST_STEP));
    assert_eq!(rest(&mut motion, ms(3000)).selection, two.loops());

    motion.update(
        target(head(0, 60.), one.selected()),
        Cause::Navigate,
        ms(4000),
    );
    let [left, right] = lowest(&motion.sample(ms(4000)).selection);
    close(left, 10.);
    close(right, 70. - grown(60., FIRST_STEP));
    assert_eq!(rest(&mut motion, ms(4000)).selection, one.loops());
}

#[test]
fn unmatched_intervals_and_many_new_rows_appear_in_place() {
    let one: &[(f32, f32)] = &[(0., 60.)];
    let split: &[(f32, f32)] = &[(0., 20.), (40., 80.)];
    let before = page(&[one, &[], &[], &[], &[], &[]]);
    for (after, instant) in [
        (page(&[split, &[], &[], &[], &[], &[]]), true),
        (page(&[one, one, one, one, one, one]), true),
        (page(&[one, one, one, one, one, &[]]), false),
    ] {
        let mut motion = selecting(head(0, 60.), &before, ms(1000));
        motion.update(
            target(head(0, 80.), after.selected()),
            Cause::Navigate,
            ms(2000),
        );
        let drawn = motion.sample(ms(2000));
        assert_eq!(drawn.selection == after.loops(), instant);
        assert_eq!(drawn.wake == Wake::Idle, instant);
    }
}

#[test]
fn work_and_offscreen_joins_match_the_static_outline() {
    let wide: &[(f32, f32)] = &[(-900., 900.)];
    let mut shaped = page(&[wide; 1000]);
    shaped.rows[500] = vec![(-900., 100.)];
    shaped.rows[501].clear();
    shaped.outside = true;
    let collect = || Selected::collect(&shaped, 1000, 498..501, CLIP, 0..9);
    let next = collect();
    assert_eq!(shaped.probes.get(), 5);
    let expected = selection(&shaped, 1000, 498..501, CLIP, 0..9);

    let mut motion = Motion::default();
    motion.update(target(head(500, 100.), next), Cause::Navigate, ms(1000));
    assert_eq!(motion.sample(ms(1000)).selection, expected);
    // The last visible row joins its neighbour beyond the window.
    assert_eq!(bounds(&expected)[3], 501. * 24.);
    motion.update(
        target(head(500, 100.), collect()),
        Cause::Navigate,
        ms(2000),
    );
    let drawn = motion.sample(ms(2000));
    assert_eq!((drawn.selection, drawn.wake), (expected, Wake::Idle));
}

#[test]
fn a_removed_highlight_withdraws_to_each_row_start() {
    let rows: &[&[(f32, f32)]] = &[&[(100., 200.)], &[(20., 80.)]];
    for direction in [Direction::Ltr, Direction::Rtl] {
        for (removed, length) in [(2, 70), (3, 120)] {
            let mut old = page(rows);
            old.direction = direction;
            let mut motion = selecting(head(1, 80.), &old, ms(1000));
            motion.update(
                caret_only(head(0, 100.)),
                Cause::Edit(edit(removed, 0)),
                ms(2000),
            );
            let drawn = motion.sample(ms(2000));
            assert!(drawn.selection.is_empty());
            let ghost = drawn.ghost.expect("ghost");
            assert_eq!((ghost.loops, ghost.opacity), (old.loops(), 1.));

            let ghost = motion.sample(ms(2000 + length / 2)).ghost.expect("ghost");
            close(ghost.opacity, 0.75);
            let [left, _, right, _] = bounds(&ghost.loops);
            // An eighth of each row is left, at its own starting edge.
            let expected = match direction {
                Direction::Ltr => [20., 112.5],
                Direction::Rtl => [72.5, 200.],
            };
            close(left, expected[0]);
            close(right, expected[1]);
            assert!(motion.sample(ms(2000 + length)).ghost.is_none());
        }
    }
}

#[test]
fn deselection_fades_and_composition_ends_at_once() {
    let old = page(&[&[(10., 90.)]]);
    let mut motion = selecting(head(0, 90.), &old, ms(1000));
    motion.update(caret_only(head(0, 10.)), Cause::Navigate, ms(2000));
    let drawn = motion.sample(ms(2035));
    let ghost = drawn.ghost.expect("ghost");
    assert_eq!(ghost.loops, old.loops());
    close(ghost.opacity, 0.75);
    assert_eq!(drawn.wake, Wake::Frame);
    let drawn = motion.sample(ms(2070));
    assert!(drawn.ghost.is_none());
    assert_eq!(drawn.wake, Wake::At(ms(2000) + first(FADE_OUT)));

    let mut motion = selecting(head(0, 90.), &old, ms(1000));
    motion.update(caret_only(head(0, 20.)), Cause::Compose, ms(2000));
    let drawn = motion.sample(ms(2000));
    assert!(drawn.ghost.is_none() && drawn.selection.is_empty());
    assert!(drawn.settle.is_none());
}

#[test]
fn cancel_is_idle_and_forgets_the_old_position() {
    let old = page(&[&[(10., 90.)]]);
    let mut motion = selecting(head(0, 90.), &old, ms(1000));
    motion.update(caret_only(head(0, 10.)), Cause::Edit(phrase()), ms(2000));
    let drawn = motion.sample(ms(2000));
    assert!(drawn.ghost.is_some() && drawn.settle.is_some());
    motion.cancel();
    let drawn = motion.sample(ms(2010));
    assert!(drawn.caret.is_none() && drawn.selection.is_empty());
    assert!(drawn.ghost.is_none() && drawn.settle.is_none());
    assert_eq!(drawn.wake, Wake::Idle);

    // The same row after an edit above it keeps its identity.
    let mut lower = head(0, 10.);
    lower.row = row(0, 240., Direction::Ltr);
    motion.update(caret_only(lower), Cause::Navigate, ms(2020));
    assert_eq!(pose(&motion.sample(ms(2020))).caret, resting(lower));

    // Going to another row in another entity is no row change of its own.
    motion.update(caret_only(head(1, 10.)), Cause::Navigate, ms(3000));
    motion.cancel();
    motion.update(caret_only(head(5, 10.)), Cause::Navigate, ms(3010));
    let drawn = motion.sample(ms(3010));
    assert_eq!(pose(&drawn).caret, resting(head(5, 10.)));
    motion.update(caret_only(head(6, 10.)), Cause::Navigate, ms(3060));
    let drawn = motion.sample(ms(3060));
    assert_eq!(drawn.wake, Wake::Frame);
    assert_ne!(pose(&drawn).caret, resting(head(6, 10.)));
}

#[test]
fn scrolling_keeps_the_pace_of_held_arrows_and_the_blink() {
    let mut motion = placed(head(0, 10.), ms(1000));
    let mut now = ms(2000);
    motion.update(caret_only(head(1, 10.)), Cause::Navigate, now);
    assert_eq!(motion.sample(now).wake, Wake::Frame);
    for line in [2, 3, 4] {
        // The first press scrolls and the second does not.
        now += ms(33);
        if line == 2 {
            motion.scrolled();
            let drawn = motion.sample(now);
            assert!(drawn.caret.is_none());
            assert_eq!(drawn.wake, Wake::Idle);
        }
        motion.update(caret_only(head(line, 10.)), Cause::Navigate, now);
        let drawn = motion.sample(now);
        assert_eq!(pose(&drawn).caret, resting(head(line, 10.)));
        assert_ne!(drawn.wake, Wake::Frame);
    }
    // A wheel moves the row on screen without a change to the caret.
    let mut moved = head(4, 10.);
    moved.row = row(4, 0., Direction::Ltr);
    motion.scrolled();
    motion.update(caret_only(moved), Cause::Navigate, now + ms(200));
    let drawn = motion.sample(now + ms(200));
    assert_eq!(pose(&drawn).caret, resting(moved));
    assert_eq!(drawn.wake, Wake::At(now + first(FADE_OUT)));
}

#[test]
fn a_late_frame_continues_movement_but_not_timed_effects() {
    let late = LONGEST_STEP + FIRST_STEP;
    for pause in [64, 65, 150, 3000] {
        let mut motion = placed(head(0, 10.), ms(1000));
        motion.update(caret_only(head(0, 110.)), Cause::Navigate, ms(2000));
        motion.sample(ms(2000));
        let drawn = motion.sample(ms(2000 + pause));
        close(
            center(pose(&drawn)),
            110. - 100. * (-late / HORIZONTAL).exp(),
        );
        assert_eq!(drawn.wake, Wake::Frame);
    }

    // A new target after a pause starts from the edges that were painted.
    let one = page(&[&[(10., 50.)], &[]]);
    let two = page(&[&[(10., 90.)], &[(0., 70.)]]);
    let wider = page(&[&[(10., 90.)], &[(0., 90.)]]);
    for pause in [150, 151, 3000] {
        let mut motion = selecting(head(0, 50.), &one, ms(1000));
        motion.update(
            target(head(1, 70.), two.selected()),
            Cause::Navigate,
            ms(2000),
        );
        let painted = lowest(&motion.sample(ms(2000)).selection)[1];
        close(painted, 70. * (1. - (-FIRST_STEP / EDGE).exp()));
        let now = ms(2000 + pause);
        motion.update(target(head(1, 90.), wider.selected()), Cause::Navigate, now);
        let drawn = motion.sample(now);
        let right = lowest(&drawn.selection)[1];
        close(right, 90. - (90. - painted) * (-LONGEST_STEP / EDGE).exp());
        assert_eq!(drawn.wake, Wake::Frame);
        assert_eq!(rest(&mut motion, now).selection, wider.loops());
    }

    let mut motion = selecting(head(0, 90.), &one, ms(1000));
    motion.update(caret_only(head(0, 10.)), Cause::Edit(phrase()), ms(2000));
    let drawn = motion.sample(ms(2000));
    assert!(drawn.ghost.is_some() && drawn.settle.is_some());
    let drawn = motion.sample(ms(2140));
    assert!(drawn.ghost.is_none() && drawn.settle.is_none());
}

#[test]
fn an_inactive_surface_keeps_a_still_selection_without_a_caret() {
    let old = page(&[&[(10., 90.)]]);
    let new = page(&[&[(10., 50.)]]);
    let mut motion = selecting(head(0, 90.), &old, ms(1000));
    let mut inactive = target(head(0, 50.), new.selected());
    inactive.active = false;
    motion.update(inactive, Cause::Navigate, ms(2000));
    let drawn = motion.sample(ms(2000));
    assert_eq!(drawn.selection, new.loops());
    assert!(drawn.caret.is_none());
    assert_eq!(drawn.wake, Wake::Idle);
}

#[test]
fn an_inactive_surface_drops_settle_and_the_removed_highlight() {
    let old = page(&[&[(10., 90.)]]);
    let mut motion = selecting(head(0, 90.), &old, ms(1000));
    motion.update(caret_only(head(0, 10.)), Cause::Edit(phrase()), ms(2000));
    let drawn = motion.sample(ms(2000));
    assert!(drawn.ghost.is_some() && drawn.settle.is_some());

    let mut inactive = caret_only(head(0, 10.));
    inactive.active = false;
    motion.update(inactive, Cause::Navigate, ms(2010));
    let drawn = motion.sample(ms(2010));
    assert!(drawn.caret.is_none() && drawn.selection.is_empty());
    assert!(drawn.ghost.is_none() && drawn.settle.is_none());
    assert_eq!(drawn.wake, Wake::Idle);

    // Neither effect resumes with the window.
    motion.update(caret_only(head(0, 10.)), Cause::Navigate, ms(2020));
    let drawn = motion.sample(ms(2020));
    assert!(drawn.ghost.is_none() && drawn.settle.is_none());
    assert_eq!(drawn.wake, Wake::At(ms(2020) + first(FADE_OUT)));
}

/// Removes a phrase, with the text after it moving left by 80 pixels.
fn phrase() -> Edit {
    Edit {
        reflow: Some(Reflow {
            before: [90., 0.],
            after: [10., 0.],
            rows: 1,
            right_to_left: false,
        }),
        ..edit(12, 0)
    }
}

#[test]
fn settle_skips_typing_composition_direction_and_large_edits() {
    let reflow = phrase().reflow.expect("reflow");
    let with = |change: Edit, reflow: Reflow| Edit {
        reflow: Some(reflow),
        ..change
    };
    let line_break = Edit {
        line_break: true,
        ..edit(0, 1)
    };
    let right_to_left = Reflow {
        right_to_left: true,
        ..reflow
    };
    for (change, eligible) in [
        (with(edit(1, 1), reflow), false),
        (with(edit(0, 2), reflow), true),
        (with(edit(2, 0), reflow), true),
        (with(line_break, reflow), true),
        (with(edit(0, 9), right_to_left), false),
        (with(edit(0, 9), Reflow { rows: 6, ..reflow }), true),
        (with(edit(0, 9), Reflow { rows: 7, ..reflow }), false),
        (edit(0, 9), false),
    ] {
        let mut motion = placed(head(0, 10.), ms(1000));
        motion.update(caret_only(head(0, 10.)), Cause::Edit(change), ms(2000));
        assert_eq!(motion.sample(ms(2000)).settle.is_some(), eligible);
    }
    let mut motion = placed(head(0, 10.), ms(1000));
    motion.preferences.settle = false;
    motion.update(caret_only(head(0, 10.)), Cause::Edit(phrase()), ms(2000));
    assert!(motion.sample(ms(2000)).settle.is_none());
}

#[test]
fn settle_moves_six_rows_until_the_next_edit() {
    let pasted = Edit {
        line_break: true,
        reflow: Some(Reflow {
            before: [90., 0.],
            after: [10., 24.],
            rows: 2,
            right_to_left: false,
        }),
        ..edit(0, 9)
    };
    let mut motion = placed(head(0, 90.), ms(1000));
    motion.update(caret_only(head(1, 10.)), Cause::Edit(pasted), ms(2000));
    let settle = motion.sample(ms(2000)).settle.expect("settle");
    let entry = settle.row(0).inserted.expect("new text");
    close(entry.x, -SETTLE_ENTRY);
    close(entry.opacity, 0.);
    assert!(settle.row(0).rest.is_none());
    let tail = settle.row(1).rest.expect("tail");
    close(tail.x, SETTLE_TAIL);
    close(tail.opacity, 0.45);
    assert!(settle.row(1).inserted.is_some());
    let below = settle.row(2).rest.expect("row below");
    close(below.y, -SETTLE_RISE * 5. / 6.);
    close(below.opacity, 1.);
    assert!(settle.row(5).rest.is_some());
    assert_eq!(settle.row(6), RowShift::default());

    // Moving away lets it finish.
    motion.update(caret_only(head(1, 20.)), Cause::Navigate, ms(2010));
    let settle = motion.sample(ms(2139)).settle.expect("settle");
    let tail = settle.row(1).rest.expect("tail");
    assert!(tail.x >= 0. && tail.x < 0.1 && tail.opacity > 0.99);
    assert!(motion.sample(ms(2140)).settle.is_none());

    for (next, start) in [(Cause::Edit(edit(0, 1)), 3000), (Cause::Compose, 4000)] {
        motion.update(caret_only(head(1, 10.)), Cause::Edit(pasted), ms(start));
        assert!(motion.sample(ms(start)).settle.is_some());
        motion.update(caret_only(head(1, 18.)), next, ms(start + 10));
        assert!(motion.sample(ms(start + 10)).settle.is_none());
    }
}

#[test]
fn bezier_zero_is_the_exact_start_of_settle() {
    assert_eq!(bezier(0., (0.2, 0.8), (0.2, 1.)), 0.);
}

#[test]
fn bezier_one_is_the_exact_end() {
    assert_eq!(bezier(1., (0.2, 0.8), (0.2, 1.)), 1.);
    assert_eq!(bezier(1., (0., 0.), (0.58, 1.)), 1.);
    assert_eq!(bezier(1., (0., 0.), (1., 0.5)), 1.);
}

#[test]
fn bezier_interior_uses_time_as_x() {
    // At parameter 1/2 the Settle cubic crosses (0.275, 0.8).
    let value = |x| bezier(x, (0.2, 0.8), (0.2, 1.));
    assert!((value(0.275) - 0.8).abs() < 0.00001);
    assert!(0. < value(0.1) && value(0.1) < value(0.275));
    assert!(value(0.275) < value(0.7) && value(0.7) < 1.);
}
