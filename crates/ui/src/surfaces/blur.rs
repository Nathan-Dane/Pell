//! Same-frame, window-local backdrop. Only raster coverage survives a paint.
use std::sync::Arc;

use gpui::{Bounds, LineLayout, Pixels, PlatformTextSystem, Point, point, size};
use pell_design::appearance::{Backdrop, Color};

mod glyph;

pub(crate) enum Primitive<'a> {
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
}

impl Blur {
    /// Use the same platform that shaped the lines. Recreate on font database replacement.
    pub(crate) fn new(text: Arc<dyn PlatformTextSystem>) -> Self {
        Self {
            glyphs: glyph::Cache::new(text),
            budget: glyph::Budget::new(),
        }
    }

    /// Reset once per window paint, before rendering any of its islands.
    pub(crate) fn begin_frame(&mut self) {
        self.budget = glyph::Budget::new();
    }

    /// Supply bounded visible primitives in paint order, in window coordinates.
    /// The caller stretches the image to exactly the island and clips its corners.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render<'a>(
        &mut self,
        island: Bounds<Pixels>,
        viewport: crate::viewport::PaintArea,
        scale: f32,
        paper: u32,
        fill: Color,
        backdrop: Backdrop,
        limits: Limits,
        source: impl IntoIterator<Item = Primitive<'a>>,
    ) -> Output {
        if !self.budget.take_island()
            || !cfg!(target_os = "macos")
            || !(0.5..=4.).contains(&scale)
            || (0..3).any(|i| limits.low[i] > limits.high[i])
            || !limits.gain.is_finite()
            || !backdrop.saturation.is_finite()
            || !(0.0..=1.).contains(&fill.alpha)
        {
            return Output::Opaque;
        }
        let Some(mut grid) = Grid::new(
            island.map(f32::from),
            viewport.bounds.map(f32::from),
            paper,
            backdrop.blur,
        ) else {
            return Output::Opaque;
        };
        grid.clip_caption(viewport);
        if grid.clip.is_empty() {
            return Output::Clear;
        }
        if self
            .glyphs
            .paint(&mut grid, &mut self.budget, scale, source)
            .is_none()
        {
            return Output::Opaque;
        }
        grid.finish(fill, backdrop, limits)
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
            (base + room * x / (1. + x.powi(4)).powf(0.25)).clamp(low, high)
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

// Each axis spans the exact island, plus three standard deviations on both sides.
struct Axis {
    start: f32,
    step: f32,
    count: usize,
    weights: Vec<f32>,
}

impl Axis {
    fn new(origin: f32, extent: f32, sigma: f32, detail: f32) -> Option<Self> {
        if !origin.is_finite() || !(1.0..=8192.).contains(&extent) {
            return None;
        }
        let count = (extent / (sigma / detail).max(2.)).ceil() as usize;
        let step = extent / count as f32;
        let pad = (3. * sigma / step).ceil() as usize;
        let mut weights: Vec<_> = (0..=2 * pad)
            .map(|i| {
                let d = i.abs_diff(pad) as f32 * step / sigma;
                (-0.5 * d * d).exp()
            })
            .collect();
        let sum: f32 = weights.iter().sum();
        for w in &mut weights {
            *w /= sum;
        }
        Some(Self {
            start: origin - pad as f32 * step,
            step,
            count,
            weights,
        })
    }

    fn padded(&self) -> usize {
        self.count + self.weights.len() - 1
    }

    fn cells(&self, from: f32, to: f32) -> std::ops::Range<usize> {
        let start = ((from - self.start) / self.step).floor() as usize;
        let end = ((to - self.start) / self.step).ceil() as usize;
        start.min(self.padded())..end.min(self.padded())
    }

    fn filter(&self, pixels: &[Rgb], stride: usize) -> Rgb {
        let mut sum = [0.; 3];
        for (i, weight) in self.weights.iter().enumerate() {
            let p = pixels[i * stride];
            for c in 0..3 {
                sum[c] += p[c] * weight;
            }
        }
        sum
    }
}

struct Grid {
    x: Axis,
    y: Axis,
    clip: Bounds<f32>,
    regions: [Bounds<f32>; 2],
    paper: Rgb,
    pixels: Vec<Rgb>,
    remaining: usize,
    touched: bool,
}

impl Grid {
    fn new(island: Bounds<f32>, viewport: Bounds<f32>, paper: u32, sigma: f32) -> Option<Self> {
        if !(1.0..=32.).contains(&sigma) {
            return None;
        }
        // Sample a large surface more coarsely before giving up on it. Two
        // samples per standard deviation still describe the filtered image.
        let (x, y) = [3., 2.5, 2.].into_iter().find_map(|detail| {
            let x = Axis::new(island.left(), island.size.width, sigma, detail)?;
            let y = Axis::new(island.top(), island.size.height, sigma, detail)?;
            let cells = x.padded() * y.padded();
            (cells <= 48_000 && cells * (x.weights.len() + y.weights.len()) <= 2_000_000)
                .then_some((x, y))
        })?;
        let cells = x.padded() * y.padded();
        let padded = Bounds::new(
            point(x.start, y.start),
            size(x.step * x.padded() as f32, y.step * y.padded() as f32),
        );
        let clip = padded.intersect(&viewport);
        Some(Self {
            x,
            y,
            clip,
            regions: [clip, Bounds::default()],
            paper: channels(paper),
            pixels: vec![channels(paper); cells],
            remaining: 64_000,
            touched: false,
        })
    }

    fn clip_caption(&mut self, viewport: crate::viewport::PaintArea) {
        // Keep a single paint pass unless this padded tile actually
        // reaches the excluded corner.
        let [below, beside] = viewport.regions;
        if self.clip.top() < f32::from(below.top())
            && (beside.is_empty() || self.clip.left() < f32::from(beside.left()))
        {
            self.regions = viewport
                .regions
                .map(|region| self.clip.intersect(&region.map(f32::from)));
        }
    }

    fn cost(&self, bounds: Bounds<f32>) -> usize {
        self.regions
            .iter()
            .map(|region| region.intersect(&bounds))
            .filter(|part| !part.is_empty())
            .map(|part| {
                self.x.cells(part.left(), part.right()).len()
                    * self.y.cells(part.top(), part.bottom()).len()
            })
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

    // Sample returns straight color and the integral of alpha over the clipped area.
    fn paint(
        &mut self,
        bounds: Bounds<f32>,
        sample: impl Fn(Bounds<f32>) -> (Rgb, f32),
    ) -> Option<()> {
        for region in self.regions {
            if region.intersects(&bounds) {
                self.paint_part(region.intersect(&bounds), &sample)?;
            }
        }
        Some(())
    }

    fn paint_part(
        &mut self,
        bounds: Bounds<f32>,
        sample: &impl Fn(Bounds<f32>) -> (Rgb, f32),
    ) -> Option<()> {
        if bounds.is_empty() {
            return Some(());
        }
        let xs = self.x.cells(bounds.left(), bounds.right());
        let ys = self.y.cells(bounds.top(), bounds.bottom());
        self.remaining = self.remaining.checked_sub(xs.len() * ys.len())?;
        let area = self.x.step * self.y.step;
        for y in ys {
            for x in xs.clone() {
                let origin = point(
                    self.x.start + x as f32 * self.x.step,
                    self.y.start + y as f32 * self.y.step,
                );
                let cell = Bounds::new(origin, size(self.x.step, self.y.step));
                let part = bounds.intersect(&cell);
                if part.is_empty() {
                    continue;
                }
                let (color, coverage) = sample(part);
                if coverage > 0. {
                    let p = &mut self.pixels[y * self.x.padded() + x];
                    *p = mix(*p, color, (coverage / area).min(1.));
                    self.touched = true;
                }
            }
        }
        Some(())
    }

    fn finish(self, fill: Color, backdrop: Backdrop, limits: Limits) -> Output {
        if !self.touched {
            return Output::Clear;
        }
        let width = self.x.count;
        let height = self.y.count;
        let mut rows = Vec::with_capacity(width * self.y.padded());
        for row in self.pixels.chunks_exact(self.x.padded()) {
            for x in 0..width {
                rows.push(self.x.filter(&row[x..], 1));
            }
        }
        let mut bgra = Vec::with_capacity(width * height * 4);
        for i in 0..width * height {
            let p = self.y.filter(&rows[i..], width);
            bgra.extend(tint(p, self.paper, fill, backdrop.saturation, limits));
        }
        Output::Image {
            width: width as u32,
            height: height as u32,
            bgra,
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
