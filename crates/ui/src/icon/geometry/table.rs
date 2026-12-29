//! Table layout and row order.
use super::{
    Drawing, Grid,
    path::{Path, at, round},
};

enum Band {
    Header,
    Pins,
    Total,
}

/// The table icon's frame with one band solid and the rest divided
/// in two. The cells are real holes, wound against the frame so they stay open
/// under either fill rule.
fn led(g: &Grid, band: Band) -> Drawing {
    let (c, w, half) = (g.c, g.w, g.w / 2.);
    let (low, high) = (g.a - half, g.b + half);
    // The solid band is one line and three units deep.
    let (left, right, top, bottom) = (low + w, high - w, low + w + 3. * g.u, high - w);
    let (outer, inner, crisp) = (g.r + half, g.r - half, 0.4 * g.u);
    let turned = |corners: [(f32, f32, f32); 4]| {
        corners.map(|(x, y, radius)| match band {
            Band::Header => round(x, y, radius),
            Band::Pins => round(y, x, radius),
            Band::Total => round(x, g.s - y, radius),
        })
    };
    let path = Path::new()
        .polygon(&turned([
            (low, low, outer),
            (high, low, outer),
            (high, high, outer),
            (low, high, outer),
        ]))
        .polygon(&turned([
            (left, top, crisp),
            (left, bottom, inner),
            (c - half, bottom, crisp),
            (c - half, top, crisp),
        ]))
        .polygon(&turned([
            (c + half, top, crisp),
            (c + half, bottom, crisp),
            (right, bottom, inner),
            (right, top, crisp),
        ]));
    Drawing::shapes(path)
}

pub(super) fn header_row(g: &Grid) -> Drawing {
    led(g, Band::Header)
}

pub(super) fn pin_columns(g: &Grid) -> Drawing {
    led(g, Band::Pins)
}

pub(super) fn total_row(g: &Grid) -> Drawing {
    led(g, Band::Total)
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
