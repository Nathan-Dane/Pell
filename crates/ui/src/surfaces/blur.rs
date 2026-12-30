//! Same-frame, window-local backdrop. Only raster coverage survives a paint.
use std::{collections::HashSet, ops::Range, sync::Arc};

use gpui::{Bounds, LineLayout, Pixels, PlatformTextSystem, Point, point, size};
use pell_design::appearance::{Backdrop, Color};

mod glyph;
pub(super) use glyph::Work;

pub(crate) enum Primitive<'a> {
    Clip(Bounds<Pixels>, Option<Bounds<Pixels>>),
    Panel(Bounds<Pixels>, f32, Color, Option<&'a gpui::RenderImage>),
    Rect(Bounds<Pixels>, Color),
    Line {
        origin: Point<Pixels>,
        height: Pixels,
        layout: &'a LineLayout,
        ink: Color,
    },
}

pub(crate) enum Output {
    Clear,
    Opaque,
    Image {
        width: u32,
        height: u32,
        bgra: Vec<u8>,
    },
}

pub(crate) struct Blur {
    glyphs: glyph::Cache,
    budget: glyph::Budget,
    #[cfg(test)]
    pub(super) passes: usize,
}

impl Blur {
    /// Use the same platform that shaped the lines. Recreate on font database replacement.
    pub(crate) fn new(text: Arc<dyn PlatformTextSystem>) -> Self {
        Self {
            glyphs: glyph::Cache::new(text),
            budget: glyph::Budget::new(),
            #[cfg(test)]
            passes: 0,
        }
    }

    /// Reset once per window paint, before rendering any of its islands.
    pub(crate) fn begin_frame(&mut self) {
        self.budget = glyph::Budget::new();
        #[cfg(test)]
        {
            self.passes = 0;
        }
    }

    /// One source and kernel, independent of how each consumer treats the result.
    pub(super) fn filter<'a>(
        &mut self,
        areas: &[Bounds<Pixels>],
        viewport: Bounds<Pixels>,
        scale: f32,
        paper: u32,
        sigma: f32,
        source: impl IntoIterator<Item = Primitive<'a>>,
    ) -> Option<Filtered> {
        if areas.is_empty()
            || areas.len() > 8
            || !(0.5..=4.).contains(&scale)
            || !areas.iter().all(|_| self.budget.take_island())
        {
            return None;
        }
        let areas: Vec<_> = areas.iter().map(|area| area.map(f32::from)).collect();
        let mut grid = Grid::union(&areas, viewport.map(f32::from), paper, sigma)?;
        if visits_ink(&grid.clips) {
            self.glyphs
                .paint(&mut grid, &mut self.budget, scale, source)?;
        }
        let filtered = grid.filter();
        #[cfg(test)]
        if !filtered.pixels.is_empty() {
            self.passes += 1;
        }
        Some(filtered)
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn render<'a>(
        &mut self,
        island: Bounds<Pixels>,
        viewport: Bounds<Pixels>,
        scale: f32,
        paper: u32,
        fill: Color,
        backdrop: Backdrop,
        limits: Limits,
        source: impl IntoIterator<Item = Primitive<'a>>,
    ) -> Output {
        self.filter(&[island], viewport, scale, paper, backdrop.blur, source)
            .map_or(Output::Opaque, |filtered| {
                filtered.face(0, fill, backdrop, limits)
            })
    }
}

// Floating-point sRGB in byte units. Round only when writing the opaque tile.
type Rgb = [f32; 3];

fn channels(rgb: u32) -> Rgb {
    [16, 8, 0].map(|shift| ((rgb >> shift) & 255) as f32)
}

fn mix(base: Rgb, top: Rgb, alpha: f32) -> Rgb {
    std::array::from_fn(|i| base[i] + alpha * (top[i] - base[i]))
}

/// Channel limits for the filtered image, and how strongly ink approaches them.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Limits {
    pub low: [u8; 3],
    pub high: [u8; 3],
    pub gain: f32,
}

impl Limits {
    // Keep blank paper where it is and ease towards the limit on either side.
    // A hard stop would paint all ordinary prose in one flat color.
    fn ease(&self, value: Rgb, paper: Rgb) -> Rgb {
        std::array::from_fn(|i| {
            let (low, high) = (self.low[i] as f32, self.high[i] as f32);
            let base = paper[i].clamp(low, high);
            let moved = value[i] - base;
            let room = if moved < 0. { base - low } else { high - base };
            if room <= 0. {
                return base;
            }
            let x = moved * self.gain / room;
            (base + room * x / (1. + x.powi(4)).sqrt().sqrt()).clamp(low, high)
        })
    }
}

fn saturate(pixel: Rgb, saturation: f32) -> Rgb {
    let luma = pixel[0] * 0.2126 + pixel[1] * 0.7152 + pixel[2] * 0.0722;
    mix([luma; 3], pixel, saturation)
}

fn tint(pixel: Rgb, paper: Rgb, fill: Color, saturation: f32, limits: Limits) -> [u8; 4] {
    let eased = limits.ease(saturate(pixel, saturation), saturate(paper, saturation));
    let [r, g, b] = mix(eased, channels(fill.rgb), fill.alpha).map(|v| v.round() as u8);
    [b, g, r, 255]
}

// Cell i is centered at (i + 0.5) * step in window coordinates. Keep the
// samples on both sides of each face texel for fractional placement.
struct Axis {
    first: f32,
    stride: f32,
    count: usize,
    cells: Range<i32>,
}

impl Axis {
    fn new(origin: f32, extent: f32, step: f32) -> Option<Self> {
        // Leave room for signed halo offsets and subpixel precision.
        if !(-1_000_000.0..=1_000_000.0).contains(&origin) || !(1.0..=8192.).contains(&extent) {
            return None;
        }
        let count = (extent / step).ceil() as usize;
        if count > 510 {
            return None;
        }
        let stride = extent / (count as f32 * step);
        let first = origin / step + 0.5 * (stride - 1.);
        let last = first + (count - 1) as f32 * stride;
        Some(Self {
            first,
            stride,
            count,
            cells: first.floor() as i32..last.ceil() as i32 + 1,
        })
    }

    // A texel depends on both fractional neighbours and the full kernel
    // around each. Guard the neighbouring texels too for atlas interpolation.
    fn affected(&self, start: f32, end: f32, step: f32, pad: i32) -> Range<usize> {
        let overlaps = |i| {
            let (lo, hi, _) = self.sample(i);
            (lo - pad) as f32 * step < end && (hi + pad + 1) as f32 * step > start
        };
        let Some(first) = (0..self.count).find(|&i| overlaps(i)) else {
            return 0..0;
        };
        let last = (first..self.count).rfind(|&i| overlaps(i)).unwrap_or(first);
        first.saturating_sub(1)..(last + 2).min(self.count)
    }

    fn sample(&self, index: usize) -> (i32, i32, f32) {
        let at = self.first + index as f32 * self.stride;
        (at.floor() as i32, at.ceil() as i32, at - at.floor())
    }
}

struct Tile {
    x: Axis,
    y: Axis,
}

struct Span {
    y: i32,
    x: Range<i32>,
    offset: usize,
}

fn cell_ranges(bounds: Bounds<f32>, step: f32) -> (Range<i32>, Range<i32>) {
    let x = (bounds.left() / step).floor() as i32..(bounds.right() / step).ceil() as i32;
    let y = (bounds.top() / step).floor() as i32..(bounds.bottom() / step).ceil() as i32;
    (x, y)
}

// Keep the chosen padded input in cell coordinates. Converting an edge back
// to logical pixels can round differently from Plane::cells at fractional steps.
struct Region {
    step: f32,
    x: Range<i32>,
    y: Range<i32>,
}

impl Region {
    fn padded(tile: &Tile, step: f32, pad: i32) -> Self {
        Self {
            step,
            x: tile.x.cells.start - pad..tile.x.cells.end + pad,
            y: tile.y.cells.start - pad..tile.y.cells.end + pad,
        }
    }

    fn bounds(&self) -> Bounds<f32> {
        let corner = |x, y| point(x as f32 * self.step, y as f32 * self.step);
        Bounds::from_corners(
            corner(self.x.start, self.y.start),
            corner(self.x.end, self.y.end),
        )
    }

    fn overlaps(&self, bounds: Bounds<f32>) -> bool {
        let (x, y) = cell_ranges(bounds, self.step);
        x.start < self.x.end && self.x.start < x.end && y.start < self.y.end && self.y.start < y.end
    }
}

// Packed scanlines. Generate three exact unions: padded input, vertically
// padded horizontal results, and output. No storage or work between spans.
struct Plane {
    spans: Vec<Span>,
    len: usize,
}

impl Plane {
    fn cells(
        &self,
        bounds: Bounds<f32>,
        step: f32,
    ) -> impl Iterator<Item = (i32, Range<i32>, usize)> + '_ {
        let (x, y) = cell_ranges(bounds, step);
        self.rows(y).iter().filter_map(move |span| {
            let xs = x.start.max(span.x.start)..x.end.min(span.x.end);
            if xs.is_empty() {
                return None;
            }
            let offset = span.offset + (xs.start - span.x.start) as usize;
            Some((span.y, xs, offset))
        })
    }

    fn new(tiles: &[Tile], dx: i32, dy: i32) -> Self {
        let mut spans = Vec::new();
        for tile in tiles {
            let x = &tile.x.cells;
            let y = &tile.y.cells;
            for row in y.start - dy..y.end + dy {
                spans.push(Span {
                    y: row,
                    x: x.start - dx..x.end + dx,
                    offset: 0,
                });
            }
        }
        spans.sort_unstable_by_key(|s| (s.y, s.x.start));
        spans.dedup_by(|next, prev| {
            if next.y == prev.y && next.x.start <= prev.x.end {
                prev.x.end = prev.x.end.max(next.x.end);
                true
            } else {
                false
            }
        });
        let mut len = 0;
        for span in &mut spans {
            span.offset = len;
            len += span.x.len();
        }
        Self { spans, len }
    }

    fn rows(&self, y: Range<i32>) -> &[Span] {
        let start = self.spans.partition_point(|s| s.y < y.start);
        let end = self.spans.partition_point(|s| s.y < y.end);
        &self.spans[start..end]
    }

    // Every tap is contained in the preceding plane by construction.
    fn index(&self, x: i32, y: i32) -> usize {
        let i = self
            .spans
            .partition_point(|s| s.y < y || (s.y == y && s.x.end <= x));
        let span = &self.spans[i];
        debug_assert!(span.y == y && span.x.contains(&x));
        span.offset + (x - span.x.start) as usize
    }
}

struct Grid {
    lines: Vec<Work>,
    tiles: Vec<Tile>,
    step: f32,
    weights: Vec<f32>,
    viewport: Bounds<f32>,
    clips: Vec<Bounds<f32>>,
    paper: Rgb,
    input: Plane,
    pixels: Vec<Rgb>,
    remaining: usize,
    touched: Vec<bool>,
}

impl Grid {
    #[cfg(test)]
    fn new(island: Bounds<f32>, viewport: Bounds<f32>, paper: u32, sigma: f32) -> Option<Self> {
        Self::union(&[island], viewport, paper, sigma)
    }

    fn union(areas: &[Bounds<f32>], viewport: Bounds<f32>, paper: u32, sigma: f32) -> Option<Self> {
        if !(1.0..=32.).contains(&sigma)
            || viewport.is_empty()
            || ![
                viewport.left(),
                viewport.top(),
                viewport.right(),
                viewport.bottom(),
            ]
            .into_iter()
            .all(f32::is_finite)
        {
            return None;
        }
        // Pick one resolution for all faces. Retain the individual tile caps.
        let (step, pad, tiles, input) = [3., 2.5, 2.].into_iter().find_map(|detail| {
            let step = (sigma / detail).max(2.);
            let pad = (3. * sigma / step).ceil() as i32;
            let mut tiles = Vec::new();
            for area in areas {
                let x = Axis::new(area.left(), area.size.width, step)?;
                let y = Axis::new(area.top(), area.size.height, step)?;
                let cells = (x.cells.len() + 2 * pad as usize) * (y.cells.len() + 2 * pad as usize);
                if cells > 48_000 || cells * 2 * (2 * pad as usize + 1) > 2_000_000 {
                    return None;
                }
                tiles.push(Tile { x, y });
            }
            let input = Plane::new(&tiles, pad, pad);
            (input.len * 2 * (2 * pad as usize + 1) <= 3_000_000)
                .then_some((step, pad, tiles, input))
        })?;
        let mut weights: Vec<_> = (-pad..=pad)
            .map(|i| {
                let d = i as f32 * step / sigma;
                (-0.5 * d * d).exp()
            })
            .collect();
        let sum: f32 = weights.iter().sum();
        for w in &mut weights {
            *w /= sum;
        }
        let clips = tiles
            .iter()
            .map(|tile| {
                Region::padded(tile, step, pad)
                    .bounds()
                    .intersect(&viewport)
            })
            .collect();
        Some(Self {
            lines: Vec::new(),
            viewport,
            tiles,
            step,
            weights,
            clips,
            paper: channels(paper),
            pixels: vec![channels(paper); input.len],
            remaining: 64_000,
            touched: vec![false; input.len],
            input,
        })
    }

    fn cost(&self, bounds: Bounds<f32>) -> usize {
        let part = self.viewport.intersect(&bounds);
        if part.is_empty() {
            return 0;
        }
        self.input
            .cells(part, self.step)
            .map(|(_, x, _)| x.len())
            .sum()
    }

    fn rect(&mut self, bounds: Bounds<f32>, color: Color) -> Option<()> {
        self.paint(bounds, |part| {
            (
                channels(color.rgb),
                color.alpha * part.size.width * part.size.height,
            )
        })
    }

    // A locally rendered tile has one guard texel on each side. Sample
    // its interior in window coordinates, at the resolution of this pass.
    fn panel(
        &mut self,
        bounds: Bounds<f32>,
        radius: f32,
        color: Color,
        image: Option<&gpui::RenderImage>,
    ) -> Option<()> {
        let tile = if let Some(image) = image {
            let size = image.size(0);
            let width = usize::try_from(size.width.0).ok()?;
            let height = usize::try_from(size.height.0).ok()?;
            let data = image.as_bytes(0)?;
            if !(3..=512).contains(&width)
                || !(3..=512).contains(&height)
                || data.len() != width * height * 4
            {
                return None;
            }
            Some((width, height, data))
        } else {
            None
        };
        let radius = radius.min(bounds.size.width.min(bounds.size.height) * 0.5);
        self.paint(bounds, |part| {
            let x = part.left() + part.size.width * 0.5 - bounds.left();
            let y = part.top() + part.size.height * 0.5 - bounds.top();
            let corner = |at: f32, span: f32| (radius - at.min(span - at)).max(0.);
            let dx = corner(x, bounds.size.width);
            let dy = corner(y, bounds.size.height);
            if dx * dx + dy * dy > radius * radius {
                return ([0.; 3], 0.);
            }
            let rgb = if let Some((w, h, data)) = tile {
                let index = |at: f32, span: f32, n: usize| {
                    1 + ((at / span * (n - 2) as f32) as usize).min(n - 3)
                };
                let offset =
                    4 * (index(y, bounds.size.height, h) * w + index(x, bounds.size.width, w));
                [2, 1, 0].map(|i| data[offset + i] as f32)
            } else {
                channels(color.rgb)
            };
            (rgb, color.alpha * part.size.width * part.size.height)
        })
    }

    fn paint(
        &mut self,
        bounds: Bounds<f32>,
        sample: impl Fn(Bounds<f32>) -> (Rgb, f32),
    ) -> Option<()> {
        let bounds = self.viewport.intersect(&bounds);
        if bounds.is_empty() {
            return Some(());
        }
        let step = self.step;
        for (y, xs, offset) in self.input.cells(bounds, step) {
            self.remaining = self.remaining.checked_sub(xs.len())?;
            for (i, x) in xs.enumerate() {
                let cell = Bounds::new(point(x as f32 * step, y as f32 * step), size(step, step));
                let part = bounds.intersect(&cell);
                if part.is_empty() {
                    continue;
                }
                let (color, coverage) = sample(part);
                if coverage > 0. {
                    let p = &mut self.pixels[offset + i];
                    *p = mix(*p, color, (coverage / (step * step)).min(1.));
                    self.touched[offset + i] = true;
                }
            }
        }
        Some(())
    }

    fn filter(self) -> Filtered {
        let pad = (self.weights.len() / 2) as i32;
        let active: Vec<_> = self
            .tiles
            .iter()
            .map(|tile| {
                let x = &tile.x.cells;
                let y = &tile.y.cells;
                (y.start - pad..y.end + pad).any(|row| {
                    let at = self.input.index(x.start - pad, row);
                    self.touched[at..at + x.len() + 2 * pad as usize].contains(&true)
                })
            })
            .collect();
        let mut output = Filtered {
            lines: self.lines,
            step: self.step,
            pad,
            clips: self.clips,
            tiles: self.tiles,
            active,
            paper: self.paper,
            plane: Plane {
                spans: Vec::new(),
                len: 0,
            },
            pixels: Vec::new(),
        };
        if !output.active.contains(&true) {
            return output;
        }
        let horizontal = Plane::new(&output.tiles, 0, pad);
        let rows = convolve(&self.input, &self.pixels, &horizontal, &self.weights, 1, 0);
        output.plane = Plane::new(&output.tiles, 0, 0);
        output.pixels = convolve(&horizontal, &rows, &output.plane, &self.weights, 0, 1);
        output
    }

    #[cfg(test)]
    fn finish(self, fill: Color, backdrop: Backdrop, limits: Limits) -> Output {
        self.filter().face(0, fill, backdrop, limits)
    }
}

// Accumulate whole contiguous rows so the inner loop can vectorize.
fn convolve(
    input: &Plane,
    pixels: &[Rgb],
    output: &Plane,
    weights: &[f32],
    dx: i32,
    dy: i32,
) -> Vec<Rgb> {
    let mut result = vec![[0.; 3]; output.len];
    for span in &output.spans {
        let row = &mut result[span.offset..][..span.x.len()];
        for (i, &weight) in weights.iter().enumerate() {
            let d = i as i32 - (weights.len() / 2) as i32;
            let start = input.index(span.x.start + d * dx, span.y + d * dy);
            let samples = &pixels[start..][..row.len()];
            for (sum, p) in row
                .as_flattened_mut()
                .iter_mut()
                .zip(samples.as_flattened())
            {
                *sum += p * weight;
            }
        }
    }
    result
}

pub(super) struct Filtered {
    lines: Vec<Work>,
    step: f32,
    pad: i32,
    clips: Vec<Bounds<f32>>,
    tiles: Vec<Tile>,
    active: Vec<bool>,
    paper: Rgb,
    plane: Plane,
    pixels: Vec<Rgb>,
}

fn visits_ink(clips: &[Bounds<f32>]) -> bool {
    clips.iter().any(|clip| !clip.is_empty())
}

#[derive(Default)]
pub(super) struct Sampling {
    regions: Vec<Region>,
    groups: Vec<Vec<Bounds<f32>>>,
    lines: Vec<Work>,
    work: glyph::Work,
    keys: HashSet<gpui::RenderGlyphParams>,
}

impl Sampling {
    pub(super) fn start(blur: &mut Blur) -> Self {
        blur.budget.dependencies.clear();
        Self {
            work: blur.budget.remaining,
            ..Self::default()
        }
    }

    pub(super) fn finish(&mut self, blur: &mut Blur) {
        self.work = self
            .work
            .checked_sub(blur.budget.remaining)
            .expect("frame counters only decrease during filtering");
        self.keys = std::mem::take(&mut blur.budget.dependencies);
    }

    pub(super) fn include(&mut self, filtered: &Filtered) {
        if !visits_ink(&filtered.clips) {
            return;
        }
        // Every traversed group sees the same lines in source order.
        if self.groups.is_empty() {
            self.lines.clone_from(&filtered.lines);
        } else {
            assert_eq!(self.lines.len(), filtered.lines.len());
            for (total, line) in self.lines.iter_mut().zip(&filtered.lines) {
                total.add_line(*line);
            }
        }
        self.groups.push(filtered.clips.clone());
        let regions = filtered
            .tiles
            .iter()
            .map(|tile| Region::padded(tile, filtered.step, filtered.pad));
        self.regions.extend(regions);
    }

    pub(super) fn overlaps(&self, bounds: Bounds<f32>) -> bool {
        !bounds.is_empty() && self.regions.iter().any(|region| region.overlaps(bounds))
    }

    // Keep every visited line in the fixed cost and ordered identity. Charge
    // the others separately since their run and scan costs can change on a hit.
    pub(super) fn take_lines(&mut self) -> impl Iterator<Item = Option<Work>> + use<> {
        let lines = std::mem::take(&mut self.lines);
        for line in &lines {
            if !line.visited() {
                self.work = self.work.checked_sub(*line).expect("recorded line cost");
            }
        }
        lines
            .into_iter()
            .map(|line| (!line.visited()).then_some(line))
    }

    pub(super) fn allowance(&self, blur: &Blur, marks: usize) -> Option<Work> {
        let primitives = marks.checked_mul(self.groups.len())?;
        blur.budget.allowance(self.work, primitives)
    }

    pub(super) fn skipped(
        &self,
        blur: &Blur,
        remaining: &mut Work,
        scale: f32,
        line: Primitive<'_>,
        mask: Option<Bounds<Pixels>>,
    ) -> Option<Work> {
        blur.glyphs
            .skipped(&self.groups, remaining, scale, line, mask)
    }

    // Commit once, after all current lines fit. On refusal the ordinary
    // filter admits groups one at a time with the original budget and pins.
    pub(super) fn reserve(&self, blur: &mut Blur, remaining: Work) -> Option<()> {
        blur.budget.reserve(&blur.glyphs, remaining, &self.keys)
    }
}

impl Filtered {
    pub(super) fn samples(&self, index: usize, area: Bounds<Pixels>) -> bool {
        !self.clips[index].intersect(&area.map(f32::from)).is_empty()
    }

    /// Only Settings may retain a partial tile. Never upload an affected
    /// sample, even when the missing foreground itself lies outside the card.
    pub(super) fn settings_face(
        &self,
        index: usize,
        fill: Color,
        backdrop: Backdrop,
        limits: Limits,
        missing: &[Bounds<Pixels>],
    ) -> Output {
        let Tile { x, y } = &self.tiles[index];
        // At most 32 missing rectangles. Row differences keep masking work
        // linear in the tile size plus the heights of those rectangles.
        let stride = x.count + 1;
        let mut edges = vec![0_i16; stride * y.count];
        for area in missing {
            let area = self.clips[index].intersect(&area.map(f32::from));
            if area.is_empty() {
                continue;
            }
            let columns = x.affected(area.left(), area.right(), self.step, self.pad);
            let rows = y.affected(area.top(), area.bottom(), self.step, self.pad);
            if columns.is_empty() || rows.is_empty() {
                continue;
            }
            // Four nested rectangles give full coverage through the guard
            // and taper over three safe texels. Overlaps only add opacity.
            for d in 0..4 {
                let left = columns.start.saturating_sub(d);
                let right = (columns.end + d).min(x.count);
                for row in rows.start.saturating_sub(d)..(rows.end + d).min(y.count) {
                    edges[row * stride + left] += 1;
                    edges[row * stride + right] -= 1;
                }
            }
        }
        let mut bgra = match self.face(index, fill, backdrop, limits) {
            Output::Opaque => return Output::Opaque,
            // Hidden ink can activate a tile without changing any safe pixel.
            // Apply the same guard and feather to tinted blank paper.
            Output::Clear => tint(self.paper, self.paper, fill, backdrop.saturation, limits)
                .repeat(x.count * y.count),
            Output::Image { bgra, .. } => bgra,
        };
        let [_, r, g, b] = fill.rgb.to_be_bytes();
        let mut visible = false;
        for (row, changes) in bgra
            .chunks_exact_mut(x.count * 4)
            .zip(edges.chunks_exact(stride))
        {
            let mut depth = 0_i16;
            for (pixel, delta) in row.as_chunks_mut::<4>().0.iter_mut().zip(changes) {
                depth += delta;
                if depth >= 4 {
                    pixel.copy_from_slice(&[b, g, r, 255]);
                    continue;
                }
                visible = true;
                if depth > 0 {
                    let weight = depth as u16;
                    for (channel, tone) in pixel.iter_mut().zip([b, g, r]) {
                        *channel =
                            ((u16::from(*channel) * (4 - weight) + u16::from(tone) * weight + 2)
                                / 4) as u8;
                    }
                }
            }
        }
        if !visible {
            return Output::Opaque;
        }
        Output::Image {
            width: x.count as u32,
            height: y.count as u32,
            bgra,
        }
    }

    pub(super) fn face(
        &self,
        index: usize,
        fill: Color,
        backdrop: Backdrop,
        limits: Limits,
    ) -> Output {
        if (0..3).any(|i| limits.low[i] > limits.high[i])
            || !limits.gain.is_finite()
            || !backdrop.saturation.is_finite()
            || !(0.0..=1.).contains(&fill.alpha)
        {
            return Output::Opaque;
        }
        if !self.active[index] {
            return Output::Clear;
        }
        let Tile { x, y } = &self.tiles[index];
        let mut bgra = Vec::with_capacity(x.count * y.count * 4);
        for j in 0..y.count {
            let (top, bottom, ty) = y.sample(j);
            let row = |y| &self.pixels[self.plane.index(x.cells.start, y)..][..x.cells.len()];
            let (a, b) = (row(top), row(bottom));
            for i in 0..x.count {
                let (left, right, tx) = x.sample(i);
                let l = (left - x.cells.start) as usize;
                let r = (right - x.cells.start) as usize;
                let pixel = mix(mix(a[l], a[r], tx), mix(b[l], b[r], tx), ty);
                bgra.extend(tint(pixel, self.paper, fill, backdrop.saturation, limits));
            }
        }
        Output::Image {
            width: x.count as u32,
            height: y.count as u32,
            bgra,
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
