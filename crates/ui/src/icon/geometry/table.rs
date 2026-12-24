//! Table layout and row order.
use super::{
    Drawing, Grid,
    path::{Path, at, round},
};

/// Wind the two open cells against the frame, leaving the first band solid.
fn bands(g: &Grid, columns: bool) -> Drawing {
    let (u, w) = (g.u, g.w);
    let (left, top) = (u, 1.6 * u);
    let (right, bottom) = (g.s - left, g.s - top);
    let r = w / 2.;
    let mut path = Path::new().polygon(&[
        round(left, top, r),
        round(right, top, r),
        round(right, bottom, r),
        round(left, bottom, r),
    ]);
    let (start, end) = if columns {
        (left, right)
    } else {
        (top, bottom)
    };
    let step = (end - start - w) / 3.;
    for i in [1., 2.] {
        let low = start + i * step + w;
        let high = start + (i + 1.) * step;
        let (x, y, x2, y2) = if columns {
            (low, top + w, high, bottom - w)
        } else {
            (left + w, low, right - w, high)
        };
        path = path.polygon(&[at(x, y), at(x, y2), at(x2, y2), at(x2, y)]);
    }
    Drawing::shapes(path)
}

pub(super) fn header_row(g: &Grid) -> Drawing {
    bands(g, false)
}

pub(super) fn pin_columns(g: &Grid) -> Drawing {
    bands(g, true)
}

/// Two rows pressed together from above and below.
pub(super) fn compact_spacing(g: &Grid) -> Drawing {
    let (a, b, c, u, w) = (g.a, g.b, g.c, g.u, g.w);
    let row = 0.65 * u + w / 2.;
    // Heavier lines flatten the heads, which keeps every gap open.
    let (tip, half) = (c - row - w - 0.85 * u, 2.4 * u);
    let path = Path::new()
        .open(&[at(c - half, a), at(c, tip), at(c + half, a)])
        .line(a, c - row, b, c - row)
        .line(a, c + row, b, c + row)
        .open(&[at(c - half, b), at(c, g.s - tip), at(c + half, b)]);
    Drawing::lines(g, path)
}

/// How far the arrowheads reach, as in the plain sort icon.
const HEAD: f32 = 2.6;

pub(super) fn sort_rows(g: &Grid) -> Drawing {
    let (a, b, head) = (g.a, g.b, HEAD * g.u);
    let path =
        Path::new()
            .arrow(a + head, b, a + head, a, head)
            .arrow(b - head, a, b - head, b, head);
    Drawing::lines(g, path)
}

/// The plain sort icon at the full height of the pair above, so choosing an
/// order leaves its arrow in place.
fn sorted(g: &Grid, ascending: bool) -> Drawing {
    let (a, b, u, w) = (g.a, g.b, g.u, g.w);
    let (tail, tip, lengths) = if ascending {
        (b, a, [2.6, 4.2, 5.8])
    } else {
        (a, b, [5.8, 4.2, 2.6])
    };
    let mut path = Path::new();
    for (y, length) in [a, g.c, b].into_iter().zip(lengths) {
        path = path.line(a, y, a + length * u - (w - 2. * u) / 2., y);
    }
    let x = b - HEAD * u;
    Drawing::lines(g, path.arrow(x, tail, x, tip, HEAD * u))
}

pub(super) fn sort_ascending(g: &Grid) -> Drawing {
    sorted(g, true)
}

pub(super) fn sort_descending(g: &Grid) -> Drawing {
    sorted(g, false)
}

pub(super) fn filter(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    // Rounding draws in the sharp top corners, so they start a little outside.
    let (left, right, top) = (a - 0.55 * u, b + 0.55 * u, a + 0.55 * u);
    let (half, neck) = (1.75 * u, c + 0.9 * u);
    let path = Path::new().polygon(&[
        round(left, top, u),
        round(right, top, u),
        round(c + half, neck, 0.9 * u),
        round(c + half, b - 1.5 * u, 0.6 * u),
        round(c - half, b, 0.6 * u),
        round(c - half, neck, 0.9 * u),
    ]);
    Drawing::lines(g, path)
}
