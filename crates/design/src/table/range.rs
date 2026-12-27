//! Visible selection boundaries in viewport-local logical pixels.
use super::Layout;

/// Join the previous end to start by a line, then draw a quarter circle
/// through this turn. Close each loop and fill all loops as one compound path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RangeArc {
    pub start: [f32; 2],
    pub end: [f32; 2],
    pub center: [f32; 2],
    pub radius: f32,
    /// In screen coordinates. Holes wind opposite to the outer perimeter.
    pub clockwise: bool,
}

impl Layout<'_> {
    /// Trace header and body separately. Clip body paths to the body viewport.
    /// Include a one-cell margin so scrolling through a selection doesn't
    /// round its edges at the top, right or bottom of the viewport.
    pub fn range_contours(
        &self,
        header: bool,
        many: bool,
        mut contains: impl FnMut(usize, usize) -> bool,
    ) -> Vec<Vec<RangeArc>> {
        let (rows, top) = if header {
            if !self.view.header || self.view.records == 0 {
                return vec![];
            }
            (0..1, self.heading().start)
        } else {
            if self.rows.is_empty() {
                return vec![];
            }
            let first = self
                .rows
                .start
                .saturating_sub(1)
                .max(usize::from(self.view.header));
            let top =
                self.row_top(self.rows.start) - (self.rows.start - first) as f32 * self.row_height;
            (
                first..self.rows.end.saturating_add(1).min(self.view.records),
                top,
            )
        };
        let mut xs = vec![self.gutter().end];
        let mut columns = Vec::new();
        let edges = &self.columns.edges;
        let end = (self.moving.end + 1).min(edges.len() - 1);
        for c in (0..self.pins).chain(self.moving.start..end) {
            let shift = if c < self.pins { 0. } else { self.scroll.x };
            let right = self.edge(edges[c + 1], shift);
            // Scrolling edges hidden behind pins collapse onto the pin line.
            if right - xs.last().expect("gutter edge") > 0.5 {
                xs.push(right);
                columns.push(c);
            }
        }
        let ys: Vec<_> = (0..=rows.len())
            .map(|i| top + i as f32 * self.row_height)
            .collect();
        let width = xs.len();
        // One outgoing bit per direction per visible vertex. Shared edges
        // cancel as the next selected neighbour is visited in row order.
        let mut edges = vec![0u8; width * ys.len()];
        for (i, r) in rows.enumerate() {
            for (j, &c) in columns.iter().enumerate() {
                if !contains(r, c) {
                    continue;
                }
                let v = i * width + j;
                if edges[v + 1] & 4 != 0 {
                    edges[v + 1] &= !4;
                } else {
                    edges[v] |= 1;
                }
                if edges[v] & 2 != 0 {
                    edges[v] &= !2;
                } else {
                    edges[v + width] |= 8;
                }
                edges[v + 1] |= 2;
                edges[v + width + 1] |= 4;
            }
        }
        let snug = self.view.compact || self.row_height < 28.;
        trace(edges, &xs, &ys, self.boundary(), snug, many)
    }
}

// Directions are clockwise from east. Each set bit is consumed exactly once.
fn trace(
    mut edges: Vec<u8>,
    xs: &[f32],
    ys: &[f32],
    boundary: f32,
    snug: bool,
    many: bool,
) -> Vec<Vec<RangeArc>> {
    let width = xs.len();
    let mut paths = Vec::new();
    for start in 0..edges.len() {
        while edges[start] != 0 {
            let mut v = start;
            let first = edges[v].trailing_zeros() as usize;
            let mut d = first;
            let mut turns = Vec::new();
            loop {
                edges[v] &= !(1 << d);
                v = match d {
                    0 => v + 1,
                    1 => v + width,
                    2 => v - 1,
                    _ => v - width,
                };
                // Turn right first at a diagonal touch. The other pair
                // of edges belongs to a separate perimeter.
                let right = (d + 1) % 4;
                let next = if v == start {
                    first
                } else if edges[v] & (1 << right) != 0 {
                    right
                } else {
                    edges[v].trailing_zeros() as usize
                };
                if next != d {
                    let near = if snug { 1. } else { 3. };
                    let far = near + 1.;
                    let mut x = xs[v % width];
                    let mut y = ys[v / width];
                    for side in [d, next] {
                        match side {
                            0 => y += near,
                            1 => x -= far,
                            2 => y -= far,
                            _ => x += near,
                        }
                    }
                    // Even a sliver narrower than the trailing inset
                    // must never bleed through the pin boundary.
                    if xs[v % width] > boundary {
                        x = x.max(boundary + near);
                    }
                    turns.push(([x, y], next == right));
                }
                if v == start {
                    break;
                }
                d = next;
            }
            if turns.iter().any(|(p, _)| p[0] != turns[0].0[0]) {
                paths.push(round(&turns, snug, many));
            }
        }
    }
    paths
}

fn round(turns: &[([f32; 2], bool)], snug: bool, many: bool) -> Vec<RangeArc> {
    let outer: f32 = match (snug, many) {
        (true, true) => 6.,
        (true, false) => 4.,
        (false, true) => 10.,
        (false, false) => 7.,
    };
    let inner = if snug { 7. } else { 14. };
    let n = turns.len();
    turns
        .iter()
        .enumerate()
        .map(|(i, &([x, y], clockwise))| {
            let delta = |[a, b]: [f32; 2]| [a - x, b - y];
            let a = delta(turns[(i + n - 1) % n].0);
            let b = delta(turns[(i + 1) % n].0);
            let half = |[x, y]: [f32; 2]| (x.abs() + y.abs()) / 2.;
            let radius = (if clockwise { outer } else { inner })
                .min(half(a))
                .min(half(b));
            let offset = |[x, y]: [f32; 2]| [x.clamp(-radius, radius), y.clamp(-radius, radius)];
            let [ax, ay] = offset(a);
            let [bx, by] = offset(b);
            RangeArc {
                start: [x + ax, y + ay],
                end: [x + bx, y + by],
                center: [x + ax + bx, y + ay + by],
                radius,
                clockwise,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::table::{Columns, Scroll, Viewport};

    fn viewport() -> Viewport {
        Viewport {
            row_numbers: true,
            width: 400.,
            height: 300.,
            records: 10,
            compact: false,
            header: false,
            pins: 0,
        }
    }

    #[test]
    fn ring_has_reverse_hole_and_diagonals_do_not_join() {
        let columns = Columns::new(&[80.; 5], 1.).expect("valid test columns");
        let layout = columns.layout(viewport(), Scroll::default());
        let ring = layout.range_contours(false, true, |r, c| r < 3 && c < 3 && (r, c) != (1, 1));
        assert_eq!(ring.len(), 2);
        assert_eq!(ring[0].len(), 4);
        assert!(ring[0].iter().all(|a| a.clockwise && a.radius == 10.));
        assert!(ring[1].iter().all(|a| !a.clockwise && a.radius == 14.));
        let isolated = layout.range_contours(false, false, |r, c| (r, c) == (1, 1));
        for turn in &ring[1] {
            assert!(isolated[0].iter().any(|a| a.center == turn.center));
        }
        let pairs = layout.range_contours(false, true, |r, c| r + c == 1);
        assert_eq!(pairs.len(), 2);
        assert!(
            pairs
                .iter()
                .all(|p| p.len() == 4 && p.iter().all(|a| a.clockwise))
        );
    }

    #[test]
    fn clipped_pin_edge_and_compact_corners() {
        let columns = Columns::new(&[80.; 8], 1.).expect("valid test columns");
        let layout = columns.layout(
            Viewport {
                pins: 1,
                compact: true,
                ..viewport()
            },
            Scroll {
                x: 130.,
                ..Scroll::default()
            },
        );
        let path = layout.range_contours(false, true, |r, c| r == 0 && c > 0);
        assert_eq!(path[0].len(), 4);
        assert!(path[0].iter().all(|a| a.radius == 6.));
        assert_eq!(
            path[0].iter().map(|a| a.start[0]).reduce(f32::min),
            Some(layout.boundary() + 1.)
        );
        let sliver = columns.layout(
            Viewport {
                pins: 1,
                ..viewport()
            },
            Scroll {
                x: 78.,
                ..Scroll::default()
            },
        );
        let clipped = sliver.range_contours(false, false, |r, c| r == 0 && c == 1);
        assert!(clipped.is_empty());
        let merged = layout.range_contours(false, true, |r, _| r == 0);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].len(), 4);
        let small = Columns::new(&[15.; 3], 0.8).expect("valid test columns");
        let layout = small.layout(viewport(), Scroll::default());
        let path = layout.range_contours(false, true, |r, c| r == 0 && c == 0);
        assert_eq!(path[0][0].radius, 4.5);
    }

    #[test]
    fn heading_is_separate_and_body_continues_offscreen() {
        let columns = Columns::new(&[80.; 5], 1.).expect("valid test columns");
        let layout = columns.layout(
            Viewport {
                header: true,
                records: 100,
                ..viewport()
            },
            Scroll {
                record: 10,
                ..Scroll::default()
            },
        );
        assert!(layout.range_contours(true, false, |r, _| r != 0).is_empty());
        let body = layout.range_contours(false, false, |r, c| r > 0 && c == 0);
        assert_eq!(body[0].len(), 4);
        assert!(
            body[0]
                .iter()
                .all(|a| a.start[1] < layout.body_top() || a.start[1] > 300.)
        );
    }
}
