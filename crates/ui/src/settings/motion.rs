use std::time::Instant;

const DURATION: f32 = 0.235;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Page {
    Category(usize),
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
                Page::Category(i) => i as f32,
                _ => 0.,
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

    pub fn frame(&mut self, page: Page, now: Instant, reduced: bool) -> (Visual, bool) {
        if reduced {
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
                (Page::Category(a), Page::Category(b)) if a > b => -1.,
                (Page::Changed, Page::Category(_)) => -1.,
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
        let elapsed = now.duration_since(self.start).as_secs_f32();
        if self.from == self.to || elapsed >= DURATION {
            self.shown = self.to;
            return (self.shown, false);
        }
        let t = elapsed / DURATION;
        let ease = 1. - (1. - t).powi(3);
        let mix = |a: f32, b: f32| a + (b - a) * ease;
        self.shown = Visual {
            slot: mix(self.from.slot, self.to.slot),
            pin: mix(self.from.pin, self.to.pin),
            visibility: mix(self.from.visibility, self.to.visibility),
            lift: mix(self.from.lift, self.direction * 4. * (1. - t).powi(2)),
            opacity: mix(self.from.opacity, 1.),
        };
        (self.shown, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn rapid_reversal_and_pin_retarget_from_the_last_frame() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut motion = Motion::new(Page::Category(0), start);
        motion.frame(Page::Category(2), start, false);
        let (mid, running) = motion.frame(Page::Category(2), at(55), false);
        let top = |v: Visual| v.top(33., 0., 310.);
        assert!(running && top(mid) > 0. && top(mid) < 66.);
        let (reverse, _) = motion.frame(Page::Category(0), at(70), false);
        assert_eq!(reverse, mid);
        let (back, _) = motion.frame(Page::Category(0), at(100), false);
        assert!(top(back) < top(mid) && back.opacity >= 0.84);
        assert_eq!(
            top(motion.frame(Page::Changed, at(110), false).0),
            top(back)
        );
        let (pin, running) = motion.frame(Page::Changed, at(400), false);
        assert!(!running);
        assert_eq!(pin.top(45., -30., 210.), 210.);
    }

    #[test]
    fn search_hides_in_place_and_reduced_motion_settles_immediately() {
        let now = Instant::now();
        let mut motion = Motion::new(Page::Category(2), now);
        motion.frame(Page::Search, now, false);
        let next = now + Duration::from_millis(250);
        let (hidden, running) = motion.frame(Page::Search, next, false);
        assert!(!running && hidden.visibility == 0.);
        assert_eq!(hidden.top(33., -10., 200.), 56.);
        let (shown, running) = motion.frame(Page::Category(1), next, false);
        assert!(running && shown.visibility == 0.);
        assert_eq!(shown.top(33., 0., 200.), 33.);
        assert_eq!(
            motion.frame(Page::Changed, next, true),
            (Visual::destination(Page::Changed), false)
        );
    }
}
