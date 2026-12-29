use super::*;

/// Inputs in logical pixels for both a full table and the gallery.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub unit: f32,
    pub radius: f32,
    pub gap: f32,
}

impl Resolved {
    pub fn metrics(&self, compact: bool, row_height: f32, zoom: f32) -> Metrics {
        let snug = compact || row_height < 28.;
        Metrics {
            unit: zoom.max(1.),
            radius: self.corners().radius(snug),
            gap: if snug { 1. } else { 2. },
        }
    }
}

impl Metrics {
    /// Insets in left, top, right, bottom order for each separate piece.
    pub fn insets(
        self,
        pieces: Pieces,
        header: bool,
        has_header: bool,
        first: bool,
        last: bool,
    ) -> [f32; 4] {
        let q = self.gap;
        match pieces {
            Pieces::Whole => [0.; 4],
            Pieces::Header if header => [0., 0., 0., q],
            Pieces::Header => [0., if has_header { q } else { 0. }, 0., 0.],
            Pieces::Rows => [0., q, 0., q],
            Pieces::Cells => [if first { 0. } else { q }, q, if last { 0. } else { q }, q],
        }
    }
    /// Use the original scrolling cell width and clip at the frozen boundary.
    /// Returns x, y, width, height and corner radius relative to the cell.
    pub fn bar(self, from: f32, to: f32, width: f32, height: f32, dpr: f32) -> Option<[f32; 5]> {
        let u = self.unit;
        let inset = 4. * u;
        let w = width - 2. * inset;
        let y = inset.min(height * 0.13);
        let h = height - y * 2. - (u * dpr).round().max(1.) / dpr;
        if w <= 0. || h <= 0. || to <= from {
            return None;
        }
        let span = (w * (to - from)).max(2. * u);
        Some([
            inset + w * from,
            y,
            span,
            h,
            (3. * u).min(height * 0.2).min(span / 2.).min(h / 2.),
        ])
    }
}

/// A fixed 58 by 39 miniature inside a padded view box. No file data needed.
pub struct Preview {
    pub grid: Resolved,
    pub metrics: Metrics,
    palette: TablePalette,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub paint: Paint,
}

impl Style {
    pub fn preview(&self, theme: Theme) -> Preview {
        self.preview_with_palette(theme.into())
    }

    pub fn preview_with_palette(&self, palette: TablePalette) -> Preview {
        let grid = self.resolve_with_palette(
            Layout {
                columns: 3,
                rows: 4,
                header: true,
                pins: 1,
                total: false,
            },
            palette,
        );
        Preview {
            grid,
            metrics: Metrics {
                unit: 0.75,
                gap: 0.8,
                radius: self.corners.radius(false) * 0.42,
            },
            palette,
        }
    }
}
impl Preview {
    pub const VIEW_BOX: [f32; 4] = [-5., -4., 68., 50.];
    pub const X: [f32; 4] = [0., 22., 40., 58.];
    pub const Y: [f32; 6] = [0., 9., 16.5, 24., 31.5, 39.];
    pub const GLYPH_HEIGHT: f32 = 1.9;

    /// Row zero is the header. Draw glyphs as capsules.
    pub fn cell(&self, r: usize, c: usize, canvas: u32) -> Option<(CellPaint<'_>, Option<Glyph>)> {
        let widths = [
            [11., 9., 8.],
            [13., 8., 6.],
            [9., 10., 7.],
            [12., 7., 5.],
            [10., 0., 8.],
        ];
        let &width = widths.get(r)?.get(c)?;
        let row = if r == 0 {
            Row::Header
        } else {
            Row::Body(r - 1)
        };
        let mark = (r > 0 && c > 0).then(|| Mark {
            from: 0.,
            to: [[0.95, 0.5], [0.4, 0.9], [0.7, 0.3], [0.25, 0.6]][r - 1][c - 1],
            heat: [[1., 0.45], [0.25, 0.9], [0.6, 0.1], [0., 0.6]][r - 1][c - 1],
        });
        let cell = self.grid.cell(row, c, c > 0, mark, canvas)?;
        if width == 0. {
            return Some((cell, None));
        }
        let pinned = c == 0 && (cell.accent.is_some() || self.grid.has_pinned_overrides());
        let special = r == 0 || pinned;
        let text = if c == 0 && !special {
            self.grid.text(Role::Row)
        } else {
            cell.text
        };
        let bold = special && text.weight.value() >= 600 && text.ink != Ink::Quiet;
        let solid = cell.accent.is_some_and(|p| p.alpha == 1.);
        let paint = if solid {
            paint(cell.ink.rgb, if bold { 1. } else { 0.7 })
        } else if !matches!(text.ink, Ink::Normal | Ink::Quiet) {
            let role = if c == 0 && !special {
                Role::Row
            } else {
                cell.role
            };
            paint(self.palette.ink(text.ink, self.grid.ground(role)).rgb, 0.85)
        } else {
            paint(self.palette.theme.text(), if bold { 0.78 } else { 0.38 })
        };
        let x = match if special { cell.align } else { text.align } {
            Align::Right => Self::X[c + 1] - 3.5 - width,
            Align::Center => (Self::X[c] + Self::X[c + 1] - width) / 2.,
            _ => Self::X[c] + 3.5,
        };
        let y = Self::Y[r] + if r == 0 { 3.6 } else { 2.8 };
        Some((cell, Some(Glyph { x, y, width, paint })))
    }
}
