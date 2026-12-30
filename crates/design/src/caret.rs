//! Geometry in logical pixels of one shaped snapshot. Adapters must subtract a
//! shared nearby origin on both axes before converting to f32. Use that
//! frame for rows, stops, spans, hits and clips. Rebase remembered x when
//! the origin moves. Apply the remaining viewport transform at paint time.
use std::ops::Range;

mod contour;
pub use contour::Arc;
#[cfg(test)]
mod tests;

/// Stable across placement changes. Row numbers are local to the block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RowId {
    pub block: u64,
    pub row: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Ltr,
    Rtl,
}

/// Which run supplies the stop at a shared UTF-8 byte boundary. This has
/// no bearing on how an edit maps an insertion at that byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Previous,
    Next,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub byte: usize,
    pub side: Side,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub position: Position,
    pub x: f32,
    pub direction: Direction,
}

/// Native line box and type metrics. Ascent and descent are positive
/// distances from the baseline. Adjacent boxes share an exact boundary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub id: RowId,
    pub top: f32,
    pub bottom: f32,
    pub baseline: f32,
    pub ascent: f32,
    pub descent: f32,
    pub font_size: f32,
    pub direction: Direction,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Row {
    fn radius(self) -> f32 {
        (self.bottom - self.top) * 0.2
    }

    pub fn caret(self, stop: Stop) -> Caret {
        let height = 1.25 * self.font_size;
        Caret {
            left: stop.x - 1.,
            top: (self.top + self.bottom - height) * 0.5,
            width: 2.,
            height,
        }
    }
}

/// Physical left-to-right intervals, possibly disjoint in a mixed run.
/// Supply the x of a selected line start and selected hard break even
/// when no glyph is visible (including an empty selected line).
#[derive(Default)]
pub struct Spans {
    pub intervals: Vec<Range<f32>>,
    pub line_start: Option<f32>,
    pub line_break: Option<f32>,
}

/// Indexed access to unwrapped rows in display order. Byte offsets are
/// absolute in the shaped projection. Return None for unavailable stops.
/// Seek directly to the requested row and x window, including on long lines.
pub trait Shaped {
    fn row(&self, index: usize) -> Row;
    fn stop(&self, index: usize, position: Position) -> Option<Stop>;
    fn nearest(&self, index: usize, x: f32) -> Option<Stop>;
    fn spans(&self, index: usize, bytes: Range<usize>, clip: Range<f32>) -> Spans;

    /// At a horizontal cut, does the full selected interval reaching x
    /// overlap a selected interval on the adjacent row beyond the cut?
    /// Use indexed coverage including line extensions, without enumerating
    /// offscreen spans. Only needed where no local overlap was found.
    fn joins_outside(&self, index: usize, adjacent: usize, bytes: Range<usize>, x: f32) -> bool;
}

/// Keep the returned goal across successive moves, even through short lines.
/// The host chooses the adjacent row and handles document boundaries.
pub fn vertical(
    shaped: &impl Shaped,
    current: Stop,
    target_row: usize,
    remembered_x: Option<f32>,
) -> Option<(Stop, f32)> {
    let x = remembered_x.unwrap_or(current.x);
    Some((shaped.nearest(target_row, x)?, x))
}

/// Return compound fill loops for the visible row range plus at most one
/// neighbour on each side. The loops include horizontal overscan. Mask
/// the fill to the original viewport on both axes at paint time.
pub fn selection(
    shaped: &impl Shaped,
    row_count: usize,
    visible: Range<usize>,
    clip: Range<f32>,
    bytes: Range<usize>,
) -> Vec<Vec<Arc>> {
    if visible.is_empty() || visible.start >= row_count || clip.is_empty() || bytes.is_empty() {
        return Vec::new();
    }
    let indices = visible.start.saturating_sub(1)..visible.end.saturating_add(1).min(row_count);
    let first = indices.start;
    let rows: Vec<_> = indices.map(|i| shaped.row(i)).collect();
    // A cut must leave room for both halves of a rounded step. Use one
    // window across rows so unequal heights cannot introduce a new step.
    let margin = 2. * rows.iter().map(|row| row.radius()).fold(0., f32::max);
    let clip = clip.start - margin..clip.end + margin;
    let lines: Vec<_> = rows
        .into_iter()
        .enumerate()
        .map(|(offset, row)| {
            let i = first + offset;
            let mut spans = shaped.spans(i, bytes.clone(), clip.clone());
            let outward = match row.direction {
                Direction::Ltr => 1.,
                Direction::Rtl => -1.,
            };
            for (edge, extension) in [(spans.line_start, -3.), (spans.line_break, 8.)] {
                if let Some(x) = edge {
                    let end = x + outward * extension;
                    spans.intervals.push(x.min(end)..x.max(end));
                }
            }
            let mut intervals = spans.intervals;
            intervals.retain_mut(|span| {
                span.start = span.start.max(clip.start);
                span.end = span.end.min(clip.end);
                !span.is_empty()
            });
            intervals.sort_unstable_by(|a, b| a.start.total_cmp(&b.start));
            intervals.dedup_by(|next, prev| {
                if next.start > prev.end {
                    return false;
                }
                prev.end = prev.end.max(next.end);
                true
            });
            (row, intervals)
        })
        .collect();
    contour::trace(&lines, |i, adjacent, span| {
        let joined = |x| shaped.joins_outside(first + i, first + adjacent, bytes.clone(), x);
        (span.start == clip.start && joined(clip.start))
            || (span.end == clip.end && joined(clip.end))
    })
}
