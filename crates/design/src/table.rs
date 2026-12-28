//! Table placement in viewport-local logical pixels. Indices are zero-based
//! display positions, including record zero when it replaces the number strip.
//! The caller owns ordering, drag permissions and the mapping to source records.
use std::ops::Range;

mod drag;
mod fit;
pub mod motion;
mod navigation;
mod range;
pub use range::RangeArc;
pub mod tools;
pub use drag::{DragPreview, RowDrag, RowMove};
use fit::Fit;
pub use fit::{Automatic, Bounds};
pub use navigation::{Cell, Movement};

pub const GUTTER: f32 = 60.;
const NUMBER_WIDTH: f32 = 24.;
const ABOVE: f32 = 17.;
const STRIP: f32 = 24.;
const MIN_SCROLLING: f32 = 110.;
const FADE: f32 = 14.;
const RIGHT_CLEARANCE: f32 = 20.;
const BOTTOM_CLEARANCE: f32 = 100.;
/// Space below the last row when the preview hides the toolbar.
pub const PREVIEW_CLEARANCE: f32 = 20.;

/// Rebuild only when measured widths or zoom change. Accumulate in double
/// precision so distant columns retain their local widths after scrolling.
pub struct Columns {
    edges: Vec<f64>,
    zoom: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub records: usize,
    pub compact: bool,
    pub row_numbers: bool,
    pub header: bool,
    pub pins: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scroll {
    /// First body record. A pinned header advances the minimum to one.
    pub record: usize,
    /// Pixels hidden above the body, including fractional pixels.
    pub offset: f32,
    pub x: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Number(usize),
    Grip(usize),
    Cell { row: usize, column: usize },
}

impl Hit {
    /// Display row under the pointer. Generated column numbers have no row.
    pub fn row(self) -> Option<usize> {
        match self {
            Self::Cell { row, .. } | Self::Grip(row) => Some(row),
            Self::Number(_) => None,
        }
    }
}

pub struct Layout<'a> {
    columns: &'a Columns,
    fit: Option<Fit>,
    view: Viewport,
    scroll: Scroll,
    row_height: f32,
    top: f32,
    pins: usize,
    max_pins: usize,
    max_x: f32,
    moving: Range<usize>,
    rows: Range<usize>,
}

impl Viewport {
    fn gutter_width(self) -> f32 {
        if self.row_numbers {
            GUTTER
        } else {
            GUTTER - NUMBER_WIDTH
        }
    }
}

// Work back from an exclusive end in local units. Never convert an
// absolute record index into a floating-point pixel position.
fn bottom_scroll(end: usize, base: usize, body: f32, row_height: f32) -> (usize, f32) {
    scroll_limit(end, base, body - BOTTOM_CLEARANCE, row_height)
}

fn scroll_limit(end: usize, base: usize, available: f32, row_height: f32) -> (usize, f32) {
    let visible = available.max(row_height);
    let needed = (visible / row_height).ceil() as usize;
    if needed > end - base {
        return (base, 0.);
    }
    (end - needed, (needed as f32 * row_height - visible).max(0.))
}

impl Columns {
    /// Unzoomed measurements must be positive and finite, as must zoom.
    pub fn new(widths: &[f32], zoom: f32) -> Option<Self> {
        Self::measure(widths.iter().copied(), zoom)
    }

    fn measure(widths: impl ExactSizeIterator<Item = f32>, zoom: f32) -> Option<Self> {
        if !zoom.is_finite() || zoom <= 0. || !(32. * zoom).is_finite() {
            return None;
        }
        let mut edges = Vec::with_capacity(widths.len() + 1);
        let mut end = 0.;
        edges.push(end);
        for width in widths {
            let next = end + f64::from(width) * f64::from(zoom);
            if !next.is_finite() || next <= end || next > f64::from(f32::MAX) {
                return None;
            }
            edges.push(next);
            end = next;
        }
        Some(Self { edges, zoom })
    }

    /// The viewport includes space under the bottom controls. Reserve room
    /// to scroll the last row clear of them, even on a short client.
    pub fn layout(&self, view: Viewport, scroll: Scroll) -> Layout<'_> {
        self.scrolling(view, scroll, 0.)
    }

    /// A read-only style preview has no bottom toolbar to clear.
    pub fn preview_layout(&self, view: Viewport, scroll: Scroll) -> Layout<'_> {
        self.scrolling_with_clearance(view, scroll, 0., PREVIEW_CLEARANCE)
    }

    fn scrolling(&self, view: Viewport, scroll: Scroll, held: f32) -> Layout<'_> {
        self.scrolling_with_clearance(view, scroll, held, BOTTOM_CLEARANCE)
    }

    fn scrolling_with_clearance(
        &self,
        view: Viewport,
        mut scroll: Scroll,
        held: f32,
        clearance: f32,
    ) -> Layout<'_> {
        let row_height = if view.compact { 24. } else { 32. } * self.zoom;
        let base = usize::from(view.header && view.records > 0);
        let top = ABOVE + if base == 1 { row_height } else { STRIP };
        let body = (view.height - top).max(0.);
        let (last, limit) = scroll_limit(view.records, base, body - clearance, row_height);
        // A placed edge can round to an exact pixel (5 * 35.2 becomes
        // 176). Snap that pixel to the edge before splitting the row count.
        let offset = if scroll.offset.is_finite() {
            scroll.offset.max(0.)
        } else {
            0.
        };
        let mut rows = f64::from(offset) / f64::from(row_height);
        if rows.round() as f32 * row_height == offset {
            rows = rows.round();
        }
        scroll.record = scroll.record.max(base).saturating_add(rows as usize);
        scroll.offset = (rows.fract() * f64::from(row_height)) as f32;
        if scroll.record > last || (scroll.record == last && scroll.offset > limit) {
            scroll.record = last;
            scroll.offset = limit;
        }
        let count = if body > 0. {
            ((body + scroll.offset) / row_height).ceil() as usize
        } else {
            0
        };
        let rows = scroll.record..scroll.record.saturating_add(count).min(view.records);
        Layout {
            columns: self,
            fit: None,
            view,
            scroll,
            row_height,
            top,
            pins: 0,
            max_pins: 0,
            max_x: 0.,
            moving: 0..0,
            rows,
        }
        .horizontal(held)
    }
}

impl Layout<'_> {
    fn horizontal(mut self, held: f32) -> Self {
        let edges = &self.columns.edges;
        let n = edges.len() - 1;
        let width = self.view.width;
        let right = self.edge(edges[n], 0.);
        let clearance = RIGHT_CLEARANCE * self.fit.map_or(1., |fit| fit.zoom);
        self.max_x = (right + clearance - width).max(held);
        self.scroll.x = self.scroll.x.max(0.).min(self.max_x);
        self.max_pins = edges[..n]
            .partition_point(|&x| width - self.edge(x, 0.) >= MIN_SCROLLING)
            .saturating_sub(1);
        self.pins = self.view.pins.min(self.max_pins);
        let boundary = self.boundary();
        let first = edges[1..].partition_point(|&x| self.edge(x, self.scroll.x) <= boundary);
        let end = edges[..n].partition_point(|&x| self.edge(x, self.scroll.x) < width);
        self.moving = first..end.max(first);
        self
    }

    /// Extend only the paint ranges under an overlay. Keep the scroll limits,
    /// pins and cell positions calculated for the unobscured viewport.
    pub fn extend_preview_paint(&mut self, width: f32, height: f32) {
        if self.is_fitted() {
            return;
        }
        if width > self.view.width {
            let edges = &self.columns.edges;
            let end =
                edges[..edges.len() - 1].partition_point(|&x| self.edge(x, self.scroll.x) < width);
            self.moving.end = self.moving.end.max(end);
        }
        if height > self.view.height {
            let count =
                ((height - self.top + self.scroll.offset) / self.row_height).ceil() as usize;
            self.rows.end = self
                .scroll
                .record
                .saturating_add(count)
                .min(self.view.records);
        }
    }

    pub fn scroll(&self) -> Scroll {
        self.scroll
    }

    pub fn max_pins(&self) -> usize {
        self.max_pins
    }

    /// Request these two ranges independently, skipping any hidden middle.
    pub fn columns(&self) -> [Range<usize>; 2] {
        [0..self.pins, self.moving.clone()]
    }

    pub fn is_fitted(&self) -> bool {
        self.fit.is_some()
    }

    pub fn zoom(&self) -> f32 {
        self.fit.map_or(self.columns.zoom, |fit| fit.zoom)
    }

    /// Start of the row handle after the (possibly clipped) insertion strip.
    pub fn grip_start(&self) -> f32 {
        (self.gutter().end - (self.view.gutter_width() - 20.) * self.zoom())
            .max(self.gutter().start)
    }

    /// Left edge of the number band, or the first cell when numbers are hidden.
    pub fn number_start(&self) -> f32 {
        let gutter = self.gutter();
        if self.row_numbers() {
            (gutter.end - NUMBER_WIDTH * self.zoom()).max(gutter.start)
        } else {
            gutter.end
        }
    }

    pub fn row_numbers(&self) -> bool {
        self.view.row_numbers
    }

    pub fn row_height(&self) -> f32 {
        self.row_height
    }

    /// The number strip or pinned header, in viewport coordinates.
    pub fn heading(&self) -> Range<f32> {
        let start = match self.fit {
            Some(fit) if self.scroll.record == 0 => fit.first - (STRIP * fit.zoom).round(),
            Some(fit) => fit.first,
            None => ABOVE,
        };
        start..self.top
    }

    pub fn gutter(&self) -> Range<f32> {
        self.fit
            .map_or(0.0..self.view.gutter_width(), |fit| fit.left..fit.cells)
    }

    fn edge(&self, edge: f64, shift: f32) -> f32 {
        match self.fit {
            Some(fit) => fit.edge(edge) - shift,
            None => self.view.gutter_width() + (edge - f64::from(shift)) as f32,
        }
    }

    /// Visible body only.
    pub fn rows(&self) -> Range<usize> {
        self.rows.clone()
    }

    pub fn body_top(&self) -> f32 {
        self.top
    }

    pub fn boundary(&self) -> f32 {
        self.edge(self.columns.edges[self.pins], 0.)
    }

    /// Apply to scrolling content in both the top strip and body.
    pub fn fade(&self) -> Option<Range<f32>> {
        let edge = self.boundary();
        (self.scroll.x > 0. && edge < self.view.width).then_some(edge..edge + FADE)
    }

    /// Full span for text alignment. Clip scrolling columns at boundary().
    pub fn column(&self, column: usize) -> Option<Range<f32>> {
        if column >= self.pins && !self.moving.contains(&column) {
            return None;
        }
        let shift = if column < self.pins {
            0.
        } else {
            self.scroll.x
        };
        let left = |i: usize| self.edge(self.columns.edges[i], shift);
        Some(left(column)..left(column + 1))
    }

    /// Full span including partially visible rows. Clip body rows at body_top().
    pub fn row(&self, row: usize) -> Option<Range<f32>> {
        if row == 0 && self.view.header && self.view.records > 0 && self.view.height > 0. {
            return Some(self.heading());
        }
        if !self.rows.contains(&row) {
            return None;
        }
        Some(self.row_top(row)..self.row_top(row + 1))
    }

    fn row_top(&self, row: usize) -> f32 {
        if let Some(fit) = self.fit {
            return fit.first + row as f32 * self.row_height;
        }
        self.top + (row - self.scroll.record) as f32 * self.row_height - self.scroll.offset
    }

    /// Find the vertical row slot. Use hit to exclude empty horizontal space.
    pub fn hover(&self, y: f32) -> Option<usize> {
        if !(self.top..self.view.height).contains(&y) {
            return None;
        }
        // Compare the same rounded edges used for placement at fractional zoom.
        let mut start = self.rows.start;
        let mut end = self.rows.end;
        while start < end {
            let mid = start + (end - start) / 2;
            if self.row_top(mid + 1) <= y {
                start = mid + 1;
            } else {
                end = mid;
            }
        }
        (start < self.rows.end).then_some(start)
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if !(self.gutter().start..self.view.width).contains(&x)
            || !(self.heading().start..self.view.height).contains(&y)
        {
            return None;
        }
        if x < self.gutter().end {
            return self.hover(y).map(Hit::Grip);
        }
        let shift = if x < self.boundary() {
            0.
        } else {
            self.scroll.x
        };
        let column = self.columns.edges[1..].partition_point(|&end| self.edge(end, shift) <= x);
        self.column(column)?;
        if y < self.top {
            if !self.view.header || self.view.records == 0 {
                return Some(Hit::Number(column));
            }
            return Some(Hit::Cell { row: 0, column });
        }
        Some(Hit::Cell {
            row: self.hover(y)?,
            column,
        })
    }

    /// Final display index after moving a body row. Preserve the grab point
    /// inside the row and snap the lifted top to the nearest available slot.
    pub fn destination(&self, pointer_y: f32, grab_offset: f32) -> Option<usize> {
        self.lift(pointer_y, grab_offset, self.lift_bounds())
            .map(|(_, row)| row)
    }

    fn lift(
        &self,
        pointer_y: f32,
        grab_offset: f32,
        (min, max): (f32, f32),
    ) -> Option<(f32, usize)> {
        if self.rows.is_empty()
            || !pointer_y.is_finite()
            || !(0.0..self.row_height).contains(&grab_offset)
        {
            return None;
        }
        let top = (pointer_y - grab_offset).clamp(min, max);
        let delta = ((top - self.top + self.scroll.offset) / self.row_height + 0.5).floor();
        let row = self
            .scroll
            .record
            .saturating_add_signed(delta as isize)
            .clamp(usize::from(self.view.header), self.view.records - 1);
        Some((top, row))
    }

    fn lift_bounds(&self) -> (f32, f32) {
        let bottom = if self.is_fitted() {
            self.row_top(self.rows.end.saturating_sub(1).max(self.rows.start))
        } else {
            (self.view.height - BOTTOM_CLEARANCE - self.row_height).max(self.top)
        };
        (self.top - 3., bottom)
    }
}
