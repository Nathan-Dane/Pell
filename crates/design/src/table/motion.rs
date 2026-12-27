//! Retain gutter and neighbour motion only for visible rows. Sample at input
//! changes and on requested frames, with one timestamp for the whole table.
//! Drop state when its row goes away. Use Instant for reset or reduced motion.
use super::RowMove;
use std::time::Duration;

#[derive(Clone, Copy)]
pub enum Time {
    /// Monotonic time since a caller-chosen origin.
    At(Duration),
    Instant,
}

#[derive(Clone, Copy)]
pub enum Gutter {
    Number,
    RowHover,
    Grip,
}

pub struct Opacity {
    pub grip: f32,
    pub needs_frame: bool,
}

pub struct Position {
    pub pixels: f32,
    pub needs_frame: bool,
}

#[derive(Default)]
pub struct GutterMotion(Transition);

impl GutterMotion {
    pub fn update(&mut self, target: Gutter, time: Time) -> Opacity {
        // Numbers stay visible beside the grip. Only the grip fades in.
        let (target, time) = match target {
            Gutter::Number => (0., Time::Instant),
            Gutter::RowHover => (0.48, time),
            Gutter::Grip => (1., time),
        };
        let (grip, needs_frame) = self.0.update(target, time, 130, ease_out);
        Opacity { grip, needs_frame }
    }
}

#[derive(Default)]
pub struct Neighbour(Transition);

impl Neighbour {
    /// Offset the record content only. Gutter numbers stay in place.
    /// Pass None to return to the original order.
    pub fn offset(
        &mut self,
        row: usize,
        movement: Option<RowMove>,
        row_height: f32,
        time: Time,
    ) -> Position {
        let target = match movement {
            Some(RowMove { from, to }) if from < row && row <= to => -row_height,
            Some(RowMove { from, to }) if to <= row && row < from => row_height,
            _ => 0.,
        };
        self.0.move_to(target, time, LAND)
    }
}

const LIFT: u64 = 100;
const LAND: u64 = 128;

/// Vertical travel of the free end relative to the grip, in logical pixels.
/// Only the drawn row tilts. Hit testing and the drop slot follow the grip.
#[derive(Default)]
pub struct Sway {
    last: Option<(Duration, f32)>,
    lag: f32,
    phase: f32,
}

impl Sway {
    pub fn update(&mut self, top: f32, time: Time) -> Position {
        if let Time::At(now) = time {
            if let Some((then, previous)) = self.last.replace((now, top)) {
                // Exact damped rotation of the spring state between samples.
                // A step starts with zero spring velocity, with a small rebound.
                let seconds = now.saturating_sub(then).as_secs_f32();
                const DAMPING: f32 = 16.;
                const FREQUENCY: f32 = 20.;
                const LIMIT: f32 = 16.;
                let decay = (-DAMPING * seconds).exp();
                let (sin, cos) = (FREQUENCY * seconds).sin_cos();
                // Give ordinary, short drags enough leverage to tip the row.
                let kick = (previous - top) * 0.73;
                let lag = decay * (self.lag * cos + self.phase * sin);
                let phase = decay * (self.phase * cos - self.lag * sin);
                self.lag = (lag + kick).clamp(-LIMIT, LIMIT);
                // At the stop, release from rest instead of storing excess momentum.
                self.phase = if self.lag.abs() == LIMIT {
                    self.lag * DAMPING / FREQUENCY
                } else {
                    phase + kick * DAMPING / FREQUENCY
                };
                if self.lag.abs().max(self.phase.abs()) < 0.02 {
                    self.lag = 0.;
                    self.phase = 0.;
                }
            }
        } else {
            *self = Self::default();
        }
        Position {
            pixels: self.lag,
            needs_frame: self.lag != 0. || self.phase != 0.,
        }
    }
}

/// Lift the face independently from pointer travel. On release, start the
/// descent at the last painted height, even for a short or stationary drag.
#[derive(Default)]
pub struct Elevation {
    level: Transition,
    painted: f32,
}

impl Elevation {
    pub fn lift(&mut self, time: Time) -> f32 {
        self.painted = self.level.update(1., time, LIFT, glide).0;
        self.painted
    }

    pub fn release(&mut self) {
        self.level = Transition::still(self.painted);
    }

    pub fn settle(&mut self, time: Time) -> f32 {
        self.level.update(0., time, LAND, glide).0
    }
}

/// Viewport-local logical pixels, supplied by the caller from the layout.
pub struct RowTop {
    top: Transition,
    millis: u64,
}

impl RowTop {
    /// Place the slot immediately on lift.
    pub fn slot(initial_top: f32) -> Self {
        Self {
            top: Transition::still(initial_top),
            millis: LIFT,
        }
    }

    /// Start at the lifted top on release, including a cancelled drop.
    pub fn landing(lifted_top: f32) -> Self {
        Self {
            top: Transition::still(lifted_top),
            millis: LAND,
        }
    }

    pub fn update(&mut self, target_top: f32, time: Time) -> Position {
        self.top.move_to(target_top, time, self.millis)
    }
}

#[derive(Default)]
struct Transition {
    from: f32,
    to: f32,
    start: Duration,
}

impl Transition {
    fn still(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: Duration::ZERO,
        }
    }

    fn move_to(&mut self, target: f32, time: Time, millis: u64) -> Position {
        let (pixels, needs_frame) = self.update(target, time, millis, glide);
        Position {
            pixels,
            needs_frame,
        }
    }

    fn update(
        &mut self,
        target: f32,
        time: Time,
        millis: u64,
        curve: fn(f32) -> f32,
    ) -> (f32, bool) {
        let Time::At(now) = time else {
            *self = Self::still(target);
            return (target, false);
        };
        let elapsed = now.saturating_sub(self.start);
        let duration = Duration::from_millis(millis);
        let current = if self.from == self.to || elapsed >= duration {
            self.to
        } else if elapsed.is_zero() {
            self.from
        } else {
            let progress = curve(elapsed.div_duration_f32(duration));
            (self.from + (self.to - self.from) * progress)
                .clamp(self.from.min(self.to), self.from.max(self.to))
        };
        // Sample the old trajectory before changing direction, even between paints.
        if current == target {
            *self = Self::still(target);
        } else if target != self.to {
            self.from = current;
            self.to = target;
            self.start = now;
        }
        (current, current != target)
    }
}

fn ease_out(time: f32) -> f32 {
    bezier(time, (0., 0.), (0.58, 1.))
}

fn glide(time: f32) -> f32 {
    1. - (1. - time).powi(3)
}

// Elapsed time is the curve's x coordinate. The curve is monotone in x.
// Bisect to within one millionth of the parameter range.
fn bezier(time: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    fn axis(t: f32, a: f32, b: f32) -> f32 {
        let u = 1. - t;
        3. * u * t * (u * a + t * b) + t * t * t
    }
    let (mut low, mut high) = (0., 1.);
    for _ in 0..20 {
        let mid = (low + high) * 0.5;
        if axis(mid, a.0, b.0) < time {
            low = mid;
        } else {
            high = mid;
        }
    }
    axis((low + high) * 0.5, a.1, b.1)
}
