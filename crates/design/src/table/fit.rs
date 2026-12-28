use super::{ABOVE, Columns, Layout, MIN_SCROLLING, RIGHT_CLEARANCE, STRIP, Scroll, Viewport};

const MIN_ZOOM: f32 = 0.9;
const MAX_ZOOM: f32 = 1.5;
const SIDE: f32 = 20.;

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
    measured: Vec<f32>,
    settled: Option<Settled>,
    regular: Columns,
    complete: Option<(usize, Columns)>,
}

struct Settled {
    pane: Bounds,
    scale: f32,
    compact: bool,
    row_numbers: bool,
    fit: Option<Fit>,
    columns: Columns,
    manual: Vec<Option<f32>>,
    held: f32,
}

impl Settled {
    fn matches(&self, view: Viewport, pane: Bounds, scale: f32) -> bool {
        self.pane == pane
            && self.scale == scale
            && self.compact == view.compact
            && self.row_numbers == view.row_numbers
    }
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
    fn row_height(self, compact: bool) -> f32 {
        let scale = self.scale as f32;
        ((if compact { 24. } else { 32. }) * self.zoom * scale).round() / scale
    }

    fn layout(self, columns: &Columns, view: Viewport, scroll: Scroll, held: f32) -> Layout<'_> {
        let base = usize::from(view.header && view.records > 0);
        let row_height = self.row_height(view.compact);
        Layout {
            columns,
            fit: Some(self),
            view,
            scroll: Scroll {
                record: base,
                offset: 0.,
                x: scroll.x,
            },
            row_height,
            top: self.first + base as f32 * row_height,
            pins: 0,
            max_pins: 0,
            max_x: 0.,
            moving: 0..0,
            rows: base..view.records,
        }
        .horizontal(held)
    }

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
        Some(Self {
            regular,
            complete,
            measured: widths.to_vec(),
            settled: None,
        })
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
        self.measured.copy_from_slice(widths);
        self.settled = None;
        Some(())
    }

    /// Viewport records are projected. A settled fit can scroll horizontally
    /// after a resize without dropping its vertical placement or zoom.
    pub fn layout(&self, view: Viewport, scroll: Scroll, usable: Bounds, scale: f32) -> Layout<'_> {
        if let Some(state) = self
            .settled
            .as_ref()
            .filter(|s| s.matches(view, usable, scale))
        {
            return match state.fit {
                Some(fit) => fit.layout(&state.columns, view, scroll, state.held),
                None => state.columns.scrolling(view, scroll, state.held),
            };
        }
        match self.fitted(view, usable, scale) {
            Some((fit, columns)) => fit.layout(columns, view, scroll, 0.),
            None => self.regular.layout(view, scroll),
        }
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
        let least = view.gutter_width() - SIDE + cells as f32;
        let mx = ((width - 400.) * 0.25).clamp(SIDE, 90.);
        let my = ((height - 360.) * 0.28).clamp(36., 84.);
        let across = ((width - 2. * mx) / least).min((width - mx) / (least + RIGHT_CLEARANCE));
        let down = |h: f32| (height - 2. * my) / (records as f32 * h);
        let mut zoom = across.min(down(32.)).min(MAX_ZOOM);
        // Compact keeps the regular scale unless it rescues a tall table.
        if view.compact && zoom < MIN_ZOOM {
            zoom = across.min(down(24.)).min(MIN_ZOOM);
        }
        (zoom >= MIN_ZOOM).then_some(zoom)
    }

    fn fitted(&self, view: Viewport, pane: Bounds, scale: f32) -> Option<(Fit, &Columns)> {
        let mut zoom = self.fit_zoom(view, pane, scale)?;
        let &(records, ref columns) = self.complete.as_ref()?;
        let width = pane.right - pane.left;
        let height = pane.bottom - pane.top;
        let cells = *columns.edges.last()?;
        let least = view.gutter_width() - SIDE + cells as f32;

        let snap = |v: f32| (v * scale).round() / scale;
        let baseline = if view.compact { 24. } else { 32. };
        // At the compact end of a fit, reserve both insertion bands before
        // rounding rows to device pixels. A rounded-up row repeats N times.
        let available = (height - ABOVE - (STRIP * zoom).round() - 36.) / records as f32;
        if snap(baseline * zoom) > available {
            zoom = (available * scale).floor() / (scale * baseline);
            if zoom < MIN_ZOOM {
                return None;
            }
        }
        let row_height = snap(baseline * zoom);
        let tall = records as f32 * row_height;
        let strip = (STRIP * zoom).round();
        // Reserve the strip even with a header, so switching never moves row zero.
        let first = pane.top + snap((height - tall) * 0.47).max(strip + ABOVE);
        if !(row_height > 0. && first + tall + 36. <= pane.bottom) {
            return None;
        }
        let wide = (width * 0.7).min(600. * zoom).max(least * zoom).round();
        let lead = (view.gutter_width() - SIDE) * zoom;
        // Keep the last insertion edge reachable even when device rounding
        // nudges the centered table toward the right side.
        let placed_width = lead + snap(wide - lead);
        let origin = pane.left
            + snap((width - placed_width) / 2.).min(width - placed_width - RIGHT_CLEARANCE * zoom);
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
        Some((fit, columns))
    }
}

impl Automatic {
    /// Retain the previous placement across a structural edit in the same pane.
    /// The caller supplies widths in the new column order.
    pub fn settle(
        &mut self,
        view: Viewport,
        pane: Bounds,
        scale: f32,
        manual: &[Option<f32>],
        previous: Option<&Self>,
        dragging: bool,
    ) {
        let same = self
            .settled
            .as_ref()
            .filter(|s| s.matches(view, pane, scale));
        if same.is_some_and(|s| s.manual == manual && (dragging || s.held == 0.)) {
            return;
        }
        let prior = same.or_else(|| {
            let old = previous?;
            let structure_changed = old.measured.len() != self.measured.len()
                || old.complete.as_ref().map(|c| c.0) != self.complete.as_ref().map(|c| c.0);
            old.settled.as_ref().filter(|s| {
                s.matches(view, pane, scale)
                    && (structure_changed || manual.iter().any(Option::is_some))
            })
        });
        let fit = match prior.and_then(|s| s.fit) {
            Some(mut fit) => self.complete.as_ref().and_then(|(records, _)| {
                fit.records = *records;
                let latest = pane.bottom - 36. - *records as f32 * fit.row_height(view.compact);
                fit.first = fit.first.min(latest);
                (fit.first >= pane.top + ABOVE + (STRIP * fit.zoom).round()).then_some(fit)
            }),
            None => None,
        }
        .or_else(|| self.fitted(view, pane, scale).map(|(fit, _)| fit));
        let held = if dragging {
            self.layout(view, Scroll::default(), pane, scale).max_x
        } else {
            0.
        };
        // Fit scales the automatic columns proportionally. Manual widths use
        // only the zoom, leaving every other column at its original scale.
        let widths = self.measured.iter().enumerate().map(|(i, &w)| {
            if let Some(width) = manual.get(i).copied().flatten().filter(|w| w.is_finite()) {
                let width = width.clamp(40., 800.);
                fit.map_or(width, |f| (f64::from(width * f.zoom) / f.stretch) as f32)
            } else if fit.is_some() {
                w.max(48.)
            } else {
                (self.regular.edges[i + 1] - self.regular.edges[i]) as f32
            }
        });
        let columns = Columns::measure(widths, 1.).expect("validated table widths");
        self.settled = Some(Settled {
            pane,
            scale,
            compact: view.compact,
            row_numbers: view.row_numbers,
            fit,
            columns,
            manual: manual.to_vec(),
            held,
        });
    }

    /// Current, content and maximum widths in unzoomed points for a layout of this table.
    pub fn column_size(&self, layout: &Layout<'_>, column: usize) -> Option<(f32, f32, f32)> {
        let measured = *self.measured.get(column)?;
        let edges = layout.columns.edges.get(column..=column + 1)?;
        let current = (layout.edge(edges[1], 0.) - layout.edge(edges[0], 0.)) / layout.zoom();
        let max = if column < layout.pins {
            let room = layout.view.width - MIN_SCROLLING;
            // Keep the entire pinned prefix on the safe side of device rounding.
            let limit = if let Some(fit) = layout.fit {
                let allowed = (f64::from(room - fit.cells) * fit.scale).floor() / fit.scale;
                let prefix = layout.columns.edges[layout.pins] * fit.stretch;
                ((allowed - prefix + (edges[1] - edges[0]) * fit.stretch) / f64::from(fit.zoom))
                    as f32
            } else {
                current + room - layout.boundary()
            };
            limit.clamp(40., 800.)
        } else {
            800.
        };
        Some((current, measured.clamp(40., max), max))
    }
}
