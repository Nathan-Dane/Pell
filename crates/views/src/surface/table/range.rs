//! Only the active cell lives in file coordinates. All ranges belong to one
//! index and one display order, and disappear when either is replaced.
use super::{GridState, IndexKey, TablePane};
use std::{
    ops::{Deref, DerefMut, Range},
    sync::Arc,
};

type Point = (usize, usize);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RangeMode {
    Replace,
    Extend,
    Toggle,
}

/// Half-open display coordinates, including row zero for a named header.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectionRect {
    pub rows: Range<usize>,
    pub columns: Range<usize>,
}

impl SelectionRect {
    fn between((r, c): Point, (y, x): Point) -> Self {
        Self {
            rows: r.min(y)..r.max(y) + 1,
            columns: c.min(x)..c.max(x) + 1,
        }
    }

    fn contains(&self, (r, c): Point) -> bool {
        self.rows.contains(&r) && self.columns.contains(&c)
    }

    // Split only intersecting rectangles. The middle strip can have two
    // surviving pieces. Top and bottom retain their entire width.
    fn subtract(&self, cut: &Self, out: &mut Vec<Self>) {
        let rows = self.rows.start.max(cut.rows.start)..self.rows.end.min(cut.rows.end);
        if rows.is_empty()
            || self.columns.end <= cut.columns.start
            || self.columns.start >= cut.columns.end
        {
            out.push(self.clone());
            return;
        }
        let mut push = |rows: Range<usize>, columns: Range<usize>| {
            if !rows.is_empty() && !columns.is_empty() {
                out.push(Self { rows, columns });
            }
        };
        push(self.rows.start..rows.start, self.columns.clone());
        push(rows.end..self.rows.end, self.columns.clone());
        push(rows.clone(), self.columns.start..cut.columns.start);
        push(rows, cut.columns.end..self.columns.end);
    }
}

/// A snapshot for one display projection. Rectangles never overlap.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    rects: Arc<[SelectionRect]>,
    count: usize,
}

impl Selection {
    fn change(&self, cut: SelectionRect, add: bool) -> Self {
        let mut rects = Vec::with_capacity(self.rects.len() + 1);
        for rect in self.rects.iter() {
            rect.subtract(&cut, &mut rects);
        }
        if add {
            rects.push(cut);
        }
        let count = rects.iter().map(|r| r.rows.len() * r.columns.len()).sum();
        Self {
            rects: rects.into(),
            count,
        }
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn contains(&self, row: usize, column: usize) -> bool {
        self.rects.iter().any(|q| q.contains((row, column)))
    }

    pub fn rectangles(&self) -> &[SelectionRect] {
        &self.rects
    }

    pub fn bounds(&self) -> Option<SelectionRect> {
        self.rects.iter().cloned().reduce(|a, b| SelectionRect {
            rows: a.rows.start.min(b.rows.start)..a.rows.end.max(b.rows.end),
            columns: a.columns.start.min(b.columns.start)..a.columns.end.max(b.columns.end),
        })
    }

    pub fn rows(&self) -> Vec<Range<usize>> {
        merged(self.rects.iter().map(|r| r.rows.clone()))
    }

    /// None returns the union across all rows, for the columns of a TSV grid.
    pub fn columns(&self, row: Option<usize>) -> Vec<Range<usize>> {
        merged(
            self.rects
                .iter()
                .filter(|r| row.is_none_or(|i| r.rows.contains(&i)))
                .map(|r| r.columns.clone()),
        )
    }
}

fn merged(spans: impl Iterator<Item = Range<usize>>) -> Vec<Range<usize>> {
    let mut spans: Vec<_> = spans.collect();
    spans.sort_unstable_by_key(|r| r.start);
    spans.dedup_by(|next, prev| {
        if next.start > prev.end {
            return false;
        }
        prev.end = prev.end.max(next.end);
        true
    });
    spans
}

pub(super) struct Multi {
    key: IndexKey,
    selected: Selection,
    head: Point,
    base: Selection,
}

impl TablePane {
    /// A grip move in file order permutes records, including unselected
    /// records between the source and destination. Keep the same data selected.
    pub(super) fn remap_drag(
        &mut self,
        previous: IndexKey,
        current: IndexKey,
        from: usize,
        to: usize,
    ) {
        let moved = |row: usize| {
            if row == from {
                to
            } else if from < row && row <= to {
                row - 1
            } else if to <= row && row < from {
                row + 1
            } else {
                row
            }
        };
        let range = self.range.take().filter(|m| m.key == previous);
        self.follow_source = false;
        self.set_selected(self.cursor.selected.map(|(r, c)| (moved(r), c)));
        if let Some(mut range) = range {
            range.key = current;
            range.head.0 = moved(range.head.0);
            // Split at the moved record and at its insertion boundary.
            // Each remaining interval translates as a unit, regardless of size.
            for selection in [&mut range.selected, &mut range.base] {
                let mut rects = Vec::new();
                for rect in selection.rectangles() {
                    let mut start = rect.rows.start;
                    for boundary in [
                        from.min(to),
                        from,
                        from + 1,
                        from.max(to) + 1,
                        rect.rows.end,
                    ] {
                        let end = boundary.min(rect.rows.end);
                        if start >= end {
                            continue;
                        }
                        let first = moved(start);
                        rects.push(SelectionRect {
                            rows: first..first + (end - start),
                            columns: rect.columns.clone(),
                        });
                        start = end;
                    }
                }
                selection.rects = rects.into();
            }
            self.range = Some(range);
        }
    }
}

pub(super) struct Sweep {
    key: IndexKey,
    from: Point,
    base: Selection,
    remove_on_click: bool,
}

impl<S: Deref<Target = TablePane>> GridState<'_, S> {
    fn multi(&self) -> Option<&Multi> {
        self.state
            .range
            .as_ref()
            .filter(|m| m.key == self.index_key())
    }

    pub fn selection_anchor(&self) -> Option<Point> {
        let (record, c) = self.selected?;
        Some((self.display_row(record)?, c))
    }

    pub fn selection_head(&self) -> Option<Point> {
        self.multi()
            .map(|m| m.head)
            .or_else(|| self.selection_anchor())
    }

    /// Read the cached count without building a rectangle for a single cell.
    pub fn selection_count(&self) -> usize {
        self.multi().map_or_else(
            || usize::from(self.selection_anchor().is_some()),
            |m| m.selected.count(),
        )
    }

    pub fn selection(&self) -> Selection {
        if let Some(m) = self.multi() {
            return m.selected.clone();
        }
        let empty = Selection::default();
        match self.selection_anchor() {
            Some(p) => empty.change(SelectionRect::between(p, p), true),
            None => empty,
        }
    }

    fn same_band(&self, a: Point, b: Point) -> bool {
        !self.header() || (a.0 == 0) == (b.0 == 0)
    }
}

impl<S: DerefMut<Target = TablePane>> GridState<'_, S> {
    fn choose(&mut self, selected: Selection, anchor: Point, head: Point, base: Selection) {
        let Some(last) = selected.rects.last() else {
            self.set_selected(None);
            return;
        };
        let (row, c) = if selected.contains(anchor.0, anchor.1) {
            anchor
        } else {
            (last.rows.start, last.columns.start)
        };
        let head = if selected.contains(head.0, head.1) {
            head
        } else {
            (row, c)
        };
        self.set_selected(self.file_record(row).map(|id| (id, c)));
        if selected.count > 1 {
            self.state.movement = None;
            self.state.selection_generation = self
                .state
                .selection_generation
                .checked_add(1)
                .expect("selection generation exhausted");
            self.state.range = Some(Multi {
                key: self.index_key(),
                selected,
                head,
                base,
            });
        }
    }

    /// Restore a range only after a checked value-only edit in the same display order.
    pub fn restore_range(&mut self, selection: Selection, anchor: Point, head: Point) -> bool {
        if !selection.contains(anchor.0, anchor.1)
            || !selection.contains(head.0, head.1)
            || selection.rectangles().iter().any(|r| {
                r.rows.end > self.display_rows()
                    || r.columns.end > self.index().columns()
                    || !self.same_band(anchor, (r.rows.start, 0))
                    || !self.same_band(anchor, (r.rows.end - 1, 0))
            })
        {
            return false;
        }
        self.choose(selection, anchor, head, Selection::default());
        true
    }

    fn subtract(&mut self, base: Selection, cut: SelectionRect) {
        let anchor = self.selection_anchor().expect("selected cell");
        self.choose(
            base.change(cut, false),
            anchor,
            anchor,
            Selection::default(),
        );
    }

    /// Press in display coordinates. Toggle removal waits for release so a
    /// drag starting inside the selection can add to the original shape.
    pub fn begin_range(&mut self, p: Point, mode: RangeMode) -> bool {
        self.state.sweep = None;
        if p.0 >= self.display_rows() || p.1 >= self.index.columns() {
            return false;
        }
        let (from, base) = match (mode, self.selection_anchor()) {
            (RangeMode::Extend, Some(a)) => {
                (a, self.multi().map(|m| m.base.clone()).unwrap_or_default())
            }
            (RangeMode::Toggle, Some(a)) if self.same_band(a, p) => (p, self.selection()),
            _ => (p, Selection::default()),
        };
        let remove_on_click = mode == RangeMode::Toggle && base.contains(p.0, p.1);
        self.state.sweep = Some(Sweep {
            key: self.index_key(),
            from,
            base,
            remove_on_click,
        });
        remove_on_click || self.drag_range(p)
    }

    /// Call only after crossing the native drag threshold. Clamp to the
    /// anchor's band even when the pointer leaves the grid.
    pub fn drag_range(&mut self, p: Point) -> bool {
        let Some(mut sweep) = self
            .state
            .sweep
            .take()
            .filter(|s| s.key == self.index_key())
        else {
            return false;
        };
        sweep.remove_on_click = false;
        let row = if self.header() && sweep.from.0 == 0 {
            0
        } else {
            p.0.clamp(usize::from(self.header()), self.display_rows() - 1)
        };
        let head = (row, p.1.min(self.index.columns() - 1));
        let next = sweep
            .base
            .change(SelectionRect::between(sweep.from, head), true);
        self.choose(next, sweep.from, head, sweep.base.clone());
        self.state.sweep = Some(sweep);
        true
    }

    /// Pass false on capture loss to discard a deferred toggle.
    pub fn end_range(&mut self, released: bool) {
        if let Some(s) = self.state.sweep.take()
            && released
            && s.remove_on_click
            && s.key == self.index_key()
        {
            self.subtract(s.base, SelectionRect::between(s.from, s.from));
        }
    }

    pub fn extend_range(&mut self, head: Point) -> bool {
        let Some(a) = self.selection_anchor() else {
            return false;
        };
        let base = self.multi().map(|m| m.base.clone()).unwrap_or_default();
        self.state.sweep = Some(Sweep {
            key: self.index_key(),
            from: a,
            base,
            remove_on_click: false,
        });
        let changed = self.drag_range(head);
        self.end_range(false);
        changed
    }

    pub fn select_row(&mut self, row: usize, mode: RangeMode) -> bool {
        let Some(last) = self.index.columns().checked_sub(1) else {
            return false;
        };
        if row >= self.display_rows() || (row == 0 && self.header()) {
            return false;
        }
        let active = self.selection_anchor();
        let mut anchor = (row, active.map_or(0, |p| p.1));
        let mut base = Selection::default();
        if let Some(a) = active.filter(|&a| self.same_band(a, anchor)) {
            match mode {
                RangeMode::Extend => anchor = (a.0, 0),
                RangeMode::Toggle => {
                    anchor.1 = 0;
                    base = self.selection();
                    if matches!(base.columns(Some(row)).as_slice(), [span] if *span == (0..last + 1))
                    {
                        self.subtract(base, SelectionRect::between((row, 0), (row, last)));
                        return true;
                    }
                }
                RangeMode::Replace => {}
            }
        }
        let head = (row, last);
        self.choose(
            base.change(SelectionRect::between((anchor.0, 0), head), true),
            anchor,
            head,
            base,
        );
        true
    }

    pub fn select_all_data(&mut self) -> bool {
        let first = usize::from(self.header());
        if self.display_rows() <= first || self.index.columns() == 0 {
            return false;
        }
        let (r, c) = self.selection_anchor().unwrap_or((first, 0));
        let head = (self.display_rows() - 1, self.index.columns() - 1);
        let base = Selection::default();
        self.choose(
            base.change(SelectionRect::between((first, 0), head), true),
            (r.max(first), c),
            head,
            base,
        );
        true
    }

    pub fn escape_range(&mut self) -> bool {
        let had = self.selected.is_some();
        self.set_selected(self.multi().and(self.selected));
        had
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        presentation::gallery_table::example,
        surface::table::{Direction, Order},
    };

    #[test]
    fn toggle_release_can_be_cancelled_and_last_cell_can_be_removed() {
        let mut g = example();
        g.set_selected(Some((1, 1)));
        g.begin_range((1, 1), RangeMode::Toggle);
        g.end_range(false);
        assert_eq!(g.selected, Some((1, 1)));
        g.begin_range((1, 1), RangeMode::Toggle);
        g.end_range(true);
        assert_eq!(g.selected, None);
        assert!(!g.begin_range((usize::MAX, 0), RangeMode::Replace));
        assert_eq!(g.selection().bounds(), None);
    }

    #[test]
    fn additive_drag_uses_press_baseline_even_on_selected_cells() {
        let mut g = example();
        g.begin_range((1, 0), RangeMode::Replace);
        g.drag_range((2, 1));
        g.end_range(true);
        g.begin_range((2, 1), RangeMode::Toggle);
        g.drag_range((3, 2));
        assert_eq!(g.selection().count(), 7);
        g.drag_range((1, 2));
        g.end_range(true);
        assert_eq!(g.selection().count(), 6);
        assert_eq!(
            g.selection()
                .rows()
                .into_iter()
                .flatten()
                .collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(g.selection_anchor(), Some((2, 1)));
        g.extend_range((3, 1));
        assert_eq!(g.selection().count(), 5);
        assert_eq!(g.selection_head(), Some((3, 1)));
        g.begin_range((2, 1), RangeMode::Toggle);
        g.end_range(true);
        assert_eq!(g.selection().count(), 4);
        assert!(!g.selection().contains(2, 1));
        let (r, c) = g.selection_anchor().expect("active cell");
        assert!(g.selection().contains(r, c));
        assert!(g.escape_range());
        assert_eq!(g.selection().count(), 1);
        assert!(g.escape_range());
        assert!(!g.escape_range());
    }

    #[test]
    fn headers_and_body_stay_separate_and_rows_leave_sparse_intervals() {
        let mut g = example();
        g.set_header(true);
        g.begin_range((0, 1), RangeMode::Replace);
        g.drag_range((3, 2));
        assert_eq!(
            g.selection().bounds().expect("nonempty selection").rows,
            0..1
        );
        g.begin_range((2, 0), RangeMode::Toggle);
        g.end_range(true);
        assert_eq!(g.selection().count(), 1);
        g.extend_range((0, 2));
        assert_eq!(
            g.selection().bounds().expect("nonempty selection").rows,
            1..3
        );
        g.select_all_data();
        assert_eq!(g.selection().rectangles().len(), 1);
        assert_eq!(g.selection().count(), 9);
        g.select_row(2, RangeMode::Toggle);
        assert_eq!(g.selection().rows(), vec![1..2, 3..4]);
        g.begin_range((1, 1), RangeMode::Toggle);
        g.end_range(true);
        assert_eq!(g.selection().columns(Some(1)), vec![0..1, 2..3]);
        assert_eq!(
            g.selection()
                .columns(None)
                .into_iter()
                .flatten()
                .collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        g.select_row(3, RangeMode::Replace);
        g.select_row(1, RangeMode::Extend);
        assert_eq!(g.selection().count(), 9);
        g.set_header(false);
        assert_eq!(g.selection().count(), 1);
    }

    #[test]
    fn checked_value_edit_keeps_sparse_shape_and_head() {
        let mut g = example();
        g.select_all_data();
        g.begin_range((1, 1), RangeMode::Toggle);
        g.end_range(true);
        let shape = g.selection();
        g.set_selected(Some((0, 0)));
        assert!(g.restore_range(shape.clone(), (0, 0), (2, 2)));
        assert_eq!(g.selection(), shape);
        assert_eq!(g.selection_head(), Some((2, 2)));
        assert!(!g.restore_range(shape, (1, 1), (2, 2)));
    }

    #[test]
    fn accepted_projection_and_new_index_retire_ranges_but_layout_does_not() {
        let mut g = example();
        g.set_selected(Some((1, 1)));
        g.select_all_data();
        g.set_compact(true);
        g.set_requested_pins(1);
        assert_eq!(g.selection().count(), 12);
        let work = g
            .start_order(Order {
                sort: Some((0, Direction::Ascending)),
                filter: None,
            })
            .expect("valid sort");
        g.accept_order(work.run(|| false).expect("sorted rows"))
            .expect("current order");
        assert_eq!(g.selection().count(), 1);
        assert_eq!(g.selected, Some((1, 1)));
        assert_ne!(g.selection_anchor(), g.selected);
        g.begin_range((1, 1), RangeMode::Replace);
        assert_eq!(g.selected, Some((g.file_record(1).expect("second row"), 1)));
        g.drag_range((2, 2));
        g.index.key.content = super::super::ContentKey::Custom(2);
        assert_eq!(g.selection().count(), 1);
        assert!(!g.drag_range((3, 2)));
    }
}
