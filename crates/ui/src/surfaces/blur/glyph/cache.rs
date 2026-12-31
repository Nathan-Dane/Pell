//! Admit a complete island before drawing any new masks or evicting old ones.
use super::{Budget, Draw, Grid, Mask};
use gpui::{Bounds, DevicePixels, RenderGlyphParams, Size};
use std::collections::{HashMap, HashSet, hash_map::Entry};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_KEYS: usize = 1024;
type RasterBounds = Bounds<DevicePixels>;

#[derive(Default)]
pub(super) struct Masks {
    entries: HashMap<RenderGlyphParams, Mask>,
    bytes: usize,
}

impl Masks {
    pub(super) fn get(&self, key: &RenderGlyphParams) -> Option<&Mask> {
        self.entries.get(key)
    }

    // A hit can only stand in for warm admission. Check every dependency
    // before changing pins so a missing mask leaves normal admission intact.
    pub(super) fn pin_resident(
        &self,
        budget: &mut Budget,
        keys: &HashSet<RenderGlyphParams>,
    ) -> Option<()> {
        let mut bytes = budget.pinned_bytes;
        let mut count = budget.pinned.len();
        for key in keys.difference(&budget.pinned) {
            bytes += self.get(key)?.bytes();
            count += 1;
            if bytes > MAX_BYTES || count > MAX_KEYS {
                return None;
            }
        }
        budget.pinned.extend(keys.iter().cloned());
        budget.pinned_bytes = bytes;
        Some(())
    }

    pub(super) fn prepare(
        &mut self,
        grid: &Grid,
        budget: &mut Budget,
        draws: &[Draw],
        mut measure: impl FnMut(&RenderGlyphParams) -> Option<RasterBounds>,
        mut raster: impl FnMut(
            &RenderGlyphParams,
            RasterBounds,
        ) -> Option<(Size<DevicePixels>, Vec<u8>)>,
    ) -> Option<()> {
        // Count distinct misses first. An oversized cold set costs no native calls.
        let mut keys = HashSet::new();
        let mut misses = 0;
        let mut bytes = budget.pinned_bytes;
        for draw in draws {
            let Draw::Glyph(key, ..) = draw else { continue };
            if budget.pinned.contains(key) || !keys.insert(key.clone()) {
                continue;
            }
            if keys.len() + budget.pinned.len() > MAX_KEYS {
                return None;
            }
            if let Some(mask) = self.entries.get(key) {
                bytes += mask.bytes();
            } else {
                misses += 1;
                if misses > budget.misses {
                    return None;
                }
            }
        }

        // Calculate actual Core Graphics bitmap dimensions including subpixel padding.
        // Keep only geometry until both the frame and the resident set fit.
        let mut pending = HashMap::new();
        let mut pixels = 0;
        let mut paint = 0;
        for draw in draws {
            let bounds = match draw {
                Draw::Rect(bounds, _) => *bounds,
                Draw::Glyph(key, origin, _) => {
                    let mask = if let Some(mask) = self.entries.get(key) {
                        mask
                    } else {
                        if let Entry::Vacant(slot) = pending.entry(key.clone()) {
                            budget.queries = budget.queries.checked_sub(1)?;
                            let bounds = measure(key)?;
                            let shape = geometry(key, bounds)?;
                            pixels += shape.width * shape.height;
                            bytes += shape.storage();
                            if bytes > MAX_BYTES || pixels > budget.pixels {
                                return None;
                            }
                            slot.insert((bounds, shape));
                        }
                        &pending.get(key)?.1
                    };
                    mask.bounds(*origin, key.scale_factor)
                }
            };
            paint += grid.cost(bounds);
            if paint > grid.remaining || paint > budget.remaining.paint {
                return None;
            }
        }

        budget.remaining.paint -= paint;
        budget.pixels -= pixels;
        budget.misses -= misses;
        // Make room only after admission. Include staged masks in the byte cap.
        let added: usize = pending.values().map(|(_, m)| m.storage()).sum();
        if self.bytes + added > MAX_BYTES || self.entries.len() + pending.len() > MAX_KEYS {
            self.entries
                .retain(|key, _| budget.pinned.contains(key) || keys.contains(key));
            self.bytes = bytes - added;
        }
        for (key, (bounds, mask)) in &mut pending {
            if bounds.is_empty() {
                continue;
            }
            let (size, data) = raster(key, *bounds)?;
            if size.width.0 as usize != mask.width || size.height.0 as usize != mask.height {
                return None;
            }
            *mask = Mask::new(mask.offset, mask.width, mask.height, key.is_emoji, &data)?;
        }

        budget.pinned.extend(keys);
        budget.pinned_bytes = bytes;
        self.bytes += added;
        self.entries
            .extend(pending.into_iter().map(|(key, (_, mask))| (key, mask)));
        Some(())
    }
}

fn geometry(key: &RenderGlyphParams, bounds: RasterBounds) -> Option<Mask> {
    let width = usize::try_from(bounds.size.width.0).ok()?;
    let height = usize::try_from(bounds.size.height.0).ok()?;
    if width > 255 || height > 255 {
        return None;
    }
    if bounds.is_empty() {
        return Some(Mask::default());
    }
    // GPUI's Apple rasterizer negates x and adds height to y before drawing.
    bounds.origin.x.0.checked_neg()?;
    bounds.origin.y.0.checked_add(bounds.size.height.0)?;
    Some(Mask {
        offset: bounds.origin.map(|v| v.0 as f32),
        width: width + usize::from(key.subpixel_variant.x != 0),
        height: height + usize::from(key.subpixel_variant.y != 0),
        sums: Vec::new(),
    })
}

impl Mask {
    fn storage(&self) -> usize {
        if self.width == 0 || self.height == 0 {
            return 0;
        }
        (self.width + 1) * (self.height + 1) * size_of::<[u32; 4]>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{FontId, GlyphId, point, px, size};
    use pell_design::appearance::Color;

    fn grid() -> Grid {
        let area = Bounds::new(point(0., 0.), size(400., 80.));
        Grid::new(area, area, 0xffffff, 14.).expect("island")
    }

    fn draws(ids: std::ops::Range<u32>) -> Vec<Draw> {
        ids.map(|id| {
            Draw::Glyph(
                RenderGlyphParams {
                    font_id: FontId(0),
                    glyph_id: GlyphId(id),
                    font_size: px(16.),
                    subpixel_variant: point(0, 0),
                    scale_factor: 2.,
                    is_emoji: false,
                    subpixel_rendering: false,
                    dilation: 0,
                },
                point((id % 40 * 16) as f32, (id / 40 * 8) as f32),
                Color { rgb: 0, alpha: 1. },
            )
        })
        .collect()
    }

    fn bounds(side: i32) -> RasterBounds {
        Bounds::new(
            point(DevicePixels(0), DevicePixels(0)),
            size(DevicePixels(side), DevicePixels(side)),
        )
    }

    #[test]
    fn oversized_fixed_order_never_rasterizes_or_evicts() {
        let grid = grid();
        let mut masks = Masks::default();
        let warm = draws(0..1);
        masks
            .prepare(
                &grid,
                &mut Budget::new(),
                &warm,
                |_| Some(bounds(32)),
                |_, b| Some((b.size, vec![255; 1024])),
            )
            .expect("warm mask");
        let before = masks.bytes;
        let oversized = draws(0..640);
        for _ in 0..8 {
            let mut budget = Budget::new();
            assert!(
                masks
                    .prepare(
                        &grid,
                        &mut budget,
                        &oversized,
                        |_| panic!("count before measuring"),
                        |_, _| panic!("cold churn")
                    )
                    .is_none()
            );
            // Even with relaxed cold limits, the summed-area masks cannot fit.
            let mut relaxed = Budget::new();
            relaxed.misses = 640;
            relaxed.queries = 640;
            relaxed.pixels = 640 * 1024;
            assert!(
                masks
                    .prepare(
                        &grid,
                        &mut relaxed,
                        &oversized,
                        |_| Some(bounds(32)),
                        |_, _| panic!("resident churn")
                    )
                    .is_none()
            );
            assert_eq!(masks.bytes, before);
            assert_eq!(masks.entries.len(), 1);
            masks
                .prepare(
                    &grid,
                    &mut budget,
                    &warm,
                    |_| panic!("evicted"),
                    |_, _| panic!("rerasterized"),
                )
                .expect("still warm");
        }
    }

    #[test]
    fn frame_shares_misses_and_pins_the_combined_footprint() {
        let grid = grid();
        let mut masks = Masks::default();
        let mut budget = Budget::new();
        let first = draws(0..200);
        masks
            .prepare(
                &grid,
                &mut budget,
                &first,
                |_| Some(bounds(32)),
                |_, b| Some((b.size, vec![255; 1024])),
            )
            .expect("first island");
        assert!(
            masks
                .prepare(
                    &grid,
                    &mut budget,
                    &draws(200..257),
                    |_| panic!("only 56 misses left"),
                    |_, _| panic!("over budget")
                )
                .is_none()
        );
        masks
            .prepare(
                &grid,
                &mut budget,
                &first,
                |_| panic!("already pinned"),
                |_, _| panic!("warm"),
            )
            .expect("repeat");
        assert_eq!(budget.misses, 56);
        assert_eq!(budget.pinned_bytes, masks.bytes);

        // Isolate residency from the tighter production per-frame cold limits.
        budget.pixels = usize::MAX;
        assert!(
            masks
                .prepare(
                    &grid,
                    &mut budget,
                    &draws(200..210),
                    |_| Some(bounds(255)),
                    |_, _| panic!("too large to coexist")
                )
                .is_none()
        );
        assert_eq!(masks.entries.len(), 200);
    }

    #[test]
    fn varied_prose_under_a_wide_island_is_admitted_in_one_cold_frame() {
        let grid = grid();
        let mut masks = Masks::default();
        let mut budget = Budget::new();
        masks
            .prepare(
                &grid,
                &mut budget,
                &draws(0..160),
                |_| Some(bounds(32)),
                |_, b| Some((b.size, vec![255; 1024])),
            )
            .expect("cold prose");
        assert_eq!(masks.entries.len(), 160);
    }

    #[test]
    fn refuses_bad_raster_bounds_and_excessive_paint_before_native_allocation() {
        let grid = grid();
        let mut masks = Masks::default();
        for side in [-1, 256, i32::MAX] {
            assert!(
                masks
                    .prepare(
                        &grid,
                        &mut Budget::new(),
                        &draws(0..1),
                        |_| Some(bounds(side)),
                        |_, _| panic!("invalid bounds")
                    )
                    .is_none()
            );
        }
        let mut budget = Budget::new();
        budget.remaining.paint = 1;
        assert!(
            masks
                .prepare(
                    &grid,
                    &mut budget,
                    &draws(0..1),
                    |_| Some(bounds(32)),
                    |_, _| panic!("too many cells")
                )
                .is_none()
        );
    }
}
