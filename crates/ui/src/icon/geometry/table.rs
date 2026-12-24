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

pub(super) fn compact_spacing(g: &Grid) -> Drawing {
    let (c, u) = (g.c, g.u);
    let (left, right) = (c - 5.4 * u, c + 5.4 * u);
    let mut path = Path::new();
    for direction in [-1., 1.] {
        let y = c + direction * 1.4 * u;
        path = path.line(left, y, right, y).arrow(
            c,
            c + direction * 6.2 * u,
            c,
            c + direction * 4.1 * u,
            1.7 * u,
        );
    }
    // Leave room between the arrow tips and the two closely spaced rules.
    Drawing::lines_at(0.82 * g.w, path)
}

pub(super) fn sort_rows(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let (left, right) = (c - 3.2 * u, c + 3.2 * u);
    let path = Path::new()
        .arrow(left, b, left, a, 2.6 * u)
        .arrow(right, a, right, b, 2.6 * u);
    Drawing::lines(g, path)
}

fn sorted(g: &Grid, ascending: bool) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let (tail, tip) = if ascending { (b, a) } else { (a, b) };
    let head = 2.2 * u;
    let x = a + head;
    let mut path = Path::new().arrow(x, tail, x, tip, head);
    let offset = if ascending { 4. * u } else { -4. * u };
    let start = 9.5 * u;
    for (y, end) in [(c - offset, b - 3. * u), (c, b - 1.5 * u), (c + offset, b)] {
        path = path.line(start, y, end, y);
    }
    Drawing::lines(g, path)
}

pub(super) fn sort_ascending(g: &Grid) -> Drawing {
    sorted(g, true)
}

pub(super) fn sort_descending(g: &Grid) -> Drawing {
    sorted(g, false)
}

pub(super) fn filter(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let (left, right) = (c - 1.8 * u, c + 1.8 * u);
    let (top, neck) = (a + u, c + 0.6 * u);
    let path = Path::new().polygon(&[
        at(a, top),
        at(b, top),
        at(right, neck),
        at(right, b - 1.4 * u),
        at(left, b),
        at(left, neck),
    ]);
    Drawing::lines(g, path)
}
