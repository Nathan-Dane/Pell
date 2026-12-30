//! Display motion for one caret and its selection. The model always moves
//! first. Hit testing, input methods, accessibility and scroll reveal use the
//! final geometry and never anything returned from here.
//!
//! The host keeps one `Motion` per text surface and supplies monotonic time.
//!
//! 1. Call `update` once for each change, with final geometry in one origin.
//! 2. Call `sample` when painting. Draw the ghost, the selection, the text and
//!    then the caret. Settle shifts only painted glyphs of the final rows.
//! 3. Follow `Drawn::wake`: ask for a frame, set one timer or do nothing.
//!    Replace an earlier timer. `update` always needs a new paint.
//!
//! Call `scrolled` when only the scroll position changed, including a reveal.
//! It keeps the pace of a held key and the blink. Call `cancel` when focus, the
//! entity or cell, size, zoom, tab or view changes, when the origin moves for
//! another reason, on reload, for an edit elsewhere, and when the surface is
//! hidden or closed. Also call it after a change to `Motion::preferences`. It
//! forgets the old position and restarts the blink. If the surface stays
//! visible, follow either one with `update` in the same paint. That update
//! places everything at once.
use super::{Arc, Caret, Row, Stop};
use std::time::Duration;

mod selection;
#[cfg(test)]
mod tests;

pub use selection::Selected;

/// Time constants in milliseconds. A value closes `1 - exp(-dt / tau)` of its
/// remaining distance, so uneven frames follow the same curve.
const TYPING: f32 = 10.;
const HORIZONTAL: f32 = 16.;
const LEADING: f32 = 14.;
const TRAILING: f32 = 30.;
const EDGE: f32 = 15.;

/// Progress shown by the first paint after rest, so it already responds.
const FIRST_STEP: f32 = 12.;
/// A late frame continues the movement instead of skipping to its end. Only
/// moving edges use this. Pace, blink, ghost and Settle follow the real clock.
const LONGEST_STEP: f32 = 64.;
/// Remaining pixels that count as arrived.
const ARRIVED: f32 = 0.2;
const RAPID: Duration = Duration::from_millis(150);
const REACH: f32 = 160.;
const STRETCH: f32 = 8.;
const SQUEEZE: f32 = 3.;
/// Sideways lean for each pixel of height, about 12 degrees at any text size.
const LEAN: f32 = 4.5 / 21.;
const CALM: f32 = 0.55;

const SOLID: Duration = Duration::from_millis(500);
const CYCLE: Duration = Duration::from_millis(1060);
/// Shorter periods are invalid. They would flash and keep asking for frames.
const SHORTEST_CYCLE: Duration = Duration::from_millis(100);
/// The caret rests solid this long after a change, even in mid-cycle.
const BLINK_LIMIT: Duration = Duration::from_secs(60);
/// Percentages of a cycle.
const FADE_OUT: u32 = 50;
const HIDDEN: u32 = 62;
const FADE_IN: u32 = 88;
const PLAIN_OFF: u32 = 58;

const SETTLE: Duration = Duration::from_millis(140);
const SETTLE_ROWS: usize = 6;
const SETTLE_ENTRY: f32 = 5.;
const SETTLE_TAIL: f32 = 14.;
const SETTLE_RISE: f32 = 9.;

/// May change at any time and applies from the next call. Reduced motion and
/// blinking are independent. The host supplies the last valid system values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preferences {
    /// Leaves only final geometry and a plain blink.
    pub reduced_motion: bool,
    /// False where the system asks for a caret that does not blink. It is
    /// then solid and needs no timer.
    pub blink: bool,
    /// The system's full on and off cycle. None, or a period too short to be
    /// valid, uses Pell's own. Some systems report only half of it.
    pub blink_cycle: Option<Duration>,
    /// Rest solid sooner than the usual minute after a change. Zero never
    /// blinks, and a longer time has no effect.
    pub blink_limit: Option<Duration>,
    pub settle: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            reduced_motion: false,
            blink: true,
            blink_cycle: None,
            blink_limit: None,
            settle: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cause {
    /// Keyboard or command movement, including a changed selection.
    Navigate,
    /// A press or drag. Crossing rows quickly still moves smoothly.
    Pointer,
    Edit(Edit),
    /// Marked text changed, or an input method committed or cancelled it.
    Compose,
}

/// One edit made at the caret or selection, including undo and redo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edit {
    /// Graphemes. Counting can stop at three.
    pub removed: usize,
    pub inserted: usize,
    /// The removed or inserted text contains a line break.
    pub line_break: bool,
    /// None skips Settle, for example if the old position is unavailable.
    pub reflow: Option<Reflow>,
}

/// How the text after an edit moved. Both points use the current origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reflow {
    /// X and row top of the first text after the edit, in the old layout.
    pub before: [f32; 2],
    pub after: [f32; 2],
    /// Rows from the first changed one through the one containing `after`.
    pub rows: usize,
    /// Any of those rows contains right-to-left text.
    pub right_to_left: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Head {
    pub row: Row,
    pub stop: Stop,
    /// Average character advance in this row's font, in logical pixels.
    pub advance: f32,
}

pub struct Target {
    /// The moving end of the selection, also while the caret is hidden.
    pub head: Option<Head>,
    pub selection: Selected,
    /// Focused in an active window. Otherwise the selection stays still
    /// and the caret is hidden.
    pub active: bool,
}

/// The earliest need wins when several surfaces share one scheduler.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Wake {
    Frame,
    /// Sample once at this time, on the clock given to `sample`.
    At(Duration),
    Idle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Bounds before rotation. At rest this is exactly `Row::caret`.
    pub caret: Caret,
    /// Radians clockwise on screen, about the center. Zero needs no path.
    pub angle: f32,
    pub opacity: f32,
}

/// The highlight of a removed selection, below everything else.
#[derive(Clone, Debug, PartialEq)]
pub struct Ghost {
    pub loops: Vec<Vec<Arc>>,
    pub opacity: f32,
}

/// Loops follow the contract of `caret::selection`, including the mask.
pub struct Drawn {
    pub caret: Option<Pose>,
    pub selection: Vec<Vec<Arc>>,
    pub ghost: Option<Ghost>,
    pub settle: Option<Settling>,
    pub wake: Wake,
}

/// Offsets for glyphs of the final layout while an edit settles. Shifted
/// glyphs take no input and have no accessible node of their own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settling {
    tail: [f32; 2],
    tail_row: usize,
    remaining: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shift {
    pub x: f32,
    pub y: f32,
    pub opacity: f32,
}

/// None leaves that part of the row where it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RowShift {
    pub inserted: Option<Shift>,
    /// Text after the insertion, or the whole of a row below the edit.
    pub rest: Option<Shift>,
}

impl Settling {
    /// Count rows down from the first changed one.
    pub fn row(self, offset: usize) -> RowShift {
        if offset >= SETTLE_ROWS {
            return RowShift::default();
        }
        let shift = |x: f32, y: f32, opacity: f32| Shift {
            x: x * self.remaining,
            y: y * self.remaining,
            opacity: 1. - (1. - opacity) * self.remaining,
        };
        let [x, y] = self.tail;
        RowShift {
            inserted: (offset <= self.tail_row).then(|| shift(-SETTLE_ENTRY, 0., 0.)),
            rest: if offset < self.tail_row {
                None
            } else if offset == self.tail_row {
                Some(shift(x, 0., 0.45))
            } else {
                let below = (offset - self.tail_row) as f32 / SETTLE_ROWS as f32;
                (y != 0.).then(|| shift(0., y * (1. - below), 1.))
            },
        }
    }
}

/// Holds geometry only, never text, for at most the visible rows plus two.
#[derive(Default)]
pub struct Motion {
    pub preferences: Preferences,
    /// False until the first update and after a reset.
    placed: bool,
    head: Option<Head>,
    row_changed: Option<Duration>,
    caret: Option<Travel>,
    shown: bool,
    blink_from: Duration,
    highlight: selection::Highlight,
    settle: Option<(Duration, Settling)>,
    /// The last sample, while the caret or the selection is moving.
    sampled: Option<Duration>,
}

impl Motion {
    /// Forget everything except the preferences. Samples are empty and idle
    /// until `update`, and the next movement is not part of an earlier one.
    pub fn cancel(&mut self) {
        *self = Self {
            preferences: self.preferences,
            ..Self::default()
        };
    }

    /// Drop everything in flight for a new scroll position of the same text.
    /// Keeps the head and the time of the last row change, because a held key
    /// can scroll. Samples are empty and idle until `update`.
    pub fn scrolled(&mut self) {
        self.placed = false;
        self.caret = None;
        self.highlight = selection::Highlight::default();
        self.settle = None;
        self.sampled = None;
    }

    /// Restore the last accepted pointer position before a coalesced extension.
    /// The last actual row crossing may predate this position, even when the
    /// pointer has returned to the painted row.
    pub fn pointer_before_extension(
        &mut self,
        target: Target,
        at: Duration,
        crossed: Option<Duration>,
    ) {
        let pace = crossed.or(self.row_changed);
        self.update(target, Cause::Pointer, at);
        self.row_changed = pace;
        // A prior flight's elapsed time does not belong to the new range.
        self.sampled = None;
    }

    /// Move towards the new target from what was last sampled.
    pub fn update(&mut self, target: Target, cause: Cause, now: Duration) {
        let Target {
            head,
            selection,
            active,
        } = target;
        let edited = matches!(cause, Cause::Edit(_) | Cause::Compose);
        let animated = self.placed && active && !self.preferences.reduced_motion;

        let mut moved = false;
        let mut rapid = false;
        if let (Some(old), Some(new)) = (self.head, head) {
            moved = old.row.id != new.row.id || old.stop.position != new.stop.position;
            // An edit can push the row down while its identity stays with the text.
            if old.row.id != new.row.id || (edited && old.row.top != new.row.top) {
                rapid = cause != Cause::Pointer
                    && self
                        .row_changed
                        .is_some_and(|last| now.saturating_sub(last) < RAPID);
                self.row_changed = Some(now);
            }
        }
        let travel = animated && !rapid;
        if !travel {
            // Everything is placed below, so the next movement starts at rest.
            self.sampled = None;
        }

        let shown = active && !selection.ranged && head.is_some();
        self.highlight
            .update(selection, self.head, cause, travel, now);

        self.caret = head.filter(|_| shown).map(|head| {
            let goal = head.row.caret(head.stop);
            match self.caret.take() {
                Some(mut caret) if travel => {
                    let small = match cause {
                        Cause::Edit(edit) => edit.is_small(),
                        Cause::Compose => true,
                        Cause::Navigate | Cause::Pointer => false,
                    };
                    caret.aim(goal, head.advance, if small { TYPING } else { HORIZONTAL });
                    caret
                }
                _ => Travel::still(goal),
            }
        });
        if shown && (!self.shown || moved || edited || cause == Cause::Pointer) {
            self.blink_from = now;
        }

        if edited || !animated {
            self.settle = None;
        }
        if let Cause::Edit(edit) = cause
            && animated
            && self.preferences.settle
        {
            self.settle = edit.settling().map(|settling| (now, settling));
        }

        self.shown = shown;
        self.head = head.or(self.head);
        self.placed = true;
    }

    /// Advance to `now`. Sampling the same time twice changes nothing.
    pub fn sample(&mut self, now: Duration) -> Drawn {
        let reduced = self.preferences.reduced_motion;
        if reduced {
            // The preference may have changed while something was moving.
            if let Some(caret) = &mut self.caret {
                *caret = Travel::still(caret.goal);
            }
            self.highlight.place();
            self.settle = None;
        }
        let elapsed = self.sampled.map_or(FIRST_STEP, |last| {
            (now.saturating_sub(last).as_secs_f32() * 1000.).min(LONGEST_STEP)
        });
        let mut moving = self.highlight.advance(elapsed);
        if let Some(caret) = &mut self.caret {
            moving |= caret.advance(elapsed);
        }
        self.sampled = moving.then_some(now);

        let mut wake = if moving { Wake::Frame } else { Wake::Idle };
        let caret = self.caret.as_ref().map(|caret| {
            let (opacity, next) = blink(self.blink_from, now, self.preferences);
            wake = wake.min(next);
            let (caret, angle) = caret.pose();
            Pose {
                caret,
                angle,
                opacity,
            }
        });
        let ghost = self.highlight.ghost(now);
        self.settle = self
            .settle
            .filter(|(start, _)| now.saturating_sub(*start) < SETTLE);
        let settle = self.settle.map(|(start, settling)| {
            let time = now.saturating_sub(start).div_duration_f32(SETTLE);
            Settling {
                remaining: 1. - bezier(time, (0.2, 0.8), (0.2, 1.)),
                ..settling
            }
        });
        if ghost.is_some() || settle.is_some() {
            wake = Wake::Frame;
        }
        Drawn {
            caret,
            selection: self.highlight.loops(),
            ghost,
            settle,
            wake,
        }
    }
}

impl Edit {
    /// One or two characters. Larger edits withdraw their highlight slower.
    fn is_small(self) -> bool {
        self.removed <= 2 && self.inserted <= 2
    }

    /// Ordinary typing stays still. Settle explains only larger changes.
    fn settling(self) -> Option<Settling> {
        let reflow = self.reflow?;
        let eligible = (self.removed > 1 || self.inserted > 1 || self.line_break)
            && !reflow.right_to_left
            && (1..=SETTLE_ROWS).contains(&reflow.rows);
        eligible.then(|| {
            let from = |axis: usize, limit: f32| {
                (reflow.before[axis] - reflow.after[axis]).clamp(-limit, limit)
            };
            Settling {
                tail: [from(0, SETTLE_TAIL), from(1, SETTLE_RISE)],
                tail_row: reflow.rows - 1,
                remaining: 1.,
            }
        })
    }
}

/// The two ends of the caret travel apart, which stretches and tilts it.
struct Travel {
    goal: Caret,
    /// X and y of the top and bottom.
    ends: [[f32; 2]; 2],
    tau: [f32; 2],
    tilt: f32,
    tilt_goal: f32,
    moving: bool,
}

fn ends(caret: Caret) -> [[f32; 2]; 2] {
    let x = caret.left + caret.width * 0.5;
    [[x, caret.top], [x, caret.top + caret.height]]
}

impl Travel {
    fn still(goal: Caret) -> Self {
        Self {
            goal,
            ends: ends(goal),
            tau: [HORIZONTAL; 2],
            tilt: 1.,
            tilt_goal: 1.,
            moving: false,
        }
    }

    fn aim(&mut self, goal: Caret, advance: f32, horizontal: f32) {
        // A repeated target keeps its time constants.
        if goal == self.goal {
            return;
        }
        self.goal = goal;
        let [top, bottom] = ends(goal);
        let [from_top, from_bottom] = self.ends;
        let dx = top[0] - (from_top[0] + from_bottom[0]) * 0.5;
        let dy = (top[1] + bottom[1] - from_top[1] - from_bottom[1]) * 0.5;
        self.tilt_goal = calm(dx.abs() / advance.max(f32::MIN_POSITIVE));
        if !self.moving {
            self.tilt = self.tilt_goal;
        }
        let distance = dx.hypot(dy);
        if distance > REACH {
            let skipped = 1. - REACH / distance;
            for [x, y] in &mut self.ends {
                *x += dx * skipped;
                *y += dy * skipped;
            }
        }
        self.tau = if dy > 2. {
            [TRAILING, LEADING]
        } else if dy < -2. {
            [LEADING, TRAILING]
        } else {
            [horizontal; 2]
        };
        self.moving = true;
    }

    fn advance(&mut self, ms: f32) -> bool {
        if !self.moving {
            return false;
        }
        let mut remaining = 0_f32;
        for ((end, goal), tau) in self.ends.iter_mut().zip(ends(self.goal)).zip(self.tau) {
            for (value, goal) in end.iter_mut().zip(goal) {
                *value += (goal - *value) * share(ms, tau);
                remaining = remaining.max((goal - *value).abs());
            }
        }
        self.tilt += (self.tilt_goal - self.tilt) * share(ms, LEADING);
        if remaining < ARRIVED {
            *self = Self::still(self.goal);
        }
        self.moving
    }

    fn pose(&self) -> (Caret, f32) {
        if !self.moving {
            return (self.goal, 0.);
        }
        let Caret { width, height, .. } = self.goal;
        let [[top_x, top], [bottom_x, bottom]] = self.ends;
        let [[_, goal_top], [_, goal_bottom]] = ends(self.goal);
        let soft = |value: f32, limit: f32| limit * (value / limit).tanh();
        // Horizontal travel never tilts, and a tilt straightens on arrival.
        let climb = ((goal_top - top).abs() + (goal_bottom - bottom).abs()) / 10.;
        let lean = soft(bottom_x - top_x, height * LEAN) * climb.min(1.) * self.tilt;
        let extra = bottom - top - height;
        let length = height
            + if extra > 0. {
                soft(extra, STRETCH)
            } else {
                extra.max(-SQUEEZE)
            };
        let caret = Caret {
            left: (top_x + bottom_x - width) * 0.5,
            top: (top + bottom - length) * 0.5,
            width,
            height: length,
        };
        (caret, -lean.atan2(height))
    }
}

/// Moves 4 to 8 characters across are too short for a full tilt.
fn calm(characters: f32) -> f32 {
    let ease = |from: f32, to: f32| {
        let t = ((characters - from) / (to - from)).clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    1. - (1. - CALM) * ease(2.5, 4.) * (1. - ease(8., 10.5))
}

fn share(ms: f32, tau: f32) -> f32 {
    1. - (-ms / tau).exp()
}

fn blink(from: Duration, now: Duration, preferences: Preferences) -> (f32, Wake) {
    if !preferences.blink {
        return (1., Wake::Idle);
    }
    let limit = preferences
        .blink_limit
        .map_or(BLINK_LIMIT, |limit| limit.min(BLINK_LIMIT));
    let elapsed = now.saturating_sub(from);
    if elapsed >= limit {
        return (1., Wake::Idle);
    }
    // With twice the limit the first fade would already start too late.
    let cycle = preferences
        .blink_cycle
        .filter(|cycle| *cycle >= SHORTEST_CYCLE)
        .map_or(CYCLE, |cycle| cycle.min(BLINK_LIMIT * 2));
    let part = |percent: u32| cycle * percent / 100;
    let finished = elapsed.saturating_sub(SOLID).as_nanos() / cycle.as_nanos();
    let start = SOLID + cycle * finished as u32;
    let phase = elapsed.saturating_sub(start);
    let until = |percent: u32| Wake::At(from + (start + part(percent)).min(limit));
    if preferences.reduced_motion {
        return if phase < part(PLAIN_OFF) {
            (1., until(PLAIN_OFF))
        } else {
            (0., until(100))
        };
    }
    let fade = |begin: u32, end: u32| {
        let time = (phase - part(begin)).div_duration_f32(part(end) - part(begin));
        bezier(time, (0., 0.), (0.58, 1.))
    };
    if phase < part(FADE_OUT) {
        (1., until(FADE_OUT))
    } else if phase < part(HIDDEN) {
        (1. - fade(FADE_OUT, HIDDEN), Wake::Frame)
    } else if phase < part(FADE_IN) {
        (0., until(FADE_IN))
    } else {
        (fade(FADE_IN, 100), Wake::Frame)
    }
}

/// A CSS timing curve. Time is its x coordinate, which never turns back.
fn bezier(time: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    if time == 0. || time == 1. {
        return time;
    }
    let axis = |t: f32, a: f32, b: f32| {
        let u = 1. - t;
        3. * u * t * (u * a + t * b) + t * t * t
    };
    let (mut low, mut high) = (0., 1.);
    for _ in 0..20 {
        let middle = (low + high) * 0.5;
        if axis(middle, a.0, b.0) < time {
            low = middle;
        } else {
            high = middle;
        }
    }
    axis((low + high) * 0.5, a.1, b.1)
}
