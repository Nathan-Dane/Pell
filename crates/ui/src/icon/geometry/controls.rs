//! Small controls, drawn at 10, 12 and 14 px.
use super::{
    Drawing, Grid,
    path::{Corner, Path, at, round},
};

/// These are drawn on twelfths of their side.
fn unit(g: &Grid) -> f32 {
    g.s / 12.
}

/// Half a chevron's width and height.
fn reach(g: &Grid) -> (f32, f32) {
    (3.4 * unit(g), 1.7 * unit(g))
}

fn chevron(g: &Grid, corners: &[Corner; 3]) -> Drawing {
    Drawing::lines(g, Path::new().open(corners))
}

pub(super) fn chevron_down(g: &Grid) -> Drawing {
    let (c, (h, q)) = (g.c, reach(g));
    chevron(g, &[at(c - h, c - q), at(c, c + q), at(c + h, c - q)])
}

pub(super) fn chevron_up(g: &Grid) -> Drawing {
    let (c, (h, q)) = (g.c, reach(g));
    chevron(g, &[at(c - h, c + q), at(c, c - q), at(c + h, c + q)])
}

pub(super) fn chevron_right(g: &Grid) -> Drawing {
    let (c, (h, q)) = (g.c, reach(g));
    chevron(g, &[at(c - q, c - h), at(c + q, c), at(c - q, c + h)])
}

pub(super) fn chevron_left(g: &Grid) -> Drawing {
    let (c, (h, q)) = (g.c, reach(g));
    chevron(g, &[at(c + q, c - h), at(c - q, c), at(c + q, c + h)])
}

pub(super) fn close(g: &Grid) -> Drawing {
    let (low, high) = (g.c - 2.95 * unit(g), g.c + 2.95 * unit(g));
    let cross = Path::new()
        .line(low, low, high, high)
        .line(high, low, low, high);
    Drawing::lines(g, cross)
}

pub(super) fn check(g: &Grid) -> Drawing {
    let (c, u) = (g.c, unit(g));
    let tick = Path::new().open(&[
        at(c - 3.6 * u, c + 0.45 * u),
        at(c - 1.1 * u, c + 2.95 * u),
        at(c + 3.7 * u, c - 2.55 * u),
    ]);
    Drawing::lines(g, tick)
}

pub(super) fn plus(g: &Grid) -> Drawing {
    sign(g, true)
}

pub(super) fn minus(g: &Grid) -> Drawing {
    sign(g, false)
}

fn sign(g: &Grid, vertical: bool) -> Drawing {
    let width = g.w * 0.93;
    let (low, high) = (1. + width / 2., g.s - 1. - width / 2.);
    let mut path = Path::new().line(low, g.c, high, g.c);
    if vertical {
        path = path.line(g.c, low, g.c, high);
    }
    Drawing::lines_at(width, path)
}

pub(super) fn dot(g: &Grid) -> Drawing {
    Drawing::shapes(Path::new().ring(g.c, g.c, g.w * 1.12))
}

pub(super) fn attention(g: &Grid) -> Drawing {
    let radius = g.w * 0.56;
    let y = g.s - 1. - radius;
    let stem = y - radius - 1.15 * unit(g) - g.w / 2.;
    Drawing::lines(g, Path::new().line(g.c, g.a, g.c, stem)).with_dot(g.c, y, radius)
}

/// Four corners around whatever is selected.
pub(super) fn selection(g: &Grid) -> Drawing {
    let width = g.w * 0.8;
    let (arm, radius) = (g.s * 0.17, g.s * 0.09);
    let edges = [(1. + width / 2., arm), (g.s - 1. - width / 2., -arm)];
    let mut path = Path::new();
    for (x, across) in edges {
        for (y, down) in edges {
            path = path.open(&[at(x + across, y), round(x, y, radius), at(x, y + down)]);
        }
    }
    Drawing::lines_at(width, path)
}
