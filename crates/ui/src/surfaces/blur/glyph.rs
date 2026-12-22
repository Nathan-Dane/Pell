//! The GPUI-dependent part of sampling left-aligned, already shaped editor rows.
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

use super::{Color, Grid, Rgb, channels};
use gpui::{
    Bounds, LineLayout, Pixels, PlatformTextSystem, Point, RenderGlyphParams, SUBPIXEL_VARIANTS_X,
    SUBPIXEL_VARIANTS_Y, point, size,
};

pub(super) struct Budget {
    runs: usize,
    visits: usize,
    misses: usize,
    pixels: usize,
}

impl Budget {
    pub(super) fn new() -> Self {
        Self {
            runs: 512,
            visits: 16_384,
            misses: 128,
            pixels: 192_000,
        }
    }
}

pub(super) struct Cache {
    text: Arc<dyn PlatformTextSystem>,
    entries: HashMap<RenderGlyphParams, Mask>,
    order: VecDeque<RenderGlyphParams>,
    bytes: usize,
}

impl Cache {
    pub(super) fn new(text: Arc<dyn PlatformTextSystem>) -> Self {
        Self {
            text,
            entries: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn line(
        &mut self,
        grid: &mut Grid,
        budget: &mut Budget,
        scale: f32,
        origin: Point<Pixels>,
        height: Pixels,
        layout: &LineLayout,
        ink: Color,
    ) -> Option<()> {
        let baseline = origin.y + ((height - layout.ascent - layout.descent) / 2. + layout.ascent);
        let em = f32::from(layout.font_size);
        if !(1.0..=128.).contains(&em) {
            return None;
        }
        let dilation = self.text.glyph_dilation_for_color(super::super::color(ink));
        // Paint order need not be monotonic. Reject oversized runs in constant time
        // rather than binary searching by position or scanning a whole long line.
        budget.runs = budget.runs.checked_sub(layout.runs.len())?;
        for run in &layout.runs {
            budget.visits = budget.visits.checked_sub(run.glyphs.len())?;
            let bbox = self
                .text
                .font_metrics(run.font_id)
                .bounding_box(layout.font_size);
            let reach = bbox.size.map(|v| f32::from(v).max(em) + 2. / scale);
            for glyph in &run.glyphs {
                let x = f32::from(origin.x + glyph.position.x);
                let y = f32::from(baseline + glyph.position.y);
                if x + reach.width < grid.clip.left()
                    || x - reach.width > grid.clip.right()
                    || y + reach.height < grid.clip.top()
                    || y - reach.height > grid.clip.bottom()
                {
                    continue;
                }
                let emoji = glyph.is_emoji;
                let (x, sx) = quantize(x * scale, if emoji { 1 } else { SUBPIXEL_VARIANTS_X });
                let (y, sy) = quantize(y * scale, if emoji { 1 } else { SUBPIXEL_VARIANTS_Y });
                let params = RenderGlyphParams {
                    font_id: run.font_id,
                    glyph_id: glyph.id,
                    font_size: layout.font_size,
                    subpixel_variant: point(sx, sy),
                    scale_factor: scale,
                    is_emoji: emoji,
                    subpixel_rendering: false,
                    dilation: if emoji { 0 } else { dilation },
                };
                let mask = self.resolve(params, budget)?;
                let start = point(x, y) + mask.offset;
                let bounds = Bounds::new(
                    start.map(|v| v / scale),
                    size(mask.width as f32 / scale, mask.height as f32 / scale),
                );
                grid.paint(bounds, |part| {
                    let local = part.map(|v| v * scale);
                    mask.sample(
                        Bounds::new(local.origin - start, local.size),
                        ink,
                        emoji,
                        scale,
                    )
                })?;
            }
        }
        Some(())
    }

    fn resolve(&mut self, params: RenderGlyphParams, budget: &mut Budget) -> Option<&Mask> {
        if !self.entries.contains_key(&params) {
            budget.misses = budget.misses.checked_sub(1)?;
            let bounds = self.text.glyph_raster_bounds(&params).ok()?;
            let offset = bounds.origin.map(|v| v.0 as f32);
            let mask = if bounds.is_empty() {
                Mask::default()
            } else {
                let width = usize::try_from(bounds.size.width.0).ok()?;
                let height = usize::try_from(bounds.size.height.0).ok()?;
                // Core Graphics adds a pixel for a nonzero subpixel phase.
                if width > 255 || height > 255 {
                    return None;
                }
                budget.pixels = budget.pixels.checked_sub((width + 1) * (height + 1))?;
                let (size, bytes) = self.text.rasterize_glyph(&params, bounds).ok()?;
                Mask::new(
                    offset,
                    size.width.0 as usize,
                    size.height.0 as usize,
                    params.is_emoji,
                    &bytes,
                )?
            };
            while self.bytes + mask.bytes() > 8 * 1024 * 1024 || self.entries.len() >= 1024 {
                let oldest = self.order.pop_front()?;
                self.bytes -= self.entries.remove(&oldest)?.bytes();
            }
            self.bytes += mask.bytes();
            self.order.push_back(params.clone());
            self.entries.insert(params.clone(), mask);
        }
        self.entries.get(&params)
    }
}

// Match Window::paint_glyph and paint_emoji, including ties towards zero.
fn quantize(value: f32, variants: u8) -> (f32, u8) {
    let n = variants as f32;
    let q = ((value * n).abs() - 0.5).ceil().copysign(value) / n;
    (q.trunc(), (q.fract() * n) as u8)
}

// Summed areas of premultiplied RGBA let a blur cell sample even a large
// glyph in constant time. A8 stores coverage only and takes the live ink.
#[derive(Default)]
struct Mask {
    offset: Point<f32>,
    width: usize,
    height: usize,
    sums: Vec<[u32; 4]>,
}

impl Mask {
    fn bytes(&self) -> usize {
        self.sums.capacity() * size_of::<[u32; 4]>()
    }

    fn new(
        offset: Point<f32>,
        width: usize,
        height: usize,
        emoji: bool,
        bytes: &[u8],
    ) -> Option<Self> {
        let stride = if emoji { 4 } else { 1 };
        if width > 256 || height > 256 || bytes.len() != width * height * stride {
            return None;
        }
        let pitch = width + 1;
        let mut sums = vec![[0; 4]; pitch * (height + 1)];
        for (i, p) in bytes.chunks_exact(stride).enumerate() {
            let at = (i / width + 1) * pitch + i % width + 1;
            let rgba = if emoji {
                let a = p[3] as u32;
                let premul = |v: u8| (v as u32 * a + 127) / 255;
                [premul(p[2]), premul(p[1]), premul(p[0]), a]
            } else {
                [0, 0, 0, p[0] as u32]
            };
            sums[at] = std::array::from_fn(|c| {
                rgba[c] + sums[at - 1][c] + sums[at - pitch][c] - sums[at - pitch - 1][c]
            });
        }
        Some(Self {
            offset,
            width,
            height,
            sums,
        })
    }

    fn sample(&self, part: Bounds<f32>, ink: Color, emoji: bool, scale: f32) -> (Rgb, f32) {
        let at = |x: f32, y: f32| {
            self.sums[(y.round() as usize).min(self.height) * (self.width + 1)
                + (x.round() as usize).min(self.width)]
        };
        let tl = at(part.left(), part.top());
        let tr = at(part.right(), part.top());
        let bl = at(part.left(), part.bottom());
        let br = at(part.right(), part.bottom());
        let sum = |i: usize| (br[i] + tl[i] - tr[i] - bl[i]) as f32;
        let alpha = sum(3);
        let coverage = alpha / (255. * scale * scale);
        if emoji && alpha > 0. {
            (std::array::from_fn(|i| sum(i) * 255. / alpha), coverage)
        } else {
            (channels(ink.rgb), coverage * ink.alpha)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_is_clipped_and_recolored_without_rasterizing_again() {
        let mask = Mask::new(point(0., 0.), 2, 1, false, &[0, 255]).expect("A8");
        let right = Bounds::new(point(1., 0.), size(1., 1.));
        for rgb in [0xabcdef, 0x123456] {
            assert_eq!(
                mask.sample(right, Color { rgb, alpha: 0.5 }, false, 1.),
                (channels(rgb), 0.5)
            );
        }
        let emoji =
            Mask::new(point(0., 0.), 2, 1, true, &[255, 0, 0, 255, 0, 0, 255, 128]).expect("BGRA");
        assert_eq!(
            emoji.sample(right, Color { rgb: 0, alpha: 1. }, true, 1.),
            ([255., 0., 0.], 128. / 255.)
        );
        assert!(Mask::new(point(0., 0.), 1, 1, true, &[255]).is_none());
    }

    #[test]
    fn phase_and_integer_origin_follow_window_rounding() {
        assert_eq!(quantize(10.375, 4), (10., 1));
        assert_eq!(quantize(10.9, 4), (11., 0));
        assert_eq!(quantize(-10.5, 1), (-10., 0));
    }
}
