//! Moves the edges of one highlight. Rows always take their place from the
//! current layout, so only the horizontal edges travel.
use super::super::{Arc, Direction, Row, RowId, Shaped, collect, outline};
use super::{ARRIVED, Cause, EDGE, Ghost, Head, share};
use std::{collections::HashMap, ops::Range, time::Duration};

/// More new or departing rows than this change in place.
const MOVING_ROWS: usize = 4;
const FADE: Duration = Duration::from_millis(70);
const WITHDRAW: Duration = Duration::from_millis(120);

/// Final selection geometry. Default is an empty selection.
#[derive(Default)]
pub struct Selected {
    /// Something is selected, even if none of it is in view.
    pub(super) ranged: bool,
    clip: Range<f32>,
    lines: Vec<Line>,
}

impl Selected {
    /// Takes the same arguments as `caret::selection` and reads the same rows,
    /// the visible ones plus at most one on each side. Offscreen joins are
    /// asked for here once, so sampling never needs the text layout.
    pub fn collect(
        shaped: &impl Shaped,
        row_count: usize,
        visible: Range<usize>,
        clip: Range<f32>,
        bytes: Range<usize>,
    ) -> Self {
        let ranged = !bytes.is_empty();
        let Some(found) = collect(shaped, row_count, visible, clip, bytes.clone()) else {
            return Self {
                ranged,
                ..Self::default()
            };
        };
        let (first, clip) = (found.first, found.clip);
        let count = found.lines.len();
        let lines = found
            .lines
            .into_iter()
            .enumerate()
            .map(|(i, (row, spans))| {
                let cut = [
                    spans.first().is_some_and(|span| span.start == clip.start),
                    spans.last().is_some_and(|span| span.end == clip.end),
                ];
                let joins = |adjacent: usize| {
                    let joins =
                        |x| shaped.joins_outside(first + i, first + adjacent, bytes.clone(), x);
                    [cut[0] && joins(clip.start), cut[1] && joins(clip.end)]
                };
                Line {
                    row,
                    joins_above: i.checked_sub(1).map_or([false; 2], joins),
                    joins_below: if i + 1 < count {
                        joins(i + 1)
                    } else {
                        [false; 2]
                    },
                    shown: spans.clone(),
                    goal: spans,
                    leaving: false,
                }
            })
            .collect();
        Self {
            ranged,
            clip,
            lines,
        }
    }
}

struct Line {
    row: Row,
    shown: Vec<Range<f32>>,
    goal: Vec<Range<f32>>,
    /// Continues into the neighbour beyond the start and end of the window.
    joins_above: [bool; 2],
    joins_below: [bool; 2],
    /// No longer selected. Clears once its edges meet.
    leaving: bool,
}

struct Fading {
    clip: Range<f32>,
    lines: Vec<Line>,
    start: Duration,
    length: Duration,
    withdraws: bool,
}

#[derive(Default)]
pub(super) struct Highlight {
    clip: Range<f32>,
    /// Every row of the last target, in display order.
    lines: Vec<Line>,
    ghost: Option<Fading>,
}

impl Highlight {
    /// `from` is the head before this change, where a new selection starts.
    pub fn update(
        &mut self,
        next: Selected,
        from: Option<Head>,
        cause: Cause,
        travel: bool,
        now: Duration,
    ) {
        if !travel || cause == Cause::Compose {
            self.ghost = None;
        }
        let old_clip = std::mem::replace(&mut self.clip, next.clip);
        let old = std::mem::replace(&mut self.lines, next.lines);
        let Some(top) = self
            .lines
            .iter()
            .find(|line| !line.goal.is_empty())
            .map(|line| line.row.top)
        else {
            let (length, withdraws) = match cause {
                Cause::Compose => return,
                Cause::Edit(edit) if edit.is_small() => (FADE, true),
                Cause::Edit(_) => (WITHDRAW, true),
                Cause::Navigate | Cause::Pointer => (FADE, false),
            };
            if travel && old.iter().any(|line| !line.shown.is_empty()) {
                self.ghost = Some(Fading {
                    clip: old_clip,
                    lines: old,
                    start: now,
                    length,
                    withdraws,
                });
            }
            return;
        };
        let was_empty = old.iter().all(|line| line.shown.is_empty());
        if !travel || (!was_empty && old_clip != self.clip) {
            return;
        }

        let edited = matches!(cause, Cause::Edit(_) | Cause::Compose);
        let mut old: HashMap<RowId, Line> = old
            .into_iter()
            .filter(|line| !line.shown.is_empty())
            .map(|line| (line.row.id, line))
            .collect();
        let extent = old
            .values()
            .filter(|line| !line.leaving)
            .map(|line| line.row.top..line.row.top)
            .reduce(|a, b| a.start.min(b.start)..a.end.max(b.end));
        let selected = self.lines.iter().filter(|line| !line.goal.is_empty());
        let (kept, fresh): (Vec<_>, Vec<_>) =
            selected.partition(|line| old.contains_key(&line.row.id));
        let grows = fresh.len() <= MOVING_ROWS && !(edited && extent.is_some());
        let shrinks = old.len() - kept.len() <= MOVING_ROWS && !edited;

        for line in &mut self.lines {
            let before = old.remove(&line.row.id);
            if line.goal.is_empty() {
                if let Some(before) = before
                    && shrinks
                    && let ([shown], [goal]) = (before.shown.as_slice(), before.goal.as_slice())
                {
                    // Rows after the selection close towards their start.
                    let forward = line.row.direction == Direction::Ltr;
                    let x = if (line.row.top > top) == forward {
                        shown.start.min(goal.start)
                    } else {
                        shown.end.max(goal.end)
                    };
                    line.goal.push(x..x);
                    line.shown = before.shown;
                    line.leaving = true;
                }
                continue;
            }
            match before {
                Some(before) if before.shown.len() == line.goal.len() => {
                    line.shown = before.shown;
                }
                // A changed number of intervals has no matching edges.
                Some(_) => {}
                None => {
                    if grows
                        && let [goal] = line.goal.as_slice()
                        && let Some(x) = origin(&line.row, goal, extent.as_ref(), from)
                    {
                        line.shown.clear();
                        line.shown.push(x..x);
                    }
                }
            }
        }
    }

    /// Show the target at once and drop everything that was leaving.
    pub fn place(&mut self) {
        self.ghost = None;
        for line in &mut self.lines {
            line.arrive();
        }
    }

    pub fn advance(&mut self, ms: f32) -> bool {
        let k = share(ms, EDGE);
        let mut moving = false;
        for line in &mut self.lines {
            if line.shown == line.goal && !line.leaving {
                continue;
            }
            let mut remaining = 0_f32;
            for (shown, goal) in line.shown.iter_mut().zip(&line.goal) {
                for (value, goal) in [(&mut shown.start, goal.start), (&mut shown.end, goal.end)] {
                    *value += (goal - *value) * k;
                    remaining = remaining.max((goal - *value).abs());
                }
            }
            // Arrive together, so neighbouring intervals can never cross.
            if remaining < ARRIVED {
                line.arrive();
            } else {
                moving = true;
            }
        }
        moving
    }

    pub fn loops(&self) -> Vec<Vec<Arc>> {
        trace(&self.lines, &self.clip, |_, span| span.clone())
    }

    pub fn ghost(&mut self, now: Duration) -> Option<Ghost> {
        let ghost = self
            .ghost
            .take()
            .filter(|ghost| now.saturating_sub(ghost.start) < ghost.length)?;
        let time = now
            .saturating_sub(ghost.start)
            .div_duration_f32(ghost.length);
        let width = if ghost.withdraws {
            (1. - time).powi(3)
        } else {
            1.
        };
        let loops = trace(&ghost.lines, &ghost.clip, |row, span| {
            let width = (span.end - span.start) * width;
            match row.direction {
                Direction::Ltr => span.start..span.start + width,
                Direction::Rtl => span.end - width..span.end,
            }
        });
        self.ghost = Some(ghost);
        Some(Ghost {
            loops,
            opacity: 1. - time * time,
        })
    }
}

impl Line {
    fn arrive(&mut self) {
        if self.leaving {
            self.goal.clear();
            self.leaving = false;
        }
        self.shown.clone_from(&self.goal);
    }
}

/// Where a newly selected row starts to grow. None places it at once.
fn origin(
    row: &Row,
    goal: &Range<f32>,
    extent: Option<&Range<f32>>,
    from: Option<Head>,
) -> Option<f32> {
    let (start, end) = match row.direction {
        Direction::Ltr => (goal.start, goal.end),
        Direction::Rtl => (goal.end, goal.start),
    };
    let (first, last) = match (extent, from) {
        (Some(extent), _) => (extent.start, extent.end),
        (None, Some(head)) if head.row.id == row.id => {
            return Some(head.stop.x.clamp(goal.start, goal.end));
        }
        (None, Some(head)) => (head.row.top, head.row.top),
        (None, None) => return None,
    };
    if row.top > last {
        Some(start)
    } else if row.top < first {
        Some(end)
    } else {
        None
    }
}

fn trace(
    lines: &[Line],
    clip: &Range<f32>,
    span: impl Fn(&Row, &Range<f32>) -> Range<f32>,
) -> Vec<Vec<Arc>> {
    // Keep rows without intervals, which can still join beyond the window.
    let rows: Vec<_> = lines
        .iter()
        .map(|line| {
            let mut spans = Vec::with_capacity(line.shown.len());
            spans.extend(line.shown.iter().map(|shown| span(&line.row, shown)));
            spans.retain(|span| !span.is_empty());
            (line.row, spans)
        })
        .collect();
    outline(&rows, clip, |i, adjacent, x| {
        let line = &lines[i];
        let joins = if adjacent < i {
            line.joins_above
        } else {
            line.joins_below
        };
        joins[usize::from(x == clip.end)]
    })
}
