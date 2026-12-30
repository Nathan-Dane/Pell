//! The GPUI-dependent part of sampling left-aligned, already shaped editor rows.
use std::{collections::HashSet, sync::Arc};

use super::{Color, Grid, Primitive, Rgb, channels};
use gpui::{
    Bounds, LineLayout, Pixels, PlatformTextSystem, Point, RenderGlyphParams, SUBPIXEL_VARIANTS_X,
    SUBPIXEL_VARIANTS_Y, point, size,
};

mod cache;

// These counters depend on the sampled geometry and shaped rows. Queries,
// misses and raster pixels instead depend on current mask residency.
#[derive(Clone, Copy, Default)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(in crate::surfaces) struct Work {
    islands: usize,
    primitives: usize,
    filter: usize,
    paint: usize,
    runs: usize,
    scan: usize,
    visits: usize,
}

impl Work {
    pub(in crate::surfaces) fn checked_sub(self, other: Self) -> Option<Self> {
        Some(Self {
            islands: self.islands.checked_sub(other.islands)?,
            primitives: self.primitives.checked_sub(other.primitives)?,
            filter: self.filter.checked_sub(other.filter)?,
            paint: self.paint.checked_sub(other.paint)?,
            runs: self.runs.checked_sub(other.runs)?,
            scan: self.scan.checked_sub(other.scan)?,
            visits: self.visits.checked_sub(other.visits)?,
        })
    }

    pub(super) fn add_line(&mut self, line: Self) {
        self.runs += line.runs;
        self.scan += line.scan;
        self.visits += line.visits;
    }

    pub(super) fn visited(self) -> bool {
        self.visits != 0
    }
}

pub(super) struct Budget {
    pub(super) remaining: Work,
    pub(super) dependencies: HashSet<RenderGlyphParams>,
    queries: usize,
    pinned: HashSet<RenderGlyphParams>,
    pinned_bytes: usize,
    misses: usize,
    pixels: usize,
}

impl Budget {
    #[cfg(test)]
    pub(super) fn assert_same_admission(&self, other: &Self) {
        assert_eq!(self.remaining, other.remaining);
        assert_eq!(self.pinned, other.pinned);
        assert_eq!(self.pinned_bytes, other.pinned_bytes);
        assert_eq!(self.queries, other.queries);
        assert_eq!(self.misses, other.misses);
        assert_eq!(self.pixels, other.pixels);
    }

    pub(super) fn new() -> Self {
        Self {
            remaining: Work {
                islands: 8,
                primitives: 1024,
                filter: 3_000_000,
                paint: 96_000,
                // Emoji and mixed scripts split one row into many short runs.
                runs: 4096,
                // Unwrapped rows can extend far beyond the window. Only
                // glyphs near a surface count as visits.
                scan: 4 * 1024 * 1024,
                visits: 16_384,
            },
            dependencies: HashSet::new(),
            queries: 256,
            pinned: HashSet::new(),
            pinned_bytes: 0,
            // Admission is all or nothing, so text with more distinct glyphs
            // than this never warms the cache and its island stays opaque.
            // Varied prose under a wide tab strip needs about 130.
            misses: 256,
            pixels: 384_000,
        }
    }

    pub(super) fn take_island(&mut self) -> bool {
        if self.remaining.islands == 0 {
            return false;
        }
        self.remaining.islands -= 1;
        true
    }

    pub(super) fn allowance(&self, mut cost: Work, primitives: usize) -> Option<Work> {
        cost.primitives = primitives;
        self.remaining.checked_sub(cost)
    }

    pub(super) fn reserve(
        &mut self,
        cache: &Cache,
        remaining: Work,
        keys: &HashSet<RenderGlyphParams>,
    ) -> Option<()> {
        cache.masks.pin_resident(self, keys)?;
        self.remaining = remaining;
        Some(())
    }
}

enum Draw {
    Rect(Bounds<f32>, Color),
    Glyph(RenderGlyphParams, Point<f32>, Color),
}

pub(super) struct Cache {
    text: Arc<dyn PlatformTextSystem>,
    masks: cache::Masks,
}

impl Cache {
    pub(super) fn new(text: Arc<dyn PlatformTextSystem>) -> Self {
        Self {
            text,
            masks: cache::Masks::default(),
        }
    }

    pub(super) fn paint<'a>(
        &mut self,
        grid: &mut Grid,
        budget: &mut Budget,
        scale: f32,
        source: impl IntoIterator<Item = Primitive<'a>>,
    ) -> Option<()> {
        budget.remaining.filter = budget
            .remaining
            .filter
            .checked_sub(grid.pixels.len() * 2 * grid.weights.len())?;
        let mut draws = Vec::new();
        // Keep mask admission atomic. A panel reserves the same cell work
        // as a solid quad and substitutes its tile only during replay.
        let mut clips = Vec::new();
        let mut glyph_mask = None;
        let mut panels = Vec::new();
        for (i, primitive) in source.into_iter().enumerate() {
            if i >= 512 {
                return None;
            }
            budget.remaining.primitives = budget.remaining.primitives.checked_sub(1)?;
            match primitive {
                Primitive::Clip(clip, raw) => {
                    glyph_mask = raw;
                    clips.push((draws.len(), clip.map(f32::from)));
                }
                Primitive::Panel(bounds, radius, color, image) => {
                    panels.push((draws.len(), radius, image));
                    draws.push(Draw::Rect(bounds.map(f32::from), color));
                }
                Primitive::Rect(bounds, color) => {
                    draws.push(Draw::Rect(bounds.map(f32::from), color))
                }
                Primitive::Line {
                    origin,
                    height,
                    layout,
                    ink,
                } => {
                    let before = budget.remaining;
                    self.line(
                        &grid.clips,
                        &mut budget.remaining,
                        scale,
                        origin,
                        height,
                        layout,
                        ink,
                        glyph_mask,
                        &mut draws,
                    )?;
                    grid.lines.push(before.checked_sub(budget.remaining)?);
                }
            }
        }
        let text = &self.text;
        self.masks.prepare(
            grid,
            budget,
            &draws,
            |key| text.glyph_raster_bounds(key).ok(),
            |key, bounds| text.rasterize_glyph(key, bounds).ok(),
        )?;
        let viewport = grid.viewport;
        let mut clips = clips.into_iter().peekable();
        let mut panels = panels.into_iter().peekable();
        for (i, draw) in draws.into_iter().enumerate() {
            while let Some((_, clip)) = clips.next_if(|(at, _)| *at == i) {
                grid.viewport = viewport.intersect(&clip);
            }
            match draw {
                Draw::Rect(bounds, color) => {
                    if let Some((_, radius, image)) = panels.next_if(|(at, _, _)| *at == i) {
                        grid.panel(bounds, radius, color, image)?;
                    } else {
                        grid.rect(bounds, color)?;
                    }
                }
                Draw::Glyph(key, origin, ink) => {
                    let mask = self.masks.get(&key)?;
                    let start = origin + mask.offset;
                    let bounds = mask.bounds(origin, scale);
                    grid.paint(bounds, |part| {
                        let local = part.map(|v| v * scale);
                        mask.sample(
                            Bounds::new(local.origin - start, local.size),
                            ink,
                            key.is_emoji,
                            scale,
                        )
                    })?;
                    // Earlier stacks may already have pinned this glyph.
                    budget.dependencies.insert(key);
                }
            }
        }
        grid.viewport = viewport;
        Some(())
    }

    // A zero visit allowance stops at the first possible sprite, before
    // quantization, mask lookup or rasterization. Even a clipped sprite would
    // need admission and pinning, so only a completely empty draw list is safe.
    pub(super) fn skipped(
        &self,
        groups: &[Vec<Bounds<f32>>],
        remaining: &mut Work,
        scale: f32,
        primitive: Primitive<'_>,
        mask: Option<Bounds<Pixels>>,
    ) -> Option<Work> {
        let Primitive::Line {
            origin,
            height,
            layout,
            ink,
        } = primitive
        else {
            return None;
        };
        let before = *remaining;
        remaining.visits = 0;
        for clips in groups {
            self.line(
                clips,
                remaining,
                scale,
                origin,
                height,
                layout,
                ink,
                mask,
                &mut Vec::new(),
            )?;
        }
        remaining.visits = before.visits;
        before.checked_sub(*remaining)
    }

    #[allow(clippy::too_many_arguments)]
    fn line(
        &self,
        clips: &[Bounds<f32>],
        remaining: &mut Work,
        scale: f32,
        origin: Point<Pixels>,
        height: Pixels,
        layout: &LineLayout,
        ink: Color,
        glyph_mask: Option<Bounds<Pixels>>,
        draws: &mut Vec<Draw>,
    ) -> Option<()> {
        let baseline = origin.y + ((height - layout.ascent - layout.descent) / 2. + layout.ascent);
        let em = f32::from(layout.font_size);
        if !(1.0..=128.).contains(&em) {
            return None;
        }
        // Every surface in a frame offers all visible rows to one shared budget.
        // Leave out rows that cannot reach this one before charging for them.
        // Allow a line of vertical offset within the row, plus the glyph itself.
        let line = f32::from(height.max(layout.ascent + layout.descent)).max(em);
        let distance = clips
            .iter()
            .filter(|clip| !clip.is_empty())
            .map(|clip| {
                let above = f32::from(baseline) - line - clip.bottom();
                let below = clip.top() - f32::from(baseline) - line;
                above.max(below)
            })
            .fold(f32::INFINITY, f32::min);
        // Masks stop at 256 device pixels, so nothing taller is ever sampled.
        if distance > (256. / scale).max(4. * em) {
            return Some(());
        }
        // Unwrapped rows can extend far beyond the last surface. Reject
        // distant glyphs once before testing the individual padded clips.
        let (left, right) = horizontal_extent(clips);
        let dilation = self.text.glyph_dilation_for_color(super::super::color(ink));
        // Paint order need not be monotonic, so look at each position instead of
        // searching. Reject oversized runs in constant time before the scan.
        remaining.runs = remaining.runs.checked_sub(layout.runs.len())?;
        for run in &layout.runs {
            let bbox = self
                .text
                .font_metrics(run.font_id)
                .bounding_box(layout.font_size);
            let reach = bbox.size.map(|v| f32::from(v).max(em) + 2. / scale);
            if distance > reach.height {
                continue;
            }
            remaining.scan = remaining.scan.checked_sub(run.glyphs.len())?;
            for glyph in &run.glyphs {
                let left_edge = origin.x + glyph.position.x;
                // GPUI paint_line tests the run's maximum box before applying
                // the baseline offset and the sprite's device-pixel clip.
                if glyph_mask.is_some_and(|mask| {
                    !Bounds::new(point(left_edge, origin.y), bbox.size).intersects(&mask)
                }) {
                    continue;
                }
                let x = f32::from(left_edge);
                if x + reach.width < left || x - reach.width > right {
                    continue;
                }
                let y = f32::from(baseline + glyph.position.y);
                if !clips.iter().any(|clip| {
                    !clip.is_empty()
                        && x + reach.width >= clip.left()
                        && x - reach.width <= clip.right()
                        && y + reach.height >= clip.top()
                        && y - reach.height <= clip.bottom()
                }) {
                    continue;
                }
                remaining.visits = remaining.visits.checked_sub(1)?;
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
                draws.push(Draw::Glyph(params, point(x, y), ink));
            }
        }
        Some(())
    }
}

fn horizontal_extent(clips: &[Bounds<f32>]) -> (f32, f32) {
    clips
        .iter()
        .filter(|clip| !clip.is_empty())
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(left, right), clip| {
            (left.min(clip.left()), right.max(clip.right()))
        })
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
    fn bounds(&self, origin: Point<f32>, scale: f32) -> Bounds<f32> {
        Bounds::new(
            (origin + self.offset).map(|v| v / scale),
            size(self.width as f32 / scale, self.height as f32 / scale),
        )
    }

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
            (
                std::array::from_fn(|i| sum(i) * 255. / alpha),
                coverage * ink.alpha,
            )
        } else {
            (channels(ink.rgb), coverage * ink.alpha)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_charge_warm_work_and_repin_shared_glyphs_atomically() {
        use super::super::{
            Blur, Sampling,
            tests::{Blocks, dense_row},
        };
        use gpui::px;

        let mut blur = Blur::new(Arc::<Blocks>::default());
        let row = dense_row(0, 1);
        let view = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(80.)));
        let record = |blur: &mut Blur| {
            let mut sampling = Sampling::start(blur);
            let line = Primitive::Line {
                origin: point(px(0.), px(0.)),
                height: px(24.),
                layout: &row,
                ink: Color { rgb: 0, alpha: 1. },
            };
            let filtered = blur
                .filter(&[view], view, 2., 0xffffff, 14., [line])
                .expect("admitted");
            sampling.include(&filtered);
            sampling.finish(blur);
            sampling
        };
        let cold = record(&mut blur);
        assert!(!cold.keys.is_empty());
        let shared = record(&mut blur);
        assert_eq!(shared.keys, cold.keys);
        assert_eq!(shared.work, cold.work);
        assert!(shared.work.runs > 0 && shared.work.scan > 0 && shared.work.visits > 0);

        blur.begin_frame();
        record(&mut blur);
        let warm = blur.budget.remaining;
        let bytes = blur.budget.pinned_bytes;
        blur.begin_frame();
        let initial = blur.budget.remaining;
        for sampling in [&cold, &shared] {
            blur.begin_frame();
            let remaining = sampling.allowance(&blur, 1).expect("fits");
            sampling.reserve(&mut blur, remaining).expect("warm hit");
            assert_eq!(blur.budget.remaining, warm);
            assert_eq!(blur.budget.pinned, cold.keys);
            assert_eq!(blur.budget.pinned_bytes, bytes);
            let fresh = Budget::new();
            assert_eq!(blur.budget.queries, fresh.queries);
            assert_eq!(blur.budget.pixels, fresh.pixels);
            assert_eq!(blur.budget.misses, fresh.misses);
        }

        blur.begin_frame();
        blur.glyphs.masks = cache::Masks::default();
        let remaining = shared.allowance(&blur, 1).expect("fits");
        assert!(shared.reserve(&mut blur, remaining).is_none());
        assert_eq!(blur.budget.remaining, initial);
        assert!(blur.budget.pinned.is_empty());
        assert_eq!(blur.budget.pinned_bytes, 0);
        record(&mut blur);
        assert_eq!(blur.budget.remaining, warm);
    }

    #[test]
    fn horizontal_extent_includes_disjoint_halos_in_any_paint_order() {
        let clips = [
            Bounds::new(point(90., 25.), size(10., 20.)),
            Bounds::new(point(-500., 0.), size(60., 0.)),
            Bounds::new(point(-3.5, 0.), size(9., 7.)),
        ];
        assert_eq!(horizontal_extent(&clips), (-3.5, 100.));
    }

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
