use super::{BOTTOM_CLEARANCE, GUTTER, Layout, Scroll, bottom_scroll};

const LEADING_MARGIN: f64 = 16.;
const TRAILING_MARGIN: f64 = 22.;

/// Zero-based display coordinates. A pinned header is row zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub row: usize,
    pub column: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Movement {
    Up,
    Down,
    Left,
    Right,
    FirstRow,
    LastRow,
    FirstColumn,
    LastColumn,
    FirstCell,
    LastCell,
    PageUp,
    PageDown,
}

impl Layout<'_> {
    /// Move within the current projection. Home and End go to the first
    /// and last columns, or the first and last cells for table-wide jumps.
    pub fn navigate(&self, from: Cell, movement: Movement) -> Option<(Cell, Scroll)> {
        if !self.contains_cell(from) {
            return None;
        }
        let last_row = self.view.records - 1;
        let last_column = self.columns.edges.len() - 2;
        let page = || {
            if let Some(fit) = self.fit {
                return fit
                    .records
                    .saturating_sub(usize::from(self.view.header) + 1)
                    .max(1);
            }
            let bottom = self.view.height - BOTTOM_CLEARANCE;
            // Division can round an exact fit down. Check the nearest row
            // boundary using the same pixel placement as row_top.
            let nearest = ((bottom - self.top) / self.row_height).round() as usize;
            let whole_rows = if self.top + nearest as f32 * self.row_height > bottom {
                nearest.saturating_sub(1)
            } else {
                nearest
            };
            whole_rows.saturating_sub(1).max(1)
        };
        let Cell {
            mut row,
            mut column,
        } = from;
        match movement {
            Movement::Up => row = row.saturating_sub(1),
            Movement::Down => row = (row + 1).min(last_row),
            Movement::Left => column = column.saturating_sub(1),
            Movement::Right => column = (column + 1).min(last_column),
            Movement::FirstRow => row = 0,
            Movement::LastRow => row = last_row,
            Movement::FirstColumn => column = 0,
            Movement::LastColumn => column = last_column,
            Movement::FirstCell => (row, column) = (0, 0),
            Movement::LastCell => (row, column) = (last_row, last_column),
            Movement::PageUp => row = row.saturating_sub(page()),
            Movement::PageDown => row = row.saturating_add(page()).min(last_row),
        }
        let target = Cell { row, column };
        Some((target, self.reveal(target)?))
    }

    fn contains_cell(&self, cell: Cell) -> bool {
        cell.row < self.view.records && cell.column < self.columns.edges.len() - 1
    }

    /// Keep a supplied cell visible without moving either pinned axis.
    /// Reject positions outside the current projection.
    pub fn reveal(&self, cell: Cell) -> Option<Scroll> {
        if !self.contains_cell(cell) {
            return None;
        }
        if self.is_fitted() {
            return Some(self.scroll);
        }
        let mut scroll = self.scroll;
        let base = usize::from(self.view.header);
        if cell.row >= base {
            let bottom = bottom_scroll(
                cell.row + 1,
                base,
                self.view.height - self.top,
                self.row_height,
            );
            let current = (scroll.record, scroll.offset);
            if current > (cell.row, 0.) {
                (scroll.record, scroll.offset) = (cell.row, 0.);
            } else if current < bottom {
                (scroll.record, scroll.offset) = bottom;
            }
        }
        if cell.column >= self.pins {
            // Prefer the leading edge clear of the fade when both margins
            // cannot fit, including for cells wider than the scrolling area.
            let edges = &self.columns.edges;
            let left = edges[cell.column] - edges[self.pins];
            let right = edges[cell.column + 1] - f64::from(self.view.width - GUTTER);
            scroll.x = f64::from(scroll.x)
                .max(right + TRAILING_MARGIN)
                .min(left - LEADING_MARGIN)
                .max(0.) as f32;
        }
        Some(self.columns.layout(self.view, scroll).scroll())
    }
}
