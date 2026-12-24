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
    pub number: f32,
    pub grip: f32,
    pub needs_frame: bool,
}

pub struct Position {
    pub pixels: f32,
    pub needs_frame: bool,
}

pub struct GutterMotion {
    number: Transition,
    grip: Transition,
}

impl Default for GutterMotion {
    fn default() -> Self {
        Self {
            number: Transition::still(1.),
            grip: Transition::still(0.),
        }
    }
}

impl GutterMotion {
    pub fn update(&mut self, target: Gutter, time: Time) -> Opacity {
        let (number, grip) = match target {
            Gutter::Number => (1., 0.),
            Gutter::RowHover => (0., 0.48),
            Gutter::Grip => (0., 1.),
        };
        let (number, fading_number) = self.number.update(number, time, 110, ease_out);
        let (grip, fading_grip) = self.grip.update(grip, time, 130, ease_out);
        Opacity {
            number,
            grip,
            needs_frame: fading_number || fading_grip,
        }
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
        self.0.move_to(target, time, 200)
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
            millis: 160,
        }
    }

    /// Start at the lifted top on release, including a cancelled drop.
    pub fn landing(lifted_top: f32) -> Self {
        Self {
            top: Transition::still(lifted_top),
            millis: 200,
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
    bezier(time, (0.2, 0.8), (0.2, 1.))
}

// Elapsed time is the curve's x coordinate. Both curves are monotone in x.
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
