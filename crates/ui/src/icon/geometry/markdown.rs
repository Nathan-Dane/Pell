//! What can be written in Markdown. Links and tables have their own icons
//! among the files.
use super::{
    Drawing, Grid,
    path::{Path, at, round},
};

pub(super) fn heading(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let half = 4.4 * u;
    let (top, bottom) = (a + 0.6 * u, b - 0.6 * u);
    let path = Path::new()
        .line(c - half, top, c - half, bottom)
        .line(c + half, top, c + half, bottom)
        .line(c - half, c, c + half, c);
    Drawing::lines(g, path)
}

/// Drawn a fifth heavier than the others, as its letter means.
pub(super) fn bold(g: &Grid) -> Drawing {
    let (c, u, w) = (g.c, g.u, g.w * 1.2);
    let x = 3.1 * u + w / 2.;
    let top = 1.6 * u + w / 2.;
    let bottom = g.s - top;
    let radius = (c - top) / 2.;
    let upper = 12.6 * u - w / 2. - radius;
    let lower = 13.2 * u - w / 2. - radius;
    let path = Path::new()
        .line(x, c, x, top)
        .to(upper, top)
        .arc(radius, false, true, upper, c)
        .line(x, c, lower, c)
        .arc(radius, false, true, lower, bottom)
        .to(x, bottom)
        .close();
    Drawing::lines_at(w, path)
}

pub(super) fn italic(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let (top, bottom) = (a + 0.6 * u, b - 0.6 * u);
    let (high, low) = (c + 1.5 * u, c - 1.5 * u);
    let serif = 3. * u;
    let path = Path::new()
        .line(high, top, low, bottom)
        .line(high - serif, top, high + serif, top)
        .line(low - serif, bottom, low + serif, bottom);
    Drawing::lines(g, path)
}

/// An S whose waist lies on the line through it. Its upper bowl stops above the
/// line and the lower one stays joined.
pub(super) fn strike(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let (top, bottom) = (a + 0.3 * u, b - 0.3 * u);
    let (left, right) = (c - 3.6 * u, c + 3.6 * u);
    let radius = (c - top) / 2.;
    let end = (1.25 * radius, 1.05 * radius);
    let gap = u;
    let cut = c - g.w - gap;
    let cut_x = left + radius - (radius * radius - (cut - top - radius).powi(2)).sqrt();
    let path = Path::new()
        .start(right, top + 1.5 * u)
        .oval(end, false, right - 2.6 * u, top)
        .to(left + radius, top)
        .arc(radius, false, false, cut_x, cut)
        .start(left + radius, c)
        .to(right - radius, c)
        .arc(radius, false, true, right - radius, bottom)
        .to(left + 2.6 * u, bottom)
        .oval(end, true, left, bottom - 1.5 * u)
        .line(a, c, b, c);
    Drawing::lines(g, path)
}

/// A marker lying over the line it drew.
pub(super) fn highlight(g: &Grid) -> Drawing {
    let (a, b, u) = (g.a, g.b, g.u);
    let (x, y) = (4.1 * u, a + 8.6 * u);
    let (tip, length) = (2.6 * u, 6. * u);
    let path = Path::new()
        .polygon(&[
            round(x, y, 0.4 * u),
            at(x, y - tip),
            round(x + length, y - tip - length, u),
            round(x + tip + length, y - length, u),
            at(x + tip, y),
        ])
        .line(x, y - tip, x + tip, y)
        .line(a, b, b, b);
    Drawing::lines(g, path)
}

/// Two closing quotation marks.
pub(super) fn quote(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let size = 4.1 * u;
    let radius = size / 2.;
    let (y, bottom) = (c - 2.2 * u, c + 4.3 * u);
    let (turn, back) = (y + 1.2 * u, 2.9 * u);
    let height = bottom - turn;
    let tail = (back * back + height * height) / (2. * back);
    let mark = |path: Path, x: f32| {
        path.ring(x + radius, y, radius)
            .line(x + size, y, x + size, turn)
            .arc(tail, false, true, x + size - back, bottom)
    };
    Drawing::lines(g, mark(mark(Path::new(), a), b - size))
}

pub(super) fn list(g: &Grid) -> Drawing {
    let (b, c, u, w) = (g.b, g.c, g.u, g.w);
    let radius = 0.78 * w;
    let x = 1. + radius;
    let start = x + radius + 1.5 * u + w / 2.;
    let rows = [c - 4.9 * u, c, c + 4.9 * u];
    let lines = rows
        .into_iter()
        .fold(Path::new(), |path, y| path.line(start, y, b, y));
    rows.into_iter()
        .fold(Drawing::lines(g, lines), |drawing, y| {
            drawing.with_dot(x, y, radius)
        })
}

/// One task done and one still open.
pub(super) fn task(g: &Grid) -> Drawing {
    let (a, b, u) = (g.a, g.b, g.u);
    let (done, open) = (4.3 * u, 11.7 * u);
    let half = 2.15 * u;
    let x = a + half;
    let start = 9.6 * u;
    let path = Path::new()
        .open(&[
            at(a, done + 0.1 * u),
            at(a + 1.6 * u, done + 1.7 * u),
            at(a + 4.5 * u, done - 1.7 * u),
        ])
        .line(start, done, b, done)
        .polygon(&[
            round(x - half, open - half, u),
            round(x + half, open - half, u),
            round(x + half, open + half, u),
            round(x - half, open + half, u),
        ])
        .line(start, open, b, open);
    Drawing::lines(g, path)
}

pub(super) fn columns(g: &Grid) -> Drawing {
    let (a, b, c, u, w) = (g.a, g.b, g.c, g.u, g.w);
    let top = 1.8 * u + w / 2.;
    let bottom = g.s - top;
    let gap = 0.8 * u + w / 2.;
    let column = |left: f32, right: f32| {
        let corner = 1.6 * u;
        [
            round(left, top, corner),
            round(right, top, corner),
            round(right, bottom, corner),
            round(left, bottom, corner),
        ]
    };
    let path = Path::new()
        .polygon(&column(a, c - gap))
        .polygon(&column(c + gap, b));
    Drawing::lines(g, path)
}
