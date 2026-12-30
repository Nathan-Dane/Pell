//! Derive presentation shifts from the two measured projections of one edit.
//! Keep the changed byte range and bounded final glyph spans, never old text.
use super::visual::{Lines, Shape};
use gpui::LineLayout;
use pell_design::caret::motion::{Edit, Reflow, Settling, Shift};
use std::{cell::RefCell, ops::Range, rc::Rc, sync::Arc};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub(crate) struct Pointer {
    pub selection: pell_views::presentation::Selection,
    // The collapsed press is always at selection.anchor. Keep its time
    // even when a drag or Shift-click replaces the pointer head.
    pub pressed_at: Option<std::time::Duration>,
    pub at: std::time::Duration,
    pub crossed: Option<std::time::Duration>,
}

#[derive(Default)]
pub(crate) enum Change {
    #[default]
    Same,
    Snap,
    /// Rebase at final note geometry without starting a blink cycle.
    Rest,
    Navigate,
    Extend(Pointer),
    Pointer,
    Compose,
    Edit(Edit, Placement),
}

type Spans = Vec<Arc<LineLayout>>;

#[derive(Clone, Default)]
pub(crate) struct Placement {
    pub(crate) first: usize,
    pub(crate) bytes: Range<usize>,
    pub(crate) spans: Rc<RefCell<[Spans; 6]>>,
}

pub(crate) struct Shifts<'a> {
    pub placement: &'a Placement,
    pub settling: Settling,
}

impl Shifts<'_> {
    /// Absolute projected byte of the final cluster. Underlines tied to the
    /// text use this same translation, never the moving caret's position.
    pub(crate) fn at(&self, row: usize, byte: usize) -> Option<Shift> {
        let offset = row.checked_sub(self.placement.first)?;
        let shifts = self.settling.row(offset);
        let bytes = &self.placement.bytes;
        if byte < bytes.start {
            None
        } else if byte < bytes.end {
            shifts.inserted
        } else {
            shifts.rest
        }
    }

    pub(crate) fn affects(&self, row: usize) -> bool {
        row.checked_sub(self.placement.first)
            .is_some_and(|offset| self.settling.row(offset) != Default::default())
    }
}

struct Section {
    first: usize,
    last: usize,
    count: usize,
    line_break: bool,
    end: Option<[f32; 2]>,
}

fn section(shape: &Shape<'_, impl Lines>, bytes: Range<usize>, removed: bool) -> Section {
    let first = shape.lines.owner(bytes.start);
    let last = shape.lines.owner(bytes.end);
    let visible = shape.lines.visible();
    let mut safe = visible.contains(&first) && visible.contains(&last);
    if last - first >= 6 {
        // Only the two cut rows can contribute surviving glyphs. The
        // intervening breaks alone already saturate the grapheme count.
        // Never skip checks on inserted rows or retain more final spans.
        let end = if removed && safe {
            let start = shape.at(first);
            let tail = shape.at(last);
            (start.safe()
                && tail.safe()
                && start.boundary(start.source.column(bytes.start))
                && tail.boundary(tail.source.column(bytes.end)))
            .then(|| [shape.input(last, bytes.end).x, shape.top(last)])
        } else {
            None
        };
        return Section {
            first,
            last,
            count: 3,
            line_break: true,
            end,
        };
    }
    let mut count = 0;
    let mut line_break = first != last;
    // At most six changed rows. A break (including CRLF) is one grapheme.
    if safe {
        for i in first..=last {
            let line = shape.at(i);
            let source = line.source;
            let columns = source.column(bytes.start)..source.column(bytes.end);
            safe &= line.safe() && line.boundary(columns.start) && line.boundary(columns.end);
            count += line.count(columns);
            if bytes.end > source.end && source.next > source.end {
                count += 1;
                line_break = true;
            }
        }
    } else {
        count = if bytes.is_empty() { 0 } else { 3 };
    }
    Section {
        first,
        last,
        count: count.min(3),
        line_break,
        end: safe.then(|| [shape.input(last, bytes.end).x, shape.top(last)]),
    }
}

pub(crate) fn edit(
    old: &Shape<'_, impl Lines>,
    new: &Shape<'_, impl Lines>,
    removed: Range<usize>,
    inserted: Range<usize>,
) -> Change {
    let from = section(old, removed, true);
    let to = section(new, inserted.clone(), false);
    let reflow = from.end.zip(to.end).and_then(|(before, after)| {
        (from.first == to.first).then_some(Reflow {
            before,
            after,
            rows: to.last - to.first + 1,
            right_to_left: false,
        })
    });
    Change::Edit(
        Edit {
            removed: from.count,
            inserted: to.count,
            line_break: from.line_break || to.line_break,
            reflow,
        },
        Placement {
            first: to.first,
            bytes: inserted,
            ..Default::default()
        },
    )
}
