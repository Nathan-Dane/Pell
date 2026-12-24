use super::{Columns, GUTTER, Layout, STRIP, Scroll, Viewport};

const MIN_ZOOM: f32 = 0.9;
const MAX_ZOOM: f32 = 1.5;
const SIDE: f32 = 14.;

/// Usable rectangle excluding stationary controls, in viewport-local points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// Cache both width policies across resize, filtering and scroll. Layout
/// never visits the records or rebuilds the column prefix sums.
pub struct Automatic {
    regular: Columns,
    complete: Option<(usize, Columns)>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Fit {
    pub zoom: f32,
    pub records: usize,
    pub left: f32,
    pub cells: f32,
    pub first: f32,
    stretch: f64,
    scale: f64,
}

impl Fit {
    pub fn edge(self, natural: f64) -> f32 {
        self.cells + ((natural * self.stretch * self.scale).round() / self.scale) as f32
    }
}

impl Automatic {
    /// Supply padded, unzoomed widths from all records (including record
    /// zero), and the unfiltered count. Pass None for incomplete input.
    pub fn new(widths: &[f32], records: Option<usize>) -> Option<Self> {
        if widths.iter().any(|w| !w.is_finite() || *w <= 0.) {
            return None;
        }
        let regular = Columns::measure(widths.iter().map(|&w| w.clamp(48., 248.)), 1.)?;
        let complete = match records {
            Some(n) if n > 0 && !widths.is_empty() => {
                Some((n, Columns::measure(widths.iter().map(|&w| w.max(48.)), 1.)?))
            }
            _ => None,
        };
        Some(Self { regular, complete })
    }

    /// Replace the lower-bound widths for fitting only. Scrolling always
    /// uses the original unzoomed measurement.
    pub fn refine_fit(&mut self, widths: &[f32]) -> Option<()> {
        let (_, columns) = self.complete.as_mut()?;
        if widths.len() + 1 != columns.edges.len()
            || widths.iter().any(|w| !w.is_finite() || *w <= 0.)
        {
            return None;
        }
        *columns = Columns::measure(widths.iter().map(|&w| w.max(48.)), 1.)?;
        Some(())
    }

    /// Viewport records are projected. If either axis cannot fit, use
    /// the entire viewport and the regular scrolling clearances.
    pub fn layout(&self, view: Viewport, scroll: Scroll, usable: Bounds, scale: f32) -> Layout<'_> {
        self.fitted(view, usable, scale)
            .unwrap_or_else(|| self.regular.layout(view, scroll))
    }

    /// Test the lower bound before measuring at additional sizes. Pixel
    /// rounding is only decisive once the final widths are known.
    pub fn may_fit(&self, view: Viewport, pane: Bounds, scale: f32) -> bool {
        self.fit_zoom(view, pane, scale).is_some()
    }

    fn fit_zoom(&self, view: Viewport, pane: Bounds, scale: f32) -> Option<f32> {
        let &(records, ref columns) = self.complete.as_ref()?;
        if view.records > records
            || !(scale.is_finite()
                && scale > 0.
                && 0. <= pane.left
                && pane.left < pane.right
                && pane.right <= view.width
                && 0. <= pane.top
                && pane.top < pane.bottom
                && pane.bottom <= view.height)
        {
            return None;
        }
        let width = pane.right - pane.left;
        let height = pane.bottom - pane.top;
        let cells = *columns.edges.last()?;
        let least = GUTTER - SIDE + cells as f32;
        let mx = ((width - 400.) * 0.25).clamp(16., 90.);
        let my = ((height - 360.) * 0.28).clamp(36., 84.);
        let across = (width - 2. * mx) / least;
        let down = |h: f32| (height - 2. * my) / (records as f32 * h);
        let mut zoom = across.min(down(32.)).min(MAX_ZOOM);
        // Compact keeps the regular scale unless it rescues a tall table.
        if view.compact && zoom < MIN_ZOOM {
            zoom = across.min(down(24.)).min(MIN_ZOOM);
        }
        (zoom >= MIN_ZOOM).then_some(zoom)
    }

    fn fitted(&self, view: Viewport, pane: Bounds, scale: f32) -> Option<Layout<'_>> {
        let zoom = self.fit_zoom(view, pane, scale)?;
        let &(records, ref columns) = self.complete.as_ref()?;
        let width = pane.right - pane.left;
        let height = pane.bottom - pane.top;
        let cells = *columns.edges.last()?;
        let least = GUTTER - SIDE + cells as f32;

        let snap = |v: f32| (v * scale).round() / scale;
        let row_height = snap(if view.compact { 24. } else { 32. } * zoom);
        let tall = records as f32 * row_height;
        let strip = (STRIP * zoom).round();
        // Reserve the strip even with a header, so switching never moves row zero.
        let first = pane.top + snap((height - tall) * 0.47).max(strip);
        if !(row_height > 0. && first + tall <= pane.bottom) {
            return None;
        }
        let wide = (width * 0.7).min(600. * zoom).max(least * zoom).round();
        let lead = (GUTTER - SIDE) * zoom;
        let origin = pane.left + snap((width - wide) / 2.);
        let base = usize::from(view.header && view.records > 0);
        let fit = Fit {
            zoom,
            records,
            // Clip only the outer grip area, keeping the visible table centered.
            left: (origin - SIDE * zoom).max(pane.left),
            cells: origin + lead,
            first,
            stretch: f64::from(wide - lead) / cells,
            scale: f64::from(scale),
        };
        let count = columns.edges.len() - 1;
        let max_pins = count - 1;
        let pins = view.pins.min(max_pins);
        Some(Layout {
            columns,
            fit: Some(fit),
            view,
            scroll: Scroll {
                record: base,
                ..Scroll::default()
            },
            row_height,
            top: first + base as f32 * row_height,
            pins,
            max_pins,
            moving: pins..count,
            rows: base..view.records,
        })
    }
}
