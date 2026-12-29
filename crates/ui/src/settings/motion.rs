//! Presentation state for one panel. Input only changes a target. The next
//! frame starts from the last value it showed, so late or repeated input can
//! never jump. Sample once per render, then paint from the samples.
use pell_views::preferences::PageId;
use std::{cell::Cell, time::Instant};

pub(super) mod rows;

const PAGE: f32 = 235.;

/// One timestamp for everything in a frame. Tracks report unfinished work here
/// and the panel requests a single frame for all of them.
pub(super) struct Clock {
    pub now: Instant,
    pub reduced: bool,
    unfinished: Cell<bool>,
}

impl Clock {
    pub fn new(now: Instant, reduced: bool) -> Self {
        Self {
            now,
            reduced,
            unfinished: Cell::new(false),
        }
    }

    /// Reduced motion keeps short opacity fades.
    pub fn fade(&self, full: f32, reduced: f32) -> f32 {
        if self.reduced { reduced } else { full }
    }

    fn progress(&self, start: Instant, ms: f32) -> f32 {
        // Whole microseconds, so a frame exactly at the end is the last one.
        let elapsed = self.now.saturating_duration_since(start).as_micros();
        elapsed as f32 / 1000. / ms
    }

    fn report(&self, moving: bool) {
        if moving {
            self.unfinished.set(true)
        }
    }

    pub fn needs_frame(&self) -> bool {
        self.unfinished.get()
    }
}

fn ease(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Transition<const N: usize> {
    from: [f32; N],
    to: [f32; N],
    shown: [f32; N],
    start: Option<Instant>,
    ms: f32,
}

impl<const N: usize> Transition<N> {
    pub fn new(from: [f32; N], to: [f32; N], ms: f32) -> Self {
        Self {
            from,
            to,
            shown: from,
            start: None,
            ms,
        }
    }

    pub fn still(value: [f32; N]) -> Self {
        Self::new(value, value, 0.)
    }

    /// An unchanged target keeps its progress, whatever else was updated.
    pub fn retarget(&mut self, to: [f32; N], ms: f32) {
        if self.to != to {
            *self = Self::new(self.shown, to, ms)
        }
    }

    pub fn moving(&self) -> bool {
        self.shown != self.to
    }

    pub fn shown(&self) -> [f32; N] {
        self.shown
    }

    pub fn frame(&mut self, clock: &Clock) -> [f32; N] {
        if self.moving() {
            let t = clock.progress(*self.start.get_or_insert(clock.now), self.ms);
            self.shown = if t >= 1. {
                self.to
            } else {
                let t = ease(t);
                std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * t)
            };
            clock.report(self.moving());
        }
        self.shown
    }

    /// Movement for geometry, which reduced motion replaces with its result.
    fn travel(&mut self, to: [f32; N], ms: f32, clock: &Clock) {
        if clock.reduced {
            *self = Self::still(to)
        } else {
            self.retarget(to, ms)
        }
        self.frame(clock);
    }
}

/// How far folders have moved ahead of files in the shared example.
#[derive(Default)]
pub(super) struct Files(Option<Transition<1>>);

impl Files {
    pub fn advance(&mut self, folders_first: bool, visible: bool, clock: &Clock) -> f32 {
        let to = [if folders_first { 1. } else { 0. }];
        if !visible {
            self.0 = None;
            return to[0];
        }
        let grouped = self.0.get_or_insert_with(|| Transition::still(to));
        grouped.travel(to, 240., clock);
        grouped.shown()[0]
    }
}

/// The page identity decides whether to animate. Its slot only says where.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Page {
    Category(PageId, usize),
    Changed,
    Search,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Visual {
    // Separate weights let the bottom pin and the scrolled rows follow layout.
    slot: f32,
    pin: f32,
    pub visibility: f32,
    pub lift: f32,
    pub opacity: f32,
}

impl Visual {
    pub fn top(self, stride: f32, scroll: f32, bottom: f32) -> f32 {
        self.slot * stride + (1. - self.pin) * scroll + self.pin * bottom
    }

    fn destination(page: Page) -> Self {
        Self {
            slot: match page {
                Page::Category(_, slot) => slot as f32,
                Page::Changed | Page::Search => 0.,
            },
            pin: if page == Page::Changed { 1. } else { 0. },
            visibility: if page == Page::Search { 0. } else { 1. },
            lift: 0.,
            opacity: 1.,
        }
    }
}

pub(super) struct Motion {
    page: Page,
    start: Instant,
    from: Visual,
    to: Visual,
    shown: Visual,
    direction: f32,
}

impl Motion {
    pub fn new(page: Page, now: Instant) -> Self {
        let shown = Visual::destination(page);
        Self {
            page,
            start: now,
            from: shown,
            to: shown,
            shown,
            direction: 0.,
        }
    }

    pub fn frame(&mut self, page: Page, clock: &Clock) -> Visual {
        let now = clock.now;
        // A page that moved in the list was not selected again.
        let relocated = matches!(
            (self.page, page),
            (Page::Category(a, from), Page::Category(b, to)) if a == b && from != to
        );
        if clock.reduced || relocated {
            *self = Self::new(page, now);
        } else if page != self.page {
            // Start at the last displayed position, even if several events arrived
            // between frames. Search fades in place instead of flying to row zero.
            self.from = self.shown;
            self.to = Visual::destination(page);
            if page == Page::Search {
                self.to.slot = self.from.slot;
                self.to.pin = self.from.pin;
            } else if self.from.visibility == 0. {
                self.from.slot = self.to.slot;
                self.from.pin = self.to.pin;
            }
            self.direction = match (self.page, page) {
                (Page::Category(_, a), Page::Category(_, b)) if a > b => -1.,
                (Page::Changed, Page::Category(..)) => -1.,
                (_, Page::Search) | (Page::Search, _) => 0.,
                _ => 1.,
            };
            // A fresh page fades in gently. An interrupted reveal continues
            // from its current opacity instead of blinking on each key repeat.
            if self.shown.opacity == 1. {
                self.from.opacity = 0.84;
            }
            self.page = page;
            self.start = now;
        }
        let t = clock.progress(self.start, PAGE);
        if self.from == self.to || t >= 1. {
            self.shown = self.to;
            return self.shown;
        }
        let ease = ease(t);
        let mix = |a: f32, b: f32| a + (b - a) * ease;
        self.shown = Visual {
            slot: mix(self.from.slot, self.to.slot),
            pin: mix(self.from.pin, self.to.pin),
            visibility: mix(self.from.visibility, self.to.visibility),
            lift: mix(self.from.lift, self.direction * 4. * (1. - t).powi(2)),
            opacity: mix(self.from.opacity, 1.),
        };
        clock.report(true);
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::preferences::{Access, Catalog, Settings};
    use std::time::Duration;

    fn clocks(start: Instant) -> impl Fn(u64) -> Clock {
        move |ms| Clock::new(start + Duration::from_millis(ms), false)
    }

    fn pages() -> [PageId; 3] {
        let catalog = Catalog::new(Settings::default(), Access::Editable);
        std::array::from_fn(|i| catalog.pages()[i].id)
    }

    #[test]
    fn retargeting_continues_from_the_last_presented_value() {
        let at = clocks(Instant::now());
        for interrupted in [0, 8, 16, 33, 120] {
            let mut value = Transition::new([0.], [1.], 220.);
            assert_eq!(value.frame(&at(0)), [0.]);
            let shown = value.frame(&at(interrupted));
            // Input can arrive long before the next presented frame, and more
            // than once. Only the final target and the last frame matter.
            value.retarget([0.4], 130.);
            value.retarget([0.], 130.);
            assert_eq!(value.shown(), shown);
            let late = interrupted + 70;
            assert_eq!(value.frame(&at(late)), shown);
            let next = value.frame(&at(late + 16));
            assert!(next[0] <= shown[0] && next[0] >= 0.);
            // A dropped frame lands exactly, without another wake.
            let end = at(late + 500);
            assert_eq!(value.frame(&end), [0.]);
            assert!(!value.moving() && !end.needs_frame());
        }
    }

    #[test]
    fn an_unchanged_target_keeps_its_clock_and_its_curve() {
        let at = clocks(Instant::now());
        let mut value = Transition::new([3.], [18.], 190.);
        value.frame(&at(0));
        for ms in [8, 16, 33, 95] {
            value.retarget([18.], 190.);
            let clock = at(ms);
            let expected = 3. + 15. * (1. - (1. - ms as f32 / 190.).powi(3));
            assert!((value.frame(&clock)[0] - expected).abs() < 0.001);
            assert!(clock.needs_frame());
        }
        assert_eq!(value.frame(&at(190)), [18.]);
    }

    #[test]
    fn files_reverse_in_place_and_settle_while_hidden() {
        let at = clocks(Instant::now());
        let mut files = Files::default();
        assert_eq!(files.advance(true, true, &at(0)), 1.);
        assert_eq!(files.advance(false, true, &at(5)), 1.);
        let shown = files.advance(false, true, &at(21));
        assert!(shown < 1. && shown > 0.);
        assert_eq!(files.advance(true, true, &at(50)), shown);
        let clock = at(60);
        assert_eq!(files.advance(false, false, &clock), 0.);
        assert_eq!(files.advance(false, true, &clock), 0.);
        assert!(!clock.needs_frame());
    }

    #[test]
    fn rapid_reversal_and_pin_retarget_from_the_last_frame() {
        let start = Instant::now();
        let at = clocks(start);
        let [first, _, third] = pages();
        let (first, third) = (Page::Category(first, 0), Page::Category(third, 2));
        let mut motion = Motion::new(first, start);
        motion.frame(third, &at(0));
        let clock = at(55);
        let mid = motion.frame(third, &clock);
        let top = |v: Visual| v.top(33., 0., 310.);
        assert!(clock.needs_frame() && top(mid) > 0. && top(mid) < 66.);
        let reverse = motion.frame(first, &at(70));
        assert_eq!(reverse, mid);
        let back = motion.frame(first, &at(100));
        assert!(top(back) < top(mid) && back.opacity >= 0.84);
        assert_eq!(top(motion.frame(Page::Changed, &at(110))), top(back));
        let clock = at(400);
        let pin = motion.frame(Page::Changed, &clock);
        assert!(!clock.needs_frame());
        assert_eq!(pin.top(45., -30., 210.), 210.);
    }

    #[test]
    fn search_hides_in_place_and_reduced_motion_settles_immediately() {
        let start = Instant::now();
        let at = clocks(start);
        let [_, second, third] = pages();
        let mut motion = Motion::new(Page::Category(third, 2), start);
        motion.frame(Page::Search, &at(0));
        let clock = at(250);
        let hidden = motion.frame(Page::Search, &clock);
        assert!(!clock.needs_frame() && hidden.visibility == 0.);
        assert_eq!(hidden.top(33., -10., 200.), 56.);
        let shown = motion.frame(Page::Category(second, 1), &clock);
        assert!(clock.needs_frame() && shown.visibility == 0.);
        assert_eq!(shown.top(33., 0., 200.), 33.);
        let reduced = Clock::new(clock.now, true);
        assert_eq!(
            motion.frame(Page::Changed, &reduced),
            Visual::destination(Page::Changed)
        );
        assert!(!reduced.needs_frame());
    }

    #[test]
    fn inserting_a_page_first_is_not_navigation() {
        let start = Instant::now();
        let at = clocks(start);
        let [first, ..] = pages();
        let mut motion = Motion::new(Page::Category(first, 0), start);
        let clock = at(20);
        let moved = motion.frame(Page::Category(first, 1), &clock);
        assert_eq!(moved, Visual::destination(Page::Category(first, 1)));
        assert!(!clock.needs_frame());
    }
}
